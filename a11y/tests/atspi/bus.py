"""Stands in for at-spi-bus-launcher on a private session bus.

Owns org.a11y.Bus: GetAddress answers $AT_SPI_BUS_ADDRESS, and
org.a11y.Status says accessibility is on, which AccessKit waits for. The
real launcher starts its own bus through systemd, which a private session
doesn't have.
"""

import os

from gi.repository import Gio, GLib

XML = """<node>
<interface name="org.a11y.Bus">
  <method name="GetAddress"><arg type="s" direction="out"/></method>
</interface>
<interface name="org.a11y.Status">
  <property name="IsEnabled" type="b" access="read"/>
  <property name="ScreenReaderEnabled" type="b" access="read"/>
</interface>
</node>"""
info = Gio.DBusNodeInfo.new_for_xml(XML)
address = os.environ["AT_SPI_BUS_ADDRESS"]


def call(conn, sender, path, iface, method, params, invocation):
    invocation.return_value(GLib.Variant("(s)", (address,)))


def get(conn, sender, path, iface, prop):
    return GLib.Variant("b", True)


def acquired(conn, name):
    for iface in info.interfaces:
        conn.register_object("/org/a11y/bus", iface, call, get, None)


Gio.bus_own_name(Gio.BusType.SESSION, "org.a11y.Bus", 0, acquired, None, None)
GLib.MainLoop().run()
