//! Owned, local Supabase deployment for the official plugin. Never links a cloud project.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

fn sha256_hex(bytes: &[u8]) -> String {
    crate::download::hex(&Sha256::digest(bytes))
}

const VERSION: &str = "3.6.0";
const DOWNLOAD_LIMIT: usize = 100 * 1024 * 1024;
const BINARY_LIMIT: u64 = 200 * 1024 * 1024;
const START_LIMIT: Duration = Duration::from_secs(900);

fn distribution(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    match (os, arch) {
        ("macos", "aarch64") => Some((
            "darwin_arm64",
            "419ca2ac42fdac3eef5a3474a4c6d0c1786e6d533c2f60604ed68b3e9b9df9fc",
        )),
        ("macos", "x86_64") => Some((
            "darwin_amd64",
            "a7bead32c02dfca7cbe29ed283e1b3ee594ae7f4f03795deaafe6ef504c8f1e0",
        )),
        ("linux", "aarch64") => Some((
            "linux_arm64",
            "94741f3afa5c9329941173cf8f83861939a10b95712050dd50370118f05a54fd",
        )),
        ("linux", "x86_64") => Some((
            "linux_amd64",
            "cbba6a39960ff3b4ca8c8052c0ae41dd150d15f0fa50fe1d86e29e2e96890327",
        )),
        ("windows", "x86_64") => Some((
            "windows_amd64",
            "8bc768123573319566b1c6682d3636560306b8c887902943ba8922845fae1249",
        )),
        ("windows", "aarch64") => Some((
            "windows_arm64",
            "baa9e12f76e0d139eb651ced07d0f455eeed8e3e4688d5326dd866a621f2e450",
        )),
        _ => None,
    }
}

fn extract(bytes: &[u8], digest: &str, name: &str) -> Result<Vec<u8>, String> {
    if sha256_hex(bytes) != digest {
        return Err("The Supabase download could not be verified. Retry the download.".into());
    }
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    let entries = archive
        .entries()
        .map_err(|_| "The Supabase download is damaged.")?;
    for entry in entries {
        let mut entry = entry.map_err(|_| "The Supabase download is damaged.")?;
        if entry
            .path()
            .map_err(|_| "Invalid Supabase archive.")?
            .as_ref()
            != Path::new(name)
        {
            continue;
        }
        if !entry.header().entry_type().is_file() || entry.size() > BINARY_LIMIT {
            return Err("Invalid Supabase program in the download.".into());
        }
        let mut binary = Vec::new();
        entry
            .read_to_end(&mut binary)
            .map_err(|_| "The Supabase download is damaged.")?;
        return Ok(binary);
    }
    Err("The download did not contain the Supabase program.".into())
}

async fn program(root: &Path) -> Result<PathBuf, String> {
    let name = if cfg!(windows) {
        "supabase.exe"
    } else {
        "supabase"
    };
    let directory = root.join("tools").join(VERSION);
    let path = directory.join(name);
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        return Ok(path);
    }
    let (platform, digest) = distribution(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or("This computer is not supported by the Supabase download yet.")?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| "Could not prepare the Supabase download.")?;
    let url = format!(
        "https://github.com/supabase/cli/releases/download/v{VERSION}/supabase_{VERSION}_{platform}.tar.gz"
    );
    let mut response = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "Could not download Supabase. Check your internet connection and retry.")?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "The Supabase download stopped. Retry.")?
    {
        if bytes.len().saturating_add(chunk.len()) > DOWNLOAD_LIMIT {
            return Err("The Supabase download was unexpectedly large.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let binary = tokio::task::spawn_blocking(move || extract(&bytes, digest, name))
        .await
        .map_err(|_| "Could not unpack Supabase.")??;
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|_| "Could not create Supabase's tool folder.")?;
    let destination = path.clone();
    tokio::task::spawn_blocking(move || {
        use std::io::Write as _;
        let mut file =
            tempfile::NamedTempFile::new_in(directory).map_err(|_| "Could not save Supabase.")?;
        file.write_all(&binary)
            .map_err(|_| "Could not save Supabase.")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            file.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o700))
                .map_err(|_| "Could not secure the Supabase program.")?;
        }
        file.persist(destination)
            .map_err(|_| "Could not finish installing Supabase.")?;
        Ok::<_, String>(())
    })
    .await
    .map_err(|_| "Could not install Supabase.")??;
    Ok(path)
}

async fn run(program: &Path, arguments: &[&str], root: &Path, limit: Duration) -> bool {
    super::command_ok_in(program, arguments, Some(root), limit).await
}

/// An absent service is started in a Sovra-owned folder. Existing projects and
/// Docker resources are never stopped, reset or adopted. CLI output contains keys
/// and therefore never becomes progress text, logs or an error message.
pub(super) async fn start(root: &Path, home: Option<&Path>) -> Result<(), String> {
    tokio::fs::create_dir_all(root)
        .await
        .map_err(|_| "Could not create the local Supabase folder.")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        tokio::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))
            .await
            .map_err(|_| "Could not secure the local Supabase folder.")?;
    }
    let disk = root.to_owned();
    let free = tokio::task::spawn_blocking(move || fs2::available_space(disk))
        .await
        .map_err(|_| "Could not check free disk space.")?
        .map_err(|_| "Could not check free disk space.")?;
    if free < 6 * 1024 * 1024 * 1024 {
        return Err("Supabase needs at least 6 GB free. Free some space, then retry.".into());
    }
    let program = program(root).await?;
    prepare_config(root).await?;
    let mut docker = PathBuf::from("docker");
    for candidate in super::docker_programs(home) {
        if super::program_present(&candidate).await {
            docker = candidate;
            break;
        }
    }
    let network = format!(
        "sovra-local-{}",
        sha256_hex(root.to_string_lossy().as_bytes())
    );
    let network = &network[..24];
    if !run(
        &docker,
        &["network", "inspect", network],
        root,
        Duration::from_secs(10),
    )
    .await
        && !run(
            &docker,
            &[
                "network",
                "create",
                "--driver",
                "bridge",
                "--opt",
                "com.docker.network.bridge.host_binding_ipv4=127.0.0.1",
                network,
            ],
            root,
            Duration::from_secs(20),
        )
        .await
    {
        return Err(
            "Docker could not prepare Supabase's local network. Restart Docker and retry.".into(),
        );
    }
    if !run(
        &program,
        &["start", "--network-id", network],
        root,
        START_LIMIT,
    )
    .await
    {
        return Err("Supabase could not start. Check Docker and free disk space; another app may be using its ports. Retry to continue. Your existing data has been kept.".into());
    }
    Ok(())
}

async fn prepare_config(root: &Path) -> Result<(), String> {
    let config = root.join("supabase/config.jsonc");
    if !tokio::fs::try_exists(&config).await.unwrap_or(false)
        && !tokio::fs::try_exists(root.join("supabase/config.toml"))
            .await
            .unwrap_or(false)
    {
        tokio::fs::create_dir_all(config.parent().expect("config has a parent"))
            .await
            .map_err(|_| "Could not create Supabase settings.")?;
        let id = format!("sovra-{}", sha256_hex(root.to_string_lossy().as_bytes()));
        let settings = serde_json::json!({"project_id": &id[..22], "auth": {"site_url":"http://127.0.0.1:3000"}});
        use tokio::io::AsyncWriteExt as _;
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&config)
            .await
            .map_err(|_| "Could not create Supabase settings. Retry.")?;
        file.write_all(settings.to_string().as_bytes())
            .await
            .map_err(|_| "Could not save Supabase settings.")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn starting_again_keeps_existing_project_settings() {
        let root = tempfile::tempdir().expect("fixture directory");
        prepare_config(root.path()).await.expect("initial settings");
        let config = root.path().join("supabase/config.jsonc");
        let first = tokio::fs::read_to_string(&config).await.expect("settings");
        let mut settings: serde_json::Value = serde_json::from_str(&first).expect("JSON settings");
        settings["auth"]["site_url"] = "http://127.0.0.1:4321".into();
        tokio::fs::write(&config, settings.to_string())
            .await
            .expect("personal settings");
        prepare_config(root.path()).await.expect("repeat startup");
        assert_eq!(
            tokio::fs::read_to_string(config)
                .await
                .expect("kept settings"),
            settings.to_string()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_stalled_start_command_is_bounded() {
        let root = tempfile::tempdir().expect("fixture directory");
        assert!(
            !run(
                Path::new("sh"),
                &["-c", "exec sleep 30"],
                root.path(),
                Duration::from_millis(50)
            )
            .await
        );
    }

    #[test]
    fn a_download_with_wrong_checksum_is_never_extracted() {
        assert!(extract(b"untrusted", "wrong", "supabase").is_err());
    }

    #[test]
    fn verified_archive_extracts_only_the_expected_regular_program() {
        use std::io::Write as _;
        for regular in [true, false] {
            let mut archive = tar::Builder::new(Vec::new());
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o700);
            header.set_size(if regular { 7 } else { 0 });
            if !regular {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_link_name("elsewhere").expect("link name");
            }
            header.set_cksum();
            archive
                .append_data(
                    &mut header,
                    "supabase",
                    if regular { &b"program"[..] } else { &[][..] },
                )
                .expect("fixture archive");
            let tar = archive.into_inner().expect("finished archive");
            let mut gzip =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            gzip.write_all(&tar).expect("gzip archive");
            let bytes = gzip.finish().expect("finished gzip");
            let digest = sha256_hex(&bytes);
            let result = extract(&bytes, &digest, "supabase");
            if regular {
                assert_eq!(result.expect("program"), b"program");
            } else {
                assert!(
                    result.is_err(),
                    "a link is never installed as executable code"
                );
            }
            assert!(extract(&bytes, &digest, "another-program").is_err());
        }
    }
}
