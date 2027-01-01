#!/usr/bin/env bash
# System libraries for GPUI and the approved plugin workspace's WebKitGTK view.
set -euo pipefail
sudo apt-get update
sudo apt-get install -y \
  gcc g++ make clang libfontconfig-dev libwayland-dev libxkbcommon-x11-dev libx11-xcb-dev \
  libzstd-dev libasound2-dev libvulkan1 mesa-vulkan-drivers libwebkit2gtk-4.1-dev
