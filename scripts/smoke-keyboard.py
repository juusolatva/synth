#!/usr/bin/env python3
"""Smoke test for the keyboard example (M2): run it in a pseudo-terminal with
--no-audio, answer its keyboard-protocol query as a kitty-capable and as a
plain terminal, play a note, quit, and check the terminal is restored.

usage: scripts/smoke-keyboard.py [path/to/keyboard]   (default: target/debug/examples/keyboard); runs from any directory

Build first: cargo build -p audio-io --example keyboard (a debug build: the panic
check uses SYNTH_SMOKE_PANIC, which release builds ignore).
"""
import fcntl
import os
import pty
import select
import struct
import sys
import termios
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))  # the repository root
BIN = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else os.path.join(ROOT, "target/debug/examples/keyboard")
QUERY = b"\x1b[?u\x1b[c"  # crossterm: kitty flags query + primary device attributes
KITTY_REPLY = b"\x1b[?0u\x1b[?62c"
PLAIN_REPLY = b"\x1b[?62c"
PUSH = b"\x1b[>15u"  # DISAMBIGUATE | REPORT_EVENT_TYPES | REPORT_ALTERNATE_KEYS | REPORT_ALL_KEYS_AS_ESCAPE_CODES
POP = b"\x1b[<1u"
READY = b"octave C4"  # the status line, printed once the example is ready for keys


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
    sys.exit(f"[{label}] example did not exit within {timeout}s")


def start(label, kitty, env=None):
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.environ.update(env or {})
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
            os.environ["TERM"] = "xterm-256color"
            os.execv(BIN, [BIN, "--no-audio"])
        finally:
            os._exit(127)  # only reached if execv failed: never run the parent's code
    out = read_until(fd, QUERY, 10)
    if QUERY not in out:
        os.kill(pid, 9)
        sys.exit(f"[{label}] no keyboard-protocol query; got {out[-300:]!r}")
    os.write(fd, KITTY_REPLY if kitty else PLAIN_REPLY)
    return pid, fd, out


def raw_mode_off(fd):
    lflag = termios.tcgetattr(fd)[3]
    return bool(lflag & termios.ICANON) and bool(lflag & termios.ECHO)


def finish(pid, fd, out, label):
    out += read_until(fd, b"\r\n\x00never", 1.5)  # drain until exit
    status = wait_or_kill(pid, label)
    restored = raw_mode_off(fd)
    os.close(fd)
    code = os.waitstatus_to_exitcode(status)
    if code != 0:
        sys.exit(f"[{label}] exit code {code}; output {out[-300:]!r}")
    if not restored:
        sys.exit(f"[{label}] raw mode still on after exit")
    return out


def gate_mode():
    label = "gate"
    pid, fd, out = start(label, kitty=False)
    out += read_until(fd, READY, 5)
    if b"no key-release events" not in out or READY not in out:
        os.kill(pid, 9)
        sys.exit(f"[{label}] fallback mode did not start; got {out[-300:]!r}")
    os.write(fd, b"a")  # a note with a fixed gate
    time.sleep(0.1)
    os.write(fd, b"x")  # octave up
    out += read_until(fd, b"octave C5", 2)
    os.write(fd, b"\x03")  # Ctrl-C (raw mode: a key, not a signal)
    out = finish(pid, fd, out, label)
    if b"octave C5" not in out:
        sys.exit(f"[{label}] octave key had no effect")
    if PUSH in out:
        sys.exit(f"[{label}] pushed keyboard flags without kitty support")
    print(f"[{label}] fallback mode started, played, quit with exit 0, raw mode off")


def kitty_mode():
    label = "kitty"
    pid, fd, out = start(label, kitty=True)
    out += read_until(fd, READY, 5)
    if b"notes sustain while held" not in out or PUSH not in out:
        os.kill(pid, 9)
        sys.exit(f"[{label}] kitty mode did not start; got {out[-300:]!r}")
    # 'a' press, 'a' release, then Ctrl-C, in kitty's CSI u encoding.
    os.write(fd, b"\x1b[97u")
    time.sleep(0.05)
    os.write(fd, b"\x1b[97;1:3u")
    time.sleep(0.05)
    os.write(fd, b"\x1b[99;5u")
    out = finish(pid, fd, out, label)
    if POP not in out:
        sys.exit(f"[{label}] keyboard flags not popped on exit")
    print(f"[{label}] press/release mode started, played, quit with exit 0, flags popped, raw mode off")


def panic_mode():
    label = "panic"
    pid, fd, out = start(label, kitty=True, env={"SYNTH_SMOKE_PANIC": "1"})
    out += read_until(fd, b"smoke-test panic", 5)
    status = wait_or_kill(pid, label)
    restored = raw_mode_off(fd)
    os.close(fd)
    if not os.WIFSIGNALED(status) or os.WTERMSIG(status) != 6:
        sys.exit(f"[{label}] expected SIGABRT (panic = abort), got status {status}")
    msg = b"smoke-test panic"
    if POP not in out or msg not in out or out.index(POP) > out.index(msg):
        sys.exit(f"[{label}] keyboard flags not popped before the panic message")
    if not restored:
        sys.exit(f"[{label}] raw mode still on after the panic")
    print(f"[{label}] panic aborted the process, flags popped and raw mode off first")


gate_mode()
kitty_mode()
panic_mode()
