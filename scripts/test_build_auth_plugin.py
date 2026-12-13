"""Source supply-chain and staging regressions; no network or builds."""

import hashlib
import importlib.util
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("auth_bundle", Path(__file__).with_name("build-auth-plugin.py"))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


class BundleTests(unittest.TestCase):
    def archive(self, name, kind=tarfile.REGTYPE):
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode="w:gz") as archive:
            member = tarfile.TarInfo(name)
            member.type = kind
            member.linkname = "/outside"
            member.size = 0
            archive.addfile(member, io.BytesIO())
        return stream.getvalue()

    def test_checksum_failure_writes_nothing(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaisesRegex(ValueError, "checksum"):
                bundle.unpack(b"untrusted", Path(directory))
            self.assertEqual(list(Path(directory).iterdir()), [])

    def test_archive_paths_and_links_cannot_escape_destination(self):
        for name, kind in [
            (bundle.ARCHIVE_ROOT + "/../outside", tarfile.REGTYPE),
            ("/absolute", tarfile.REGTYPE),
            (bundle.ARCHIVE_ROOT + "/..\\outside", tarfile.REGTYPE),
            (bundle.ARCHIVE_ROOT + "/link", tarfile.SYMTYPE),
            (bundle.ARCHIVE_ROOT + "/link", tarfile.LNKTYPE),
        ]:
            with self.subTest(name=name, kind=kind), tempfile.TemporaryDirectory() as directory:
                data = self.archive(name, kind)
                with patch.object(bundle, "DIGEST", hashlib.sha256(data).hexdigest()):
                    with self.assertRaisesRegex(ValueError, "unsafe"):
                        bundle.unpack(data, Path(directory))
                self.assertEqual(list(Path(directory).iterdir()), [])

    def test_mac_build_metadata_stays_outside_the_signed_bundle(self):
        with patch.object(bundle.sys, "platform", "darwin"):
            self.assertEqual(bundle.bundle_name(), "sovra-auth.app")
            app = Path("stage") / bundle.bundle_name()
            self.assertEqual(bundle.build_marker(app), Path("stage") / bundle.MARKER)
        with patch.object(bundle.sys, "platform", "linux"):
            self.assertEqual(bundle.bundle_name(), "sovra-auth")
            directory = Path("stage") / bundle.bundle_name()
            self.assertEqual(bundle.build_marker(directory), directory / bundle.MARKER)

    def test_unrecognized_existing_directory_is_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            destination = Path(directory)
            existing = destination / bundle.bundle_name()
            existing.mkdir()
            (existing / "keep.txt").write_text("unrelated work")
            with self.assertRaisesRegex(ValueError, "unrecognized"):
                bundle.stage(destination)
            self.assertEqual((existing / "keep.txt").read_text(), "unrelated work")

    def test_nested_companion_metadata_stays_outside_host_code_directory(self):
        with patch.object(bundle.sys, "platform", "darwin"):
            host = Path("target/dev/Sovra Development.app")
            companion = host / "Contents/MacOS/sovra-auth.app"
            marker = bundle.build_marker(companion)
            self.assertFalse(marker.is_relative_to(host))
            other = Path("target/dev/Other.app/Contents/MacOS/sovra-auth.app")
            self.assertNotEqual(marker, bundle.build_marker(other))


    def test_nested_companion_metadata_stays_outside_host_code_directory(self):
        with patch.object(bundle.sys, "platform", "darwin"):
            host = Path("target/dev/Sovra Development.app")
            companion = host / "Contents/MacOS/sovra-auth.app"
            marker = bundle.build_marker(companion)
            self.assertFalse(marker.is_relative_to(host))
            other = Path("target/dev/Other.app/Contents/MacOS/sovra-auth.app")
            self.assertNotEqual(marker, bundle.build_marker(other))


if __name__ == "__main__":
    unittest.main()
