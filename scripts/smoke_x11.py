"""A window of another program on an X display, for smoke-gui.py: find it, read
its title, and send it keys, the mouse and a close request through the X server,
as a person would (standard library and libX11, libXtst only)."""

import ctypes
import ctypes.util
import time

SHIFT = "Shift_L"
# Characters whose X key name is not the character itself.
KEYSYMS = {
    ":": "colon", " ": "space", "/": "slash", ".": "period", "-": "minus",
    "_": "underscore", "!": "exclam", "\n": "Return", "?": "question",
}
CLIENT_MESSAGE = 33


class _ClientMessage(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("window", ctypes.c_ulong),
        ("message_type", ctypes.c_ulong),
        ("format", ctypes.c_int),
        ("data", ctypes.c_long * 5),
        ("pad", ctypes.c_long * 24),  # an XEvent is 24 longs
    ]


def _load(name, fallback):
    return ctypes.CDLL(ctypes.util.find_library(name) or fallback)


class Display:
    """A connection to the display `name`, for example `:99`."""

    def __init__(self, name):
        x = self.x = _load("X11", "libX11.so.6")
        self.test = _load("Xtst", "libXtst.so.6")
        window, pointer = ctypes.c_ulong, ctypes.c_void_p
        x.XOpenDisplay.restype = pointer
        x.XDefaultRootWindow.argtypes = [pointer]
        x.XDefaultRootWindow.restype = window
        x.XStringToKeysym.restype = window
        x.XInternAtom.argtypes = [pointer, ctypes.c_char_p, ctypes.c_int]
        x.XInternAtom.restype = window
        x.XGetImage.restype = pointer
        x.XGetPixel.restype = window
        self.dpy = pointer(x.XOpenDisplay(name.encode()))
        if not self.dpy:
            raise RuntimeError(f"no X display {name}")
        # A window may close while it is looked at.
        handler = ctypes.CFUNCTYPE(ctypes.c_int, pointer, pointer)
        self._ignore = handler(lambda _display, _event: 0)
        x.XSetErrorHandler(self._ignore)
        self.root = x.XDefaultRootWindow(self.dpy)

    def close(self):
        self.x.XCloseDisplay(self.dpy)

    def _children(self, window):
        ids = ctypes.POINTER(ctypes.c_ulong)()
        count = ctypes.c_uint()
        root, parent = ctypes.c_ulong(), ctypes.c_ulong()
        found = self.x.XQueryTree(
            self.dpy, ctypes.c_ulong(window), ctypes.byref(root), ctypes.byref(parent),
            ctypes.byref(ids), ctypes.byref(count),
        )
        if not found or not ids:
            return []
        children = [ids[i] for i in range(count.value)]
        self.x.XFree(ids)
        return children

    def title(self, window):
        """The window's name, or an empty string."""
        name = ctypes.c_char_p()
        if not self.x.XFetchName(self.dpy, ctypes.c_ulong(window), ctypes.byref(name)):
            return ""
        return (name.value or b"").decode(errors="replace")

    def find(self, wanted):
        """The first window with `wanted` in its title, or None."""
        waiting = [self.root]
        while waiting:
            window = waiting.pop()
            if wanted in self.title(window):
                return window
            waiting.extend(self._children(window))
        return None

    def pixel(self, x, y):
        """The red, green and blue on the display at `x`, `y`."""
        all_planes, z_pixmap = ctypes.c_ulong(-1), 2
        image = self.x.XGetImage(
            self.dpy, ctypes.c_ulong(self.root), x, y, 1, 1, all_planes, z_pixmap
        )
        if not image:
            raise RuntimeError(f"no picture at {x}, {y}")
        image = ctypes.c_void_p(image)
        value = self.x.XGetPixel(image, 0, 0)
        self.x.XDestroyImage(image)
        return (value >> 16 & 255, value >> 8 & 255, value & 255)

    def focus(self, window):
        """Gives the keyboard to `window`: there is no window manager."""
        self.x.XSetInputFocus(self.dpy, ctypes.c_ulong(window), 1, 0)
        self.x.XSync(self.dpy, 0)

    def _key(self, name, down):
        keysym = ctypes.c_ulong(self.x.XStringToKeysym(name.encode()))
        code = self.x.XKeysymToKeycode(self.dpy, keysym)
        if not code:
            raise ValueError(f"no key for {name!r}")
        self.test.XTestFakeKeyEvent(self.dpy, code, down, 0)

    def type(self, text):
        for char in text:
            shifted = char.isupper() or char in ":_!?"
            name = KEYSYMS.get(char, char)
            if shifted:
                self._key(SHIFT, 1)
            self._key(name, 1)
            self._key(name, 0)
            if shifted:
                self._key(SHIFT, 0)
            self.x.XFlush(self.dpy)
            time.sleep(0.02)

    def _move(self, x, y):
        self.test.XTestFakeMotionEvent(self.dpy, -1, int(x), int(y), 0)
        self.x.XFlush(self.dpy)
        time.sleep(0.05)

    def drag(self, start, end):
        """The left button from `start` to `end`, in pixels of the display."""
        self._move(*start)
        self.test.XTestFakeButtonEvent(self.dpy, 1, 1, 0)
        middle = [(a + b) / 2 for a, b in zip(start, end)]
        self._move(*middle)
        self._move(*end)
        self.test.XTestFakeButtonEvent(self.dpy, 1, 0, 0)
        self.x.XFlush(self.dpy)

    def request_close(self, window):
        """What the close button of a window manager sends."""
        event = _ClientMessage(type=CLIENT_MESSAGE, window=window, format=32)
        event.message_type = self.x.XInternAtom(self.dpy, b"WM_PROTOCOLS", 0)
        event.data[0] = self.x.XInternAtom(self.dpy, b"WM_DELETE_WINDOW", 0)
        self.x.XSendEvent(self.dpy, ctypes.c_ulong(window), 0, 0, ctypes.byref(event))
        self.x.XFlush(self.dpy)
