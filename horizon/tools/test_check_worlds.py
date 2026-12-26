# SPDX-License-Identifier: GPL-3.0-only

import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("check_worlds", Path(__file__).with_name("check-worlds.py"))
worlds = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worlds)


class WorldChecksTest(unittest.TestCase):
    def test_plugin_manifests_reject_duplicate_cross_list_entries(self):
        with tempfile.TemporaryDirectory() as root:
            engine = Path(root)
            lists = engine / "tools/ci/ignored-tests"
            lists.mkdir(parents=True)
            for package in ("horizon-client", "horizon-client-lib", "horizon-world"):
                (lists / f"daily-{package}-pigeon-plugins.txt").write_text(
                    f"{package} example::test lib daily resources\n"
                )
            for name in worlds.PLUGIN_MANIFESTS:
                (lists / f"{name}.txt").write_text(f"horizon-client game::{name} lib daily resources\n")
            boots = lists / "menu-player-inventory.txt"
            boots.write_text("horizon-client game::reload lib daily game-boot\n")
            seats = lists / "pigeon-passenger-travel.txt"
            names = worlds.cases(engine, "plugins")["horizon-client"]
            for name in ("container-click", "daily-horizon-client-action-permissions",
                         "daily-horizon-client-item-consumption", "daily-horizon-client-consumption-sync",
                         "daily-horizon-client-menu-closes-dialog", "pigeon-menu-gestures", "reload",
                         "daily-horizon-client-current-menu", "daily-horizon-client-inventory-unknown-item",
                         "menu-destroy-carried", "daily-horizon-client-mod-screen-detached-menu"):
                self.assertIn(f"game::{name}", names)
            seats.write_text("horizon-client game::menu-toss lib daily resources\n")
            with self.assertRaisesRegex(SystemExit, "Duplicate"):
                worlds.cases(engine, "plugins")

    def test_game_boot_inventory_list_does_not_relax_other_manifests(self):
        with tempfile.TemporaryDirectory() as root:
            engine = Path(root)
            lists = engine / "tools/ci/ignored-tests"
            lists.mkdir(parents=True)
            (lists / "container-click.txt").write_text("horizon-client game::bad lib daily game-boot\n")
            with self.assertRaisesRegex(SystemExit, "Unexpected test row"):
                worlds.manifest(engine, "container-click", "horizon-client")

    def test_region_handover_includes_logout_and_menu_lifecycle(self):
        with tempfile.TemporaryDirectory() as root:
            engine = Path(root)
            lists = engine / "tools/ci/ignored-tests"
            lists.mkdir(parents=True)
            for name in worlds.REGION_MANIFESTS:
                (lists / f"{name}.txt").write_text(f"horizon-client game::{name} lib daily resources\n")
            names = worlds.cases(engine, "regions")["horizon-client"]
            self.assertIn("game::daily-horizon-client-ender-pearls-with-player", names)
            self.assertIn("game::daily-horizon-client-cross-region-player-actions", names)
            self.assertTrue(any(name.endswith("discards_hook_and_closes_menu") for name in names))
            (lists / "daily-horizon-client-region-block-hooks.txt").write_text(
                f"horizon-client {worlds.REGIONS[0]} lib daily resources\n")
            with self.assertRaisesRegex(SystemExit, "Duplicate"):
                worlds.cases(engine, "regions")

    def test_auth_selects_ordinary_tests_without_game_files_or_live_credentials(self):
        with tempfile.TemporaryDirectory() as tmp:
            engine = Path(tmp)
            (engine / "tools/ci").mkdir(parents=True)
            (engine / "tools/ci/rust-version").write_text("stable")
            (engine / "horizon-client-lib").touch()
            args = ["check-worlds.py", "--engine", tmp, "--binaries", tmp, "--suite", "auth"]
            inherited = {"HORIZON_TEST_RESOURCES": "missing", "HORIZON_PIGEONAUTH_KEY": "sentinel"}
            with patch.object(sys, "argv", args), patch.object(sys, "stdout", io.StringIO()), \
                    patch.dict(worlds.os.environ, inherited), \
                    patch.object(worlds.subprocess, "check_output") as listing, \
                    patch.object(worlds.subprocess, "Popen") as execute:
                listing.side_effect = lambda cmd, **_: f"{cmd[-2]}: test\n"
                proc = execute.return_value.__enter__.return_value
                proc.wait.return_value = 0

                def start(cmd, **kwargs):
                    name = cmd[cmd.index("--exact") + 1]
                    proc.stdout = [f"test {name} ... ok\n",
                                   "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;\n"]
                    return execute.return_value

                execute.side_effect = start
                self.assertEqual(worlds.main(), 0)
                self.assertEqual(execute.call_count, len(worlds.AUTH))
                for call, name in zip(execute.call_args_list, worlds.AUTH):
                    self.assertIn(name, call.args[0])
                    self.assertNotIn("--ignored", call.args[0])
                    self.assertIn("--include-ignored", call.args[0])
                    self.assertNotIn("HORIZON_TEST_RESOURCES", call.kwargs["env"])
                    self.assertNotIn("HORIZON_PIGEONAUTH_KEY", call.kwargs["env"])
                    self.assertFalse(Path(call.kwargs["cwd"]).exists())

    def test_stale_binary_cannot_silently_skip_a_case(self):
        with patch.object(worlds.subprocess, "check_output", return_value="ride: test\n") as listing, \
                patch.object(worlds.subprocess, "Popen") as execute:
            with self.assertRaisesRegex(SystemExit, "pearl"):
                worlds.run("libtest", ["ride", "pearl"], {}, 1)
            execute.assert_not_called()
            self.assertFalse(Path(listing.call_args.kwargs["cwd"]).exists())

    def test_successful_exit_cannot_hide_an_incomplete_or_substituted_batch(self):
        summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;\n"
        passed = "test pearl ... ok\n"
        with patch.object(worlds.subprocess, "check_output", return_value="pearl: test\n"), \
                patch.object(worlds.subprocess, "Popen") as execute, \
                patch.object(sys, "stdout", io.StringIO()), patch.object(sys, "stderr", io.StringIO()):
            proc = execute.return_value.__enter__.return_value
            proc.wait.return_value = 0
            for lines in ([], [passed], [summary], ["test other ... ok\n", summary],
                          [passed, summary, summary.replace("0 ignored", "1 ignored")]):
                proc.stdout = lines
                self.assertNotEqual(worlds.run("libtest", ["pearl"], {}, 1), 0)
            proc.stdout = ["test pearl ... [server] joined\n",
                           summary.replace("1 passed", "0 passed"), "ok\n", summary]
            self.assertEqual(worlds.run("libtest", ["pearl"], {}, 1), 0)

    def test_failure_is_propagated_and_disposable_home_is_removed(self):
        inherited = {"HORIZON_TEST_RESOURCES": "prepared", "HORIZON_SERVER_DIR": "live",
                     "HORIZON_EULA": "sentinel", "HORIZON_PANEL_ACCESS_KEY": "sentinel"}
        with patch.object(worlds.subprocess, "check_output", return_value="pearl: test\n"), \
                patch.object(worlds.subprocess, "Popen") as execute, patch.object(sys, "stderr", io.StringIO()):
            execute.return_value.__enter__.return_value.wait.return_value = 101
            self.assertEqual(worlds.run("libtest", ["pearl"], inherited, 1), 101)
            opts = execute.call_args.kwargs
            env = opts["env"]
            self.assertEqual(env["HORIZON_TEST_RESOURCES"], "prepared")
            self.assertEqual(opts["cwd"], env["HORIZON_GAME_DIR"])
            self.assertFalse(Path(env["HORIZON_HOME"]).parent.exists())
            self.assertTrue({"HORIZON_EULA", "HORIZON_SERVER_DIR", "HORIZON_PANEL_ACCESS_KEY"}.isdisjoint(env))


if __name__ == "__main__":
    unittest.main()
