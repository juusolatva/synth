"""The Mod page case of smoke-tui.py: one slot set by keys and one by mouse,
a step undone and redone, and the song saved for the next start."""
import os

from smoke_common import check, expect_on_screen, sgr
from smoke_mouse import drag_cells, find_glyph, settle

BY_KEYS = "1 LFO 1 Cutoff 5.0 %"
BY_MOUSE = "2 Mod env Resonance"
# The bar starts this many cells into the amount's column.
BAR_X = 9
# Slot 2's line as the drag left it, to be found again in the saved song.
DRAGGED = []


def table_row(cap, number):
    """The table's line of slot `number`, its cells one space apart."""
    for line in cap.screen.text().split("\n"):
        words = line.strip("│ ").split()
        if line.startswith("│") and words[:1] == [str(number)]:
            return " ".join(words)
    return ""


def expect_row(app, cap, wanted, there=True):
    """Waits until the line of a slot does (or does not) start with a text.
    `wanted` is the (slot number, text)."""
    pid, fd, label = app
    number, start = wanted

    def done(c):
        return table_row(c, number).startswith(start) == there

    cap.pump(fd, done, 5)
    check(done(cap), label, f"slot {number} is {table_row(cap, number)!r}, against {start!r}; got {cap.describe()}", pid)


def click(app, cap, cell):
    os.write(app[1], sgr(0, cell) + sgr(0, cell, press=False))
    settle(app, cap)


def pick(app, cap, cell, name):
    """A click selects a name's cell, a second one opens its list."""
    pid, _, label = app
    click(app, cap, cell)
    settle(app, cap, 0.4)
    click(app, cap, cell)
    expect_on_screen(app, cap, "enter:choose")
    item = find_glyph(cap, name)
    check(item is not None, label, f"no {name!r} to click; got {cap.describe()}", pid)
    click(app, cap, item)


def set_by_keys(app, cap):
    """Slot 1: the LFO moves the cutoff."""
    fd = app[1]
    os.write(fd, b"3")
    expect_on_screen(app, cap, "(from Pattern)")
    os.write(fd, b"m")
    expect_on_screen(app, cap, "Scaled by")
    os.write(fd, b"l]" + b"l" * 5 + b"]l")
    expect_row(app, cap, (1, BY_KEYS))
    expect_on_screen(app, cap, "Slot 1: LFO 1 moves Cutoff by up to 0.25 octaves.")


def set_by_mouse(app, cap):
    """Slot 2: two names picked from their lists and the amount dragged, which
    one `u` takes back whole."""
    pid, fd, label = app
    heads = [find_glyph(cap, head) for head in ("From", "To ", "Amount")]
    check(all(heads), label, f"no table heading; got {cap.describe()}", pid)
    (from_x, top), (to_x, _), (amount_x, _) = heads
    row = top + 2
    pick(app, cap, (from_x, row), "Mod env")
    expect_row(app, cap, (2, "2 Mod env"))
    pick(app, cap, (to_x, row), "Resonance")
    expect_row(app, cap, (2, BY_MOUSE + " 0.0 %"))
    drag_cells(app, cap, (amount_x + BAR_X + 3, row), (amount_x + BAR_X + 7, row))
    expect_row(app, cap, (2, BY_MOUSE + " 0.0 %"), there=False)
    dragged = table_row(cap, 2)
    DRAGGED.append(dragged)
    os.write(fd, b"u")
    expect_row(app, cap, (2, BY_MOUSE + " 0.0 %"))
    os.write(fd, b"\x12")  # ctrl-r
    expect_row(app, cap, (2, dragged))


def first(app, cap):
    set_by_keys(app, cap)
    set_by_mouse(app, cap)


def reopen(app, cap):
    os.write(app[1], b"3m")
    expect_row(app, cap, (1, BY_KEYS))
    expect_row(app, cap, (2, DRAGGED[-1]))
