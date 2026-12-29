"""Install the per-user search provider or the optional seat watch units."""

import argparse
import shlex
import shutil
import sys
from pathlib import Path


def install(service):
    home = Path.home()
    binary = str(home / ".local/bin/termorganize")
    if not home.is_absolute() or "\n" in binary or "\r" in binary:
        sys.exit("HOME must be an absolute, single-line path")

    if service == "search-provider":
        directory = home / ".local/share/dbus-1/services"
        name = "org.termorganize.TermOrganize.SearchProvider.service"
        # D-Bus unescapes the service file before parsing the command line.
        command = shlex.quote(binary).replace("\\", "\\\\")
    else:
        directory = home / ".config/systemd/user"
        name = "termorganize-seat-watch.service"
        # systemd parses double-quoted words and expands % specifiers.
        escaped = binary.replace("\\", "\\\\").replace('"', '\\"').replace("%", "%%")
        command = f'"{escaped}"'

    templates = Path(__file__).parent
    template = (templates / name).read_text(encoding="utf-8")
    rendered = template.replace("/usr/bin/termorganize", command)
    directory.mkdir(parents=True, exist_ok=True)
    (directory / name).write_text(rendered, encoding="utf-8")
    if service == "seat-watch":
        shutil.copy(templates / "termorganize-seat-watch.timer", directory)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("service", choices=("search-provider", "seat-watch"))
    install(parser.parse_args().service)
