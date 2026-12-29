//! Serves a folder that holds a plain page, only to this computer, so its own links,
//! scripts and pictures work as they will on the web. Nothing of the project runs here:
//! files are read and sent as they are.
//!
//! Hidden files and folders (`.env`, `.git`) are never sent, nor anything that
//! resolves outside the folder, and a web page elsewhere can neither read the files nor
//! use them.

use std::net::Ipv4Addr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use crate::code::knowledge::read_request;

const MAX_CLIENTS: usize = 32;
/// Long enough for a video of a plain page on this computer.
const REQUEST_DEADLINE: Duration = Duration::from_mins(5);

/// A folder being served. Dropping it ends the server and what it is sending.
#[derive(Debug)]
pub(in crate::code) struct Served {
    port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Served {
    pub(in crate::code) async fn start(
        folder: &Path,
        spawner: &tokio::runtime::Handle,
    ) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("The page can't be shown: {error}.");
        // Links inside the folder are followed only to places inside it.
        let root: Arc<Path> = tokio::fs::canonicalize(folder)
            .await
            .map_err(failed)?
            .into();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(failed)?;
        let address = listener.local_addr().map_err(failed)?;
        let task = spawner.spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept(), if clients.len() < MAX_CLIENTS => {
                        let Ok((mut stream, _)) = accepted else { break };
                        let root = Arc::clone(&root);
                        clients.spawn(async move {
                            let _ = tokio::time::timeout(REQUEST_DEADLINE, async {
                                let Some(request) = read_request(&mut stream, address).await?
                                else {
                                    return say(&mut stream, "400 Bad Request", "").await;
                                };
                                if !request.host_ok {
                                    return say(&mut stream, "403 Forbidden", "").await;
                                }
                                send(&mut stream, &root, &request.method, &request.path).await
                            })
                            .await;
                        });
                    }
                    _ = clients.join_next(), if !clients.is_empty() => {}
                }
            }
        });
        Ok(Self {
            port: address.port(),
            task,
        })
    }

    pub(in crate::code) fn port(&self) -> u16 {
        self.port
    }
}

const HEADERS: &str = "Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nCross-Origin-Resource-Policy: same-origin\r\nReferrer-Policy: no-referrer\r\n";

async fn say(stream: &mut TcpStream, status: &str, extra: &str) -> std::io::Result<()> {
    let words = if status.starts_with("404") {
        "<!doctype html><meta charset=utf-8><title>Not found</title><p>This file isn't in the project.</p>"
    } else {
        ""
    };
    stream
        .write_all(
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n{extra}{HEADERS}\r\n{words}",
                words.len()
            )
            .as_bytes(),
        )
        .await?;
    stream.shutdown().await
}

async fn send(
    stream: &mut TcpStream,
    root: &Path,
    method: &str,
    target: &str,
) -> std::io::Result<()> {
    if !matches!(method, "GET" | "HEAD") {
        return say(stream, "405 Method Not Allowed", "Allow: GET, HEAD\r\n").await;
    }
    let path = target.split(['?', '#']).next().unwrap_or_default();
    let Some(inside) = inside(path) else {
        return say(stream, "404 Not Found", "").await;
    };
    let wanted = root.join(&inside);
    let folder = tokio::fs::metadata(&wanted)
        .await
        .is_ok_and(|kind| kind.is_dir());
    // Without the slash the page's own links would be read from the folder above.
    // `//name/` would name another site, so the address starts with one slash only.
    if folder && !path.ends_with('/') {
        let to = format!("Location: /{}/\r\n", path.trim_start_matches('/'));
        return say(stream, "301 Moved Permanently", &to).await;
    }
    let wanted = if folder {
        wanted.join("index.html")
    } else {
        wanted
    };
    let Some((mut file, length)) = open(root, &wanted).await else {
        return say(stream, "404 Not Found", "").await;
    };
    stream
        .write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {length}\r\n{HEADERS}\r\n",
                kind(&wanted)
            )
            .as_bytes(),
        )
        .await?;
    if method == "GET" {
        // Never more than was announced, even when the file grows meanwhile.
        tokio::io::copy(&mut (&mut file).take(length), stream).await?;
    }
    stream.shutdown().await
}

/// The file at `wanted` with its length, when it is a plain file inside `root` and no
/// link leads out of it or to something hidden.
async fn open(root: &Path, wanted: &Path) -> Option<(tokio::fs::File, u64)> {
    let real = tokio::fs::canonicalize(wanted).await.ok()?;
    let shown = real.strip_prefix(root).ok()?;
    let hidden = shown.components().any(|part| match part {
        Component::Normal(name) => name.to_string_lossy().starts_with('.'),
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => {
            true
        }
    });
    if hidden {
        return None;
    }
    let file = tokio::fs::File::open(&real).await.ok()?;
    let kind = file.metadata().await.ok()?;
    kind.is_file().then_some((file, kind.len()))
}

/// The project path an address asks for. `None` for a hidden file, a step up, or
/// anything that isn't a plain relative path on every system.
fn inside(path: &str) -> Option<PathBuf> {
    let path = decoded(path.strip_prefix('/')?)?;
    let mut inside = PathBuf::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        if part.starts_with('.') || part.contains(['\\', ':']) || part.chars().any(char::is_control)
        {
            return None;
        }
        inside.push(part);
    }
    Some(inside)
}

/// `%20` and the like, as text.
fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digit = |byte: Option<u8>| char::from(byte?).to_digit(16);
            let value = digit(rest.next())? * 16 + digit(rest.next())?;
            bytes.push(u8::try_from(value).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn kind(path: &Path) -> &'static str {
    let ending = path
        .extension()
        .and_then(|ending| ending.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ending.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        stream
            .write_all(request.replace("PORT", &port.to_string()).as_bytes())
            .await
            .unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).await.unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    }

    async fn get(port: u16, path: &str) -> String {
        ask(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\n\r\n"),
        )
        .await
    }

    #[tokio::test]
    async fn a_plain_page_is_served_with_its_files_and_nothing_else() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "outside").unwrap();
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::write(root.join("index.html"), "<h1>Garden club</h1>").unwrap();
        std::fs::create_dir_all(root.join("our photos")).unwrap();
        std::fs::write(root.join("our photos/index.html"), "photos").unwrap();
        std::fs::write(root.join("our photos/a b.css"), "body{}").unwrap();
        std::fs::write(root.join(".env"), "KEY=hidden").unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), "hidden").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), root.join("out")).unwrap();
            std::os::unix::fs::symlink(root.join(".env"), root.join("env.txt")).unwrap();
        }
        let served = Served::start(root, &tokio::runtime::Handle::current())
            .await
            .unwrap();
        let port = served.port();

        let page = get(port, "/?a=1").await;
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("text/html") && page.ends_with("<h1>Garden club</h1>"));
        let style = get(port, "/our%20photos/a%20b.css").await;
        assert!(style.contains("text/css") && style.ends_with("body{}"));
        assert!(get(port, "/our%20photos/").await.ends_with("photos"));
        let moved = get(port, "/our%20photos").await;
        assert!(moved.contains("Location: /our%20photos/\r\n"), "{moved}");

        for path in [
            "/.env",
            "/.git/config",
            "/%2eenv",
            "/../secret.txt",
            "/%2e%2e/secret.txt",
            "/our%20photos/..%2f.env",
            "/..%5csecret.txt",
            "/out/secret.txt",
            "/env.txt",
            "/missing.html",
            "/%zz",
            "/%00",
            "http://127.0.0.1/",
        ] {
            let answer = get(port, path).await;
            assert!(answer.starts_with("HTTP/1.1 404"), "{path}: {answer}");
            assert!(!answer.contains("hidden") && !answer.contains("outside"));
        }

        // A name somebody pointed at this computer, and anything but reading.
        let named = ask(port, "GET / HTTP/1.1\r\nHost: evil.example:PORT\r\n\r\n").await;
        assert!(named.starts_with("HTTP/1.1 403"), "{named}");
        let posted = ask(port, "POST / HTTP/1.1\r\nHost: localhost:PORT\r\n\r\n").await;
        assert!(posted.starts_with("HTTP/1.1 405"), "{posted}");

        drop(served);
        tokio::time::timeout(Duration::from_secs(5), async {
            while TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_ok()
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("dropping it ends the server");
    }

    #[test]
    fn a_folder_address_never_names_another_site() {
        assert_eq!(
            inside("//evil.example"),
            Some(PathBuf::from("evil.example"))
        );
        assert_eq!(inside("/a//b/"), Some(PathBuf::from("a").join("b")));
        assert_eq!(inside("a"), None);
        assert_eq!(inside("/c:/windows"), None);
    }
}
