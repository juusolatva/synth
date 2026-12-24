"""The MIDI cases of smoke-tui.py: a FIFO stands in for a keyboard
(SYNTH_SMOKE_MIDI, debug builds) and its notes are heard on the meter of the
debug null device."""
import os
import tempfile

from smoke_common import expect_on_screen, quit_cleanly, start_ui
from smoke_piano import NULL_AUDIO, expect_meter

NOTE_ON, NOTE_OFF = bytes([0x90, 60, 100]), bytes([0x80, 60, 0])


def run_midi(label):
    """Notes from the FIFO move the meter, and closing it (an unplugged
    keyboard) ends the held note."""
    with tempfile.TemporaryDirectory() as directory:
        fifo = os.path.join(directory, "midi")
        os.mkfifo(fifo)
        spawn_args = {"env": {**NULL_AUDIO, "SYNTH_SMOKE_MIDI": fifo}, "app_args": []}
        pid, fd, cap = start_ui(label, (), spawn_args)
        app = (pid, fd, label)
        # Blocks until the app has the other end open.
        keys = os.open(fifo, os.O_WRONLY)
        expect_on_screen(app, cap, "smoke fifo connected")
        expect_on_screen(app, cap, "  MIDI  Output")
        os.write(keys, NOTE_ON)
        expect_meter(app, cap, True, "no level after the note on")
        os.write(keys, NOTE_OFF)
        expect_meter(app, cap, False, "the note sounds after its note off")
        os.write(keys, NOTE_ON)
        expect_meter(app, cap, True, "no level after the second note on")
        os.close(keys)
        expect_on_screen(app, cap, "smoke fifo disconnected")
        expect_meter(app, cap, False, "the note sounds after the keyboard left")
        os.write(fd, b"q")
        quit_cleanly(app, cap)
    print(f"[{label}] a note from the FIFO played and ended, also when the FIFO closed")
