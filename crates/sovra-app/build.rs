//! Bakes the public Google desktop and GitHub client settings into binaries.
//! Microsoft setup belongs to each user and is saved through Connections instead.
//! Google/GitHub values come from the build environment or their gitignored env files.

use std::path::Path;

/// Each env file and the names it may set.
const FILES: [(&str, &[&str]); 2] = [
    (
        "google-client.env",
        &["SOVRA_GOOGLE_CLIENT_ID", "SOVRA_GOOGLE_CLIENT_SECRET"],
    ),
    ("github-client.env", &["SOVRA_GITHUB_CLIENT_ID"]),
];

#[expect(
    clippy::disallowed_methods,
    reason = "a build script reads its build environment once"
)]
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/macos/Info.plist.in");
        println!("cargo:rerun-if-changed={}", source.display());
        let output =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo supplies OUT_DIR"))
                .join("Sovra-Info.plist");
        let template = std::fs::read_to_string(source).expect("checked-in macOS metadata exists");
        std::fs::write(
            &output,
            template
                .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
                .replace(
                    "@SHORT_VERSION@",
                    env!("CARGO_PKG_VERSION")
                        .split(['-', '+'])
                        .next()
                        .expect("Cargo version has a numeric part"),
                )
                .replace("@ICON@", "DefaultApp.icns"),
        )
        .expect("Cargo output directory is writable");
        println!(
            "cargo:rustc-link-arg=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            output.display()
        );
    }

    for (name, keys) in FILES {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(name);
        println!("cargo:rerun-if-changed={}", file.display());
        let from_file = std::fs::read_to_string(&file).unwrap_or_default();
        for key in keys {
            println!("cargo:rerun-if-env-changed={key}");
            let value = std::env::var(key)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .or_else(|| lookup(&from_file, key));
            if let Some(value) = value {
                println!("cargo:rustc-env={key}={}", value.trim());
            }
        }
    }
}

/// `KEY=value` lines; `#` comments, blank lines and surrounding quotes are ignored.
fn lookup(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.trim().split_once('=')?;
        if name.trim().trim_start_matches("export ").trim() != key {
            return None;
        }
        let value = value.trim().trim_matches(['"', '\'']).trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}
