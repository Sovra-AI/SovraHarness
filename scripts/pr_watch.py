#!/usr/bin/env python3
"""Wait for one PR and resume only after verifying its merge on main."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

REPOS = {"android": "SovraAndroid", "ios": "SovraiOSNative", "harness": "SovraHarness"}
INTERVAL = 30
ROOT = Path.home() / ".local" / "state" / "sovra-pr-watch"


def write(path, data):
    temp = path.with_suffix(f".{os.getpid()}.tmp")
    temp.write_text(json.dumps(data), encoding="utf8")
    temp.replace(path)


@contextlib.contextmanager
def exclusive(path):
    with path.open("a+b") as lock:
        try:
            if os.name == "nt":
                import msvcrt
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as exc:
            raise RuntimeError("A watcher for this repository is already running") from exc
        yield


class RateLimitError(RuntimeError):
    def __init__(self, seconds):
        self.seconds = max(60, seconds)
        super().__init__(f"GitHub asked to wait {self.seconds} seconds.")


def fetch(repo, etag=None):
    endpoint = f"repos/Sovra-AI/{repo}/pulls?state=open&base=main&per_page=100"
    cmd = ["gh", "api", "--hostname", "github.com", "--include", endpoint]
    if etag:
        cmd.extend(["-H", "If-None-Match: " + etag])
    done = subprocess.run(cmd, capture_output=True, timeout=25)
    headers, _, body = done.stdout.replace(b"\r\n", b"\n").partition(b"\n\n")
    status = headers.splitlines()[0].split()[1:2] if headers else []
    # gh exits non-zero on a successful conditional miss.
    if etag and status == [b"304"]:
        return None
    if status in ([b"403"], [b"429"]):
        retry = re.search(rb"(?im)^retry-after: *(\d+)", headers)
        reset = re.search(rb"(?im)^x-ratelimit-reset: *(\d+)", headers)
        if retry:
            raise RateLimitError(int(retry[1]))
        if reset and re.search(rb"(?im)^x-ratelimit-remaining: *0$", headers):
            raise RateLimitError(int(reset[1]) - int(time.time()) + 1)
        if status == [b"429"]:
            raise RateLimitError(60)
    if done.returncode or status != [b"200"]:
        raise RuntimeError(f"GitHub API unavailable for {repo}. Check gh auth status and rate limits.")
    match = re.search(rb"(?im)^etag: *(.+)$", headers)
    rows = json.loads(body)
    if b'rel="next"' in headers:
        pages = subprocess.check_output(["gh", "api", "--hostname", "github.com", "--paginate",
            "--slurp", endpoint], timeout=60)
        rows = [item for page in json.loads(pages) for item in page]
        match = None
    return {"etag": match[1].decode() if match else None,
            "prs": {str(int(p["number"])): [p["head"]["sha"], p["base"]["sha"],
                    bool(p["draft"]), p["updated_at"]] for p in rows}}



def git(*args):
    return subprocess.check_output(["git", *args], timeout=120, text=True).strip()


def sync(repo):
    for flags in ([], ["--push"]):
        url = git("remote", "get-url", *flags, "--all", "origin")
        if not re.fullmatch(r"(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)"
                            + "Sovra-AI/" + repo + r"(?:\.git)?", url, re.I):
            raise RuntimeError("Expected one GitHub origin for Sovra-AI/" + repo)
    if git("branch", "--show-current") != "main" or git("status", "--porcelain", "-uno"):
        raise RuntimeError("Use the main checkout with clean tracked files. Preserve local edits.")
    git("fetch", "--quiet", "origin", "refs/heads/main:refs/remotes/origin/main")
    git("merge", "--ff-only", "refs/remotes/origin/main")
    sha = git("rev-parse", "HEAD")
    if sha != git("rev-parse", "refs/remotes/origin/main"):
        raise RuntimeError("Local main has unpublished commits.")
    return sha


def verify(repo, claim):
    path = f"repos/Sovra-AI/{repo}/pulls/{claim['number']}"
    pr = json.loads(subprocess.check_output(
        ["gh", "api", "--hostname", "github.com", path], timeout=30))
    if not (pr["merged"] and pr["base"]["ref"] == "main"
            and pr["head"]["sha"] == claim["head"]):
        raise RuntimeError("Paused. Expected a merged PR at the reviewed head targeting main.")
    merge = pr["merge_commit_sha"]
    if not re.fullmatch("[0-9a-f]{40}", merge):
        raise RuntimeError("Missing merge commit.")
    sync(repo)
    git("merge-base", "--is-ancestor", merge, "HEAD")
    print("Verified on remote and local main", merge, flush=True)


def watch(platform, action, number=None):
    repo = REPOS[platform]
    folder = ROOT / platform
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    paused, stop = folder / "paused.json", folder / "stop"
    if action == "stop":
        stop.touch()
        print("Stop requested. Any active PR remains paused.")
        return
    if action == "status":
        print(paused.read_text() if paused.exists() else
              ("waiting" if running(folder) else "stopped"))
        return
    with exclusive(folder / "worker.lock"):
        if paused.exists():
            claim = json.loads(paused.read_text())
            if action != "resume" or number != claim["number"]:
                raise RuntimeError(f"Paused for PR {claim['number']}. Check status before recovery.")
            verify(repo, claim)
            paused.unlink()
        elif action == "resume":
            raise RuntimeError("No paused PR.")
        if action == "start":
            stop.unlink(missing_ok=True)
        if stop.exists():
            return
        base = sync(repo)
        print("Watching", repo, "main", base, flush=True)
        snapshot = None
        while not stop.exists():
            delay = INTERVAL
            try:
                result = fetch(repo, snapshot and snapshot["etag"])
                if result is not None:
                    snapshot = result
                    for key in sorted(result["prs"], key=int):
                        head, remote, draft, _ = result["prs"][key]
                        if draft:
                            continue
                        base = sync(repo)
                        if base != remote:
                            snapshot = None
                            delay = 2
                            break
                        if stop.exists():
                            return
                        claim = dict(number=int(key), head=head, base=base, platform=platform)
                        write(paused, claim)
                        print("PROCESS", json.dumps(claim), flush=True)
                        return
            except RateLimitError as exc:
                delay = exc.seconds
            deadline = time.monotonic() + delay
            while not stop.exists() and time.monotonic() < deadline:
                time.sleep(min(1, max(0, deadline - time.monotonic())))


def running(folder):
    try:
        with exclusive(folder / "worker.lock"):
            return False
    except RuntimeError:
        return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=REPOS)
    parser.add_argument("action", choices=["start", "resume", "status", "stop"])
    parser.add_argument("number", type=int, nargs="?")
    args = parser.parse_args()
    if os.name != "nt":
        os.umask(0o077)
    os.environ.update(GH_PROMPT_DISABLED="1", GIT_TERMINAL_PROMPT="0")
    try:
        watch(args.platform, args.action, args.number)
    except (RuntimeError, OSError, ValueError, subprocess.SubprocessError) as exc:
        sys.exit(str(exc))
