#!/usr/bin/env python3
"""Smoke test: start the TUI in a pseudo-terminal, quit it, and check that it
exits cleanly and restores the terminal (PLAN.md M0 "done when").

usage: scripts/smoke-tui.py [--with-audio] [--unplug] [path/to/synth]   (default: target/debug/synth)

By default the app runs with --no-audio so the test works without a sound
device (CI). --with-audio opens the real default device (nothing is played).
--unplug runs only the "unplug and recover" check: a scripted null audio device
(SYNTH_SMOKE_AUDIO_LOSS_MS) dies 500 ms in, the app rebuilds it, and the status
line must say "Audio restored".
Text checks look at a small screen model (class Screen) fed with the pty output,
because ratatui redraws only changed cells and moves the cursor over unchanged
ones, so words are not contiguous in the raw byte stream. Checks about escape
sequences and their order stay on the raw bytes.
Needs a debug build: the panic check uses SYNTH_SMOKE_PANIC and the unplug check
SYNTH_SMOKE_AUDIO_LOSS_MS, which release builds ignore.
"""
import codecs
import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios
import time
import unicodedata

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
READY = "q:quit"  # the key hints, drawn once the first frame is on screen
DEFAULT_SIZE = (36, 120)  # pty size (rows, cols)
ALT_MODES = (47, 1047, 1049)
CSI_RE = re.compile(r"\x1b\[([0-?]*)[ -/]*([@-~])")
CSI_PARTIAL_RE = re.compile(r"\x1b\[[0-?]*[ -/]*\Z")
OSC_RE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
CHARSET_INTRODUCERS = "()*+#"  # ESC ( B and friends take one more byte


def enters_alt_screen(params, nums):
    """True for a private mode set that switches to the alternate screen."""
    return params.startswith("?") and any(n in ALT_MODES for n in nums)


def is_printable(ch):
    """True for a character that takes a cell (not a control or combining mark)."""
    return ch >= " " and ch != "\x7f" and not unicodedata.combining(ch)


class Screen:
    """A minimal terminal screen model: a rows x cols grid fed with pty output.

    Handles cursor movement, erase, the alternate-screen modes and UTF-8 text;
    ignores colours and other sequences. Every character is one cell wide.
    Leaving the alternate screen keeps the last frame, so text drawn before the
    app quit can still be checked."""

    def __init__(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.pending = ""
        self.clear()
        self.csi_handlers = {
            "H": self._cup, "f": self._cup,
            "A": self._cuu, "B": self._cud, "e": self._cud,
            "C": self._cuf, "a": self._cuf, "D": self._cub,
            "G": self._cha, "`": self._cha, "d": self._vpa,
            "J": self._erase_display, "K": self._erase_line,
        }

    def clear(self):
        self.grid = [[" "] * self.cols for _ in range(self.rows)]
        self.row = self.col = 0

    def feed(self, data):
        self.pending = self._consume(self.pending + self.decoder.decode(data))

    def text(self):
        return "\n".join("".join(row).rstrip() for row in self.grid)

    def dump(self):
        """The non-blank rows with their numbers, for failure messages."""
        rows = [f"{n:3}| {line}" for n, line in enumerate(self.text().split("\n")) if line]
        return "\n".join(rows) if rows else "(screen is blank)"

    def _consume(self, s):
        i = 0
        while i < len(s):
            if s[i] != "\x1b":
                self._put(s[i])
                i += 1
                continue
            end = self._escape(s, i)
            if end is None:  # incomplete: wait for the next chunk
                break
            i = end
        return s[i:]

    def _escape(self, s, i):
        """Handles the escape sequence at s[i]; returns the index after it, or None if incomplete."""
        if i + 1 >= len(s):
            return None
        kind = s[i + 1]
        if kind == "[":
            return self._escape_csi(s, i)
        if kind == "]":
            m = OSC_RE.match(s, i)
            return m.end() if m else None
        if kind in CHARSET_INTRODUCERS:
            return i + 3 if i + 2 < len(s) else None
        return i + 2

    def _escape_csi(self, s, i):
        m = CSI_RE.match(s, i)
        if m:
            self._csi(m.group(1), m.group(2))
            return m.end()
        return None if CSI_PARTIAL_RE.match(s, i) else i + 2

    def _csi(self, params, final):
        private = params[:1] in ("?", "<", ">", "=")
        nums = [int(p) if p.isdigit() else 0 for p in params.lstrip("?<>=").split(";")]
        if final in "hl":
            if final == "h" and enters_alt_screen(params, nums):
                self.clear()  # entering the alternate screen: a blank grid
            return
        handler = None if private else self.csi_handlers.get(final)
        if handler:
            handler(nums)

    def _put(self, ch):
        if ch == "\r":
            self.col = 0
        elif ch == "\n":
            self._linefeed()
        elif ch == "\b":
            self.col = max(0, self.col - 1)
        elif ch == "\t":
            self.col = min(self.cols - 1, (self.col // 8 + 1) * 8)
        elif is_printable(ch):
            self._write(ch)

    def _write(self, ch):
        if self.col >= self.cols:  # autowrap
            self.col = 0
            self._linefeed()
        self.grid[self.row][self.col] = ch
        self.col += 1

    def _linefeed(self):
        if self.row + 1 >= self.rows:
            self.grid.pop(0)
            self.grid.append([" "] * self.cols)
        else:
            self.row += 1

    def _move(self, row, col):
        self.row = min(max(row, 0), self.rows - 1)
        self.col = min(max(col, 0), self.cols - 1)

    def _cup(self, nums):
        row = nums[0] or 1
        col = nums[1] if len(nums) > 1 and nums[1] else 1
        self._move(row - 1, col - 1)

    def _cuu(self, nums):
        self._move(self.row - (nums[0] or 1), self.col)

    def _cud(self, nums):
        self._move(self.row + (nums[0] or 1), self.col)

    def _cuf(self, nums):
        self._move(self.row, self.col + (nums[0] or 1))

    def _cub(self, nums):
        self._move(self.row, self.col - (nums[0] or 1))

    def _cha(self, nums):
        self._move(self.row, (nums[0] or 1) - 1)

    def _vpa(self, nums):
        self._move((nums[0] or 1) - 1, self.col)

    def _erase_display(self, nums):
        mode = nums[0]
        if mode in (2, 3):
            self.grid = [[" "] * self.cols for _ in range(self.rows)]
            return
        first, last = (self.row + 1, self.rows) if mode == 0 else (0, self.row)
        for r in range(first, last):
            self.grid[r] = [" "] * self.cols
        self._erase_line([mode])

    def _erase_line(self, nums):
        mode = nums[0]
        start, end = {0: (self.col, self.cols), 1: (0, self.col + 1)}.get(mode, (0, self.cols))
        row = self.grid[self.row]
        row[start:end] = [" "] * (min(end, self.cols) - start)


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


def run_instrument_panic(label):
    """A panic while the Instrument screen is drawn aborts and restores the terminal
    first. The abort kills the stream; no engine cleanup is claimed."""
    pid, fd = spawn({"SYNTH_SMOKE_PANIC": "instrument"})
    cap = Capture()
    cap.pump(fd, shown(READY), 10)
    check(shown(READY)(cap), label, f"UI did not start (it must not panic on screen 1); got {cap.describe()}", pid)
    os.write(fd, b"3")
    cap.pump(fd, raw(PANIC_MSG), 5)
    check_panic_aborted(pid, fd, cap, label)
    print(f"[{label}] panic on the instrument screen aborted and the terminal was restored first")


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
    restored = "Audio restored"
    banner = []  # best effort: the banner lasts ~1.75 s and a frame may skip it

    def restored_seen(c):
        if shown("AUDIO LOST")(c):
            banner.append(True)
        return shown(restored)(c)

    cap.pump(fd, restored_seen, 10)
    banner_seen = bool(banner)
    check(shown(restored)(cap), label, f"audio was not restored within 10s; got {cap.describe()}", pid)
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
