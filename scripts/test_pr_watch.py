"""Offline lifecycle tests. No GitHub requests, app builds or live watchers."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import pr_watch as w

BASE = "a" * 40
HEAD = "b" * 40
MERGE = "c" * 40


class WatchTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = patch.object(w, "ROOT", Path(temp.name))
        root.start()
        self.addCleanup(root.stop)

    def test_cycle(self):
        for platform, repo in w.REPOS.items():
            events = []
            folder = w.ROOT / platform
            paused = folder / "paused.json"

            def sync(name):
                self.assertEqual(name, repo)
                events.append("sync")
                return BASE

            def scan(name, etag):
                events.append("scan")
                return {"etag": None, "prs": {
                    "1": [HEAD, BASE, True, ""], "3": [HEAD, BASE, False, ""],
                    "2": [HEAD, BASE, False, ""]}}

            with patch.object(w, "sync", sync), patch.object(w, "fetch", scan):
                w.watch(platform, "start")
                self.assertEqual(events, ["sync", "scan", "sync"])
                self.assertEqual(json.loads(paused.read_text())["number"], 2)
                for action, number in (("start", None), ("resume", 3)):
                    with self.assertRaises(RuntimeError):
                        w.watch(platform, action, number)
                pr = dict(merged=False, head=dict(sha=HEAD), base=dict(ref="main"),
                          merge_commit_sha=MERGE)
                with patch.object(subprocess, "check_output", side_effect=lambda *a, **kw: json.dumps(pr)):
                    with self.assertRaises(RuntimeError):
                        w.watch(platform, "resume", 2)
                    pr.update(merged=True, head=dict(sha=BASE))
                    with self.assertRaises(RuntimeError):
                        w.watch(platform, "resume", 2)
                    pr.update(head=dict(sha=HEAD))
                    with patch.object(w, "git", side_effect=subprocess.CalledProcessError(1, "git")):
                        with self.assertRaises(subprocess.CalledProcessError):
                            w.watch(platform, "resume", 2)
                    self.assertTrue(paused.exists())
                    next_pr = {"etag": None, "prs": {"3": [HEAD, BASE, False, ""]}}
                    with patch.object(w, "git") as git, patch.object(w, "fetch", return_value=next_pr):
                        w.watch(platform, "resume", 2)
                        git.assert_called_once_with("merge-base", "--is-ancestor", MERGE, "HEAD")
                        self.assertEqual(json.loads(paused.read_text())["number"], 3)
                        w.watch(platform, "stop")
                        w.watch(platform, "resume", 3)
                        self.assertFalse(paused.exists())

    def test_sync_refuses_wrong_origin_dirty_or_ahead(self):
        url = "git@github.com:Sovra-AI/SovraHarness.git"
        for answers in [["bad"], [url, url, "main", " M a"],
                        [url, url, "main", "", "", "", HEAD, BASE]]:
            with patch.object(w, "git", side_effect=answers), self.assertRaises(RuntimeError):
                w.sync("SovraHarness")

    def test_exclusive(self):
        with w.exclusive(w.ROOT / "lock"), self.assertRaises(RuntimeError):
            with w.exclusive(w.ROOT / "lock"):
                self.fail("second worker got the lock")


if __name__ == "__main__":
    unittest.main()
