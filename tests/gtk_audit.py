"""Inspect a synthetic session under Xvfb using Accerciser and Orca."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Atspi", "2.0")
gi.require_version("Wnck", "3.0")
from gi.repository import GLib
import pyatspi
from accerciser.node import Node

sys.path.append("/usr/share/accerciser/plugins")
from interface_view import InterfaceViewer


def fixture():
    key = {"subject": "CS", "number": "3000"}
    term = "202710"
    return {
        "preferences": {
            "selectedTermCode": term,
            "autoRefreshSeats": False,
            "backgroundRefreshEnabled": False,
        },
        "saved": [{"key": key, "termCode": term}],
        "plans": [{"name": "Example", "termCode": term, "courses": [{"key": key}]}],
        "degreePlans": [{"name": "Example", "terms": [{
            "season": "fall", "year": 2026, "courses": [{"key": key, "label": "CS 3000"}]
        }]}],
        "watchlist": [{"courseKey": key, "termCode": term, "crn": "12345"}],
    }


def settle(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        GLib.MainContext.default().iteration(False)
        time.sleep(0.002)


def keys(*sequence):
    subprocess.run(["xdotool", "key", "--delay", "100", *sequence], check=True)
    settle(0.5)


def walk(root):
    yield root
    for child in root:
        if child:
            yield from walk(child)


def inspect(app, viewer, view, details=True):
    controls = []
    focused = []
    for item in walk(app):
        states = item.getState()
        role = item.getRoleName()
        if states.contains(pyatspi.STATE_FOCUSED):
            viewer.node.acc = item
            viewer.onAccChanged(item)
            focused.append(viewer.label_role.get_text())
        if states.contains(pyatspi.STATE_FOCUSABLE) or role in ("image", "heading", "list"):
            controls.append((role, item.name[:100]))
    print(view, "focus", focused)
    if details:
        print(view, len(controls), "controls and landmarks", controls[24:50], controls[-16:])
    return focused


def action(name):
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.termorganize.TermOrganize",
                    "--object-path", "/org/termorganize/TermOrganize/window/1", "--method",
                    "org.gtk.Actions.Activate", name, "[]", "{}"], check=True)
    settle(1)


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=3)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def audit(executable, folder):
    (folder / "user.json").write_text(json.dumps(fixture()))
    log = folder / "orca.log"
    reader = subprocess.Popen(["orca", "--debug-file", str(log)])
    settle(4)
    try:
        node = Node(None)
    except TypeError:
        node = Node()
    viewer = InterfaceViewer(node, None)
    viewer.init()
    process = subprocess.Popen([executable], env=dict(os.environ, TERMORGANIZE_DATA=str(folder)))
    try:
        for _ in range(60):
            settle(0.5)
            app = next((a for a in node.desktop if a and a.get_process_id() == process.pid), None)
            if app and app.childCount:
                break
        assert app and reader.poll() is None, "Missing application or screen reader"
        settle(1)
        inspect(app, viewer, "Welcome")
        keys("Tab")
        inspect(app, viewer, "Welcome Tab", False)
        keys("Escape")
        settle(1)
        for index, view in enumerate(("Search", "Subjects", "Saved", "Professors", "Rooms",
                                      "Schedules", "Degrees", "Watchlist"), 1):
            keys(f"ctrl+{index}")
            settle(0.4)
            inspect(app, viewer, view)
            keys("Tab")
            inspect(app, viewer, view + " Tab", False)
            keys("shift+Tab")
            if index in (3, 4):
                keys(f"ctrl+{index}")
                target = inspect(app, viewer, view + " before activation", False)
                if index == 4 or "list: Saved courses" in target:
                    keys("Tab")
                keys("Return")
                settle(1)
                inspect(app, viewer, view + " detail")
                if app.childCount > 1:
                    keys("Tab")
                    inspect(app, viewer, view + " detail Tab", False)
                    keys("alt+F4")
                    settle(1)
            if index == 5:
                keys("ctrl+5", "Tab", "Down")
                inspect(app, viewer, "Room results", False)
            if index == 6:
                action("generate")
                inspect(app, viewer, "Schedule preview")
        keys("ctrl+comma")
        inspect(app, viewer, "Preferences")
        for _ in range(4):
            keys("Tab")
            inspect(app, viewer, "Preferences Tab", False)
        keys("alt+F4")
        action("about")
        inspect(app, viewer, "About")
        keys("alt+F4")
        for key, title in (("ctrl+o", "PDF import"), ("ctrl+e", "Export"), ("ctrl+p", "Print")):
            keys(key)
            settle(1)
            inspect(app, viewer, title)
            keys("Tab")
            inspect(app, viewer, title + " Tab", False)
            keys("Escape")
            settle(1)
        assert reader.poll() is None
    finally:
        stop(reader)
        stop(process)
        if log.exists():
            lines = log.read_text(errors="replace").splitlines()
            print("Orca log lines", len(lines))
            for line in lines:
                if "SPEECH OUTPUT" in line:
                    print(line.split(" {")[0][:220])


with tempfile.TemporaryDirectory() as tmp:
    audit(sys.argv[1], Path(tmp))
