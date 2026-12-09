"""Check the packaged prerequisite; a developer runner may already have the DLL."""

from pathlib import Path
import sys
import xml.etree.ElementTree as ET
import zipfile


def check(directory, expected):
    packages = list(Path(directory).glob("*-full.nupkg"))
    if len(packages) != 1:
        raise ValueError("Expected exactly one full Windows package")
    with zipfile.ZipFile(packages[0]) as archive:
        manifests = [name for name in archive.namelist() if name.endswith(".nuspec")]
        if len(manifests) != 1:
            raise ValueError("Expected exactly one package manifest")
        if archive.getinfo(manifests[0]).file_size > 1024 * 1024:
            raise ValueError("Package manifest exceeds 1 MiB")
        root = ET.fromstring(archive.read(manifests[0]))
    metadata = root.find("{*}metadata")
    if metadata is None or metadata.findtext("{*}id") != "SovraHarness":
        raise ValueError("Expected a SovraHarness package")
    dependencies = {
        item.strip()
        for item in metadata.findtext("{*}runtimeDependencies", default="").split(",")
        if item.strip()
    }
    if expected not in dependencies:
        raise ValueError(
            f"Windows package must request {expected}; found {sorted(dependencies)}"
        )
    print(f"Windows package requests {expected}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("Usage: check_windows_runtime.py PACKAGE_DIRECTORY FRAMEWORK")
    check(sys.argv[1], sys.argv[2])
