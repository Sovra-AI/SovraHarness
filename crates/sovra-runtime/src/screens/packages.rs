//! Downloads the libraries and fonts a screen uses, once, and keeps them on this
//! computer. The page is given the kept copy and never reaches the web itself.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine as _;
use sovra_core::screens::packages::{
    MAX_PACKAGE_BYTES, MAX_PACKAGES_BYTES, MAX_SCREEN_PACKAGES, PackageAddress, StyleParts,
    addresses, checksum, is_module, plain_font,
};
use sovra_core::screens::{PackageKind, ScreenPackage};

const MAX_FONT_BYTES: usize = 400 * 1024;

#[derive(Debug, Clone, Default)]
pub(super) struct Packages {
    /// Where copies are kept. Without it nothing is downloaded.
    pub(super) directory: Option<PathBuf>,
}

struct Reply {
    bytes: Vec<u8>,
    style: bool,
}

fn client() -> Result<reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    // A redirect could leave the library sites the address was checked against.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(40))
        .build()
        .map_err(|_| "The package downloader could not start.".to_owned())?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

async fn get(url: &str, limit: usize) -> Result<Reply, String> {
    let client = client()?;
    // One more try: a dropped connection would otherwise cost a screen its font for good.
    let sent = match client.get(url).send().await {
        Ok(response) => Ok(response),
        Err(_) => {
            tokio::time::sleep(Duration::from_millis(600)).await;
            client.get(url).send().await
        }
    };
    let mut response = sent.map_err(|_| format!("{url} could not be reached."))?;
    if !response.status().is_success() {
        return Err(format!(
            "{url} does not exist (answer {}). Check the package name and file.",
            response.status().as_u16()
        ));
    }
    let style = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.starts_with("text/css"));
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| format!("{url} stopped partway."))?
    {
        if bytes.len() + chunk.len() > limit {
            return Err(format!(
                "{url} is too large for a screen. Use a smaller build."
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Reply { bytes, style })
}

/// Settles which exact version a loose name means, so the screen stays the same later.
async fn pinned(address: PackageAddress) -> Result<PackageAddress, String> {
    if address.is_pinned() {
        return Ok(address);
    }
    let lookup = address
        .version_lookup()
        .ok_or("This package needs an exact version.")?;
    let reply = get(&lookup, 64 * 1024).await?;
    let version = serde_json::from_slice::<serde_json::Value>(&reply.bytes)
        .ok()
        .and_then(|answer| answer.get("version")?.as_str().map(str::to_owned))
        .filter(|version| sovra_core::screens::packages::exact(version))
        .ok_or_else(|| format!("{} has no such version.", address.url()))?;
    Ok(address.at(&version))
}

async fn text_at(url: &str) -> Result<(PackageKind, String), String> {
    let reply = get(url, MAX_PACKAGE_BYTES).await?;
    let text = String::from_utf8(reply.bytes)
        .map_err(|_| format!("{url} is not a script or stylesheet."))?;
    if !reply.style {
        if text.trim_start().starts_with('<') {
            return Err(format!("{url} is a web page, not a script or stylesheet."));
        }
        if is_module(&text) {
            return Err(format!(
                "{url} is a module, which cannot load here. Use the package's browser build, often in dist/ and named .umd.js, .global.js or .iife.js, or another package."
            ));
        }
        return Ok((PackageKind::Script, text));
    }
    let parts = StyleParts::read(&text, url);
    let fonts = futures::future::join_all(parts.fonts().into_iter().map(|font| async move {
        let reply = get(&font, MAX_FONT_BYTES).await.ok()?;
        Some((
            font,
            base64::engine::general_purpose::STANDARD.encode(reply.bytes),
        ))
    }))
    .await
    .into_iter()
    .flatten()
    .collect::<BTreeMap<_, _>>();
    Ok((
        PackageKind::Style,
        parts.sealed(|font| fonts.get(font).cloned()),
    ))
}

impl Packages {
    async fn fetch(&self, name: &str, address: PackageAddress) -> Result<ScreenPackage, String> {
        if self.directory.is_none() {
            return Err("Packages cannot be downloaded in this session.".into());
        }
        let plain = plain_font(&address);
        let address = match (pinned(address).await, plain) {
            (Ok(address), _) => address,
            (Err(_), Some(plain)) => pinned(plain).await?,
            (Err(error), None) => return Err(error),
        };
        let url = address.url();
        let (kind, text) = text_at(&url).await?;
        let sha256 = checksum(&text);
        self.keep(&sha256, &text).await;
        Ok(ScreenPackage {
            name: name.to_owned(),
            url,
            kind,
            sha256,
        })
    }

    /// Downloads what is wanted, keeping what the screen already has. `optional` names,
    /// such as a look's fonts, are left out when they cannot be had.
    pub(super) async fn gather(
        &self,
        wanted: &[String],
        optional: &[&str],
        have: &[ScreenPackage],
    ) -> Result<Vec<ScreenPackage>, String> {
        if wanted.len() > MAX_SCREEN_PACKAGES {
            return Err(format!("Use at most {MAX_SCREEN_PACKAGES} packages."));
        }
        let found = futures::future::join_all(wanted.iter().map(|name| async move {
            let kept: Vec<_> = have
                .iter()
                .filter(|old| old.name == *name)
                .cloned()
                .collect();
            if !kept.is_empty() {
                return Ok(kept);
            }
            let fetched = async {
                let mut all = Vec::new();
                for address in addresses(name)? {
                    all.push(self.fetch(name, address).await?);
                }
                Ok(all)
            }
            .await;
            match fetched {
                Err(error) if optional.contains(&name.as_str()) => {
                    tracing::warn!(%name, %error, "a screen opens without one of its fonts");
                    Ok(Vec::new())
                }
                fetched => fetched,
            }
        }))
        .await;
        let mut packages: Vec<ScreenPackage> = Vec::new();
        for package in found
            .into_iter()
            .collect::<Result<Vec<_>, String>>()?
            .into_iter()
            .flatten()
        {
            if !packages.iter().any(|known| known.sha256 == package.sha256) {
                packages.push(package);
            }
        }
        Ok(packages)
    }

    async fn keep(&self, sha256: &str, text: &str) {
        let Some(directory) = &self.directory else {
            return;
        };
        let (path, partial) = (
            directory.join(sha256),
            directory.join(format!("{sha256}.part")),
        );
        let kept = async {
            tokio::fs::create_dir_all(directory).await?;
            tokio::fs::write(&partial, text).await?;
            tokio::fs::rename(&partial, &path).await
        }
        .await;
        if let Err(error) = kept {
            tracing::warn!(%error, "a screen's package could not be kept; it is downloaded again next time");
        }
    }

    /// The text of every package, from this computer or downloaded again. Text that no
    /// longer matches what the screen was made with never runs.
    pub(super) async fn load(
        &self,
        packages: &[ScreenPackage],
    ) -> Result<BTreeMap<String, String>, String> {
        let mut files = BTreeMap::new();
        for package in packages {
            let kept = match &self.directory {
                Some(directory) => tokio::fs::read_to_string(directory.join(&package.sha256))
                    .await
                    .ok()
                    .filter(|text| checksum(&text) == package.sha256),
                None => None,
            };
            let text = if let Some(text) = kept {
                text
            } else if self.directory.is_none() {
                return Err("Packages cannot be downloaded in this session.".into());
            } else {
                // A saved screen can come from someone else, so its address is checked again.
                let checked = addresses(&package.url)?;
                let [address] = checked.as_slice() else {
                    return Err("This screen has a package address Sovra does not know.".into());
                };
                let (_, text) = text_at(&address.url()).await.map_err(|_| {
                    format!(
                        "This screen needs {} from the web. Check your connection and open it again.",
                        package.name
                    )
                })?;
                if checksum(&text) != package.sha256 {
                    return Err(format!(
                        "{} has changed on the web since this screen was made, so it was not used. Ask Sovra to update the screen.",
                        package.name
                    ));
                }
                self.keep(&package.sha256, &text).await;
                text
            };
            files.insert(package.sha256.clone(), text);
        }
        if files.values().map(String::len).sum::<usize>() > MAX_PACKAGES_BYTES {
            return Err("The packages are too large together. Use fewer or smaller ones.".into());
        }
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_kept_package_is_used_without_the_web_and_only_if_it_is_unchanged() {
        let folder = tempfile::tempdir().expect("folder");
        let packages = Packages {
            directory: Some(folder.path().join("screens")),
        };
        let package = ScreenPackage {
            name: "thing".into(),
            // Refused before any request, so a missing copy cannot reach the web here.
            url: "https://evil.example/thing.js".into(),
            kind: PackageKind::Script,
            sha256: checksum("var a"),
        };
        packages.keep(&package.sha256, "var a").await;
        let files = packages
            .load(std::slice::from_ref(&package))
            .await
            .expect("kept");
        assert_eq!(files[&package.sha256], "var a");
        std::fs::write(
            folder.path().join("screens").join(&package.sha256),
            "changed",
        )
        .expect("write");
        assert!(packages.load(&[package]).await.is_err());
    }

    #[tokio::test]
    async fn a_look_opens_without_its_font_but_a_named_package_must_exist() {
        let packages = Packages::default();
        let bad = "https://evil.example/x.js".to_owned();
        assert!(
            packages
                .gather(std::slice::from_ref(&bad), &[], &[])
                .await
                .is_err()
        );
        let left_out = packages
            .gather(std::slice::from_ref(&bad), &[bad.as_str()], &[])
            .await;
        assert_eq!(left_out, Ok(Vec::new()));
    }
}
