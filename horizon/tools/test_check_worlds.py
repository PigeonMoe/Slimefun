# SPDX-License-Identifier: GPL-3.0-only

import importlib.util
from pathlib import Path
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
            (lists / "menu-toss.txt").write_text("horizon-client game::toss lib daily resources\n")
            seats = lists / "pigeon-passenger-travel.txt"
            seats.write_text("horizon-client game::seat lib daily resources\n")
            (lists / "pigeon-menu-gestures.txt").write_text("horizon-client game::drag lib daily resources\n")
            self.assertEqual(worlds.cases(engine, "plugins")["horizon-client"],
                             ["example::test", "game::toss", "game::seat", "game::drag"])
            seats.write_text("horizon-client game::toss lib daily resources\n")
            with self.assertRaisesRegex(SystemExit, "Duplicate"):
                worlds.cases(engine, "plugins")

    def test_stale_binary_cannot_silently_skip_a_case(self):
        with patch.object(worlds.subprocess, "check_output", return_value="ride: test\n") as listing, \
                patch.object(worlds.subprocess, "run") as execute:
            with self.assertRaisesRegex(SystemExit, "pearl"):
                worlds.run("libtest", ["ride", "pearl"], {}, 1)
            execute.assert_not_called()
            self.assertFalse(Path(listing.call_args.kwargs["cwd"]).exists())

    def test_failure_is_propagated_and_disposable_home_is_removed(self):
        inherited = {"HORIZON_TEST_RESOURCES": "prepared", "HORIZON_SERVER_DIR": "live",
                     "HORIZON_EULA": "sentinel", "HORIZON_PANEL_ACCESS_KEY": "sentinel"}
        with patch.object(worlds.subprocess, "check_output", return_value="pearl: test\n"), \
                patch.object(worlds.subprocess, "run") as execute:
            execute.return_value.returncode = 101
            self.assertEqual(worlds.run("libtest", ["pearl"], inherited, 1), 101)
            opts = execute.call_args.kwargs
            env = opts["env"]
            self.assertEqual(env["HORIZON_TEST_RESOURCES"], "prepared")
            self.assertEqual(opts["cwd"], env["HORIZON_GAME_DIR"])
            self.assertFalse(Path(env["HORIZON_HOME"]).parent.exists())
            self.assertTrue({"HORIZON_EULA", "HORIZON_SERVER_DIR", "HORIZON_PANEL_ACCESS_KEY"}.isdisjoint(env))


if __name__ == "__main__":
    unittest.main()
