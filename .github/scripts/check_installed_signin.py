"""Exercise the installed desktop and its sign-in companion on disposable CI runners."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def exactly_one(paths, description):
    matches = list(paths)
    if len(matches) != 1:
        raise ValueError(f"Expected one {description}, found {len(matches)}")
    return matches[0]


def check(dist, scratch):
    if sys.platform == "darwin":
        package = exactly_one(dist.glob("*-Setup.pkg"), "macOS installer")
        if os.environ.get("HAS_MAC_SIGNING") == "true":
            subprocess.run(["spctl", "--assess", "--type", "install", package], check=True)
        subprocess.run(["sudo", "installer", "-pkg", package, "-target", "/"], check=True, timeout=180)
        host = exactly_one(Path("/Applications").glob("*.app/Contents/MacOS/sovra"), "installed desktop")
        if os.environ.get("HAS_MAC_SIGNING") == "true":
            subprocess.run(["codesign", "--verify", "--deep", "--strict", host.parents[2]], check=True)
        companion = host.parent / "sovra-auth.app/Contents/MacOS/sovra-auth"
    elif os.name == "nt":
        package = exactly_one(dist.glob("*-Setup.exe"), "Windows installer")
        log = scratch / "setup.log"
        try:
            subprocess.run([package, "--silent", "--verbose", "--log", log],
                           check=True, timeout=900)
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            if log.exists():
                with log.open("rb") as stream:
                    stream.seek(max(0, log.stat().st_size - 16384))
                    print(stream.read().decode("utf-8", errors="replace"), file=sys.stderr)
            raise
        host = Path(os.environ["LOCALAPPDATA"]) / "SovraHarness/current/sovra.exe"
        companion = host.parent / "sovra-auth/sovra-auth.exe"
    else:
        image = exactly_one(dist.glob("*.AppImage"), "AppImage")
        subprocess.run([image, "--appimage-extract"], cwd=scratch, stdout=subprocess.DEVNULL,
                       check=True, timeout=180)
        host = exactly_one((scratch / "squashfs-root").rglob("sovra"), "packaged desktop")
        companion = host.parent / "sovra-auth/sovra-auth"

    env = os.environ.copy()
    for key in ("PYTHONPATH", "PYTHONHOME", "SOVRA_DEV"):
        env.pop(key, None)
    def run(args, **kwargs):
        return subprocess.run(args, cwd=scratch, env=env, capture_output=True,
                              text=True, timeout=30, **kwargs)

    desktop = run([host, "--code-headless"])
    if desktop.returncode != 2 or "--code-headless" not in desktop.stderr:
        raise ValueError("The installed desktop failed its startup check")
    status = run([companion, "status"], check=True)
    if json.loads(status.stdout).get("mode") != "local":
        raise ValueError("The installed companion failed its local status check")
    response = run([companion, "host"], input="{}\n", check=True)
    if json.loads(response.stdout).get("event") != "failed":
        raise ValueError("The installed companion failed its private protocol check")
    print("Packaged desktop starts and its adjacent sign-in companion answers the native protocol.")


if __name__ == "__main__":
    # This installs into the disposable runner. Never run against a developer's installed copy.
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise SystemExit("Use a disposable GitHub-hosted runner for installer verification.")
    with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
