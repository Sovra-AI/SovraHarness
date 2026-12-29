#!/usr/bin/env python3
"""Install the PR skills into local coding clients."""
import argparse
from pathlib import Path
import shutil

SKILLS = ("start-harness-pr-watcher", "start-adriod-pr-watcher", "start-ios-pr-watcher",
          "create-pr", "do-pr", "sovra-release")
RELEASE_MARKER = "SOVRA_RELEASE_SKILL_MANAGED"
CLIENTS = (".codex/skills", ".claude/skills", ".grok/skills", ".config/opencode/skills",
           ".cursor/skills", ".gemini/skills", ".gemini/config/skills")
MARKER = ".sovra-watcher"
ROOT = Path(__file__).resolve().parents[1]


# A machine can have several Sovra repositories. Always dispatch to the
# current repository instead of copying the last installed platform's policy.
DISPATCH = """---
name: do-pr
description: Review and process a Sovra pull request using the target repository's trusted PR workflow.
---

Verify the repository and target branch. From the trusted base read AGENTS.md
and .agents/skills/do-pr/SKILL.md directly and follow that file for the
requested PR. Never recursively invoke this global skill. For multiple
repositories repeat independently. Respect status-only requests, approvals,
branch protections and the user's authorization. Stop if the workflow is absent.
"""


def retire_old_writer(home):
    """Remove only unmodified installations made by the previous installer."""
    from hashlib import sha256

    old = home / ".agents/skills/write-pr"
    expected = "2f1077c6874ab3d1621a169f32f4c8abd8b2272134420cc9eea7db04c72dfbb8"
    for base in (*CLIENTS, ".agents/skills"):
        folder = home / base / "write-pr"
        if not folder.is_dir() or not (folder / MARKER).is_file():
            continue
        skill = folder / "SKILL.md"
        if not skill.is_file() or sha256(skill.read_text(encoding="utf-8").encode()).hexdigest() != expected:
            continue
        if folder.is_symlink():
            if folder != old and folder.resolve() == old.resolve():
                folder.unlink()
        elif {p.name for p in folder.iterdir()} == {MARKER, "SKILL.md"}:
            skill.unlink()
            (folder / MARKER).unlink()
            folder.rmdir()


def install(home, *, release_only=False):
    for name in (("sovra-release",) if release_only else SKILLS):
        source = ROOT / ".agents/skills" / name
        canonical = home / ".agents/skills" / name
        marker = RELEASE_MARKER if name == "sovra-release" else MARKER
        for base in (".agents/skills", *CLIENTS):
            folder = home / base / name
            if name == "do-pr" and folder.exists() and not (folder / marker).is_file():
                if not (folder / "SKILL.md").is_file():
                    raise RuntimeError(f"Refusing to replace {folder}")
                continue  # Preserve an existing cross-repository skill.
            if folder.is_symlink():
                if folder == canonical or folder.resolve() != canonical.resolve():
                    raise RuntimeError(f"Refusing to replace {folder}")
                continue
            if folder.exists() and not (folder / marker).is_file():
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
            if name == "sovra-release":
                for item in (RELEASE_MARKER, "SKILL.md", "agents/openai.yaml", "scripts/install.sh"):
                    dest = folder / item
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(source / item, dest)
                continue
            (folder / marker).touch()
            if name == "do-pr":
                (folder / "SKILL.md").write_text(DISPATCH, encoding="utf-8")
                continue
            shutil.copyfile(source / "SKILL.md", folder / "SKILL.md")
            if name != "create-pr":
                shutil.copyfile(ROOT / "scripts/pr_watch.py", folder / "pr_watch.py")
        print("Installed", name)
    if not release_only:
        retire_old_writer(home)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release-only", action="store_true",
                        help="Install just sovra-release in each client.")
    install(Path.home(), release_only=parser.parse_args().release_only)
