"""Exercise the native GNOME instructions and tag preflight without installing as root."""

import os
import runpy
import shlex
import unittest
import xml.etree.ElementTree as ET
from configparser import ConfigParser
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest.mock import patch


class ReleaseTests(unittest.TestCase):
    def test_shell_provider_discovery(self):
        # GNOME Shell searches system data directories, even for a user bus service.
        lines = Path("README.md").read_text().splitlines()
        command, = [shlex.split(line) for line in lines if ".search-provider.ini " in line]
        source = Path(command[-2])
        self.assertEqual(command[:-2], ["sudo", "install", "-Dm644"])
        self.assertEqual(Path(command[-1]), Path("/usr/local/share/gnome-shell/search-providers") / source.name)
        provider = ConfigParser()
        provider.read(source)
        section = provider["Shell Search Provider"]
        self.assertTrue((source.parent / section["DesktopId"]).is_file())
        self.assertTrue((source.parent / (section["BusName"] + ".service")).is_file())
        self.assertIn("python3 packaging/install-user-service.py search-provider", lines)

    def test_appstream_date_matches_tag_in_utc(self):
        release = ET.parse("packaging/org.termorganize.TermOrganize.metainfo.xml").find("releases/release")
        date = datetime.fromisoformat(release.get("date")).replace(tzinfo=timezone.utc)
        tag = "v" + release.get("version")
        with patch.dict(os.environ, GITHUB_REF_TYPE="tag", RELEASE_TAG=tag), \
                patch("subprocess.check_output") as timestamp:
            timestamp.return_value = str(int((date + timedelta(days=1)).timestamp()))
            with self.assertRaisesRegex(SystemExit, "AppStream date"):
                runpy.run_path("packaging/check-version.py")
            timestamp.return_value = str(int(date.timestamp()))
            runpy.run_path("packaging/check-version.py")
            timestamp.assert_called_with(
                ["git", "for-each-ref", "--format=%(creatordate:unix)", f"refs/tags/{tag}"],
                text=True,
            )


if __name__ == "__main__":
    unittest.main()
