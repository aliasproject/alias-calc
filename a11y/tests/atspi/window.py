"""Uses the real window through AT-SPI, by role and name only.

Finds the "Calculator" window, writes its accessibility tree as JSON (to
the path in argv[1], if any), checks the tree's shape, presses
1 Plus 2 Equals and reads 3 from the result, then 1 Divided by 0 Equals
and reads an error. Exits non-zero on a failed check.
"""

import json
import sys
import time
import warnings

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

# Older libatspi (Ubuntu 24.04) calls it PUSH_BUTTON; newer ones add BUTTON.
BUTTON = getattr(Atspi.Role, "BUTTON", Atspi.Role.PUSH_BUTTON)
# get_action_name is deprecated, but its replacement isn't in every libatspi.
warnings.simplefilter("ignore", DeprecationWarning)

TIMEOUT = 10.0


def fail(why):
    sys.exit(f"FAIL: {why}")


def wait_for(what, check):
    deadline = time.monotonic() + TIMEOUT
    while True:
        found = check()
        if found:
            return found
        if time.monotonic() > deadline:
            fail(f"timed out waiting for {what}")
        time.sleep(0.05)


def find_window():
    desktop = Atspi.get_desktop(0)
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        for j in range(app.get_child_count() if app else 0):
            window = app.get_child_at_index(j)
            if window and window.get_name() == "Calculator":
                return window
    return None


def states(node):
    found = node.get_state_set()
    return sorted(
        s.value_nick for s in Atspi.StateType.__enum_values__.values()
        if s != Atspi.StateType.LAST_DEFINED and found.contains(s)
    )


def dump(node):
    action = node.get_action_iface()
    return {
        "role": node.get_role_name(),
        "name": node.get_name(),
        "description": node.get_description(),
        "states": states(node),
        "actions": [action.get_action_name(i) for i in range(action.get_n_actions())]
        if action else [],
        "children": [dump(node.get_child_at_index(i)) for i in range(node.get_child_count())],
    }


def write_tree(node):
    if len(sys.argv) > 1 and sys.argv[1]:
        with open(sys.argv[1], "w", encoding="utf-8") as out:
            json.dump(dump(node), out, indent=2, ensure_ascii=False)


def write_desktop():
    """On a failure before the keypad: whatever is on the bus, to look at."""
    desktop = Atspi.get_desktop(0)
    write_tree(desktop)


try:
    window = wait_for("the Calculator window on the accessibility bus", find_window)
except SystemExit:
    write_desktop()
    raise
try:
    nodes = wait_for(
        "the keypad",
        lambda: (lambda n: n if sum(c.get_role() == BUTTON for c in n) >= 20 else None)(
            [window.get_child_at_index(i) for i in range(window.get_child_count())]
        ),
    )
finally:
    # Written even when the keypad never appears, when it's most needed.
    write_tree(window)

buttons = [n for n in nodes if n.get_role() == BUTTON]
labels = [n for n in nodes if n.get_role() == Atspi.Role.LABEL]
names = [b.get_name() for b in buttons]
# weston draws no window frames, so the app draws its own title bar, whose
# buttons follow the keypad's (src/titlebar.rs).
BAR = ["Minimise", "Maximise", "Close"]
if len(buttons) != 26 or names[23:] != BAR:
    fail(f"{len(buttons)} buttons, not 26 (20 keys, Power, Copy, Paste, then {BAR}): {names}")
if len(labels) != 3:
    fail(f"{len(labels)} labels, not 3 (expression, result, status)")
if not all(names) or len(set(names)) != len(names):
    fail(f"button names are empty or repeat: {names}")
focusable = [b for b in buttons if b.get_state_set().contains(Atspi.StateType.FOCUSABLE)]
if len(focusable) != 23:
    fail(f"{len(focusable)} focusable buttons, not the keypad's 20 and the title bar's 3")
print(f"ok: {len(buttons)} named buttons, {len(focusable)} focusable, {len(labels)} labels")

by_name = dict(zip(names, buttons))
result = labels[1]


def press(*keys):
    for key in keys:
        if key not in by_name:
            fail(f"no button named {key!r}")
        if not by_name[key].get_action_iface().do_action(0):
            fail(f"pressing {key!r} failed")


press("1", "Plus", "2", "Equals")
wait_for("the result 3", lambda: result.get_name() == "3")
print("ok: 1 Plus 2 Equals reads 3")

# Power has no key on the keypad: only the tree (and ^ on the keyboard).
# Copy and Paste need a compositor input serial and a clipboard, which a
# headless weston with no seat doesn't give, so they're pressed only by
# the library check.
press("2", "Power", "3", "Equals")
wait_for("the result 8", lambda: result.get_name() == "8")
print("ok: 2 Power 3 Equals reads 8")

press("1", "Divided by", "0", "Equals")
wait_for("an error", lambda: result.get_name() == "Error" and result.get_description() == "Error")
print("ok: 1 Divided by 0 Equals reads Error, with the description Error")
