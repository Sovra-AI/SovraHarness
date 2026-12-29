#!/usr/bin/env bash
set -euo pipefail

# Compatibility entry point for the source checkout. Keep every client's
# managed copies and links consistent with the cross-platform installer.
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../../.." && pwd -P)"
if [[ ! -f "$root/scripts/install_pr_watchers.py" || ! -f "$root/xtask/src/release.rs" ]]; then
  echo "From trusted SovraHarness main run python3 scripts/install_pr_watchers.py --release-only." >&2
  exit 1
fi
exec python3 "$root/scripts/install_pr_watchers.py" --release-only
