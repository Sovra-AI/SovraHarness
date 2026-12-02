//! Synthetic project IO, with fixtures outside the checkout and setup excluded
//! from measurements. No developer documents or network services are accessed.

use std::{hint::black_box, time::Duration};

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use sovra_core::code::{PathPattern, ProjectFiles};
use sovra_files::LocalProjectFiles;

#[path = "support/serial_search.rs"]
mod serial_search;

struct Project {
    _directory: tempfile::TempDir,
    root: String,
    files: LocalProjectFiles,
}

fn project(count: usize) -> Project {
    let directory = tempfile::tempdir().expect("fixture directory");
    let root = directory.path().join("project");
    std::fs::create_dir_all(root.join("ignored")).expect("fixture folders");
    std::fs::write(root.join(".gitignore"), "ignored/\n").expect("ignore file");
    for index in 0..count {
        let folder = root.join(format!("src/group-{:03}", index / 100));
        std::fs::create_dir_all(&folder).expect("fixture folder");
        let text = format!(
            "{}\n{}\n",
            "let café = 1;\n".repeat(32),
            if index + 1 == count {
                "UNIQUE_NEEDLE"
            } else {
                "ordinary"
            }
        );
        std::fs::write(folder.join(format!("file-{index:05}.rs")), text).expect("fixture source");
        std::fs::write(
            root.join(format!("ignored/file-{index:05}.rs")),
            "ignored UNIQUE_NEEDLE",
        )
        .expect("ignored source");
    }
    let root = std::fs::canonicalize(root)
        .expect("canonical fixture")
        .to_string_lossy()
        .into_owned();
    Project {
        root,
        files: LocalProjectFiles::new(directory.path().join("snapshots")),
        _directory: directory,
    }
}

fn project_io(c: &mut Criterion) {
    let mut group = c.benchmark_group("project_io");
    let visible = |_: &str| true;
    let rust = [PathPattern::new("**/*.rs").expect("fixture pattern")];
    let missing = [PathPattern::new("**/missing.rs").expect("fixture pattern")];
    for count in [100, 5_000] {
        let p = project(count);
        group.bench_function(BenchmarkId::new("glob_miss", count), |b| {
            b.iter(|| black_box(p.files.glob(&p.root, "", &missing, &visible).expect("glob")));
        });
        for (name, pattern) in [("grep_sparse", "UNIQUE_NEEDLE"), ("grep_dense", "café")] {
            group.bench_function(BenchmarkId::new(name, count), |b| {
                b.iter(|| {
                    black_box(
                        p.files
                            .grep(&p.root, "", pattern, &rust, &visible)
                            .expect("grep"),
                    )
                });
            });
        }
        if count == 100 {
            let path = "read-write.txt";
            let before = "a".repeat(32 * 1024);
            let after = "b".repeat(32 * 1024);
            p.files
                .write(&p.root, path, before.as_bytes())
                .expect("seed write");
            group.bench_function("read_32kb", |b| {
                b.iter(|| black_box(p.files.read_text(&p.root, path).expect("read")));
            });
            let mut original = true;
            group.bench_function("checked_write_32kb", |b| {
                b.iter(|| {
                    let (expected, next) = if original {
                        (&before, &after)
                    } else {
                        (&after, &before)
                    };
                    let snapshot = p
                        .files
                        .write_text_checked(&p.root, path, Some(expected), next, true)
                        .expect("checked write");
                    original = !original;
                    black_box(snapshot)
                });
            });
        }
    }
    group.finish();
}

fn same_build(c: &mut Criterion) {
    let mut group = c.benchmark_group("project_io_same_build");
    let include = [PathPattern::new("**/*.rs").expect("fixture pattern")];
    for count in [100, 5_000] {
        let p = project(count);
        for (name, pattern) in [("sparse", "UNIQUE_NEEDLE"), ("dense", "café")] {
            let expected = serial_search::grep(&p.root, pattern, &include);
            let actual = p
                .files
                .grep(&p.root, "", pattern, &include, &|_| true)
                .expect("fixture search");
            assert_eq!(actual, expected, "reference must return identical results");
            group.bench_function(BenchmarkId::new(format!("{name}/serial"), count), |b| {
                b.iter(|| black_box(serial_search::grep(&p.root, pattern, &include)));
            });
            group.bench_function(BenchmarkId::new(format!("{name}/current"), count), |b| {
                b.iter(|| {
                    black_box(
                        p.files
                            .grep(&p.root, "", pattern, &include, &|_| true)
                            .expect("search"),
                    )
                });
            });
        }
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(20).warm_up_time(Duration::from_secs(1)).measurement_time(Duration::from_secs(3));
    targets = project_io, same_build
}
criterion_main!(benches);
