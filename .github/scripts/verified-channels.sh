#!/bin/sh
# Channels whose official installer may be uploaded.
# A channel counts only when this run wrote dist-<channel>/signature-verified.
# Prints one of: osx, win, linux. Exits 0 when at least one channel is verified
# and 1 when none are, so a missing signature skips that platform only.
set -eu
root="${1:?artifact root}"
found=0
for channel in osx win linux; do
  if [ -f "$root/dist-$channel/signature-verified" ]; then
    printf '%s\n' "$channel"
    found=1
  fi
done
if [ "$found" -eq 1 ]; then
  exit 0
fi
exit 1
