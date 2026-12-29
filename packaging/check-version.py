"""Fail before packaging when the release inputs disagree."""

import os
from pathlib import Path
import re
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

manifest = Path("packaging/org.termorganize.TermOrganize.yml").read_text()
if f'TERMORGANIZE_VERSION: "{version}"' not in manifest:
    raise SystemExit(f"Expected manifest version {version}")
metadata = ET.parse("packaging/org.termorganize.TermOrganize.metainfo.xml")
if metadata.find("releases/release").get("version") != version:
    raise SystemExit(f"Expected newest AppStream release {version}")

print(tag)
