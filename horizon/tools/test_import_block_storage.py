#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only

import importlib.util
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import tomllib
import unittest
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

import yaml


MODULE_PATH = Path(__file__).with_name("import-block-storage.py")
SPEC = importlib.util.spec_from_file_location("slimefun_storage_import", MODULE_PATH)
IMPORT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(IMPORT)
RESEARCH_SPEC = importlib.util.spec_from_file_location(
    "slimefun_research_import", MODULE_PATH.with_name("import-research.py"))
RESEARCH = importlib.util.module_from_spec(RESEARCH_SPEC)
RESEARCH_SPEC.loader.exec_module(RESEARCH)


def finder_metadata():
    return (struct.pack(">II16sH", 0x00051607, 0x00020000, b"Mac OS X        ", 2)
            + struct.pack(">III", 9, 50, 32) + struct.pack(">III", 2, 82, 0) + bytes(32))


class BlockStorageTest(unittest.TestCase):
    def test_empty_paper_backpack_map_supersedes_fallback_but_missing_map_does_not(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "Players"
            source.mkdir()
            owner = "341da016-f646-4030-af46-6e652265fa34"
            metadata_only = "ff5bf324-5cab-475d-acb4-f7ac7e870658"
            (source / f"{metadata_only}.yml").write_text("researches: {}\n", encoding="utf-8")
            for suffix, extra in (("paper", {}), ("sync", {"pm-snapshot-revision": 81})):
                raw = yaml.safe_dump({**extra, "backpacks": {}})
                (source / f"{owner}.yml").write_text(raw, encoding="utf-8")
                players = IMPORT.collect_backpacks(root)
                self.assertEqual(list(players), [owner.replace("-", "")])
                output = root / suffix
                IMPORT.publish(output, {}, players=players)
                key = owner.replace("-", "")
                record = tomllib.loads((output / "backpacks" / f"{key}.toml").read_text())
                self.assertEqual(record, {
                    "format": 1, "player": key, "paper_profile": raw, "backpacks": [],
                })
                self.assertEqual(tomllib.loads((output / "index.toml").read_text())["backpacks"], 0)

    def test_pm_backpacks_require_complete_maps_before_publishing_any_player(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "source"
            (source / "stored-blocks").mkdir(parents=True)
            profiles = root / "Players"
            profiles.mkdir()
            (profiles / "00000000-0000-0000-0000-000000000001.yml").write_text(
                "pm-snapshot-revision: 1\nbackpacks: {}\n")
            file = profiles / "341da016-f646-4030-af46-6e652265fa34.yml"
            output = root / "import"
            header = "pm-snapshot-revision: 2\npm-research-keys: []\n"
            for tail, reason in [
                ("", "backpacks must be a mapping"),
                ("backpacks: null", "backpacks must be a mapping"),
                ("backpacks: []", "backpacks must be a mapping"),
                ("backpacks: {14: {size: 9}}", "Backpack 14 contents"),
                ("backpacks: {14: {size: 9, contents: null}}", "Backpack 14 contents"),
                ("backpacks: {14: {size: 9, contents: []}}", "Backpack 14 contents"),
                ("backpacks: {14: {size: 9, contents: {8: null}}}", "empty item entry"),
                ("backpacks: {14: {size: 9, contents: {9: null}}}", "invalid or repeated"),
                ("backpacks: {14: {size: 9, contents: {8: {id: diamond}}}}", "Slot 8"),
                ("backpacks: {14: {size: 9, contents: {}", "PM-Sync"),
                ("backpacks: {}\nbackpacks: {}", "Duplicate YAML storage key"),
            ]:
                with self.subTest(tail=tail):
                    raw = header + tail
                    file.write_text(raw)
                    result = subprocess.run([sys.executable, MODULE_PATH, source, output,
                                             "--player-profiles", profiles], capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(file.name, result.stderr)
                    self.assertIn(reason, result.stderr)
                    self.assertFalse(output.exists())
                    self.assertEqual(file.read_text(), raw)

    def test_pm_explicit_empty_contents_and_legacy_omitted_contents(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            directory = root / "Players"
            directory.mkdir()
            owner = "341da016f6464030af466e652265fa34"
            file = directory / f"{owner}.yml"
            for raw in [
                "backpacks: {14: {size: 9}}",
                "backpacks: {14: {size: 9, contents: null}}",
                "pm-snapshot-revision: 2\nbackpacks: {14: {size: 9, contents: {}}}",
                "pm-snapshot-revision: 2\npm-guide-issued: false\nbackpacks: {14: {size: 9, contents: {}}}",
            ]:
                file.write_text(raw)
                profile = IMPORT.collect_backpacks(root)[owner]
                self.assertFalse(profile["issues"])
                self.assertEqual(profile["backpacks"][14]["paper_items"], [])
            for marker in ["pm-guide-issued: true", "pm-research-keys: []", "pm-snapshot-revision: 2"]:
                file.write_text(marker)
                with self.assertRaisesRegex(ValueError, "backpacks must be a mapping"):
                    IMPORT.collect_backpacks(root)
            for revision in ["0", "01", "-1", "true", "'123'", "9223372036854775808"]:
                file.write_text(f"pm-snapshot-revision: {revision}\nbackpacks: {{}}")
                with self.assertRaisesRegex(ValueError, "pm-snapshot-revision"):
                    IMPORT.collect_backpacks(root)

    def test_ender_backpack_preserves_player_head_components_in_the_last_slot(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "Players"
            source.mkdir()
            owner = "341da016-f646-4030-af46-6e652265fa34"
            components = {
                "minecraft:custom_data": '{PublicBukkitValues:{"slimefun:slimefun_item":"ENDER_BACKPACK"}}',
                "minecraft:profile": '{properties:[{name:"textures",value:"YWJj"}]}',
                "minecraft:custom_name": '{text:"末影背包",italic:0b}',
            }
            raw = yaml.safe_dump({"backpacks": {"2147483647": {"size": 54, "contents": {"53": {
                "==": IMPORT.PAPER_ITEM_CLASS, "schema_version": 1,
                "id": "minecraft:player_head", "DataVersion": 5013, "components": components,
            }}}}})
            (source / f"{owner}.yml").write_text(raw, encoding="utf-8")
            output = root / "export"
            IMPORT.publish(output, {}, players=IMPORT.collect_backpacks(root))
            profile = tomllib.loads((output / "backpacks" / (owner.replace("-", "") + ".toml")).read_text())
            self.assertEqual(profile["backpacks"], [{
                "id": 2147483647, "size": 54, "inventory_slots": 1, "paper_items": [{
                    "slot": 53, "id": "minecraft:player_head", "count": 1,
                    "data_version": 5013, "components": components,
                }],
            }])

    def test_imports_paper_permission_nodes_and_custom_lore(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            config = root / "permissions.yml"
            config.write_text(yaml.safe_dump({
                "POWER_CRYSTAL": {"permission": "Group.Crystal", "lore": ["&4仅限工匠", 'Say "hello"']},
                "IRON_DUST": {"permission": "none"},
                "GOLD_DUST": {"lore": ["Unused"]},
                "COPPER_DUST": {"permission": "NONE", "lore": []},
            }), encoding="utf-8")
            fragment = IMPORT.permission_fragment(config)
            self.assertEqual(tomllib.loads(fragment), {"item-permissions": {
                "POWER_CRYSTAL": {"permission": "Group.Crystal", "lore": ["&4仅限工匠", 'Say "hello"']},
                "COPPER_DUST": {"permission": "NONE", "lore": []},
            }})
            output = root / "import"
            IMPORT.publish(output, {}, permissions=fragment)
            self.assertEqual((output / "settings-item-permissions.toml").read_text(), fragment)

    def test_hidden_item_switches_are_separate_from_world_and_permission_rules(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            output = root / "import"
            items = root / "Items.yml"
            permissions = root / "permissions.yml"
            worlds = root / "world-settings"
            worlds.mkdir()
            filled = "FILLED_FLASK_OF_KNOWLEDGE"
            items.write_text(yaml.safe_dump({
                "RESTORED_BACKPACK": {"hide-in-guide": False},
                filled: {"enabled": False, "hide-in-guide": False, "allow-enchanting": True},
            }), encoding="utf-8")
            (worlds / "world_the_end.yml").write_text(
                yaml.safe_dump({"slimefun": {filled: False}}), encoding="utf-8")
            rule = {"permission": "Example.Flask", "lore": ["&4受限\x7f"]}
            permissions.write_text(yaml.safe_dump({filled: rule}), encoding="utf-8")
            result = subprocess.run([
                sys.executable, "-B", MODULE_PATH, snapshot, output, "--item-config", items,
                "--world-settings", worlds, "--permission-config", permissions,
            ], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(tomllib.loads((output / "settings-item-availability.toml").read_text()), {
                "item-settings": {"RESTORED_BACKPACK": {"hide-in-guide": False}},
                "worlds": {"minecraft:the_end": {"items": {filled: False}}},
            })
            self.assertEqual(tomllib.loads((output / "settings-item-permissions.toml").read_text()), {
                "item-permissions": {filled: rule},
            })

    def test_unregistrable_permission_nodes_stop_migration_before_publication(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            config = root / "permissions.yml"

            def write_rule(node):
                config.write_text(yaml.safe_dump({"GOLD_DUST": {"permission": node}}), encoding="utf-8")

            valid = "Team_1.A-b." + "x" * 245
            write_rule(valid)
            result = tomllib.loads(IMPORT.permission_fragment(config))
            self.assertEqual(result["item-permissions"]["GOLD_DUST"]["permission"], valid)
            for node in ("", ".a", "foo..bar", "a.", "foo bar", valid + "x", "group.*"):
                with self.subTest(node=node):
                    write_rule(node)
                    with self.assertRaisesRegex(ValueError, r"GOLD_DUST\.permission .*Horizon"):
                        IMPORT.permission_fragment(config)

            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            output = root / "import"
            result = subprocess.run([
                sys.executable, "-B", MODULE_PATH, snapshot, output, "--permission-config", config,
            ], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("GOLD_DUST.permission 'group.*'", result.stderr)
            self.assertIn("dedicated exact node", result.stderr)
            self.assertIn("grants and denials", result.stderr)
            self.assertFalse(output.exists())

    def test_normalized_sync_profile_keeps_issued_guide_even_without_research(self):
        self.check_normalized_guide(True, "pm-guide-issued=true")

    def test_normalized_sync_profile_retains_an_explicit_unissued_guide(self):
        self.check_normalized_guide(False, "pm-guide-issued=false")

    def check_normalized_guide(self, issued, line):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016f6464030af466e652265fa34"
            profile = root / f"{owner}.yml"
            record = {"pm-snapshot-revision": 12, "pm-research-keys": [], "pm-guide-issued": issued}
            for suffix, extra in (("empty", []), ("mixed", ["legacy:269", "slimefun:lumps"])):
                with self.subTest(suffix=suffix):
                    if extra:
                        record.update({"pm-research-keys": ["slimefun:lumps"], "researches": {269: True}})
                    profile.write_text(yaml.safe_dump(record))
                    records, unknown = RESEARCH.collect(root, {3: {"slimefun:lumps"}})
                    self.assertFalse(unknown)
                    output = root / suffix
                    for _ in range(2):
                        RESEARCH.write_imports(output, records)
                    self.assertEqual((output / f"{owner}.txt").read_text().splitlines(), [
                        "slimefun-research-import-v3", owner, line, *extra,
                    ])

    def test_normalized_sync_profile_distinguishes_missing_and_invalid_guide(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016f6464030af466e652265fa34"
            profile = root / f"{owner}.yml"
            record = {"pm-snapshot-revision": 12, "pm-research-keys": []}
            profile.write_text(yaml.safe_dump(record))
            self.assertEqual(RESEARCH.collect(root, {}), ({}, set()))
            record.update({"pm-research-keys": ["slimefun:lumps"], "researches": {269: True}})
            profile.write_text(yaml.safe_dump(record))
            records, _ = RESEARCH.collect(root, {3: {"slimefun:lumps"}})
            RESEARCH.write_imports(root / "legacy", records)
            self.assertEqual((root / "legacy" / f"{owner}.txt").read_text().splitlines(), [
                "slimefun-research-import-v2", owner, "legacy:269", "slimefun:lumps",
            ])
            with self.assertRaisesRegex(ValueError, "Conflicting PM-Sync guide state"):
                RESEARCH.write_imports(root / "conflict", {
                    owner: {"pm-guide-issued=true", "pm-guide-issued=false"},
                })
            self.assertFalse((root / "conflict" / f"{owner}.txt").exists())
            for invalid in ("true", 1, None):
                with self.subTest(invalid=invalid):
                    record["pm-guide-issued"] = invalid
                    profile.write_text(yaml.safe_dump(record))
                    with self.assertRaisesRegex(ValueError, "PM-Sync"):
                        RESEARCH.collect(root, {})

    def test_incomplete_pm_research_never_falls_back_to_legacy_unlocks(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016f6464030af466e652265fa34"
            profile = root / f"{owner}.yml"
            header = "pm-snapshot-revision: 1\npm-research-keys: []\n"
            for raw in [
                "pm-snapshot-revision: 1\nresearches: {31: true}",
                header + "researches: null",
                header + "researches: {31: null}",
                header + "researches: {31: 'false'}",
                header + "researches: {31: {invalid: true}}",
                *(f"pm-snapshot-revision: {bad}\npm-research-keys: []" for bad in
                  ["00", "023", "+1", "0x20", "9_9", "9223372036854775808", "true", "'2'"]),
            ]:
                with self.subTest(raw=raw):
                    profile.write_text(raw)
                    with self.assertRaisesRegex(ValueError, profile.name):
                        RESEARCH.collect(root, {31: {"slimefun:cactus_armor"}})
            # A valid false still has the key-presence meaning of Paper's LegacyStorage.
            profile.write_text(header.replace(": 1\n", ": 9223372036854775807\n")
                               + "researches: {31: false}")
            self.assertEqual(RESEARCH.collect(root, {31: {"slimefun:cactus_armor"}}),
                             ({owner: {"slimefun:cactus_armor"}}, set()))

    def test_normalized_pm_unknown_research_preserves_keys_and_signed_numbers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016f6464030af466e652265fa34"
            profile = root / f"{owner}.yml"
            record = {
                "pm-snapshot-revision": 3,
                "pm-research-keys": ["addon:kept/sub", "slimefun:sync_profile_replaced", "slimefun:lumps"],
                "researches": {-2147483648: True, "2147483647": True, 31: True},
            }
            for state in (False, True, None):
                with self.subTest(state=state):
                    if state is None:
                        record.pop("pm-guide-issued")
                    else:
                        record["pm-guide-issued"] = state
                    profile.write_text(yaml.safe_dump(record))
                    records, unknown = RESEARCH.collect(root, {
                        31: {"slimefun:cactus_armor"}, -2147483648: set(),
                    })
                    self.assertFalse(unknown)
                    output = root / str(state)
                    for _ in range(2):
                        RESEARCH.write_imports(output, records)
                    guide = "unknown" if state is None else str(state).lower()
                    self.assertEqual((output / f"{owner}.txt").read_text().splitlines(), [
                        "slimefun-research-import-v4", owner, f"pm-guide-issued={guide}",
                        "pm-id=-2147483648", "pm-id=2147483647", "pm-key=addon:kept/sub",
                        "pm-key=slimefun:sync_profile_replaced", "slimefun:cactus_armor", "slimefun:lumps",
                    ])

    def test_normalized_pm_unknown_research_rejects_invalid_keys_and_unreadable_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016f6464030af466e652265fa34"
            profile = root / f"{owner}.yml"
            for keys in (["addon:bad key"], ["addon:path\nslimefun:lumps"], ["addon:k", "addon:k"],
                         ["a:" + "x" * 511], ["Upper:case"], [45]):
                with self.subTest(keys=keys):
                    profile.write_text(yaml.safe_dump({"pm-snapshot-revision": 2, "pm-research-keys": keys}))
                    with self.assertRaisesRegex(ValueError, "PM-Sync"):
                        RESEARCH.collect(root, {})
            output = root / "import"
            with self.assertRaisesRegex(ValueError, "64 KiB"):
                RESEARCH.write_imports(output, {owner: {f"pm-key=addon:{i}" for i in range(5000)}})
            self.assertFalse((output / f"{owner}.txt").exists())

    def test_research_ids_follow_signed_paper_integers_and_preserve_shared_numbers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016f6464030af466e652265fa34"
            profile = root / f"{owner}.yml"
            catalog = root / "catalog.json"
            catalog.write_text(json.dumps({"format": 1, "researches": [
                {"id": "slimefun:lumps", "legacy_id": 8},
                {"id": "slimefun:portable_crafter", "legacy_id": 8},
                {"id": "addon:negative", "legacy_id": -1},
            ]}))
            keys = RESEARCH.read_research_ids(catalog)
            for numeric in ("8", "'8'", "'+008'"):
                with self.subTest(numeric=numeric):
                    profile.write_text(
                        f"researches:\n  {numeric}: false\n  '-1': true\n  -2147483648: true\n"
                        "  '2147483647': true\n  0: null\n"
                    )
                    records, unknown = RESEARCH.collect(root, keys)
                    self.assertEqual(records, {owner: {"slimefun:lumps", "slimefun:portable_crafter"}})
                    self.assertEqual(unknown, {-1, -2147483648, 2147483647})

    def test_research_ids_refuse_coercion_or_duplicate_grants(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profile = root / "341da016f6464030af466e652265fa34.yml"
            keys = {0: {"slimefun:walking_sticks"}, 1: {"slimefun:portable_crafter"}}
            for number in ("true", "false", "1.0", "1.9", "-0.5", "' 1'", "'0_1'", "023", "0x10",
                           "-2147483649", "'2147483648'"):
                with self.subTest(number=number):
                    profile.write_text(f"researches:\n  {number}: true\n")
                    with self.assertRaisesRegex(ValueError, "research ID"):
                        RESEARCH.collect(root, keys)
            for body in (
                "researches: {}\nresearches: {1: true}",
                "researches: {1: false, 1: true}",
                "researches: {1: true, '1': true}",
                "researches: {'+01': true, '1': false}",
                "pm-snapshot-revision: 1\npm-research-keys: []\npm-guide-issued: true\npm-guide-issued: false",
            ):
                with self.subTest(body=body):
                    profile.write_text(body)
                    with self.assertRaisesRegex(ValueError, "Duplicate"):
                        RESEARCH.collect(root, keys)

    def test_research_ids_in_the_catalog_reject_invalid_or_repeated_fields(self):
        with tempfile.TemporaryDirectory() as tmp:
            catalog = Path(tmp) / "catalog.json"
            for fields in ('"legacy_id": true', '"legacy_id": 1.0', '"legacy_id": 2147483648',
                           '"legacy_id": 8, "legacy_id": 1'):
                with self.subTest(fields=fields):
                    catalog.write_text('{"format":1,"researches":[{"id":"slimefun:lumps",' + fields + '}]}')
                    with self.assertRaises(ValueError):
                        RESEARCH.read_research_ids(catalog)

    def test_research_migration_keeps_disabled_stock_keys_and_unresolved_stock_numbers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            owner = "341da016-f646-4030-af46-6e652265fa34"
            profile = root / f"{owner}.yml"
            profile.write_text(yaml.safe_dump({
                "pm-snapshot-revision": 1, "pm-research-keys": ["slimefun:energy_connectors"],
                "researches": {269: False, 99999: True},
            }))
            records, unknown = RESEARCH.collect(root, {})
            self.assertFalse(unknown)
            player = owner.replace("-", "")
            self.assertEqual(records[player], {"slimefun:energy_connectors", "legacy:269", "pm-id=99999"})
            output = root / "import"
            RESEARCH.write_imports(output, records)
            self.assertEqual((output / f"{player}.txt").read_text().splitlines(), [
                "slimefun-research-import-v4", player, "pm-guide-issued=unknown",
                "legacy:269", "pm-id=99999", "slimefun:energy_connectors",
            ])
            # A registered addon owning this number makes it a foreign legacy
            # ID; the missing stock connector must not acquire its unlock.
            catalog = root / "catalog.json"
            catalog.write_text(json.dumps({"format": 1, "researches": [
                {"id": "addon:custom", "legacy_id": 269},
            ]}))
            records, unknown = RESEARCH.collect(root, RESEARCH.read_research_ids(catalog))
            self.assertEqual(records[player], {"slimefun:energy_connectors", "pm-id=99999"})
            self.assertEqual(unknown, {269})

    def test_workbench_switch_preserves_explicit_false_and_rejects_string_booleans(self):
        with tempfile.TemporaryDirectory() as tmp:
            items = Path(tmp) / "Items.yml"
            key = "can-be-used-in-workbenches"
            items.write_text(f"BATTERY:\n  {key}: true\nGOLD_4K:\n  {key}: false\n", encoding="utf-8")
            result = tomllib.loads(IMPORT.availability_fragment(items, None, IMPORT.WORLDS))
            self.assertEqual(result, {"item-settings": {"BATTERY": {key: True}, "GOLD_4K": {key: False}}})
            items.write_text(f"BATTERY:\n  {key}: 'false'\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "BATTERY[.]can-be-used-in-workbenches"):
                IMPORT.availability_fragment(items, None, IMPORT.WORLDS)

    def test_imports_paper_item_and_world_switches_under_distinct_settings(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            items = directory / "Items.yml"
            items.write_text("""\
CARGO_MANAGER:
  enabled: false
ENERGY_REGULATOR:
  enabled: true
  capacity: 256
PORTABLE_CRAFTER:
  hide-in-guide: true
""", encoding="utf-8")
            world = directory / "world-settings"
            world.mkdir()
            (world / "migrated.yml").write_text("""\
enabled: true
slimefun:
  enabled: false
  CARGO_NODE_OUTPUT: true
  CARGO_NODE_INPUT: false
another-addon:
  enabled: false
""", encoding="utf-8")
            (world / "world_the_end.yml").write_text("enabled: false\n", encoding="utf-8")
            mappings = {**IMPORT.WORLDS, "migrated": "test:creative"}
            fragment = IMPORT.availability_fragment(items, world, mappings)
            output = directory / "storage-import"
            IMPORT.publish(output, {}, availability=fragment)
            IMPORT.publish(output, {}, availability=fragment)
            self.assertEqual(tomllib.loads((output / "settings-item-availability.toml").read_text()), {
                "item-settings": {
                    "CARGO_MANAGER": {"enabled": False},
                    "ENERGY_REGULATOR": {"enabled": True},
                    "PORTABLE_CRAFTER": {"hide-in-guide": True},
                },
                "worlds": {
                    "test:creative": {
                        "enabled": True,
                        "slimefun-enabled": False,
                        "items": {"CARGO_NODE_INPUT": False, "CARGO_NODE_OUTPUT": True},
                    },
                    "minecraft:the_end": {"enabled": False},
                },
            })
            with self.assertRaisesRegex(ValueError, "Add --map-world migrated"):
                IMPORT.availability_fragment(items, world, IMPORT.WORLDS)
            (world / "migrated.yml").write_text('slimefun: {ENERGY_REGULATOR: "off"}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "slimefun.ENERGY_REGULATOR must be a boolean"):
                IMPORT.availability_fragment(items, world, mappings)

    def test_research_settings_preserve_global_gate_free_topics_and_disabled_costs(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            source = directory / "Researches.yml"
            source.write_text(
                "enable-researching: false\nslimefun:\n"
                "  cargo_basics: {enabled: true, cost: 0}\n"
                "  energy_connectors: {enabled: false, cost: -1}\n"
                "  with.dots: {cost: 2147483647}\naddon: {other: {cost: 1}}\n",
                encoding="utf-8",
            )
            fragment = IMPORT.research_fragment(source)
            dest = directory / "snapshot"
            IMPORT.publish(dest, {}, researches=fragment)
            IMPORT.publish(dest, {}, researches=fragment)
            data = tomllib.loads((dest / "settings-researches.toml").read_text())["researches"]
            self.assertEqual(data, {"enable-researching": False, "slimefun": {
                "cargo_basics": {"enabled": True, "cost": 0},
                "energy_connectors": {"enabled": False},
                "with.dots": {"cost": 2147483647},
            }})
            for value in ("-1", "2147483648", "true", "'2'"):
                source.write_text(f"slimefun: {{cargo_basics: {{cost: {value}}}}}")
                with self.assertRaisesRegex(ValueError, "cargo_basics.cost"):
                    IMPORT.research_fragment(source)
            source.write_text("enable-researching: 'no'")
            with self.assertRaisesRegex(ValueError, "enable-researching must be a boolean"):
                IMPORT.research_fragment(source)

    def test_machine_settings_survive_migration_with_per_tier_rules_and_original_lore(self):
        lore = ['&7保留 "充能" ⚡', "§c第二行", "", "§c第二行", "§7𠀀"]
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            items = directory / "Items.yml"
            data = {
                "ELECTRIC_GOLD_PAN_2": {"override-output-limit": True},
                "FREEZER": {"use-vanilla-ratios": True},
                "FREEZER_3": {"use-vanilla-ratios": False},
                "SOLAR_GENERATOR_4": {"other-dimensions-use-night-energy": True},
                "BOOK_BINDER": {"has-custom-max-level": True, "custom-max-level": 0},
                "PRODUCE_COLLECTOR": {"range": 32},
                "AUTO_DISENCHANTER_2": {"use-ignored-lores": True, "ignored-lores": lore},
                "AUTO_ENCHANTER": {"enchant-level-limit": 32767, "override-existing-enchants-lvl": True},
                "STAFF_ELEMENTAL_FIRE": {"allow-enchanting": False, "allow-disenchanting": True},
                "MY_ADDON_MACHINE": {"override-output-limit": True},
            }
            items.write_text(yaml.safe_dump(data, allow_unicode=True), encoding="utf-8")
            result = tomllib.loads(IMPORT.availability_fragment(items, None, IMPORT.WORLDS))
            self.assertEqual(result, {
                "electric-gold-pan-override-output-limit": [False, True, False],
                "freezer-use-vanilla-ratios": [True, False, False],
                "solar-generator-4": data["SOLAR_GENERATOR_4"],
                "book-binder": data["BOOK_BINDER"],
                "produce-collector": data["PRODUCE_COLLECTOR"],
                "enchantment-machines": {item: data[item] for item in ("AUTO_DISENCHANTER_2", "AUTO_ENCHANTER")},
                "item-settings": {"STAFF_ELEMENTAL_FIRE": data["STAFF_ELEMENTAL_FIRE"]},
            })
            for item, key, invalid in (("FREEZER_2", "use-vanilla-ratios", "false"),
                                       ("AUTO_DISENCHANTER", "ignored-lores", ["ok", 1]),
                                       ("PRODUCE_COLLECTOR", "range", True),
                                       ("AUTO_ENCHANTER_2", "enchant-level-limit", 32768)):
                with self.subTest(item=item, key=key):
                    items.write_text(yaml.safe_dump({item: {key: invalid}}), encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, f"{item}\\.{key}"):
                        IMPORT.availability_fragment(items, None, IMPORT.WORLDS)

    def test_machine_and_item_settings_keep_independent_rules_and_root_keys(self):
        with tempfile.TemporaryDirectory() as tmp:
            items = Path(tmp) / "Items.yml"
            data = {
                "INDUSTRIAL_MINER": {"can-mine-ancient-debris": True, "can-mine-deepslate-ores": False},
                "ADVANCED_INDUSTRIAL_MINER": {"can-mine-ancient-debris": False},
                "PROGRAMMABLE_ANDROID_MINER": {"reduced-block-updates": False,
                                               "trigger-event-for-generators": True},
                "ORE_CRUSHER": {"double-ores": False},
                "SMELTERY": {"fire-breaking-chance": 100},
                "CRUCIBLE": {"allow-water-in-nether": True},
                "BASIC_CIRCUIT_BOARD": {"drop-from-golems": False, "golem-drop-chance": 0},
                "BLOCK_PLACER": {"unplaceable-blocks": []},
                "ANCIENT_ALTAR": {"step-delay": 0},
                "INFUSED_HOPPER": {"radius": 3.25, "toggleable-with-redstone": True},
                "PORTABLE_TELEPORTER": {"teleportation-cost": 50},
                "CLIMBING_PICK": {"dual-wielding": False, "launch-amounts": {"STONE": 0, "SAND": 1.25}},
                "DURALUMIN_MULTI_TOOL": {"mode": {0: {"enabled": False}, "3": {"item": "GOLD_PAN"}}},
                "GOLD_PAN": {"enabled": True, "chance": {"FLINT": 7, "CLAY": 0}},
                "NETHER_GOLD_PAN": {"chance": {"GHAST_TEAR": 17}},
                "CHICKEN_JERKY": {"saturation-level": 0},
                "SWORD_OF_BEHEADING": {"chance": {"ZOMBIE": 67}},
                "SOLAR_HELMET": {"charge-amount": 0.125},
            }
            items.write_text(yaml.safe_dump(data), encoding="utf-8")
            result = tomllib.loads(IMPORT.availability_fragment(items, None, IMPORT.WORLDS))
            self.assertEqual(result, {
                "industrial-miner": data["INDUSTRIAL_MINER"],
                "advanced-industrial-miner": data["ADVANCED_INDUSTRIAL_MINER"],
                "miner-android": data["PROGRAMMABLE_ANDROID_MINER"],
                "double-ores": False, "fire-breaking-chance": 100, "crucible-allow-water-in-nether": True,
                "drop-from-golems": False, "golem-drop-chance": 0,
                "block-placer": data["BLOCK_PLACER"],
                "ancient-altar": data["ANCIENT_ALTAR"],
                "infused-hopper": data["INFUSED_HOPPER"],
                "portable-teleporter": data["PORTABLE_TELEPORTER"],
                "climbing-pick": data["CLIMBING_PICK"],
                "multi-tool": {"DURALUMIN_MULTI_TOOL": {"mode": {
                    "0": {"enabled": False}, "3": {"item": "GOLD_PAN"},
                }}},
                "items": {
                    "GOLD_PAN": {"chance": data["GOLD_PAN"]["chance"]},
                    "NETHER_GOLD_PAN": data["NETHER_GOLD_PAN"],
                    "CHICKEN_JERKY": data["CHICKEN_JERKY"],
                },
                "item-settings": {"GOLD_PAN": {"enabled": True}},
                "sword-of-beheading": data["SWORD_OF_BEHEADING"],
                "solar-helmet": data["SOLAR_HELMET"],
            })

    def test_multi_tool_actions_survive_export_including_unknown_and_disabled_slots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            config = root / "Items.yml"
            output = root / "import"
            actions = ["STAFF_ELEMENTAL_WATER", "PORTABLE_GEO_SCANNER", "PORTABLE_DUSTBIN",
                       "ENDER_BACKPACK", "MULTIMETER", "GPS_MARKER_TOOL", "SEISMIC_AXE",
                       "STAFF_ELEMENTAL_STORM", "TAPE_MEASURE", "PORTABLE_TELEPORTER",
                       "PICKAXE_OF_THE_SEEKER", "CLIMBING_PICK", "SCROLL_OF_DIMENSIONAL_TELEPOSITION"]
            modes = {str(i): {"item": action} for i, action in enumerate(actions[:6])}
            other = {"0": {"item": actions[6]}, "1": {"item": "MISSING_ADDON_ITEM"},
                     "2": {"enabled": False, "item": "LONG_FALL_BOOTS"}, "3": {"enabled": True}}
            more = {str(i): {"item": action} for i, action in enumerate(actions[7:11])}
            extras = {str(i): {"item": action} for i, action in enumerate(actions[11:])}
            tools = {"CARBONADO_MULTI_TOOL": {"mode": modes}, "STEEL_MULTI_TOOL": {"mode": other},
                     "SOLDER_MULTI_TOOL": {"mode": more}, "BILLON_MULTI_TOOL": {"mode": extras}}
            config.write_text(yaml.safe_dump(tools))
            run = subprocess.run([sys.executable, MODULE_PATH, snapshot, output, "--item-config", config],
                                 check=True, capture_output=True, text=True)
            fragment = tomllib.loads((output / "settings-item-availability.toml").read_text())
            self.assertEqual(fragment["multi-tool"], tools)
            self.assertIn("MISSING_ADDON_ITEM", run.stderr)
            for action in actions:
                self.assertNotIn(action, run.stderr)

    def test_multi_tool_import_reports_every_consuming_target_including_saved_disabled_slots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            config = root / "Items.yml"
            output = root / "import"
            tools = {}
            for tool, actions in {
                "STEEL_MULTI_TOOL": ["RAG", "BANDAGE", "SPLINT", "VITAMINS"],
                "CARBONADO_MULTI_TOOL": ["LUMBER_AXE", "INFERNAL_BONEMEAL", "FLASK_OF_KNOWLEDGE",
                                         "CHRISTMAS_PRESENT", "EASTER_EGG", "MAGIC_SUGAR"],
            }.items():
                tools[tool] = {"mode": {str(i): {"item": action} for i, action in enumerate(actions)}}
            tools["STEEL_MULTI_TOOL"]["mode"]["1"]["enabled"] = False
            config.write_text(yaml.safe_dump(tools))
            run = subprocess.run([sys.executable, MODULE_PATH, snapshot, output, "--item-config", config],
                                 check=True, capture_output=True, text=True)
            fragment = tomllib.loads((output / "settings-item-availability.toml").read_text())
            self.assertEqual(fragment["multi-tool"], tools)
            self.assertNotIn("unsupported Horizon action", run.stderr)
            self.assertNotIn("LUMBER_AXE", run.stderr)
            warnings = [line for line in run.stderr.splitlines() if "consume the multi-tool" in line]
            self.assertEqual(len(warnings), 9)
            for tool, data in tools.items():
                for slot, row in data["mode"].items():
                    if row["item"] == "LUMBER_AXE":
                        continue
                    warning, = (line for line in warnings if row["item"] in line)
                    self.assertIn(f"{tool}.mode.{slot}.item", warning)
                    self.assertEqual("even in creative" in warning, row["item"] == "FLASK_OF_KNOWLEDGE")

    def test_multi_tool_import_checks_storage_tome_and_same_slot_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            config = root / "Items.yml"
            output = root / "import"
            actions = {
                "DURALUMIN_MULTI_TOOL": ["FLASK_OF_KNOWLEDGE", "SMALL_BACKPACK", "MEDIUM_BACKPACK",
                                         "LARGE_BACKPACK"],
                "SOLDER_MULTI_TOOL": ["DURALUMIN_MULTI_TOOL", "WOVEN_BACKPACK", "GILDED_BACKPACK",
                                      "RADIANT_BACKPACK"],
                "BILLON_MULTI_TOOL": ["SOLDER_MULTI_TOOL", "BOUND_BACKPACK", "COOLER", "RESTORED_BACKPACK"],
                "STEEL_MULTI_TOOL": ["DAMASCUS_STEEL_MULTI_TOOL", "TOME_OF_KNOWLEDGE_SHARING"],
                "DAMASCUS_STEEL_MULTI_TOOL": ["STEEL_MULTI_TOOL"],
                "REINFORCED_ALLOY_MULTI_TOOL": ["BILLON_MULTI_TOOL", "STEEL_MULTI_TOOL"],
                "CARBONADO_MULTI_TOOL": ["CARBONADO_MULTI_TOOL", "REINFORCED_ALLOY_MULTI_TOOL",
                                         "BILLON_MULTI_TOOL", "PORTABLE_CRAFTER", "DURALUMIN_MULTI_TOOL"],
            }
            tools = {tool: {"mode": {str(i): {"item": action} for i, action in enumerate(rows)}}
                     for tool, rows in actions.items()}
            tools["STEEL_MULTI_TOOL"]["mode"]["1"]["enabled"] = False
            config.write_text(yaml.safe_dump(tools))
            run = subprocess.run([sys.executable, MODULE_PATH, snapshot, output, "--item-config", config],
                                 check=True, capture_output=True, text=True)
            fragment = tomllib.loads((output / "settings-item-availability.toml").read_text())
            self.assertEqual(fragment["multi-tool"], tools)
            self.assertNotIn("unsupported Horizon action", run.stderr)

            def warning(tool, slot):
                key = f"Items.yml.{tool}_MULTI_TOOL.mode.{slot}.item: "
                line, = (line for line in run.stderr.splitlines() if key in line)
                return line

            for tool in ("DURALUMIN", "SOLDER", "BILLON"):
                for slot in (1, 2, 3):
                    line = warning(tool, slot)
                    self.assertIn(actions[f"{tool}_MULTI_TOOL"][slot], line)
                    self.assertIn("ID: <ID>", line)
                    self.assertIn("UUID#number", line)
            for tool in ("STEEL", "CARBONADO"):
                self.assertIn("second lore line", warning(tool, 1))
                self.assertIn("outside creative", warning(tool, 1))
            for tool in ("STEEL", "DAMASCUS_STEEL", "CARBONADO"):
                self.assertIn("cycle", warning(tool, 0))
                self.assertIn("0.3 J", warning(tool, 0))
            self.assertIn("FLASK_OF_KNOWLEDGE", warning("REINFORCED_ALLOY", 0))
            self.assertIn("even in creative", warning("REINFORCED_ALLOY", 0))
            self.assertIn("COOLER", warning("CARBONADO", 2))
            self.assertIn("no slot 4", warning("CARBONADO", 4))
            self.assertNotIn("FLASK_OF_KNOWLEDGE", warning("CARBONADO", 4))

    def test_armor_intervals_reach_the_runtime_once_without_shadowing_the_solar_helmet(self):
        with tempfile.TemporaryDirectory() as tmp:
            config = Path(tmp) / "config.yml"
            for options in [
                {"armor-update-interval": 10, "rainbow-armor-update-interval": 3},
                {"armor-update-interval": 1},
                {"rainbow-armor-update-interval": 7},
                {"armor-update-interval": 0, "rainbow-armor-update-interval": 0, "radiation-update-interval": 0},
                {"armor-update-interval": -1, "rainbow-armor-update-interval": -2147483648},
                {"armor-update-interval": 2147483647, "rainbow-armor-update-interval": 2147483647},
            ]:
                with self.subTest(options=options):
                    config.write_text(yaml.safe_dump({"options": options}))
                    fragment = IMPORT.server_settings_fragment(config)
                    self.assertEqual(tomllib.loads(fragment), {"options": options})
                    combined = tomllib.loads(fragment + "\n[solar-helmet]\ncharge-amount = 0.125\n")
                    self.assertEqual(combined["solar-helmet"], {"charge-amount": 0.125})

    def test_server_config_fragments_keep_paper_clock_units_and_leave_sources_and_live_config_intact(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            items = root / "Items.yml"
            items_text = ("SOLAR_HELMET: {charge-amount: 0.125}\n"
                          "STEEL_MULTI_TOOL: {mode: {0: {enabled: false, item: LONG_FALL_BOOTS}}}\n")
            items.write_text(items_text)
            research = root / "Researches.yml"
            research.write_text("enable-researching: false\n")
            config = root / "config.yml"
            data = {
                "options": {
                    "chat-prefix": "&a旧服", "language": "zh-CN", "enable-translations": True,
                    "auto-detect-language": False, "legacy-ore-washer": True,
                    "legacy-dust-washer": True, "legacy-ore-grinder": False,
                    "armor-update-interval": 11, "rainbow-armor-update-interval": 7,
                    "enable-radiation": True, "radiation-update-interval": 3,
                    "radiation-grace-period": 15, "burn-players-when-radioactive": False,
                    "drop-excess-sf-give-items": True, "drop-block-creative": False,
                    "auto-update": True,
                },
                "guide": {"show-vanilla-recipes": False, "receive-on-first-join": False,
                          "show-hidden-item-groups-in-search": True},
                "researches": {"free-in-creative-mode": False, "enable-fireworks": False,
                               "disable-learning-animation": True},
                "research-ranks": ["新手", "&7老玩家"],
                "URID": {"enable-tickers": False, "custom-ticker-delay": 18, "info-delay": 200},
                "networks": {"max-size": 41, "cargo-ticker-delay": 2,
                             "enable-visualizer": False, "delete-excess-items": True},
                "talismans": {"use-actionbar": False},
                "player-sync": {"enabled": True, "server-id": "paper"},
            }
            original = yaml.safe_dump(data, allow_unicode=True)
            config.write_text(original, encoding="utf-8")
            live_config = root / "slimefun-server.toml"
            live = "[options]\nlanguage = \"en\"\n"
            live_config.write_text(live)
            output = root / "storage-import"
            command = [sys.executable, MODULE_PATH, snapshot, output, "--item-config", items,
                       "--research-config", research, "--server-config", config]
            for _ in range(2):
                run = subprocess.run(command, check=True, capture_output=True, text=True)
                self.assertIn("unsupported Horizon action 'LONG_FALL_BOOTS'", run.stderr)
            result = tomllib.loads((output / "settings-server.toml").read_text())
            self.assertEqual(result, {
                "legacy-ore-washer": True, "legacy-dust-washer": True, "legacy-ore-grinder": False,
                "research-ranks": data["research-ranks"],
                "options": {
                    "chat-prefix": "&a旧服", "language": "zh-CN", "enable-translations": True,
                    "auto-detect-language": False, "armor-update-interval": 11,
                    "rainbow-armor-update-interval": 7, "enable-radiation": True,
                    "radiation-update-interval": 3, "radiation-grace-period": 15,
                    "drop-excess-sf-give-items": True, "drop-block-creative": False,
                },
                "guide": data["guide"], "researches": data["researches"],
                "URID": {"enable-tickers": False, "custom-ticker-delay": 18},
                "networks": data["networks"], "talismans": data["talismans"],
            })
            self.assertEqual(tomllib.loads((output / "settings-item-availability.toml").read_text()), {
                "solar-helmet": {"charge-amount": 0.125},
                "multi-tool": {"STEEL_MULTI_TOOL": {"mode": {
                    "0": {"enabled": False, "item": "LONG_FALL_BOOTS"},
                }}},
            })
            self.assertEqual(tomllib.loads((output / "settings-researches.toml").read_text()),
                             {"researches": {"enable-researching": False}})
            self.assertEqual(config.read_text(encoding="utf-8"), original)
            self.assertEqual(items.read_text(), items_text)
            self.assertEqual(live_config.read_text(), live)
            (output / "settings-server.toml").write_text("# existing custom import\n")
            conflict = subprocess.run(command, capture_output=True, text=True)
            self.assertNotEqual(conflict.returncode, 0)
            self.assertIn("Existing import differs", conflict.stderr)
            self.assertEqual((output / "settings-server.toml").read_text(), "# existing custom import\n")

    def test_miner_generator_event_is_independent_of_the_reduced_updates_setting(self):
        with tempfile.TemporaryDirectory() as tmp:
            items = Path(tmp) / "Items.yml"
            for flags in ({"trigger-event-for-generators": True},
                          {"trigger-event-for-generators": False},
                          {"reduced-block-updates": True}):
                with self.subTest(flags=flags):
                    items.write_text(yaml.safe_dump({"PROGRAMMABLE_ANDROID_MINER": flags}), encoding="utf-8")
                    result = tomllib.loads(IMPORT.availability_fragment(items, None, IMPORT.WORLDS))
                    self.assertEqual(result, {"miner-android": flags})

    def test_invalid_behavior_settings_never_publish_partial_storage(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            snapshot = root / "snapshot"
            (snapshot / "stored-blocks").mkdir(parents=True)
            output = root / "storage-import"
            config = root / "paper.yml"
            for option, payload, diagnostic in (
                ("--server-config", {"options": {"armor-update-interval": -2147483649}}, "armor-update-interval"),
                ("--server-config", {"options": {"armor-update-interval": False}}, "armor-update-interval"),
                ("--server-config", {"options": {"rainbow-armor-update-interval": 0.5}}, "rainbow-armor"),
                ("--server-config", {"options": {"radiation-update-interval": -1}}, "radiation-update"),
                ("--server-config", {"options": {"radiation-update-interval": 107374182}}, "radiation-update"),
                ("--server-config", {"URID": {"info-delay": True}}, "info-delay"),
                ("--server-config", {"options": {"log-duplicate-block-entries": 1}}, "log-duplicate"),
                ("--server-config", {"options": {"armor-update-interval": 2147483648}}, "armor-update-interval"),
                ("--server-config", {"networks": {"max-size": False}}, "networks.max-size"),
                ("--server-config", {"guide": []}, "guide must be a mapping"),
                ("--item-config", {"INDUSTRIAL_MINER": {"can-mine-deepslate-ores": "false"}},
                 "INDUSTRIAL_MINER.can-mine-deepslate-ores"),
                ("--item-config", {"PROGRAMMABLE_ANDROID_MINER": {"trigger-event-for-generators": "true"}},
                 "PROGRAMMABLE_ANDROID_MINER.trigger-event-for-generators"),
                ("--item-config", {"INFUSED_HOPPER": {"radius": float("inf")}}, "INFUSED_HOPPER.radius"),
                ("--item-config", {"GOLD_PAN": {"chance": {"CLAY": -1}}}, "GOLD_PAN.chance.CLAY"),
                ("--item-config", {"BLOCK_PLACER": {"unplaceable-blocks": ["#NOT_A_MATERIAL"]}},
                 "BLOCK_PLACER.unplaceable-blocks"),
                ("--item-config", {"DURALUMIN_MULTI_TOOL": {"mode": {0: {}, "0": {}}}}, "repeated slot"),
                ("--item-config", {"CLIMBING_PICK": {"launch-amounts": {"STONE\n[guide]": 1}}},
                 "invalid material"),
            ):
                with self.subTest(payload=payload):
                    config.write_text(yaml.safe_dump(payload, sort_keys=False))
                    result = subprocess.run([sys.executable, MODULE_PATH, snapshot, output,
                                             option, config], capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(diagnostic, result.stderr)
                    self.assertFalse(output.exists())

    def test_imports_only_stock_geo_switches_without_removing_saved_reserves(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            resource_config = directory / "resources.yml"
            resource_config.write_text("""\
slimefun:
  oil:
    enabled: false
  nether_ice:
    enabled: true
addon:
  resource:
    enabled: false
""", encoding="utf8")
            settings = IMPORT.collect_geo_settings(resource_config)
            storage = directory / "storage-import"
            supplies = {("minecraft:overworld", -1, 1): {"slimefun-oil": 7}}
            IMPORT.publish(storage, {}, geo=supplies, geo_settings=settings)
            IMPORT.publish(storage, {}, geo=supplies, geo_settings=settings)
            self.assertEqual(tomllib.loads((storage / "settings-geo.toml").read_text()), {
                "geo-resources": {"oil": False, "nether_ice": True},
            })
            reserve = storage / "geo" / "minecraft:overworld".encode().hex() / "-1_1.toml"
            self.assertEqual(tomllib.loads(reserve.read_text())["slimefun-oil"], 7)
            resource_config.write_text('slimefun: {oil: {enabled: "false"}}', encoding="utf8")
            with self.assertRaisesRegex(ValueError, "slimefun.oil.enabled must be a boolean"):
                IMPORT.collect_geo_settings(resource_config)

    def test_mapped_world_environments_merge_with_switches_and_preserve_geo_reserves(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            source = directory / "snapshot"
            chunks = source / "stored-chunks"
            chunks.mkdir(parents=True)
            (chunks / "chunks.sfc").write_text(yaml.safe_dump({
                "resource;Chunk;-1;0": '{"slimefun-oil":"7"}',
                "pack;Chunk;-1;0": '{"slimefun-oil":"0"}',
            }))
            (source / "world-environments.yml").write_text(yaml.safe_dump({
                "format": 1,
                "worlds": {
                    "resource": "NORMAL", "pack": "CUSTOM", "world_nether": "NETHER",
                    "world_the_end": "THE_END", "newer": "MODDED", "unrelated": "NORMAL",
                },
            }))
            settings = directory / "world-settings"
            settings.mkdir()
            (settings / "resource.yml").write_text(
                "enabled: true\nslimefun: {OIL_PUMP: true}\n")
            backup = directory / "paper.zip"
            with ZipFile(backup, "w") as archive:
                archive.write(chunks / "chunks.sfc", "stored-chunks/chunks.sfc")
                archive.write(source / "world-environments.yml", "world-environments.yml")

            for snapshot, stock_settings in ((source, None), (backup, settings)):
                with self.subTest(snapshot=snapshot):
                    output = directory / f"import-{snapshot.stem}"
                    command = [sys.executable, MODULE_PATH, snapshot, output,
                               "--map-world", "resource=test:resource",
                               "--map-world", "pack=test:pack", "--map-world", "newer=test:newer"]
                    resource = {"geo-environment": "normal"}
                    if stock_settings is not None:
                        command.extend(("--world-settings", stock_settings))
                        resource.update({"enabled": True, "items": {"OIL_PUMP": True}})
                    subprocess.run(command, check=True, capture_output=True)
                    subprocess.run(command, check=True, capture_output=True)
                    fragment = (output / "settings-item-availability.toml").read_text()
                    self.assertEqual(tomllib.loads(fragment)["worlds"], {
                        "test:resource": resource,
                        "test:pack": {"geo-environment": "custom"},
                        "test:newer": {"geo-environment": "custom"},
                        "minecraft:the_nether": {"geo-environment": "nether"},
                        "minecraft:the_end": {"geo-environment": "the_end"},
                    })
                    for dimension, amount in (("test:resource", 7), ("test:pack", 0)):
                        reserve = output / "geo" / dimension.encode().hex() / "-1_0.toml"
                        self.assertEqual(tomllib.loads(reserve.read_text())["slimefun-oil"], amount)

    def test_bad_or_conflicting_world_environments_publish_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            source = directory / "snapshot"
            (source / "stored-chunks").mkdir(parents=True)
            environments = source / "world-environments.yml"
            output = directory / "storage-import"
            for metadata, diagnostic in (
                ("format: 2\nworlds: {resource: NORMAL}\n", "format 1"),
                ("format: 1\nworlds: {resource: false}\n", "Invalid Paper world environment"),
                ('format: 1\nworlds: {resource: "not a token"}\n', "Invalid Paper world environment"),
                ("format: 1\nworlds: {resource: NORMAL, resource: CUSTOM}\n",
                 "Duplicate YAML storage key"),
                ("format: 1\nworlds: {resource: NORMAL, pack: CUSTOM}\n",
                 "Multiple Paper world settings map to test:shared"),
            ):
                with self.subTest(metadata=metadata):
                    environments.write_text(metadata)
                    result = subprocess.run([sys.executable, MODULE_PATH, source, output,
                                             "--map-world", "resource=test:shared",
                                             "--map-world", "pack=test:shared"],
                                            capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(diagnostic, result.stderr)
                    self.assertFalse(output.exists())

    def test_stock_gold_pan_inventories_keep_slots_with_or_without_presets(self):
        fixture = (MODULE_PATH.parent / "paper-storage-export" / "fixtures"
                   / "paper-26.2-electric-gold-pan.sfi").read_text()
        older_fixture = fixture.split("\n", 1)[1]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            inventories = root / "stored-inventories"
            inventories.mkdir()
            archive = inventories / "world;770;112;132.sfi"
            archive.write_text(fixture)
            (inventories / "world;771;112;132.sfi").write_text(older_fixture)
            records = IMPORT.collect(root, IMPORT.WORLDS)
            output = root / "storage-import"
            IMPORT.publish(output, records)
            chunk = output / "minecraft:overworld".encode().hex() / "48_8.toml"
            current, old = tomllib.loads(chunk.read_text())["records"]
            self.assertEqual(current["position"], [770, 112, 132])
            self.assertEqual(current["paper_inventory"], fixture)
            self.assertEqual(current["inventory_preset"], "ELECTRIC_GOLD_PAN_2")
            self.assertEqual(old["position"], [771, 112, 132])
            self.assertEqual(old["paper_inventory"], older_fixture)
            self.assertNotIn("inventory_preset", old)
            for row in (current, old):
                self.assertNotIn("metadata", row)
                self.assertEqual(row["inventory_slots"], 1)
                self.assertEqual(row["paper_items"], [
                    {"slot": 19, "id": "minecraft:gravel", "data_version": 4903,
                     "count": 1, "components": {}},
                ])

    def test_appledouble_metadata_preserves_real_paper_files_in_directory_and_zip(self):
        fixture = (MODULE_PATH.parent / "paper-storage-export/fixtures/paper-26.2-electric-gold-pan.sfi").read_bytes()
        owner = "341da016-f646-4030-af46-6e652265fa34"
        originals = {
            "stored-blocks/world/ELECTRIC_GOLD_PAN_2.sfb":
                b"""world;770;112;132: '{"id":"ELECTRIC_GOLD_PAN_2"}'\n""",
            "stored-inventories/world;770;112;132.sfi": fixture,
            "universal-inventories/SHARED.sfi": fixture.replace(b"ELECTRIC_GOLD_PAN_2", b"SHARED"),
            f"Players/{owner}.yml": b"backpacks: {0: {size: 9}}\n",
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, backup = root / "paper", root / "paper.zip"
            files = {**originals, **{
                str(Path(name).with_name("._" + Path(name).name)): finder_metadata()
                for name in originals
            }}
            with ZipFile(backup, "w", compression=ZIP_DEFLATED) as archive:
                archive.writestr("__MACOSX/stored-inventories/._world;770;112;132.sfi", finder_metadata())
                for name, raw in reversed(files.items()):
                    file = source / name
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_bytes(raw)
                    archive.writestr(name, raw)
            before = backup.read_bytes()
            output = root / "out"
            for path in (source, backup):
                result = subprocess.run([sys.executable, MODULE_PATH, path, output],
                                        check=True, text=True, capture_output=True)
                self.assertIn("AppleDouble", result.stderr)
                self.assertEqual(tomllib.loads((output / "index.toml").read_text()), {
                    "format": 1, "blocks": 1, "inventories": 1, "chunks": 1,
                    "universal_inventories": 1, "backpacks": 1,
                })
                bucket = output / "minecraft:overworld".encode().hex() / "48_8.toml"
                row, = tomllib.loads(bucket.read_text())["records"]
                self.assertEqual(row["metadata"]["id"], "ELECTRIC_GOLD_PAN_2")
                self.assertEqual(row["paper_inventory"], fixture.decode())
                self.assertEqual(row["paper_items"], [
                    {"slot": 19, "id": "minecraft:gravel", "count": 1, "data_version": 4903, "components": {}},
                ])
            self.assertEqual(backup.read_bytes(), before)
            self.assertEqual({str(f.relative_to(source)): f.read_bytes() for f in source.rglob("*") if f.is_file()}, files)

    def test_a_dot_underscore_world_menu_still_needs_its_own_mapping(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp)
            menus = source / "stored-inventories"
            menus.mkdir()
            (menus / "world;1;2;3.sfi").write_text("preset: ELECTRIC_FURNACE\n")
            (menus / "._world;1;2;3.sfi").write_text("preset: ELECTRIC_GOLD_PAN_2\n")
            with self.assertRaisesRegex(ValueError, "Add --map-world"):
                IMPORT.collect(source, IMPORT.WORLDS)
            records = IMPORT.collect(source, {**IMPORT.WORLDS, "._world": "other:world"})
            self.assertEqual(records["other:world", (1, 2, 3)]["inventory_preset"], "ELECTRIC_GOLD_PAN_2")
            self.assertEqual(records["minecraft:overworld", (1, 2, 3)]["inventory_preset"], "ELECTRIC_FURNACE")

    def test_missing_or_corrupt_appledouble_pairs_do_not_publish_a_partial_import(self):
        marker = finder_metadata()
        good = b"preset: ELECTRIC_FURNACE\n"
        for name, main, sidecar in [
                ("missing", None, marker), ("short", good, marker[:8]),
                ("version", good, marker[:4] + bytes(4) + marker[8:]),
                ("overlap", good, marker[:30] + bytes(4) + marker[34:]),
                ("truncated", good, marker[:-1]), ("damaged-main", b"19: [", marker)]:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                backup, output = root / "paper.zip", root / "out"
                with ZipFile(backup, "w") as archive:
                    archive.writestr("stored-inventories/world;0;0;0.sfi", good)
                    if main is not None:
                        archive.writestr("stored-inventories/world;1;2;3.sfi", main)
                    archive.writestr("stored-inventories/._world;1;2;3.sfi", sidecar)
                result = subprocess.run([sys.executable, MODULE_PATH, backup, output], capture_output=True, text=True)
                self.assertEqual(result.returncode, 2)
                self.assertIn("world;1;2;3.sfi", result.stderr)
                self.assertFalse(output.exists())

    def test_player_metadata_needs_an_original_and_still_obeys_backup_checks(self):
        owner = "341da016-f646-4030-af46-6e652265fa34.yml"
        metadata = "Players/._" + owner
        for path, raw, original, link, error in [
                (metadata, finder_metadata(), False, False, "needs the original"),
                (metadata, b"backpacks: {}", True, False, "not AppleDouble"),
                (metadata, finder_metadata(), True, True, "Nonregular file"),
                ("__MACOSX/../" + metadata, finder_metadata(), True, False, "Invalid path")]:
            with self.subTest(error=error), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                backup = root / "paper.zip"
                with ZipFile(backup, "w") as archive:
                    if original:
                        archive.writestr("Players/" + owner, "backpacks: {}\n")
                    entry = ZipInfo(path)
                    if link:
                        entry.external_attr = 0o120777 << 16
                    archive.writestr(entry, raw)
                with self.assertRaisesRegex(ValueError, error):
                    with IMPORT.paper_snapshot(backup) as snapshot:
                        IMPORT.collect_backpacks(snapshot)

    def test_imports_the_paper_backup_zip_with_authoritative_profiles_twice(self):
        owner = "341da016-f646-4030-af46-6e652265fa34"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profiles = root / "Players"
            profiles.mkdir()
            file = profiles / f"{owner}.yml"
            file.write_text(yaml.safe_dump({
                "pm-snapshot-revision": 18,
                "pm-research-keys": ["addon:research", "slimefun:lumps"],
                "researches": {31: True},
                "backpacks": {"14": {"size": 9, "contents": {"7": {
                    "==": "org.bukkit.inventory.ItemStack", "schema_version": 1,
                    "id": "minecraft:diamond", "DataVersion": 5013, "count": 3,
                    "components": {"minecraft:custom_data": '{example:"kept"}'},
                }}}},
            }))
            zipped = root / "paper.zip"
            with ZipFile(zipped, "w", compression=ZIP_DEFLATED) as archive:
                archive.writestr("stored-blocks/world/CARGO_NODE_INPUT.sfb", yaml.safe_dump({
                    "world;3;64;8": '{"id":"CARGO_NODE_INPUT"}',
                }))
                archive.writestr("stored-inventories/world;3;64;8.sfi", "preset: CARGO_NODE_INPUT\n")
                archive.writestr("stored-chunks/chunks.sfc", yaml.safe_dump({
                    "world;Chunk;0;0": '{"slimefun-oil":"0"}',
                }))
            archive_original = zipped.read_bytes()
            destination = root / "storage-import"
            command = [sys.executable, MODULE_PATH, zipped, destination, "--player-profiles", profiles]
            subprocess.run(command, check=True, capture_output=True)
            subprocess.run(command, check=True, capture_output=True)
            self.assertEqual(zipped.read_bytes(), archive_original)
            self.assertFalse((destination / "settings-item-availability.toml").exists())
            self.assertEqual(tomllib.loads((destination / "index.toml").read_text()), {
                "format": 1, "blocks": 1, "inventories": 1, "chunks": 1, "backpacks": 1,
                "geo_chunks": 1, "oil_reserves": 1,
            })
            converted = tomllib.loads((destination / "backpacks" / (owner.replace("-", "") + ".toml")).read_text())
            self.assertEqual(converted["paper_profile"], file.read_text())
            stack = converted["backpacks"][0]["paper_items"][0]
            self.assertEqual((stack["slot"], stack["count"]), (7, 3))
            research, unknown = RESEARCH.collect(profiles, {3: {"slimefun:lumps"}, 31: {"slimefun:cactus_armor"}})
            self.assertFalse(unknown)
            self.assertEqual(research, {owner.replace("-", ""): {
                "slimefun:lumps", "slimefun:cactus_armor", "pm-key=addon:research",
            }})
            research_output = root / "research-import"
            RESEARCH.write_imports(research_output, research)
            RESEARCH.write_imports(research_output, research)
            player_key = owner.replace("-", "")
            research_file = research_output / f"{player_key}.txt"
            old = research_file.read_bytes()
            another = "0" * 32
            with self.assertRaisesRegex(ValueError, "Existing research import differs"):
                RESEARCH.write_imports(research_output, {
                    another: {"slimefun:lumps"}, player_key: {"slimefun:lumps"},
                })
            self.assertFalse((research_output / f"{another}.txt").exists())
            self.assertEqual(research_file.read_bytes(), old)

    def test_zipped_export_keeps_player_backpacks_and_empty_profiles_like_a_directory(self):
        owner = "341da016-f646-4030-af46-6e652265fa34"
        empty = "ff5bf3245cab475dacb4f7ac7e870658"
        profile = yaml.safe_dump({"backpacks": {"1": {"size": 9, "contents": {"8": {
            "==": IMPORT.PAPER_ITEM_CLASS, "schema_version": 1,
            "id": "minecraft:diamond", "DataVersion": 5013, "count": 3,
        }}}}})
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            zipped = root / "snapshot.zip"
            output = root / "storage-import"
            for with_blocks in (True, False):
                with self.subTest(with_blocks=with_blocks):
                    with ZipFile(zipped, "w", compression=ZIP_DEFLATED) as archive:
                        if with_blocks:
                            archive.writestr("stored-blocks/world/OUTPUT_CHEST.sfb", yaml.safe_dump({
                                "world;1;64;2": '{"id":"OUTPUT_CHEST"}',
                            }))
                        archive.writestr(f"Players/{owner}.yml", profile)
                        archive.writestr(f"Players/{empty}.yml", "backpacks: {}\n")
                        archive.writestr("Players/notes.yml", "unrelated")
                    original = zipped.read_bytes()
                    destination = output / str(with_blocks)
                    result = subprocess.run([sys.executable, MODULE_PATH, zipped, destination],
                                            capture_output=True, text=True)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(zipped.read_bytes(), original)
                    archived = {file.stem: tomllib.loads(file.read_text())
                                for file in (destination / "backpacks").glob("*.toml")}
                    key = owner.replace("-", "")
                    self.assertEqual(set(archived), {key, empty})
                    self.assertEqual(archived[empty]["backpacks"], [])
                    self.assertEqual(archived[key]["paper_profile"], profile)
                    stack = archived[key]["backpacks"][0]["paper_items"][0]
                    self.assertEqual((stack["slot"], stack["count"]), (8, 3))
                    override = root / "Players"
                    override.mkdir(exist_ok=True)
                    (override / f"{owner}.yml").write_text("backpacks: {}\n")
                    replacement = destination.with_name(destination.name + "-override")
                    subprocess.run([sys.executable, MODULE_PATH, zipped, replacement,
                                    "--player-profiles", override], check=True, capture_output=True)
                    files = list((replacement / "backpacks").glob("*.toml"))
                    self.assertEqual([file.stem for file in files], [key])
                    self.assertEqual(tomllib.loads(files[0].read_text())["backpacks"], [])

    def test_a_paper_backup_with_an_escaping_entry_publishes_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            zipped = root / "paper.zip"
            with ZipFile(zipped, "w") as archive:
                archive.writestr("stored-inventories/world;3;64;8.sfi", "preset: CARGO_NODE_INPUT\n")
                archive.writestr("../bad.sfi", "ignore")
            output = root / "storage-import"
            result = subprocess.run([sys.executable, MODULE_PATH, zipped, output], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Invalid path in Paper backup", result.stderr)
            self.assertFalse(output.exists())

    def test_backpack_archive_preserves_source_and_refuses_ambiguous_numeric_aliases(self):
        owner = "341da016-f646-4030-af46-6e652265fa34"
        original = """backpacks:
  3:
    size: 9
  '3':
    size: 18
  '4':
    size: 9
    contents:
      invalid_slot: null
  '5':
    size: 54
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profiles = root / "Players"
            profiles.mkdir()
            source = profiles / f"{owner}.yml"
            source.write_text(original)
            archive = IMPORT.collect_backpacks(root)
            output = root / "storage-import"
            IMPORT.publish(output, {}, players=archive)
            IMPORT.publish(output, {}, players=archive)
            destination = output / "backpacks" / (owner.replace("-", "") + ".toml")
            profile = tomllib.loads(destination.read_text())
            self.assertEqual(source.read_text(), original)
            self.assertEqual(profile["paper_profile"], original)
            self.assertIn("Repeated backpack ID '3'.", profile["paper_profile_issues"])
            self.assertEqual([record["id"] for record in profile["backpacks"]], [4, 5])
            self.assertEqual(profile["backpacks"][0]["paper_item_issues"],
                             ["Invalid backpack inventory slot 'invalid_slot'."])

    def test_backpack_ids_and_contents_use_original_yaml_keys(self):
        owner = "341da016-f646-4030-af46-6e652265fa34"
        stack = ("{==: org.bukkit.inventory.ItemStack, schema_version: 1, "
                 "DataVersion: 4903, id: minecraft:diamond, count: 3}")
        raw = f"""pm-snapshot-revision: 4
pm-guide-issued: true
backpacks:
  023: {{size: 9}}
  0x2A: {{size: 9}}
  +7: {{size: 9}}
  2147483648: {{size: 9}}
  4: {{size: 9}}
  4: {{size: 18}}
  '19':
    size: 27
    contents:
      023: {stack}
      0x13: {stack}
      +19: {stack}
      9: {stack}
      '9': null
      10: {stack}
      10: null
      27: null
      26: {stack}
  2147483647: {{size: 9, contents: {{0: null, '8': {stack}}}}}
""".replace("\n", "\r\n").encode()
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            profiles = root / "source" / "Players"
            profiles.mkdir(parents=True)
            source = profiles / f"{owner}.yml"
            source.write_bytes(raw)
            output = root / "out"
            with self.assertRaisesRegex(ValueError, "Invalid backpack ID '023'"):
                IMPORT.collect_backpacks(root / "source")
            # Unmarked Paper profiles retain diagnostics and the exact original YAML.
            raw = raw[raw.index(b"backpacks:"):]
            source.write_bytes(raw)
            subprocess.run([sys.executable, MODULE_PATH, root / "source", output],
                           check=True, capture_output=True, text=True)
            path = output / "backpacks" / f"{owner.replace('-', '')}.toml"
            profile = tomllib.loads(path.read_text())
            self.assertEqual(source.read_bytes(), raw)
            self.assertEqual(profile["paper_profile"].encode(), raw)
            self.assertEqual([record["id"] for record in profile["backpacks"]], [19, 2147483647])
            self.assertEqual(len(profile["paper_profile_issues"]), 5)
            first, last = profile["backpacks"]
            self.assertEqual(len(first["paper_item_issues"]), 6)
            self.assertEqual([item["slot"] for item in first["paper_items"]], [26])
            self.assertEqual([item["slot"] for item in last["paper_items"]], [8])
            self.assertEqual(last["paper_items"][0]["count"], 3)

    def test_universal_inventory_slot_aliases_do_not_move_or_replace_items(self):
        stack = ("{==: org.bukkit.inventory.ItemStack, schema_version: 1, "
                 "DataVersion: 4903, id: minecraft:diamond, count: 3}")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            menus = root / "universal-inventories"
            menus.mkdir()
            file = menus / "TEST.sfi"
            for invalid in ("023", "+19", "0x13", "19.0", "'019'", "-1", "54", "unknown"):
                with self.subTest(invalid=invalid):
                    raw = (f"preset: TEST\r\n{invalid}: {stack}\r\n'0': null\r\n"
                           f"1: {stack}\r\n'1': null\r\n53: {stack}\r\n")
                    file.write_bytes(raw.encode())
                    row = IMPORT.collect_universal(root)["TEST"]
                    self.assertEqual(row["inventory"], raw)
                    self.assertEqual(row["paper_slots"], [0, 53])
                    self.assertEqual([item["slot"] for item in row["paper_items"]], [53])
                    self.assertEqual(len(row["paper_item_issues"]), 2)
            file.write_text("preset: OTHER\npreset: TEST\n")
            with self.assertRaisesRegex(ValueError, "Duplicate YAML storage key"):
                IMPORT.collect_universal(root)

    def test_universal_inventory_uses_the_declared_paper_preset_after_a_rename(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "source"
            menus = source / "universal-inventories"
            menus.mkdir(parents=True)
            file = menus / "previous-name.sfi"
            preset = "Shared_库存"
            raw = (f"preset: {preset}\r\n'0': null\r\n"
                   "53: {==: org.bukkit.inventory.ItemStack, schema_version: 1, "
                   "DataVersion: 4903, id: minecraft:diamond, count: 3}\r\n")
            file.write_bytes(raw.encode())
            archive = root / "snapshot.zip"
            with ZipFile(archive, "w", ZIP_DEFLATED) as backup:
                backup.write(file, file.relative_to(source))
            output = root / "output"
            # The archive must resolve to exactly the same snapshot as the directory.
            for input_path in (source, archive):
                result = subprocess.run([sys.executable, MODULE_PATH, input_path, output],
                                        check=True, capture_output=True, text=True)
                archived = output / "universal" / (preset.encode().hex() + ".toml")
                self.assertEqual(list(archived.parent.iterdir()), [archived])
                self.assertIn(file.name, result.stderr)
                self.assertIn(preset, result.stderr)
                row = tomllib.loads(archived.read_text())
                self.assertEqual((row["preset"], row["inventory_preset"]), (preset, preset))
                self.assertEqual((row["paper_filename"], row["paper_inventory"]), (file.name, raw))
                self.assertEqual(row["paper_slots"], [0, 53])
                self.assertEqual(row["inventory_slots"], 1)
                self.assertEqual(row["paper_items"], [
                    {"slot": 53, "data_version": 4903, "id": "minecraft:diamond",
                     "count": 3, "components": {}},
                ])
                self.assertNotIn("paper_item_issues", row)
            self.assertEqual(file.read_bytes(), raw.encode())

    def test_swapped_universal_file_names_keep_diagnostics_with_their_presets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "source"
            menus = source / "universal-inventories"
            menus.mkdir(parents=True)
            (menus / "A.sfi").write_text("preset: B\n19: null\n023: null\n")
            (menus / "B.sfi").write_text("preset: A\n53: null\n")
            output = root / "output"
            result = subprocess.run([sys.executable, MODULE_PATH, source, output],
                                    check=True, capture_output=True, text=True)
            for name in ("A.sfi", "B.sfi"):
                self.assertIn(name, result.stderr)
            a, b = [tomllib.loads((output / "universal" / (preset.encode().hex() + ".toml")).read_text())
                    for preset in ("A", "B")]
            self.assertEqual((a["paper_filename"], a["paper_slots"]), ("B.sfi", [53]))
            self.assertEqual((b["paper_filename"], b["paper_slots"]), ("A.sfi", [19]))
            self.assertNotIn("paper_item_issues", a)
            self.assertIn("023", b["paper_item_issues"][0])

    def test_conflicting_universal_presets_never_publish_two_copies_or_pick_a_winner(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "source"
            menus = source / "universal-inventories"
            menus.mkdir(parents=True)
            first = menus / "FIRST.sfi"
            first.write_text("preset: SHARED\n1: null\n")
            for name in ("SHARED.sfi", "ANOTHER.sfi"):
                with self.subTest(name=name):
                    output = root / ("output-" + name)
                    other = menus / name
                    other.write_text("preset: SHARED\n2: null\n")
                    result = subprocess.run([sys.executable, MODULE_PATH, source, output],
                                            capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("SHARED", result.stderr)
                    self.assertIn(first.name, result.stderr)
                    self.assertIn(other.name, result.stderr)
                    self.assertFalse(output.exists())
                    other.unlink()

    def test_unusable_universal_presets_are_archived_without_inventing_an_identity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            menus = root / "universal-inventories"
            menus.mkdir()
            file = menus / "TEST.sfi"
            for invalid in (None, False, "", " ", "库" * 41, "test\nmenu", "test\x7fmenu"):
                with self.subTest(invalid=invalid):
                    raw = yaml.safe_dump({} if invalid is None else {"preset": invalid})
                    file.write_text(raw)
                    row = IMPORT.collect_universal(root)["TEST"]
                    self.assertEqual(row["inventory"], raw)
                    self.assertTrue(row["paper_item_issues"])

    def test_machine_and_cargo_primitive_metadata_from_paper_zip(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            zipped = root / "paper.zip"
            with ZipFile(zipped, "w", compression=ZIP_DEFLATED) as archive:
                archive.writestr("stored-blocks/world/IRON_GOLEM_ASSEMBLER.sfb", yaml.safe_dump({
                    "world;1;64;2": ('{"id":"IRON_GOLEM_ASSEMBLER","energy-charge":37,'
                                     '"enabled":false,"offset":2.50,"addon":9007199254740993,'
                                     '"scale":1.2300e+4}'),
                }))
                archive.writestr("stored-blocks/world/CARGO_NODE_INPUT.sfb", yaml.safe_dump({
                    "world;2;64;2": '{"id":"CARGO_NODE_INPUT","frequency":15,"filter-lore":true}',
                }))
            original = zipped.read_bytes()
            output = root / "storage-import"
            for _ in range(2):
                result = subprocess.run([sys.executable, MODULE_PATH, zipped, output],
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(zipped.read_bytes(), original)
            file = output / "minecraft:overworld".encode().hex() / "0_0.toml"
            assembler, cargo = tomllib.loads(file.read_text())["records"]
            self.assertEqual(assembler["metadata"], {
                "id": "IRON_GOLEM_ASSEMBLER", "energy-charge": "37", "enabled": "false",
                "offset": "2.50", "addon": "9007199254740993", "scale": "1.2300e+4",
            })
            self.assertEqual(cargo["metadata"], {
                "id": "CARGO_NODE_INPUT", "frequency": "15", "filter-lore": "true",
            })

    def test_rejects_invalid_machine_ids_and_structured_or_duplicate_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            blocks = root / "stored-blocks" / "world"
            blocks.mkdir(parents=True)
            for raw in ('{"id":12}', '{"id":true}', '{"id":"TEST","key":[1,2]}',
                        '{"id":"TEST","key":{}}', '{"id":"TEST","key":NaN}',
                        '{"id":"TEST","key":true,"key":false}'):
                with self.subTest(raw=raw):
                    (blocks / "TEST.sfb").write_text(yaml.safe_dump({"world;1;64;2": raw}))
                    with self.assertRaises(ValueError):
                        IMPORT.collect(root, IMPORT.WORLDS)

    def test_numeric_paper_geo_supplies_include_depleted_chunks(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            chunks = root / "stored-chunks"
            chunks.mkdir()
            file = chunks / "chunks.sfc"
            file.write_text(yaml.safe_dump({
                "world;Chunk;-1;2": '{"slimefun-oil":0,"slimefun-uranium":13,"slimefun-salt":"7"}',
            }))
            self.assertEqual(IMPORT.collect_geo(root, IMPORT.WORLDS), {
                ("minecraft:overworld", -1, 2): {
                    "slimefun-oil": 0, "slimefun-uranium": 13, "slimefun-salt": 7,
                },
            })
            for raw in ("false", "true", "-1", "2147483648", "0.0", "1e1"):
                with self.subTest(raw=raw):
                    file.write_text(yaml.safe_dump({"world;Chunk;-1;2": '{"slimefun-oil":' + raw + '}'}))
                    with self.assertRaisesRegex(ValueError, "Invalid Paper GEO supply"):
                        IMPORT.collect_geo(root, IMPORT.WORLDS)

    def test_archives_partial_and_depleted_paper_geo_reserves(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "paper"
            chunks = source / "stored-chunks"
            chunks.mkdir(parents=True)
            file = chunks / "chunks.sfc"
            file.write_text(yaml.safe_dump({
                "survival;Chunk;-1;-2": ('{"slimefun-oil":"0","slimefun-salt":"2",'
                                         '"slimefun-nether_ice":"45","slimefun-uranium":"0"}'),
                "survival;Chunk;1;-2": '{"slimefun-oil":"79"}',
                "survival;Chunk;0;0": '{"slimefun-salt":"1"}',
            }))
            dimension = "example:survival"
            reserves = IMPORT.collect_geo(source, {"survival": dimension})
            self.assertEqual(reserves, {
                (dimension, -1, -2): {"slimefun-oil": 0, "slimefun-salt": 2,
                                      "slimefun-nether_ice": 45, "slimefun-uranium": 0},
                (dimension, 1, -2): {"slimefun-oil": 79},
                (dimension, 0, 0): {"slimefun-salt": 1},
            })
            output = root / "archive"
            IMPORT.publish(output, {}, geo=reserves)
            archived = output / "geo" / dimension.encode().hex() / "-1_-2.toml"
            self.assertEqual(tomllib.loads(archived.read_text()), {
                "format": 1, "dimension": dimension, "chunk": [-1, -2],
                "slimefun-oil": 0, "slimefun-salt": 2,
                "slimefun-nether_ice": 45, "slimefun-uranium": 0,
            })
            index = tomllib.loads((output / "index.toml").read_text())
            self.assertEqual(index["oil_reserves"], 2)
            self.assertEqual(index["geo_chunks"], 3)
            for invalid in ('-1', '2147483648', '002'):
                file.write_text(yaml.safe_dump({
                    "survival;Chunk;-1;-2": f'{{"slimefun-nether_ice":"{invalid}"}}',
                }))
                with self.assertRaisesRegex(ValueError, "Invalid Paper GEO supply"):
                    IMPORT.collect_geo(source, {"survival": dimension})

    def test_archives_paper_metadata_and_inventory_without_overwriting(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paper = root / "paper"
            blocks = paper / "stored-blocks" / "survival"
            inventory = paper / "stored-inventories"
            blocks.mkdir(parents=True)
            inventory.mkdir()
            payload = {
                "id": "CARGO_NODE_OUTPUT_ADVANCED",
                "frequency": "15",
                "opaque": "utf-8 😀 and DEL\x7f",
                "nullable": None,
            }
            source_text = yaml.safe_dump({
                "survival;-1;72;-17": json.dumps(payload),
                "survival;0;72;0": json.dumps({"id": "OUTPUT_CHEST"}),
            })
            block_file = blocks / "component.sfb"
            block_file.write_text(source_text)
            original_inventory = (
                "preset: CARGO_NODE_OUTPUT_ADVANCED\r\n"
                "0:\r\n  ==: org.bukkit.inventory.ItemStack\r\n"
                "  type: STONE\r\n  amount: 24\r\n"
            )
            paper_inventory = inventory / "survival;-1;72;-17.sfi"
            paper_inventory.write_bytes(original_inventory.encode())
            dimension = "example:side/world"
            records = IMPORT.collect(paper, {"survival": dimension})
            output = root / "storage-import"
            IMPORT.publish(output, records)
            IMPORT.publish(output, records)

            chunk = output / dimension.encode().hex() / "-1_-2.toml"
            row = tomllib.loads(chunk.read_text())["records"][0]
            self.assertEqual(row["position"], [-1, 72, -17])
            self.assertEqual(row["inventory_slots"], 1)
            self.assertEqual(row["paper_inventory"], original_inventory)
            self.assertEqual(row["inventory_preset"], "CARGO_NODE_OUTPUT_ADVANCED")
            self.assertEqual(row["paper_items"], [])
            self.assertRegex(row["paper_item_issues"][0], r"Slot 0: resave this legacy item")
            self.assertEqual(row["null_metadata_keys"], ["nullable"])
            self.assertEqual(row["metadata"], {
                key: value for key, value in payload.items() if value is not None
            })
            self.assertEqual(tomllib.loads((output / "index.toml").read_text()),
                             {"format": 1, "blocks": 2, "inventories": 1, "chunks": 2})
            with self.assertRaisesRegex(ValueError, "Existing import differs"):
                IMPORT.publish(output, {})
            self.assertEqual(block_file.read_text(), source_text)
            self.assertEqual(paper_inventory.read_bytes(), original_inventory.encode())
            self.assertEqual(tomllib.loads(chunk.read_text())["records"][0], row)

    def test_paper_duplicate_mode_preserves_first_block_inventory_and_conflict_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = root / "world.zip"
            config = root / "config.yml"
            output = root / "output"
            key = "world;-1;64;7"
            with ZipFile(archive, "w") as backup:
                for name in ["LAST", "FIRST"]:
                    raw = json.dumps({"id": name, "owner": name.lower()})
                    backup.writestr(f"stored-blocks/world/{name}.sfb", yaml.safe_dump({key: raw}))
                backup.writestr(f"stored-inventories/{key}.sfi", "preset: FIRST\n")
            command = [sys.executable, MODULE_PATH, archive, output, "--server-config", config]
            config.write_text("options: {log-duplicate-block-entries: true}\n")
            strict = subprocess.run(command, text=True, capture_output=True)
            self.assertNotEqual(strict.returncode, 0)
            self.assertFalse(output.exists())
            for enabled in [True, False]:
                config.write_text(yaml.safe_dump({"options": {"log-duplicate-block-entries": enabled}}))
                result = subprocess.run([*command, "--duplicate-blocks", "first"], check=True,
                                        text=True, capture_output=True)
                self.assertEqual("'LAST' -> 'FIRST'" in result.stderr, enabled)
                row, = tomllib.loads((output / "minecraft:overworld".encode().hex()
                                      / "-1_0.toml").read_text())["records"]
                self.assertEqual(row["metadata"], {"id": "FIRST", "owner": "first"})
                self.assertEqual(row["inventory_preset"], "FIRST")
                self.assertFalse((output / "settings-server.toml").exists())
                conflict, = json.loads((output / "duplicate-blocks.json").read_text())
                self.assertEqual(conflict["location"], key)
                self.assertEqual(conflict["kept"], "FIRST.sfb")
                self.assertEqual(conflict["ignored"], "LAST.sfb")
                self.assertEqual(json.loads(conflict["raw"]), {"id": "LAST", "owner": "last"})

    def test_first_block_policy_cannot_merge_worlds_or_hide_broken_metadata(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            blocks = root / "stored-blocks"
            worlds = {**IMPORT.WORLDS, "survival": "minecraft:overworld"}
            for world in ["world", "survival"]:
                (blocks / world).mkdir(parents=True)
                key = f"{world};1;64;7"
                (blocks / world / "A.sfb").write_text(yaml.safe_dump({key: '{"id":"A"}'}))
            with self.assertRaisesRegex(ValueError, "different Paper worlds"):
                IMPORT.collect(root, worlds, duplicate_blocks="first")
            (blocks / "survival/A.sfb").unlink()
            inventories = root / "stored-inventories"
            inventories.mkdir()
            menu = inventories / "survival;1;64;7.sfi"
            menu.write_text("preset: A\n")
            with self.assertRaisesRegex(ValueError, "different Paper worlds"):
                IMPORT.collect(root, worlds, duplicate_blocks="first")
            menu.unlink()
            (blocks / "world/B.sfb").write_text(yaml.safe_dump({"world;1;64;7": '{"id":1}'}))
            with self.assertRaisesRegex(ValueError, "has no Slimefun ID"):
                IMPORT.collect(root, worlds, duplicate_blocks="first")

    def test_duplicate_block_cannot_inherit_a_different_machines_menu(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            blocks = root / "source/stored-blocks/world"
            menus = root / "source/stored-inventories"
            blocks.mkdir(parents=True)
            menus.mkdir()
            key = "world;8;64;-1"
            for machine in ("ELECTRIC_FURNACE", "ELECTRIC_FURNACE_2"):
                (blocks / f"{machine}.sfb").write_text(yaml.safe_dump({key: json.dumps({"id": machine})}))
            menu = menus / f"{key}.sfi"
            menu.write_text("preset: ELECTRIC_FURNACE_2\n")
            output = root / "output"
            result = subprocess.run([sys.executable, MODULE_PATH, root / "source", output,
                                     "--duplicate-blocks", "first"], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(output.exists())
            self.assertIn(menu.name, result.stderr)
            self.assertIn("'ELECTRIC_FURNACE_2'", result.stderr)
            self.assertIn("'ELECTRIC_FURNACE'", result.stderr)

    def test_legacy_menu_without_preset_needs_one_unambiguous_machine_id(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            blocks = root / "source/stored-blocks/world"
            menus = root / "source/stored-inventories"
            blocks.mkdir(parents=True)
            menus.mkdir()
            key = "world;8;64;-1"
            first = yaml.safe_dump({key: '{"id":"ELECTRIC_FURNACE"}'})
            (blocks / "1.sfb").write_text(first)
            (blocks / "2.sfb").write_text(first)
            menu = menus / f"{key}.sfi"
            contents = "'0': {id: minecraft:iron_ore, count: 3}\n"
            menu.write_text(contents)
            records = IMPORT.collect(root / "source", IMPORT.WORLDS, duplicate_blocks="first")
            row, = records.values()
            self.assertEqual(row["inventory"], contents)
            self.assertEqual(row["inventory_slots"], 1)
            (blocks / "3.sfb").write_text(yaml.safe_dump({key: '{"id":"ELECTRIC_FURNACE_2"}'}))
            for index, prefix in enumerate(("", "preset: null\n")):
                with self.subTest(prefix=prefix):
                    output = root / f"output-{index}"
                    menu.write_text(prefix + contents)
                    result = subprocess.run([sys.executable, MODULE_PATH, root / "source", output,
                                             "--duplicate-blocks", "first"], capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertFalse(output.exists())
                    self.assertIn(menu.name, result.stderr)
                    self.assertIn("preset", result.stderr)
                    self.assertIn("'ELECTRIC_FURNACE_2'", result.stderr)
                    self.assertIn("'ELECTRIC_FURNACE'", result.stderr)
                    self.assertEqual(menu.read_text(), prefix + contents)

    def test_block_progress_delay_is_in_milliseconds_per_world(self):
        from contextlib import redirect_stderr
        from io import StringIO
        from unittest.mock import patch

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for world in ["world", "world_nether"]:
                blocks = root / "stored-blocks" / world
                blocks.mkdir(parents=True)
                for x in range(4):
                    (blocks / f"{x}.sfb").write_text(yaml.safe_dump({f"{world};{x};65;0": '{"id":"A"}'}))
            clock = [0, 0, 100, 101, 102, 300, 300, 301, 302, 303]
            log = StringIO()
            with patch.object(IMPORT, "monotonic_ns", side_effect=[ms * 1_000_000 for ms in clock]), \
                    redirect_stderr(log):
                records = IMPORT.collect(root, IMPORT.WORLDS, info_delay=100)
            self.assertEqual(len(records), 8)
            self.assertEqual(log.getvalue().splitlines(), ["Loading blocks in world: 50%"])

    def test_refuses_a_duplicate_yml_location(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            blocks = root / "stored-blocks" / "world"
            blocks.mkdir(parents=True)
            payload = "world;1;2;3: '{\"id\": \"OUTPUT_CHEST\"}'\n"
            (blocks / "duplicate.sfb").write_text(payload * 2)
            with self.assertRaisesRegex(ValueError, "Duplicate YAML storage key"):
                IMPORT.collect(root, IMPORT.WORLDS)

    def test_component_stacks_keep_their_slots_data_versions_and_snbt(self):
        components = {
            "minecraft:custom_data": '{PublicBukkitValues:{"slimefun:slimefun_item":"BASIC_CIRCUIT_BOARD"},keys:[I;4,8],active:1b}',
            "minecraft:custom_name": '{text:"电路板",color:"yellow"}',
            "!minecraft:repair_cost": "{}",
        }
        paper_stack = {
            "==": "org.bukkit.inventory.ItemStack",
            "schema_version": 1,
            "id": "minecraft:gold_ingot",
            "count": 4,
            "DataVersion": 5013,
            "components": components,
        }
        empty = {**paper_stack, "id": "minecraft:air", "components": {}}
        with tempfile.TemporaryDirectory() as tmp:
            paper = Path(tmp)
            entries = paper / "stored-inventories"
            entries.mkdir()
            name = "world;-1;72;-17.sfi"
            raw = yaml.safe_dump({
                "preset": "ELECTRIC_FURNACE",
                "25": None,
                "19": paper_stack,
                "20": empty,
                "24": {**paper_stack, "count": 1, "DataVersion": 5015},
            }, allow_unicode=True)
            (entries / name).write_text(raw)
            records = IMPORT.collect(paper, IMPORT.WORLDS)
            output = paper / "output"
            IMPORT.publish(output, records)
            bucket = "minecraft:overworld".encode().hex()
            row = tomllib.loads((output / bucket / "-1_-2.toml").read_text())["records"][0]
            self.assertEqual(row["paper_inventory"], raw)
            self.assertEqual(row["inventory_slots"], 2)
            self.assertEqual(row["inventory_preset"], "ELECTRIC_FURNACE")
            self.assertNotIn("paper_item_issues", row)
            self.assertEqual(row["paper_items"], [
                {"slot": 19, "data_version": 5013, "id": "minecraft:gold_ingot",
                 "count": 4, "components": components},
                {"slot": 24, "data_version": 5015, "id": "minecraft:gold_ingot",
                 "count": 1, "components": components},
            ])

    def test_position_menu_keeps_valid_stacks_and_reports_invalid_or_duplicate_slots(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            menus = root / "source/stored-inventories"
            menus.mkdir(parents=True)
            stack = ("{==: org.bukkit.inventory.ItemStack, schema_version: 1, "
                     "DataVersion: 4903, id: minecraft:diamond, count: 3}")
            files = []
            for x, slot in enumerate(["-1", "'+19'", "0x13", "023", "19.0", "slot19", "'019'", "54"]):
                menu = menus / f"world;{x};64;1.sfi"
                raw = f"preset: REACTOR_ACCESS_PORT\r\n'40': {stack}\r\n{slot}: {stack}\r\n"
                menu.write_bytes(raw.encode())
                files.append((menu, raw))
            for second in ("19", "'19'"):
                menu = menus / f"world;{len(files)};64;1.sfi"
                raw = f"40: {stack}\n19: {stack}\n{second}: null\n"
                menu.write_text(raw)
                files.append((menu, raw))
            output = root / "output"
            subprocess.run([sys.executable, MODULE_PATH, root / "source", output],
                           check=True, capture_output=True, text=True)
            chunk = output / "minecraft:overworld".encode().hex() / "0_0.toml"
            rows = tomllib.loads(chunk.read_text())["records"]
            self.assertEqual(len(rows), len(files))
            for row, (menu, raw) in zip(rows, files):
                with self.subTest(menu=menu.name):
                    self.assertEqual(row["paper_inventory"], raw)
                    self.assertEqual(menu.read_bytes(), raw.encode())
                    self.assertEqual([item["slot"] for item in row["paper_items"]], [40])
                    self.assertEqual(row["paper_items"][0]["count"], 3)
                    self.assertEqual(len(row["paper_item_issues"]), 1)
                    self.assertIn("slot", row["paper_item_issues"][0].lower())

    def test_position_menu_preserves_legacy_empty_slots_and_rejects_ambiguous_presets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            menus = root / "stored-inventories"
            menus.mkdir()
            menu = menus / "world;0;64;0.sfi"
            for prefix in ("", "preset: REACTOR_ACCESS_PORT\n"):
                menu.write_text(prefix + "'0': null\n53: null\n")
                row, = IMPORT.collect(root, IMPORT.WORLDS).values()
                self.assertEqual(row["paper_item_issues"], [])
                self.assertEqual(row["inventory_preset"], "REACTOR_ACCESS_PORT" if prefix else None)
            menu.write_text("preset: NUCLEAR_REACTOR\npreset: REACTOR_ACCESS_PORT\n")
            with self.assertRaisesRegex(ValueError, "Duplicate YAML storage key"):
                IMPORT.collect(root, IMPORT.WORLDS)

    def test_invalid_or_ambiguous_slots_report_issues_with_other_slots_preserved(self):
        stack = {
            "==": "org.bukkit.inventory.ItemStack",
            "schema_version": 1,
            "id": "minecraft:stone",
            "DataVersion": 5013,
        }
        preset, items, issues = IMPORT.inventory_snapshot({
            "preset": "CARGO_NODE_INPUT",
            19: stack,
            "19": stack,
            "20": {**stack, "count": True},
            "21": {**stack, "components": {"minecraft:custom_data": {"typed": 4}}},
            "54": stack,
        })
        self.assertEqual(preset, "CARGO_NODE_INPUT")
        self.assertEqual([item["slot"] for item in items], [19])
        self.assertEqual(len(issues), 4)
        self.assertRegex(issues[0], "repeated Paper slot")
        self.assertRegex(issues[1], "invalid item count")
        self.assertRegex(issues[2], "named SNBT")
        self.assertRegex(issues[3], "Slot 54")

    def test_archives_global_and_player_owned_inventories_separately(self):
        owner = "341da016-f646-4030-af46-6e652265fa34"
        stack = {
            "==": "org.bukkit.inventory.ItemStack",
            "schema_version": 1,
            "id": "minecraft:stone",
            "DataVersion": 5013,
        }
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            global_dir = root / "universal-inventories"
            global_dir.mkdir()
            (global_dir / "TEST_SHARED.sfi").write_text(yaml.safe_dump({
                "preset": "TEST_SHARED",
                "8": stack,
                "17": None,
            }))
            profiles = root / "Players"
            profiles.mkdir()
            original = yaml.safe_dump({
                "researches": {9: True},
                "backpacks": {"2": {"size": 18, "contents": {
                    "17": stack,
                    "18": stack,
                }}, "7": {"size": 9}},
            })
            (profiles / f"{owner}.yml").write_text(original)
            archives = IMPORT.collect_universal(root)
            players = IMPORT.collect_backpacks(root)
            destination = root / "imported"
            IMPORT.publish(destination, {}, archives, players)

            global_row = tomllib.loads((destination / "universal" /
                                       ("TEST_SHARED".encode().hex() + ".toml")).read_text())
            self.assertEqual(global_row["preset"], "TEST_SHARED")
            self.assertEqual(global_row["paper_slots"], [8, 17])
            self.assertEqual(global_row["paper_items"][0]["slot"], 8)
            profile = tomllib.loads((destination / "backpacks" /
                                     (owner.replace("-", "") + ".toml")).read_text())
            self.assertEqual(profile["paper_profile"], original)
            first, empty = profile["backpacks"]
            self.assertEqual((first["id"], first["size"]), (2, 18))
            self.assertEqual([slot["slot"] for slot in first["paper_items"]], [17])
            self.assertIn("Slot 18", first["paper_item_issues"][0])
            self.assertEqual((empty["id"], empty["size"], empty["paper_items"]), (7, 9, []))
            index = tomllib.loads((destination / "index.toml").read_text())
            self.assertEqual((index["backpacks"], index["universal_inventories"]), (2, 1))


if __name__ == "__main__":
    unittest.main()
