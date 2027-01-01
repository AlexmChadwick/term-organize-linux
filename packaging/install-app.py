"""Build the desktop app and stage its binary, catalogs and notices under a prefix."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

SNAPSHOTS = (
    Path("data/catalog/term-202710.catalog"),
    Path("data/catalog/term-202730.catalog"),
)


def build():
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
    for line in result.stdout.splitlines():
        message = json.loads(line)
        if (message["reason"] == "compiler-artifact"
                and message["target"]["name"] == "termorganize" and message["executable"]):
            return Path(message["executable"])
    sys.exit("Cargo did not report the desktop binary")


def library_notice():
    """Find the standard library notices in the toolchain that builds the app."""
    sysroot = subprocess.run(
        ["rustc", "--print", "sysroot"], check=True, stdout=subprocess.PIPE, text=True
    ).stdout.strip()
    notice = Path(sysroot) / "share/doc/rust/COPYRIGHT-library.html"
    if not notice.is_file() or not notice.stat().st_size:
        sys.exit("The Rust toolchain has no COPYRIGHT-library.html. Install stable Rust with rustup.")
    return notice


def copy_file(source, destination, mode="644"):
    subprocess.run(["install", f"-Dm{mode}", source, destination], check=True)


def install(prefix):
    # A partial source tree must fail before building or changing the prefix.
    for snapshot in SNAPSHOTS:
        if not snapshot.is_file() or not snapshot.stat().st_size:
            sys.exit(f"Missing or empty bundled catalog: {snapshot}")

    notice = library_notice()
    binary = build()
    data = prefix / "share/termorganize"
    copy_file("THIRD-PARTY-LICENSES.txt", data / "THIRD-PARTY-LICENSES.txt")
    copy_file("data/legal/LICENSE.txt", data / "LICENSE.txt")
    copy_file("NOTICE.md", data / "NOTICE.md")
    copy_file("crates/core/vendor/lzfse/LICENSE", data / "LICENSE-LZFSE.txt")
    copy_file(notice, data / notice.name)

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
