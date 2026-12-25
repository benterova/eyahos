# Stands for logind on a system bus of the test, and says who keeps the computer awake.
import os, sys, dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
DBusGMainLoop(set_as_default=True)
bus = dbus.bus.BusConnection(os.environ['DBUS_SYSTEM_BUS_ADDRESS'])
name = dbus.service.BusName('org.freedesktop.login1', bus)
log = open(sys.argv[1], 'a', buffering=1)
class Manager(dbus.service.Object):
    @dbus.service.method('org.freedesktop.login1.Manager', in_signature='ssss', out_signature='h')
    def Inhibit(self, what, who, why, mode):
        r, w = os.pipe()
        log.write(f'inhibit {what} {mode} by {who}: {why}\n')
        def closed(fd, condition):
            os.close(fd); log.write('released\n'); return False
        GLib.io_add_watch(r, GLib.IO_HUP, closed)
        handle = dbus.types.UnixFd(w); os.close(w)
        return handle
Manager(bus, '/org/freedesktop/login1')
GLib.MainLoop().run()
