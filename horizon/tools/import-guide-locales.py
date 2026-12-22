#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Regenerate Horizon's guide language picker and message tables from Paper."""
import base64
import json
import re
import struct
import uuid
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
LANGUAGES = ROOT / "src/main/resources/languages"
PRESETS = ROOT / (
    "src/main/java/io/github/thebusybiscuit/slimefun4/core/services/localization/LanguagePreset.java"
)
OUTPUT = ROOT / "horizon/src/guide/locales.json"
COMMAND_OUTPUT = OUTPUT.with_name("command-locales.json")
PRESET = re.compile(r'^    [A-Z_]+\("([^"]+)", (?:[^"]+)?"([0-9a-f]+)"\)[,;]$', re.M)


def read(path):
    # Bukkit recognizes the language code "no" as a mapping key (and strings
    # such as "On" as translated labels), never as a YAML 1.1 boolean.
    return yaml.load(path.read_text(encoding="utf-8"), Loader=yaml.BaseLoader) or {}


def keys(data, prefix=""):
    for key, value in data.items():
        path = f"{prefix}{key}"
        yield path
        if isinstance(value, dict):
            yield from keys(value, f"{path}.")


def flag(texture):
    url = f"http://textures.minecraft.net/texture/{texture}"
    value = json.dumps({"textures": {"SKIN": {"url": url}}}, separators=(",", ":"))
    profile = uuid.uuid5(uuid.NAMESPACE_URL, url)
    return [list(struct.unpack(">4i", profile.bytes)), base64.b64encode(value.encode()).decode()]


def main():
    presets = dict(PRESET.findall(PRESETS.read_text(encoding="utf-8")))
    sources = {}
    selectable = []
    # Locale folders outside LanguagePreset can be configured as the server's
    # fallback, but only presets with resources belong in the player picker.
    for code in [*presets, "hi", "si"]:
        language = LANGUAGES / code
        if (language / "messages.yml").is_file():
            sources[code] = {path.stem: read(path) for path in language.glob("*.yml")}
            if code in presets:
                selectable.append(code)

    english = set(key for content in sources["en"].values() for key in keys(content))
    packs = {}
    command_packs = {}
    for code, files in sources.items():
        messages = files["messages"]
        commands = messages.get("commands", {})
        command_pack = {name: messages.get("messages", {}).get(name)
                        for name in ("no-permission", "disabled-item", "disabled-in-world", "not-researched",
                                     "only-players", "researching-is-disabled", "no-tome-yourself",
                                     "radiation", "multimeter", "diet-cookie", "bee-suit-slow-fall",
                                     "piglin-barter", "no-iron-golem-heal", "not-enough-xp",
                                     "fire-extinguish", "hungry", "no-pvp",
                                     "give-research", "invalid-research", "not-online", "usage", "unknown-player",
                                     "give-item", "given-item", "invalid-amount", "invalid-item")}
        fortunes = messages.get("messages", {}).get("fortune-cookie")
        if isinstance(fortunes, list) and fortunes:
            command_pack["fortune-cookie"] = fortunes
        command_pack["actionbar.radiation"] = messages.get("actionbar", {}).get("radiation")
        command_pack["brewing_stand.not-working"] = messages.get("brewing_stand", {}).get("not-working")
        for key in ("no-stack", "already-open"):
            command_pack[f"backpack.{key}"] = messages.get("backpack", {}).get(key)
        command_pack["anvil.not-working"] = messages.get("anvil", {}).get("not-working")
        command_pack["cauldron.no-discoloring"] = messages.get("cauldron", {}).get("no-discoloring")
        command_pack["inventory.no-access"] = messages.get("inventory", {}).get("no-access")
        android = messages.get("android", {})
        scripts = android.get("scripts", {})
        for group, labels, mapping in [
            ("android", ("started", "stopped"), android),
            ("android.scripts", ("already-uploaded", "editor", "too-long", "enter-name", "uploaded"), scripts),
            ("android.scripts.rating", ("own", "already"), scripts.get("rating", {})),
            ("android.scripts.instructions",
             sources["en"]["messages"]["android"]["scripts"]["instructions"],
             scripts.get("instructions", {})),
            ("commands.backpack", ("invalid-id", "player-never-joined", "backpack-does-not-exist",
                                    "restored-backpack-given"), commands.get("backpack", {})),
            ("commands.charge", ("charge-success", "not-rechargeable"), commands.get("charge", {})),
        ]:
            for key in labels:
                command_pack[f"{group}.{key}"] = mapping.get(key)
        gps = messages.get("gps", {})
        for key in ("deathpoint", "status-online", "status-offline"):
            command_pack[f"gps.{key}"] = gps.get(key)
        teleporter = messages.get("machines", {}).get("TELEPORTER", {})
        for key in ("title", "time", "tooltip"):
            command_pack[f"machines.TELEPORTER.gui.{key}"] = teleporter.get("gui", {}).get(key)
        for key in ("new", "added", "max", "duplicate"):
            command_pack[f"gps.waypoint.{key}"] = gps.get("waypoint", {}).get(key)
        command_pack["research.reset"] = commands.get("research", {}).get("reset")
        command_pack["villagers.no-trading"] = messages.get("villagers", {}).get("no-trading")
        for item, keys_to_import in [
            ("talisman", ("anvil", "miner", "farmer", "hunter", "lava", "water", "angel", "fire",
                          "magician", "traveller", "warrior", "knight", "whirlwind", "wizard", "caveman", "wise")),
            ("multi-tool", ("mode-change", "not-shears")),
            ("tape-measure", ("no-anchor", "wrong-world", "distance", "anchor-set")),
            ("pickaxe-of-the-seeker", ("no-ores",)),
            ("auto-crafting", ("recipe-set", "recipe-removed", "temporarily-disabled",
                               "re-enabled", "no-recipes", "missing-chest", "select-a-recipe",
                               "recipe-unavailable")),
            ("climbing-pick", ("dual-wielding", "wrong-material")),
            ("enchantment-rune", ("fail", "no-enchantment", "success")),
            ("soulbound-rune", ("fail", "success")),
        ]:
            outcomes = messages.get("messages", {}).get(item, {})
            for key in keys_to_import:
                command_pack[f"{item}.{key}"] = outcomes.get(key)
        for key in ("inventory-empty", "pattern-not-found", "unknown-material", "wrong-item",
                    "full-inventory", "ignition-chamber-no-flint"):
            command_pack[f"machines.{key}"] = messages.get("machines", {}).get(key)
        for machine, keys_to_import in [
            ("TELEPORTER", ("teleporting", "teleported", "cancelled")),
            ("GPS_CONTROL_PANEL", ("title", "transmitters", "waypoints")),
            ("ANCIENT_ALTAR", ("not-enough-pedestals", "unknown-catalyst", "unknown-recipe")),
            ("ANCIENT_PEDESTAL", ("obstructed",)),
            ("HOLOGRAM_PROJECTOR", ("enter-text", "inventory-title")),
            ("ELEVATOR", ("no-destinations", "pick-a-floor", "current-floor", "click-to-teleport",
                          "enter-name", "named", "editor-title")),
            ("CARGO_NODES", ("connected", "not-connected", "must-be-placed")),
            ("INDUSTRIAL_MINER", ("already-running", "no-fuel", "no-permission", "full-chest",
                                  "destroyed", "piston-facing", "piston-space", "finished")),
        ]:
            machine_messages = messages.get("machines", {}).get(machine, {})
            for key in keys_to_import:
                command_pack[f"machines.{machine}.{key}"] = machine_messages.get(key)
        for name, command in commands.items():
            if isinstance(command, str) and name in sources["en"]["messages"]["commands"]:
                command_pack[name] = command
            elif isinstance(command, dict):
                if isinstance(command.get("description"), str):
                    command_pack[name] = command["description"]
                if name == "debug":
                    command_pack.update({f"debug.{key}": value for key, value in command.items()
                                         if key != "description"})
        command_packs[code] = command_pack
        available = set(key for content in files.values() for key in keys(content))
        geo_resources = files.get("resources", {})
        gps = messages.get("gps", {})
        auto_crafting = messages.get("messages", {}).get("auto-crafting") or {}
        recipe_tooltips = auto_crafting.get("tooltips") or {}
        packs[code] = {
            **({"flag": flag(presets[code])} if code in presets else {}),
            "progress": round(100 * len(available & english) / len(english), 2),
            "guide": messages.get("guide", {}),
            "languages": messages.get("languages", {}),
            "research-messages": {
                "unlocked": messages.get("messages", {}).get("unlocked"),
                **messages.get("messages", {}).get("research", {}),
            },
            "categories": files["categories"].get("slimefun", {}),
            "researches": files["researches"].get("slimefun", {}),
            "geo": {
                "tooltips": geo_resources.get("tooltips", {}),
                "resources": {
                    key: geo_resources.get("resources", {}).get("slimefun", {}).get(key)
                    for key in ("oil", "nether_ice", "salt", "uranium")
                },
                "insufficient-complexity": gps.get("insufficient-complexity"),
                "scan-required": gps.get("geo", {}).get("scan-required"),
            },
            "auto-crafting": {
                "select": auto_crafting.get("select"),
                "tooltips": {
                    state: recipe_tooltips.get(state) or None
                    for state in ("enabled", "disabled")
                },
            },
            "recipes": {
                **files["recipes"].get("slimefun", {}),
                **{f"minecraft:{key}": value for key, value in files["recipes"].get("minecraft", {}).items()},
            },
            **({"items": files["items"]} if "items" in files and code != "zh-CN" else {}),
        }

    data = {
        "order": selectable,
        "presets": list(presets),
        "default": flag("11b3188fd44902f72602bd7c2141f5a70673a411adb3d81862c69e536166b"),
        "help": flag("3edd20be93520949e6ce789dc4f43efaeb28c717ee6bfcbbe02780142f716"),
        "packs": packs,
    }
    entries = [
        f'  {json.dumps(code)}:{json.dumps(pack, ensure_ascii=False, separators=(",", ":"))}'
        for code, pack in command_packs.items()
    ]
    COMMAND_OUTPUT.write_text("{\n" + ",\n".join(entries) + "\n}\n", encoding="utf-8")
    OUTPUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    # Cargo packages only horizon/src. Keep PostSetup's original ID mapping,
    # including page anchors, without a dependency on Paper at runtime.
    OUTPUT.with_name("wiki.json").write_bytes((LANGUAGES.parent / "wiki.json").read_bytes())


if __name__ == "__main__":
    main()
