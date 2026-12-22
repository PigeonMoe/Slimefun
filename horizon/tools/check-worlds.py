#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run Slimefun's Horizon 26.4.1 world regressions in disposable homes."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

CLIENT = "horizon-client"
PEARLS = (
    "game::region_entities_tests::a_far_pearl_cannot_take_a_rider_whose_dismount_was_denied",
    "game::region_entities_tests::a_far_pearl_checks_the_throwers_current_boots_at_the_destination",
    "game::region_entities_tests::a_far_pearl_routes_only_the_authorized_target_and_hurts_after_arrival",
    "game::region_entities_tests::a_pearl_that_lands_in_another_region_takes_its_thrower_there",
    "game::server_travel::pearl_owner_tests::a_pearl_in_the_overworld_takes_its_owner_out_of_the_nether",
)
REGIONS = (
    "game::region_landing_tests::a_level_teleport_of_a_regions_player_hands_them_off_with_no_landing",
    "game::region_teleport_tests::region_pearls::a_players_pearls_leave_with_them_and_come_back_in_the_region_that_holds_each",
    "game::region_teleport_tests::region_pearls::a_pearl_that_lands_takes_its_thrower_whichever_region_it_lands_in",
)


def manifest(root, file, package):
    names = []
    path = root / "tools/ci/ignored-tests" / (file + ".txt")
    for number, row in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        fields = row.partition("#")[0].split()
        if not fields:
            continue
        if len(fields) != 5 or fields[0] != package or fields[2:] != ["lib", "daily", "resources"]:
            raise SystemExit(f"Unexpected test row in {path} at line {number}")
        names.append(fields[1])
    if not names or len(names) != len(set(names)):
        raise SystemExit(f"Empty or duplicate test list in {path}")
    return names


def cases(root, suite):
    if suite == "pearls":
        return {CLIENT: PEARLS}
    if suite == "regions":
        return {CLIENT: REGIONS}
    result = {}
    for package in [CLIENT, "horizon-client-lib", "horizon-world"]:
        result[package] = manifest(root, f"daily-{package}-pigeon-plugins", package)
    for name in ("menu-toss", "pigeon-passenger-travel", "pigeon-menu-gestures"):
        result[CLIENT].extend(manifest(root, name, CLIENT))
    if len(result[CLIENT]) != len(set(result[CLIENT])):
        raise SystemExit("Duplicate plugin test")
    return result


def build(root, package, env):
    output = subprocess.check_output(
        ["cargo", "test", "--locked", "-p", package, "--lib", "--no-run",
         "--message-format=json-render-diagnostics"], cwd=root, env=env, text=True,
    )
    binary, = [
        row["executable"] for row in map(json.loads, output.splitlines())
        if row.get("reason") == "compiler-artifact" and row.get("executable")
        and row["target"]["name"] == package.replace("-", "_") and row["profile"]["test"]
    ]
    return binary


def run(binary, names, env, threads):
    with tempfile.TemporaryDirectory(prefix="slimefun-world-") as tmp:
        scratch = Path(tmp).resolve()
        local = env.copy()
        for key in ("HORIZON_SERVER_DIR", "HORIZON_PANEL_ACCESS_KEY", "HORIZON_EULA",
                    "HORIZON_PIGEONAUTH_URL", "HORIZON_PIGEONAUTH_KEY", "HORIZON_PIGEONAUTH_OFFLINE_HOST"):
            local.pop(key, None)
        for key in ("HORIZON_HOME", "HORIZON_LAUNCHER_HOME", "HORIZON_GAME_DIR",
                    "HORIZON_LAUNCHER_TRASH", "HORIZON_LAUNCHER_CLIPBOARD",
                    "HORIZON_LAUNCHER_DESKTOP", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "TMPDIR"):
            (scratch / key).mkdir()
            local[key] = str(scratch / key)
        cwd = local["HORIZON_GAME_DIR"]
        command = [binary, "--ignored", "--exact", *names]
        lines = subprocess.check_output([*command, "--list"], cwd=cwd, env=local, text=True)
        listed = {line.removesuffix(": test") for line in lines.splitlines() if line.endswith(": test")}
        if listed != set(names):
            raise SystemExit(f"Missing or unexpected tests: {sorted(set(names) ^ listed)}")
        return subprocess.run([*command, f"--test-threads={threads}"], cwd=cwd, env=local).returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, required=True, help="Horizon source checkout")
    parser.add_argument("--suite", choices=("pearls", "plugins", "regions"), default="pearls")
    parser.add_argument("--resources", type=Path, default=os.getenv("HORIZON_TEST_RESOURCES"))
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--list-only", action="store_true", help="print the plan without building")
    parser.add_argument("--binaries", type=Path, help="use prebuilt lib tests named by Cargo package")
    args = parser.parse_args()
    root = args.engine.resolve(strict=True)
    plan = cases(root, args.suite)
    if args.list_only:
        for package, names in plan.items():
            for name in names:
                print(package, name)
        return 0
    if not args.resources or args.threads < 1:
        parser.error("provide 26.4.1 resources and a positive thread count")
    resources = args.resources.resolve(strict=True)
    data = json.loads((resources / "horizon-resources.json").read_bytes())
    if (data.get("minecraft"), data.get("data_version")) != ("26.4.1", 5141):
        parser.error("expected Minecraft 26.4.1 and data version 5141")
    env = dict(os.environ, HORIZON_TEST_RESOURCES=str(resources), HORIZON_NO_AUDIO="1",
               HORIZON_LAUNCHER_NO_SELF_UPDATE="1", HORIZON_TELEMETRY_URL="off",
               RUSTUP_TOOLCHAIN=(root / "tools/ci/rust-version").read_text().strip())
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    env.setdefault("RUST_MIN_STACK", str(32 * 1024 * 1024))
    failed = False
    for package, names in plan.items():
        binary = ((args.binaries / package).resolve(strict=True) if args.binaries
                  else build(root, package, env))
        # Keep each transfer's listeners and world independent, even on failure.
        size = 32 if args.suite == "plugins" else 1
        print(f"{package} ({len(names)} tests) using {binary}", flush=True)
        for index in range(0, len(names), size):
            if run(binary, names[index:index + size], env, args.threads):
                failed = True
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
