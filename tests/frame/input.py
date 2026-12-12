"""Drives the app's title bar under headless mutter (GNOME's compositor)
with a real pointer and keyboard, inside tests/frame/run's container: never
the live desktop. Input goes through mutter's own remote desktop interface
(org.gnome.Mutter.RemoteDesktop on the container's session bus), so the
compositor sees it as a person's mouse and keys: it gives the window focus,
runs the move and resize, and sends the app ordinary pointer and key
events. What happened is read back from the app's trace (ALIAS_CALC_TRACE)
and, for the keyboard, from what Orca says.

  input.py mouse LOG        LOG: the trace of an app just started
  input.py minimise LOG
  input.py keys LOG ORCA    ORCA: Orca's debug log, Orca already running

mouse: finds the window, drags the title to move it, then on each edge
and corner checks the cursor and drags to resize it; holds Minimise and
drags off it (nothing happens), right-clicks the title for the window
menu, and hovers and clicks Maximise, Restore and Close.

minimise: hovers and clicks Minimise, in a window of its own.

keys: Tab shows focus, Shift+Tab goes from the first key to Close, Left
and Right step along the bar, Space maximises, Enter restores, Tab goes
past Close back to the first key, Tab past the last key (=) goes to
Minimise, and Enter on Minimise minimises. Orca
must have said each button's name as focus reached it.

The trace lines it waits for (pointer, hover, held, cursor, move,
resize, window menu, keyboard focus, title bar button) are written in
src/window.rs: rewording one there fails this test, on purpose.

Prints each step and exits 1 on the first miss."""

import re
import sys
import time

from gi.repository import Gio, GLib

SCREEN = (1280, 800)  # tests/frame/inside's --virtual-monitor
BAR = 44  # the bar's height and each button's side (src/titlebar.rs)
EDGE = 6  # RESIZE_EDGE
# evdev key codes (linux/input-event-codes.h)
TAB, SHIFT, LEFT, RIGHT, SPACE, ENTER = 15, 42, 105, 106, 57, 28
BTN_LEFT, BTN_RIGHT = 0x110, 0x111


TRACE = None  # the trace being read, to show its end on a miss


def fail(message):
    print(f"FAIL: {message}")
    if TRACE is not None:
        print("the trace's last lines:")
        for line in [l for l in TRACE.lines() if "woke" not in l][-12:]:
            print(f"  {line}")
    sys.exit(1)


class Trace:
    """The app's trace, read as it grows. Each wait looks only at lines
    after the last match, so a step can't pass on an earlier line."""

    def __init__(self, path):
        global TRACE
        self.path = path
        self.read = 0
        TRACE = self

    def lines(self):
        with open(self.path, errors="replace") as f:
            return f.read().splitlines()

    def wait(self, pattern, seconds=3, what=None):
        """The first new line matching `pattern` (a regex), as a match."""
        deadline = time.monotonic() + seconds
        while True:
            lines = self.lines()
            for i in range(self.read, len(lines)):
                found = re.search(pattern, lines[i])
                if found:
                    self.read = i + 1
                    return found
            if time.monotonic() > deadline:
                fail(f"no {what or pattern!r} in the trace after {seconds} s")
            time.sleep(0.05)

    def size(self, seconds=3):
        """The size of the next frame committed: (width, height)."""
        found = self.wait(r"frame committed \((\d+)x(\d+) px\)", seconds, "frame")
        return int(found[1]), int(found[2])

    def settle(self, seconds=0.3):
        """Skips what's come so far, after a pause for it to come."""
        time.sleep(seconds)
        self.read = len(self.lines())


class Mutter:
    """A remote desktop session: mutter's virtual pointer and keyboard."""

    def __init__(self):
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        rd = "/org/gnome/Mutter/RemoteDesktop"
        self.session = self.call(rd, "org.gnome.Mutter.RemoteDesktop", "CreateSession")[0]
        self.call(self.session, self.SESSION, "Start")
        self.at = (0, 0)
        self.corner()

    SESSION = "org.gnome.Mutter.RemoteDesktop.Session"

    def call(self, path, iface, method, sig=None, args=None):
        return self.bus.call_sync(
            "org.gnome.Mutter.RemoteDesktop", path, iface, method,
            GLib.Variant(sig, args) if sig else None,
            None, Gio.DBusCallFlags.NONE, 5000, None,
        ).unpack()

    def notify(self, method, sig, *args):
        self.call(self.session, self.SESSION, method, sig, args)

    def corner(self):
        """To the screen's top left: relative motion stops at its edge.
        (Absolute motion needs a screen cast stream, and so PipeWire.)"""
        self.notify("NotifyPointerMotionRelative", "(dd)", -10000.0, -10000.0)
        self.at = (0, 0)
        time.sleep(0.1)

    def to(self, x, y):
        """To (x, y) on the screen: from the corner, so no error from an
        earlier move carries over."""
        self.corner()
        self.drag(x, y, steps=1)

    def drag(self, x, y, steps=10):
        """To (x, y) from where it is, in `steps` small moves, as a hand
        would with a button held."""
        x0, y0 = self.at
        for i in range(1, steps + 1):
            nx, ny = x0 + (x - x0) * i / steps, y0 + (y - y0) * i / steps
            px, py = self.at
            self.notify("NotifyPointerMotionRelative", "(dd)", float(nx - px), float(ny - py))
            self.at = (nx, ny)
            time.sleep(0.02)
        time.sleep(0.15)

    def button(self, code, down):
        self.notify("NotifyPointerButton", "(ib)", code, down)
        time.sleep(0.1)

    def click(self, code=BTN_LEFT):
        self.button(code, True)
        self.button(code, False)

    def keys(self, *codes):
        """Presses `codes` together, then lets them go in reverse."""
        for c in codes:
            self.notify("NotifyKeyboardKeycode", "(ub)", c, True)
            time.sleep(0.03)
        for c in reversed(codes):
            self.notify("NotifyKeyboardKeycode", "(ub)", c, False)
            time.sleep(0.03)
        # As a person types: Shift let go well before the next key, so it
        # can't count as held for it.
        time.sleep(0.15)


def where(m, trace, x, y):
    """The window's origin on the screen: the pointer goes to (x, y), which
    must be on the window, and the app says where that is in it. The last
    such line counts: the move goes by the screen's corner."""
    trace.settle(0.1)
    m.to(x, y)
    pattern = re.compile(r"pointer (?:entered )?at (-?\d+),(-?\d+)$")
    deadline = time.monotonic() + 3
    while True:
        found = [p for l in trace.lines()[trace.read:] if (p := pattern.search(l))]
        if found:
            time.sleep(0.1)
            found = [p for l in trace.lines()[trace.read:] if (p := pattern.search(l))]
            trace.settle(0)
            return x - int(found[-1][1]), y - int(found[-1][2])
        if time.monotonic() > deadline:
            fail(f"the pointer at {x},{y} isn't on the window")
        time.sleep(0.05)


def mouse(trace):
    m = Mutter()
    trace.wait("frame committed", what="the first frame")
    trace.settle()

    # Where the window is: the screen's centre, less where the pointer
    # landed in it. mutter centres a new window, so the centre is on it.
    cx, cy = SCREEN[0] // 2, SCREEN[1] // 2
    m.to(cx, cy)
    found = trace.wait(r"pointer entered at (\d+),(\d+)", what="the pointer entering")
    ox, oy = cx - int(found[1]), cy - int(found[2])
    w, h = 320, 320 + 160 + BAR  # tests/frame/inside checks 320x524 first
    print(f"mouse: window at {ox},{oy}")

    # Over the title, the default cursor.
    m.to(ox + 60, oy + BAR // 2)
    trace.wait("cursor: Default$")
    # Dragging the title moves the window.
    m.to(ox + 60, oy + BAR // 2)
    m.button(BTN_LEFT, True)
    trace.wait("move started")
    dx, dy = 100, 60
    m.drag(ox + 60 + dx, oy + BAR // 2 + dy)
    m.button(BTN_LEFT, False)
    ox, oy = ox + dx, oy + dy
    # Out, then back in: where it enters says where the window is now.
    # (The pointer re-enters as the move ends: skip that.)
    trace.settle()
    m.to(1, SCREEN[1] - 1)
    m.to(ox + 50, oy + 300)
    found = trace.wait(r"pointer entered at (\d+),(\d+)", what="the pointer entering")
    if abs(int(found[1]) - 50) > 1 or abs(int(found[2]) - 300) > 1:
        fail(f"after a {dx},{dy} drag the window isn't where it should be: entered at {found[1]},{found[2]}, not 50,300")
    print(f"mouse: dragging the title moved the window by {dx},{dy}")

    # Each edge and corner: its cursor, then a drag 20 px outward resizes
    # the window that way. Not the top right corner: Close keeps it.
    for edge, cursor, (ex, ey), (gx, gy) in [
        ("Right", "EResize", (1, 0.5), (1, 0)),
        ("Bottom", "SResize", (0.5, 1), (0, 1)),
        ("Left", "WResize", (0, 0.5), (-1, 0)),
        ("Top", "NResize", (0.5, 0), (0, -1)),
        ("BottomRight", "SeResize", (1, 1), (1, 1)),
        ("BottomLeft", "SwResize", (0, 1), (-1, 1)),
        ("TopLeft", "NwResize", (0, 0), (-1, -1)),
    ]:
        # 2 px inside the edge, well within its 6.
        x = ox + (2 if ex == 0 else w - 2 if ex == 1 else w // 2 - 40)
        y = oy + (2 if ey == 0 else h - 2 if ey == 1 else h // 2)
        m.to(x, y)
        trace.wait(f"cursor: {cursor}$", what=f"the {edge} cursor")
        trace.settle()
        m.button(BTN_LEFT, True)
        trace.wait(f"resize started: {edge}$")
        m.drag(x + 20 * gx, y + 20 * gy)
        m.button(BTN_LEFT, False)
        want = (w + 20 * abs(gx), h + 20 * abs(gy))
        deadline = time.monotonic() + 3
        while (size := trace.size()) != want:
            if time.monotonic() > deadline:
                fail(f"after a 20 px {edge} drag the window is {size}, not {want}")
        w, h = want
        # The left and top edges move the window's origin with them.
        ox, oy = ox + min(gx, 0) * 20, oy + min(gy, 0) * 20
        trace.settle()
        print(f"mouse: {edge}: the {cursor} cursor, and a drag resized it to {w}x{h}")
    # Where it is now, checked as after the move.
    m.to(1, SCREEN[1] - 1)
    m.to(ox + 50, oy + 300)
    found = trace.wait(r"pointer entered at (\d+),(\d+)", what="the pointer entering")
    if abs(int(found[1]) - 50) > 1 or abs(int(found[2]) - 300) > 1:
        fail(f"after the resizes the window isn't at {ox},{oy}: entered at {found[1]},{found[2]}, not 50,300")

    # A press on Minimise that's dragged off before the release does
    # nothing, as on a key. The hover and hold say the press landed on it.
    m.to(ox + w - 2 * BAR - BAR // 2, oy + BAR // 2)
    trace.wait("hover: Some\\(Minimise\\)$", what="hover on Minimise")
    trace.settle()
    m.button(BTN_LEFT, True)
    trace.wait("held: Minimise$")
    m.drag(ox + 60, oy + BAR // 2)
    m.button(BTN_LEFT, False)
    time.sleep(0.5)
    pressed = [l for l in trace.lines()[trace.read:] if "title bar button" in l or "move started" in l]
    if pressed:
        fail(f"a press dragged off Minimise still did something: {pressed}")
    trace.settle()
    print("mouse: Minimise held, then dragged off: nothing happens")

    # A right click on the title asks for the window menu. (Bare mutter has
    # no menu to show: GNOME Shell draws it.)
    m.to(ox + 60, oy + BAR // 2)
    m.click(BTN_RIGHT)
    trace.wait("window menu requested")
    print("mouse: right-click on the title asked for the window menu")

    # Maximise, then Restore (the same button), then Close.
    click(m, trace, "Maximise", ox + w - BAR - BAR // 2, oy + BAR // 2)
    while (size := trace.size()) != SCREEN:
        pass
    # The size comes before the place: wait for the window to reach 0,0.
    deadline = time.monotonic() + 3
    while (at := where(m, trace, SCREEN[0] // 2, SCREEN[1] // 2)) != (0, 0):
        if time.monotonic() > deadline:
            fail(f"Maximise filled the screen's size but the window is at {at}, not 0,0")
    print(f"mouse: Maximise filled the screen ({size[0]}x{size[1]} at 0,0)")
    click(m, trace, "Maximise", SCREEN[0] - BAR - BAR // 2, BAR // 2, "Restore")
    while (size := trace.size()) != (w, h):
        pass
    deadline = time.monotonic() + 3
    while (at := where(m, trace, ox + w // 2, oy + h // 2)) != (ox, oy):
        if time.monotonic() > deadline:
            fail(f"Restore put back {w}x{h} but at {at}, not {ox},{oy}")
    print(f"mouse: Restore put it back to {w}x{h} at {ox},{oy}")
    click(m, trace, "Close", ox + w - BAR // 2, oy + BAR // 2)


def click(m, trace, button, x, y, label=None):
    """Hovers `button` at (x, y) on the screen, then presses and releases
    it there: each step must show in the trace."""
    m.to(x, y)
    trace.wait(f"hover: Some\\({button}\\)$", what=f"hover on {label or button}")
    trace.settle(0.1)
    m.button(BTN_LEFT, True)
    trace.wait(f"held: {button}$", what=f"{label or button} held")
    m.button(BTN_LEFT, False)
    trace.wait(f"title bar button: {button}$", what=f"{label or button} pressed")
    print(f"mouse: {label or button}: hovered, held, released")


def minimise(trace):
    """A click on Minimise, in a window of its own: bare mutter has no way
    back from minimised, so it's the last thing a window can do."""
    m = Mutter()
    trace.wait("frame committed", what="the first frame")
    ox, oy = where(m, trace, SCREEN[0] // 2, SCREEN[1] // 2)
    click(m, trace, "Minimise", ox + 320 - 2 * BAR - BAR // 2, oy + BAR // 2)


def keys(trace, orca_log):
    m = Mutter()
    trace.wait("screen reader bridge started", 5)
    trace.wait("frame committed", what="the first frame")
    # Until the compositor has given the window keyboard focus, keys go
    # nowhere: Tab until the first one shows focus.
    # The first Tab that arrives only shows focus where it is, on the
    # first key, so a Tab that comes late can't land anywhere else.
    trace.settle(0.2)
    seen = []
    for _ in range(10):
        m.keys(TAB)
        try_until = time.monotonic() + 0.5
        while time.monotonic() < try_until and not seen:
            seen = [l for l in trace.lines()[trace.read:] if "keyboard focus:" in l]
            time.sleep(0.05)
        if seen:
            break
    else:
        fail("Tab never reached the window")
    # A Tab sent again while the first was still on its way moves on.
    time.sleep(0.3)
    seen = [l for l in trace.lines()[trace.read:] if "keyboard focus:" in l]
    if len(seen) != 1 or not seen[0].endswith("keyboard focus: key 0,0"):
        fail(f"the Tabs didn't leave focus showing on the first key: {seen}")
    trace.settle()
    print("keys: Tab shows focus on the first key")
    said = Spoken(orca_log)

    def step(codes, want, label):
        m.keys(*codes)
        trace.wait(f"keyboard focus: {want}$")
        print(f"keys: {label}: {want}")

    step((SHIFT, TAB), "Close", "Shift+Tab from the first key")
    said.wait("Close button")
    step((LEFT,), "Maximise", "Left")
    said.wait("Maximise button")
    step((LEFT,), "Minimise", "Left")
    said.wait("Minimise button")
    step((LEFT,), "Minimise", "Left at the end stays")
    step((RIGHT,), "Maximise", "Right")
    said.wait("Maximise button")

    m.keys(SPACE)
    trace.wait("title bar button: Maximise")
    while (size := trace.size()) != SCREEN:
        pass
    print(f"keys: Space on Maximise filled the screen ({size[0]}x{size[1]})")
    said.wait("Restore")
    m.keys(ENTER)
    trace.wait("title bar button: Maximise", what="Restore pressed")
    while (size := trace.size()) != (320, 524):
        pass
    print("keys: Enter on Restore put it back to 320x524")

    step((TAB,), "Close", "Tab")
    step((TAB,), "key 0,0", "Tab past Close goes back to the first key")
    step((SHIFT, TAB), "Close", "Shift+Tab")
    step((LEFT,), "Maximise", "Left")
    step((LEFT,), "Minimise", "Left")
    step((SHIFT, TAB), "key 4,3", "Shift+Tab from Minimise goes to the last key, =")
    step((TAB,), "Minimise", "Tab past the last key goes into the bar")
    m.keys(ENTER)
    trace.wait("title bar button: Minimise")
    print("keys: Enter on Minimise minimised it")


class Spoken:
    """What Orca said, from its debug log's SPEECH OUTPUT lines, read as
    they come."""

    def __init__(self, path):
        """From what's in the log now: what Orca said before doesn't count."""
        self.path = path
        with open(path, errors="replace") as f:
            self.read = len(f.read().splitlines())

    def wait(self, name, seconds=3):
        """Waits for Orca to say exactly `name`."""
        deadline = time.monotonic() + seconds
        pattern = re.compile(r"SPEECH OUTPUT: '([^']*)'")
        while True:
            with open(self.path, errors="replace") as f:
                lines = f.read().splitlines()
            for i in range(self.read, len(lines)):
                found = pattern.search(lines[i])
                if found and found[1] == name:
                    self.read = i + 1
                    print(f"orca: said {found[1]!r}")
                    return
            if time.monotonic() > deadline:
                spoken = [p[1] for l in lines[self.read:] if (p := pattern.search(l))]
                fail(f"Orca didn't say {name!r}; it said {spoken}")
            time.sleep(0.05)


def main():
    if sys.argv[1:2] == ["mouse"] and len(sys.argv) == 3:
        mouse(Trace(sys.argv[2]))
    elif sys.argv[1:2] == ["minimise"] and len(sys.argv) == 3:
        minimise(Trace(sys.argv[2]))
    elif sys.argv[1:2] == ["keys"] and len(sys.argv) == 4:
        keys(Trace(sys.argv[2]), sys.argv[3])
    else:
        fail(__doc__)


main()
