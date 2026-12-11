"""Stands in for xdg-desktop-portal's settings on a private session bus.

Owns org.freedesktop.portal.Desktop. org.freedesktop.portal.Settings's
Read answers org.freedesktop.appearance color-scheme ($PORTAL_COLOR_SCHEME:
0 no preference, 1 dark, 2 light; default 0) and org.gnome.desktop.interface
text-scaling-factor ($PORTAL_TEXT_SCALE, default 1.0), wrapped in one more
variant as the real Read does; anything else is an error, as the real
portal's NotFound.

For tests, com.aliasproject.calc.TestPortal's Set(s namespace, s key,
v value) changes a setting and announces it with SettingChanged, as the
real portal does when the desktop's settings change.
"""

import os

from gi.repository import Gio, GLib

XML = """<node>
<interface name="org.freedesktop.portal.Settings">
  <method name="Read">
    <arg type="s" direction="in"/><arg type="s" direction="in"/>
    <arg type="v" direction="out"/>
  </method>
  <signal name="SettingChanged">
    <arg type="s"/><arg type="s"/><arg type="v"/>
  </signal>
</interface>
<interface name="com.aliasproject.calc.TestPortal">
  <method name="Set">
    <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/>
  </method>
</interface>
</node>"""
info = Gio.DBusNodeInfo.new_for_xml(XML)
settings = {
    ("org.freedesktop.appearance", "color-scheme"):
        GLib.Variant("u", int(os.environ.get("PORTAL_COLOR_SCHEME", "0"))),
    ("org.gnome.desktop.interface", "text-scaling-factor"):
        GLib.Variant("d", float(os.environ.get("PORTAL_TEXT_SCALE", "1.0"))),
}


def call(conn, sender, path, iface, method, params, invocation):
    namespace, key = params.unpack()[:2]
    if method == "Read":
        value = settings.get((namespace, key))
        if value is None:
            invocation.return_dbus_error(
                "org.freedesktop.portal.Error.NotFound", "Requested setting not found")
        else:
            invocation.return_value(GLib.Variant("(v)", (GLib.Variant("v", value),)))
    elif method == "Set":
        value = params.get_child_value(2).get_variant()
        settings[(namespace, key)] = value
        conn.emit_signal(
            None, path, "org.freedesktop.portal.Settings", "SettingChanged",
            GLib.Variant("(ssv)", (namespace, key, value)))
        invocation.return_value(None)


def acquired(conn, name):
    for iface in info.interfaces:
        conn.register_object("/org/freedesktop/portal/desktop", iface, call, None, None)
    print("ready", flush=True)


Gio.bus_own_name(
    Gio.BusType.SESSION, "org.freedesktop.portal.Desktop", 0, acquired, None, None)
GLib.MainLoop().run()
