//! Fixed upstream builds and Linux dependencies, verified before unpacking.

use std::{
    fs::{self, File},
    io::{self, Read as _},
    path::{Component, Path, PathBuf},
    sync::{Arc, atomic::AtomicU8},
    time::Duration,
};

use crate::download::{self, Fetched, Wanted};

pub(super) const VERSION: &str = "8.4.13.1";
const MYSQL_CDN: &str = "https://cdn.mysql.com/Downloads/MySQL-8.4/";
const DEBIAN: &str = "https://deb.debian.org/debian/pool/main/";

#[derive(Clone, Copy)]
struct Library {
    package: &'static str,
    bytes: u64,
    sha256: &'static str,
    filename: &'static str,
    soname: &'static str,
}

const LINUX_LIBRARIES: &[Library] = &[
    Library {
        package: "liba/libaio/libaio1_0.3.113-4_amd64.deb",
        bytes: 13_360,
        sha256: "d1476e4beab3d85f8a7d31de94c27472711ed3ef399ce70708e24b259426125b",
        filename: "libaio.so.1.0.2",
        soname: "libaio.so.1",
    },
    Library {
        package: "n/numactl/libnuma1_2.0.16-1_amd64.deb",
        bytes: 20_964,
        sha256: "639e1ab6bd66ead40db8a22c332d7199679fa22db261cac34444eb8eb4c17dda",
        filename: "libnuma.so.1.0.0",
        soname: "libnuma.so.1",
    },
    Library {
        package: "n/ncurses/libncurses6_6.4-4_amd64.deb",
        bytes: 103_136,
        sha256: "72300f09f02669c06c99b641ea795d52300ec7eb65eaccddf7bc3b72934f0ef5",
        filename: "libncurses.so.6.4",
        soname: "libncurses.so.6",
    },
    Library {
        package: "n/ncurses/libtinfo6_6.4-4_amd64.deb",
        bytes: 331_352,
        sha256: "072d908f38f51090ca28ca5afa3b46b2957dc61fe35094c0b851426859a49a51",
        filename: "libtinfo.so.6.4",
        soname: "libtinfo.so.6",
    },
];

fn manifest() -> (Vec<Wanted>, &'static [Library]) {
    let (name, bytes, sha256, libraries) = if cfg!(target_os = "macos") {
        (
            "mysql-8.4.13.1-macos15-arm64.tar.gz",
            165_361_031,
            "037e10356421005ad693e62dba823912861f5949facfe7aeca56626d29e01b89",
            &[][..],
        )
    } else {
        (
            "mysql-8.4.13.1-linux-glibc2.28-x86_64-minimal.tar.xz",
            79_749_324,
            "88a70ec3dd9b55a79c0767b352022de95ff9b6ba7db439b6a7577544b4dce160",
            LINUX_LIBRARIES,
        )
    };
    let mut files = vec![Wanted {
        url: format!("{MYSQL_CDN}{name}"),
        name: name.into(),
        bytes,
        sha256: sha256.into(),
    }];
    files.extend(libraries.iter().map(|library| Wanted {
        url: format!("{DEBIAN}{}", library.package),
        name: library.soname.into(),
        bytes: library.bytes,
        sha256: library.sha256.into(),
    }));
    (files, libraries)
}

pub(super) async fn install(root: &Path) -> Result<PathBuf, String> {
    let installed = root.join(format!("mysql-{VERSION}"));
    if installed.join("bin/mysqld").is_file() && installed.join("bin/mysql").is_file() {
        return Ok(installed);
    }
    let (files, libraries) = manifest();
    let partial = root.join(format!("downloading-{VERSION}"));
    let verified = root.join(format!("verified-{VERSION}"));
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .https_only(true)
        .build()
        .map_err(|_| "Sovra couldn't start the MySQL download.")?;
    if !verified.is_dir() {
        match download::fetch(
            &http,
            &files,
            VERSION,
            &partial,
            &verified,
            &Arc::new(AtomicU8::new(download::GO)),
            &|_| {},
        )
        .await
        {
            Fetched::Done => {}
            Fetched::Failed(error) => return Err(error.replace("model", "MySQL installer")),
            Fetched::Paused(_) | Fetched::Cancelled => {
                return Err("MySQL setup stopped. Try again.".into());
            }
        }
    }
    let root = root.to_owned();
    let destination = installed.clone();
    tokio::task::spawn_blocking(move || unpack(&root, &verified, &files, libraries, &destination))
        .await
        .map_err(|_| "MySQL setup stopped. Try again.")?
        .map_err(
            |_| "Sovra couldn't unpack MySQL. Check that the disk has free space and try again.",
        )?;
    Ok(installed)
}

fn unpack(
    root: &Path,
    verified: &Path,
    files: &[Wanted],
    libraries: &[Library],
    installed: &Path,
) -> io::Result<()> {
    let stage = tempfile::tempdir_in(root)?;
    let archive = File::open(verified.join(&files[0].name))?;
    if cfg!(target_os = "macos") {
        extract_tar(flate2::read::GzDecoder::new(archive), stage.path())?;
    } else {
        extract_tar(lzma_rust2::XzReader::new(archive, false), stage.path())?;
    }
    if !libraries.is_empty() {
        let private = stage.path().join("lib/sovra");
        fs::create_dir_all(&private)?;
        for library in libraries {
            let archive = fs::read(verified.join(library.soname))?;
            let data = deb_data(&archive)?;
            let mut tar = tar::Archive::new(lzma_rust2::XzReader::new(data, false));
            let mut found = false;
            for entry in tar.entries()? {
                let mut entry = entry?;
                if entry.header().entry_type().is_file()
                    && entry
                        .path()?
                        .file_name()
                        .is_some_and(|name| name == library.filename)
                {
                    entry.unpack(private.join(library.soname))?;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(invalid_archive());
            }
        }
    }
    if !(stage.path().join("bin/mysqld").is_file() && stage.path().join("bin/mysql").is_file()) {
        return Err(invalid_archive());
    }
    fs::rename(stage.path(), installed)?;
    // The installed directory is independent of the archive after the rename.
    let _ = fs::remove_dir_all(verified);
    Ok(())
}

fn extract_tar(reader: impl io::Read, destination: &Path) -> io::Result<()> {
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            // MySQL's client library symlinks are for application developers.
            continue;
        }
        let path = entry.path()?;
        let mut components = path.components();
        if !matches!(components.next(), Some(Component::Normal(_)))
            || !components
                .clone()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(invalid_archive());
        }
        let output = destination.join(components.as_path());
        let parent = output.parent().ok_or_else(invalid_archive)?;
        fs::create_dir_all(parent)?;
        entry.unpack(output)?;
    }
    Ok(())
}

/// Debian packages are ar archives. Only the pinned package's data member is used.
fn deb_data(mut bytes: &[u8]) -> io::Result<&[u8]> {
    let mut magic = [0; 8];
    bytes.read_exact(&mut magic)?;
    if &magic != b"!<arch>\n" {
        return Err(invalid_archive());
    }
    while let Some((header, rest)) = bytes.split_at_checked(60) {
        let size = std::str::from_utf8(&header[48..58])
            .ok()
            .and_then(|size| size.trim().parse::<usize>().ok())
            .ok_or_else(invalid_archive)?;
        let (data, rest) = rest.split_at_checked(size).ok_or_else(invalid_archive)?;
        if header[..16].starts_with(b"data.tar.xz ") {
            return Ok(data);
        }
        bytes = rest.get(size % 2..).ok_or_else(invalid_archive)?;
    }
    Err(invalid_archive())
}

fn invalid_archive() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unexpected database archive")
}
