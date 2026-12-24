"""Protect the owner-tested path while keeping the full gate for changed code."""
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


class DesktopCommands(unittest.TestCase):
    def setUp(self):
        module = runpy.run_path(str(Path(__file__).with_name("pr-ci")))
        self.commands = module["commands"]
        self.cache = module["cache_dir"]
        self.main = module["main"]

    def test_command_scope(self):
        for cmd in (["ci"], ["dev", "--second"], ["release", "minor", "--dry-run"]):
            self.assertEqual(self.commands(cmd), [cmd])
        for cmd in (["ship"], ["dev", "--replace"], ["release", "major", "--push"]):
            with self.assertRaises(SystemExit):
                self.commands(cmd)

    def test_tools_do_not_contend_with_dev(self):
        with patch.dict(os.environ, CARGO_TARGET_DIR=""):
            self.assertEqual(self.cache("ci"), self.cache("dev"))
            self.assertNotEqual(self.cache("ci"), self.cache("version-checks"))
            self.assertEqual(self.cache("release"), self.cache("version-checks"))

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
