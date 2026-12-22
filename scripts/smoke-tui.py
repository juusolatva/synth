#!/usr/bin/env python3
"""Smoke test: start the TUI in a pseudo-terminal, quit it, and check that it
exits cleanly and restores the terminal (PLAN.md M0 "done when").

usage: scripts/smoke-tui.py [--with-audio] [--unplug] [path/to/synth]   (default: target/debug/synth)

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
SYNTH_SMOKE_AUDIO_LOSS_MS, which release builds ignore.
"""
import fcntl
import os
import pty
import re
import select
import shutil
import struct
import sys
import tempfile
import termios
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from smoke_screen import Screen  # noqa: E402

ARGS = sys.argv[1:]
WITH_AUDIO = "--with-audio" in ARGS
UNPLUG = "--unplug" in ARGS
ARGS = [a for a in ARGS if a not in ("--with-audio", "--unplug")]
BIN = ARGS[0] if ARGS else "target/debug/synth"
APP_ARGS = [] if WITH_AUDIO else ["--no-audio"]
ENTER_ALT, LEAVE_ALT = b"\x1b[?1049h", b"\x1b[?1049l"
NOT_RESTORED = "terminal not restored (no leave-alternate-screen)"
NOT_RESTORED_BEFORE_PANIC = "terminal not restored before the panic message"
PANIC_MSG = b"intentional panic"
NOTE_BLOCK = "\u2588"  # a note start in the piano roll
TRACK1_ROW = "1 Track 1"  # the first track row of the Arrangement
READY = "q:quit"  # the key hints, drawn once the first frame is on screen
DEFAULT_SIZE = (36, 120)  # pty size (rows, cols)
# The debug null device succeeds again on its 5th open (crates/tui/src/null_audio.rs).
REBUILT_LABEL = "null device (open #5)"
RESTORED_OK = f"Audio restored on {REBUILT_LABEL}"
# A null device that renders the engine and is not lost within the test.
MIXER_AUDIO = {"env": {"SYNTH_SMOKE_AUDIO_LOSS_MS": "600000"}, "app_args": []}
METER_GLYPHS = ("\u2588", "\u2587", "\u2586", "\u2585", "\u2584")  # full and 7/8..4/8 blocks


class Capture:
    """Everything the app wrote to the pty: the raw bytes and the screen they draw."""

    def __init__(self, size=DEFAULT_SIZE):
        self.raw = b""
        self.screen = Screen(*size)

    def add(self, chunk):
        self.raw += chunk
        self.screen.feed(chunk)

    def pump(self, fd, done, timeout):
        """Reads until `done(self)`, the child closes the pty, or `timeout` seconds pass."""
        deadline = time.monotonic() + timeout
        while not done(self) and time.monotonic() < deadline:
            ready, _, _ = select.select([fd], [], [], 0.05)
            if not ready:
                continue
            try:
                chunk = os.read(fd, 65536)
            except OSError:  # EIO: child closed the pty
                break
            if not chunk:
                break
            self.add(chunk)

    def describe(self):
        return f"screen:\n{self.screen.dump()}\nraw tail: {self.raw[-200:]!r}"


def raw(needle):
    """A `done` predicate: `needle` (bytes) is in the raw output."""
    return lambda cap: needle in cap.raw


def shown(text):
    """A `done` predicate: `text` (str) is on the rendered screen."""
    return lambda cap: text in cap.screen.text()


def wait_or_kill(pid, label, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            return status
        time.sleep(0.02)
    os.kill(pid, 9)
    os.waitpid(pid, 0)
    sys.exit(f"[{label}] app did not exit within {timeout}s")


def spawn(env=None, extra_args=(), app_args=None, size=DEFAULT_SIZE):
    """Starts the app in a fresh pty of `size` (rows, cols) and returns (pid, fd)."""
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.environ.update(env or {})
            # A fresh pty is 0x0 cells; give it a real size (rows, cols).
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", size[0], size[1], 0, 0))
            os.environ["TERM"] = "xterm-256color"
            os.execv(BIN, [BIN, *(APP_ARGS if app_args is None else app_args), *extra_args])
        finally:
            os._exit(127)  # only reached if execv failed: never run the parent's code
    return pid, fd


def check(ok, label, message, pid=None):
    """Fails the smoke test with `message` unless `ok`, killing `pid` first."""
    if ok:
        return
    if pid is not None:
        os.kill(pid, 9)
    sys.exit(f"[{label}] {message}")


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


def expect_on_screen(app, cap, text):
    """Reads until `text` is on the rendered screen; fails (and kills the app) otherwise.
    `app` is the (pid, fd, label) of a running app."""
    pid, fd, label = app
    cap.pump(fd, shown(text), 5)
    check(shown(text)(cap), label, f"expected {text!r} on screen; got {cap.describe()}", pid)


def start_ui(label, extra_args, spawn_args=None):
    """Starts the app and waits until its UI is up. Returns (pid, fd, capture)."""
    pid, fd = spawn(extra_args=extra_args, **(spawn_args or {}))
    cap = Capture()
    cap.pump(fd, shown(READY), 10)
    check(ENTER_ALT in cap.raw and shown(READY)(cap), label, f"UI did not start; got {cap.describe()}", pid)
    return pid, fd, cap


def finish(pid, fd, label):
    """Waits for the app to exit and returns its exit code."""
    status = wait_or_kill(pid, label)
    os.close(fd)
    return os.waitstatus_to_exitcode(status)


def quit_cleanly(app, cap):
    """Waits for the app to leave the alternate screen and exit 0 with the terminal restored."""
    pid, fd, label = app
    cap.pump(fd, raw(LEAVE_ALT), 5)
    code = finish(pid, fd, label)
    check(code == 0, label, f"exit code {code}")
    check(LEAVE_ALT in cap.raw, label, NOT_RESTORED)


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
        os.write(fd, b"ll")  # return, then the master
        os.write(fd, b"a\r")  # an EQ
        os.write(fd, b"a" + b"j" * 2 + b"\r")  # a compressor
        expect_on_screen(app, cap, "CP")

    def reopen(app, cap):
        os.write(app[1], b"4")
        for text in ("Reverb", "Master", "EQ", "CP"):
            expect_on_screen(app, cap, text)

    run_save_reload(label, first, reopen, "saved a return and a master chain, reopened them from the argument")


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
run_quit(b"q", "demo-song", ["songs/demo.song.ron"])
run_refuses_bad_song("bad-song")
run_no_device("no-device")
run_panic("panic")
run_instrument("instrument")
run_too_small("too-small")
run_instrument_panic("instrument-panic")
run_arrangement("arrangement")
run_arrangement_panic("arrangement-panic")
run_compose_save_reload("compose-save-reload")
run_open_in_app("open-in-app")
run_dirty_guard("dirty-guard")
run_mixer("mixer")
run_mixer_panic("mixer-panic")
run_mixer_save_reload("mixer-save-reload")
run_arrangement_mute_solo("arrangement-mute-solo")
