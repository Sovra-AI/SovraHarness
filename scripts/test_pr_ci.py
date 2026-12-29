"""Protect the owner-tested path while keeping the full gate for changed code."""
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch


class DesktopCommands(unittest.TestCase):
    def setUp(self):
        module = runpy.run_path(str(Path(__file__).with_name("pr-ci")))
        self.commands = module["commands"]
        self.cache = module["cache_dir"]
        self.main = module["main"]
        self.check_worktree = module["check_worktree"]

    def test_command_scope(self):
        for cmd in (["ci"], ["dev", "--second"], ["release", "minor", "--dry-run"]):
            self.assertEqual(self.commands(cmd), [cmd])
        for cmd in (["ship"], ["dev", "--replace"], ["release", "major", "--push"],
                    ["prepare-version"], ["prepare-version", "latest"],
                    ["prepare-version", "patch", "--push"], ["prepare-version", "patch", "--dry-run"]):
            with self.assertRaises(SystemExit):
                self.commands(cmd)
        for level in ("patch", "minor", "major"):
            self.assertEqual(self.commands(["prepare-version", level]),
                             [["release", level], ["check-release"], ["check-docs"]])

    def test_tools_do_not_contend_with_dev(self):
        with patch.dict(os.environ, CARGO_TARGET_DIR=""):
            self.assertEqual(self.cache("ci"), self.cache("dev"))
            self.assertNotEqual(self.cache("ci"), self.cache("version-checks"))
            self.assertEqual(self.cache("release"), self.cache("version-checks"))
            self.assertEqual(self.cache("prepare-version"), self.cache("version-checks"))

    def test_generate_only_in_a_task_worktree(self):
        with tempfile.TemporaryDirectory() as temp:
            task = Path(temp) / "linked checkout"
            task.mkdir()
            with patch.object(subprocess, "check_output", return_value=f"{temp}\n{temp}\n"):
                with self.assertRaisesRegex(SystemExit, "linked"):
                    self.check_worktree()
            for branch in ("main", "master", "topic"):
                with patch.object(subprocess, "check_output", side_effect=[f"{task}\n{temp}\n", branch]):
                    if branch == "topic":
                        self.check_worktree()
                    else:
                        with self.assertRaisesRegex(SystemExit, "worktree"):
                            self.check_worktree()

    def test_generate_then_check_in_one_reservation_and_stop_on_first_failure(self):
        self.addCleanup(os.chdir, os.getcwd())
        expected = [["cargo", "xtask", "release", "patch"], ["cargo", "xtask", "check-release"],
                    ["cargo", "xtask", "check-docs"]]
        for codes in ([0, 0, 0], [1], [0, 2], [0, 0, 3]):
            reserve, guard = Mock(), Mock()
            with tempfile.TemporaryDirectory() as temp, patch("builtins.print"), \
                    patch.dict(os.environ, CARGO_TARGET_DIR=temp), \
                    patch.dict(self.main.__globals__, reserve=reserve, check_worktree=guard), \
                    patch.object(sys, "argv", ["scripts/pr-ci", "prepare-version", "patch"]), \
                    patch.object(subprocess, "run", side_effect=[
                        subprocess.CompletedProcess([], code) for code in codes]) as run:
                if codes[-1]:
                    with self.assertRaises(SystemExit) as result:
                        self.main()
                    self.assertEqual(result.exception.code, codes[-1])
                else:
                    self.main()
                guard.assert_called_once()
                reserve.assert_called_once()
                self.assertTrue(reserve.call_args.args[0].closed)
                self.assertEqual([call.args[0] for call in run.call_args_list], expected[:len(codes)])

    def test_generated_version_runs_both_checks_and_propagates_failures(self):
        self.addCleanup(os.chdir, os.getcwd())
        for codes in ([0, 0], [1], [0, 2]):
            with tempfile.TemporaryDirectory() as temp, \
                    patch.dict(os.environ, CARGO_TARGET_DIR=temp), \
                    patch.object(sys, "argv", ["scripts/pr-ci", "version-checks"]), \
                    patch.object(subprocess, "run", side_effect=[
                        subprocess.CompletedProcess([], code) for code in codes]) as run:
                if codes[-1]:
                    with self.assertRaises(SystemExit) as result:
                        self.main()
                    self.assertEqual(result.exception.code, codes[-1])
                else:
                    self.main()
                self.assertEqual([call.args[0] for call in run.call_args_list],
                                 [["cargo", "xtask", "check-release"],
                                  ["cargo", "xtask", "check-docs"]][:len(codes)])
