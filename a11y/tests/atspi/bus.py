"""Stands in for at-spi-bus-launcher on a private session bus.

Owns org.a11y.Bus: GetAddress answers $AT_SPI_BUS_ADDRESS, and
org.a11y.Status says accessibility is on, which AccessKit waits for. The
real launcher starts its own bus through systemd, which a private session
doesn't have.

IsEnabled and ScreenReaderEnabled start as $ISOLATE_A11Y_ENABLED and
$ISOLATE_SCREEN_READER (1, the default, or 0) and can be set, as Orca sets
IsEnabled and GNOME's settings set ScreenReaderEnabled; a change is
announced with PropertiesChanged, as the real launcher does. Once it owns
the name it creates the file named by $ISOLATE_BUS_READY, if set.
"""

import os

from gi.repository import Gio, GLib

XML = """<node>
<interface name="org.a11y.Bus">
  <method name="GetAddress"><arg type="s" direction="out"/></method>
</interface>
<interface name="org.a11y.Status">
  <property name="IsEnabled" type="b" access="readwrite"/>
  <property name="ScreenReaderEnabled" type="b" access="readwrite"/>
</interface>
</node>"""
info = Gio.DBusNodeInfo.new_for_xml(XML)
address = os.environ["AT_SPI_BUS_ADDRESS"]
state = {
    "IsEnabled": os.environ.get("ISOLATE_A11Y_ENABLED", "1") == "1",
    "ScreenReaderEnabled": os.environ.get("ISOLATE_SCREEN_READER", "1") == "1",
}


def call(conn, sender, path, iface, method, params, invocation):
    invocation.return_value(GLib.Variant("(s)", (address,)))


def get(conn, sender, path, iface, prop):
    return GLib.Variant("b", state[prop])


def set_(conn, sender, path, iface, prop, value):
    state[prop] = value.get_boolean()
    conn.emit_signal(
        None, path, "org.freedesktop.DBus.Properties", "PropertiesChanged",
        GLib.Variant("(sa{sv}as)", (iface, {prop: value}, [])),
    )
    return True


def acquired(conn, name):
    for iface in info.interfaces:
        conn.register_object("/org/a11y/bus", iface, call, get, set_)


def owned(conn, name):
    ready = os.environ.get("ISOLATE_BUS_READY")
    if ready:
        open(ready, "w").close()


Gio.bus_own_name(Gio.BusType.SESSION, "org.a11y.Bus", 0, acquired, owned, None)
GLib.MainLoop().run()
