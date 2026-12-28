"""Tests for the helpers the TUI smoke scripts share."""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import smoke_common  # noqa: E402
from smoke_common import sgr  # noqa: E402


class SgrTest(unittest.TestCase):
    def test_press_and_release_are_one_based(self):
        self.assertEqual(sgr(0, (0, 0)), b"\x1b[<0;1;1M")
        self.assertEqual(sgr(0, (9, 4), press=False), b"\x1b[<0;10;5m")
        self.assertEqual(sgr(2, (99, 29)), b"\x1b[<2;100;30M")

    def test_drag_adds_the_motion_bit(self):
        self.assertEqual(sgr(0, (3, 4), motion=True), b"\x1b[<32;4;5M")
        self.assertEqual(sgr(2, (3, 4), motion=True), b"\x1b[<34;4;5M")

    def test_wheel_codes(self):
        self.assertEqual(sgr(64, (1, 1)), b"\x1b[<64;2;2M")
        self.assertEqual(sgr(65, (1, 1)), b"\x1b[<65;2;2M")

    def test_modifier_bits(self):
        self.assertEqual(sgr(64, (0, 0), shift=True), b"\x1b[<68;1;1M")
        self.assertEqual(sgr(64, (0, 0), alt=True), b"\x1b[<72;1;1M")
        self.assertEqual(sgr(64, (0, 0), ctrl=True), b"\x1b[<80;1;1M", "Ctrl-wheel up")
        self.assertEqual(sgr(65, (0, 0), ctrl=True, alt=True), b"\x1b[<89;1;1M")
        self.assertEqual(sgr(0, (0, 0), alt=False), b"\x1b[<0;1;1M")

    def test_a_sequence_is_a_whole_number_of_bytes_the_screen_ignores(self):
        screen = smoke_common.Screen(3, 10)
        screen.feed(b"ab" + sgr(0, (1, 1)) + b"cd")
        self.assertEqual(screen.text().split("\n")[0], "abcd")


class ConfigureTest(unittest.TestCase):
    def test_configure_sets_the_binary_and_arguments(self):
        old = (smoke_common.BIN, smoke_common.APP_ARGS)
        cwd = os.getcwd()
        try:
            smoke_common.configure("x/synth", ["--no-mouse"])
            self.assertEqual(smoke_common.BIN, "x/synth")
            self.assertEqual(smoke_common.APP_ARGS, ["--no-mouse"])
            self.assertEqual(os.getcwd(), smoke_common.ROOT, "configure runs from the root")
        finally:
            smoke_common.configure(*old)
            os.chdir(cwd)


class ResolveBinTest(unittest.TestCase):
    def test_an_explicit_binary_is_made_absolute_and_the_default_is_under_the_root(self):
        # Run from outside the repository, so a binary resolved against the
        # root instead of the current directory would fail.
        cwd = os.getcwd()
        with tempfile.TemporaryDirectory() as outside:
            os.chdir(outside)
            try:
                here = os.getcwd()
                self.assertEqual(
                    smoke_common.resolve_bin("x/synth", "d/synth"), os.path.join(here, "x/synth")
                )
                self.assertEqual(
                    smoke_common.resolve_bin(None, "d/synth"),
                    os.path.join(smoke_common.ROOT, "d/synth"),
                )
            finally:
                os.chdir(cwd)


class RawMatchTest(unittest.TestCase):
    def test_raw_and_shown_predicates(self):
        cap = smoke_common.Capture((3, 10))
        cap.add(b"hi\x1b[?1000h")
        self.assertTrue(smoke_common.raw(b"?1000h")(cap))
        self.assertFalse(smoke_common.raw(b"?1006h")(cap))
        self.assertTrue(smoke_common.shown("hi")(cap))
        self.assertTrue(cap.screen.mode_on(1000))


class StateEnvTest(unittest.TestCase):
    HOMES = ("XDG_STATE_HOME", "XDG_CONFIG_HOME")

    def test_every_call_gets_its_own_empty_directories(self):
        first = smoke_common.state_env({"A": "1"})
        second = smoke_common.state_env()
        self.assertEqual(first["A"], "1")
        homes = [env[name] for env in (first, second) for name in self.HOMES]
        self.assertEqual(len(set(homes)), 4)
        self.assertEqual([os.listdir(home) for home in homes], [[]] * 4)

    def test_a_given_directory_is_kept_and_the_other_is_still_new(self):
        for given, other in (self.HOMES, self.HOMES[::-1]):
            env = smoke_common.state_env({given: "/x"})
            self.assertEqual(env[given], "/x")
            self.assertEqual(os.listdir(env[other]), [])


if __name__ == "__main__":
    unittest.main()
