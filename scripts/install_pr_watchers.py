#!/usr/bin/env python3
"""Install the PR watcher skill into local coding clients."""
from pathlib import Path
import shutil

SKILLS = ("start-harness-pr-watcher", "write-pr")
CLIENTS = (".codex/skills", ".claude/skills", ".grok/skills", ".config/opencode/skills",
           ".cursor/skills", ".gemini/skills")
MARKER = ".sovra-watcher"
ROOT = Path(__file__).resolve().parents[1]


def install(home):
    for name in SKILLS:
        source = ROOT / ".agents/skills" / name
        canonical = home / ".agents/skills" / name
        for base in (".agents/skills", *CLIENTS):
            folder = home / base / name
            if folder.is_symlink():
                if folder.resolve() != canonical.resolve():
                    raise RuntimeError(f"Refusing to replace {folder}")
                continue
            if folder.exists() and not (folder / MARKER).is_file():
                raise RuntimeError(f"Refusing to replace {folder}")
            folder.parent.mkdir(parents=True, exist_ok=True)
            if folder != canonical and not folder.exists():
                try:
                    folder.symlink_to(canonical, target_is_directory=True)
                    continue
                except OSError:
                    # Windows accounts without symlink permission use standalone copies.
                    pass
            folder.mkdir(exist_ok=True)
            (folder / MARKER).touch()
            shutil.copyfile(source / "SKILL.md", folder / "SKILL.md")
            if name != "write-pr":
                shutil.copyfile(ROOT / "scripts/pr_watch.py", folder / "pr_watch.py")
        print("Installed", name)


if __name__ == "__main__":
    install(Path.home())
