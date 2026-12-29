"""Build the desktop app and stage its binary, catalogs and notices under a prefix."""

import json
import re
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

SNAPSHOTS = (
    Path("data/catalog/term-202710.catalog"),
    Path("data/catalog/term-202730.catalog"),
)


def build():
    # Cargo reports fresh artifacts too, with paths into either the registry or
    # the Flatpak vendor tree. Only build the binary that we actually ship.
    result = subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "-p",
            "termorganize",
            "--message-format=json-render-diagnostics",
        ],
        check=True,
        stdout=subprocess.PIPE,
    )
    manifests = set()
    binary = None
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if message["reason"] != "compiler-artifact":
            continue
        manifests.add(Path(message["manifest_path"]))
        if message["target"]["name"] == "termorganize" and message["executable"]:
            binary = Path(message["executable"])
    manifests.remove(Path("crates/app/Cargo.toml").resolve())
    manifests.remove(Path("crates/core/Cargo.toml").resolve())
    if not binary or not manifests:
        sys.exit("Cargo did not report the desktop binary and its dependencies")
    return binary, manifests


def crate_notice(manifest):
    package = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]
    name = package["name"]
    root = manifest.parent
    files = [path for path in root.rglob("*") if path.is_file()]
    licenses = {
        path
        for path in files
        if path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "UNLICENSE"))
    }
    if "license-file" in package:
        licenses.add(root / package["license-file"])
    elif not any(path.parent == root for path in licenses):
        sys.exit(f"Missing license text for {name} in {root}")

    lines = [
        f"Crate: {name} {package['version']}",
        f"License: {package.get('license') or package['license-file']}",
    ]
    if package.get("authors"):
        lines.append("Authors: " + ", ".join(package["authors"]))
    if package.get("repository"):
        lines.append("Source: " + package["repository"])
    # ring's LICENSE also points to attribution in individual source headers.
    if name == "ring":
        copyrights = set()
        for path in files:
            if path.suffix in {".rs", ".c", ".h", ".S", ".pl"}:
                text = path.read_text(encoding="utf-8")
                copyrights.update(re.findall(r"^[/*# ]+(Copyright .+)", text, re.MULTILINE))
        lines.extend(sorted(copyrights))

    credits = {p for p in files if p.name.upper().startswith(("NOTICE", "COPYRIGHT", "AUTHORS"))}
    for path in sorted(licenses | credits):
        text = path.read_text(encoding="utf-8")
        if not text.strip():
            sys.exit(f"Empty notice in {path}")
        # ICU4X separates its license and IBM attribution with a typographic rule.
        text = text.replace("\n\u2014\n", "\n---\n")
        lines.extend(["", f"--- {path.relative_to(root)} ---", text])
    return "\n".join(lines)


def copy_file(source, destination, mode="644"):
    subprocess.run(["install", f"-Dm{mode}", source, destination], check=True)


def install(prefix):
    # A partial source tree must fail before building or changing the prefix.
    for snapshot in SNAPSHOTS:
        if not snapshot.is_file() or not snapshot.stat().st_size:
            sys.exit(f"Missing or empty bundled catalog: {snapshot}")

    binary, manifests = build()
    notices = sorted(crate_notice(path) for path in manifests)
    data = prefix / "share/termorganize"
    with tempfile.TemporaryDirectory() as tmp:
        rust = Path(tmp) / "RUST-NOTICES.txt"
        rust.write_text(
            "Term Organize Rust dependencies (including build tools)\n\n" + "\n\n".join(notices),
            encoding="utf-8",
        )
        copy_file(rust, data / rust.name)
    copy_file("data/legal/LICENSE.txt", data / "LICENSE.txt")
    copy_file("NOTICE.md", data / "NOTICE.md")
    copy_file("crates/core/vendor/lzfse/LICENSE", data / "LZFSE-LICENSE.txt")

    # A native per-user install shares this directory with the writable cache.
    catalog = data / "catalog"
    catalog.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=catalog) as tmp:
        for snapshot in SNAPSHOTS:
            staged = Path(tmp) / snapshot.name
            copy_file(snapshot, staged)
            try:
                (catalog / snapshot.name).hardlink_to(staged)
            except FileExistsError:
                continue
    copy_file(binary, prefix / "bin/termorganize", "755")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: python3 packaging/install-app.py PREFIX")
    install(Path(sys.argv[1]))
