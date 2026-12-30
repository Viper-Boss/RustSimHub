# SPDX-License-Identifier: AGPL-3.0-only
"""Offline check for the one missing ModemManager permission."""
from pathlib import Path
import unittest
import xml.etree.ElementTree as ET


class SmsStoragePolicy(unittest.TestCase):
    def test_only_core_may_select_storage(self):
        path = Path(__file__).resolve().parents[2] / (
            "firmware/system/overlay/etc/dbus-1/system.d/rustsimhub-sms-storage.conf"
        )
        root = ET.parse(path).getroot()
        self.assertEqual((root.tag, root.attrib), ("busconfig", {}))
        policy, = root
        self.assertEqual((policy.tag, policy.attrib), ("policy", {"user": "rustsimhub-core"}))
        allow, = policy
        self.assertEqual(list(allow), [])
        self.assertEqual(allow.tag, "allow")
        self.assertEqual(allow.attrib, {
            "send_destination": "org.freedesktop.ModemManager1",
            "send_type": "method_call",
            "send_interface": "org.freedesktop.ModemManager1.Modem.Messaging",
            "send_member": "SetDefaultStorage",
        })


if __name__ == "__main__":
    unittest.main()
