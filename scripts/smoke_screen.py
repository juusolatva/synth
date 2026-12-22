"""A minimal terminal screen model for the TUI smoke test (standard library only).

Text checks look at the rendered screen instead of the raw pty bytes, because
ratatui redraws only changed cells and moves the cursor over unchanged ones.
Tests: scripts/test_smoke_screen.py."""
import codecs
import re
import unicodedata

ALT_MODES = (47, 1047, 1049)
CSI_RE = re.compile(r"\x1b\[([0-?]*)[ -/]*([@-~])")
CSI_PARTIAL_RE = re.compile(r"\x1b\[[0-?]*[ -/]*\Z")
OSC_RE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
CHARSET_INTRODUCERS = "()*+#"  # ESC ( B and friends take one more byte


def enters_alt_screen(params, nums):
    """True for a private mode set that switches to the alternate screen."""
    return params.startswith("?") and any(n in ALT_MODES for n in nums)


def is_printable(ch):
    """True for a character that takes a cell (not a control or combining mark)."""
    return ch >= " " and ch != "\x7f" and not unicodedata.combining(ch)


class Screen:
    """A minimal terminal screen model: a rows x cols grid fed with pty output.

    Handles cursor movement, erase, the alternate-screen modes and UTF-8 text;
    ignores colours and other sequences. Every character is one cell wide.
    Leaving the alternate screen keeps the last frame, so text drawn before the
    app quit can still be checked."""

    def __init__(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.pending = ""
        self.private_modes = set()  # DEC private modes (CSI ? n h) currently set
        self.clear()
        self.csi_handlers = {
            "H": self._cup, "f": self._cup,
            "A": self._cuu, "B": self._cud, "e": self._cud,
            "C": self._cuf, "a": self._cuf, "D": self._cub,
            "G": self._cha, "`": self._cha, "d": self._vpa,
            "J": self._erase_display, "K": self._erase_line,
        }

    def clear(self):
        self.grid = [[" "] * self.cols for _ in range(self.rows)]
        self.row = self.col = 0

    def feed(self, data):
        self.pending = self._consume(self.pending + self.decoder.decode(data))

    def mode_on(self, number):
        """True while the DEC private mode `number` (for example 1006) is set."""
        return number in self.private_modes

    def text(self):
        return "\n".join("".join(row).rstrip() for row in self.grid)

    def dump(self):
        """The non-blank rows with their numbers, for failure messages."""
        rows = [f"{n:3}| {line}" for n, line in enumerate(self.text().split("\n")) if line]
        return "\n".join(rows) if rows else "(screen is blank)"

    def _consume(self, s):
        i = 0
        while i < len(s):
            if s[i] != "\x1b":
                self._put(s[i])
                i += 1
                continue
            end = self._escape(s, i)
            if end is None:  # incomplete: wait for the next chunk
                break
            i = end
        return s[i:]

    def _escape(self, s, i):
        """Handles the escape sequence at s[i]; returns the index after it, or None if incomplete."""
        if i + 1 >= len(s):
            return None
        kind = s[i + 1]
        if kind == "[":
            return self._escape_csi(s, i)
        if kind == "]":
            m = OSC_RE.match(s, i)
            return m.end() if m else None
        if kind in CHARSET_INTRODUCERS:
            return i + 3 if i + 2 < len(s) else None
        return i + 2

    def _escape_csi(self, s, i):
        m = CSI_RE.match(s, i)
        if m:
            self._csi(m.group(1), m.group(2))
            return m.end()
        return None if CSI_PARTIAL_RE.match(s, i) else i + 2

    def _csi(self, params, final):
        private = params[:1] in ("?", "<", ">", "=")
        nums = [int(p) if p.isdigit() else 0 for p in params.lstrip("?<>=").split(";")]
        if final in "hl":
            self._set_mode(params, nums, final == "h")
            return
        handler = None if private else self.csi_handlers.get(final)
        if handler:
            handler(nums)

    def _set_mode(self, params, nums, on):
        if params.startswith("?") and on:
            self.private_modes.update(nums)
        elif params.startswith("?"):
            self.private_modes.difference_update(nums)
        if on and enters_alt_screen(params, nums):
            self.clear()  # entering the alternate screen: a blank grid

    def _put(self, ch):
        if ch == "\r":
            self.col = 0
        elif ch == "\n":
            self._linefeed()
        elif ch == "\b":
            self.col = max(0, self.col - 1)
        elif ch == "\t":
            self.col = min(self.cols - 1, (self.col // 8 + 1) * 8)
        elif is_printable(ch):
            self._write(ch)

    def _write(self, ch):
        if self.col >= self.cols:  # autowrap
            self.col = 0
            self._linefeed()
        self.grid[self.row][self.col] = ch
        self.col += 1

    def _linefeed(self):
        if self.row + 1 >= self.rows:
            self.grid.pop(0)
            self.grid.append([" "] * self.cols)
        else:
            self.row += 1

    def _move(self, row, col):
        self.row = min(max(row, 0), self.rows - 1)
        self.col = min(max(col, 0), self.cols - 1)

    def _cup(self, nums):
        row = nums[0] or 1
        col = nums[1] if len(nums) > 1 and nums[1] else 1
        self._move(row - 1, col - 1)

    def _cuu(self, nums):
        self._move(self.row - (nums[0] or 1), self.col)

    def _cud(self, nums):
        self._move(self.row + (nums[0] or 1), self.col)

    def _cuf(self, nums):
        self._move(self.row, self.col + (nums[0] or 1))

    def _cub(self, nums):
        self._move(self.row, self.col - (nums[0] or 1))

    def _cha(self, nums):
        self._move(self.row, (nums[0] or 1) - 1)

    def _vpa(self, nums):
        self._move((nums[0] or 1) - 1, self.col)

    def _erase_display(self, nums):
        mode = nums[0]
        if mode in (2, 3):
            self.grid = [[" "] * self.cols for _ in range(self.rows)]
            return
        first, last = (self.row + 1, self.rows) if mode == 0 else (0, self.row)
        for r in range(first, last):
            self.grid[r] = [" "] * self.cols
        self._erase_line([mode])

    def _erase_line(self, nums):
        mode = nums[0]
        start, end = {0: (self.col, self.cols), 1: (0, self.col + 1)}.get(mode, (0, self.cols))
        row = self.grid[self.row]
        row[start:end] = [" "] * (min(end, self.cols) - start)
