"""The recording and export cases of smoke-tui.py: a take played from the MIDI
FIFO on the debug null device, and `:export` in a temporary directory."""
import os
import struct
import tempfile

from smoke_common import check, expect_on_screen, quit_cleanly, shown, start_ui
from smoke_midi import NOTE_OFF, NOTE_ON
from smoke_piano import NULL_AUDIO

NOTE_BLOCK = "\u2588"  # a note start in the piano roll
REC = "\u25cfREC"


def expect_notes(app, cap, there, what):
    """Waits until the piano roll does or does not show a note."""
    pid, fd, label = app
    cap.pump(fd, lambda c: (NOTE_BLOCK in c.screen.text()) == there, 5)
    check((NOTE_BLOCK in cap.screen.text()) == there, label, f"{what}; got {cap.describe()}", pid)


def expect_gone(app, cap, text):
    pid, fd, label = app
    cap.pump(fd, lambda c: text not in c.screen.text(), 5)
    check(text not in cap.screen.text(), label, f"{text!r} still on screen; got {cap.describe()}", pid)


def record_a_note(app, cap, keys):
    """`r`, the count-in, one note from the keyboard `keys` and `r` again."""
    pid, fd, label = app
    os.write(fd, b"r")
    expect_on_screen(app, cap, "COUNT")
    expect_on_screen(app, cap, REC)
    expect_gone(app, cap, "COUNT")
    os.write(keys, NOTE_ON)
    cap.pump(fd, lambda c: False, 0.4)  # hold the key for a while
    os.write(keys, NOTE_OFF)
    cap.pump(fd, lambda c: False, 0.2)
    os.write(fd, b"r")
    expect_on_screen(app, cap, "Recorded 1 note")
    check(REC not in cap.screen.text(), label, f"still recording; got {cap.describe()}", pid)


def run_record(label):
    """A take from the FIFO: COUNT, REC, the note in the piano roll, and one
    `u` that removes it."""
    with tempfile.TemporaryDirectory() as directory:
        fifo = os.path.join(directory, "midi")
        os.mkfifo(fifo)
        spawn_args = {"env": {**NULL_AUDIO, "SYNTH_SMOKE_MIDI": fifo}, "app_args": []}
        pid, fd, cap = start_ui(label, (), spawn_args)
        app = (pid, fd, label)
        keys = os.open(fifo, os.O_WRONLY)  # blocks until the app reads it
        expect_on_screen(app, cap, "smoke fifo connected")
        os.write(fd, b"2")
        expect_on_screen(app, cap, "Pattern")
        expect_notes(app, cap, False, "a note before the take")
        record_a_note(app, cap, keys)
        expect_notes(app, cap, True, "the recorded note is not shown")
        os.write(fd, b" u")
        expect_on_screen(app, cap, "Undo: Record Track 1")
        expect_notes(app, cap, False, "the note is still there after u")
        os.close(keys)
        os.write(fd, b"\x03")
        quit_cleanly(app, cap)
    print(f"[{label}] a take from the FIFO counted in, recorded and undone, terminal restored")


def wav_format(data):
    """(channels, sample rate, bits, data bytes) of a WAV file, or None."""
    if data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        return None
    at, form, size = 12, None, 0
    while at + 8 <= len(data):
        name, length = data[at : at + 4], struct.unpack_from("<I", data, at + 4)[0]
        if name == b"fmt ":
            _, channels, rate, _, _, bits = struct.unpack_from("<HHIIHH", data, at + 8)
            form = (channels, rate, bits)
        elif name == b"data":
            size = length
        at += 8 + length + length % 2
    return (*form, size) if form else None


def run_export(label):
    """`:export` of a saved song writes a 24-bit stereo WAV at 48 kHz next to
    it and leaves no temporary file."""
    with tempfile.TemporaryDirectory() as directory:
        song = os.path.join(directory, "smoke.song.ron")
        pid, fd, cap = start_ui(label, ())
        app = (pid, fd, label)
        os.write(fd, b"2l\r")
        expect_on_screen(app, cap, NOTE_BLOCK)
        os.write(fd, f":w {song}\r".encode())
        expect_on_screen(app, cap, "Saved")
        os.write(fd, b":export\r")
        cap.pump(fd, shown("Exported smoke.wav"), 60)
        check(shown("Exported smoke.wav")(cap), label, f"no export report; got {cap.describe()}", pid)
        os.write(fd, b":q\r")
        quit_cleanly(app, cap)
        names = sorted(os.listdir(directory))
        check(names == ["smoke.song.ron", "smoke.wav"], label, f"unexpected files {names}")
        with open(os.path.join(directory, "smoke.wav"), "rb") as out:
            data = out.read()
        form = wav_format(data)
        check(form is not None and form[:3] == (2, 48000, 24), label, f"unexpected WAV format {form}")
        check(0 < form[3] <= len(data), label, f"unexpected data size {form[3]} of {len(data)}")
    print(f"[{label}] :export wrote a 24-bit 48 kHz WAV and nothing else, terminal restored")
