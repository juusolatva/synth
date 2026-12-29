"""The user's own sounds and effect chains in smoke-tui.py: one of each saved,
found again by the next start in a new song, loaded and deleted, the sound also
renamed, beside a file that cannot be read and stays as it was. Then a drum
pad's choke group, set on the same Channel page and found in the saved song."""
import os
import shutil
import tempfile

from smoke_common import check, expect_gone, expect_on_screen, quit_cleanly, start_ui

CLEAR = b"\x15"  # ctrl-u, in the name prompt
NAME = "Smoke Bass"
NEW_NAME = "Smoke Lead"
CHAIN = "Smoke Board"
BROKEN = b"not a preset"
BROKEN_FILE = "broken.ron"
PICKER = "enter:choose"
ONE_EFFECT = "EFFECTS  1 of 4"


def expect_files(app, folder, wanted):
    """The files of the folder, once the screen has said that they changed."""
    pid, _, label = app
    found = sorted(os.listdir(folder))
    check(found == wanted, label, f"{folder} has {found}, not {wanted}", pid)


def sounds(home):
    return os.path.join(home, "synth", "presets")


def chains(home):
    return os.path.join(home, "synth", "chains")


def save(app, cap, home):
    """The first sound, under a name of the user's, with an effect in its channel."""
    fd = app[1]
    os.write(fd, b"3")
    expect_on_screen(app, cap, "(from Pattern)")
    os.write(fd, b"f")
    expect_on_screen(app, cap, "i:add effect")
    os.write(fd, b"i\r")
    expect_on_screen(app, cap, ONE_EFFECT)
    os.write(fd, b"W")
    expect_on_screen(app, cap, "Save effects as:")
    os.write(fd, CLEAR + CHAIN.encode() + b"\r")
    expect_on_screen(app, cap, f"Saved {CHAIN}: 1 effect")
    expect_files(app, chains(home), ["smoke-board.ron"])
    os.write(fd, b"w")
    expect_on_screen(app, cap, "Save sound as:")
    os.write(fd, CLEAR + NAME.encode() + b"\r")
    expect_on_screen(app, cap, f"Saved {NAME} with 1 effect")
    expect_on_screen(app, cap, f"patch: {NAME}")
    expect_files(app, sounds(home), ["smoke-bass.ron"])


def load_and_delete_chain(app, cap, home):
    """The saved chain on the sound of another start's song."""
    fd = app[1]
    os.write(fd, b"3f")
    expect_on_screen(app, cap, "EFFECTS  0 of 4")
    os.write(fd, b"P")
    expect_on_screen(app, cap, PICKER)
    os.write(fd, b"\r")
    expect_on_screen(app, cap, ONE_EFFECT)
    os.write(fd, b"PD")
    expect_on_screen(app, cap, "Delete this effect chain?")
    os.write(fd, b"y")
    expect_on_screen(app, cap, "Deleted smoke-board.ron")
    expect_files(app, chains(home), [])
    os.write(fd, b"uf")
    expect_on_screen(app, cap, "[Sound]")


def load(app, cap):
    """The saved sound with its effect, in the same song."""
    fd = app[1]
    os.write(fd, b"p")
    for text in (PICKER, "yours", "unreadable"):
        expect_on_screen(app, cap, text)
    os.write(fd, b"gj\r")  # below Init
    expect_gone(app, cap, PICKER)
    expect_on_screen(app, cap, f"patch: {NAME}")
    os.write(fd, b"f")
    expect_on_screen(app, cap, ONE_EFFECT)
    os.write(fd, b"f")  # `p` is another key on this page
    expect_on_screen(app, cap, "[Sound]")


def rename_and_delete(app, cap, home):
    fd = app[1]
    os.write(fd, b"pgjr")
    expect_on_screen(app, cap, "Rename to:")
    os.write(fd, CLEAR + NEW_NAME.encode() + b"\r")
    expect_on_screen(app, cap, f"Renamed to {NEW_NAME}")
    expect_files(app, sounds(home), [BROKEN_FILE, "smoke-lead.ron"])
    os.write(fd, b"D")
    expect_on_screen(app, cap, "Delete this sound?")
    os.write(fd, b"y")
    expect_on_screen(app, cap, "Deleted smoke-lead.ron")
    expect_files(app, sounds(home), [BROKEN_FILE])
    os.write(fd, b"\x1b")
    expect_gone(app, cap, PICKER)


def choke(label, home):
    """A group typed on the Channel page of a drum pad, saved with the song."""
    song = os.path.join(home, "choke.song.ron")
    pid, fd, cap = start_ui(label, (), {"env": {"XDG_CONFIG_HOME": home}})
    app = (pid, fd, label)
    os.write(fd, b"3p")
    expect_on_screen(app, cap, PICKER)
    os.write(fd, b"G\r")  # Drum Kit is the last entry
    expect_on_screen(app, cap, "kit Basic Kit")
    os.write(fd, b"f")
    expect_on_screen(app, cap, "Choke group")
    os.write(fd, b"jjj\r")
    expect_on_screen(app, cap, "0 is none")
    os.write(fd, b"8\r")
    expect_on_screen(app, cap, "no other pad is in group 8")
    os.write(fd, b":w " + song.encode() + b"\r")
    expect_on_screen(app, cap, "Saved")
    with open(song, encoding="utf-8") as file:
        check("choke: 8" in file.read(), label, "the group is not in the song", pid)
    os.write(fd, b"\x03")
    quit_cleanly(app, cap)


def run_presets(label):
    home = tempfile.mkdtemp(prefix="synth-smoke-presets-")
    spawn_args = {"env": {"XDG_CONFIG_HOME": home}}
    try:
        pid, fd, cap = start_ui(label, (), spawn_args)
        app = (pid, fd, label)
        save(app, cap, home)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)

        broken = os.path.join(sounds(home), BROKEN_FILE)
        with open(broken, "wb") as file:
            file.write(BROKEN)
        pid, fd, cap = start_ui(label, (), spawn_args)
        app = (pid, fd, label)
        load_and_delete_chain(app, cap, home)
        load(app, cap)
        rename_and_delete(app, cap, home)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)
        with open(broken, "rb") as file:
            check(file.read() == BROKEN, label, "the unreadable file was changed")
        choke(label, home)
    finally:
        shutil.rmtree(home, ignore_errors=True)
    print(f"[{label}] a sound and an effect chain saved, loaded in another song and deleted, the sound renamed, an unreadable file left alone, a drum pad's choke group saved with its song, terminal restored")
