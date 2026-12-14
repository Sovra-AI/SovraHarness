#!/usr/bin/env python3
"""Rehearse a real Sovra update on a throwaway Mac, the way a person meets one.

1. Package the given Sovra executable with Velopack twice: version A to install,
   version A+1 published to a local feed (`SOVRA_UPDATE_FEED`).
2. Install A from its portable package, put a file in Sovra's data folder, start it.
3. Wait for the bell's release item for A+1 and the Update pill (through
   Development mode, which a debug build with SOVRA_DEV=1 turns on).
4. Click Update once. Sovra must close the normal way; Velopack's own updater must
   swap the app to A+1 and open it again.
5. Check the reopened app runs A+1, the person's data is all still there, and the
   release item is gone.

Only for disposable machines (CI): the reopened app uses the account's real home.
Usage: update_rehearsal.py <path to a debug sovra executable>
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

PACK_ID = "SovraHarnessUpdateTest"
CHANNEL = "osx"
MARKER = "rehearsal-marker.txt"


def say(message: str) -> None:
    print(f"[rehearsal] {message}", flush=True)


def fail(message: str) -> None:
    print(f"::error::{message}", flush=True)
    sys.exit(1)


def wait_until(what: str, seconds: float, check):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        found = check()
        if found:
            return found
        time.sleep(2)
    fail(f"timed out after {seconds:.0f}s waiting for {what}")


def workspace_version(root: Path) -> str:
    text = (root / "Cargo.toml").read_text()
    section = text.split("[workspace.package]", 1)[1]
    match = re.search(r'^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"', section, re.M)
    if not match:
        fail("no workspace version in Cargo.toml")
    return ".".join(match.groups())


def pack(vpk: str, stage: Path, version: str, output: Path) -> None:
    subprocess.run(
        [vpk, "pack", "--packId", PACK_ID, "--packVersion", version,
         "--packDir", str(stage), "--mainExe", "sovra", "--channel", CHANNEL,
         "--outputDir", str(output)],
        check=True,
    )


class Bridge:
    """A Development-mode MCP client over `sovra --development-mcp`'s stdio."""

    def __init__(self, sovra: Path):
        self.process = subprocess.Popen(
            [str(sovra), "--development-mcp"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        )
        self.next_id = 0
        self.request("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "update-rehearsal", "version": "1"},
        })
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message: dict) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def request(self, method: str, params: dict) -> dict:
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        assert self.process.stdout is not None
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise RuntimeError("the development bridge closed")
            reply = json.loads(line)
            if reply.get("id") == self.next_id:
                if "error" in reply:
                    raise RuntimeError(reply["error"])
                return reply["result"]

    def tool(self, name: str, arguments: dict) -> dict | None:
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        if result.get("isError"):
            return None
        return result.get("structuredContent")

    def elements(self) -> list[dict]:
        view = self.tool("sovra_inspect", {})
        return (view or {}).get("elements", [])

    def close(self) -> None:
        self.process.terminate()
        self.process.wait(timeout=10)


def manifest_version(app: Path) -> str | None:
    for path in (app / "Contents/MacOS/sq.version", app / "Contents/Resources/sq.version"):
        if path.exists():
            match = re.search(r"<version>([^<]+)</version>", path.read_text())
            if match:
                return match.group(1)
    return None


def running(app: Path) -> list[int]:
    found = subprocess.run(
        ["pgrep", "-f", str(app / "Contents/MacOS/sovra")],
        capture_output=True, text=True,
    ).stdout.split()
    return [int(pid) for pid in found if int(pid) != os.getpid()]


def inbox(data: Path) -> dict:
    path = data / "notifications" / "inbox.json"
    return json.loads(path.read_text()) if path.exists() else {}


def update_item(data: Path) -> dict | None:
    return next((item for item in inbox(data).get("items", []) if item.get("key") == "update"), None)


def main() -> None:
    if sys.platform != "darwin":
        fail("this rehearsal installs a macOS package")
    built = Path(sys.argv[1]).resolve()
    root = Path(__file__).resolve().parents[2]
    work = Path(os.environ.get("RUNNER_TEMP", "/tmp")) / "update-rehearsal"
    report = work / "report"
    shutil.rmtree(work, ignore_errors=True)
    report.mkdir(parents=True)
    vpk = shutil.which("vpk") or str(Path.home() / ".dotnet/tools/vpk")

    major, minor, patch = (int(part) for part in workspace_version(root).split("."))
    older, newer = f"{major}.{minor}.{patch}", f"{major}.{minor}.{patch + 1}"
    say(f"installing {older}, publishing {newer}")

    stage = work / "stage"
    stage.mkdir()
    shutil.copy2(built, stage / "sovra")
    pack(vpk, stage, older, work / "out-older")
    feed = work / "feed"
    pack(vpk, stage, newer, feed)

    portable = next((work / "out-older").glob("*Portable.zip"), None)
    if portable is None:
        fail("vpk produced no portable package")
    install = work / "install"
    install.mkdir()
    subprocess.run(["ditto", "-x", "-k", str(portable), str(install)], check=True)
    app = next(install.glob("*.app"))
    sovra = app / "Contents/MacOS/sovra"
    if manifest_version(app) != older:
        fail(f"installed {manifest_version(app)}, expected {older}")

    data = Path.home() / "Library/Application Support/com.Sovra.SovraHarness"
    if data.exists():
        fail(f"{data} already exists; run only on a fresh machine")
    data.mkdir(parents=True)
    (data / MARKER).write_text("a person's file, kept across the update\n")

    env = dict(os.environ, SOVRA_DEV="1", SOVRA_UPDATE_FEED=str(feed))
    log = open(report / "first-run.log", "w")
    first = subprocess.Popen([str(sovra)], env=env, stdout=log, stderr=subprocess.STDOUT)
    say(f"started {older} as pid {first.pid}")

    bridge = wait_until("Development mode", 180, lambda: _try_bridge(sovra))
    label = f"Sovra {newer} is ready. Click to restart and update."

    def pill():
        for element in bridge.elements():
            if element.get("label") == label and element.get("visible"):
                return element
        return None

    found = wait_until("the Update pill", 600, pill)
    item = update_item(data)
    # The pill above is the ready control. The saved item uses one title from the
    # first moment the release is known, so it does not say "ready".
    action = (item or {}).get("action") or {}
    if (
        not item
        or item.get("read")
        or item.get("title") != "A new version of Sovra is released"
        or action.get("version") != newer
    ):
        fail(f"the bell's saved list has no unread release item for {newer}: {item}")
    bell = next((e for e in bridge.elements() if str(e.get("label", "")).startswith("Notifications")), None)
    say(f"bell says {bell and bell.get('label')!r}; clicking Update")
    if bridge.tool("sovra_click", {"target": found["target"]}) is None:
        fail("the Update click was refused")
    bridge.close()

    try:
        first.wait(timeout=90)
    except subprocess.TimeoutExpired:
        fail("Sovra did not close after Update was clicked")
    log.close()
    say(f"{older} closed with code {first.returncode}")

    wait_until(f"the app to become {newer}", 180, lambda: manifest_version(app) == newer)
    reopened = wait_until("Sovra to open again by itself", 180, lambda: running(app))
    say(f"{newer} reopened as pid {reopened}")

    if (data / MARKER).read_text() != "a person's file, kept across the update\n":
        fail("the person's file changed")
    if not (data / "memory").exists():
        fail("the memory store is gone")
    wait_until("the release item to go", 120, lambda: update_item(data) is None)

    logs = "".join(path.read_text(errors="replace") for path in (data / "logs").glob("*"))
    (report / "sovra.log").write_text(logs)
    if logs.count("starting SovraHarness") < 2:
        fail("the log does not show both starts")
    for bad in ("panicked", "unsupported memory schema"):
        if bad in logs:
            fail(f"the log says {bad!r}")

    for pid in running(app):
        os.kill(pid, 15)
    say("passed: one click installed the new version, Sovra reopened, nothing was lost")


def _try_bridge(sovra: Path):
    try:
        bridge = Bridge(sovra)
        if bridge.elements():
            return bridge
        bridge.close()
    except Exception as error:  # the endpoint is not up yet
        say(f"waiting for Development mode: {error}")
    return None


if __name__ == "__main__":
    main()
