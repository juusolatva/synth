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
    os.write(fd, sgr(0, (10, 10)))  # a click while off reaches nobody
    os.write(fd, sgr(0, (10, 10), press=False))
    os.write(fd, b"2")
    expect_on_screen(app, cap, "Pattern")
    os.write(fd, b":mouse on\r")
    wait_capture(app, cap, True)
    expect_on_screen(app, cap, "Mouse on")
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
    expect_on_screen(app, cap, "Nothing to undo")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a fader drag changed the level, one u restored it, the next found nothing to undo")
