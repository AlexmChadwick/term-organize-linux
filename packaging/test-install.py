"""Check the three package layouts against the tracked catalogs and notices."""

import os
import shlex
import subprocess
import sys
import tempfile
from configparser import ConfigParser
from pathlib import Path


def check_notices(data):
    for filename, source in {
        "LICENSE.txt": "LICENSE",
        "THIRD-PARTY-LICENSES.txt": "THIRD-PARTY-LICENSES.txt",
        "NOTICE.md": "NOTICE.md",
        "LICENSE-LZFSE.txt": "crates/core/vendor/lzfse/LICENSE",
    }.items():
        assert (data / filename).read_bytes() == Path(source).read_bytes(), filename
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    library = "COPYRIGHT-library.html"
    source = Path(sysroot, "share/doc/rust", library)
    assert (data / library).read_bytes() == source.read_bytes(), library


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
    native = tmp / "home & test/.local"
    for prefix in (native, tmp / "app", tmp / "AppDir/usr"):
        data = stage(prefix)
        for term in ("202710", "202730"):
            file = f"catalog/term-{term}.catalog"
            assert (data / file).read_bytes() == (Path("data") / file).read_bytes(), file
        check_notices(data)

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
