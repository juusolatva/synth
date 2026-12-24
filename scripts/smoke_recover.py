"""Smoke checks of the recovery files on the way out (smoke-tui.py runs them).

Both runs use a delay of ten minutes, so only the write on leaving can make a
recovery file. Needs a debug build (SYNTH_SMOKE_AUTOSAVE_MS)."""
import fcntl
import os
import pty
import shutil
import struct
import tempfile
import termios

import smoke_common
from smoke_common import (
    LEAVE_ALT, READY, Capture, check, finish, quit_cleanly, raw, shown, start_ui,
)

LATE = "600000"
EDIT = b":bpm 90\r"
CHANGED = "90.0 BPM"


def run_lost_write(label):
    """The state directory cannot be made: Ctrl-c still exits 0, and says after
    the terminal is restored that the change is in no recovery file."""
    state = tempfile.mkdtemp(prefix="synth-smoke-")
    try:
        with open(os.path.join(state, "synth"), "w") as blocker:
            blocker.write("in the way")
        env = {"XDG_STATE_HOME": state, "SYNTH_SMOKE_AUTOSAVE_MS": LATE}
        pid, fd, cap = start_ui(label, (), {"env": env})
        os.write(fd, EDIT)
        cap.pump(fd, shown(CHANGED), 5)
        check(shown(CHANGED)(cap), label, f"no edit; got {cap.describe()}", pid)
        os.write(fd, b"\x03")
        told = b"may not be in a recovery file"
        cap.pump(fd, raw(told), 5)
        quit_cleanly((pid, fd, label), cap)
        check(cap.raw.find(told) > cap.raw.find(LEAVE_ALT), label, f"not told after leaving; got {cap.describe()}")
    finally:
        shutil.rmtree(state, ignore_errors=True)
    print(f"[{label}] a failed last write is reported after the terminal is restored")


def spawn_split(env):
    """Starts the app with its output on a second pty, which can be closed
    while the input stays. Returns (pid, input fd, output fd)."""
    env = smoke_common.state_env(env)
    size = struct.pack("HHHH", *smoke_common.DEFAULT_SIZE, 0, 0)
    output, slave = os.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, size)
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.environ.update(env)
            os.environ["TERM"] = "xterm-256color"
            fcntl.ioctl(0, termios.TIOCSWINSZ, size)
            os.dup2(slave, 1)
            os.close(output)
            os.execv(smoke_common.BIN, [smoke_common.BIN, *smoke_common.APP_ARGS])
        finally:
            os._exit(127)
    os.close(slave)
    return pid, fd, output


def run_loop_error(label):
    """Drawing starts to fail without any signal: the unsaved change is written
    on the way out all the same."""
    state = tempfile.mkdtemp(prefix="synth-smoke-")
    try:
        pid, fd, output = spawn_split({"XDG_STATE_HOME": state, "SYNTH_SMOKE_AUTOSAVE_MS": LATE})
        cap = Capture()
        cap.pump(output, shown(READY), 10)
        check(shown(READY)(cap), label, f"UI did not start; got {cap.describe()}", pid)
        os.write(fd, EDIT)
        cap.pump(output, shown(CHANGED), 5)
        check(shown(CHANGED)(cap), label, f"no edit; got {cap.describe()}", pid)
        os.close(output)
        code = finish(pid, fd, label)
        check(code == 1, label, f"expected the loop's error and exit 1, got {code}")
        recovery = os.path.join(state, "synth")
        files = os.listdir(recovery) if os.path.isdir(recovery) else []
        check(len(files) == 1, label, f"expected one recovery file, got {files}")
    finally:
        shutil.rmtree(state, ignore_errors=True)
    print(f"[{label}] a failed loop still writes the recovery file")
