"""Mouse smoke cases for scripts/smoke-tui.py (standard library only).

Imports only smoke_common: the hyphenated smoke-tui.py cannot be imported.
These run in the default smoke run, not in `--unplug` (no audio dependence)."""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from smoke_common import (  # noqa: E402
    LEAVE_ALT, MOUSE_DISABLE, check, expect_on_screen, quit_cleanly, sgr, shown, start_ui,
)

CAPTURE_MODES = (1000, 1002, 1003, 1015, 1006)
HINT = "Mouse on: :mouse off to select text"
OFF_TEXT = "Mouse off: terminal"

NOTHING_TO_UNDO = "Nothing to undo"


def capture_on(cap):
    """True while every mouse mode crossterm sets is set on the screen model."""
    return all(cap.screen.mode_on(mode) for mode in CAPTURE_MODES)


def capture_off(cap):
    return not any(cap.screen.mode_on(mode) for mode in CAPTURE_MODES)


def disabled_before(raw_bytes, message):
    """True if the capture was switched off in the raw output before `message`."""
    return MOUSE_DISABLE in raw_bytes and message in raw_bytes and raw_bytes.index(MOUSE_DISABLE) < raw_bytes.index(message)


def wait_capture(app, cap, want_on):
    """Reads until capture is on (or off); fails otherwise."""
    pid, fd, label = app
    done = capture_on if want_on else capture_off
    cap.pump(fd, done, 5)
    check(done(cap), label, f"mouse capture not {'on' if want_on else 'off'}; got {cap.describe()}", pid)


def run_mouse_capture(label):
    """Capture is on at start with a hint; `:mouse off` switches it off while the UI
    stays up and renders; `:mouse on` switches it back; quit switches it off before
    the terminal is restored."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    wait_capture(app, cap, True)
    expect_on_screen(app, cap, HINT)
    os.write(fd, b":mouse off\r")
    expect_on_screen(app, cap, OFF_TEXT)
    wait_capture(app, cap, False)
    # A click the app would act on: a lane click on the Arrangement moves the
    # cursor off the clip, so the `clip:` readout disappears. While capture is
    # off the app must ignore it (crossterm parses the bytes either way).
    os.write(fd, b"1ZZ")
    expect_on_screen(app, cap, "zoom 480/col")
    cap.pump(fd, lambda c: clip_status(c) is not None, 5)
    before = clip_status(cap)
    check(before is not None, label, f"no clip readout to observe; got {cap.describe()}", pid)
    ruler, _ = arrangement_rows(cap)
    away = (16 + 40, ruler + 1)  # an empty lane cell past the clip
    os.write(fd, sgr(0, away))
    os.write(fd, sgr(0, away, press=False))
    settle(app, cap, 0.5)
    check(clip_status(cap) == before, label, f"a click while off changed {before!r}; got {cap.describe()}", pid)
    os.write(fd, b":mouse on\r")
    wait_capture(app, cap, True)
    expect_on_screen(app, cap, "Mouse on")
    os.write(fd, sgr(0, away))
    os.write(fd, sgr(0, away, press=False))
    cap.pump(fd, lambda c: clip_status(c) is None, 5)
    check(clip_status(cap) is None, label, f"a click after :mouse on did not move the cursor; got {cap.describe()}", pid)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    ok = MOUSE_DISABLE in cap.raw and cap.raw.rindex(MOUSE_DISABLE) < cap.raw.rindex(LEAVE_ALT)
    check(ok, label, "mouse capture was not switched off before leaving the alternate screen")
    print(f"[{label}] mouse capture on at start, :mouse off and on switch it, quit disables it first")


def run_no_mouse(label):
    """`--no-mouse` starts with capture off and no hint; `:mouse on` turns it on."""
    pid, fd, cap = start_ui(label, ("--no-mouse",))
    app = (pid, fd, label)
    cap.pump(fd, lambda c: False, 0.3)
    check(capture_off(cap), label, f"capture is on with --no-mouse; got {cap.describe()}", pid)
    check(not shown(HINT)(cap), label, "the startup hint shows with --no-mouse", pid)
    os.write(fd, b":mouse on\r")
    wait_capture(app, cap, True)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] --no-mouse starts without capture, :mouse on enables it")


FADER_CAP = "\u25c6"
FADER_READOUT = re.compile(r"fader (\S+)")


def find_glyph(cap, glyph):
    """The first (col, row) of `glyph` on the rendered screen, or None."""
    for row, line in enumerate(cap.screen.text().split("\n")):
        if glyph in line:
            return line.index(glyph), row
    return None


def fader_readout(cap):
    """The cursor strip's fader level from the Mixer's detail line, or None."""
    found = FADER_READOUT.search(cap.screen.text())
    return found.group(1) if found else None


def settle(app, cap, seconds=0.15):
    """Reads whatever the app draws next, so the events written after this are
    read after the ones before it."""
    cap.pump(app[1], lambda c: False, seconds)


def run_mouse_mixer(label):
    """Drags the first strip's fader cap down three rows: the readout changes, `u`
    restores it exactly, and a second `u` finds nothing to undo (the drag was one
    step of a fresh song)."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"4")
    expect_on_screen(app, cap, "fader ")
    before = fader_readout(cap)
    cap_cell = find_glyph(cap, FADER_CAP)
    check(cap_cell is not None, label, f"no fader cap on screen; got {cap.describe()}", pid)
    col, row = cap_cell
    os.write(fd, sgr(0, (col, row)))
    settle(app, cap)
    for step in (1, 2, 3):
        os.write(fd, sgr(0, (col, row + step), motion=True))
        settle(app, cap)
    os.write(fd, sgr(0, (col, row + 3), press=False))
    cap.pump(fd, lambda c: fader_readout(c) != before, 5)
    moved = fader_readout(cap)
    check(moved not in (None, before), label, f"fader readout {before!r} did not change; got {cap.describe()}", pid)
    os.write(fd, b"u")
    cap.pump(fd, lambda c: fader_readout(c) == before, 5)
    check(fader_readout(cap) == before, label, f"u did not restore {before!r}; got {cap.describe()}", pid)
    os.write(fd, b"u")
    expect_on_screen(app, cap, NOTHING_TO_UNDO)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a fader drag changed the level, one u restored it, the next found nothing to undo")


CLIP_STATUS = re.compile(r"clip: Pattern 1 \(bar (\d+)\.1, (\d+) bars?\)")


def clip_status(cap):
    """The arrangement's `clip:` readout, or None while it says `no clip`."""
    found = CLIP_STATUS.search(cap.screen.text())
    return found.group(0) if found else None


def arrangement_rows(cap):
    """`(ruler row index, text lines)` of the Arrangement under its title."""
    lines = cap.screen.text().split("\n")
    title = next(i for i, row in enumerate(lines) if "Arrangement" in row and "snap" in row)
    return title + 1, lines


def drag_cells(app, cap, start, end):
    """Presses at `start`, drags to `end` and releases, as three ordered writes."""
    fd = app[1]
    os.write(fd, sgr(0, start))
    settle(app, cap)
    os.write(fd, sgr(0, end, motion=True))
    settle(app, cap)
    os.write(fd, sgr(0, end, press=False))
    settle(app, cap)


def run_mouse_arrangement(label):
    """At 480 ticks a column the default clip is 32 cells wide: a lane click moves
    the cursor (the `clip:` readout follows), dragging the clip one bar right and
    dragging its last cell one bar left each change the readout, `u` restores it
    exactly, and after both are undone a further `u` finds nothing to undo. Ctrl-wheel
    changes the zoom text and Alt-wheel scrolls the ruler."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"1ZZ")
    expect_on_screen(app, cap, "zoom 480/col")
    cap.pump(fd, lambda c: clip_status(c) is not None, 5)
    ruler, lines = arrangement_rows(cap)
    start = clip_status(cap)
    check(start is not None and "4 bars" in start, label, f"no 4-bar clip readout; got {cap.describe()}", pid)
    clip_row = ruler + 1
    # The ruler's bar marks: bar 1 at column 16, a bar is 8 cells.
    check(lines[ruler][16:17] == "1" and lines[ruler][24:25] == "2", label, f"unexpected ruler {lines[ruler]!r}", pid)
    # An empty lane cell past the clip: the cursor leaves the clip.
    os.write(fd, sgr(0, (16 + 40, clip_row)))
    os.write(fd, sgr(0, (16 + 40, clip_row), press=False))
    cap.pump(fd, lambda c: clip_status(c) is None, 5)
    check(clip_status(cap) is None, label, f"a lane click did not move the cursor; got {cap.describe()}", pid)
    os.write(fd, sgr(0, (16 + 4, clip_row)))
    os.write(fd, sgr(0, (16 + 4, clip_row), press=False))
    cap.pump(fd, lambda c: clip_status(c) == start, 5)
    check(clip_status(cap) == start, label, f"clicking the clip did not select it; got {cap.describe()}", pid)
    # Drag the clip one bar (8 cells) right.
    drag_cells(app, cap, (16 + 4, clip_row), (16 + 12, clip_row))
    cap.pump(fd, lambda c: clip_status(c) not in (None, start), 5)
    moved = clip_status(cap)
    check(moved not in (None, start) and "bar 2.1" in moved, label, f"clip drag gave {moved!r}; got {cap.describe()}", pid)
    os.write(fd, b"u")
    cap.pump(fd, lambda c: clip_status(c) == start, 5)
    check(clip_status(cap) == start, label, f"u did not restore {start!r}; got {cap.describe()}", pid)
    # Drag the clip's last cell (column 16 + 31) one bar left.
    drag_cells(app, cap, (16 + 31, clip_row), (16 + 23, clip_row))
    cap.pump(fd, lambda c: clip_status(c) not in (None, start), 5)
    resized = clip_status(cap)
    check(resized is not None and "3 bars" in resized, label, f"resize gave {resized!r}; got {cap.describe()}", pid)
    os.write(fd, b"u")
    cap.pump(fd, lambda c: clip_status(c) == start, 5)
    check(clip_status(cap) == start, label, f"u did not restore {start!r}; got {cap.describe()}", pid)
    os.write(fd, b"u")
    expect_on_screen(app, cap, NOTHING_TO_UNDO)
    # Ctrl-wheel up zooms in; Alt-wheel down scrolls the ruler sideways.
    os.write(fd, sgr(64, (16 + 10, clip_row), ctrl=True))
    expect_on_screen(app, cap, "zoom 240/col")
    before = arrangement_rows(cap)[1][ruler]
    os.write(fd, sgr(65, (16 + 10, clip_row), alt=True))
    cap.pump(fd, lambda c: arrangement_rows(c)[1][ruler] != before, 5)
    check(arrangement_rows(cap)[1][ruler] != before, label, f"Alt-wheel did not scroll; got {cap.describe()}", pid)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a lane click, a clip move and a resize drag, u, and Ctrl/Alt-wheel behave")


CURSOR_READOUT = re.compile(r"([A-G]#?-?\d) step (\d+)/\d+ vel (\d+|-)")
ROLL_TOP_ROW = 4
ROLL_BOTTOM_ROW = 35


def pattern_cursor(cap):
    """`(pitch name, step, velocity)` of the Pattern status line, or None."""
    found = CURSOR_READOUT.search(cap.screen.text())
    return found.groups() if found else None


def pattern_body(cap):
    """The Pattern screen between the tabs and the status line."""
    return cap.screen.text().split("\n")[ROLL_TOP_ROW:ROLL_BOTTOM_ROW]


def pitch_row(cap, name):
    """The screen row of the piano key `name` (like "C4") in the Pattern."""
    for row, line in enumerate(cap.screen.text().split("\n")):
        if line[1:6].rstrip() == name:
            return row
    return None


def run_mouse_pattern(label):
    """A grid click puts the cursor on its column and pitch (the status line
    follows). After settling past the double-click window, a double click (four
    events in one write) adds a note: the cursor readout shows its velocity.
    Dragging the note one cell right moves it (and the cursor with it); `u`
    undoes the drag (one step, `h` returns the cursor), the next `u` restores the screen from before the note exactly, and a third
    finds nothing to undo."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    expect_on_screen(app, cap, "Pattern 1")
    cap.pump(fd, lambda c: pitch_row(c, "C4") is not None, 5)
    c4 = pitch_row(cap, "C4")
    check(c4 is not None, label, f"no C4 key on screen; got {cap.describe()}", pid)
    grid_x = 6  # the border and the five-cell key column
    # Column 8 is tick 960 (step 5 of the 1/16 grid); D4 is two rows above C4.
    cell = (grid_x + 8, c4 - 2)
    os.write(fd, sgr(0, cell))
    os.write(fd, sgr(0, cell, press=False))
    cap.pump(fd, lambda c: pattern_cursor(c) == ("D4", "5", "-"), 5)
    check(pattern_cursor(cap) == ("D4", "5", "-"), label, f"click gave {pattern_cursor(cap)}; got {cap.describe()}", pid)
    # Another cell, clicked once, then left alone past the 350 ms window.
    target = (grid_x + 16, c4 - 4)
    os.write(fd, sgr(0, target))
    os.write(fd, sgr(0, target, press=False))
    cap.pump(fd, lambda c: pattern_cursor(c) == ("E4", "9", "-"), 5)
    check(pattern_cursor(cap) == ("E4", "9", "-"), label, f"click gave {pattern_cursor(cap)}; got {cap.describe()}", pid)
    settle(app, cap, 0.6)
    before = pattern_body(cap)
    # One write: press, release, press, release, so the pair is read in one drain.
    os.write(fd, sgr(0, target) + sgr(0, target, press=False) + sgr(0, target) + sgr(0, target, press=False))
    cap.pump(fd, lambda c: pattern_cursor(c) not in (None, ("E4", "9", "-")), 5)
    added = pattern_cursor(cap)
    check(added is not None and added[:2] == ("E4", "9") and added[2] != "-", label, f"double click gave {added}; got {cap.describe()}", pid)
    with_note = pattern_body(cap)
    # Dragging the note one cell right moves it one snap: one more step.
    drag_cells(app, cap, target, (target[0] + 1, target[1]))
    cap.pump(fd, lambda c: pattern_body(c) != with_note, 5)
    check(pattern_body(cap) != with_note, label, f"the drag did not move the note; got {cap.describe()}", pid)
    os.write(fd, b"u")
    cap.pump(fd, lambda c: pattern_body(c) == with_note, 5)
    # The cursor moved with the note, as after the keys' move, and `u` leaves it
    # there: `h` puts it back, then the screen is the one from before the drag.
    os.write(fd, b"h")
    cap.pump(fd, lambda c: pattern_body(c) == with_note, 5)
    check(pattern_body(cap) == with_note, label, f"u did not undo the drag; got {cap.describe()}", pid)
    os.write(fd, b"u")
    cap.pump(fd, lambda c: pattern_body(c) == before, 5)
    check(pattern_body(cap) == before, label, f"u did not restore the screen; got {cap.describe()}", pid)
    os.write(fd, b"u")
    expect_on_screen(app, cap, NOTHING_TO_UNDO)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a grid click placed the cursor, a double click added a note, a drag moved it, two u undid both, a third found nothing to undo")


VELOCITY_ROW = re.compile(r"Velocity sens\s+(\S+) ([█░]{8})")


def velocity_bar(cap):
    """`(value text, bar)` of the Instrument's "Velocity sens" row, or None."""
    found = VELOCITY_ROW.search(cap.screen.text())
    return found.groups() if found else None


def run_mouse_instrument(label):
    """Pressing the value bar of "Velocity sens" on its last cell and dragging to
    its first changes the value (the bar follows), `u` restores the exact text,
    and a second `u` finds nothing to undo (the drag was one step)."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"3")
    expect_on_screen(app, cap, "Velocity sens")
    before = velocity_bar(cap)
    check(before is not None, label, f"no Velocity sens row; got {cap.describe()}", pid)
    row = next(i for i, line in enumerate(cap.screen.text().split("\n")) if "Velocity sens" in line)
    line = cap.screen.text().split("\n")[row]
    first = line.index(before[1])
    last = first + len(before[1]) - 1
    drag_cells(app, cap, (last, row), (first, row))
    cap.pump(fd, lambda c: velocity_bar(c) not in (None, before), 5)
    moved = velocity_bar(cap)
    check(moved not in (None, before), label, f"the bar drag did not change {before}; got {cap.describe()}", pid)
    os.write(fd, b"u")
    cap.pump(fd, lambda c: velocity_bar(c) == before, 5)
    check(velocity_bar(cap) == before, label, f"u did not restore {before}; got {cap.describe()}", pid)
    os.write(fd, b"u")
    expect_on_screen(app, cap, NOTHING_TO_UNDO)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a value bar drag changed the parameter, one u restored it, the next found nothing to undo")
