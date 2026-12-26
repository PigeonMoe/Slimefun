#!/usr/bin/env python3
"""Prepare Slimefun research imports from Paper player profiles."""

import argparse
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import tempfile
from uuid import UUID

import yaml


# Keep this metadata separate from namespaced unlocks and numeric aliases.
GUIDE_ISSUED = "pm-guide-issued=true"
GUIDE_PENDING = "pm-guide-issued=false"
GUIDE_UNKNOWN = "pm-guide-issued=unknown"
MAX_RESEARCHES = 16_384


def valid_research_key(key):
    return (isinstance(key, str) and len(key) <= 512
            and re.fullmatch(r"[a-z0-9._-]+:[a-z0-9/._-]+", key) is not None)


class ProfileLoader(yaml.SafeLoader):
    def construct_document(self, node):
        # Like the backpack importer, inspect the exact root-level revision
        # before YAML 1.1 can turn e.g. 023 into an otherwise valid 19.
        if isinstance(node, yaml.MappingNode):
            for field, value in node.value:
                if field.value == "pm-snapshot-revision" and (
                        not isinstance(value, yaml.ScalarNode)
                        or value.tag != "tag:yaml.org,2002:int"
                        or not re.fullmatch(r"[1-9][0-9]{0,18}", value.value)):
                    raise ValueError("pm-snapshot-revision must be a positive Java long.")
        return super().construct_document(node)

    def construct_mapping(self, node, deep=False):
        # Integer.valueOf uses decimal. Refuse ambiguous YAML 1.1 numbers
        # before SafeLoader can turn an unquoted 023 into research 19.
        for field, values in node.value:
            if field.value == "researches" and isinstance(values, yaml.MappingNode):
                for key, _ in values.value:
                    if (key.tag == "tag:yaml.org,2002:int"
                            and not re.fullmatch(r"[+-]?(?:0|[1-9][0-9]*)", key.value)):
                        raise ValueError(f"Ambiguous Paper research ID {key.value!r}.")
        mapping = super().construct_mapping(node, deep=deep)
        if len(mapping) != len(node.value):
            raise ValueError(f"Duplicate YAML key near line {node.start_mark.line + 1}.")
        return mapping


def catalog_object(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("Duplicate field in the Paper catalog.")
    return fields


def research_number(value, source):
    # PlayerSyncService.bootstrap parses string keys with Integer.valueOf.
    # Negative Java ints are valid. Python booleans also compare equal to 0/1.
    if isinstance(value, str) and re.fullmatch(r"[+-]?\d+", value):
        value = int(value, 10)
    if type(value) is not int or not -(1 << 31) <= value < (1 << 31):
        raise ValueError(f"Invalid Paper research ID {value!r} in {source}.")
    return value


def read_research_ids(path):
    catalog = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=catalog_object)
    if catalog.get("format") != 1:
        raise ValueError("Expected a version 1 Paper catalog from runtime-smoke.")
    keys = defaultdict(set)
    for research in catalog["researches"]:
        identifier = research["id"]
        if not valid_research_key(identifier):
            raise ValueError(f"Invalid research key in {path.name}.")
        aliases = keys[research_number(research["legacy_id"], path.name)]
        if identifier.startswith("slimefun:"):
            aliases.add(identifier)
    return keys


def collect(players, keys):
    exports = {}
    unknown = set()
    # Paper omits disabled topics from its live catalog. A previously earned
    # explicit key still names its topic. A bare number needs the receiving
    # server's registered topics, since several stock topics share numbers.
    definitions = Path(__file__).resolve().parents[1] / "src" / "knowledge_researches.tsv"
    stock = {f"slimefun:{key}": int(number) for key, _, number in
             (line.split("\t") for line in definitions.read_text(encoding="utf8").splitlines())}
    stock_numbers = set(stock.values())
    seen = set()
    for source in sorted(players.glob("*.yml")):
        try:
            player_id = UUID(source.stem).hex
        except ValueError:
            continue
        if player_id in seen:
            raise ValueError(f"Duplicate source profiles for player {player_id}.")
        seen.add(player_id)
        try:
            profile = yaml.load(source.read_text(encoding="utf-8"), Loader=ProfileLoader)
        except ValueError as error:
            raise ValueError(f"{source.name}: {error}") from error
        if profile is None:
            continue
        if not isinstance(profile, dict):
            raise ValueError(f"{source.name} must contain a player profile mapping.")
        # The v2 exporter always includes the namespaced key list. A truncated
        # PM profile must not be treated as a legacy list of numeric grants.
        normalized = any(key in profile for key in (
            "pm-snapshot-revision", "pm-research-keys", "pm-guide-issued"))
        researches = profile.get("researches", {})
        if researches is None and not normalized:
            researches = {}
        if not isinstance(researches, dict):
            raise ValueError(f"{source.name} must contain research IDs as a mapping.")

        unlocked = set()
        if normalized:
            revision = profile.get("pm-snapshot-revision")
            keys_in_snapshot = profile.get("pm-research-keys")
            guide_issued = profile.get("pm-guide-issued", False)
            if (type(revision) is not int or not 0 < revision < (1 << 63)
                    or not isinstance(keys_in_snapshot, list)
                    or any(type(value) is not bool for value in researches.values())
                    or type(guide_issued) is not bool
                    or max(len(keys_in_snapshot), len(researches)) > MAX_RESEARCHES
                    or any(not valid_research_key(key) for key in keys_in_snapshot)
                    or len(set(keys_in_snapshot)) != len(keys_in_snapshot)):
                raise ValueError(f"{source.name} contains invalid PM-Sync research metadata.")
            # Explicit false requests the first network initialization, even
            # for returning players. Older lists without the field do not.
            if "pm-guide-issued" in profile:
                unlocked.add(GUIDE_ISSUED if guide_issued else GUIDE_PENDING)
            for identifier in keys_in_snapshot:
                unlocked.add(identifier if identifier in stock else f"pm-key={identifier}")
        numbers = set()
        for legacy_id, stored in researches.items():
            key = research_number(legacy_id, source.name)
            if key in numbers:
                raise ValueError(f"Duplicate research ID {key} in {source.name}.")
            numbers.add(key)
            # LegacyStorage checks key presence rather than the stored Boolean value.
            if stored is None:
                continue
            aliases = keys.get(key, set())
            if normalized:
                aliases = aliases.intersection(stock)
            if aliases:
                unlocked.update(aliases)
            elif key not in keys and key in stock_numbers:
                unlocked.add(f"legacy:{key}")
            elif normalized and key not in stock_numbers:
                unlocked.add(f"pm-id={key}")
            else:
                # A stock number assigned exclusively to an addon must
                # never be replayed as SFP1, where it would unlock stock.
                unknown.add(key)
        if not unlocked:
            continue
        exports[player_id] = unlocked
    return exports, unknown


def write_imports(path, exports):
    path.mkdir(parents=True, exist_ok=True)
    rows = {}
    for player_id, ids in exports.items():
        guide = ids.intersection({GUIDE_ISSUED, GUIDE_PENDING})
        if len(guide) > 1:
            raise ValueError(f"Conflicting PM-Sync guide state for {player_id}.")
        if any(key.startswith(("pm-key=", "pm-id=")) for key in ids):
            version = 4
            lines = [next(iter(guide), GUIDE_UNKNOWN), *sorted(ids - guide)]
        elif guide:
            version = 3
            lines = [*guide, *sorted(ids - guide)]
        else:
            version = 2 if any(key.startswith("legacy:") for key in ids) else 1
            lines = sorted(ids)
        text = "\n".join([f"slimefun-research-import-v{version}", player_id, *lines, ""])
        if len(text.encode("utf-8")) > 64 * 1024:
            raise ValueError(f"Research import for {player_id} exceeds the 64 KiB runtime limit.")
        rows[f"{player_id}.txt"] = text
    for filename, text in rows.items():
        destination = path / filename
        if destination.is_symlink() or (destination.exists() and destination.read_text(encoding="utf-8") != text):
            raise ValueError(f"Existing research import differs at {destination}.")
    with tempfile.TemporaryDirectory(prefix=".research-import-", dir=path) as temporary:
        for filename, text in rows.items():
            staged = Path(temporary) / filename
            staged.write_text(text, encoding="utf-8")
            destination = path / filename
            try:
                os.link(staged, destination)
            except FileExistsError:
                if destination.is_symlink() or destination.read_text(encoding="utf-8") != text:
                    raise ValueError(f"Existing research import differs at {destination}.") from None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paper_catalog", type=Path)
    parser.add_argument("paper_players", type=Path)
    parser.add_argument("horizon_import_dir", type=Path)
    args = parser.parse_args()
    source = args.paper_players.resolve()
    destination = args.horizon_import_dir.resolve()
    if not source.is_dir():
        parser.error("paper_players must point to the Slimefun Players directory.")
    if destination.is_relative_to(source) or source.is_relative_to(destination):
        parser.error("The research import directory and Paper data must be separate.")
    try:
        exports, unknown = collect(source, read_research_ids(args.paper_catalog))
        if unknown:
            ids = ", ".join(map(str, sorted(unknown)))
            parser.error(f"The Paper catalog is missing legacy research IDs {ids}.")
        write_imports(destination, exports)
    except (OSError, ValueError, TypeError, KeyError, yaml.YAMLError) as error:
        parser.error(str(error))
    print(f"Prepared research imports for {len(exports)} players.")


if __name__ == "__main__":
    main()
