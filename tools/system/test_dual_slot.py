# SPDX-License-Identifier: AGPL-3.0-only
import unittest
import uuid

from boot_slot_policy import BootState
from plan_ab_app_storage import LINUX_FILESYSTEM, plan_4gb_with_factory_gaps, plan_expanded, plan_expanded_8gb, read_dump
from storage_layout import ALIGN, MIB, LayoutError, format_plan, plan_layout


def layout_legacy():
    sectors = 7634944
    parts = [
        ("cdt", 131072, 4), ("sbl1", 262144, 1024), ("rpm", 263168, 1024),
        ("tz", 264192, 2048), ("hyp", 266240, 1024), ("sec", 267264, 32),
        ("modemst1", 267296, 4096), ("modemst2", 271392, 4096),
        ("fsc", 275488, 2), ("fsg", 393216, 4096), ("aboot", 524288, 2048),
        ("boot", 526336, 131072), ("devinfo", 657408, 2048),
        ("rootfs", 659456, 6711296), ("NSHSTATE", 7370752, 264159),
    ]
    return geometry(sectors, parts)


def geometry(sectors, parts):
    return {
        "disk_sectors": sectors, "disk_bytes": sectors * 512, "first_usable": 34,
        "last_usable": sectors - 34, "entry_count": 16,
        "partitions": [
            {"name": name, "index": i, "first_sector": start, "last_sector": start + size - 1}
            for i, (name, start, size) in enumerate(parts, 1)
        ],
    }


class LayoutTests(unittest.TestCase):
    def assert_valid_plan(self, layout, plan):
        original = {row["name"]: row for row in layout["partitions"]}
        result = sorted(plan["preserved_partitions"] + plan["new_partitions"], key=lambda row: row["first_sector"])
        self.assertEqual(len({row["index"] for row in result}), len(result))
        for left, right in zip(result, result[1:]):
            self.assertLess(left["last_sector"], right["first_sector"])
        self.assertLessEqual(result[-1]["last_sector"], layout["last_usable"])
        for row in plan["preserved_partitions"]:
            self.assertEqual(row, original[row["name"]])
        for row in plan["new_partitions"]:
            self.assertEqual(row["first_sector"] % ALIGN, 0)
            self.assertEqual((row["last_sector"] + 1) % ALIGN, 0)
        self.assertFalse(plan["write_capable"])

    def test_4gb_actual_legacy_geometry(self):
        layout = layout_legacy()
        plan = plan_layout(layout, "UFI003", image_bytes=608 * MIB)
        self.assert_valid_plan(layout, plan)
        self.assertEqual(plan["entry_count"], 128)
        self.assertEqual(plan["slot_bytes"], 608 * MIB)
        self.assertGreaterEqual(next(row["bytes"] for row in plan["new_partitions"] if row["name"] == "RSH_AUDIO"), 64 * MIB)
        self.assertEqual(plan["reclaimed_names"], ["NSHSTATE", "rootfs"])
        self.assertIn("RSH_AUDIO", "\n".join(format_plan(plan)))

    def test_8gb_stock_geometry_uses_only_reclaimable_ranges(self):
        original = layout_legacy()["partitions"][:-2]
        parts = [(p["name"], p["first_sector"], p["last_sector"] - p["first_sector"] + 1) for p in original]
        parts += [("system", 659456, 4194304), ("cache", 4853760, 131072),
                  ("recovery", 4984832, 65536), ("userdata", 5050368, 9980000)]
        layout = geometry(15269920, parts)
        layout["entry_count"] = 32
        plan = plan_layout(layout, "UFI003")
        self.assert_valid_plan(layout, plan)
        self.assertEqual(plan["profile_gb"], 8)
        self.assertEqual(plan["slot_bytes"], 1792 * MIB)
        self.assertFalse(plan["image_size_checked"])
        self.assertGreaterEqual(next(row["bytes"] for row in plan["new_partitions"] if row["name"] == "RSH_AUDIO"), 64 * MIB)

    @staticmethod
    def app_storage_dump():
        base = layout_legacy()
        tail = [
            ("RSH_A", 608), ("RSH_B", 608), ("RSH_RECORDS", 64),
            ("RSH_CONFIG", 64), ("RSH_ABUSE", 32), ("RSH_KEYS", 32),
            ("RSH_BOOTCTL", 8), ("RSH_AUDIO", 1733), ("RSH_APPS", 256),
        ]
        rows = [
            (row["name"], row["first_sector"], row["last_sector"] - row["first_sector"] + 1)
            for row in base["partitions"][:-2]
        ]
        cursor = 659456
        for name, mib in tail:
            rows.append((name, cursor, mib * ALIGN))
            cursor += mib * ALIGN
        return (
            "label: gpt\ndevice: /dev/mmcblk0\nunit: sectors\nsector-size: 512\n"
            "first-lba: 34\nlast-lba: 7634910\n\n"
            + "".join(f'/dev/mmcblk0p{i} : start={start}, size={size}, '
                      f'type={LINUX_FILESYSTEM}, uuid={uuid.UUID(int=i)}, name="{name}"\n'
                      for i, (name, start, size) in enumerate(rows, 1))
        )

    def test_4gb_migration_reallocates_audio_without_changing_retained_identities(self):
        source = self.app_storage_dump()
        output = plan_expanded(source)
        old, _, old_entries, _ = read_dump(source)
        new, _, new_entries, names = read_dump(output)
        self.assertEqual(old[:old_entries[13][0]], new[:new_entries[13][0]])
        self.assertNotIn("RSH_AUDIO", names)
        self.assertEqual([int(row[3]) // ALIGN for _, row in new_entries[13:]],
                         [1024, 1024, 256, 128, 64, 64, 8, 832])
        self.assertEqual(new_entries[-1][1][1], "/dev/mmcblk0p22")
        self.assertEqual(old_entries[-1][1][0].split(", type=")[1],
                         new_entries[-1][1][0].split(", type=")[1])
        self.assertEqual(plan_expanded(output), output)

    def test_4gb_migration_rejects_8gb_and_discontinuous_managed_extent(self):
        source = self.app_storage_dump()
        with self.assertRaisesRegex(ValueError, "4 GB profile"):
            plan_expanded(source.replace("7634910", "15269886"))
        with self.assertRaisesRegex(ValueError, "not contiguous"):
            plan_expanded(source.replace("size=3549184", "size=3547136"))

    def test_ufi001c_migration_preserves_out_of_order_factory_entries(self):
        rows = (
            ("modem", 64, 64), ("sbl1bak", 128, 1), ("abootbak", 131, 2),
            ("boot", 545, 64), ("RSH_A", 1042, 608), ("RSH_B", 1650, 608),
            ("DDR", 192, 1), ("persist", 1010, 32), ("devinfo", 738, 1),
            ("RSH_RECORDS", 610, 64), ("RSH_CONFIG", 674, 64),
            ("RSH_ABUSE", 2258, 32), ("RSH_KEYS", 2290, 32),
            ("RSH_BOOTCTL", 2322, 8), ("RSH_AUDIO", 2330, 1397),
        )
        source = (
            "label: gpt\ndevice: /dev/mmcblk0\nunit: sectors\nsector-size: 512\n"
            "first-lba: 34\nlast-lba: 7634910\n\n"
            + "".join(f'/dev/mmcblk0p{i} : start={start * ALIGN}, size={size * ALIGN}, '
                      f'type={LINUX_FILESYSTEM}, uuid={uuid.UUID(int=i)}, name="{name}"\n'
                      for i, (name, start, size) in enumerate(rows, 1))
        )
        application_id = uuid.UUID(int=32)
        result = plan_4gb_with_factory_gaps(source, application_id)
        _, _, entries, names = read_dump(result)
        parts = {match[4]: match for _, match in entries}
        self.assertNotIn("RSH_AUDIO", names)
        self.assertIn(str(application_id), parts["RSH_APPS"][0])
        for matched_name, size in (("RSH_A", 1024), ("RSH_B", 1024), ("RSH_APPS", 637)):
            self.assertEqual(int(parts[matched_name][3]), size * ALIGN)
        for factory in ("modem", "sbl1bak", "abootbak", "boot", "DDR", "persist", "devinfo"):
            self.assertIn(parts[factory][0], source)
        larger_source = source.replace("7634910", "7733214").replace('name="devinfo"', 'name="cdt"')
        larger = plan_4gb_with_factory_gaps(larger_source, application_id)
        expanded = next(match for _, match in read_dump(larger)[2] if match[4] == "RSH_APPS")
        self.assertEqual(int(expanded[3]), 685 * ALIGN)
        smaller_source = source.replace("7634910", "7471070").replace(
            "size=2861056", "size=2697216"
        )
        smaller = plan_4gb_with_factory_gaps(smaller_source, application_id)
        compact = next(match for _, match in read_dump(smaller)[2] if match[4] == "RSH_APPS")
        self.assertEqual(int(compact[3]), 557 * ALIGN)
        with self.assertRaisesRegex(ValueError, "gapped 4 GB A/B layout"):
            plan_4gb_with_factory_gaps(source.replace('name="DDR"', 'name="unrelated"'), application_id)

    def test_eight_gb_migration_retains_audio_and_shared_positions(self):
        regions = (
            ("boot", 194, 64), ("RSH_A", 1042, 1792), ("persist", 1010, 32),
            ("RSH_B", 2834, 1792), ("RSH_RECORDS", 258, 256),
            ("RSH_CONFIG", 514, 256), ("RSH_ABUSE", 770, 128),
            ("RSH_KEYS", 898, 64), ("RSH_BOOTCTL", 962, 8),
            ("RSH_AUDIO", 4626, 2669),
        )
        source = (
            "label: gpt\ndevice: /dev/mmcblk0\nunit: sectors\nsector-size: 512\n"
            "first-lba: 34\nlast-lba: 14942174\n\n"
            + "".join(f'/dev/mmcblk0p{i} : start={start * ALIGN}, size={size * ALIGN}, '
                      f'type={LINUX_FILESYSTEM}, uuid={uuid.UUID(int=i)}, name="{name}"\n'
                      for i, (name, start, size) in enumerate(regions, 1))
        )
        uid = uuid.UUID(int=32)
        result = plan_expanded_8gb(source, uid)
        _, _, entries, _ = read_dump(result)
        parts = {match[4]: match for _, match in entries}
        for name, size in (("RSH_A", 1024), ("RSH_B", 1024), ("RSH_AUDIO", 2048), ("RSH_APPS", 2157)):
            self.assertEqual(int(parts[name][3]), size * ALIGN)
        for label in ("boot", "persist", "RSH_CONFIG", "RSH_RECORDS", "RSH_ABUSE", "RSH_KEYS", "RSH_BOOTCTL"):
            self.assertIn(parts[label][0], source)
        with self.assertRaisesRegex(ValueError, "must be contiguous"):
            plan_expanded_8gb(source.replace("size=5466112", "size=5464064")
                                        .replace("start=9474048", "start=9476096"), uid)

    def test_reject_unknown_geometry_and_oversized_image(self):
        layout = layout_legacy()
        self.assertEqual(plan_layout(layout, "UFI001C"), plan_layout(layout, "UFI003"))
        with self.assertRaises(LayoutError):
            plan_layout(layout, "unknown")
        with self.assertRaises(LayoutError):
            plan_layout(layout, "UFI003", 1456963584)
        layout["partitions"][-1]["name"] = "not-recognized"
        with self.assertRaises(LayoutError):
            plan_layout(layout, "UFI003")

    def test_disjoint_space_too_small_cannot_take_unallocated_areas(self):
        layout = layout_legacy()
        layout["partitions"][-2]["last_sector"] = 659456 + 1000 * ALIGN - 1
        with self.assertRaises(LayoutError):
            plan_layout(layout, "UFI003")


class BootPolicyTests(unittest.TestCase):
    def test_confirmed_slot_cannot_be_overwritten(self):
        state = BootState("a", frozenset(("a", "b")))
        with self.assertRaises(ValueError):
            state.begin_write("a")
        writing = state.begin_write("b")
        with self.assertRaises(ValueError):
            writing.schedule("b")
        self.assertEqual(writing.next_boot()[0], "a")

    def test_failed_trials_return_to_confirmed_slot_and_invalidate_candidate(self):
        state = BootState("a", frozenset(("a", "b"))).schedule("b")
        with self.assertRaises(ValueError):
            state.confirm("b")
        first, state = state.next_boot()
        second, state = state.next_boot()
        fallback, state = state.next_boot()
        self.assertEqual((first, second, fallback), ("b", "b", "a"))
        with self.assertRaises(ValueError):
            state.schedule("b")

    def test_health_check_switches_current_slot_and_allows_manual_rollback(self):
        original = BootState("a", frozenset(("a",)))
        candidate = original.verify_inactive("b").schedule("b")
        booted, candidate = candidate.next_boot()
        with self.assertRaises(ValueError):
            candidate.confirm("a")
        confirmed = candidate.confirm(booted)
        self.assertEqual(confirmed.confirmed, "b")
        self.assertEqual(confirmed.schedule("a").next_boot()[0], "a")


if __name__ == "__main__":
    unittest.main()
