# SovraHarness command runner (delegates to `cargo xtask`).

# One-shot debug build + launch (re-run yourself to reload; no auto-reload)
default: dev

# Install pinned CI tools (deny, nextest, shear)
setup:
    cargo xtask setup

# One-shot debug build + launch in development mode. Pass --second for another window.
[positional-arguments]
dev *args:
    cargo xtask dev "$@"

# Build the native release executable for this computer. Pass --debug for a debug build.
[positional-arguments]
build *args:
    cargo xtask build native "$@"

# Build on macOS
[positional-arguments]
build-mac *args:
    cargo xtask build mac "$@"

# Build on Linux
[positional-arguments]
build-linux *args:
    cargo xtask build linux "$@"

# Build on Windows
[positional-arguments]
build-windows *args:
    cargo xtask build windows "$@"

# Run the desktop app (debug build, without SOVRA_DEV)
run:
    cargo xtask run

# Code checks without building binaries; `just ci --full` adds the plugin build and every test
ci *args:
    cargo xtask ci {{args}}

# Auto-fix fmt + clippy warnings
fix:
    cargo xtask fix

# Enforce crate layering rules
check-deps:
    cargo xtask check-deps

# Enforce UI colour boundary and single SVG brand asset
check-styles:
    cargo xtask check-styles

# Enforce README mermaid graphs and that docs markdown links resolve
check-docs:
    cargo xtask check-docs

# Report Cargo target disk use (passthrough: status / reclaim / flags)
clean-cache *args:
    cargo xtask clean-cache {{args}}

# Clear reclaimable Cargo build caches (refuses while cargo xtask dev holds the lock)
clear-cache *args:
    cargo xtask clean-cache reclaim {{args}}

# Free Rust build-cache space using the same guarded cleanup
alias free-cache := clear-cache

# Say whether a release is due, and what the next version is
release-status:
    cargo xtask release-status

# Prepare the release commit: version, lockfile and changelog (patch|minor|major, --dry-run)
release *args:
    cargo xtask release {{args}}

# Release build + Velopack packaging
dist:
    cargo xtask dist
