#!/usr/bin/env bash
# Build Sovra from source on Linux (Ubuntu/Debian, 64-bit) with one command.
#
#   From a checkout:   ./scripts/build-linux.sh
#   On a new computer: curl -fsSL https://raw.githubusercontent.com/Sovra-AI/SovraHarness/main/scripts/build-linux.sh | bash
#
# Installs what is missing (system libraries, git, Rust), downloads the source if
# needed, builds the release app and prints where it is. Safe to run again: it
# skips what is already there and updates an existing download.
set -euo pipefail

REPO_URL="https://github.com/Sovra-AI/SovraHarness.git"
CHECKOUT="${SOVRA_SOURCE_DIR:-$HOME/SovraHarness}"

say() { printf '\n==> %s\n' "$*"; }
fail() { printf '\nSovra could not be built: %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = "Linux" ] || fail "this script is for Linux. Use build-macos.sh or build-windows.ps1."
[ "$(uname -m)" = "x86_64" ] || fail "Sovra builds for 64-bit Intel/AMD Linux (this computer is $(uname -m))."
command -v apt-get >/dev/null || fail "this script needs apt (Ubuntu or Debian). On another distribution, install the packages listed in scripts/install-linux-deps.sh, then run: cargo build --release --locked -p sovra-app"

# Run from inside a checkout when there is one; otherwise use (or download) $CHECKOUT.
here="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" 2>/dev/null && pwd || true)"
if [ -n "$here" ] && [ -f "$here/../Cargo.toml" ] && grep -q 'sovra-app' "$here/../Cargo.toml" 2>/dev/null; then
  ROOT="$(cd "$here/.." && pwd)"
else
  ROOT="$CHECKOUT"
fi

packages=(git curl ca-certificates build-essential pkg-config
  gcc g++ clang libfontconfig-dev libwayland-dev libxkbcommon-x11-dev libx11-xcb-dev
  libzstd-dev libasound2-dev libvulkan1 mesa-vulkan-drivers libwebkit2gtk-4.1-dev)
missing=()
for package in "${packages[@]}"; do
  dpkg -s "$package" >/dev/null 2>&1 || missing+=("$package")
done
if [ "${#missing[@]}" -gt 0 ]; then
  say "Installing system libraries: ${missing[*]} (your password may be asked)"
  sudo apt-get update
  sudo apt-get install -y "${missing[@]}"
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
