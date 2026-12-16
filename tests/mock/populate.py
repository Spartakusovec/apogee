#!/usr/bin/python3 -I
"""Fills the mocked system services (python-dbusmock templates networkmanager, bluez5, upower on
the test's own system bus) with a known state; tests/services.sh then checks what Apogee makes of it.

  Wi-Fi: wlan0 connected to “Home” (two access points, 41 and 73 %), plus “Cafe: free” (open,
         39 %), “eduroam” (enterprise, 35 %) and a hidden network; saved: Home, Office
  Bluetooth: adapter hci0 on; “WH-1000XM4” paired (headphones), “Pixel” found by a search
  Battery: named BAT1 (not BAT0), 42 %, discharging, plus a wireless mouse battery
"""
import dbus

bus = dbus.SystemBus()
MOCK = "org.freedesktop.DBus.Mock"


# --- NetworkManager
nm = dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager"), MOCK)
ACTIVATED, INFRA = 100, 2
WPA2_PSK = 0x100  # KEY_MGMT_PSK (the only kind the template can make a connection for)
ENTERPRISE = 0x200 | 0x08 | 0x80  # KEY_MGMT_802_1X
dev = nm.AddWiFiDevice("mock_wifi", "wlan0", ACTIVATED)
home = nm.AddAccessPoint(dev, "ap_home", "Home", "11:22:33:44:55:01", INFRA, 2437, 5400, 73, WPA2_PSK)
nm.AddAccessPoint(dev, "ap_home2", "Home", "11:22:33:44:55:02", INFRA, 5180, 5400, 41, WPA2_PSK)
nm.AddAccessPoint(dev, "ap_cafe", "Cafe: free", "11:22:33:44:55:03", INFRA, 2412, 5400, 39, 0)
nm.AddAccessPoint(dev, "ap_edu", "eduroam", "11:22:33:44:55:04", INFRA, 2462, 5400, 35, ENTERPRISE)
nm.AddAccessPoint(dev, "ap_hidden", "", "11:22:33:44:55:05", INFRA, 2462, 5400, 29, WPA2_PSK)
conn = nm.AddWiFiConnection(dev, "conn_home", "Home", "wpa-psk")
# a saved network that isn't in range (AddWiFiConnection needs an access point)
settings = dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager/Settings"), "org.freedesktop.NetworkManager.Settings")
settings.AddConnection(
    dbus.Dictionary(
        {
            "connection": dbus.Dictionary({"id": "Office", "type": "802-11-wireless", "uuid": "8c3b1f5e-0000-4000-8000-000000000001"}, signature="sv"),
            "802-11-wireless": dbus.Dictionary({"ssid": dbus.ByteArray(b"Office")}, signature="sv"),
        },
        signature="sa{sv}",
    )
)
nm.AddActiveConnection([dev], conn, home, "active_home", 2)
# the template's Wi-Fi device has no ActiveAccessPoint (the real one always has)
dbus.Interface(bus.get_object("org.freedesktop.NetworkManager", dev), MOCK).AddProperty(
    "org.freedesktop.NetworkManager.Device.Wireless", "ActiveAccessPoint", dbus.ObjectPath(home)
)

# --- BlueZ
bt = dbus.Interface(bus.get_object("org.bluez", "/"), "org.bluez.Mock")
bt.AddAdapter("hci0", "laptop")
phones = bt.AddDevice("hci0", "AA:BB:CC:DD:EE:01", "WH-1000XM4")
headphones = dbus.Interface(bus.get_object("org.bluez", phones), "org.freedesktop.DBus.Properties")
headphones.Set("org.bluez.Device1", "Icon", "audio-headset")
bt.PairDevice("hci0", "AA:BB:CC:DD:EE:01")
bt.AddDevice("hci0", "AA:BB:CC:DD:EE:02", "Pixel")

# --- UPower
up = dbus.Interface(bus.get_object("org.freedesktop.UPower", "/org/freedesktop/UPower"), "org.freedesktop.DBus.Mock")
up.AddObject(
    "/org/freedesktop/UPower/devices/mouse_dev_AA",
    "org.freedesktop.UPower.Device",
    {"Type": dbus.UInt32(5), "PowerSupply": False, "Percentage": 90.0, "State": dbus.UInt32(2), "NativePath": "hid-mouse"},
    [],
)
up.AddDischargingBattery("BAT1", "Laptop battery", 42.0, 3 * 3600)
print("populated")
