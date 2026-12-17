#!/usr/bin/env bash
# Build Sovra from source on a Mac with an Apple chip, with one command.
#
#   From a checkout:   ./scripts/build-macos.sh
#   On a new computer: curl -fsSL https://raw.githubusercontent.com/Sovra-AI/SovraHarness/main/scripts/build-macos.sh | bash
#
# Installs what is missing (Xcode command-line tools, Rust), downloads the source
# if needed, builds the release app and prints where it is. Safe to run again.
set -euo pipefail

REPO_URL="https://github.com/Sovra-AI/SovraHarness.git"
CHECKOUT="${SOVRA_SOURCE_DIR:-$HOME/SovraHarness}"

say() { printf '\n==> %s\n' "$*"; }
fail() { printf '\nSovra could not be built: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Darwin" ] || fail "this script is for macOS. Use build-linux.sh or build-windows.ps1."
[ "$(uname -m)" = "arm64" ] || fail "Sovra builds for Macs with an Apple chip (this Mac is $(uname -m))."

if ! xcode-select -p >/dev/null 2>&1; then
  say "Installing Xcode command-line tools"
  xcode-select --install || true
  fail "finish the Xcode command-line tools installer that just opened, then run this command again."
fi

here="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" 2>/dev/null && pwd || true)"
if [ -n "$here" ] && [ -f "$here/../Cargo.toml" ] && grep -q 'sovra-app' "$here/../Cargo.toml" 2>/dev/null; then
  ROOT="$(cd "$here/.." && pwd)"
else
  ROOT="$CHECKOUT"
fi

if [ ! -f "$ROOT/Cargo.toml" ]; then
  say "Downloading the Sovra source to $ROOT"
  git clone --depth 1 "$REPO_URL" "$ROOT"
elif [ "$ROOT" = "$CHECKOUT" ] && [ -z "$(git -C "$ROOT" status --porcelain 2>/dev/null)" ]; then
  say "Updating the Sovra source in $ROOT"
  git -C "$ROOT" pull --ff-only || say "Could not update; building the source already there"
fi

if ! command -v cargo >/dev/null && [ ! -x "$HOME/.cargo/bin/cargo" ]; then
  say "Installing Rust"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
fi
export PATH="$HOME/.cargo/bin:$PATH"

cd "$ROOT"
say "Installing the Rust version Sovra uses"
rustup toolchain install "$(grep -m1 '^channel' rust-toolchain.toml | cut -d'"' -f2)" --profile minimal --target wasm32-unknown-unknown
say "Downloading the built-in search helper (optional)"
cargo xtask fetch-embedder || say "Skipped: Sovra still works, but search by meaning is off. Run 'cargo xtask fetch-embedder' later."

say "Building Sovra $(grep -m1 '^version' Cargo.toml | cut -d'"' -f2). The first build takes 20-60 minutes."
cargo build --release --locked -p sovra-app

app="$ROOT/target/release/sovra"
[ -x "$app" ] || fail "the build finished but $app is missing."
say "Done. Start Sovra with:"
printf '    %s\n\n' "$app"
