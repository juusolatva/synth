#!/usr/bin/env python3
"""Smoke test of the real synth-gui binary in a window: it draws, takes keys and
the mouse, saves, closes and keeps unsaved changes when it is ended.

usage: scripts/smoke-gui.py [path/to/synth-gui]   (default: target/debug/synth-gui)

Starts an X server of its own (Xvfb), so it needs no screen and leaves the
desktop alone. Needs Xvfb, libXtst and Mesa's software OpenGL.
"""

import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from smoke_x11 import Display

ROOT = Path(__file__).resolve().parent.parent
DEMO = ROOT / "songs" / "demo.song.ron"
TIMEOUT_S = 20.0
TITLE = " - synth"
# The start of the demo song's loop on the ruler, and a place a bar later.
LOOP_START = (631, 100)
LATER = (881, 100)
# The cap of the first strip's fader on the Mixer, and a place lower down.
FADER = (43, 326)
LOWER = (43, 450)
# Less than a row lower, which a terminal cannot tell from the cap.
A_LITTLE_LOWER = (43, 334)
# The first G5 of the demo song's edited pattern, and a place a beat later and
# two semitones up.
NOTE = (215, 333)
MOVED = (278, 297)
# The bar of the first parameter on the Instrument screen, and a place further
# right on it.
BAR = (270, 135)
FULLER = (310, 135)
# A place on the demo song's first clip, beside its name, and the clip's colour.
CLIP = (300, 118)
CLIP_COLOUR = (116, 156, 240)


def wait_for(what, check, timeout_s=TIMEOUT_S):
    """The first true value of `check()`."""
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        found = check()
        if found:
            return found
        time.sleep(0.03)
    raise AssertionError(f"timed out waiting for {what}")


class Session:
    """synth-gui on a copy of the demo song, in folders of its own."""

    def __init__(self, binary, server, folder):
        self.display = Display(server)
        self.folder = Path(folder)
        self.song = self.folder / "smoke.song.ron"
        shutil.copy(DEMO, self.song)
        self.process = subprocess.Popen(
            [binary, "--no-audio", "--no-midi", str(self.song)],
            env=environment(folder, server),
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            self.window = wait_for("the window", self.find_window)
            self.display.focus(self.window)
            # From the Pattern, where it starts as the terminal version does.
            self.display.type("1")
        except BaseException:
            self.end()
            raise

    def find_window(self):
        if self.process.poll() is not None:
            raise AssertionError(f"ended at start: {self.process.stderr.read()}")
        return self.display.find(TITLE)

    def wait_changed(self, changed):
        """Waits until the title has, or no longer has, the `*` of changes."""
        wait_for(f"unsaved changes: {changed}", lambda: self.is_changed() == changed)

    def is_changed(self):
        return "*" in self.display.title(self.window)

    def save(self):
        """Saves with `:w` and returns the file."""
        saved = self.song.stat().st_mtime_ns
        self.display.type(":w\n")
        wait_for("the file", lambda: self.song.stat().st_mtime_ns != saved)
        self.wait_changed(False)
        return self.song.read_text()

    def wait_exit(self):
        code = self.process.wait(TIMEOUT_S)
        errors = self.process.stderr.read()
        assert code == 0, f"exit {code}: {errors}"

    def recovery_files(self):
        return list(self.folder.glob("smoke.song.ron.autosave-*"))

    def end(self):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait()
        self.process.stderr.close()
        self.display.close()


def environment(folder, server):
    env = dict(os.environ, LIBGL_ALWAYS_SOFTWARE="1")
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("DISPLAY", None)
    if server:
        env["DISPLAY"] = server
    env["XDG_STATE_HOME"] = str(Path(folder) / "state")
    env["XDG_CONFIG_HOME"] = str(Path(folder) / "config")
    return env


def picture(session):
    def shows_clip():
        found = session.display.pixel(*CLIP)
        return all(abs(a - b) <= 3 for a, b in zip(found, CLIP_COLOUR))

    wait_for("the first clip in the window", shows_clip)
    session.display.type("2")
    wait_for("another screen", lambda: not shows_clip())
    session.display.type("1q")
    session.wait_exit()
    return "the window showed a clip, and not on another screen"


def keys(session):
    before = session.save()
    session.display.type("M")
    session.wait_changed(True)
    assert session.save() != before, "the mute was not saved"
    session.display.type("q")
    session.wait_exit()
    return "M muted a track, :w saved it, q quit"


def drag_is_undone(session, start, end):
    before = session.save()
    session.display.drag(start, end)
    session.wait_changed(True)
    assert session.save() != before, "the drag changed nothing"
    session.display.type("u")
    session.wait_changed(True)
    assert session.save() == before, "u did not take the drag back"


def drag_and_undo(session, start, end):
    drag_is_undone(session, start, end)
    session.display.type("q")
    session.wait_exit()


def mouse(session):
    drag_and_undo(session, LOOP_START, LATER)
    return "a drag moved the start of the loop and one u took it back"


def pattern(session):
    session.display.type("2")
    drag_and_undo(session, NOTE, MOVED)
    return "a drag moved a note and one u took it back"


def instrument(session):
    session.display.type("3")
    drag_and_undo(session, BAR, FULLER)
    return "a drag moved a parameter's bar and one u took it back"


def mixer(session):
    session.display.type("4")
    drag_is_undone(session, FADER, A_LITTLE_LOWER)
    drag_and_undo(session, FADER, LOWER)
    return "drags of less than a row and of many moved a fader and one u took each back"


def close_button(session):
    session.display.type("M")
    session.wait_changed(True)
    session.display.request_close(session.window)
    time.sleep(0.5)
    assert session.process.poll() is None, "closed over unsaved changes"
    session.save()
    session.display.request_close(session.window)
    session.wait_exit()
    return "the close button waited for the changes to be saved"


def terminate(session):
    session.display.type("M")
    session.wait_changed(True)
    session.process.send_signal(signal.SIGTERM)
    session.wait_exit()
    assert session.recovery_files(), "no recovery file"
    return "SIGTERM ended it and kept the unsaved change"


def check_refusals(binary):
    """What must fail does so with a message and exit code 1."""
    with tempfile.TemporaryDirectory() as folder:
        for args, wanted in [
            (["--no-audio", "--no-midi", "missing.song.ron"], "missing.song.ron"),
            (["--no-audio", "--no-midi"], "cannot show the window"),
        ]:
            done = subprocess.run(
                [binary, *args], env=environment(folder, None), cwd=folder,
                capture_output=True, text=True, timeout=TIMEOUT_S, check=False,
            )
            assert done.returncode == 1, f"{args}: exit {done.returncode}: {done.stderr}"
            assert wanted in done.stderr, f"{args}: {done.stderr!r}"
    print("[refusals] a missing song and a missing display exit 1 and say why")


def start_server():
    """An X server on a free display: its process and its name."""
    read, write = os.pipe()
    # Without -noreset it starts again when a case ends and its last client goes,
    # and refuses the next one that comes too early.
    server = subprocess.Popen(
        ["Xvfb", "-displayfd", str(write), "-screen", "0", "1280x800x24", "-nolisten", "tcp",
         "-noreset"],
        pass_fds=[write], stderr=subprocess.DEVNULL,
    )
    os.close(write)
    with os.fdopen(read) as pipe:
        number = pipe.readline().strip()
    if not number:
        raise SystemExit("smoke-gui: Xvfb did not start")
    return server, f":{number}"


def main():
    default = ROOT / "target" / "debug" / "synth-gui"
    binary = str(Path(sys.argv[1] if len(sys.argv) > 1 else default).resolve())
    check_refusals(binary)
    server, name = start_server()
    try:
        for case in [picture, keys, mouse, pattern, instrument, mixer, close_button, terminate]:
            with tempfile.TemporaryDirectory() as folder:
                session = Session(binary, name, folder)
                try:
                    print(f"[{case.__name__}] {case(session)}")
                finally:
                    session.end()
    finally:
        server.terminate()
        server.wait()


if __name__ == "__main__":
    main()
