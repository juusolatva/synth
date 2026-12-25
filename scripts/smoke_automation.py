"""The automation case of smoke-tui.py: a filter cutoff lane made from the
Instrument screen and edited in the panel by keys and by mouse, on the debug
null device."""
import os
import re

from smoke_common import check, expect_on_screen, quit_cleanly, sgr, start_ui
from smoke_mouse import drag_cells, find_glyph, settle
from smoke_piano import NULL_AUDIO

POINT = "\u25cf"
PLAYING, STOPPED = "\u25b6 ", "\u25a0 "
# The graph starts after the border and the 15 cells of the lane names.
GRAPH_X = 16
NO_LANE = "No automation on this track."
TITLE_VALUE = re.compile(r"Automation {2}Filter cutoff {2}(\S+) Hz")


def title_row(cap):
    """The screen row of the panel's title, or None while the panel is closed."""
    at = find_glyph(cap, "Automation ")
    return None if at is None else at[1]


def cutoff_value(cap):
    """The cutoff at the cursor as the panel's title says it, or None."""
    found = TITLE_VALUE.search(cap.screen.text())
    return found.group(1) if found else None


def points(cap):
    """The (col, row) of every point drawn in the panel's graph."""
    top = title_row(cap)
    if top is None:
        return []
    lines = cap.screen.text().split("\n")
    return [
        (col, row)
        for row in range(top + 1, len(lines))
        for col, glyph in enumerate(lines[row])
        if glyph == POINT
    ]


def expect(app, cap, read, wanted):
    """Waits until `read(cap)` is `wanted`."""
    pid, fd, label = app
    cap.pump(fd, lambda c: read(c) == wanted, 5)
    got = read(cap)
    check(got == wanted, label, f"{read.__name__}: {got!r}, not {wanted!r}; got {cap.describe()}", pid)


def point_count(cap):
    return len(points(cap))


def make_cutoff_lane(app, cap):
    """Scrolls the Instrument list to the filter, selects the cutoff and `A`."""
    pid, fd, label = app
    os.write(fd, b"3")
    expect_on_screen(app, cap, "(from Pattern)")
    at = None
    # Wheels until the filter shows, however many rows stand above it.
    for _ in range(20):
        os.write(fd, sgr(65, (10, 12)))
        settle(app, cap)
        at = find_glyph(cap, "Cutoff ")
        if at is not None:
            break
    check(at is not None, label, f"no cutoff row; got {cap.describe()}", pid)
    os.write(fd, sgr(0, at) + sgr(0, at, press=False))
    settle(app, cap)
    os.write(fd, b"A")
    expect(app, cap, cutoff_value, "2000")


def keys_part(app, cap):
    """A value step and its undo, playing and closing the panel."""
    pid, fd, label = app
    os.write(fd, b"k")
    cap.pump(fd, lambda c: cutoff_value(c) not in (None, "2000"), 5)
    check(cutoff_value(cap) not in (None, "2000"), label, f"k changed nothing; got {cap.describe()}", pid)
    os.write(fd, b"u")
    expect(app, cap, cutoff_value, "2000")
    os.write(fd, b" ")
    expect_on_screen(app, cap, PLAYING)
    os.write(fd, b" ")
    expect_on_screen(app, cap, STOPPED)
    os.write(fd, b"A")
    expect(app, cap, title_row, None)


def mouse_part(app, cap):
    """A double click adds a point, a drag moves it, and undo takes back each
    as one step, the lane last."""
    pid, fd, label = app
    os.write(fd, b"A\x1b")
    expect(app, cap, point_count, 1)
    (first,) = points(cap)
    top = title_row(cap) + 1
    cell = (GRAPH_X + 16, top + 1)
    click = sgr(0, cell) + sgr(0, cell, press=False)
    os.write(fd, click + click)
    expect(app, cap, points, sorted([cell, first], key=lambda at: (at[1], at[0])))
    added = cutoff_value(cap)
    settle(app, cap, 0.5)
    moved = (cell[0] + 8, cell[1] + 4)
    drag_cells(app, cap, cell, moved)
    expect(app, cap, points, sorted([first, moved], key=lambda at: (at[1], at[0])))
    check(cutoff_value(cap) not in (None, added), label, f"the drag left {added} Hz; got {cap.describe()}", pid)
    os.write(fd, b"u")
    expect(app, cap, points, sorted([cell, first], key=lambda at: (at[1], at[0])))
    os.write(fd, b"u")
    expect(app, cap, points, [first])
    os.write(fd, b"u")
    expect_on_screen(app, cap, NO_LANE)


def run_automation(label):
    """`A` on the cutoff makes a lane; keys and mouse edit it."""
    pid, fd, cap = start_ui(label, (), {"env": NULL_AUDIO, "app_args": []})
    app = (pid, fd, label)
    make_cutoff_lane(app, cap)
    keys_part(app, cap)
    mouse_part(app, cap)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a cutoff lane made, edited, undone and played; a point added and dragged by mouse")
