#!/usr/bin/env python3
"""Render the same versioned microphone purpose string used by the raw executable."""
import pathlib
import re
import sys

version, destination = sys.argv[1:]
if not re.fullmatch(r"\d+\.\d+\.\d+(?:[-+][A-Za-z0-9.-]+)?", version):
    raise SystemExit("Expected the package's semantic version")
root = pathlib.Path(__file__).resolve().parent.parent
template = (root / "packaging/macos/Info.plist.in").read_text()
icon = "icon.icns" if (root / "packaging/macos/icon.icns").is_file() else "DefaultApp.icns"
short_version = re.split(r"[-+]", version, maxsplit=1)[0]
pathlib.Path(destination).write_text(
    template.replace("@VERSION@", version).replace("@SHORT_VERSION@", short_version).replace("@ICON@", icon)
)
