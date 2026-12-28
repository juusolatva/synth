"""The user's own sounds in smoke-tui.py: one saved, found again by the next
start in a new song, loaded, renamed and deleted, beside a file that cannot be
read and stays as it was."""
import os
import shutil
import tempfile

from smoke_common import check, expect_gone, expect_on_screen, quit_cleanly, start_ui

CLEAR = b"\x15"  # ctrl-u, in the name prompt
NAME = "Smoke Bass"
NEW_NAME = "Smoke Lead"
BROKEN = b"not a preset"
BROKEN_FILE = "broken.ron"
PICKER = "enter:choose"


def sounds(home):
    return sorted(os.listdir(os.path.join(home, "synth", "presets")))


def expect_sounds(app, home, wanted):
    """The files of the folder, once the screen has said that they changed."""
    pid, _, label = app
    check(sounds(home) == wanted, label, f"the folder has {sounds(home)}, not {wanted}", pid)


def save(app, cap, home):
    """The first sound, under a name of the user's, with an effect in its channel."""
    fd = app[1]
    os.write(fd, b"3")
    expect_on_screen(app, cap, "(from Pattern)")
    os.write(fd, b"f")
    expect_on_screen(app, cap, "i:add effect")
    os.write(fd, b"i\r")
    expect_on_screen(app, cap, "EFFECTS  1 of 4")
    os.write(fd, b"w")
    expect_on_screen(app, cap, "Save sound as:")
    os.write(fd, CLEAR + NAME.encode() + b"\r")
    expect_on_screen(app, cap, f"Saved {NAME} with 1 effect")
    expect_on_screen(app, cap, f"patch: {NAME}")
    expect_sounds(app, home, ["smoke-bass.ron"])


def load(app, cap):
    """The saved sound with its effect, in the song of another start."""
    fd = app[1]
    os.write(fd, b"3p")
    for text in (PICKER, "yours", "unreadable"):
        expect_on_screen(app, cap, text)
    os.write(fd, b"gj\r")  # below Init
    expect_gone(app, cap, PICKER)
    expect_on_screen(app, cap, f"patch: {NAME}")
    os.write(fd, b"f")
    expect_on_screen(app, cap, "EFFECTS  1 of 4")
    os.write(fd, b"f")  # `p` is another key on this page
    expect_on_screen(app, cap, "[Sound]")


def rename_and_delete(app, cap, home):
    fd = app[1]
    os.write(fd, b"pgjr")
    expect_on_screen(app, cap, "Rename to:")
    os.write(fd, CLEAR + NEW_NAME.encode() + b"\r")
    expect_on_screen(app, cap, f"Renamed to {NEW_NAME}")
    expect_sounds(app, home, [BROKEN_FILE, "smoke-lead.ron"])
    os.write(fd, b"D")
    expect_on_screen(app, cap, "Delete this sound?")
    os.write(fd, b"y")
    expect_on_screen(app, cap, "Deleted smoke-lead.ron")
    expect_sounds(app, home, [BROKEN_FILE])
    os.write(fd, b"\x1b")
    expect_gone(app, cap, PICKER)


def run_presets(label):
    home = tempfile.mkdtemp(prefix="synth-smoke-presets-")
    spawn_args = {"env": {"XDG_CONFIG_HOME": home}}
    try:
        pid, fd, cap = start_ui(label, (), spawn_args)
        app = (pid, fd, label)
        save(app, cap, home)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)

        broken = os.path.join(home, "synth", "presets", BROKEN_FILE)
        with open(broken, "wb") as file:
            file.write(BROKEN)
        pid, fd, cap = start_ui(label, (), spawn_args)
        app = (pid, fd, label)
        load(app, cap)
        rename_and_delete(app, cap, home)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)
        with open(broken, "rb") as file:
            check(file.read() == BROKEN, label, "the unreadable file was changed")
    finally:
        shutil.rmtree(home, ignore_errors=True)
    print(f"[{label}] a sound saved, loaded in another song, renamed and deleted, an unreadable file left alone, terminal restored")
