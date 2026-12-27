# SPDX-License-Identifier: GPL-3.0-only

import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest

spec = importlib.util.spec_from_file_location("import_waypoints", Path(__file__).with_name("import-waypoints.py"))
waypoints = importlib.util.module_from_spec(spec)
spec.loader.exec_module(waypoints)


class ImportWaypointsTest(unittest.TestCase):
    owner = "0d37928c-63a2-4e8c-bd35-6bcbdee763a1"
    world = "b92e2cb0-2127-4ccb-8b6a-bdf11e781433"
    record = """WEST_GATE:
  ==: org.bukkit.Location
  world: nether
  x: -18.75
  y: 65
  z: -0.25
  pitch: -3.5
  yaw: 87
  name: '家 &b"West"'
"""

    def test_paper_yaml_import_resolves_dimension_and_preserves_position(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            original = root / "waypoints" / f"{self.owner}.yml"
            original.parent.mkdir()
            original.write_text(self.record)
            output = root / "waypoints-import"
            mappings = {"nether": "minecraft:the_nether"}
            self.assertEqual(waypoints.convert(root, output, mappings), 1)
            self.assertEqual(waypoints.convert(root, output, mappings), 1)
            archive = tomllib.loads(next(output.glob("*.toml")).read_text())
            self.assertEqual(archive["owner"], self.owner.replace("-", ""))
            self.assertEqual(archive["waypoints"], [{
                "id": "WEST_GATE", "name": '家 &b"West"', "dimension": "minecraft:the_nether",
                "position": [-18.75, 65, -0.25], "rotation": [87, -3.5],
            }])
            self.assertEqual(original.read_text(), self.record)

    def test_sync_shadowing_distinguishes_empty_from_missing_and_checks_uuid(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            legacy = root / "waypoints" / f"{self.owner}.yml"
            legacy.parent.mkdir()
            legacy.write_text(self.record)
            local = root / "player-sync" / "east" / "waypoints" / legacy.name
            local.parent.mkdir(parents=True)
            local.write_text("")
            output = root / "synced"
            self.assertEqual(waypoints.convert(root, output, {}, "east"), 1)
            self.assertNotIn("waypoints", tomllib.loads(next(output.glob("*.toml")).read_text()))
            local.write_text(self.record + f"  world_uuid: {self.world}\n")
            with self.assertRaisesRegex(ValueError, "explicit mapping"):
                waypoints.convert(root, root / "bad", {"nether": "minecraft:the_nether"}, "east")
            output = root / "mapped"
            self.assertEqual(waypoints.convert(root, output, {self.world: "example:east"}, "east"), 1)
            contents = tomllib.loads(next(output.glob("*.toml")).read_text())
            self.assertEqual(contents["waypoints"][0]["dimension"], "example:east")
            self.assertEqual(contents["waypoints"][0]["world_uuid"], self.world)

    def test_same_name_worlds_stay_distinct_unless_explicitly_rebound(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "waypoints" / f"{self.owner}.yml"
            source.parent.mkdir()
            other = "77dfd131-c1c8-4948-8498-0ea3515ac641"
            target = "d3274be1-9354-4f7b-b322-d1d5766df21c"
            source.write_text(
                self.record + f"  world_uuid: {self.world.upper()}\n"
                + self.record.replace("WEST_GATE", "EAST_GATE") + f"  world_uuid: {other}\n"
            )
            dimension = "minecraft:the_nether"
            for folder, flags, first_uuid in [
                ("original", [], self.world),
                ("rebound", ["--rebind-world", f"{self.world}={target}"], target),
            ]:
                with self.subTest(folder=folder):
                    output = root / folder
                    subprocess.run([
                        sys.executable, "-B", waypoints.__file__, root, output,
                        "--world", "nether=example:wrong",
                        "--world", f"{self.world.upper()}={dimension}",
                        "--world", f"{other}={dimension}", *flags,
                    ], check=True, stdout=subprocess.PIPE)
                    archive = tomllib.loads(next(output.glob("*.toml")).read_text())
                    self.assertEqual(
                        [(point["dimension"], point["world_uuid"]) for point in archive["waypoints"]],
                        [(dimension, first_uuid), (dimension, other)],
                    )

    def test_malformed_world_uuid_cannot_fall_back_to_the_world_name(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "waypoints" / f"{self.owner}.yml"
            source.parent.mkdir()
            mappings = {"nether": "minecraft:the_nether", self.world: "minecraft:the_nether"}
            for value in ["null", "1234", "bad", self.world.replace("-", "--")]:
                with self.subTest(value=value):
                    output = root / value
                    source.write_text(self.record + f"  world_uuid: {value}\n")
                    with self.assertRaisesRegex(ValueError, "world UUID"):
                        waypoints.convert(root, output, mappings)
                    self.assertFalse(output.exists())

    def test_rebinding_needs_one_valid_pair_per_mapped_uuid(self):
        mappings = {self.world: "minecraft:the_nether"}
        with self.assertRaisesRegex(ValueError, "repeated world mapping"):
            waypoints.world_map([f"{self.world}=example:east", f"{self.world.upper()}=example:west"])
        pair = f"{self.world}={self.owner}"
        for changes in [[self.world], [f"{self.world}=bad"], [f"{self.owner}={self.world}"],
                        [pair, pair.upper()]]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                waypoints.rebind_map(changes, mappings)

    def test_duplicate_locations_never_replace_existing_output(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            legacy = root / "waypoints" / f"{self.owner}.yml"
            legacy.parent.mkdir()
            legacy.write_text(self.record + self.record)
            output = root / "import"
            with self.assertRaisesRegex(ValueError, "repeated waypoint key"):
                waypoints.convert(root, output, {"nether": "minecraft:the_nether"})
            self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
