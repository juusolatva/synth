"""Helpers shared by the TUI smoke scripts (standard library only).

smoke-tui.py (hyphenated, so not importable) and smoke_mouse.py use them.
Tests: scripts/test_smoke_common.py."""
import atexit
import fcntl
import os
import pty
import select
import shutil
import struct
import sys
import tempfile
import termios
import time

from smoke_screen import Screen

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))  # the repository root
BIN = os.path.join(ROOT, "target/debug/synth")
APP_ARGS = ["--no-audio"]
ENTER_ALT, LEAVE_ALT = b"\x1b[?1049h", b"\x1b[?1049l"
NOT_RESTORED = "terminal not restored (no leave-alternate-screen)"
READY = "q:quit"  # the key hints, drawn once the first frame is on screen
DEFAULT_SIZE = (36, 120)  # pty size (rows, cols)
# Mouse capture as crossterm writes it: modes 1000, 1002, 1003, 1015 and 1006,
# set in that order and reset in the reverse order.
MOUSE_ENABLE = b"\x1b[?1000h"
MOUSE_DISABLE = b"\x1b[?1000l"
SGR_FLAG_BITS = {"motion": 32, "shift": 4, "alt": 8, "ctrl": 16}


def resolve_bin(arg, default):
    """The binary to run: `arg` made absolute against the current directory (call
    this before `configure` changes it), else `default` under the repository root."""
    return os.path.abspath(arg) if arg else os.path.join(ROOT, default)


def configure(bin_path, app_args):
    """Sets the binary and the arguments `spawn` starts it with (default: --no-audio),
    and runs from the repository root so relative paths (songs/...) resolve."""
    global BIN, APP_ARGS
    BIN, APP_ARGS = bin_path, list(app_args)
    os.chdir(ROOT)


def sgr(button, cell, press=True, **flags):
    """The SGR 1006 mouse report the terminal sends the app, as bytes.

    `button` is 0 left, 1 middle, 2 right, 64 wheel up, 65 wheel down, 66/67
    wheel left/right; the keyword flags `motion` (the drag bit, 32), `shift`,
    `alt` and `ctrl` (4, 8, 16) are optional. `cell` is a 0-based (col, row)
    as in Screen.text(); the report is 1-based. A release is the same with `m`."""
    code = button + sum(bit for name, bit in SGR_FLAG_BITS.items() if flags.get(name))
    col, row = cell
    return f"\x1b[<{code};{col + 1};{row + 1}{'M' if press else 'm'}".encode()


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


def state_env(env=None):
    """`env` with a new, empty directory for each of XDG_STATE_HOME and
    XDG_CONFIG_HOME that it does not name, so that no run leaves a recovery file
    or a preset in the user's home, or meets the user's or another run's. The
    directories are removed when the script ends."""
    env = dict(env or {})
    for name in ("XDG_STATE_HOME", "XDG_CONFIG_HOME"):
        if name not in env:
            env[name] = tempfile.mkdtemp(prefix="synth-smoke-home-")
            atexit.register(shutil.rmtree, env[name], ignore_errors=True)
    return env


def spawn(env=None, extra_args=(), app_args=None, size=DEFAULT_SIZE):
    """Starts the app in a fresh pty of `size` (rows, cols) and returns (pid, fd).
    The environment is that of `state_env`."""
    env = state_env(env)
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.environ.update(env)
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


def expect_gone(app, cap, text):
    """Reads until `text` is off the rendered screen; fails (and kills the app) otherwise."""
    pid, fd, label = app
    cap.pump(fd, lambda c: text not in c.screen.text(), 5)
    check(text not in cap.screen.text(), label, f"{text!r} still on screen; got {cap.describe()}", pid)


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
