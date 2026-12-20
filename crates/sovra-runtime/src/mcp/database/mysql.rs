//! MySQL runs as a private child of the MCP server with no network listener.

mod package;

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    process::{Child, Command},
    time::{Instant, timeout},
};

use super::{DB_ERROR, Operation, PAGE_SIZE, collection_page, page};

const START_ERROR: &str =
    "MySQL couldn't start. Check that you have enough disk space, then try again.";
const INITIALIZATION_ERROR: &str =
    "Sovra couldn't prepare the MySQL database. Check the disk and try again.";
const OFFLINE_ERROR: &str =
    "MySQL is already starting or stopping on this computer. Wait a moment and try again.";

pub(super) struct Instance {
    pub(super) process: Child,
    pub(super) client: Client,
    _connection_directory: tempfile::TempDir,
    _lock: File,
}

#[derive(Clone)]
pub(super) struct Client {
    install: PathBuf,
    configuration: PathBuf,
    socket: PathBuf,
}

pub(super) async fn start(dir: &Path) -> Result<Instance, String> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))
        .map_err(|_| INITIALIZATION_ERROR)?;
    lock.try_lock().map_err(|_| OFFLINE_ERROR)?;
    let install = package::install(dir).await?;
    let data = dir.join("data");
    if !data.is_dir() {
        initialize(&install, dir, &data).await?;
    }

    // A short, owner-only socket path fits the operating system's Unix socket limit.
    let mut builder = tempfile::Builder::new();
    builder.prefix("sovra-db-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let connection = builder.tempdir().map_err(|_| START_ERROR)?;
    let socket = connection.path().join("db.sock");
    let configuration = connection.path().join("client.cnf");
    let bootstrap = connection.path().join("start.sql");
    let mut random = [0_u8; 32];
    getrandom::fill(&mut random).map_err(|_| START_ERROR)?;
    let password = crate::download::hex(&random);
    tokio::fs::write(
        &configuration,
        format!("[client]\nuser=sovra_records\npassword={password}\n"),
    )
    .await
    .map_err(|_| START_ERROR)?;
    tokio::fs::write(&bootstrap, format!(
        "ALTER USER 'root'@'localhost' ACCOUNT LOCK;\n\
         CREATE DATABASE IF NOT EXISTS sovra_records;\n\
         CREATE TABLE IF NOT EXISTS sovra_records.records (id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY, collection VARBINARY(80) NOT NULL, payload VARBINARY(2048) NOT NULL, INDEX (collection,id));\n\
         CREATE TABLE IF NOT EXISTS sovra_records.archived_records (id BIGINT NOT NULL PRIMARY KEY, FOREIGN KEY (id) REFERENCES sovra_records.records(id));\n\
         CREATE USER IF NOT EXISTS 'sovra_records'@'localhost' IDENTIFIED BY '{password}';\n\
         ALTER USER 'sovra_records'@'localhost' IDENTIFIED BY '{password}';\n\
         GRANT SELECT, INSERT, UPDATE (payload) ON sovra_records.records TO 'sovra_records'@'localhost';\n\
         GRANT SELECT, INSERT, DELETE ON sovra_records.archived_records TO 'sovra_records'@'localhost';\n"
    )).await.map_err(|_| START_ERROR)?;

    let process = server(&install, &data)
        .arg(option("--init-file=", &bootstrap))
        .arg(option("--socket=", &socket))
        .arg(option("--pid-file=", &connection.path().join("db.pid")))
        .spawn()
        .map_err(|_| START_ERROR)?;
    let client = Client {
        install,
        configuration,
        socket,
    };
    let mut instance = Instance {
        process,
        client,
        _connection_directory: connection,
        _lock: lock,
    };
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        if instance
            .process
            .try_wait()
            .map_err(|_| START_ERROR)?
            .is_some()
            || Instant::now() >= deadline
        {
            return Err(START_ERROR.into());
        }
        if instance
            .client
            .query("SELECT records.id FROM records LEFT JOIN archived_records USING (id) LIMIT 0;")
            .await
            .is_ok()
        {
            tokio::fs::remove_file(bootstrap)
                .await
                .map_err(|_| START_ERROR)?;
            return Ok(instance);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn initialize(install: &Path, root: &Path, target: &Path) -> Result<(), &'static str> {
    // Finish creating the system tables before publishing a persistent data directory.
    let staging = tempfile::tempdir_in(root).map_err(|_| INITIALIZATION_ERROR)?;
    let mut command = server(install, staging.path());
    command.arg("--initialize-insecure");
    let status = timeout(Duration::from_secs(90), command.status())
        .await
        .map_err(|_| INITIALIZATION_ERROR)?
        .map_err(|_| INITIALIZATION_ERROR)?;
    if !status.success() {
        return Err(INITIALIZATION_ERROR);
    }
    tokio::fs::rename(staging.path(), target)
        .await
        .map_err(|_| INITIALIZATION_ERROR)
}

fn option(prefix: &str, path: &Path) -> OsString {
    let mut argument = OsString::from(prefix);
    argument.push(path);
    argument
}

fn process(install: &Path, executable: &str) -> Command {
    let mut command = Command::new(install.join("bin").join(executable));
    if cfg!(target_os = "linux") {
        command.env("LD_LIBRARY_PATH", install.join("lib/sovra"));
    }
    command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The terminal that started Sovra may be closed or interrupted meanwhile.
    crate::terminal::own_process_group(&mut command);
    command
}

fn server(install: &Path, data: &Path) -> Command {
    let mut command = process(install, "mysqld");
    command
        .arg("--no-defaults")
        .arg(option("--basedir=", install))
        .arg(option("--datadir=", data))
        .args([
            "--skip-networking",
            "--mysqlx=OFF",
            "--skip-log-bin",
            "--local-infile=OFF",
            "--secure-file-priv=NULL",
            "--innodb-buffer-pool-size=64M",
            "--general-log=OFF",
        ]);
    command
}

impl Client {
    async fn query(&self, sql: &str) -> Result<String, &'static str> {
        let mut process = process(&self.install, "mysql")
            .arg(option("--defaults-file=", &self.configuration))
            .arg("--no-login-paths")
            .arg(option("--socket=", &self.socket))
            .args([
                "--protocol=SOCKET",
                "--connect-timeout=2",
                "--local-infile=0",
                "--binary-mode",
                "--batch",
                "--skip-column-names",
                "sovra_records",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| DB_ERROR)?;
        timeout(Duration::from_secs(8), async move {
            let mut input = process.stdin.take().ok_or(DB_ERROR)?;
            input
                .write_all(sql.as_bytes())
                .await
                .map_err(|_| DB_ERROR)?;
            drop(input);
            let mut output = Vec::new();
            process
                .stdout
                .take()
                .ok_or(DB_ERROR)?
                .take(64 * 1024)
                .read_to_end(&mut output)
                .await
                .map_err(|_| DB_ERROR)?;
            if output.len() == 64 * 1024 || !process.wait().await.map_err(|_| DB_ERROR)?.success() {
                return Err(DB_ERROR);
            }
            String::from_utf8(output).map_err(|_| DB_ERROR)
        })
        .await
        .map_err(|_| DB_ERROR)?
    }

    async fn changed_rows(&self, sql: &str) -> Result<bool, &'static str> {
        let result = self
            .query(&format!("{sql};\nSELECT ROW_COUNT();\n"))
            .await?;
        Ok(result.trim().parse::<u64>().map_err(|_| DB_ERROR)? != 0)
    }

    pub(super) async fn call(&self, operation: Operation) -> Result<Value, &'static str> {
        // SQL comes from Sovra. Tool arguments enter only as hexadecimal literals or
        // as a parsed nonnegative integer; the account can only change record contents and archive flags.
        match operation {
            Operation::Add { collection, record } => {
                let collection = crate::download::hex(collection.as_bytes());
                let record = crate::download::hex(record.as_bytes());
                let result = self.query(&format!(
                    "INSERT INTO records (collection,payload) VALUES (X'{collection}',X'{record}');\nSELECT LAST_INSERT_ID();\n"
                )).await?;
                let id = result.trim().parse::<i64>().map_err(|_| DB_ERROR)?;
                Ok(json!({"saved_id": id}))
            }
            Operation::Update {
                collection,
                id,
                record,
            } => {
                let collection = crate::download::hex(collection.as_bytes());
                let record = crate::download::hex(record.as_bytes());
                let changed = self.changed_rows(&format!(
                    "UPDATE records SET payload = X'{record}' WHERE collection = X'{collection}' AND id = {id}"
                )).await?;
                Ok(json!({"updated": changed}))
            }
            Operation::Lists { after } => {
                let after = crate::download::hex(after.as_bytes());
                let limit = PAGE_SIZE + 1;
                let response = self.query(&format!(
                    "SELECT DISTINCT HEX(collection) AS name FROM records WHERE collection > X'{after}' ORDER BY name LIMIT {limit};\n"
                )).await?;
                let names = response
                    .lines()
                    .map(decode_hex)
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(collection_page(names))
            }
            Operation::Archive { collection, id } => {
                let collection = crate::download::hex(collection.as_bytes());
                let changed = self.changed_rows(&format!(
                    "INSERT IGNORE INTO archived_records (id) SELECT id FROM records WHERE collection = X'{collection}' AND id = {id}"
                )).await?;
                Ok(json!({"archived": changed}))
            }
            Operation::Restore { collection, id } => {
                let collection = crate::download::hex(collection.as_bytes());
                let changed = self.changed_rows(&format!(
                    "DELETE FROM archived_records WHERE id IN (SELECT id FROM records WHERE collection = X'{collection}' AND id = {id})"
                )).await?;
                Ok(json!({"restored": changed}))
            }
            Operation::List {
                collection,
                after,
                archived,
            } => {
                let collection = crate::download::hex(collection.as_bytes());
                let limit = PAGE_SIZE + 1;
                let archived = u8::from(archived);
                let result = self.query(&format!(
                    "SELECT records.id, HEX(payload) FROM records LEFT JOIN archived_records USING (id)
                     WHERE collection = X'{collection}' AND records.id > {after} AND (archived_records.id IS NOT NULL) = {archived}
                     ORDER BY records.id LIMIT {limit};\n"
                )).await?;
                let records = result
                    .lines()
                    .map(decode_row)
                    .collect::<Result<Vec<_>, _>>()?;
                page(records)
            }
        }
    }
}

fn decode_row(row: &str) -> Result<(i64, String), &'static str> {
    let (id, payload) = row.split_once('\t').ok_or(DB_ERROR)?;
    let id = id.parse().map_err(|_| DB_ERROR)?;
    Ok((id, decode_hex(payload)?))
}

fn decode_hex(payload: &str) -> Result<String, &'static str> {
    let (octets, remainder) = payload.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(DB_ERROR);
    }
    let bytes = octets
        .iter()
        .map(|octet| -> Result<u8, &'static str> {
            let nibble = |digit| {
                char::from(digit)
                    .to_digit(16)
                    .and_then(|nibble| u8::try_from(nibble).ok())
                    .ok_or(DB_ERROR)
            };
            Ok((nibble(octet[0])? << 4) | nibble(octet[1])?)
        })
        .collect::<Result<Vec<_>, _>>()?;
    String::from_utf8(bytes).map_err(|_| DB_ERROR)
}
