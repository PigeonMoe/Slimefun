#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare a Horizon import from Paper Slimefun blocks, inventories, and GEO reserves."""

import argparse
from collections import defaultdict
from contextlib import contextmanager
import json
from pathlib import Path
import re
import shutil
import stat
import struct
import sys
import tempfile
from time import monotonic_ns
from uuid import UUID
from zipfile import BadZipFile, ZipFile

import yaml


WORLDS = {
    "world": "minecraft:overworld",
    "world_nether": "minecraft:the_nether",
    "world_the_end": "minecraft:the_end",
}
DIMENSION = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+\Z")
# Keep in sync with Horizon's check_node_name and MAX_NODE_NAME_LEN.
PERMISSION_NODE = re.compile(r"[a-z0-9_-]+(?:\.[a-z0-9_-]+)*")
MAX_NODE_NAME_LEN = 256
COMPONENT = re.compile(r"!?[a-z0-9_.-]+:[a-z0-9_./-]+\Z")
PAPER_ITEM_CLASS = "org.bukkit.inventory.ItemStack"
PLAYER_FILE = re.compile(r"(?:[0-9a-fA-F]{32}|[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\.yml")
PM_FIELDS = {"pm-snapshot-revision", "pm-research-keys", "pm-guide-issued"}
WORLD_ENVIRONMENTS = "world-environments.yml"
GEO_ENVIRONMENTS = {"NORMAL", "NETHER", "THE_END", "CUSTOM"}
DATA_FILE_MAX = 64 << 20  # Horizon DATA_FILE_MAX
STORAGE_DIRECTORIES = (
    "stored-blocks", "stored-inventories", "stored-chunks", "universal-inventories", "Players",
)


class UniqueYamlKeys(yaml.SafeLoader):
    def construct_mapping(self, node, deep=False):
        for key, _ in node.value:
            name = self.construct_object(key, deep=deep)
            if not isinstance(name, (str, int)):
                raise ValueError("A storage key must be a string or a slot number.")
        result = super().construct_mapping(node, deep=deep)
        if len(result) != len(node.value):
            raise ValueError("Duplicate YAML storage key.")
        return result


def unique_json_keys(entries):
    result = dict(entries)
    if len(result) != len(entries):
        raise ValueError("Duplicate JSON block metadata key.")
    return result


class PaperNumber(str):
    """Keep the original JSON number token distinct from a quoted block ID."""


def invalid_constant(token):
    raise ValueError(f"Invalid JSON number {token!r}.")


def storage_metadata(raw):
    # BlockStorage.parseJSON uses Gson's getAsString() for block and chunk
    # properties. Avoid rounding large numbers or changing decimal notation.
    data = json.loads(raw, object_pairs_hook=unique_json_keys, parse_int=PaperNumber,
                      parse_float=PaperNumber, parse_constant=invalid_constant)
    if isinstance(data, dict):
        for key, value in data.items():
            if key != "id" and isinstance(value, bool):
                data[key] = "true" if value else "false"
    return data


def location(key, mappings, expected_world=None):
    if not isinstance(key, str):
        raise ValueError(f"Invalid Paper location {key!r}.")
    parts = key.split(";")
    if len(parts) != 4:
        raise ValueError(f"Invalid Paper location {key!r}.")
    world, *coordinates = parts
    if expected_world is not None and world != expected_world:
        raise ValueError(f"Location {key!r} belongs to a different Paper world.")
    if world not in mappings:
        raise ValueError(f"Add --map-world {world}=NAMESPACE:DIMENSION for {key!r}.")
    if any(re.fullmatch(r"[+-]?[0-9]+", value) is None for value in coordinates):
        raise ValueError(f"Invalid coordinates in {key!r}.")
    position = tuple(map(int, coordinates))
    if not all(-(1 << 31) <= value < (1 << 31) for value in position):
        raise ValueError(f"Coordinates are outside the signed block range in {key!r}.")
    return mappings[world], position


def mapping(text, source):
    value = yaml.load(text, Loader=UniqueYamlKeys)
    if value is None:
        return {}
    if not isinstance(value, dict):
        raise ValueError(f"{source} must contain a YAML mapping.")
    return value


def item(slot, value):
    if not isinstance(value, dict) or value.get("==") != PAPER_ITEM_CLASS:
        raise ValueError("expected a Bukkit ItemStack")
    if type(value.get("schema_version")) is not int or value["schema_version"] != 1:
        raise ValueError("resave this legacy item with Paper's component-based item format")
    if value.keys() - {"==", "schema_version", "id", "DataVersion", "count", "components"}:
        raise ValueError("unknown Paper item fields")
    item_id = value.get("id")
    version = value.get("DataVersion")
    count = value.get("count", 1)
    components = value.get("components", {})
    if not isinstance(item_id, str) or DIMENSION.fullmatch(item_id) is None:
        raise ValueError("invalid item id")
    if type(version) is not int or not 0 < version < (1 << 31):
        raise ValueError("invalid item DataVersion")
    if type(count) is not int or not 1 <= count <= 99:
        raise ValueError("invalid item count")
    if not isinstance(components, dict) or any(
        not isinstance(key, str) or COMPONENT.fullmatch(key) is None
        or not isinstance(tag, str) or not tag.strip() for key, tag in components.items()
    ):
        raise ValueError("components must be named SNBT values")
    if item_id == "minecraft:air":
        if components:
            raise ValueError("an empty slot cannot have item components")
        return None
    return {"slot": slot, "id": item_id, "data_version": version,
            "count": count, "components": components}


def inventory_snapshot(data, size=54):
    items, issues, seen = [], [], set()
    for key, value in data.items():
        number = str(key)
        if re.fullmatch(r"[0-9]+", number) is None:
            continue
        slot = int(number)
        if not 0 <= slot < size or str(slot) != number or slot in seen:
            issues.append(f"Slot {number}: invalid or repeated Paper slot number")
            continue
        seen.add(slot)
        if value is None:
            continue
        try:
            stack = item(slot, value)
        except ValueError as error:
            issues.append(f"Slot {slot}: {error}")
        else:
            if stack is not None:
                items.append(stack)
    preset = data.get("preset")
    if preset is not None and (not isinstance(preset, str) or not preset):
        issues.append("Invalid Paper inventory preset")
        preset = None
    return preset, sorted(items, key=lambda stack: stack["slot"]), issues


def inventory_record(data, size=54):
    preset, items, issues = inventory_snapshot(data, size)
    return {
        "inventory_preset": preset,
        "paper_items": items,
        "paper_item_issues": issues,
        "inventory_slots": sum(
            bool(value) and re.fullmatch(r"[0-9]+", str(key)) is not None
            and 0 <= int(key) < size
            and (not isinstance(value, dict) or value.get("id") != "minecraft:air")
            for key, value in data.items()
        ),
    }


def raw_entries(node):
    # Paper writes decimal keys. Inspect their spelling before YAML integer
    # coercion (e.g. 023 -> 19), including in nested backpack inventories.
    if not isinstance(node, yaml.MappingNode):
        raise ValueError("The Paper inventory must contain a YAML mapping.")
    for key, value in node.value:
        if not isinstance(key, yaml.ScalarNode):
            raise ValueError("A Paper storage key must be a scalar.")
        yield key.value, value


def decode_slots(loader, node, *, backpack_size=None):
    # Both BlockMenu and UniversalBlockMenu accept "preset" and slots 0..53.
    # A backpack contains only item slots and may have a smaller capacity.
    data, seen, issues = {}, set(), []
    for name, value in raw_entries(node):
        if name == "preset" and backpack_size is None:
            if name in data:
                raise ValueError("Duplicate YAML storage key.")
        elif re.fullmatch(r"0|[1-9]|[1-4][0-9]|5[0-3]", name) is None:
            if backpack_size is not None:
                issues.append(f"Invalid backpack inventory slot {name!r}.")
            else:
                issues.append(f"Slot {name!r}: invalid or repeated Paper slot number")
            continue
        elif name in seen or (backpack_size is not None and int(name) >= backpack_size):
            # Neither copy of an ambiguous slot may enter the converted list.
            data.pop(name, None)
            issues.append(f"Slot {name}: invalid or repeated Paper slot number")
            continue
        seen.add(name)
        data[name] = loader.construct_object(value, deep=True)
    return data, issues


@contextmanager
def paper_document(text):
    loader = UniqueYamlKeys(text)
    try:
        yield loader, loader.get_single_node()
    finally:
        loader.dispose()


def paper_menu(text):
    with paper_document(text) as (loader, node):
        return ({}, []) if node is None else decode_slots(loader, node)


def appledouble(file):
    # A real Paper file may also start with ._. Recognize only a paired
    # AppleDouble v2 container with a bounded resource fork or Finder Info.
    if not file.name.startswith("._"):
        return False
    if not stat.S_ISREG(file.lstat().st_mode):
        raise ValueError(f"Expected a regular file at {file}.")
    with file.open("rb") as stream:
        header = stream.read(26)
        if header[:4] != b"\x00\x05\x16\x07":
            return False
        invalid = f"Invalid AppleDouble metadata in {file}. Check the original snapshot."
        if len(header) != 26 or header[4:8] != b"\x00\x02\x00\x00":
            raise ValueError(invalid)
        count = int.from_bytes(header[24:], "big")
        table = stream.read(12 * count)
        if len(table) != 12 * count:
            raise ValueError(invalid)
        end = stream.tell()
        size = stream.seek(0, 2)
    entries = sorted(struct.iter_unpack(">III", table), key=lambda entry: entry[1])
    seen = set()
    for kind, offset, length in entries:
        if (kind in (0, 1) or kind in seen or offset < end or offset + length > size
                or (kind == 9 and length < 32)):
            raise ValueError(invalid)
        seen.add(kind)
        end = offset + length
    if not seen.intersection({2, 9}):
        raise ValueError(invalid)
    original = file.with_name(file.name[2:])
    if original.is_symlink() or not original.is_file():
        raise ValueError(f"AppleDouble metadata {file} needs the original Paper file {original.name}.")
    return True


def paper_files(directory, pattern):
    files = sorted(directory.glob(pattern))
    records = [file for file in files if not appledouble(file)]
    if len(records) != len(files):
        print(f"Skipped {len(files) - len(records)} AppleDouble metadata file(s) in {directory.name}. "
              "Keep the original Paper files without the ._ prefix when copying the snapshot.", file=sys.stderr)
    return records


def block_files(source, info_delay):
    for folder in sorted((source / "stored-blocks").glob("*")):
        files = paper_files(folder, "*.sfb")
        if not files:
            continue
        previous = monotonic_ns() // 1_000_000
        done = 0
        for file in files:
            if file.name == "null.sfb":
                print(f"Skipped Paper's corrupt-block quarantine file {file.relative_to(source)}.")
                continue
            now = monotonic_ns() // 1_000_000
            if now - previous > info_delay:
                percent = (200 * done + len(files)) // (2 * len(files))
                print(f"Loading blocks in {folder.name}: {percent}%", file=sys.stderr)
                previous = now
            yield file
            done += 1


def collect(source, mappings, *, duplicate_blocks="error", log_duplicates=True, info_delay=3000):
    records = {}
    origins = {}
    conflicting_ids = {}
    for file in block_files(source, info_delay):
        try:
            for key, raw in mapping(file.read_text(encoding="utf-8"), file).items():
                address = location(key, mappings, file.parent.name)
                if not isinstance(raw, str):
                    raise ValueError(f"Block metadata for {key!r} must be a JSON string.")
                data = storage_metadata(raw)
                if not isinstance(data, dict) or type(data.get("id")) is not str or not data["id"]:
                    raise ValueError(f"Block metadata for {key!r} has no Slimefun ID.")
                if not all(value is None or isinstance(value, str) for value in data.values()):
                    raise ValueError(f"Block metadata for {key!r} contains a non-scalar value.")
                if address in origins:
                    first = origins[address]
                    if first.parent != file.parent:
                        raise ValueError(f"Blocks from different Paper worlds resolve to {address}.")
                    if duplicate_blocks != "first" or first == file:
                        raise ValueError(f"More than one block record resolves to {address}.")
                    # Paper's putIfAbsent keeps the first valid marker. Inventory
                    # files are separate, so never combine two block markers.
                    record = records[address]
                    if data["id"] != record["metadata"]["id"]:
                        conflicting_ids.setdefault(address, data["id"])
                    record.setdefault("duplicates", []).append({
                        "location": key, "kept": first.name, "ignored": file.name, "raw": raw,
                    })
                    if log_duplicates:
                        print(f"Ignoring duplicate block at {key!r} "
                              f"({data['id']!r} -> {record['metadata']['id']!r})", file=sys.stderr)
                    continue
                origins[address] = file
                records[address] = {"metadata": data}
        except (ValueError, TypeError, yaml.YAMLError) as error:
            raise ValueError(f"{file.relative_to(source)}: {error}") from error
    for file in paper_files(source / "stored-inventories", "*.sfi"):
        try:
            address = location(file.stem, mappings)
            if address in origins and file.stem.partition(";")[0] != origins[address].parent.name:
                raise ValueError(f"Inventory and block from different Paper worlds resolve to {address}.")
            record = records.setdefault(address, {})
            if "inventory" in record:
                raise ValueError(f"More than one inventory resolves to {address}.")
            raw = file.read_bytes().decode("utf-8")
            data, slot_issues = paper_menu(raw)
            if "duplicates" in record:
                kept = record["metadata"]["id"]
                if data.get("preset") is None and address in conflicting_ids:
                    raise ValueError(
                        f"Menu without a preset cannot distinguish {kept!r} from "
                        f"{conflicting_ids[address]!r} at {file.stem!r}. "
                        "Resolve the duplicate in a snapshot copy before importing."
                    )
                if data.get("preset") is not None and data["preset"] != kept:
                    raise ValueError(
                        f"Menu preset {data['preset']!r} disagrees with first block {kept!r} at "
                        f"{file.stem!r}. Resolve the duplicate in a snapshot copy before importing."
                    )
            record["inventory"] = raw
            record.update(inventory_record(data))
            record["paper_item_issues"].extend(slot_issues)
        except (ValueError, TypeError, yaml.YAMLError) as error:
            raise ValueError(f"{file.relative_to(source)}: {error}") from error
    return records


def collect_universal(source):
    records = {}
    for file in paper_files(source / "universal-inventories", "*.sfi"):
        try:
            raw = file.read_bytes().decode("utf-8")
            data, slot_issues = paper_menu(raw)
            row = inventory_record(data)
            row["paper_item_issues"].extend(slot_issues)
            paper_slots = sorted(int(key) for key in data if key != "preset")
            # BlockStorage.loadInventories registers a UniversalBlockMenu under
            # preset.getID(), even when the backup file has been renamed.
            preset = row["inventory_preset"]
            # Match universal_storage::preset_path. Keep unidentifiable menus
            # for inspection only, never infer a restorable ID from the path.
            if (not preset or not preset.strip() or len(preset.encode()) > 120
                    or re.search(r"[\x00-\x1f\x7f-\x9f]", preset)):
                row["paper_item_issues"].append("Missing or invalid Paper universal inventory preset")
                preset = file.stem
            elif preset != file.stem:
                row["paper_filename"] = file.name
                print(f"Review {file.name!r}: using declared universal preset {preset!r} "
                      "instead of the file name.", file=sys.stderr)
            if preset in records:
                first = records[preset].get("paper_filename", preset + ".sfi")
                raise ValueError(
                    f"Universal inventory {preset!r} conflicts with {first!r}. "
                    "Resolve the duplicate in a snapshot copy before importing."
                )
            records[preset] = {"inventory": raw, "paper_slots": paper_slots, **row}
        except (ValueError, TypeError, yaml.YAMLError) as error:
            raise ValueError(f"{file.relative_to(source)}: {error}") from error
    return records


GEO_KEYS = ("slimefun-oil", "slimefun-nether_ice", "slimefun-uranium", "slimefun-salt")
PAPER_ITEM_ID = re.compile(r"[A-Z][A-Z0-9_]*\Z")
JAVA_INT_MAX = (1 << 31) - 1
JAVA_INT_MIN = -(1 << 31)
JAVA_DOUBLE_MAX = float.fromhex("0x1.fffffffffffffp+1023")
TICKS_PER_SECOND = 20


def collect_geo_settings(config):
    values = mapping(config.read_text(encoding="utf8"), config).get("slimefun", {})
    if not isinstance(values, dict):
        raise ValueError(f"{config}: expected a mapping for the slimefun namespace.")
    settings = {}
    for legacy in GEO_KEYS:
        key = legacy.removeprefix("slimefun-")
        resource = values.get(key, {})
        if not isinstance(resource, dict) or type(resource.get("enabled", True)) is not bool:
            raise ValueError(f"{config}: slimefun.{key}.enabled must be a boolean.")
        if "enabled" in resource:
            settings[key] = resource["enabled"]
    return settings


def boolean_setting(value, path):
    if type(value) is not bool:
        raise ValueError(f"{path} must be a boolean.")
    return str(value).lower()


def setting_lines(data, path, fields):
    for key, rule in fields.items():
        if key not in data:
            continue
        value = data[key]
        name = f"{path}.{key}"
        if rule is bool:
            encoded = boolean_setting(value, name)
        else:
            if rule is str:
                valid = isinstance(value, str)
                expected = "a string"
            elif rule is list:
                valid = isinstance(value, list) and all(isinstance(line, str) for line in value)
                expected = "a list of strings"
            else:
                minimum, maximum = rule
                numeric_types = (int,) if type(minimum) is int else (int, float)
                valid = type(value) in numeric_types and minimum <= value <= maximum
                expected = f"a number in {minimum}..{maximum}"
                if valid and type(minimum) is float:
                    value = float(value)
            if not valid:
                raise ValueError(f"{name} must be {expected}.")
            encoded = json.dumps(value, ensure_ascii=False).replace("\x7f", "\\u007f")
        yield f"{key} = {encoded}"


def settings_table(data, key, path):
    table = data.get(key, {})
    if not isinstance(table, dict):
        raise ValueError(f"{path}.{key} must be a mapping.")
    return table


SERVER_SETTINGS = {
    "options": {
        "chat-prefix": str, "language": str, "enable-translations": bool,
        "auto-detect-language": bool, "enable-armor-effects": bool,
        # As in Paper, armor tasks multiply these seconds by 20 at runtime.
        # SolarHelmetTask uses the same armor setting directly as a tick count.
        "armor-update-interval": (JAVA_INT_MIN, JAVA_INT_MAX),
        "rainbow-armor-update-interval": (JAVA_INT_MIN, JAVA_INT_MAX),
        "enable-radiation": bool,
        "radiation-update-interval": (0, JAVA_INT_MAX // TICKS_PER_SECOND - 1),
        "radiation-grace-period": (0, JAVA_INT_MAX),
        "drop-excess-sf-give-items": bool, "drop-block-creative": bool,
    },
    "guide": {
        "show-vanilla-recipes": bool, "receive-on-first-join": bool,
        "show-hidden-item-groups-in-search": bool,
    },
    "researches": {
        "free-in-creative-mode": bool, "enable-fireworks": bool,
        "disable-learning-animation": bool,
    },
    "URID": {"enable-tickers": bool, "custom-ticker-delay": (1, JAVA_INT_MAX)},
    "networks": {
        "max-size": (1, JAVA_INT_MAX), "cargo-ticker-delay": (0, JAVA_INT_MAX),
        "enable-visualizer": bool, "delete-excess-items": bool,
    },
    "talismans": {"use-actionbar": bool},
}


def server_settings_fragment(config, settings=None):
    if config is None:
        return None
    if settings is None:
        settings = mapping(config.read_text(encoding="utf-8"), config)
    options = settings_table(settings, "options", config)
    lines = list(setting_lines(options, f"{config}.options", {
        "legacy-ore-washer": bool, "legacy-dust-washer": bool, "legacy-ore-grinder": bool,
    }))
    lines.extend(setting_lines(settings, config, {"research-ranks": list}))
    sections = ["\n".join(lines)] if lines else []
    for section, fields in SERVER_SETTINGS.items():
        lines = list(setting_lines(settings_table(settings, section, config), f"{config}.{section}", fields))
        if lines:
            sections.append("\n".join((f"[{section}]", *lines)))
    return "\n\n".join(sections) + "\n" if sections else None


def migration_settings(config):
    if config is None:
        return None, {}
    settings = mapping(config.read_text(encoding="utf-8"), config)
    fragment = server_settings_fragment(config, settings)
    options = settings.get("options", {})
    delay = settings.get("URID", {}).get("info-delay", 3000)
    if type(delay) is not int or not JAVA_INT_MIN <= delay <= JAVA_INT_MAX:
        raise ValueError(f"{config}.URID.info-delay must be a signed 32-bit integer in milliseconds.")
    log = options.get("log-duplicate-block-entries", True)
    boolean_setting(log, f"{config}.options.log-duplicate-block-entries")
    for name in ("armor-update-interval", "rainbow-armor-update-interval", "radiation-update-interval"):
        if options.get(name, 1) <= 0:
            print(f"{config}.options.{name} schedules an update every tick.", file=sys.stderr)
    return fragment, {"log_duplicates": log, "info_delay": delay}


def permission_fragment(config):
    settings = mapping(config.read_text(encoding="utf-8"), config)
    sections = []
    for item, rule in sorted(settings.items(), key=lambda row: str(row[0])):
        if not isinstance(item, str) or not isinstance(rule, dict):
            raise ValueError(f"{config}: invalid permission entry {item!r}.")
        node = rule.get("permission")
        if node is None or node == "none":
            continue
        if not isinstance(node, str):
            raise ValueError(f"{config}: {item}.permission must be a string.")
        # ItemPermissions lowercases only after comparing the literal "none".
        # A node Horizon cannot register would otherwise deny every player.
        normalized = node.lower()
        if len(normalized) > MAX_NODE_NAME_LEN or not PERMISSION_NODE.fullmatch(normalized):
            raise ValueError(
                f"{config}: {item}.permission {node!r} is not a valid Horizon permission node. "
                f"Use at most {MAX_NODE_NAME_LEN} ASCII letters, digits, '_' or '-' "
                "in nonempty dot-separated segments. Wildcards cannot be mapped automatically. "
                "In a copy of permissions.yml replace this value with a dedicated exact node. "
                "In Horizon's permission provider reproduce the old grants and denials "
                "(including operators) for that node before enabling the item."
            )
        key = json.dumps(item, ensure_ascii=False).replace("\x7f", "\\u007f")
        lines = [f"[item-permissions.{key}]"]
        lines.extend(setting_lines(rule, f"{config}: {item}", {"permission": str, "lore": list}))
        sections.append("\n".join(lines))
    return "\n\n".join(sections) + ("\n" if sections else "")


def research_fragment(config):
    settings = mapping(config.read_text(encoding="utf8"), config)
    sections = []
    if "enable-researching" in settings:
        enabled = boolean_setting(settings["enable-researching"], f"{config}: enable-researching")
        sections.append(f"[researches]\nenable-researching = {enabled}")
    topics = settings.get("slimefun", {})
    if not isinstance(topics, dict):
        raise ValueError(f"{config}: expected a mapping for the slimefun namespace.")
    for key, topic in sorted(topics.items(), key=lambda row: str(row[0])):
        if not isinstance(key, str) or not re.fullmatch(r"[a-z0-9_./-]+", key) or not isinstance(topic, dict):
            raise ValueError(f"{config}: invalid Slimefun research entry {key!r}.")
        flags = []
        if "enabled" in topic:
            enabled = boolean_setting(topic["enabled"], f"{config}: slimefun.{key}.enabled")
            flags.append(f"enabled = {enabled}")
        if "cost" in topic:
            cost = topic["cost"]
            if type(cost) is int and 0 <= cost <= 2147483647:
                flags.append(f"cost = {cost}")
            elif topic.get("enabled", True):
                raise ValueError(f"{config}: slimefun.{key}.cost must be a nonnegative Java integer.")
        if flags:
            sections.append("\n".join((f"[researches.slimefun.{json.dumps(key)}]", *flags)))
    return "\n\n".join(sections) + ("\n" if sections else "")


def tiered_machine_settings(items, config):
    sections = []
    # Both Paper families default to false independently at each tier.
    for family, flag, setting in (
        ("FREEZER", "use-vanilla-ratios", "freezer-use-vanilla-ratios"),
        ("ELECTRIC_GOLD_PAN", "override-output-limit", "electric-gold-pan-override-output-limit"),
    ):
        ids = [family, family + "_2", family + "_3"]
        tiers = [items.get(item) for item in ids]
        if any(isinstance(tier, dict) and flag in tier for tier in tiers):
            values = [boolean_setting(tier[flag], f"{config}: {item}.{flag}")
                      if isinstance(tier, dict) and flag in tier else "false"
                      for item, tier in zip(ids, tiers)]
            sections.append(f"{setting} = [{', '.join(values)}]")
    for item, fields in (
        ("ORE_CRUSHER", {"double-ores": bool}),
        ("SMELTERY", {"fire-breaking-chance": (0, 100)}),
        ("BASIC_CIRCUIT_BOARD", {"drop-from-golems": bool, "golem-drop-chance": (0, 100)}),
    ):
        sections.extend(setting_lines(settings_table(items, item, config), f"{config}.{item}", fields))
    crucible = settings_table(items, "CRUCIBLE", config)
    if "allow-water-in-nether" in crucible:
        enabled = boolean_setting(crucible["allow-water-in-nether"], f"{config}.CRUCIBLE.allow-water-in-nether")
        sections.append(f"crucible-allow-water-in-nether = {enabled}")
    return sections


MINER_SETTINGS = {"can-mine-ancient-debris": bool, "can-mine-deepslate-ores": bool}
EXPLOSIVE_TOOL_SETTINGS = {"damage-on-use": bool, "call-explosion-event": bool}
ITEM_SECTIONS = {
    "INDUSTRIAL_MINER": ("industrial-miner", MINER_SETTINGS),
    "ADVANCED_INDUSTRIAL_MINER": ("advanced-industrial-miner", MINER_SETTINGS),
    "PROGRAMMABLE_ANDROID_MINER": ("miner-android", {
        "reduced-block-updates": bool, "trigger-event-for-generators": bool,
    }),
    "PRODUCE_COLLECTOR": ("produce-collector", {"range": (1, 32)}),
    "SOLAR_GENERATOR_4": ("solar-generator-4", {"other-dimensions-use-night-energy": bool}),
    "ANCIENT_ALTAR": ("ancient-altar", {"step-delay": (0, JAVA_INT_MAX)}),
    "BLOCK_PLACER": ("block-placer", {"unplaceable-blocks": list}),
    "INFUSED_HOPPER": ("infused-hopper", {
        "silent": bool, "toggleable-with-redstone": bool, "radius": (0.1, JAVA_DOUBLE_MAX),
    }),
    "INFUSED_MAGNET": ("infused-magnet", {"pickup-radius": (0.1, JAVA_DOUBLE_MAX)}),
    "REINFORCED_SPAWNER": ("reinforced-spawner", {"allow-spawn-eggs": bool}),
    "PORTABLE_TELEPORTER": ("portable-teleporter", {"teleportation-cost": (0, 50)}),
    "GRAPPLING_HOOK": ("grappling-hook", {"consume-on-use": bool, "despawn-seconds": (0, JAVA_INT_MAX)}),
    "SCROLL_OF_DIMENSIONAL_TELEPOSITION": ("scroll-of-dimensional-teleposition", {"radius": (1, JAVA_INT_MAX)}),
    "STAFF_ELEMENTAL_WIND": ("wind-staff", {"power": (1, JAVA_INT_MAX)}),
    "CLIMBING_PICK": ("climbing-pick", {"dual-wielding": bool, "damage-on-use": bool}),
    "PICKAXE_OF_THE_SEEKER": ("pickaxe-of-the-seeker", {"max-range": (1, JAVA_INT_MAX)}),
    "PICKAXE_OF_VEIN_MINING": ("pickaxe-of-vein-mining", {"max-blocks": (1, JAVA_INT_MAX)}),
    "EXPLOSIVE_PICKAXE": ("explosive-pickaxe", EXPLOSIVE_TOOL_SETTINGS),
    "EXPLOSIVE_SHOVEL": ("explosive-shovel", EXPLOSIVE_TOOL_SETTINGS),
    "EXPLOSIVE_BOW": ("explosive-bow", {"explosion-range": (1, JAVA_INT_MAX)}),
    "BLADE_OF_VAMPIRES": ("blade-of-vampires", {"chance": (0, 100)}),
    "STRANGE_NETHER_GOO": ("strange-nether-goo", {"barter-chance": (0, 100)}),
    "MAGICIAN_TALISMAN": ("magician-talisman", {"allow-enchantment-books": bool}),
    "SOLAR_HELMET": ("solar-helmet", {"charge-amount": (0.01, JAVA_DOUBLE_MAX)}),
    "BOOK_BINDER": ("book-binder", {
        "bypass-vanilla-max-level": bool, "has-custom-max-level": bool,
        "custom-max-level": (0, JAVA_INT_MAX),
    }),
}
JERKY_ITEMS = (
    "BEEF_JERKY", "PORK_JERKY", "CHICKEN_JERKY", "MUTTON_JERKY", "RABBIT_JERKY", "FISH_JERKY",
)
CHANCE_SETTINGS = {
    "SWORD_OF_BEHEADING": ("sword-of-beheading.chance", (0, 100), (
        "ZOMBIE", "SKELETON", "WITHER_SKELETON", "CREEPER", "PIGLIN", "PLAYER",
    )),
    "GOLD_PAN": ("items.GOLD_PAN.chance", (0, JAVA_INT_MAX), (
        "FLINT", "CLAY", "SIFTED_ORE", "IRON_NUGGET",
    )),
    "NETHER_GOLD_PAN": ("items.NETHER_GOLD_PAN.chance", (0, JAVA_INT_MAX), (
        "QUARTZ", "GOLD_NUGGET", "NETHER_WART", "BLAZE_POWDER", "GLOWSTONE_DUST", "GHAST_TEAR",
    )),
}
MATERIAL_NAME = re.compile(r"(?:minecraft:)?[a-z0-9_]+\Z", re.ASCII | re.IGNORECASE)
MULTI_TOOLS = {
    f"{material}_MULTI_TOOL"
    for material in ("DURALUMIN", "SOLDER", "BILLON", "STEEL", "DAMASCUS_STEEL", "REINFORCED_ALLOY", "CARBONADO")
}
# Paper passes the tool itself to the target's ItemUseHandler. A configured
# consumable may therefore spend the entire tool, even with charge remaining.
CONSUMING_TOOL_ACTIONS = {
    "RAG", "BANDAGE", "SPLINT", "VITAMINS", "MAGIC_SUGAR", "INFERNAL_BONEMEAL",
    "FLASK_OF_KNOWLEDGE", "CHRISTMAS_PRESENT", "EASTER_EGG",
}
TOOL_BACKPACK_ACTIONS = {
    "SMALL_BACKPACK", "MEDIUM_BACKPACK", "LARGE_BACKPACK", "WOVEN_BACKPACK", "GILDED_BACKPACK",
    "RADIANT_BACKPACK", "BOUND_BACKPACK", "COOLER", "RESTORED_BACKPACK",
}
MULTI_TOOL_ACTIONS = CONSUMING_TOOL_ACTIONS | TOOL_BACKPACK_ACTIONS | MULTI_TOOLS | {
    "PORTABLE_CRAFTER", "MAGIC_EYE_OF_ENDER", "STAFF_ELEMENTAL_WIND", "GRAPPLING_HOOK",
    "GOLD_PAN", "NETHER_GOLD_PAN", "STAFF_ELEMENTAL_WATER", "PORTABLE_GEO_SCANNER",
    "PORTABLE_DUSTBIN", "ENDER_BACKPACK", "MULTIMETER", "GPS_MARKER_TOOL", "SEISMIC_AXE",
    "STAFF_ELEMENTAL_STORM", "TAPE_MEASURE", "PORTABLE_TELEPORTER",
    "PICKAXE_OF_THE_SEEKER", "CLIMBING_PICK", "SCROLL_OF_DIMENSIONAL_TELEPOSITION", "LUMBER_AXE",
    "TOME_OF_KNOWLEDGE_SHARING",
}


def multi_tool_warning(tool, slot, actions):
    # Check saved settings even for disabled slots. A link reuses the same
    # slot on the original stack, and the destination may be defined later.
    action = actions[tool, slot]
    if action not in MULTI_TOOL_ACTIONS:
        return (f"unsupported Horizon action {action!r}. "
                "Keeping the configured ID to prevent fallback to the default action.")
    prefix = ""
    if action in MULTI_TOOLS:
        prefix = f"{action} uses the same slot and charges the original tool 0.3 J per paid step. "
        seen = {tool}
        while action in MULTI_TOOLS:
            if slot >= 4 and action != "CARBONADO_MULTI_TOOL":
                return prefix + f"{action} has no slot {slot}. Previously paid charges are kept."
            if action in seen:
                return prefix + f"A cycle through {action} can drain the available charge."
            seen.add(action)
            action = actions.get((action, slot))
    if action in CONSUMING_TOOL_ACTIONS:
        when = "even in creative" if action == "FLASK_OF_KNOWLEDGE" else "outside creative"
        return (prefix + f"{action} can consume the multi-tool itself {when}. "
                "Review this slot before enabling the imported configuration.")
    if action in TOOL_BACKPACK_ACTIONS:
        return (prefix + f"{action} requires an ID line on the tool. "
                "ID: <ID> can create storage, while ID: UUID#number refers to existing storage.")
    if action == "TOME_OF_KNOWLEDGE_SHARING":
        return (prefix + f"{action} reads the tool's second lore line. An empty line binds the tool. "
                "Another player's UUID can transfer research and consume the multi-tool itself outside creative.")
    return prefix.rstrip()


def nested_item_sections(item, data, path, tool_actions):
    if item == "CLIMBING_PICK":
        surfaces = settings_table(data, "launch-amounts", path)
        fields = {}
        for name in surfaces:
            if not isinstance(name, str) or not MATERIAL_NAME.fullmatch(name):
                raise ValueError(f"{path}.launch-amounts contains invalid material {name!r}.")
            fields[json.dumps(name)] = (0.0, JAVA_DOUBLE_MAX)
        quoted = {json.dumps(name): value for name, value in surfaces.items()}
        lines = list(setting_lines(quoted, f"{path}.launch-amounts", fields))
        if lines:
            yield "\n".join(("[climbing-pick.launch-amounts]", *lines))
    if item in MULTI_TOOLS:
        modes = settings_table(data, "mode", path)
        seen = set()
        for index, settings in modes.items():
            key = str(index)
            if not re.fullmatch(r"[0-5]", key) or key in seen:
                raise ValueError(f"{path}.mode has invalid or repeated slot {index!r}.")
            seen.add(key)
            if not isinstance(settings, dict):
                raise ValueError(f"{path}.mode.{key} must be a mapping.")
            fields = {"enabled": bool, "item": str}
            lines = list(setting_lines(settings, f"{path}.mode.{key}", fields))
            if "item" in settings:
                tool_actions[item, int(key)] = settings["item"]
            if lines:
                yield "\n".join((f'[multi-tool.{item}.mode."{key}"]', *lines))


def machine_section(item, data, config):
    path = f"{config}.{item}"
    if item in ("AUTO_ENCHANTER", "AUTO_ENCHANTER_2", "AUTO_DISENCHANTER", "AUTO_DISENCHANTER_2"):
        section = f"enchantment-machines.{item}"
        fields = {
            "use-enchant-level-limit": bool, "use-max-enchants": bool,
            "use-ignored-lores": bool, "ignored-lores": list,
            "enchant-level-limit": (0, 32767), "max-enchants": (0, 32767),
        }
        if item in ("AUTO_ENCHANTER", "AUTO_ENCHANTER_2"):
            fields["override-existing-enchants-lvl"] = bool
    elif item in ITEM_SECTIONS:
        section, fields = ITEM_SECTIONS[item]
    elif item in JERKY_ITEMS:
        section, fields = f"items.{item}", {"saturation-level": (0, JAVA_INT_MAX)}
    elif item in CHANCE_SETTINGS:
        section, bounds, keys = CHANCE_SETTINGS[item]
        data, path = settings_table(data, "chance", path), f"{path}.chance"
        fields = dict.fromkeys(keys, bounds)
    else:
        return None
    lines = list(setting_lines(data, path, fields))
    if item == "BLOCK_PLACER" and any(
        not MATERIAL_NAME.fullmatch(name) for name in data.get("unplaceable-blocks", [])
    ):
        raise ValueError(f"{path}.unplaceable-blocks must use material IDs.")
    return "\n".join((f"[{section}]", *lines)) if lines else None


def collect_world_environments(source):
    file = source / WORLD_ENVIRONMENTS
    if not file.exists():
        return {}
    metadata = mapping(file.read_text(encoding="utf-8"), file)
    if (metadata.keys() != {"format", "worlds"} or type(metadata["format"]) is not int
            or metadata["format"] != 1 or not isinstance(metadata["worlds"], dict)):
        raise ValueError(f"{file}: expected format 1 and a Paper worlds mapping.")
    worlds = {}
    for name, environment in metadata["worlds"].items():
        if not isinstance(name, str) or not name or ";" in name:
            raise ValueError(f"{file}: invalid Paper world name {name!r}.")
        if not isinstance(environment, str) or re.fullmatch(r"[A-Z][A-Z0-9_]*", environment) is None:
            raise ValueError(f"{file}: Invalid Paper world environment {environment!r} for {name!r}.")
        worlds[name] = environment.lower() if environment in GEO_ENVIRONMENTS else "custom"
    return worlds


def availability_fragment(item_config, world_settings, mappings, environments=None):
    sections = []
    if item_config is not None:
        items = mapping(item_config.read_text(encoding="utf-8"), item_config)
        sections.extend(tiered_machine_settings(items, item_config))
        tool_actions = {}
        for item, data in sorted(items.items(), key=lambda row: str(row[0])):
            if not isinstance(item, str) or not PAPER_ITEM_ID.fullmatch(item) or not isinstance(data, dict):
                continue
            # Paper HiddenItem ignores Items.yml, including enchantment and
            # guide switches. World and permission rules still apply.
            if item == "FILLED_FLASK_OF_KNOWLEDGE":
                continue
            flags = [
                f"{flag} = {boolean_setting(data[flag], f'{item_config}: {item}.{flag}')}"
                for flag in ("enabled", "hide-in-guide", "can-be-used-in-workbenches",
                             "allow-enchanting", "allow-disenchanting")
                if flag in data
            ]
            if flags:
                sections.append("\n".join((f"[item-settings.{item}]", *flags)))
            machine = machine_section(item, data, item_config)
            if machine:
                sections.append(machine)
            sections.extend(nested_item_sections(item, data, f"{item_config}.{item}", tool_actions))
        for tool, slot in tool_actions:
            if warning := multi_tool_warning(tool, slot, tool_actions):
                print(f"{item_config}.{tool}.mode.{slot}.item: {warning}", file=sys.stderr)
    environments = environments or {}
    files = {}
    if world_settings is not None:
        if not world_settings.is_dir():
            raise ValueError(f"{world_settings} must be the Paper world-settings directory.")
        files = {file.stem: file for file in paper_files(world_settings, "*.yml")}
    dimensions = set()
    for name in sorted(files.keys() | environments.keys()):
        file = files.get(name)
        dimension = mappings.get(name)
        if dimension is None:
            if file is not None:
                raise ValueError(f"Add --map-world {name}=NAMESPACE:DIMENSION for {file}.")
            continue
        if dimension in dimensions:
            raise ValueError(f"Multiple Paper world settings map to {dimension}.")
        dimensions.add(dimension)
        world = mapping(file.read_text(encoding="utf-8"), file) if file is not None else {}
        stock = world.get("slimefun", {})
        if not isinstance(stock, dict):
            raise ValueError(f"{file}: expected a mapping for the slimefun namespace.")
        header = f"worlds.{json.dumps(dimension)}"
        flags = []
        if name in environments:
            flags.append(f"geo-environment = {json.dumps(environments[name])}")
        if "enabled" in world:
            enabled = boolean_setting(world["enabled"], f"{file}: enabled")
            flags.append(f"enabled = {enabled}")
        if "enabled" in stock:
            enabled = boolean_setting(stock["enabled"], f"{file}: slimefun.enabled")
            flags.append(f"slimefun-enabled = {enabled}")
        if flags:
            sections.append("\n".join((f"[{header}]", *flags)))
        overrides = []
        for item, enabled in sorted(stock.items(), key=lambda row: str(row[0])):
            if isinstance(item, str) and PAPER_ITEM_ID.fullmatch(item):
                value = boolean_setting(enabled, f"{file}: slimefun.{item}")
                overrides.append(f"{item} = {value}")
        if overrides:
            sections.append("\n".join((f"[{header}.items]", *overrides)))
    return "\n\n".join(sections) + "\n" if sections else ""


def collect_geo(source, mappings):
    file = source / "stored-chunks" / "chunks.sfc"
    records = {}
    if not file.is_file():
        return records
    try:
        for key, raw in mapping(file.read_text(encoding="utf-8"), file).items():
            if not isinstance(raw, str):
                raise ValueError(f"Chunk metadata for {key!r} must be a JSON string.")
            data = storage_metadata(raw)
            if not isinstance(data, dict):
                raise ValueError(f"Invalid Paper chunk metadata for {key!r}.")
            supplies = {}
            for resource in GEO_KEYS:
                if resource not in data:
                    continue
                amount = data[resource]
                if (not isinstance(amount, str)
                        or re.fullmatch(r"0|[1-9][0-9]{0,9}", amount) is None
                        or int(amount) >= 1 << 31):
                    raise ValueError(f"Invalid Paper GEO supply for {resource} in chunk {key!r}.")
                supplies[resource] = int(amount)
            if not supplies:
                continue
            if not isinstance(key, str):
                raise ValueError(f"Invalid Paper chunk {key!r}.")
            coordinates = key.split(";")
            if len(coordinates) != 4 or coordinates[1] != "Chunk":
                raise ValueError(f"Invalid Paper chunk {key!r}.")
            world, _, x, z = coordinates
            dimension, (x, _, z) = location(f"{world};{x};0;{z}", mappings)
            address = (dimension, x, z)
            if address in records:
                raise ValueError(f"Multiple Paper GEO records resolve to {address}.")
            records[address] = supplies
    except (ValueError, TypeError, yaml.YAMLError) as error:
        raise ValueError(f"{file.relative_to(source)}: {error}") from error
    return records


def profile_fields(node):
    # Leave nested mappings intact until their ID or slot keys are checked.
    fields = {}
    for name, value in raw_entries(node):
        if name in fields:
            raise ValueError("Duplicate YAML storage key.")
        fields[name] = None if value.tag == "tag:yaml.org,2002:null" else value
    return fields


def collect_backpacks(source, profiles=None):
    records = {}
    directory = profiles if profiles is not None else source / "Players"
    for file in paper_files(directory, "*.yml"):
        if file.name.startswith("._") and PLAYER_FILE.fullmatch(file.name[2:]):
            raise ValueError(f"{file} is not AppleDouble metadata. Check the player snapshot before importing.")
        try:
            owner = UUID(file.stem).hex
        except ValueError:
            continue
        try:
            raw = file.read_bytes().decode("utf-8")
        except UnicodeDecodeError as error:
            raise ValueError(f"{file}: {error}") from error
        bags, issues, seen = {}, [], set()
        # If YAML is truncated before a root node can be composed we can still
        # recognize the literal markers emitted by PaperSyncedProfiles.
        normalized = any(name in raw for name in PM_FIELDS)
        try:
            with paper_document(raw) as (loader, node):
                if node is None or node.tag == "tag:yaml.org,2002:null":
                    continue
                if isinstance(node, yaml.MappingNode):
                    normalized = any(isinstance(k, yaml.ScalarNode) and k.value in PM_FIELDS
                                     for k, _ in node.value)
                profile = profile_fields(node)
                data = profile.get("backpacks")
                # PaperSyncedProfiles emits an explicit empty mapping for an
                # authoritative profile with no bags. Omitting its TOML would
                # allow an older SFP1 fallback to restore obsolete inventories.
                if data is None and not normalized:
                    continue
                if not isinstance(data, yaml.MappingNode):
                    raise ValueError("backpacks must be a mapping.")
                if normalized:
                    revision = profile.get("pm-snapshot-revision")
                    if (not isinstance(revision, yaml.ScalarNode)
                            or revision.tag != "tag:yaml.org,2002:int"
                            or not re.fullmatch(r"[1-9][0-9]{0,18}", revision.value)
                            or int(revision.value) >= 1 << 63):
                        raise ValueError("pm-snapshot-revision must be a positive Java long.")
                    if len(data.value) > 4096:
                        raise ValueError("More than 4096 PM-Sync backpacks.")
                for key, bag in raw_entries(data):
                    try:
                        bag_id = backpack_number(key)
                        if bag_id in seen:
                            bags.pop(bag_id, None)
                            raise ValueError(f"Repeated backpack ID {key!r}.")
                        seen.add(bag_id)
                        bags[bag_id] = backpack_record(loader, bag_id, bag, normalized=normalized)
                    except ValueError as error:
                        if normalized:
                            raise
                        issues.append(str(error))
        except (ValueError, TypeError, yaml.YAMLError) as error:
            if normalized:
                raise ValueError(f"{file}: invalid PM-Sync backpack profile. {error}") from error
            issues.append(str(error))
        if owner in records:
            raise ValueError(f"{file}: More than one profile has this UUID.")
        records[owner] = {"paper_profile": raw, "backpacks": bags, "issues": issues}
    return records


def backpack_number(key):
    number = str(key)
    if re.fullmatch(r"0|[1-9][0-9]{0,9}", number) is None or int(number) >= 1 << 31:
        raise ValueError(f"Invalid backpack ID {key!r}.")
    return int(number)


def backpack_record(loader, key, node, *, normalized=False):
    if not isinstance(node, yaml.MappingNode):
        raise ValueError(f"Backpack {key} must contain its size and contents.")
    bag = profile_fields(node)
    if normalized and bag.keys() - {"size", "contents"}:
        raise ValueError(f"Unexpected fields for backpack {key}.")
    size = loader.construct_object(bag["size"], deep=True) if bag.get("size") else None
    if type(size) is not int or not 9 <= size <= 54 or size % 9:
        raise ValueError(f"Invalid size for backpack {key}.")
    contents = bag.get("contents")
    if (normalized or contents is not None) and not isinstance(contents, yaml.MappingNode):
        raise ValueError(f"Backpack {key} contents must be a slot mapping.")
    slots, issues = ({}, []) if contents is None else decode_slots(loader, contents, backpack_size=size)
    converted = inventory_record(slots, size)
    converted["paper_item_issues"].extend(issues)
    if normalized:
        if converted["paper_item_issues"]:
            raise ValueError(f"Backpack {key}: {converted['paper_item_issues'][0]}")
        # Paper writes only occupied slots, never a null or air placeholder.
        if len(converted["paper_items"]) != len(slots):
            raise ValueError(f"Backpack {key} contains an empty item entry.")
    return {"size": size, **converted}


def render(records, universal=None, players=None, geo=None, geo_settings=None, availability=None,
           researches=None, server_settings=None, permissions=None):
    chunks = defaultdict(list)
    for (dimension, position), record in sorted(records.items()):
        x, _, z = position
        chunks[dimension, x // 16, z // 16].append((position, record))
    def string(value):
        return json.dumps(value, ensure_ascii=False).replace("\x7f", "\\u007f")
    def stack_table(stack):
        components = ", ".join(
            f"{string(key)} = {string(tag)}" for key, tag in sorted(stack["components"].items())
        )
        return (
            f'{{slot = {stack["slot"]}, id = {string(stack["id"])}, '
            f'data_version = {stack["data_version"]}, count = {stack["count"]}, '
            f'components = {{{components}}}}}'
        )
    def item_fields(record):
        yield f"inventory_slots = {record['inventory_slots']}"
        if "inventory" in record:
            yield f"paper_inventory = {string(record['inventory'])}"
        if "paper_filename" in record:
            yield f"paper_filename = {string(record['paper_filename'])}"
        if record["inventory_preset"] is not None:
            yield f"inventory_preset = {string(record['inventory_preset'])}"
        yield "paper_items = ["
        yield from (f"  {stack_table(stack)}," for stack in record["paper_items"])
        yield "]"
        if record["paper_item_issues"]:
            yield f"paper_item_issues = {string(record['paper_item_issues'])}"
    summary = {
        "blocks": sum("metadata" in record for record in records.values()),
        "inventories": sum("inventory" in record for record in records.values()),
        "chunks": len(chunks),
    }
    if universal:
        summary["universal_inventories"] = len(universal)
    if players:
        summary["backpacks"] = sum(len(profile["backpacks"]) for profile in players.values())
    if geo:
        summary["geo_chunks"] = len(geo)
        summary["oil_reserves"] = sum("slimefun-oil" in supplies for supplies in geo.values())
    yield "index.toml", "\n".join(
        ["format = 1", *(f"{key} = {value}" for key, value in summary.items()), ""]
    )
    duplicates = [row for record in records.values() for row in record.get("duplicates", ())]
    if duplicates:
        yield "duplicate-blocks.json", json.dumps(duplicates, ensure_ascii=False, indent=2) + "\n"
    for (dimension, chunk_x, chunk_z), entries in sorted(chunks.items()):
        lines = ["format = 1", f"dimension = {string(dimension)}", ""]
        for position, record in entries:
            lines.extend(("[[records]]", f"position = {list(position)}"))
            if "inventory" in record:
                lines.extend(item_fields(record))
            if "metadata" in record:
                null_keys = sorted(key for key, value in record["metadata"].items() if value is None)
                if null_keys:
                    lines.append(f"null_metadata_keys = {string(null_keys)}")
                lines.append("[records.metadata]")
                for key, value in sorted(record["metadata"].items()):
                    if value is not None:
                        lines.append(f"{string(key)} = {string(value)}")
            lines.append("")
        # Hex makes custom dimension paths predictable even when their IDs contain slashes.
        bucket = f"{dimension.encode().hex()}/{chunk_x}_{chunk_z}.toml"
        yield bucket, "\n".join(lines)
    for (dimension, x, z), supplies in sorted((geo or {}).items()):
        yield f"geo/{dimension.encode().hex()}/{x}_{z}.toml", "\n".join((
            "format = 1", f"dimension = {string(dimension)}", f"chunk = [{x}, {z}]",
            *(f"{key} = {amount}" for key, amount in supplies.items()), "",
        ))
    for preset, row in sorted((universal or {}).items()):
        yield f"universal/{preset.encode().hex()}.toml", "\n".join((
            "format = 1", f"preset = {string(preset)}", f"paper_slots = {row['paper_slots']}",
            *item_fields(row), "",
        ))
    for uuid, profile in sorted((players or {}).items()):
        lines = ["format = 1", f"player = {string(uuid)}",
                 f"paper_profile = {string(profile['paper_profile'])}", ""]
        if profile["issues"]:
            lines.append(f"paper_profile_issues = {string(profile['issues'])}")
        if not profile["backpacks"]:
            lines.append("backpacks = []")
        for bag_id, bag in sorted(profile["backpacks"].items()):
            lines.extend(("[[backpacks]]", f"id = {bag_id}", f"size = {bag['size']}",
                          *item_fields(bag), ""))
        yield f"backpacks/{uuid}.toml", "\n".join(lines)
    if geo_settings is not None:
        yield "settings-geo.toml", "\n".join((
            "[geo-resources]",
            *(f"{key} = {str(enabled).lower()}" for key, enabled in geo_settings.items()),
            "",
        ))
    if availability is not None:
        yield "settings-item-availability.toml", availability
    if researches is not None:
        yield "settings-researches.toml", researches
    if server_settings is not None:
        yield "settings-server.toml", server_settings
    if permissions is not None:
        yield "settings-item-permissions.toml", permissions


def publish(output, records, universal=None, players=None, geo=None, geo_settings=None,
            availability=None, researches=None, server_settings=None, permissions=None):
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".storage-import-", dir=output.parent) as temp:
        stage = Path(temp) / "snapshot"
        stage.mkdir()
        fragments = render(records, universal, players, geo, geo_settings, availability, researches, server_settings, permissions)
        for name, text in fragments:
            data = text.encode("utf-8")
            if len(data) > DATA_FILE_MAX:
                raise ValueError(f"Import chunk {name} exceeds Horizon's 64 MiB data file limit.")
            file = stage / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(data)
        if output.exists():
            files = sorted(file.relative_to(stage) for file in stage.rglob("*") if file.is_file())
            existing = sorted(file.relative_to(output) for file in output.rglob("*") if file.is_file())
            if files == existing and all(
                (stage / file).read_bytes() == (output / file).read_bytes() for file in files
            ):
                return
            raise ValueError(f"Existing import differs at {output}. Choose a new directory.")
        stage.rename(output)


def paper_backup_file(parts):
    # A zipped PaperStorageExporter snapshot can also contain Players.
    # Use the same UUID file names the exporter normalizes.
    if len(parts) == 2 and parts[0] == "Players":
        return PLAYER_FILE.fullmatch(parts[1].removeprefix("._")) is not None
    if len(parts) == 3 and parts[0] == "stored-blocks":
        return parts[2].endswith(".sfb")
    if len(parts) == 2 and parts[0] in {"stored-inventories", "universal-inventories"}:
        return parts[1].endswith(".sfi")
    return parts in (["stored-chunks", "chunks.sfc"], [WORLD_ENVIRONMENTS])


@contextmanager
def paper_snapshot(source):
    if source.is_dir():
        if not any((source / name).is_dir() for name in STORAGE_DIRECTORIES):
            raise ValueError("The directory does not contain a Paper Slimefun storage directory.")
        yield source
        return
    if not source.is_file() or source.suffix.lower() != ".zip":
        raise ValueError("Use a Paper Slimefun storage directory, snapshot ZIP or block-backups ZIP.")
    with ZipFile(source) as archive, tempfile.TemporaryDirectory(prefix="slimefun-paper-backup-") as temp:
        root = Path(temp)
        paths = set()
        for entry in archive.infolist():
            parts = entry.filename.removesuffix("/").split("/")
            if any(part in ("", ".", "..") or "\\" in part for part in parts):
                raise ValueError(f"Invalid path in Paper backup: {entry.filename!r}.")
            if entry.is_dir() or not paper_backup_file(parts):
                continue
            if stat.S_IFMT(entry.external_attr >> 16) not in (0, stat.S_IFREG):
                raise ValueError(f"Nonregular file in Paper backup: {entry.filename!r}.")
            if entry.flag_bits & 1:
                raise ValueError(f"Encrypted file in Paper backup: {entry.filename!r}.")
            path = root.joinpath(*parts)
            if path in paths:
                raise ValueError(f"Repeated file in Paper backup: {entry.filename!r}.")
            paths.add(path)
            path.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(entry) as src, path.open("xb") as dst:
                shutil.copyfileobj(src, dst)
        if not paths - {root / WORLD_ENVIRONMENTS}:
            raise ValueError("The ZIP does not contain any Slimefun storage records.")
        yield root


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paper_storage", type=Path)
    parser.add_argument("horizon_import_dir", type=Path)
    parser.add_argument("--map-world", action="append", default=[], metavar="PAPER=DIMENSION")
    parser.add_argument("--duplicate-blocks", choices=("error", "first"), default="error",
                        help="fail on duplicate block locations (default) or keep the first .sfb "
                             "in filename order and record conflicts in duplicate-blocks.json")
    parser.add_argument("--player-profiles", type=Path, metavar="PLAYERS_DIRECTORY",
                        help="explicitly replace the source Players directory with an exported snapshot")
    parser.add_argument("--resources-config", type=Path, metavar="RESOURCES_YML",
                        help="export the stock Paper GEO resource toggles as a TOML section")
    parser.add_argument("--research-config", type=Path, metavar="RESEARCHES_YML",
                        help="export Paper Researches.yml topic enable and cost overrides")
    parser.add_argument("--item-config", type=Path, metavar="ITEMS_YML",
                        help="convert Paper Items.yml availability and supported item behavior settings")
    parser.add_argument("--permission-config", type=Path, metavar="PERMISSIONS_YML",
                        help="export per-item Paper permission nodes and guide lore")
    parser.add_argument("--server-config", type=Path, metavar="CONFIG_YML",
                        help="export supported Paper config.yml behavior settings to a separate TOML fragment")
    parser.add_argument("--world-settings", type=Path, metavar="WORLD_SETTINGS_DIRECTORY",
                        help="export the Paper stock Slimefun world and item availability flags")
    args = parser.parse_args()
    source = args.paper_storage.resolve()
    output = args.horizon_import_dir.resolve()
    profiles = args.player_profiles.resolve() if args.player_profiles is not None else None
    worlds = dict(WORLDS)
    for pair in args.map_world:
        paper, separator, dimension = pair.partition("=")
        if (not separator or not paper or ";" in paper or DIMENSION.fullmatch(dimension) is None
                or any(part in ("", ".", "..") for part in dimension.partition(":")[2].split("/"))):
            parser.error(f"Invalid world mapping {pair!r}.")
        worlds[paper] = dimension
    if profiles is not None and not profiles.is_dir():
        parser.error("--player-profiles must point to an exported Players directory.")
    world_settings = args.world_settings.resolve() if args.world_settings else None
    permission_config = args.permission_config.resolve() if args.permission_config else None
    for original in (source, profiles, world_settings, permission_config):
        if original is not None and (output.is_relative_to(original) or original.is_relative_to(output)):
            parser.error("The import directory and Paper data must be separate.")
    try:
        geo_settings = collect_geo_settings(args.resources_config) if args.resources_config else None
        server_settings, loading = migration_settings(args.server_config)
        with paper_snapshot(source) as root:
            environments = collect_world_environments(root)
            availability = availability_fragment(args.item_config, world_settings, worlds, environments)
            if not availability and args.item_config is None and world_settings is None:
                availability = None
            records = collect(root, worlds, duplicate_blocks=args.duplicate_blocks, **loading)
            universal = collect_universal(root)
            players = collect_backpacks(root, profiles)
            geo = collect_geo(root, worlds)
        research_settings = research_fragment(args.research_config) if args.research_config else None
        permissions = permission_fragment(permission_config) if permission_config else None
        publish(output, records, universal, players, geo, geo_settings, availability, research_settings, server_settings, permissions)
    except (OSError, ValueError, BadZipFile, yaml.YAMLError) as error:
        parser.error(str(error))
    print(f"Prepared an import with {len(records)} block or inventory locations, "
          f"{len(universal)} universal inventories, {len(players)} backpack profiles, "
          f"and {len(geo)} GEO chunks.")
    if (output / "duplicate-blocks.json").is_file():
        print(f"Review the duplicate block records in {output / 'duplicate-blocks.json'} before restoring.")
    if server_settings is not None:
        print(f"Merge the server settings in {output / 'settings-server.toml'} into slimefun-server.toml.")
    if geo_settings is not None:
        print(f"Merge the stock GEO resource settings in {output / 'settings-geo.toml'} "
              "into slimefun-server.toml.")
    if availability is not None:
        print(f"Merge the stock item, machine and world settings in {output / 'settings-item-availability.toml'} "
              "into slimefun-server.toml.")
    if research_settings is not None:
        print(f"Merge the research overrides in {output / 'settings-researches.toml'} "
              "into slimefun-server.toml.")
    if permissions is not None:
        print(f"Merge the item permissions in {output / 'settings-item-permissions.toml'} "
              "into slimefun-server.toml.")


if __name__ == "__main__":
    main()
