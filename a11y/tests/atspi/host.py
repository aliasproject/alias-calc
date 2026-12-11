"""Loads the screen reader library with a fixed state and logs requests.

Stands in for alias-calc: answers each tree request with one drawn key
("7"), the three undrawn buttons and an error result, and prints
"request KIND BUTTON" for each request. Usage: host.py LIBRARY
"""

import ctypes
import os
import select
import sys

lib = ctypes.CDLL(sys.argv[1])


class Str(ctypes.Structure):
    _fields_ = [("ptr", ctypes.c_char_p), ("len", ctypes.c_size_t)]


class Button(ctypes.Structure):
    _fields_ = [("name", Str), ("x", ctypes.c_float), ("y", ctypes.c_float),
                ("width", ctypes.c_float), ("height", ctypes.c_float)]


# a11y/src/lib.rs `State`, at ABI 3.
class State(ctypes.Structure):
    _fields_ = [("title", Str), ("expression", Str), ("result", Str), ("status", Str),
                ("error", ctypes.c_bool), ("buttons", ctypes.POINTER(Button)),
                ("button_count", ctypes.c_size_t), ("focus", ctypes.c_int32),
                ("width", ctypes.c_float), ("height", ctypes.c_float)]


def s(text):
    b = text.encode()
    return Str(b, len(b))


lib.alias_calc_a11y_start.restype = ctypes.c_void_p
lib.alias_calc_a11y_next.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_uint32)]
lib.alias_calc_a11y_update.argtypes = [ctypes.c_void_p, ctypes.POINTER(State)]
abi = lib.alias_calc_a11y_abi()
if abi != 3:
    sys.exit(f"library speaks ABI {abi}, this harness 3")

wake = os.eventfd(0, os.EFD_NONBLOCK)
bridge = lib.alias_calc_a11y_start(wake)
buttons = (Button * 4)(Button(s("7"), 12, 160, 68, 56),
                       *[Button(s(n), 0, 0, 0, 0) for n in ("Power", "Copy", "Paste")])
state = State(s("Calculator"), s("1 ÷ 0"), s("Error"), s(""), True,
              buttons, len(buttons), -1, 320, 480)
print("ready", flush=True)
while True:
    select.select([wake], [], [])
    os.eventfd_read(wake)
    while True:
        button = ctypes.c_uint32()
        kind = lib.alias_calc_a11y_next(bridge, ctypes.byref(button))
        if kind == 0:
            break
        print("request", kind, button.value, flush=True)
        lib.alias_calc_a11y_update(bridge, ctypes.byref(state))
