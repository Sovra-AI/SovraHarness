use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64},
};

use tokio::io::AsyncReadExt as _;

use super::*;

/// A tiny file server that honours `Range: bytes=N-`. It can cut the first
/// answer short, send more than asked, and remembers the ranges asked for.
struct Server {
    url: String,
    ranges: Arc<Mutex<Vec<u64>>>,
}

async fn serve(body: Vec<u8>, cut_first_at: Option<usize>, extra: usize) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let seen = ranges.clone();
    let cut = Arc::new(AtomicBool::new(cut_first_at.is_some()));
    let body = Arc::new(body);
    tokio::runtime::Handle::current().spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let (body, seen, cut) = (body.clone(), seen.clone(), cut.clone());
            tokio::runtime::Handle::current().spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let Ok(count) = stream.read(&mut buffer).await else {
                        return;
                    };
                    if count == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..count]);
                }
                let request = String::from_utf8_lossy(&request).to_lowercase();
                let start = request
                    .lines()
                    .find_map(|line| line.strip_prefix("range: bytes="))
                    .and_then(|range| range.trim().trim_end_matches('-').parse::<usize>().ok())
                    .unwrap_or(0);
                seen.lock().unwrap().push(start as u64);
                let mut rest = body[start..].to_vec();
                rest.extend(std::iter::repeat_n(b'x', extra));
                let head = if start > 0 {
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
                        rest.len(),
                        body.len() - 1,
                        body.len()
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        rest.len()
                    )
                };
                let _ = stream.write_all(head.as_bytes()).await;
                let send = if cut.swap(false, Ordering::SeqCst) {
                    &rest[..cut_first_at.unwrap_or(0).min(rest.len())]
                } else {
                    &rest[..]
                };
                let _ = stream.write_all(send).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Server { url, ranges }
}

fn hex_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn body(length: usize, seed: u8) -> Vec<u8> {
    (0..length)
        .map(|index| u8::try_from(index % 251).unwrap() ^ seed)
        .collect()
}

fn wanted(server: &Server, name: &str, contents: &[u8]) -> Wanted {
    Wanted {
        url: format!("{}/{name}", server.url),
        name: name.into(),
        bytes: contents.len() as u64,
        sha256: hex_of(contents),
    }
}

async fn run(files: &[Wanted], dir: &Path, signal: &Arc<AtomicU8>) -> (Fetched, u64) {
    let client = reqwest::Client::new();
    let last = Arc::new(AtomicU64::new(0));
    let heard = last.clone();
    let fetched = fetch(
        &client,
        files,
        "rev1",
        &dir.join("m.partial"),
        &dir.join("m"),
        signal,
        &move |bytes| heard.store(bytes, Ordering::SeqCst),
    )
    .await;
    (fetched, last.load(Ordering::SeqCst))
}

#[tokio::test]
async fn every_file_is_checked_then_the_folder_is_put_in_place_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (body(3 << 20, 1), body(1000, 2));
    let server = serve(a.clone(), None, 0).await;
    let other = serve(b.clone(), None, 0).await;
    let files = [wanted(&server, "a.bin", &a), wanted(&other, "b.bin", &b)];
    let signal = Arc::new(AtomicU8::new(GO));
    let (fetched, heard) = run(&files, dir.path(), &signal).await;
    assert_eq!(fetched, Fetched::Done);
    assert_eq!(
        heard,
        (a.len() + b.len()) as u64,
        "the last report is the whole size"
    );
    let ready = dir.path().join("m");
    assert_eq!(std::fs::read(ready.join("a.bin")).unwrap(), a);
    assert_eq!(std::fs::read(ready.join("b.bin")).unwrap(), b);
    assert_eq!(std::fs::read_to_string(ready.join(MARKER)).unwrap(), "rev1");
    assert!(!dir.path().join("m.partial").exists());
}

#[tokio::test]
async fn an_interrupted_download_keeps_what_arrived_and_asks_only_for_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let a = body(2 << 20, 3);
    let server = serve(a.clone(), Some(700_000), 0).await;
    let files = [wanted(&server, "a.bin", &a)];
    let signal = Arc::new(AtomicU8::new(GO));
    let (first, _) = run(&files, dir.path(), &signal).await;
    assert!(matches!(first, Fetched::Failed(_)), "{first:?}");
    let partial = dir.path().join("m.partial");
    let kept = received(&partial, &files);
    assert!(kept > 0 && kept <= 700_000, "kept {kept}");

    let (second, heard) = run(&files, dir.path(), &signal).await;
    assert_eq!(second, Fetched::Done);
    assert_eq!(heard, a.len() as u64);
    assert_eq!(
        std::fs::read(dir.path().join("m").join("a.bin")).unwrap(),
        a
    );
    let ranges = server.ranges.lock().unwrap().clone();
    assert_eq!(
        ranges,
        vec![0, kept],
        "the second request starts where the first stopped"
    );
}

#[tokio::test]
async fn a_file_that_does_not_match_its_fingerprint_is_thrown_away_and_never_used() {
    let dir = tempfile::tempdir().unwrap();
    let a = body(5000, 4);
    let server = serve(a.clone(), None, 0).await;
    let mut file = wanted(&server, "a.bin", &a);
    file.sha256 = hex_of(b"something else");
    let signal = Arc::new(AtomicU8::new(GO));
    let (fetched, _) = run(std::slice::from_ref(&file), dir.path(), &signal).await;
    let Fetched::Failed(words) = fetched else {
        panic!("a wrong file must fail");
    };
    assert!(words.contains("fingerprint"), "{words}");
    assert!(!dir.path().join("m").exists());
    assert_eq!(received(&dir.path().join("m.partial"), &[file]), 0);
}

#[tokio::test]
async fn a_file_larger_than_pinned_is_stopped_and_thrown_away() {
    let dir = tempfile::tempdir().unwrap();
    let a = body(5000, 5);
    let server = serve(a.clone(), None, 10).await;
    let file = wanted(&server, "a.bin", &a);
    let signal = Arc::new(AtomicU8::new(GO));
    let (fetched, _) = run(std::slice::from_ref(&file), dir.path(), &signal).await;
    assert!(matches!(fetched, Fetched::Failed(_)));
    assert_eq!(received(&dir.path().join("m.partial"), &[file]), 0);
    assert!(!dir.path().join("m").exists());
}

#[tokio::test]
async fn pause_keeps_the_download_and_cancel_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let a = body(4000, 6);
    let server = serve(a.clone(), None, 0).await;
    let files = [wanted(&server, "a.bin", &a)];
    let signal = Arc::new(AtomicU8::new(PAUSE));
    let (paused, _) = run(&files, dir.path(), &signal).await;
    assert_eq!(paused, Fetched::Paused(0));
    signal.store(CANCEL, Ordering::SeqCst);
    let (cancelled, _) = run(&files, dir.path(), &signal).await;
    assert_eq!(cancelled, Fetched::Cancelled);
    assert!(!dir.path().join("m").exists());
}

#[test]
fn a_model_is_ready_only_with_its_revision_and_every_file_at_its_size() {
    let dir = tempfile::tempdir().unwrap();
    let key = ModelKey::SmolSmall;
    assert!(!is_ready(dir.path(), key));
    let folder = ready_folder(dir.path(), key);
    std::fs::create_dir_all(&folder).unwrap();
    for file in key.info().files {
        // Sparse: the sizes are real, the disk is not used.
        std::fs::File::create(folder.join(file.path))
            .unwrap()
            .set_len(file.bytes)
            .unwrap();
    }
    assert!(!is_ready(dir.path(), key), "no revision marker yet");
    std::fs::write(folder.join(MARKER), "an older revision").unwrap();
    assert!(!is_ready(dir.path(), key));
    std::fs::write(folder.join(MARKER), key.info().revision).unwrap();
    assert!(is_ready(dir.path(), key));
    std::fs::File::create(folder.join(key.info().files[0].path))
        .unwrap()
        .set_len(1)
        .unwrap();
    assert!(!is_ready(dir.path(), key), "a file of the wrong size");
}
