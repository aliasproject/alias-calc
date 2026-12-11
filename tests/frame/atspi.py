"""Lists what the AT-SPI tree shows of the app inside tests/frame/run's
container (its own XDG_RUNTIME_DIR and session bus, so its own
accessibility bus): every push button's name, and whether the frame's
close, minimise and maximise buttons are among them."""

import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

FRAME = ("close", "minimise", "minimize", "maximise", "maximize")


def walk(node, depth=0, out=None):
    out = [] if out is None else out
    if node is None or depth > 30:
        return out
    out.append((node.get_role_name(), node.get_name() or ""))
    for i in range(node.get_child_count()):
        walk(node.get_child_at_index(i), depth + 1, out)
    return out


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


def main():
    if sys.argv[1:] == ["--enable"]:
        enable()
        return
    deadline = time.monotonic() + 10
    app = None
    while app is None and time.monotonic() < deadline:
        desktop = Atspi.get_desktop(0)
        # The app whose window is "Calculator", as a11y/tests/atspi/window.py
        # finds it.
        for i in range(desktop.get_child_count()):
            child = desktop.get_child_at_index(i)
            for j in range(child.get_child_count() if child else 0):
                window = child.get_child_at_index(j)
                if window is not None and window.get_name() == "Calculator":
                    app = child
        if app is None:
            time.sleep(0.2)
    if app is None:
        print("atspi: the app isn't in the tree")
        sys.exit(1)
    nodes = walk(app)
    buttons = [name for role, name in nodes if role in ("push button", "button")]
    print(f"atspi: app {app.get_name()!r}, {len(nodes)} nodes, {len(buttons)} buttons")
    frame = [b for b in buttons if b.strip().lower() in FRAME]
    print(f"atspi: frame buttons in the tree: {frame or 'none'}")
    print(f"atspi: other buttons: {', '.join(b for b in buttons if b not in frame)}")


main()
