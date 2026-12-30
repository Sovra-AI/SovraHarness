"""The Harness checkout alone must supply each coding client on a new PC."""
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import install_pr_watchers as installer


class InstallTest(unittest.TestCase):
    def setUp(self):
        home = tempfile.TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.home = Path(home.name) / "Test Account"
        self.skills = self.home / ".agents/skills"

    def check_clients(self):
        expected = {"create-pr", "do-pr", "sovra-release", "start-harness-pr-watcher",
                    "start-adriod-pr-watcher", "start-ios-pr-watcher"}
        for base in (".agents/skills", *installer.CLIENTS):
            directory = self.home / base
            self.assertEqual({p.name for p in directory.iterdir()}, expected)
            for name in expected:
                path = directory / name
                skill = (path / "SKILL.md").read_text(encoding="utf-8")
                self.assertIn(f"\nname: {name}\n", skill)
                if name.startswith("start-"):
                    self.assertEqual((path / "pr_watch.py").read_bytes(),
                                     (installer.ROOT / "scripts/pr_watch.py").read_bytes())
                elif name == "do-pr":
                    self.assertIn(".agents/skills/do-pr/SKILL.md", skill)
                elif name == "sovra-release":
                    for file in ("agents/openai.yaml", "scripts/install.sh", installer.RELEASE_MARKER):
                        self.assertTrue((path / file).is_file())

    def test_fresh_install_and_update(self):
        installer.install(self.home)
        self.check_clients()
        installer.install(self.home)
        self.check_clients()

    def test_release_only_preserves_clients_and_other_skills(self):
        installer.install(self.home, release_only=True)
        for base in (".agents/skills", *installer.CLIENTS):
            self.assertEqual([p.name for p in (self.home / base).iterdir()], ["sovra-release"])
        installer.install(self.home)
        codex = self.home / ".codex/skills/sovra-release"
        extra = codex / "local-note"
        extra.write_text("preserve")
        writer = self.skills / "create-pr/SKILL.md"
        writer.write_text("unchanged")
        installer.install(self.home, release_only=True)
        self.assertEqual(extra.read_text(), "preserve")
        self.assertEqual(writer.read_text(), "unchanged")
        for base in (".agents/skills", *installer.CLIENTS):
            self.assertEqual((self.home / base / "sovra-release/SKILL.md").read_bytes(),
                             (installer.ROOT / ".agents/skills/sovra-release/SKILL.md").read_bytes())

    def test_windows_account_without_symlinks(self):
        with patch.object(Path, "symlink_to", side_effect=PermissionError):
            installer.install(self.home)
            installer.install(self.home)
        self.check_clients()
        self.assertFalse((self.home / ".gemini/config/skills/create-pr").is_symlink())

    def test_preserve_existing_skills(self):
        existing = self.skills / "do-pr"
        existing.mkdir(parents=True)
        (existing / "SKILL.md").write_text("local")
        release = self.skills / "sovra-release"
        release.mkdir()
        (release / "SKILL.md").write_text("private")
        with self.assertRaisesRegex(RuntimeError, "Refusing"):
            installer.install(self.home)
        self.assertEqual((existing / "SKILL.md").read_text(), "local")
        self.assertEqual((release / "SKILL.md").read_text(), "private")


if __name__ == "__main__":
    unittest.main()
