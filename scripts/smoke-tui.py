#!/usr/bin/env python3
"""Smoke test: start the TUI in a pseudo-terminal, quit it, and check that it
exits cleanly and restores the terminal (PLAN.md M0 "done when").

usage: scripts/smoke-tui.py [--with-audio] [--unplug] [--release] [path/to/synth]   (default: target/debug/synth); runs from any directory

By default the app runs with --no-audio so the test works without a sound
device (CI). --with-audio opens the real default device (nothing is played).
--unplug runs only the "unplug and recover" check: a scripted null audio device
(SYNTH_SMOKE_AUDIO_LOSS_MS) dies 500 ms in, the app rebuilds it, and the status
line must say "Audio restored on null device (open #5)" (no fallback); a second
run does the same with the Mixer open (no clip latch may survive the rebuild).
Text checks look at a small screen model (class Screen) fed with the pty output,
because ratatui redraws only changed cells and moves the cursor over unchanged
ones, so words are not contiguous in the raw byte stream. Checks about escape
sequences and their order stay on the raw bytes.
Needs a debug build: the panic check uses SYNTH_SMOKE_PANIC and the unplug check
SYNTH_SMOKE_AUDIO_LOSS_MS, which release builds ignore. --release leaves out the
checks that need one, for the binary of a release.
"""
import os
import re
import shutil
import signal
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import smoke_common  # noqa: E402
import smoke_automation  # noqa: E402
import smoke_matrix  # noqa: E402
import smoke_mouse  # noqa: E402
import smoke_midi  # noqa: E402
import smoke_piano  # noqa: E402
import smoke_presets  # noqa: E402
import smoke_record  # noqa: E402
import smoke_recover  # noqa: E402
from smoke_common import (  # noqa: E402
    ENTER_ALT, LEAVE_ALT, READY, Capture, check, expect_gone, expect_on_screen,
    finish, quit_cleanly, raw, sgr, shown, spawn, start_ui, wait_or_kill,
)

ARGS = sys.argv[1:]
WITH_AUDIO = "--with-audio" in ARGS
UNPLUG = "--unplug" in ARGS
RELEASE = "--release" in ARGS
ARGS = [a for a in ARGS if a not in ("--with-audio", "--unplug", "--release")]
smoke_common.configure(smoke_common.resolve_bin(ARGS[0] if ARGS else None, "target/debug/synth"), [] if WITH_AUDIO else ["--no-audio"])
NOT_RESTORED_BEFORE_PANIC = "terminal not restored before the panic message"
MOUSE_NOT_DISABLED_BEFORE_PANIC = "mouse capture not switched off before the panic message"
PANIC_MSG = b"intentional panic"
SHOW_CURSOR = b"\x1b[?25h"
CURSOR_NOT_SHOWN_BEFORE_PANIC = "cursor not shown before the panic message"
NOTE_BLOCK = "\u2588"  # a note start in the piano roll
CURSOR_ON_NOTE = "\u2592"  # a hit under the cursor
TRACK1_ROW = "1 Track 1"  # the first track row of the Arrangement
# The debug null device succeeds again on its 5th open (crates/frontend/src/null_audio.rs).
REBUILT_LABEL = "null device (open #5)"
RESTORED_OK = f"Audio restored on {REBUILT_LABEL}"
# A null device that renders the engine and is not lost within the test.
MIXER_AUDIO = {"env": {"SYNTH_SMOKE_AUDIO_LOSS_MS": "600000"}, "app_args": []}
METER_GLYPHS = ("\u2588", "\u2587", "\u2586", "\u2585", "\u2584")  # full and 7/8..4/8 blocks


def track_flags(cap, name):
    """The two flag cells ("M", "S") under the Arrangement header of track `name`
    (a row like ">1 Track 1"), or None while that header is not on screen."""
    lines = cap.screen.text().splitlines()
    header = re.compile(rf"[> ]{re.escape(name)}")
    for above, below in zip(lines, lines[1:]):
        found = header.search(above)
        if found:
            return below[found.start() + 2 : found.start() + 4]
    return None


def expect_track_flags(app, cap, name, flags):
    """Reads until the header of track `name` shows exactly `flags` in its flag cells."""
    pid, fd, label = app
    cap.pump(fd, lambda c: track_flags(c, name) == flags, 5)
    got = track_flags(cap, name)
    check(got == flags, label, f"expected flags {flags!r} under {name!r}, got {got!r}; got {cap.describe()}", pid)


def run_quit(keys, label, extra_args=(), refusal=None):
    """Starts the app, sends `keys`, and checks it exits 0 with the terminal restored.

    With `refusal=(text, more_keys)` the first `keys` must not quit: `text` has to
    appear on screen, and `more_keys` are sent afterwards to quit."""
    pid, fd, cap = start_ui(label, extra_args)
    os.write(fd, keys)
    if refusal is not None:
        text, more_keys = refusal
        expect_on_screen((pid, fd, label), cap, text)
        os.write(fd, more_keys)
    quit_cleanly((pid, fd, label), cap)
    check(not WITH_AUDIO or "Output:" in cap.screen.text(), label, "audio did not open (no 'Output:' line on screen)")
    print(f"[{label}] started{' with audio' if WITH_AUDIO else ''}, quit with exit 0, terminal restored")


def run_demo_song(label):
    """The demo song opens and quits. A copy, so that no recovery file beside the
    one in the repository is met."""
    with tempfile.TemporaryDirectory(prefix="synth-smoke-") as directory:
        song = shutil.copy(os.path.join(smoke_common.ROOT, "songs", "demo.song.ron"), directory)
        run_quit(b"q", label, [song])


def restored_before(out, msg):
    """True if the terminal was restored and `msg` was printed after that (raw bytes)."""
    return LEAVE_ALT in out and msg in out and out.index(LEAVE_ALT) < out.index(msg)


def check_panic_aborted(pid, fd, cap, label):
    """After a panic: the app died of SIGABRT and restored the terminal before its message."""
    status = wait_or_kill(pid, label)
    os.close(fd)
    aborted = os.WIFSIGNALED(status) and os.WTERMSIG(status) == 6
    check(aborted, label, f"expected SIGABRT (panic = abort), got status {status}")
    check(restored_before(cap.raw, PANIC_MSG), label, NOT_RESTORED_BEFORE_PANIC)
    # Capture is on by default, and the panic hook switches it off first.
    check(smoke_mouse.disabled_before(cap.raw, PANIC_MSG), label, MOUSE_NOT_DISABLED_BEFORE_PANIC)
    # Drawing hides the cursor and ratatui's restore does not show it again.
    shown_at = cap.raw.rfind(SHOW_CURSOR, 0, cap.raw.index(PANIC_MSG))
    check(shown_at >= 0, label, CURSOR_NOT_SHOWN_BEFORE_PANIC)


def run_panic(label):
    """Checks that a panic aborts the app and restores the terminal before the message."""
    pid, fd = spawn({"SYNTH_SMOKE_PANIC": "1"})  # aborts on its own after the first frame
    cap = Capture()
    # The message is printed after the terminal is restored, so read until it
    # arrives; stopping at LEAVE_ALT raced with the message (seen in CI).
    cap.pump(fd, raw(PANIC_MSG), 10)
    check_panic_aborted(pid, fd, cap, label)
    print(f"[{label}] panic aborted the process and the terminal was restored first")


def run_instrument(label):
    """Opens the Instrument screen, edits a parameter, sets the gate, auditions
    (no engine here: the app only says so) and quits cleanly."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"3")
    expect_on_screen(app, cap, "FILTER")
    # The screen has no "Instrument" title; its header line names the track's source.
    expect_on_screen(app, cap, "(from Pattern)")
    os.write(fd, b"jlh0")
    os.write(fd, b":gate 400\r")
    expect_on_screen(app, cap, "400 ms")
    os.write(fd, b"a")
    time.sleep(0.2)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] instrument screen edited and auditioned, quit with exit 0, terminal restored")


def run_arrangement(label):
    """Opens the Arrangement screen: tab, ruler bar 1, the default song's track
    and its clip label; quits cleanly."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"1")
    expect_on_screen(app, cap, "Arrangement")
    for text in ("1 Arr", "Track 1", "Pattern 1", "clip: Pattern 1 (bar 1.1, 4 bars)"):
        expect_on_screen(app, cap, text)
    # The ruler row is the one under the title: bar 1 at the first clip column
    # (after the border and the 15-cell header), bar 2 32 columns later.
    lines = cap.screen.text().splitlines()
    title = next(i for i, row in enumerate(lines) if "Arrangement" in row and "snap" in row)
    ruler = lines[title + 1]
    check(ruler[16:17] == "1" and ruler[48:49] == "2", label, f"unexpected ruler {ruler!r}", pid)
    expect_on_screen(app, cap, "SNAP bar")
    os.write(fd, b",")  # a finer snap
    expect_on_screen(app, cap, "SNAP 1/2 bar")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] arrangement screen shows the default song, quit with exit 0, terminal restored")


def run_too_small(label):
    """An 80x24 terminal gets the too-small message and still quits cleanly."""
    size = (24, 80)
    pid, fd = spawn(size=size)
    cap = Capture(size)
    text = "Terminal too small"
    cap.pump(fd, shown(text), 10)
    check(ENTER_ALT in cap.raw and shown(text)(cap), label, f"no too-small message; got {cap.describe()}", pid)
    os.write(fd, b"\x03")
    quit_cleanly((pid, fd, label), cap)
    print(f"[{label}] 80x24 shows the too-small message, quit with exit 0, terminal restored")


def run_screen_panic(label, screen, key):
    """A panic while `screen` is drawn aborts and restores the terminal first.
    The abort kills the stream; no engine cleanup is claimed."""
    pid, fd = spawn({"SYNTH_SMOKE_PANIC": screen})
    cap = Capture()
    cap.pump(fd, shown(READY), 10)
    check(shown(READY)(cap), label, f"UI did not start (it must not panic at startup); got {cap.describe()}", pid)
    os.write(fd, key)
    cap.pump(fd, raw(PANIC_MSG), 5)
    check_panic_aborted(pid, fd, cap, label)
    print(f"[{label}] panic on the {screen} screen aborted and the terminal was restored first")


def run_instrument_panic(label):
    run_screen_panic(label, "instrument", b"3")


def run_arrangement_panic(label):
    run_screen_panic(label, "arrangement", b"1")


def run_mixer_panic(label):
    run_screen_panic(label, "mixer", b"4")


def run_piano_panic(label):
    """A panic in piano mode pops the keyboard flags before the restore."""
    pid, fd, cap = smoke_piano.start_piano_panic(label)
    check_panic_aborted(pid, fd, cap, label)
    print(f"[{label}] panic in piano mode popped the flags and restored the terminal first")


def run_mixer(label):
    """Opens the Mixer: strips, the master and its dB scale; adds a return, opens
    the insert picker and the help overlay; with a running (null) device, a
    playing note draws meter glyphs. Quits cleanly."""
    pid, fd, cap = start_ui(label, (), MIXER_AUDIO)
    app = (pid, fd, label)
    os.write(fd, b"4")
    for text in ("Mixer", "Master", "dB"):
        expect_on_screen(app, cap, text)
    os.write(fd, b"R")
    expect_on_screen(app, cap, "Reverb")
    os.write(fd, b"a")
    expect_on_screen(app, cap, "Compressor")
    os.write(fd, b"\x1b")  # a lone Esc, apart from the next key
    time.sleep(0.2)
    os.write(fd, b"?")
    expect_on_screen(app, cap, "Clear clip latch")
    os.write(fd, b"?")
    # A note on the first track, played from the Mixer: the meters move.
    check(not any(g in cap.screen.text() for g in METER_GLYPHS), label, f"meter glyphs before any sound; got {cap.describe()}", pid)
    os.write(fd, b"2\r4 ")
    cap.pump(fd, lambda c: any(g in c.screen.text() for g in METER_GLYPHS), 5)
    check(any(g in cap.screen.text() for g in METER_GLYPHS), label, f"no meter glyph after playing; got {cap.describe()}", pid)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] mixer screen, return, picker, help and meters shown, quit with exit 0, terminal restored")


DRUM_GRID_X = 6  # the border and the five-cell key column
# In the hint line while a picker is open.
PICKER_HINT = "enter:choose"


def screen_cell(cap, col, row):
    """The character at (col, row) of the rendered screen, or a space."""
    lines = cap.screen.text().split("\n")
    return lines[row][col : col + 1] or " " if row < len(lines) else " "


def pick_drum_kit(app, cap):
    """Gives the track the Drum Kit, and waits until the step grid is drawn whole:
    the picker, which lists a "Kick" too, is gone."""
    os.write(app[1], b"p")
    expect_on_screen(app, cap, "Drum Kit")
    os.write(app[1], b"j" * 40 + b"\r")  # the list's last entry, where it stops
    expect_on_screen(app, cap, "drums")
    expect_gone(app, cap, PICKER_HINT)


def run_drums(label):
    """Picks "Drum Kit" in the picker: the Pattern screen becomes a step grid
    with a row per pad. `Enter` puts a kick on step 1, a click puts one on step 5,
    and two `u` take both away."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    pick_drum_kit(app, cap)
    for text in ("Kick", "Snare", "C Hat"):
        expect_on_screen(app, cap, text)
    kick = smoke_mouse.pitch_row(cap, "Kick")
    check(kick is not None, label, f"no Kick row; got {cap.describe()}", pid)
    first, fifth = (DRUM_GRID_X, kick), (DRUM_GRID_X + 8, kick)

    def hit(cell):
        return screen_cell(cap, *cell) in (NOTE_BLOCK, CURSOR_ON_NOTE)

    def expect_hits(at_first, at_fifth, after):
        cap.pump(fd, lambda c: (hit(first), hit(fifth)) == (at_first, at_fifth), 5)
        check((hit(first), hit(fifth)) == (at_first, at_fifth), label, f"wrong hits after {after}; got {cap.describe()}", pid)

    expect_hits(False, False, "the switch")
    os.write(fd, b"\r")
    expect_hits(True, False, "Enter")
    os.write(fd, sgr(0, fifth) + sgr(0, fifth, press=False))
    expect_hits(True, True, "a click")
    os.write(fd, b"u")
    expect_hits(True, False, "one u")
    os.write(fd, b"u")
    expect_hits(False, False, "two u")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] drum kit picked, a hit by Enter and one by a click, both undone, terminal restored")


def run_ride(label):
    """The kit's top pad is the ride: its sound page offers what acts on it, and
    its Mod page says that slots do nothing."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    pick_drum_kit(app, cap)
    os.write(fd, b"K3")
    for text in ("pad Ride", "Velocity sens", "Pan", "Trim"):
        expect_on_screen(app, cap, text)
    expect_gone(app, cap, "Cutoff")
    os.write(fd, b"m")
    expect_on_screen(app, cap, "Mod slots do nothing on this sound")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] the ride pad shows its three rows and says that slots do nothing, terminal restored")


def help_rows_shown(cap):
    """(last row shown, rows of the page) from the help's title, or None."""
    found = re.search(r"row \d+-(\d+) of (\d+)", cap.screen.text())
    return (int(found[1]), int(found[2])) if found else None


def run_help(label):
    """`?` opens the help, tab and shift-tab turn the page, `G` scrolls the long
    last one to its end, `?` closes it, and the app still takes keys."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"?")
    expect_on_screen(app, cap, "Help: here (1/14)")
    os.write(fd, b"\t\t")
    expect_on_screen(app, cap, "Help: pattern (3/14)")
    os.write(fd, b"\x1b[Z" * 3)
    expect_on_screen(app, cap, "Help: mouse (14/14)")
    before = help_rows_shown(cap)
    check(before is not None and before[0] < before[1], label, f"the page does not scroll; got {cap.describe()}", pid)
    os.write(fd, b"G")
    at_end = (before[1], before[1])
    cap.pump(fd, lambda c: help_rows_shown(c) == at_end, 5)
    check(help_rows_shown(cap) == at_end, label, f"not at the end; got {cap.describe()}", pid)
    os.write(fd, b"?")
    expect_gone(app, cap, "Help:")
    os.write(fd, b"4")
    expect_on_screen(app, cap, "Master")
    os.write(fd, b"q")
    quit_cleanly(app, cap)
    print(f"[{label}] help paged and scrolled to its end, closed, keys still work, terminal restored")


def run_channel(label):
    """On a drum track: `f` shows the Channel page, `i` adds a compressor to the
    pad, `Enter` and `e` open and close its editor, and a click on the selected
    effect opens it again. Then the same by mouse: a click on `+ add effect`
    opens the list and one on `Drive` adds it."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    pick_drum_kit(app, cap)
    os.write(fd, b"3f")
    expect_on_screen(app, cap, "[Channel]")
    os.write(fd, b"i")
    expect_on_screen(app, cap, "Compressor")
    os.write(fd, b"jj\r")
    expect_on_screen(app, cap, "1 Compressor")
    os.write(fd, b"\r")
    expect_on_screen(app, cap, "Threshold")
    os.write(fd, b"e")
    expect_gone(app, cap, "Threshold")
    effect = smoke_mouse.find_glyph(cap, "1 Compressor")
    check(effect is not None, label, f"no effect row; got {cap.describe()}", pid)
    os.write(fd, sgr(0, effect) + sgr(0, effect, press=False))
    expect_on_screen(app, cap, "Threshold")
    os.write(fd, b"e")
    expect_gone(app, cap, "Threshold")
    for text, then in (("+ add effect", PICKER_HINT), ("Drive", "2 Drive")):
        at = smoke_mouse.find_glyph(cap, text)
        check(at is not None, label, f"no {text!r} to click; got {cap.describe()}", pid)
        os.write(fd, sgr(0, at) + sgr(0, at, press=False))
        expect_on_screen(app, cap, then)
    expect_gone(app, cap, PICKER_HINT)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] a compressor added to a pad, its editor opened by Enter and by a click, a drive added by mouse, terminal restored")


def run_save_reload(label, first, reopen, summary):
    """Runs `first(app, cap, song)` in a UI, saves with `:w`, quits, then starts
    again with the file as an argument and runs `reopen(app, cap)`."""
    tmp = tempfile.mkdtemp(prefix="synth-smoke-")
    try:
        song = os.path.join(tmp, "smoke.song.ron")
        pid, fd, cap = start_ui(label, ())
        app = (pid, fd, label)
        first(app, cap)
        os.write(fd, f":w {song}\r".encode())
        expect_on_screen(app, cap, "Saved")
        os.write(fd, b":q\r")
        quit_cleanly(app, cap)
        check(os.path.exists(song), label, "the song file was not written")

        pid, fd, cap = start_ui(label, (song,))
        app = (pid, fd, label)
        reopen(app, cap)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"[{label}] {summary}, terminal restored")


def run_mixer_save_reload(label):
    """Adds a return and a master chain, saves with `:w`, quits, then starts
    again with the file: the return, the master and the inserts are there."""

    def first(app, cap):
        fd = app[1]
        os.write(fd, b"4R")
        expect_on_screen(app, cap, "Reverb")
        # The cursor is on the new return.
        for down, label_ in ((7, "CH"), (8, "PH"), (9, "TR")):  # the modulation effects
            os.write(fd, b"a" + b"j" * down + b"\r")
            expect_on_screen(app, cap, label_)
        os.write(fd, b"l")  # the master
        os.write(fd, b"a\r")  # an EQ
        os.write(fd, b"a" + b"j" * 2 + b"\r")  # a compressor
        expect_on_screen(app, cap, "CP")
        os.write(fd, b"a" + b"j" * 6 + b"\r")  # a cabinet
        expect_on_screen(app, cap, "CB")

    def reopen(app, cap):
        os.write(app[1], b"4")
        for text in ("Reverb", "Master", "EQ", "CP", "CB", "CH", "PH", "TR"):
            expect_on_screen(app, cap, text)

    run_save_reload(label, first, reopen, "saved a return and a master chain with a cabinet and the modulation effects, reopened them from the argument")


def run_matrix(label):
    """The Mod page: a slot by keys and one by mouse, saved and reopened."""
    summary = "a mod slot set by keys and one by mouse, undone, saved and reopened"
    run_save_reload(label, smoke_matrix.first, smoke_matrix.reopen, summary)


def run_compose_save_reload(label):
    """Adds a note and a second track, saves with `:w`, quits, then starts again
    with the file as an argument: both tracks and the note are there."""

    def first(app, cap):
        fd = app[1]
        os.write(fd, b"2")
        expect_on_screen(app, cap, "Pattern")
        check(NOTE_BLOCK not in cap.screen.text(), app[2], "a note before any was added", app[0])
        os.write(fd, b"l\r")
        expect_on_screen(app, cap, NOTE_BLOCK)
        os.write(fd, b"1T")
        expect_on_screen(app, cap, "Track 2")
        os.write(fd, b"n")

    def reopen(app, cap):
        os.write(app[1], b"1")
        for text in ("Track 1", "Track 2"):
            expect_on_screen(app, cap, text)
        os.write(app[1], b"2")
        expect_on_screen(app, cap, NOTE_BLOCK)

    run_save_reload(label, first, reopen, "saved two tracks and a note, reopened them from the argument")


def run_mixer_unplug(label):
    """The null device dies with the Mixer open: it is rebuilt and the Mixer still
    draws. Only drawing is checked: nothing plays and the null device cannot clip,
    so no latch could exist here; that the latch does not survive a rebuild is
    covered by the app-core test meter_state_resets_on_rebuild."""
    pid, fd, cap = start_ui(label, (), {"env": {"SYNTH_SMOKE_AUDIO_LOSS_MS": "500"}, "app_args": []})
    os.write(fd, b"4")
    expect_on_screen((pid, fd, label), cap, "Mixer")
    cap.pump(fd, shown(RESTORED_OK), 10)
    check(shown(RESTORED_OK)(cap), label, f"audio was not restored within 10s; got {cap.describe()}", pid)
    time.sleep(0.3)
    cap.pump(fd, lambda c: False, 0.3)
    screen = cap.screen.text()
    check("Mixer" in screen and "Master" in screen, label, f"the Mixer stopped drawing; got {cap.describe()}", pid)
    os.write(fd, b"q")
    quit_cleanly((pid, fd, label), cap)
    print(f"[{label}] device rebuilt with the Mixer open, it still draws, terminal restored")


def run_arrangement_mute_solo(label):
    """`M` mutes and `s` solos the track in the Arrangement: the flags show."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"1")
    expect_on_screen(app, cap, "Arrangement")
    expect_track_flags(app, cap, TRACK1_ROW, "  ")
    os.write(fd, b"M")
    expect_track_flags(app, cap, TRACK1_ROW, "M ")
    os.write(fd, b"s")
    expect_track_flags(app, cap, TRACK1_ROW, "MS")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] arrangement mute and solo flags shown, quit with exit 0, terminal restored")


def run_open_in_app(label):
    """`:e PATH` inside a running UI loads the song: the title shows the path, no `*`."""
    tmp = tempfile.mkdtemp(prefix="synth-smoke-")
    try:
        song = os.path.join(tmp, "open.song.ron")
        pid, fd, cap = start_ui(label, ())
        app = (pid, fd, label)
        os.write(fd, f":w {song}\r".encode())
        expect_on_screen(app, cap, "Saved")
        os.write(fd, b"\r")  # a change: the title gets its `*`
        expect_on_screen(app, cap, ".song.ron)*")
        os.write(fd, f":e! {song}\r".encode())
        expect_on_screen(app, cap, "Loaded")
        text = cap.screen.text()
        check("open.song.ron)" in text and ".song.ron)*" not in text, label, f"title not clean; got {cap.describe()}", pid)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"[{label}] :e loaded the song in the running UI, title has the path and no *")


def run_dirty_guard(label):
    """`:e other` with unsaved changes is refused and says why."""
    pid, fd, cap = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"\r:e other.song.ron\r")
    expect_on_screen(app, cap, "Unsaved changes")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    print(f"[{label}] :e with unsaved changes was refused")


def run_refuses_bad_song(label):
    """A song that cannot be loaded is reported on stderr before the terminal is set up."""
    pid, fd = spawn(extra_args=["/nonexistent/none.song.ron"])
    cap = Capture()
    cap.pump(fd, raw(b"cannot read"), 5)
    code = finish(pid, fd, label)
    reported = b"cannot read" in cap.raw and ENTER_ALT not in cap.raw
    check(code == 1 and reported, label, f"expected exit 1 with a message and no UI; got {code}, {cap.raw[-200:]!r}")
    print(f"[{label}] a missing song exits 1 before the UI starts")


def run_sigterm(label, sig, name):
    """A signal (not a key) ends the app through the normal exit path: exit 0 and the terminal restored."""
    pid, fd, cap = start_ui(label, ())
    os.kill(pid, sig)
    quit_cleanly((pid, fd, label), cap)
    check(SHOW_CURSOR in cap.raw[cap.raw.rindex(ENTER_ALT):], label, "cursor not shown on exit", None)
    print(f"[{label}] {name} quit with exit 0, terminal restored")


def run_terminal_closed(label):
    """The terminal goes away under the app (a closed window), not just the signal:
    the app must exit by itself instead of spinning on the dead tty."""
    pid, fd, _ = start_ui(label, ())
    os.close(fd)  # hangs up the pty: SIGHUP, then end of file on every read
    wait_or_kill(pid, label)  # the exit code depends on where the hangup lands
    print(f"[{label}] the app exits when its terminal is closed")


def run_not_a_tty(label):
    """With stdout a pipe the app says so on stderr and exits 1 (no panic, no escape sequences)."""
    import subprocess

    # The argv is a list (no shell) and the binary is the one the developer
    # running this smoke test built or passed with --bin, so it is not untrusted.
    done = subprocess.run(  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit
        [smoke_common.BIN, *smoke_common.APP_ARGS],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=10, check=False,
        env={**os.environ, **smoke_common.state_env()},
    )
    ok = done.returncode == 1 and done.stderr.startswith(b"synth:") and b"panicked" not in done.stderr
    check(ok, label, f"expected exit 1 with a 'synth:' message; got {done.returncode}, {done.stderr!r}")
    check(ENTER_ALT not in done.stdout, label, "the UI started without a terminal")
    print(f"[{label}] no tty exits 1 with a message")


def run_unplug(label):
    """The null device dies 500 ms in and comes back about 1.75 s later; the real
    run loop must rebuild it, say so, and still quit cleanly with the terminal restored."""
    pid, fd, cap = start_ui(label, (), {"env": {"SYNTH_SMOKE_AUDIO_LOSS_MS": "500"}, "app_args": []})
    banner = []  # best effort: the banner lasts ~1.75 s and a frame may skip it

    def restored_seen(c):
        if shown("AUDIO LOST")(c):
            banner.append(True)
        return shown(RESTORED_OK)(c)

    cap.pump(fd, restored_seen, 10)
    banner_seen = bool(banner)
    screen = cap.screen.text()
    check(RESTORED_OK in screen, label, f"audio was not restored on {REBUILT_LABEL!r} within 10s; got {cap.describe()}", pid)
    check("(fallback" not in screen, label, f"restored onto a fallback device; got {cap.describe()}", pid)
    os.write(fd, b"q")
    quit_cleanly((pid, fd, label), cap)
    print(f"[{label}] device lost and rebuilt (banner seen: {banner_seen}), quit with exit 0, terminal restored")


def run_no_device(label):
    """Startup with an output that cannot be opened reaches the UI in the failed
    state (what a runner without a sound device sees) and still quits cleanly."""
    pid, fd, cap = start_ui(label, (), {"app_args": ["--device", "smoke-no-such-device"]})
    expect_on_screen((pid, fd, label), cap, "NO AUDIO:")
    os.write(fd, b"q")
    quit_cleanly((pid, fd, label), cap)
    print(f"[{label}] an unopenable device shows NO AUDIO, quit with exit 0, terminal restored")


def debug_only(case, *args):
    """Runs a case that needs what only a debug build has."""
    if not RELEASE:
        case(*args)


if UNPLUG:
    run_unplug("unplug")
    run_mixer_unplug("mixer-unplug")
    sys.exit(0)

run_quit(b"2\t4q", "q")
run_quit(b"\x03", "ctrl-c")
# Toggle a step, open and close the help, the picker and the command line, then
# force-quit with :q! (a plain :q would refuse: the song has unsaved changes).
run_quit(b"2\r??pj\x03", "edit-ctrl-c")
run_quit(b"\r:q!\r", "edit-:q!")
run_quit(b":q\r", "clean-:q")
# `q` refuses with unsaved changes (and says so); Ctrl-c then quits at once.
run_quit(b"\rq", "edit-q-refuses", refusal=("Unsaved changes", b"\x03"))
run_demo_song("demo-song")
run_refuses_bad_song("bad-song")
run_no_device("no-device")
debug_only(run_panic, "panic")
run_sigterm("sigterm", signal.SIGTERM, "SIGTERM")
run_sigterm("sighup", signal.SIGHUP, "SIGHUP")
run_terminal_closed("terminal-closed")
run_not_a_tty("not-a-tty")
run_instrument("instrument")
run_too_small("too-small")
debug_only(run_instrument_panic, "instrument-panic")
run_arrangement("arrangement")
debug_only(run_arrangement_panic, "arrangement-panic")
run_compose_save_reload("compose-save-reload")
run_open_in_app("open-in-app")
run_dirty_guard("dirty-guard")
debug_only(run_mixer, "mixer")
debug_only(run_mixer_panic, "mixer-panic")
run_mixer_save_reload("mixer-save-reload")
run_arrangement_mute_solo("arrangement-mute-solo")
run_drums("drums")
run_ride("ride")
run_channel("channel")
run_help("help")
debug_only(smoke_piano.run_piano_kitty, "piano-kitty")
debug_only(smoke_piano.run_piano_plain, "piano-plain")
debug_only(smoke_piano.run_piano_queued, "piano-queued")
debug_only(run_piano_panic, "piano-panic")
debug_only(smoke_midi.run_midi, "midi")
debug_only(smoke_record.run_record, "record")
smoke_record.run_export("export")
debug_only(smoke_automation.run_automation, "automation")
run_matrix("matrix")
smoke_presets.run_presets("presets")
debug_only(smoke_recover.run_lost_write, "lost-write")
debug_only(smoke_recover.run_loop_error, "loop-error")
debug_only(smoke_recover.run_kill, "kill-saved", True)
debug_only(smoke_recover.run_kill, "kill-untitled", False)
debug_only(smoke_recover.run_term_then_discard, "term-discard")
smoke_mouse.run_mouse_capture("mouse-capture")
smoke_mouse.run_no_mouse("no-mouse")
smoke_mouse.run_mouse_mixer("mouse-mixer")
smoke_mouse.run_mouse_arrangement("mouse-arrangement")
smoke_mouse.run_mouse_pattern("mouse-pattern")
smoke_mouse.run_mouse_instrument("mouse-instrument")
