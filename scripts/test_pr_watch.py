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
                return {"delay": 30, "etag": None, "prs": {
                    "1": [HEAD, BASE, True, ""], "3": [HEAD, BASE, False, ""],
                    "2": [HEAD, BASE, False, ""]}}

            with patch.object(w, "sync", sync), patch.object(w, "fetch", scan), \
                    patch.object(w, "check_checkout"), patch.object(w, "git", return_value=BASE):
                w.watch(platform, "start")
                self.assertEqual(events, ["sync", "scan"])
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
                    next_pr = {"delay": 30, "etag": None, "prs": {"3": [HEAD, BASE, False, ""]}}
                    with patch.object(w, "git", return_value=BASE) as git, patch.object(w, "fetch", return_value=next_pr):
                        w.watch(platform, "resume", 2)
                        git.assert_any_call("merge-base", "--is-ancestor", MERGE, "HEAD")
                        self.assertEqual(events.count("sync"), 3)  # start, failed ancestry, verified resume
                        self.assertEqual(json.loads(paused.read_text())["number"], 3)
                        w.watch(platform, "stop")
                        w.watch(platform, "resume", 3)
                        self.assertFalse(paused.exists())

    def test_polling_rechecks_main_after_wait_and_honors_github_delay(self):
        responses = [
            subprocess.CompletedProcess([], 0, b'HTTP/2 200 OK\r\nETag: "one"\r\nX-Poll-Interval: 45\r\n\r\n[]'),
            subprocess.CompletedProcess([], 1, b'HTTP/2 304 Not Modified\nX-Poll-Interval: 50\n\n'),
        ]
        with patch.object(subprocess, "run", side_effect=responses) as api:
            first = w.fetch("SovraAndroid")
            second = w.fetch("SovraAndroid", first["etag"])
            self.assertEqual(first["delay"], 45)
            self.assertEqual(second, {"delay": 50, "etag": '"one"', "prs": {}})
            self.assertIn('If-None-Match: "one"', api.call_args.args[0])
        next_pr = {"delay": 30, "etag": None, "prs": {"4": [HEAD, MERGE, False, ""]}}
        with patch.object(w, "sync", side_effect=[BASE, MERGE]) as sync, \
                patch.object(w, "fetch", side_effect=[first, second, next_pr]), \
                patch.object(w.time, "monotonic", side_effect=[0, 45, 45, 95]):
            w.watch("android", "start")
        self.assertEqual(sync.call_count, 2)
        self.assertEqual(json.loads((w.ROOT / "android/paused.json").read_text())["base"], MERGE)

    def test_timing_survives_restarts_without_releasing_a_claim(self):
        folder = w.ROOT / "ios"
        folder.mkdir()
        paused = folder / "paused.json"
        claim = {"claimed_at": 100, "number": 5}
        w.write(paused, claim)
        for now, remaining in ((100, 1800), (1899, 1), (1900, 0), (2000, 0)):
            with patch.object(w.time, "time", return_value=now), patch("builtins.print") as output:
                w.watch("ios", "status")
            report = json.loads(output.call_args.args[0])
            self.assertEqual(report["remaining_seconds"], remaining)
            self.assertEqual(report["target_reached"], remaining == 0)
            self.assertEqual(json.loads(paused.read_text()), claim)
        self.assertEqual(w.timing({"number": 5}), {})

    def test_sync_refuses_wrong_origin_dirty_or_ahead(self):
        url = "git@github.com:Sovra-AI/SovraHarness.git"
        for answers in [["bad"], [url, url, "main", " M a"],
                        [url, url, "main", "", "", url, url, "main", "", "", HEAD, BASE]]:
            with patch.object(w, "git", side_effect=answers), self.assertRaises(RuntimeError):
                w.sync("SovraHarness")

    def test_changed_checkout_or_base_does_not_claim_the_wrong_head(self):
        ready = {"delay": 30, "etag": None, "prs": {"2": [HEAD, BASE, False, ""]}}
        with patch.object(w, "sync", return_value=BASE), patch.object(w, "fetch", return_value=ready), \
                patch.object(w, "check_checkout"), patch.object(w, "git", return_value=MERGE):
            with self.assertRaisesRegex(RuntimeError, "Local main changed"):
                w.watch("harness", "start")
        self.assertFalse((w.ROOT / "harness/paused.json").exists())

    def test_exclusive(self):
        with w.exclusive(w.ROOT / "lock"), self.assertRaises(RuntimeError):
            with w.exclusive(w.ROOT / "lock"):
                self.fail("second worker got the lock")


if __name__ == "__main__":
    unittest.main()
