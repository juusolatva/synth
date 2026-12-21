#!/usr/bin/env python3
"""Smoke test: start the TUI in a pseudo-terminal, quit it, and check that it
exits cleanly and restores the terminal (PLAN.md M0 "done when").

usage: scripts/smoke-tui.py [--with-audio] [--unplug] [path/to/synth]   (default: target/debug/synth)

By default the app runs with --no-audio so the test works without a sound
device (CI). --with-audio opens the real default device (nothing is played).
--unplug runs only the "unplug and recover" check: a scripted null audio device
(SYNTH_SMOKE_AUDIO_LOSS_MS) dies 500 ms in, the app rebuilds it, and the status
line must say "Audio restored".
Needs a debug build: the panic check uses SYNTH_SMOKE_PANIC and the unplug check
SYNTH_SMOKE_AUDIO_LOSS_MS, which release builds ignore.
"""
import fcntl
import os
import pty
import select
import struct
import sys
import termios
import time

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
READY = b"q:quit"  # the key hints, drawn once the first frame is on screen


def exit_code_msg(code):
    return f"exit code {code}"


def ui_failed_msg(out):
    return f"UI did not start; got {out[-300:]!r}"


def read_until(fd, needle, timeout):
    buf, deadline = b"", time.monotonic() + timeout
    while needle not in buf and time.monotonic() < deadline:
        ready, _, _ = select.select([fd], [], [], 0.05)
        if ready:
            try:
                chunk = os.read(fd, 65536)
            except OSError:  # EIO: child closed the pty
                break
            if not chunk:
                break
            buf += chunk
    return buf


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


def spawn(env=None, extra_args=(), app_args=None, size=(36, 120)):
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


def read_through(fd, out, needle, timeout=5):
    """Keeps reading until `needle` is in `out`, the child closes the pty, or
    `timeout` seconds pass in total."""
    deadline = time.monotonic() + timeout
    while needle not in out:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        chunk = read_until(fd, needle, remaining)
        if not chunk:
            break
        out += chunk
    return out


def check(ok, label, message, pid=None):
    """Fails the smoke test with `message` unless `ok`, killing `pid` first."""
    if ok:
        return
    if pid is not None:
        os.kill(pid, 9)
    sys.exit(f"[{label}] {message}")


def expect_on_screen(app, out, text):
    """Reads until `text` is on screen; fails (and kills the app) otherwise.
    `app` is the (pid, fd, label) of a running app."""
    pid, fd, label = app
    out += read_until(fd, text, 5)
    check(text in out, label, f"expected {text!r} on screen; got {out[-300:]!r}", pid)
    return out


def start_ui(label, extra_args):
    """Starts the app and waits until its UI is up. Returns (pid, fd, output)."""
    pid, fd = spawn(extra_args=extra_args)
    out = read_until(fd, READY, 10)
    check(ENTER_ALT in out and READY in out, label, ui_failed_msg(out), pid)
    return pid, fd, out


def finish(pid, fd, label):
    """Waits for the app to exit and returns its exit code."""
    status = wait_or_kill(pid, label)
    os.close(fd)
    return os.waitstatus_to_exitcode(status)


def run_quit(keys, label, extra_args=(), refusal=None):
    """Starts the app, sends `keys`, and checks it exits 0 with the terminal restored.

    With `refusal=(text, more_keys)` the first `keys` must not quit: `text` has to
    appear on screen, and `more_keys` are sent afterwards to quit."""
    pid, fd, out = start_ui(label, extra_args)
    os.write(fd, keys)
    if refusal is not None:
        text, more_keys = refusal
        out = expect_on_screen((pid, fd, label), out, text)
        os.write(fd, more_keys)
    out += read_until(fd, LEAVE_ALT, 5)
    code = finish(pid, fd, label)
    check(code == 0, label, exit_code_msg(code))
    check(LEAVE_ALT in out, label, NOT_RESTORED)
    check(not WITH_AUDIO or b"Output:" in out, label, "audio did not open (no 'Output:' line on screen)")
    print(f"[{label}] started{' with audio' if WITH_AUDIO else ''}, quit with exit 0, terminal restored")


def restored_before(out, msg):
    """True if the terminal was restored and `msg` was printed after that."""
    return LEAVE_ALT in out and msg in out and out.index(LEAVE_ALT) < out.index(msg)


def run_panic(label):
    """Checks that a panic aborts the app and restores the terminal before the message."""
    pid, fd = spawn({"SYNTH_SMOKE_PANIC": "1"})  # aborts on its own after the first frame
    msg = PANIC_MSG
    # The message is printed after the terminal is restored, so read until it
    # arrives; stopping at LEAVE_ALT raced with the message (seen in CI).
    out = read_through(fd, read_until(fd, READY, 10), msg)
    status = wait_or_kill(pid, label)
    os.close(fd)
    aborted = os.WIFSIGNALED(status) and os.WTERMSIG(status) == 6
    check(aborted, label, f"expected SIGABRT (panic = abort), got status {status}")
    check(restored_before(out, msg), label, NOT_RESTORED_BEFORE_PANIC)
    print(f"[{label}] panic aborted the process and the terminal was restored first")


def run_instrument(label):
    """Opens the Instrument screen, edits a parameter, sets the gate, auditions
    (no engine here: the app only says so) and quits cleanly."""
    pid, fd, out = start_ui(label, ())
    app = (pid, fd, label)
    os.write(fd, b"3")
    out = expect_on_screen(app, out, b"FILTER")
    # The screen has no "Instrument" title; its header line names the track's source.
    check(b"(from Pattern)" in out, label, f"expected the instrument header on screen; got {out[-300:]!r}", pid)
    os.write(fd, b"jlh0")
    os.write(fd, b":gate 400\r")
    out = expect_on_screen(app, out, b"400 ms")
    os.write(fd, b"a")
    time.sleep(0.2)
    os.write(fd, b"\x03")
    out += read_until(fd, LEAVE_ALT, 5)
    code = finish(pid, fd, label)
    check(code == 0, label, exit_code_msg(code))
    check(LEAVE_ALT in out, label, NOT_RESTORED)
    print(f"[{label}] instrument screen edited and auditioned, quit with exit 0, terminal restored")


def run_too_small(label):
    """An 80x24 terminal gets the too-small message and still quits cleanly."""
    pid, fd = spawn(size=(24, 80))
    # Each word is positioned separately on screen, so look for the size token.
    msg = b"80x24,"
    out = read_until(fd, msg, 10)
    check(ENTER_ALT in out and msg in out, label, f"no too-small message; got {out[-300:]!r}", pid)
    os.write(fd, b"\x03")
    out += read_until(fd, LEAVE_ALT, 5)
    code = finish(pid, fd, label)
    check(code == 0 and LEAVE_ALT in out, label, f"exit code {code}, restored: {LEAVE_ALT in out}")
    print(f"[{label}] 80x24 shows the too-small message, quit with exit 0, terminal restored")


def run_instrument_panic(label):
    """A panic while the Instrument screen is drawn aborts and restores the terminal
    first. The abort kills the stream; no engine cleanup is claimed."""
    pid, fd = spawn({"SYNTH_SMOKE_PANIC": "instrument"})
    out = read_until(fd, READY, 10)
    check(READY in out, label, f"UI did not start (it must not panic on screen 1); got {out[-300:]!r}", pid)
    os.write(fd, b"3")
    msg = PANIC_MSG
    out = read_through(fd, out, msg)
    status = wait_or_kill(pid, label)
    os.close(fd)
    aborted = os.WIFSIGNALED(status) and os.WTERMSIG(status) == 6
    check(aborted, label, f"expected SIGABRT (panic = abort), got status {status}")
    check(restored_before(out, msg), label, NOT_RESTORED_BEFORE_PANIC)
    print(f"[{label}] panic on the instrument screen aborted and the terminal was restored first")


def run_refuses_bad_song(label):
    """A song that cannot be loaded is reported on stderr before the terminal is set up."""
    pid, fd = spawn(extra_args=["/nonexistent/none.song.ron"])
    out = read_through(fd, b"", b"cannot read", 5)
    code = finish(pid, fd, label)
    reported = b"cannot read" in out and ENTER_ALT not in out
    check(code == 1 and reported, label, f"expected exit 1 with a message and no UI; got {code}, {out[-200:]!r}")
    print(f"[{label}] a missing song exits 1 before the UI starts")


def run_unplug(label):
    """The null device dies 500 ms in and comes back about 1.75 s later; the real
    run loop must rebuild it, say so, and still quit cleanly with the terminal restored."""
    pid, fd = spawn({"SYNTH_SMOKE_AUDIO_LOSS_MS": "500"}, app_args=[])
    out = read_until(fd, READY, 10)
    check(ENTER_ALT in out and READY in out, label, ui_failed_msg(out), pid)
    # The screen is drawn as a diff against the previous frame, so "Audio restored"
    # arrives split ("Audio " is already on screen from "Audio lost"). The tail of
    # the status line is sent in one piece and names the fifth (successful) open.
    restored = b"on null device (open #5)"
    out = read_through(fd, out, restored, 10)
    check(restored in out, label, f"audio was not restored within 10s; got {out[-300:]!r}", pid)
    lost = b"AUDIO LOST" in out  # best effort: the banner lasts ~1.75 s and a frame may skip it
    os.write(fd, b"q")
    out = read_through(fd, out, LEAVE_ALT, 5)
    code = finish(pid, fd, label)
    check(code == 0, label, exit_code_msg(code))
    check(LEAVE_ALT in out, label, NOT_RESTORED)
    print(f"[{label}] device lost and rebuilt (banner seen: {lost}), quit with exit 0, terminal restored")


def run_no_device(label):
    """Startup with an output that cannot be opened reaches the UI in the failed
    state (what a runner without a sound device sees) and still quits cleanly."""
    pid, fd = spawn(app_args=["--device", "smoke-no-such-device"])
    out = read_until(fd, READY, 10)
    check(ENTER_ALT in out and READY in out, label, ui_failed_msg(out), pid)
    out = expect_on_screen((pid, fd, label), out, b"NO AUDIO:")
    os.write(fd, b"q")
    out += read_until(fd, LEAVE_ALT, 5)
    code = finish(pid, fd, label)
    check(code == 0 and LEAVE_ALT in out, label, f"exit code {code}, restored: {LEAVE_ALT in out}")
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
run_quit(b"\rq", "edit-q-refuses", refusal=(b"Unsaved changes", b"\x03"))
run_quit(b"q", "demo-song", ["songs/demo.song.ron"])
run_refuses_bad_song("bad-song")
run_no_device("no-device")
run_panic("panic")
run_instrument("instrument")
run_too_small("too-small")
run_instrument_panic("instrument-panic")
