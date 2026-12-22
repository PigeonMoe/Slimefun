"""Verify archive relocation with a separately compiled probe, no launcher/client/server process."""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

from verify_layout import checked, digest, hashes, inspect

HERE = Path(__file__).resolve().parent
PIN = json.loads((HERE.parent / "源码/revisions.json").read_text())["candidate"]["Horizon"]
ARCHIVES = json.loads((HERE / "Air.json").read_text())["compared_sha256"]
SDK = json.loads((HERE.parent / "开发包/验证.json").read_text())


def extract(destination, folder, name):
    src = destination / (name + ".zip")
    checked(digest(src) == ARCHIVES[src.name], f"archive mismatch: {src.name}")
    with zipfile.ZipFile(src) as z:
        for f in z.infolist():
            dest = folder / f.filename
            checked(
                not dest.exists() and dest.resolve().is_relative_to(folder.resolve() / name), f.filename
            )
            dest.parent.mkdir(parents=True, exist_ok=True)
            with z.open(f) as stream, dest.open("xb") as output:
                shutil.copyfileobj(stream, output)
            os.chmod(dest, f.external_attr >> 16 & 0o777)
    base = folder / name
    print(name, hashes(base), "verified files", flush=True)
    return base


def run(exe, directory, option, home):
    isolation = (
        "HORIZON_HOME",
        "HORIZON_LAUNCHER_HOME",
        "HORIZON_PROFILE",
        "HORIZON_INSTANCE_ROOT",
        "HORIZON_LAUNCHER_TRASH",
        "HORIZON_LAUNCHER_CLIPBOARD",
        "HORIZON_LAUNCHER_DESKTOP",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "PURTMARSAREA_DATA_DIR",
    )
    env = {k: str(home / k) for k in isolation}
    env.update(
        HOME=str(home),
        TMPDIR=str(home / "temp"),
        PATH="/usr/bin:/bin:/usr/sbin:/sbin",
        LANG="en_US.UTF-8",
        HORIZON_LAUNCHER_NO_SELF_UPDATE="1",
        HORIZON_NO_AUDIO="1",
        RAYON_NUM_THREADS="2",
    )
    (home / "temp").mkdir(parents=True)
    control = option in ("--disabled", "--no-std", "--bad-digest", "--developer-example")
    expected = "pigeon_controls_test" if control else "pigeon_plugins_test"
    checked(exe.name == expected and directory.is_dir(), "probe and working directory")
    test = subprocess.run(
        [exe, option], check=False, env=env, cwd=directory, capture_output=True, text=True, timeout=240
    )
    print(option, test.returncode, test.stdout.strip(), test.stderr[-1400:], flush=True)
    if option == "--developer-example":
        checked(
            test.returncode == 0
            and "WASM welcome_example and Slimefun login listeners registered" in test.stdout,
            option,
        )
        return
    if control:
        checked(
            test.returncode == 0 and f"Checked Slimefun {option}, zero plugins loaded" in test.stdout,
            option,
        )
        return
    checked(
        test.returncode == 0 and "Verified server plugin slimefun 0.1.0-dev.33" in test.stdout, option
    )
    checked(
        ("Verified server plugin purtmarsarea 2.1.1-horizon.31" in test.stdout)
        == (option == "--with-area"),
        "optional loading",
    )


def verify(destination, engine, probe, example):
    with tempfile.TemporaryDirectory(prefix="Horizon 验证 ") as td:
        trial = Path(td).resolve()
        main = extract(destination, trial, "Horizon-26.4.1-Slimefun-macOS-arm64")
        plugin = extract(destination, trial, "Slimefun-0.1.0-dev.33-Horizon-26.4.1")
        area = extract(destination, trial, "PurtmarsArea-2.1.1-horizon.31-26.4.1-macOS-arm64")
        report = inspect(main, area, macos=True)
        print(len(report["verified_arm64_programs_and_libraries"]), "arm64 files", flush=True)
        for fixture, args in (
            ("probe_auth.py", [main / "run-service.sh"]),
            ("probe_services.py", [main]),
        ):
            subprocess.run(
                [sys.executable, "-B", engine / "tools/pigeonmoe" / fixture, *args],
                check=True,
                timeout=85,
            )
        subprocess.run(
            ["/usr/bin/python3", "-B", main / "prepare-resources.py", "--check-tools"],
            check=True,
            timeout=90,
        )
        hashes(main)
        runtime = main / "runtime"
        exe = runtime / probe.name
        shutil.copy2(probe, exe)
        fresh = trial / "fresh view"
        shutil.copytree(main / "instance", fresh)
        run(exe, fresh, "--slimefun-only", trial / "default")
        alt = trial / "独立更新场景"
        (alt / "horizon-mods").mkdir(parents=True)
        with (alt / "horizon-mods.txt").open("w") as cfg:
            cfg.write("mod.unrelated:false\n")
            cfg.write((plugin / "horizon-mods.example.txt").read_text())
        shutil.copy2(plugin / "slimefun.hmod", alt / "horizon-mods/slimefun.hmod")
        shutil.copy2(plugin / "horizon-wasm-std.wasm", runtime / "horizon-wasm-std.wasm")
        shutil.copytree(plugin / "panel-plugins", alt / "panel-plugins")
        run(exe, alt, "--slimefun-only", trial / "updated")
        # In this temporary copy retain the existing compilation cache. Ensure it cannot
        # reactivate a disabled mod or hide missing std / changed package bytes.
        control = runtime / "pigeon_controls_test"
        shutil.copy2(probe.with_name(control.name), control)
        switches = alt / "horizon-mods.txt"
        original = switches.read_text()
        checked("mod.slimefun:true" in original, "enabled setup")
        switches.write_text(original.replace("mod.slimefun:true", "mod.slimefun:false"))
        run(control, alt, "--disabled", trial / "off")
        switches.write_text(original)
        std = runtime / "horizon-wasm-std.wasm"
        std.rename(trial / std.name)
        run(control, alt, "--no-std", trial / "missing")
        (trial / std.name).rename(std)
        local = alt / "horizon-mods/slimefun.hmod"
        with zipfile.ZipFile(plugin / "slimefun.hmod") as source, zipfile.ZipFile(local, "w") as bad:
            for item in source.infolist():
                body = source.read(item)
                if item.filename == "mod.wasm":
                    body = body[:-1] + bytes([body[-1] ^ 1])
                bad.writestr(item, body)
        run(control, alt, "--bad-digest", trial / "incorrect_module")
        shutil.copy2(plugin / "slimefun.hmod", local)
        run(exe, alt, "--slimefun-only", trial / "restored")
        shutil.copy2(example, alt / "horizon-mods" / example.name)
        switches.write_text(original + "\nmod.welcome_example:true\n")
        run(control, alt, "--developer-example", trial / "example")
        shutil.copytree(area / "runtime", runtime, dirs_exist_ok=True)
        shutil.copytree(area / "instance", main / "instance", dirs_exist_ok=True)
        run(exe, main / "instance", "--with-area", trial / "combined")
    print(
        "Relocation verified after extracting all three archives using isolated paths and no build environment."
    )


def compile_probe(engine, sdk, out):
    sys.path.insert(0, str(engine / "tools"))
    import pigeonmoe_bundle as b

    manifest = sdk / b.sdk.IDENTITY
    checked(digest(manifest) == SDK["restored_manifest"], "SDK manifest mismatch")
    identity = json.loads(manifest.read_text())
    rustc = subprocess.check_output(["rustc", "-vV"], text=True).strip()
    checked(rustc == identity["rustc"], "use the SDK's Rust toolchain")
    checked(identity["side"] == "server" and identity["commit"] == PIN, "SDK pairing")
    exe = b.compile_probe(sdk, identity, out)
    deps = sdk / "deps"
    args = [
        "rustc",
        "--edition",
        "2024",
        "-C",
        "prefer-dynamic",
        "-L",
        f"dependency={deps}",
        "-L",
        f"dependency={sdk / 'host'}",
        "-C",
        "link-arg=-Wl,-rpath,@executable_path",
    ]
    for argument in identity["link_args"]:
        args.extend(["-C", f"link-arg={argument}"])
    for name in (
        "horizon_guest_stack",
        "horizon_mod_host",
        "mod_api",
        "horizon_mod_package",
        "horizon_mod_wasm",
    ):
        args.extend(b.sdk.extern_args(deps, name))
    args.extend([str(HERE / "plugin_controls.rs"), "-o", str(out / "pigeon_controls_test")])
    subprocess.run(args, check=True, env={**os.environ, "HORIZON_GAME_BUILD_ID": PIN})
    return exe


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("delivery", type=Path, help="directory containing the three original ZIP files")
    parser.add_argument("--horizon", type=Path, required=True, help="clean PigeonMoe Horizon checkout")
    parser.add_argument("--sdk", type=Path, required=True, help="unpacked macOS arm64 server-sdk")
    parser.add_argument(
        "--example",
        type=Path,
        default=HERE.parent / "源码/WelcomeExample/target/horizon-mod/welcome_example.hmod",
        help="trusted welcome_example.hmod built from the supplied example",
    )
    args = parser.parse_args()
    engine = args.horizon.resolve(strict=True)
    checked(sys.platform == "darwin" and os.uname().machine == "arm64", "macOS arm64 required")
    checked(
        args.example.name == "welcome_example.hmod"
        and args.example.is_file()
        and not args.example.is_symlink(),
        f"build the example first: {args.example}",
    )
    git = ["git", "-C", str(engine)]
    checked(
        subprocess.check_output([*git, "rev-parse", "HEAD"], text=True).strip() == PIN,
        "wrong Horizon revision",
    )
    subprocess.run([*git, "diff", "--quiet", "HEAD", "--", "tools"], check=True)
    with tempfile.TemporaryDirectory(prefix="horizon-probes-") as out:
        probe = compile_probe(engine, args.sdk.resolve(strict=True), Path(out))
        verify(args.delivery.resolve(strict=True), engine, probe, args.example)


if __name__ == "__main__":
    main()
