"""Emit Flatpak sources for all registry packages in the workspace lockfile."""

import json
import tomllib
from pathlib import Path


def sources():
    for package in tomllib.loads(Path("Cargo.lock").read_text())["package"]:
        if "source" not in package:
            continue  # workspace member
        if package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise ValueError(f"Unsupported source for {package['name']}: {package['source']}")
        name = package["name"]
        crate = f"{name}-{package['version']}"
        checksum = package["checksum"]
        dest = f"cargo/vendor/{crate}"
        yield {
            "type": "archive",
            "archive-type": "tar-gzip",
            "url": f"https://static.crates.io/crates/{name}/{crate}.crate",
            "sha256": checksum,
            "dest": dest,
        }
        yield {
            "type": "inline",
            "contents": json.dumps({"package": checksum, "files": {}}),
            "dest": dest,
            "dest-filename": ".cargo-checksum.json",
        }
    yield {
        "type": "inline",
        "contents": Path("packaging/cargo-vendor.config.toml").read_text(),
        "dest": "cargo",
        "dest-filename": "config.toml",
    }


if __name__ == "__main__":
    print(json.dumps(list(sources()), indent=2))
