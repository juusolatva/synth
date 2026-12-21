"""Tests for the screen model the TUI smoke test reads text from."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from smoke_screen import Screen  # noqa: E402

ALT_ON = b"\x1b[?1049h"
SHOWN = "Unsaved changes:"


def render(data, rows=5, cols=20):
    screen = Screen(rows, cols)
    screen.feed(data)
    return screen


def render_split(data, at, rows=5, cols=20):
    screen = Screen(rows, cols)
    screen.feed(data[:at])
    screen.feed(data[at:])
    return screen


def cell(screen, row, col):
    return screen.grid[row][col]


class SplitFeedTest(unittest.TestCase):
    def assert_same_at_every_split(self, data, rows=5, cols=20):
        whole = render(data, rows, cols)
        for at in range(len(data) + 1):
            with self.subTest(split=at):
                part = render_split(data, at, rows, cols)
                self.assertEqual(part.text(), whole.text())
                self.assertEqual((part.row, part.col), (whole.row, whole.col))

    def test_multibyte_glyphs(self):
        data = "a⣿█b".encode("utf-8")
        self.assert_same_at_every_split(data)
        self.assertEqual(render(data).text().split("\n")[0], "a⣿█b")

    def test_escape_sequence_split_midway(self):
        data = b"\x1b[3;5Hhi\x1b[1;1H\x1b[31mred\x1b[0m"
        self.assert_same_at_every_split(data)
        text = render(data).text().split("\n")
        self.assertEqual(text[0], "red")
        self.assertEqual(text[2], "    hi")

    def test_osc_split_midway(self):
        data = b"x\x1b]0;title\x07y"
        self.assert_same_at_every_split(data)
        self.assertEqual(render(data).text().split("\n")[0], "xy")


class TextTest(unittest.TestCase):
    def test_words_separated_by_cursor_moves(self):
        screen = Screen(40, 120)
        screen.feed(b"\x1b[36;38HUnsaved\x1b[36;46Hchanges:")
        self.assertEqual(cell(screen, 35, 44), " ")
        self.assertIn(SHOWN, screen.text())

    def test_overwritten_text_stops_matching(self):
        screen = render(b"\x1b[1;1HUnsaved changes:\x1b[1;1HXXXXXXX")
        self.assertNotIn("Unsaved", screen.text())
        self.assertIn("XXXXXXX changes:", screen.text())

    def test_erase_to_end_of_line(self):
        screen = render(b"hello world\x1b[1;6H\x1b[K")
        self.assertEqual(screen.text().split("\n")[0], "hello")

    def test_erase_display(self):
        screen = render(b"one\r\ntwo\x1b[2J")
        self.assertEqual(screen.text().strip(), "")

    def test_erase_below(self):
        screen = render(b"one\r\ntwo\r\nthree\x1b[2;2H\x1b[J")
        self.assertEqual(screen.text().split("\n")[:3], ["one", "t", ""])

    def test_entering_alternate_screen_clears_grid(self):
        screen = render(b"before" + ALT_ON + b"after")
        self.assertEqual(screen.text().split("\n")[0], "after")

    def test_leaving_alternate_screen_keeps_last_frame(self):
        screen = render(ALT_ON + b"frame\x1b[?1049l")
        self.assertIn("frame", screen.text())

    def test_sgr_leaves_no_junk(self):
        screen = render(b"\x1b[1;38;5;196mhot\x1b[0m \x1b[48;2;1;2;3mcold\x1b[m")
        self.assertEqual(screen.text().split("\n")[0], "hot cold")

    def test_private_modes_do_not_move_the_cursor(self):
        screen = render(b"\x1b[?25l\x1b[?2004hab\x1b[?25h")
        self.assertEqual(screen.text().split("\n")[0], "ab")


class CursorTest(unittest.TestCase):
    def test_relative_moves(self):
        screen = render(b"\x1b[3;5H")
        self.assertEqual((screen.row, screen.col), (2, 4))
        screen.feed(b"\x1b[A")
        self.assertEqual((screen.row, screen.col), (1, 4))
        screen.feed(b"\x1b[2B")
        self.assertEqual((screen.row, screen.col), (3, 4))
        screen.feed(b"\x1b[3C")
        self.assertEqual((screen.row, screen.col), (3, 7))
        screen.feed(b"\x1b[2D")
        self.assertEqual((screen.row, screen.col), (3, 5))
        screen.feed(b"\x1b[10G")
        self.assertEqual((screen.row, screen.col), (3, 9))

    def test_moves_clamp_to_the_grid(self):
        screen = render(b"\x1b[99;99H")
        self.assertEqual((screen.row, screen.col), (4, 19))
        screen.feed(b"\x1b[99A\x1b[99D")
        self.assertEqual((screen.row, screen.col), (0, 0))

    def test_autowrap_at_the_last_column(self):
        screen = render(b"abcd", rows=3, cols=3)
        self.assertEqual(screen.text().split("\n")[:2], ["abc", "d"])
        self.assertEqual((screen.row, screen.col), (1, 1))

    def test_no_wrap_until_the_next_character(self):
        screen = render(b"abc", rows=3, cols=3)
        self.assertEqual(screen.row, 0)
        self.assertEqual(screen.text().split("\n")[0], "abc")

    def test_scrolls_at_the_bottom(self):
        screen = render(b"a\r\nb\r\nc", rows=2, cols=3)
        self.assertEqual(screen.text().split("\n"), ["b", "c"])


if __name__ == "__main__":
    unittest.main()
