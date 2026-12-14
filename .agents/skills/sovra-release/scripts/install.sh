#!/usr/bin/env bash
set -euo pipefail

skill_source="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
user_home="${HOME:?HOME must be set for user skill installation}"
marker="SOVRA_RELEASE_SKILL_MANAGED"

destinations=(
  "$user_home/.agents/skills/sovra-release"
  "$user_home/.claude/skills/sovra-release"
  "$user_home/.grok/skills/sovra-release"
)

# Codex discovers shared user skills from ~/.agents/skills. Copying the same
# skill into ~/.codex/skills makes it appear twice in Codex's skill list.
codex_destination="$user_home/.codex/skills/sovra-release"
if [[ -f "$codex_destination/$marker" ]]; then
  rm -rf -- "$codex_destination"
fi

for destination in "${destinations[@]}"; do
  if [[ -e "$destination" && ! -f "$destination/$marker" ]]; then
    echo "Refusing to overwrite an existing skill without the Sovra marker: $destination" >&2
    exit 1
  fi
done

for destination in "${destinations[@]}"; do
  mkdir -p "$(dirname -- "$destination")"
  if [[ ! -e "$destination" ]]; then
    mkdir -- "$destination"
  fi
  cp -a "$skill_source/." "$destination/"
  printf '%s\n' 'Installed by SovraHarness .agents/skills/sovra-release' > "$destination/$marker"
  echo "Installed /sovra-release at $destination"
done
