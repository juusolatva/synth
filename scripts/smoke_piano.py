"""The piano mode cases of smoke-tui.py: the kitty keyboard flags pushed and
popped against an emulated terminal, and notes heard on the meter of the debug
null device."""
import os
import time

from smoke_common import LEAVE_ALT, check, expect_on_screen, quit_cleanly, raw, start_ui

QUERY = b"\x1b[?u\x1b[c"  # crossterm: kitty flags query + primary device attributes
KITTY_REPLY = b"\x1b[?0u\x1b[?62c"
PLAIN_REPLY = b"\x1b[?62c"
PUSH = b"\x1b[>15u"  # the four flags of piano mode
POP = b"\x1b[<1u"
CTRL_K = b"\x0b"
A_PRESS, A_RELEASE = b"\x1b[97u", b"\x1b[97;1:3u"
KITTY_CTRL_C = b"\x1b[99;5u"
# A null device that renders the engine and is not lost within the test.
NULL_AUDIO = {"SYNTH_SMOKE_AUDIO_LOSS_MS": "600000"}
METER_GLYPHS = "\u2588\u2587\u2586\u2585\u2584\u2583\u2582\u2581\u2589\u258a\u258b\u258c\u258d\u258e\u258f"


def metered(cap):
    """The meter on the audio line shows a level."""
    return any("CPU" in line and any(g in line for g in METER_GLYPHS) for line in cap.screen.text().split("\n"))


def expect_meter(app, cap, lit, what):
    pid, fd, label = app
    cap.pump(fd, lambda c: metered(c) == lit, 8)
    check(metered(cap) == lit, label, f"{what}; got {cap.describe()}", pid)


def expect_raw(app, cap, done, what):
    pid, fd, label = app
    cap.pump(fd, done, 5)
    check(done(cap), label, f"{what}; got {cap.describe()}", pid)


def enter_piano(label, reply, env=None):
    """Starts the app on the null device, presses Ctrl-k and answers the
    keyboard query with `reply`. Returns ((pid, fd, label), capture)."""
    spawn_args = {"env": {**NULL_AUDIO, **(env or {})}, "app_args": []}
    pid, fd, cap = start_ui(label, (), spawn_args)
    app = (pid, fd, label)
    check(QUERY not in cap.raw and PUSH not in cap.raw, label, "the keyboard was queried before piano mode", pid)
    os.write(fd, CTRL_K)
    expect_raw(app, cap, raw(QUERY), "no keyboard query on entering piano mode")
    os.write(fd, reply)
    expect_on_screen(app, cap, "PIANO C4")
    return app, cap


def run_piano_kitty(label):
    """A press sounds until its release, and the flags are popped while the help
    is open and again on exit."""
    app, cap = enter_piano(label, KITTY_REPLY)
    pid, fd, _ = app
    expect_raw(app, cap, raw(PUSH), "the flags were not pushed")
    check(not metered(cap), label, f"a level before any note; got {cap.describe()}", pid)
    os.write(fd, A_PRESS)
    expect_meter(app, cap, True, "no level after the press")
    cap.pump(fd, lambda c: False, 1.0)  # long past any gate
    check(metered(cap), label, f"the held note did not sustain; got {cap.describe()}", pid)
    os.write(fd, A_RELEASE)
    expect_meter(app, cap, False, "the note sounds after its release")

    os.write(fd, A_PRESS)
    expect_meter(app, cap, True, "no level after the second press")
    os.write(fd, b"\x1b[O")  # the terminal window lost the focus
    expect_meter(app, cap, False, "the note sounds after the focus was lost")

    pops = cap.raw.count(POP)
    os.write(fd, b"?")
    expect_raw(app, cap, lambda c: c.raw.count(POP) == pops + 1, "the help did not pop the flags")
    os.write(fd, b"?")
    expect_raw(app, cap, lambda c: c.raw.count(PUSH) == 2, "the flags were not pushed again")
    check(cap.raw.count(QUERY) == 1, label, "the terminal was queried twice", pid)
    # Both keys in one write, so within one frame: the flags follow every key,
    # not the state at the end of the frame.
    pops, pushes = cap.raw.count(POP), cap.raw.count(PUSH)
    os.write(fd, b"??")
    expect_raw(
        app, cap, lambda c: c.raw.count(POP) == pops + 1 and c.raw.count(PUSH) == pushes + 1,
        "the flags did not follow each key of one write",
    )
    os.write(fd, KITTY_CTRL_C)
    quit_cleanly(app, cap)
    check(cap.raw.count(POP) == cap.raw.count(PUSH), label, "a push without its pop")
    check(cap.raw.rindex(POP) < cap.raw.index(LEAVE_ALT), label, "flags not popped before leaving the alternate screen")
    print(f"[{label}] flags pushed and popped, a held note sustained and its release ended it")


def run_piano_queued(label):
    """A key already waiting when the keyboard is queried is played for the
    gate: its release was never going to come."""
    spawn_args = {"env": NULL_AUDIO, "app_args": []}
    pid, fd, cap = start_ui(label, (), spawn_args)
    app = (pid, fd, label)
    os.write(fd, CTRL_K + b"a")
    expect_raw(app, cap, raw(QUERY), "no keyboard query on entering piano mode")
    os.write(fd, KITTY_REPLY)
    expect_meter(app, cap, True, "no level after the queued key")
    expect_meter(app, cap, False, "the queued key stuck")
    os.write(fd, KITTY_CTRL_C)
    quit_cleanly(app, cap)
    print(f"[{label}] a key queued before the keyboard query was gated")


def run_piano_plain(label):
    """A terminal that answers no: nothing is pushed, the app says why notes do
    not sustain, and a key plays for the gate."""
    app, cap = enter_piano(label, PLAIN_REPLY)
    pid, fd, _ = app
    expect_on_screen(app, cap, "kitty-capable")
    os.write(fd, b"a")
    expect_meter(app, cap, True, "no level after the key")
    expect_meter(app, cap, False, "the gated note did not end")
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)
    check(PUSH not in cap.raw and POP not in cap.raw, label, "keyboard flags written without kitty support")
    print(f"[{label}] no kitty support: nothing pushed, a gated note played")


def start_piano_panic(label):
    """A panic while the flags are pushed (the Mixer's first frame). Returns
    (pid, fd, capture) once the panic message arrived."""
    app, cap = enter_piano(label, KITTY_REPLY, {"SYNTH_SMOKE_PANIC": "mixer"})
    pid, fd, _ = app
    expect_raw(app, cap, raw(PUSH), "the flags were not pushed")
    os.write(fd, b"4")
    cap.pump(fd, raw(b"intentional panic"), 5)
    popped = POP in cap.raw and LEAVE_ALT in cap.raw and cap.raw.index(POP) < cap.raw.index(LEAVE_ALT)
    check(popped, label, f"flags not popped before the terminal was restored; got {cap.describe()}", pid)
    return pid, fd, cap
