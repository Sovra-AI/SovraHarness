"""Build and stage the pinned public authentication plugin; build-time tools only.

Run inside the shared heavy-work queue. Installed users need neither uv nor Python.
The archive digest is reviewed with the source commit; no floating release is used.
"""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request

COMMIT = "5c9b9e3ceb284c724f11cd755928a4368fde558d"
DIGEST = "05af1d056fc4343846269fed27fe0b0dbc1670838ed5297d424f28e00e20b146"
ARCHIVE_ROOT = "sovra-auth-plugin-" + COMMIT
SOURCE = "https://codeload.github.com/Sovra-AI/sovra-auth-plugin/tar.gz/" + COMMIT
MARKER = ".sovra-auth-build.json"


def unpack(data, destination):
    if hashlib.sha256(data).hexdigest() != DIGEST:
        raise ValueError("Authentication plugin source checksum mismatch.")
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        members = archive.getmembers()
        if len(members) > 4096 or sum(item.size for item in members) > 20_000_000:
            raise ValueError("Authentication plugin source archive exceeds limits.")
        for member in members:
            parts = PurePosixPath(member.name).parts
            if (not parts or parts[0] != ARCHIVE_ROOT or ".." in parts
                    or "\\" in member.name or ":" in member.name
                    or not (member.isdir() or member.isfile())):
                raise ValueError("Authentication plugin archive contains an unsafe entry.")
        for member in members:
            relative = PurePosixPath(member.name).parts[1:]
            if not relative:
                continue
            path = destination.joinpath(*relative)
            if member.isdir():
                path.mkdir(parents=True, exist_ok=True)
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                with archive.extractfile(member) as source, path.open("xb") as output:
                    shutil.copyfileobj(source, output)


def stage(destination):
    destination.mkdir(parents=True, exist_ok=True)
    output = destination / "sovra-auth"
    identity = {"commit": COMMIT, "source_sha256": DIGEST}
    if output.exists() or output.is_symlink():
        if output.is_symlink() or not (output / MARKER).is_file():
            raise ValueError("Refusing to replace an unrecognized authentication plugin directory.")
        if json.loads((output / MARKER).read_text()) == identity:
            smoke(output)
            return
        raise ValueError("An older authentication bundle exists. Remove only this owned build output before rebuilding.")
    if not shutil.which("uv"):
        raise ValueError("Install build tool uv 0.9.17, then repeat the build. Installed users do not need it.")
    with tempfile.TemporaryDirectory(prefix="auth-build-", dir=destination) as scratch:
        root = Path(scratch)
        with urllib.request.urlopen(SOURCE, timeout=30) as response:
            data = response.read(5_000_001)
        if len(data) > 5_000_000:
            raise ValueError("Authentication plugin source archive is too large.")
        source = root / "source"
        source.mkdir()
        unpack(data, source)
        subprocess.run([
            "uv", "run", "--python", "3.12", "--locked", "--no-dev", "--group", "bundle",
            "python", "scripts/build_runtime.py",
        ], cwd=source, check=True)
        built = source / "dist" / "native" / "sovra-auth"
        smoke(built)
        (built / MARKER).write_text(json.dumps(identity, sort_keys=True))
        built.rename(output)


def smoke(bundle):
    executable = bundle / ("sovra-auth.exe" if os.name == "nt" else "sovra-auth")
    environment = {key: value for key, value in os.environ.items()
                   if key not in {"PYTHONPATH", "PYTHONHOME"}}
    result = subprocess.run([str(executable), "status"], env=environment,
                            capture_output=True, text=True, timeout=30, check=True)
    if json.loads(result.stdout).get("mode") != "local":
        raise ValueError("The bundled plugin did not report local mode without credentials.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    arguments = parser.parse_args()
    stage(arguments.destination.resolve())
