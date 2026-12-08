//! Enables the bundled model only when `cargo xtask fetch-embedder` has produced it.
//!
//! A build without the model still compiles, so a fresh checkout and the lint jobs need
//! no download. A build that is going to be shipped sets `SOVRA_REQUIRE_EMBEDDER`, and
//! then a missing model stops the build instead of shipping an app without it.

use std::path::Path;

const ASSETS: [&str; 2] = ["assets/model/vocab.txt", "assets/model/embeddings.bin"];
const REQUIRE: &str = "SOVRA_REQUIRE_EMBEDDER";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(sovra_embed_bundled)");
    for asset in ASSETS {
        println!("cargo::rerun-if-changed={asset}");
    }
    println!("cargo::rerun-if-changed=assets/model");
    println!("cargo::rerun-if-env-changed={REQUIRE}");
    if ASSETS.iter().all(|asset| Path::new(asset).is_file()) {
        println!("cargo::rustc-cfg=sovra_embed_bundled");
        return;
    }
    let required = std::env::var_os(REQUIRE).is_some_and(|value| !value.is_empty() && value != "0");
    assert!(
        !required,
        "sovra-embed: {REQUIRE} is set but the model is missing; run `cargo xtask fetch-embedder` first"
    );
    println!(
        "cargo::warning=sovra-embed: model missing, so this build has no built-in search helper; \
         run `cargo xtask fetch-embedder`"
    );
}
