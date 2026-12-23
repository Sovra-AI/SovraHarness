"""Exercise the PR decision on disposable local Git history."""
import os
import subprocess
import tempfile
from pathlib import Path
import unittest

from pr_merge_check import compare


class MergeCheck(unittest.TestCase):
    def git(self, *args):
        return subprocess.check_output(["git", *args], text=True).strip()

    def commit(self, path, value):
        Path(path).write_text(value)
        self.git("add", path)
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                 "-c", "commit.gpgsign=false", "commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(directory.name)
        self.git("init", "-q", "-b", "main")
        self.base = self.commit("file", "initial")
        self.git("switch", "-q", "-c", "pr")
        self.head = self.commit("file", "tested")
        self.git("switch", "-q", "main")

    def test_exact_tree_and_already_landed(self):
        self.assertEqual(compare(self.base, self.head)[0], 0)
        self.assertEqual(compare(self.head, self.head)[0], 3)
        with self.assertRaises(ValueError):
            compare("HEAD", self.head)

    def test_diverged_main_and_conflict(self):
        changed = self.commit("other", "new")
        self.assertEqual(compare(changed, self.head)[0], 2)
        conflict = self.commit("file", "conflicting")
        self.assertIn("conflict", compare(conflict, self.head)[1])
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_different_history_but_identical_result(self):
        self.commit("file", "intermediate")
        same = self.commit("file", "tested")
        self.assertEqual(compare(same, self.head)[0], 0)


if __name__ == "__main__":
    unittest.main()
