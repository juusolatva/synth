"""Smoke checks of the recovery files (smoke-tui.py runs them): a killed app is
recovered by the next start, and what is left behind on each way out.

Needs a debug build (SYNTH_SMOKE_AUTOSAVE_MS)."""
import fcntl
import glob
import os
import pty
import shutil
import signal
import struct
import tempfile
import termios

import smoke_common
from smoke_common import (
    LEAVE_ALT, READY, Capture, check, expect_on_screen, finish, quit_cleanly, raw, shown,
    spawn, start_ui, wait_or_kill,
)

# A delay of ten minutes: only the write on leaving makes a recovery file.
LATE = "600000"
SOON = "100"
QUESTION = "Unsaved changes found"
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


def recovery_files(env, song):
    """The recovery files of `song`, or with None of a song never saved."""
    base = song or os.path.join(env["XDG_STATE_HOME"], "synth", "untitled.song.ron")
    return glob.glob(glob.escape(base) + ".autosave-*")


def start_edited(label, env, song):
    """Starts the app, saves the new song as `song` unless that is None, and
    makes a change. Returns ((pid, fd, label), capture)."""
    pid, fd, cap = start_ui(label, (), {"env": env})
    app = (pid, fd, label)
    if song is not None:
        os.write(fd, f":w {song}\r".encode())
        expect_on_screen(app, cap, "Saved")
    os.write(fd, EDIT)
    expect_on_screen(app, cap, CHANGED)
    return app, cap


def recover(label, env, song):
    """Starts the app again, on `song` if there is one, and answers the question
    with Enter. Returns ((pid, fd, label), capture)."""
    pid, fd = spawn(env, () if song is None else (song,))
    cap = Capture()
    app = (pid, fd, label)
    cap.pump(fd, shown(QUESTION), 10)
    check(shown(QUESTION)(cap), label, f"no recovery question; got {cap.describe()}", pid)
    check(not shown(CHANGED)(cap), label, f"changed before Enter; got {cap.describe()}", pid)
    os.write(fd, b"\r")
    expect_on_screen(app, cap, "Recovered:")
    expect_on_screen(app, cap, CHANGED)
    return app, cap


def run_kill(label, saved):
    """SIGKILL once the recovery file is there: the next start recovers the
    change, and `:w` removes the file. `saved` says whether the song has a name."""
    with tempfile.TemporaryDirectory(prefix="synth-smoke-") as directory:
        env = {"XDG_STATE_HOME": directory, "SYNTH_SMOKE_AUTOSAVE_MS": SOON}
        target = os.path.join(directory, "smoke.song.ron")
        song = target if saved else None
        (pid, fd, _), cap = start_edited(label, env, song)
        cap.pump(fd, lambda c: bool(recovery_files(env, song)), 5)
        check(len(recovery_files(env, song)) == 1, label, f"no recovery file; got {cap.describe()}", pid)
        os.kill(pid, signal.SIGKILL)
        wait_or_kill(pid, label)
        os.close(fd)

        app, cap = recover(label, env, song)
        os.write(app[1], b":w\r" if saved else f":w {target}\r".encode())
        expect_on_screen(app, cap, "Saved")
        left = recovery_files(env, song) + recovery_files(env, target)
        check(left == [], label, f"left after :w: {left}", app[0])
        os.write(app[1], b"q")
        quit_cleanly(app, cap)
    kind = "saved" if saved else "never saved"
    print(f"[{label}] a killed {kind} song was recovered and saved, its recovery file is gone")


def run_term_then_discard(label):
    """SIGTERM keeps the change in a recovery file; `:q!` after recovering it
    removes the file."""
    with tempfile.TemporaryDirectory(prefix="synth-smoke-") as directory:
        env = {"XDG_STATE_HOME": directory, "SYNTH_SMOKE_AUTOSAVE_MS": LATE}
        song = os.path.join(directory, "smoke.song.ron")
        app, cap = start_edited(label, env, song)
        os.kill(app[0], signal.SIGTERM)
        quit_cleanly(app, cap)
        check(len(recovery_files(env, song)) == 1, label, "SIGTERM kept no recovery file")

        app, cap = recover(label, env, song)
        check(len(recovery_files(env, song)) == 1, label, "the file went before a save", app[0])
        os.write(app[1], b":q!\r")
        quit_cleanly(app, cap)
        left = recovery_files(env, song)
        check(left == [], label, f"left after :q!: {left}")
    print(f"[{label}] SIGTERM kept the change, :q! removed it")
