"""Fail before packaging when the release inputs disagree."""

import os
from pathlib import Path
import re
import struct
import tomllib
import xml.etree.ElementTree as ET

version = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]["package"]["version"]
tag = os.getenv("RELEASE_TAG") or f"v{version}"
if not re.fullmatch(rf"v{re.escape(version)}(?:-rc\.[0-9]+)?", tag):
    raise SystemExit(f"Expected v{version} or v{version}-rc.N, got {tag}")

packages = tomllib.loads(Path("Cargo.lock").read_text())["package"]
local = {p["name"]: p["version"] for p in packages if "source" not in p}
if local != dict.fromkeys(["termorganize", "termorganize-core", "term-organize-mcp"], version):
    raise SystemExit(f"Workspace versions in Cargo.lock disagree with {version}: {local}")

manifest = Path("packaging/io.github.alexmchadwick.term_organize_linux.TermOrganize.yml").read_text()
if f'TERMORGANIZE_VERSION: "{version}"' not in manifest:
    raise SystemExit(f"Expected manifest version {version}")
metadata = ET.parse("packaging/org.termorganize.TermOrganize.metainfo.xml")
if metadata.find("releases/release").get("version") != version:
    raise SystemExit(f"Expected newest AppStream release {version}")

screenshots = metadata.findall("screenshots/screenshot")
if len(screenshots) < 2 or screenshots[0].get("type") != "default":
    raise SystemExit("Expected a default screenshot and at least one more view")
for shot in screenshots:
    image = shot.find("image[@type='source']")
    url = image.text if image is not None else ""
    match = re.fullmatch(
        r"https://raw\.githubusercontent\.com/AlexmChadwick/term-organize-linux/"
        r"[a-f0-9]{40}/(docs/screenshots/[a-z0-9-]+\.png)", url
    )
    if not match or not shot.findtext("caption"):
        raise SystemExit(f"Expected a caption and a commit-pinned screenshot: {url}")
    png = Path(match[1]).read_bytes()
    if not png.startswith(b"\x89PNG\r\n\x1a\n") or struct.unpack(">II", png[16:24]) != (
        int(image.get("width")), int(image.get("height"))
    ):
        raise SystemExit(f"Invalid screenshot or incorrect dimensions: {url}")

print(tag)
