//! Where Sovra's own memory comes from on Linux.
//!
//! The system's allocator there keeps a pool for almost every thread, and a pool
//! hands memory back only from its end. Sovra has around a hundred threads and
//! reads files, chats and AI models in large pieces, so after some hours it held
//! gigabytes it no longer used. This one shares four pools between all threads
//! and gives freed memory back to the computer after a second. How it behaves is
//! set where it is built, in `.cargo/config.toml`, because it starts before
//! `main` does.
//!
//! Only memory asked for by Rust code goes through it. System libraries and
//! graphics drivers keep the system's allocator, so nothing they hand each other
//! can be freed by the wrong one. macOS and Windows keep the system's allocator:
//! this was measured on Linux only.

#[global_allocator]
static MEMORY: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::sync::{Arc, Barrier, mpsc};
    use std::time::{Duration, Instant};

    const THREADS: usize = 32;
    const PIECES: usize = 256;
    const PIECE: usize = 64 * 1024;

    /// Memory of its own this process has in use, in megabytes.
    fn held() -> usize {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|line| line.starts_with("RssAnon:"));
        let kilobytes = line.unwrap().split_whitespace().nth(1).unwrap();
        kilobytes.parse::<usize>().unwrap() / 1024
    }

    #[test]
    fn freed_memory_goes_back_while_its_threads_stay_open() {
        // One large block freed makes the system's allocator keep more from then on,
        // which is what happens in Sovra within its first minute.
        drop(black_box(vec![1_u8; 30 * 1024 * 1024]));
        let before = held();
        let full = Arc::new(Barrier::new(THREADS + 1));
        let counted = Arc::new(Barrier::new(THREADS + 1));
        let (freed, all_freed) = mpsc::channel();
        let threads: Vec<_> = (0..THREADS)
            .map(|_| {
                let (full, counted, freed) =
                    (Arc::clone(&full), Arc::clone(&counted), freed.clone());
                let (close, closed) = mpsc::channel::<()>();
                let thread = std::thread::spawn(move || {
                    let pieces: Vec<_> = (0..PIECES).map(|_| vec![1_u8; PIECE]).collect();
                    // A small piece at the end keeps the system's pool from shrinking.
                    let last = black_box(vec![1_u8; 1024]);
                    full.wait();
                    counted.wait();
                    drop(black_box(pieces));
                    freed.send(()).unwrap();
                    // Open and idle, as the engine's threads are between two tasks.
                    let _ = closed.recv();
                    drop(last);
                });
                (close, thread)
            })
            .collect();
        full.wait();
        let used = held();
        counted.wait();
        for _ in 0..THREADS {
            all_freed.recv().unwrap();
        }

        let since = Instant::now();
        let mut left = held();
        while left > before + 64 && since.elapsed() < Duration::from_secs(20) {
            let _ = all_freed.recv_timeout(Duration::from_millis(100));
            left = held();
        }
        for (close, thread) in threads {
            drop(close);
            thread.join().unwrap();
        }
        assert!(used > before + 400, "{before} MB before, {used} MB in use");
        assert!(
            left <= before + 64,
            "{before} MB before, {used} MB in use, still {left} MB after freeing it"
        );
    }
}
