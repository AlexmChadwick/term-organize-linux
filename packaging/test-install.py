"""Check the three package layouts against Cargo's locked desktop dependency tree."""

import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from configparser import ConfigParser
from pathlib import Path


def inventory():
    tree = subprocess.check_output(
        [
            "cargo",
            "tree",
            "--frozen",
            "-p",
            "termorganize",
            "--edges",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
        text=True,
    )
    expected = set()
    for line in tree.splitlines():
        name, version, *_ = line.split()
        if name not in {"termorganize", "termorganize-core"}:
            expected.add(f"{name} {version.removeprefix('v')}")
    return expected


def check_notices(data, expected):
    for filename, source in {
        "LICENSE.txt": "LICENSE",
        "NOTICE.md": "NOTICE.md",
        "LZFSE-LICENSE.txt": "crates/core/vendor/lzfse/LICENSE",
    }.items():
        assert (data / filename).read_bytes() == Path(source).read_bytes(), filename

    text = (data / "RUST-NOTICES.txt").read_text(encoding="utf-8")
    entries = re.split(r"^Crate: ", text, flags=re.MULTILINE)[1:]
    crates = dict(entry.split("\n", 1) for entry in entries)
    assert len(entries) == len(crates), "Duplicate Rust notice"
    assert crates.keys() == expected, crates.keys() ^ expected
    for crate, notice in crates.items():
        assert notice.startswith("License: "), crate
        assert "Authors: " in notice or "Source: " in notice, crate
        assert re.search(r"^--- (LICEN[CS]E|COPYING)", notice, re.MULTILINE), crate
    return crates


def check_texts(crates):
    # Compare actual upstream files, including separate and nested notices.
    host = subprocess.check_output(["rustc", "--print", "host-tuple"], text=True).strip()
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--format-version",
                "1",
                "--frozen",
                "--filter-platform",
                host,
            ]
        )
    )
    checked = set()
    for package in metadata["packages"]:
        key = f"{package['name']} {package['version']}"
        if key not in crates:
            continue
        checked.add(key)
        assert f"License: {package['license']}" in crates[key], key
        for author in package["authors"]:
            assert author in crates[key], key
        root = Path(package["manifest_path"]).parent
        for path in root.rglob("*"):
            if path.is_file() and re.match(
                r"LICEN[CS]E|COPYRIGHT|NOTICE|COPYING|UNLICENSE|AUTHORS", path.name
            ):
                text = path.read_text(encoding="utf-8").replace("\n\u2014\n", "\n---\n")
                assert text.strip() and text in crates[key], path
    assert checked == crates.keys(), crates.keys() - checked


def stage(prefix):
    subprocess.run([sys.executable, "packaging/install-app.py", prefix], check=True)
    assert os.access(prefix / "bin/termorganize", os.X_OK)
    return prefix / "share/termorganize"


def check_incomplete_source(tmp):
    source = tmp / "partial"
    catalog = source / "data/catalog"
    catalog.mkdir(parents=True)
    prefix = tmp / "incomplete-install"
    installer = Path("packaging/install-app.py").resolve()
    fall, spring = "term-202710.catalog", "term-202730.catalog"

    def expect_failure(invalid):
        result = subprocess.run(
            [sys.executable, installer, prefix], cwd=source, capture_output=True, text=True
        )
        assert result.returncode != 0, invalid
        expected = f"Missing or empty bundled catalog: data/catalog/{invalid}"
        assert expected in result.stderr, result.stderr
        assert not prefix.exists(), "Incomplete source changed the install prefix"

    expect_failure(fall)
    (catalog / spring).symlink_to(Path("data/catalog", spring).resolve())
    expect_failure(fall)
    (catalog / spring).unlink()
    (catalog / fall).symlink_to(Path("data/catalog", fall).resolve())
    expect_failure(spring)
    (catalog / spring).touch()
    expect_failure(spring)
    print("Rejected incomplete sources, an empty directory and an empty snapshot")


def check_user_services(home):
    env = dict(os.environ, HOME=str(home))
    installer = [sys.executable, "packaging/install-user-service.py"]
    binary = home / ".local/bin/termorganize"
    providers = home / ".local/share/dbus-1/services"
    provider = providers / "org.termorganize.TermOrganize.SearchProvider.service"
    units = home / ".config/systemd/user"
    service = units / "termorganize-seat-watch.service"
    timer = units / "termorganize-seat-watch.timer"

    subprocess.run([*installer, "search-provider"], env=env, check=True)
    dbus = ConfigParser(interpolation=None)
    dbus.read(provider, encoding="utf-8")
    command = dbus["D-BUS Service"]["Exec"]
    assert shlex.split(command) == [str(binary), "--search-provider"], command
    assert not service.exists() and not timer.exists(), "Seat checks must remain optional"

    subprocess.run([*installer, "seat-watch"], env=env, check=True)
    systemd = ConfigParser(interpolation=None)
    systemd.read(service, encoding="utf-8")
    command = systemd["Service"]["ExecStart"]
    assert command == f'"{binary}" --seat-watch', command
    assert timer.read_bytes() == (Path("packaging") / timer.name).read_bytes()
    print("Verified both service commands with a space and ampersand in HOME")

    # Start the installed provider outside the source tree. A valid Exec line
    # alone cannot catch a provider that aborts while constructing a reply.
    share = home / ".local/share"
    env.update(XDG_DATA_HOME=str(share), TERMORGANIZE_DATA=str(share / "termorganize"))
    for method, args in (
        ("GetInitialResultSet", ["['CS']"]),
        ("GetSubsearchResultSet", ["['CS 3000']", "['CS', '3000']"]),
        ("GetResultMetas", ["['CS 3000']"]),
        ("GetResultMetas", ["[]"]),
    ):
        subprocess.run(
            [
                "dbus-run-session", "--", "gdbus", "call", "--session",
                "--dest", "org.termorganize.TermOrganize.SearchProvider",
                "--object-path", "/org/termorganize/SearchProvider",
                "--method", f"org.gnome.Shell.SearchProvider2.{method}", *args,
            ],
            env=env,
            cwd=home,
            check=True,
            timeout=30,
        )
    print("Activated the installed provider and received search and metadata replies")


def check_install(tmp):
    check_incomplete_source(tmp)
    expected = inventory()
    native = tmp / "home & test/.local"
    reference = None
    for prefix in (native, tmp / "app", tmp / "AppDir/usr"):
        data = stage(prefix)
        for term in ("202710", "202730"):
            file = f"catalog/term-{term}.catalog"
            assert (data / file).read_bytes() == (Path("data") / file).read_bytes(), file
        crates = check_notices(data, expected)
        if prefix == native:
            check_texts(crates)
            reference = crates
        else:
            assert crates == reference, prefix
        print(f"Verified {len(crates)} Rust dependencies in {prefix}")

    check_user_services(native.parent)
    catalog = native / "share/termorganize/catalog"
    fall, spring = catalog / "term-202710.catalog", catalog / "term-202730.catalog"
    fall.write_bytes(b"refreshed cache fixture")
    spring.unlink()
    stage(native)
    assert fall.read_bytes() == b"refreshed cache fixture"
    assert spring.read_bytes() == Path("data/catalog/term-202730.catalog").read_bytes()
    print("Reinstall preserved the refreshed Fall cache and restored missing Spring")


if __name__ == "__main__":
    os.environ["CARGO_NET_OFFLINE"] = "true"
    with tempfile.TemporaryDirectory() as staging:
        check_install(Path(staging))
