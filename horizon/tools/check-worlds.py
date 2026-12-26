#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run Slimefun's Horizon 26.4.1 world regressions in disposable homes."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

CLIENT = "horizon-client"
LAN = "horizon-client-lib"
PLUGIN_MANIFESTS = (
    "menu-toss", "pigeon-passenger-travel", "pigeon-menu-gestures",
    "container-click", "mod-menu-replace", "menu-slot-changed", "menu-slot-gives",
    "menu-slot-kinds", "daily-horizon-client-menu-discard-carried",
    "blockless-menu-buttons", "daily-horizon-client-menu-click-snapshot",
    "daily-horizon-client-menu-closes-dialog", "daily-horizon-client-dead-player-menus",
    "daily-horizon-client-action-permissions", "daily-horizon-client-permission-player-ref",
    "daily-horizon-client-consumption-sync", "daily-horizon-client-item-consumption",
    "daily-horizon-client-current-menu", "daily-horizon-client-inventory-unknown-item",
    "menu-destroy-carried", "daily-horizon-client-mod-screen-detached-menu",
)
REGION_MANIFESTS = (
    "daily-horizon-client-cross-region-player-actions",
    "daily-horizon-client-ender-pearls-with-player",
    "daily-horizon-client-region-block-hooks",
)
# These are ordinary LAN tests with a temporary authentication backend. Pin
# their full names so that an old engine binary cannot silently skip a case.
AUTH = tuple("lan::pigeon_auth::tests::" + name for name in (
    "sidecar_version_uses_keyed_status_with_an_empty_fallback_for_older_sidecars",
    "verified_players_receive_a_dismissible_password_dialog_in_play",
    "premium_setup_accepts_immediate_format_corrections_and_reports_the_cooldown",
    "an_unavailable_premium_observation_retries_once_at_a_time_after_world_load",
    "a_late_prompt_for_a_disconnected_profile_cannot_reach_its_new_session",
    "a_busy_observer_pool_defers_the_dialog_until_a_slot_and_world_are_ready",
    "premium_setup_recovers_after_a_long_outage_without_rejoining",
    "timeout_and_denial_never_release_the_existing_players_slot",
    "configuration_keep_alives_require_matching_replies_and_never_renew_login",
    "malformed_or_substituted_registration_id_is_not_accepted",
    "neither_five_failed_submissions_nor_a_service_limit_allows_world_entry",
    "offline_player_stays_out_of_the_world_until_register_then_login",
))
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
    "game::regions::tests::cross_region_teleport_dismounts_vehicle_discards_hook_and_closes_menu",
    "game::regions::tests::a_spent_regions_waiting_pearl_goes_back_to_the_server",
)


def manifest(root, file, package, reason="resources"):
    names = []
    path = root / "tools/ci/ignored-tests" / (file + ".txt")
    for number, row in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        fields = row.partition("#")[0].split()
        if not fields:
            continue
        if len(fields) != 5 or fields[0] != package or fields[2:] != ["lib", "daily", reason]:
            raise SystemExit(f"Unexpected test row in {path} at line {number}")
        names.append(fields[1])
    if not names or len(names) != len(set(names)):
        raise SystemExit(f"Empty or duplicate test list in {path}")
    return names


def cases(root, suite):
    if suite == "pearls":
        return {CLIENT: PEARLS}
    if suite == "auth":
        return {LAN: AUTH}
    if suite == "regions":
        result = {CLIENT: list(REGIONS)}
        extra = REGION_MANIFESTS
    else:
        result = {pkg: manifest(root, f"daily-{pkg}-pigeon-plugins", pkg)
                  for pkg in (CLIENT, LAN, "horizon-world")}
        extra = PLUGIN_MANIFESTS
    for name in extra:
        result[CLIENT].extend(manifest(root, name, CLIENT))
    if suite == "plugins":
        result[CLIENT].extend(manifest(root, "menu-player-inventory", CLIENT, "game-boot"))
    if len(result[CLIENT]) != len(set(result[CLIENT])):
        raise SystemExit(f"Duplicate test in {suite}")
    return result


def build(root, package, env):
    output = subprocess.check_output(
        ["cargo", "test", "--locked", "-p", package, "--lib", "--no-default-features", "--no-run",
         "--message-format=json-render-diagnostics"], cwd=root, env=env, text=True,
    )
    binary, = [
        row["executable"] for row in map(json.loads, output.splitlines())
        if row.get("reason") == "compiler-artifact" and row.get("executable")
        and row["target"]["name"] == package.replace("-", "_") and row["profile"]["test"]
    ]
    return binary


def check_results(lines, names):
    observed = set()
    summary = None
    for line in lines:
        print(line, end="", flush=True)
        # In single-threaded runs a server log may separate the name from
        # "ok". Use the names for identity and the final summary for outcomes.
        if match := re.match(r"test (\S+)(?: - should panic)? \.\.\. ", line):
            observed.add(match[1])
        elif line.startswith("test result: "):
            # A nested fixture can print its own summary before the outer one.
            summary = line
    expected = f"test result: ok. {len(names)} passed; 0 failed; 0 ignored; 0 measured;"
    if not summary or not summary.startswith(expected) or observed != set(names):
        print(f"Incomplete test results. Expected {len(names)} passes, "
              f"missing or unexpected names: {sorted(set(names) ^ observed)}", file=sys.stderr)
        return False
    return True


def run(binary, names, env, threads, *, daily=True):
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
        command = [binary, "--ignored" if daily else "--include-ignored", "--exact", *names]
        lines = subprocess.check_output([*command, "--list"], cwd=cwd, env=local, text=True)
        listed = {line.removesuffix(": test") for line in lines.splitlines() if line.endswith(": test")}
        if listed != set(names):
            raise SystemExit(f"Missing or unexpected tests: {sorted(set(names) ^ listed)}")
        with subprocess.Popen([*command, "--format=pretty", "--color=never", f"--test-threads={threads}"],
                              cwd=cwd, env=local, text=True, stdout=subprocess.PIPE) as tests:
            complete = check_results(tests.stdout, names)
            return tests.wait() or int(not complete)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, required=True, help="Horizon source checkout")
    parser.add_argument("--suite", choices=("pearls", "plugins", "regions", "auth"), default="pearls")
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
    if args.threads < 1:
        parser.error("provide a positive thread count")
    env = dict(os.environ, HORIZON_NO_AUDIO="1",
               HORIZON_LAUNCHER_NO_SELF_UPDATE="1", HORIZON_TELEMETRY_URL="off",
               RUSTUP_TOOLCHAIN=(root / "tools/ci/rust-version").read_text().strip())
    if args.suite == "auth":
        env.pop("HORIZON_TEST_RESOURCES", None)
    else:
        if not args.resources:
            parser.error("provide 26.4.1 resources")
        resources = args.resources.resolve(strict=True)
        data = json.loads((resources / "horizon-resources.json").read_bytes())
        if (data.get("minecraft"), data.get("data_version")) != ("26.4.1", 5141):
            parser.error("expected Minecraft 26.4.1 and data version 5141")
        env["HORIZON_TEST_RESOURCES"] = str(resources)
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
            if run(binary, names[index:index + size], env, args.threads, daily=args.suite != "auth"):
                failed = True
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
