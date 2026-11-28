"""Keyboard-only XDG desktop portal session. Started by the Ubuntu receiver."""
import sys
import uuid
from gi.repository import Gio, GLib

BUS = "org.freedesktop.portal.Desktop"
PATH = "/org/freedesktop/portal/desktop"
REMOTE = "org.freedesktop.portal.RemoteDesktop"
REQUEST = "org.freedesktop.portal.Request"


def main():
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    sender = bus.get_unique_name()[1:].replace(".", "_")

    def call(method, signature, args):
        return bus.call_sync(BUS, PATH, REMOTE, method, GLib.Variant(signature, args),
                             None, Gio.DBusCallFlags.NONE, 5000, None)

    def request(method, signature, args, options):
        token = "tks" + uuid.uuid4().hex
        path = f"{PATH}/request/{sender}/{token}"
        result = []
        loop = GLib.MainLoop()

        def response(connection, owner, object_path, interface, signal, parameters, data):
            result.append(parameters.unpack())
            loop.quit()

        subscription = bus.signal_subscribe(BUS, REQUEST, "Response", path, None,
                                            Gio.DBusSignalFlags.NONE, response, None)
        try:
            opts = dict(options, handle_token=GLib.Variant("s", token))
            returned, = call(method, signature, (*args, opts)).unpack()
            if returned != path:
                raise RuntimeError("Unexpected portal request path")
            loop.run()
            code, details = result[0]
            if code:
                raise RuntimeError("Keyboard access was declined")
            return details
        finally:
            bus.signal_unsubscribe(subscription)

    session = request("CreateSession", "(a{sv})", (), {
        "session_handle_token": GLib.Variant("s", "tks" + uuid.uuid4().hex)
    })["session_handle"]
    request("SelectDevices", "(oa{sv})", (session,), {"types": GLib.Variant("u", 1)})
    granted = request("Start", "(osa{sv})", (session, ""), {})
    if not granted.get("devices", 0) & 1:
        raise RuntimeError("Keyboard access was declined")
    print("READY", flush=True)
    for line in sys.stdin:
        key, state = map(int, line.split())
        call("NotifyKeyboardKeysym", "(oa{sv}iu)", (session, {}, key, state))
        print("OK", flush=True)


if __name__ == "__main__":
    main()
