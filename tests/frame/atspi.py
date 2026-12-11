"""Drives the app's title bar through AT-SPI inside tests/frame/run's
container (its own XDG_RUNTIME_DIR and session bus, so its own
accessibility bus), the way a screen reader user would: by role and name.

  atspi.py --enable   turn accessibility on in this session
  atspi.py bar        expect the bar's buttons: focus Close, press Maximise
                      (it becomes Restore), press Restore, then Close
  atspi.py none       expect no bar buttons (the compositor draws the frame)

Prints what it finds and exits 1 on the first miss."""

import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

BAR = ["Minimise", "Maximise", "Close"]
KEYS = 23  # the keypad's 20 and Power, Copy, Paste (src/a11y.rs)


def fail(message):
    print(f"FAIL: {message}")
    sys.exit(1)


def enable():
    """Turns accessibility on in this container's session (org.a11y.Status
    IsEnabled, as a screen reader would), so apps register with AT-SPI."""
    from gi.repository import Gio, GLib

    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    bus.call_sync(
        "org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Set",
        GLib.Variant("(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", True))),
        None, Gio.DBusCallFlags.NONE, 5000, None,
    )


def find_app(seconds=10):
    """The app whose window is "Calculator", as a11y/tests/atspi/window.py
    finds it."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        desktop = Atspi.get_desktop(0)
        for i in range(desktop.get_child_count()):
            child = desktop.get_child_at_index(i)
            for j in range(child.get_child_count() if child else 0):
                window = child.get_child_at_index(j)
                if window is not None and window.get_name() == "Calculator":
                    return child
        time.sleep(0.2)
    return None


def buttons(app):
    """Every push button under the app, by name, in tree order."""
    found = []

    def walk(node, depth=0):
        if node is None or depth > 30:
            return
        if node.get_role_name() in ("push button", "button"):
            found.append((node.get_name() or "", node))
        for i in range(node.get_child_count()):
            walk(node.get_child_at_index(i), depth + 1)

    walk(app)
    return found


def wait_for(app, name, seconds=5):
    """The button called `name`, once the tree has it."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        for found, node in buttons(app):
            if found == name:
                return node
        time.sleep(0.1)
    fail(f"no button {name!r} after {seconds} s")


def press(node):
    action = node.get_action_iface()
    if action is None or not action.do_action(0):
        fail(f"{node.get_name()!r} can't be pressed")


def main():
    if sys.argv[1:] == ["--enable"]:
        enable()
        return
    expect = sys.argv[1]
    app = find_app()
    if app is None:
        fail("the app isn't in the tree")
    names = [n for n, _ in buttons(app)]
    bar = [n for n in names if n in BAR or n == "Restore"]
    print(f"atspi: {len(names)} buttons; bar: {bar or 'none'}")
    if expect == "none":
        if bar or len(names) != KEYS:
            fail(f"expected {KEYS} buttons and no bar, got {names}")
        return
    if bar != BAR or len(names) != KEYS + len(BAR):
        fail(f"expected the keypad then {BAR}, got {names}")
    # After the keypad, in Tab order.
    if names[KEYS:] != BAR:
        fail(f"bar buttons out of order: {names}")

    close = wait_for(app, "Close")
    rect = close.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    print(f"atspi: Close at {rect.x},{rect.y} {rect.width}x{rect.height}")
    if rect.width < 44 or rect.height < 44:
        fail("Close is smaller than 44 px")
    if not close.get_state_set().contains(Atspi.StateType.FOCUSABLE):
        fail("Close isn't focusable")
    # A headless compositor gives the window no keyboard focus, so AccessKit
    # never reports FOCUSED; tests/frame/inside checks the app's trace
    # instead.
    if not close.get_component_iface().grab_focus():
        fail("Close can't take focus")
    print("atspi: focus moved to Close")

    press(wait_for(app, "Maximise"))
    wait_for(app, "Restore")
    print("atspi: Maximise pressed; it's Restore now")
    press(wait_for(app, "Restore"))
    wait_for(app, "Maximise")
    print("atspi: Restore pressed; it's Maximise again")
    press(wait_for(app, "Close"))
    print("atspi: Close pressed")


main()
