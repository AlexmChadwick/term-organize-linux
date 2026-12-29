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


def inspect(app, viewer, view):
    controls = []
    for item in walk(app):
        states = item.getState()
        role = item.getRoleName()
        if states.contains(pyatspi.STATE_FOCUSED):
            viewer.node.acc = item
            viewer.onAccChanged(item)
            print(view, "focus", viewer.label_role.get_text()[:240])
        if states.contains(pyatspi.STATE_FOCUSABLE) or role in ("image", "heading", "list box"):
            controls.append((role, item.name))
    print(view, len(controls), "controls and landmarks", controls[:46])


def audit(executable, folder):
    (folder / "user.json").write_text(json.dumps(fixture()))
    log = folder / "orca.log"
    reader = subprocess.Popen(["orca", "--debug-file", str(log)])
    settle(3)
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
        keys("Return")
        for index, view in enumerate(("Search", "Subjects", "Saved", "Professors", "Rooms",
                                      "Schedules", "Degrees", "Watchlist"), 1):
            keys(f"ctrl+{index}")
            inspect(app, viewer, view)
            keys("Tab")
            inspect(app, viewer, view + " Tab")
            keys("shift+Tab")
            if index in (3, 4):
                if index == 4:
                    keys("Tab")
                keys("Return")
                if app.childCount > 1:
                    inspect(app, viewer, view + " detail")
                    keys("alt+F4")
            if index == 5:
                keys("Tab", "Tab")
                inspect(app, viewer, "Room results")
            if index == 6:
                keys("Tab", "Tab", "Return")
                inspect(app, viewer, "Schedule preview")
        keys("ctrl+comma")
        inspect(app, viewer, "Preferences")
        keys("alt+F4")
        subprocess.run(["gdbus", "call", "--session", "--dest", "org.termorganize.TermOrganize",
                        "--object-path", "/org/termorganize/TermOrganize/window/1", "--method",
                        "org.gtk.Actions.Activate", "about", "[]", "{}"])
        settle(1)
        inspect(app, viewer, "About")
        assert reader.poll() is None
    finally:
        process.terminate()
        reader.terminate()
        process.wait(timeout=10)
        reader.wait(timeout=10)
        if log.exists():
            lines = log.read_text(errors="replace").splitlines()
            for line in lines:
                if "SPEECH OUTPUT" in line:
                    print(line[:180])


with tempfile.TemporaryDirectory() as tmp:
    audit(sys.argv[1], Path(tmp))
