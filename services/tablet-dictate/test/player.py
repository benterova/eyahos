#!/usr/bin/env python3
"""Stand-in for a media player: player.py NAME STATUS LOG. Writes every order it gets, with the time, into LOG.
"touch" on standard input is somebody who presses play and pause. "deaf" as STATUS is a player that never answers."""
import sys, threading, time
import dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
DBusGMainLoop(set_as_default=True); name, status, log = sys.argv[1:4]; PLAYER = "org.mpris.MediaPlayer2.Player"
class Player(dbus.service.Object):
    status = "Playing" if status == "deaf" else status
    def to(self, new, who):
        open(log, "a").write(f"{time.time():.3f} {name} {who} {new}\n"); self.status = new; self.PropertiesChanged(PLAYER, {"PlaybackStatus": new}, [])
    @dbus.service.method(PLAYER)
    def Pause(self): self.to("Paused", "told")
    @dbus.service.method(PLAYER)
    def Play(self): self.to("Playing", "told")
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="ss", out_signature="v")
    def Get(self, i, p): return self.status
    @dbus.service.signal("org.freedesktop.DBus.Properties", signature="sa{sv}as")
    def PropertiesChanged(self, i, c, x): pass
bus = dbus.SessionBus(); own = dbus.service.BusName("org.mpris.MediaPlayer2." + name, bus); p = Player(bus, "/org/mpris/MediaPlayer2"); print("ready", flush=True)
if status == "deaf": time.sleep(1000)
def listen():
    for l in sys.stdin: GLib.idle_add(lambda: (p.to("Playing", "touched"), p.to("Paused", "touched")) and False)
threading.Thread(target=listen, daemon=True).start(); GLib.MainLoop().run()
