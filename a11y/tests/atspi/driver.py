"""Drives host.py's tree through AT-SPI, as a screen reader or agent would.

Finds nodes by role and name only, checks the error result and the
undrawn buttons, and presses Power, Copy and Paste. Exits non-zero on a
failed check.
"""

import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

# Older libatspi (Ubuntu 24.04) calls it PUSH_BUTTON; newer ones add BUTTON.
BUTTON = getattr(Atspi.Role, "BUTTON", Atspi.Role.PUSH_BUTTON)


def fail(why):
    sys.exit(f"FAIL: {why}")


window = None
for _ in range(100):
    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        if app and app.get_child_count() > 0:
            window = app.get_child_at_index(0)
    if window:
        break
    time.sleep(0.05)
if not window:
    fail("no application on the accessibility bus")
if window.get_name() != "Calculator":
    fail(f"window is {window.get_name()!r}")

nodes = [window.get_child_at_index(i) for i in range(window.get_child_count())]
buttons = {n.get_name(): n for n in nodes if n.get_role() == BUTTON}
labels = [n for n in nodes if n.get_role() == Atspi.Role.LABEL]

errors = [n for n in labels if n.get_description() == "Error"]
if not errors:
    fail("no label has the description 'Error'")
if not buttons["7"].get_state_set().contains(Atspi.StateType.FOCUSABLE):
    fail("the drawn key 7 isn't focusable")
print("ok: the result's description is 'Error'")

for name in ("Power", "Copy", "Paste"):
    node = buttons.get(name)
    if node is None:
        fail(f"no button named {name}")
    if node.get_state_set().contains(Atspi.StateType.FOCUSABLE):
        fail(f"{name} isn't drawn but is focusable")
    action = node.get_action_iface()
    if not action.do_action(0):
        fail(f"pressing {name} failed")
    print(f"ok: pressed {name}")
