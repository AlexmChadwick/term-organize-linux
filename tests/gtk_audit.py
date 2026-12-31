"""Inspect a synthetic session under Xvfb using Accerciser and Orca."""
import json
import os
from contextlib import ExitStack
from pathlib import Path
import re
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


def spoke_room_times(room, speech):
    """The focused room and both kinds of interval must occur in one utterance.

    >>> free = "Example 100 at 7:00 AM, Free until 9:00 AM. Free 7:00 AM to 9:00 AM."
    >>> occupied = "CS 3000 9:00 AM to 10:30 AM"
    >>> room = free + " " + occupied
    >>> spoke_room_times(room, ["Room availability"])
    False
    >>> spoke_room_times(room, [free, occupied])
    False
    >>> spoke_room_times(room, [room.replace("100", "101")])
    False
    >>> spoke_room_times(free, [free])
    False
    >>> status = "Example 100 at 7:00 AM, Free until 9:00 AM. " + occupied
    >>> spoke_room_times(status, [status])
    False
    >>> spoke_room_times(room, ["SPEECH OUTPUT: '" + room + ".'"])
    True
    """
    interval = r"\d{1,2}:\d{2} [AP]M to \d{1,2}:\d{2} [AP]M"
    if not re.search(rf"\bFree {interval}", room):
        return False
    if not re.search(rf"\b[A-Z]+ \d\w* {interval}", room):
        return False
    return any(room in line for line in speech)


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


def capture(view):
    # Only the disposable Xvfb job supplies a screenshot directory.
    if len(sys.argv) > 2:
        directory = Path(sys.argv[2])
        directory.mkdir(exist_ok=True)
        subprocess.run(["scrot", str(directory / f"{view}.png")], check=True)


def walk(root):
    yield root
    for child in root:
        if child:
            yield from walk(child)


# Strings reported by the English GTK 4.14 AT-SPI backend. A role on its
# own is insufficient for a row because the user needs its accessible name.
AREAS = (
    ("Search", "entry: Search courses", "toggle button: All course levels"),
    ("Subjects", "list item: ", "push button: Sort by Code"),
    ("Saved", "list item: CS 3000", "Main menu"),
    ("Professors", "entry: Search professors", "list item: "),
    ("Rooms", "entry: Search buildings", "list item: "),
    ("Schedules", "push button: New schedule", "list item: Example"),
    ("Degrees", "push button: New degree plan", "push button: Import PDF"),
    ("Watchlist", "push button: Check seats", "CRN 12345"),
)


def inspect(app, viewer, view, expected="", landmark=None):
    # A page change replaces the tree. Retry from the application root if a
    # proxy expires or GTK is still building the next page.
    deadline = time.monotonic() + 15
    while True:
        focused = []
        found = landmark is None
        try:
            for item in walk(app):
                if not found and item.name == landmark:
                    found = True
                if item.getState().contains(pyatspi.STATE_FOCUSED):
                    viewer.node.acc = item
                    viewer.onAccChanged(item)
                    focused.append(viewer.label_role.get_text())
            match = next((name for name in focused if expected in name), None)
            if found and (not expected or match):
                print(view, "focus", focused)
                if not view.endswith(" Tab"):
                    capture(view)
                return match
        except GLib.Error:
            if time.monotonic() >= deadline:
                raise
        if time.monotonic() >= deadline:
            if not found:
                raise AssertionError(f"{view} missing {landmark!r}")
            raise AssertionError(f"{view} expected {expected!r}, got {focused!r}")
        settle(0.4)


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


def traverse(app, viewer):
    inspect(app, viewer, "Welcome")
    keys("Tab")
    inspect(app, viewer, "Welcome Tab", "push button: Continue")
    keys("Escape")
    settle(1)
    for index, (view, expected, target) in enumerate(AREAS, 1):
        keys(f"ctrl+{index}")
        settle(0.4)
        inspect(app, viewer, view, expected)
        keys("Tab")
        inspect(app, viewer, view + " Tab", target)
        keys("shift+Tab")
        if view in ("Saved", "Professors"):
            keys(f"ctrl+{index}")
            if view == "Professors":
                keys("Tab")
            keys("Return")
            settle(1)
            title = "Save CS 3000" if view == "Saved" else "All professors"
            inspect(app, viewer, view + " detail", title)
            keys("Tab")
            next_control = "Add CS 3000 to schedule" if view == "Saved" else "list item: CRN"
            inspect(app, viewer, view + " detail Tab", next_control)
            keys("alt+F4")
            settle(1)
        if view == "Rooms":
            keys("ctrl+5", "Tab", "Down")
            row = inspect(app, viewer, "Room results", "list item: ")
            room = row.removeprefix("list item: ")
        if view == "Schedules":
            action("generate")
            inspect(app, viewer, "Schedule preview", landmark="Meeting times")
            # The chart sits below the survey in the right pane at 18 pt.
            subprocess.run(["xdotool", "mousemove", "1050", "350", "click",
                            "--repeat", "160", "--delay", "20", "5"], check=True)
            settle(1)
            capture("Week")
            # Its 38em minimum height is about 912px at 18pt and 96dpi.
            # Detect a desktop quietly reverting to the default text size.
            week = next(item for item in walk(app) if item.getRole() == pyatspi.ROLE_IMAGE
                        and item.name.startswith("Week view."))
            width, height = week.queryComponent().getSize()
            print("Rendered week size", width, height)
            assert height >= 800, "large text was not applied to the week chart"

    keys("ctrl+comma")
    inspect(app, viewer, "Preferences", "Color scheme")
    for control in ("Show weekends", "Check watched sections",
                    "spin button: Minutes between seat checks"):
        keys("Tab")
        inspect(app, viewer, "Preferences Tab", control)
    keys("alt+F4")
    action("about")
    inspect(app, viewer, "About", "push button: ")
    keys("alt+F4")
    # The portal may own these windows, so record their observed focus
    # without requiring a particular file chooser or printer backend.
    for key, title in (("ctrl+o", "PDF import"), ("ctrl+e", "Export"), ("ctrl+p", "Print")):
        keys(key)
        settle(1)
        inspect(app, viewer, title)
        keys("Tab")
        inspect(app, viewer, title + " Tab")
        keys("Escape")
        settle(1)
    return room


def audit(executable, folder):
    (folder / "user.json").write_text(json.dumps(fixture()))
    log = folder / "orca.log"
    with ExitStack() as cleanup:
        reader = subprocess.Popen(["orca", "--debug-file", str(log)])
        cleanup.callback(stop, reader)
        settle(4)
        # Accerciser 3.46 added a window manager argument to Node.
        try:
            node = Node(None)
        except TypeError:
            node = Node()
        viewer = InterfaceViewer(node, None)
        viewer.init()
        warnings = folder / "gtk.log"
        stderr = cleanup.enter_context(warnings.open("w"))
        process = subprocess.Popen([executable], stderr=stderr,
                                   env=dict(os.environ, TERMORGANIZE_DATA=str(folder)))
        cleanup.callback(stop, process)
        for _ in range(60):
            settle(0.5)
            app = next((a for a in node.desktop if a and a.get_process_id() == process.pid), None)
            if app and app.childCount:
                break
        assert app and reader.poll() is None, "Missing application or screen reader"
        settle(1)
        room = traverse(app, viewer)
        assert reader.poll() is None
    for line in warnings.read_text(errors="replace").splitlines():
        print(line)
        assert "exceeds AdwApplicationWindow" not in line and "Gtk-CRITICAL" not in line, line
    lines = log.read_text(errors="replace").splitlines()
    speech = [line.split(" {")[0] for line in lines if "SPEECH OUTPUT" in line]
    assert spoke_room_times(room, speech), f"Orca did not announce intervals for {room!r}"
    print("Orca spoke the focused room:", room)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        audit(sys.argv[1], Path(tmp))
