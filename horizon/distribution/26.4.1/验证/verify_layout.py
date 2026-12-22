"""Offline checks for an extracted PigeonMoe candidate. Does not launch any game program."""

import argparse
import hashlib
import json
import os
import subprocess
import tomllib
import zipfile
from pathlib import Path, PurePosixPath


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checked(condition, why):
    if not condition:
        raise ValueError(str(why))


def files(root):
    children = sorted(root.rglob("*"))
    checked(not any(p.is_symlink() for p in children), f"symlink in {root}")
    return {p.relative_to(root).as_posix(): p for p in children if p.is_file()}


def hashes(root):
    local = files(root)
    rows = local.pop("SHA256SUMS").read_text().splitlines()
    entries = {line[66:]: line[:64] for line in rows if line[64:66] == "  "}
    checked(len(rows) == len(entries) and entries.keys() == local.keys(), f"file inventory {root}")
    for name, file in local.items():
        checked(digest(file) == entries[name], f"checksum mismatch {file}")
    return len(local)


def inspect_package(path, pin, plugin, native_dir=None):
    with zipfile.ZipFile(path) as z:
        names = set(z.namelist())
        checked(z.testzip() is None and len(names) == len(z.namelist()), path)
        for name in names:
            entry = PurePosixPath(name)
            checked(
                not entry.is_absolute()
                and ".." not in entry.parts
                and "\\" not in name
                and entry.as_posix() == name
                and not {"target", ".git", ".horizon"} & set(entry.parts),
                name,
            )
        manifest = tomllib.loads(z.read("horizon-mod.toml").decode())
        cargo = tomllib.loads(z.read("Cargo.toml").decode())
        checked(manifest["id"] == plugin["id"] and manifest["side"] == "server", "plugin identity")
        checked(
            manifest["version"] == cargo["package"]["version"] == plugin["version"], "package version"
        )
        checked(digest(path) == plugin["sha256"], "package checksum")
        if native_dir is None:
            checked(cargo["package"]["metadata"]["horizon"]["sdk"] == pin, "wasm SDK revision")
            module = z.read("mod.wasm")
            checked(module[:4] == b"\0asm", "wasm header")
            checked(hashlib.sha512(module).hexdigest() == manifest["wasm"]["sha512"], "wasm SHA-512")
        else:
            checked(
                manifest["native"]["horizon"] == pin and manifest["native"]["game"] == "26.4.1",
                "native engine build",
            )
            local = files(native_dir)
            checked(names == set(local), "native package file list")
            for name in sorted(names):
                checked(local[name].read_bytes() == z.read(name), name)
        return {"id": manifest["id"], "version": manifest["version"], "entries": len(names)}


def inspect_macos(runtime, area=None):
    def tool(*args):
        return subprocess.check_output(args, text=True, stderr=subprocess.STDOUT)

    programs = [runtime / n for n in ("horizon-engine", "horizon-server", "horizon-prepare")]
    service = runtime.parent / "auth/pigeon-auth"
    programs.append(service)
    for binary in programs:
        checked(binary.is_file() and os.access(binary, os.X_OK), f"not executable {binary}")
    paths = [*programs, *sorted(runtime.glob("*.dylib"))]
    if area:
        paths.extend(sorted(area.glob("*.dylib")))
    names = {p.name for p in paths}
    checked(len(names) == len(paths), "duplicated program name")
    dependencies = {}
    for file in paths:
        checked(tool("lipo", "-archs", file).strip() == "arm64", f"architecture {file}")
        tool("codesign", "--verify", "--strict", file)
        linked = [
            s.strip().split(" (compatibility version")[0]
            for s in tool("otool", "-L", file).splitlines()[1:]
        ]
        if file.suffix == ".dylib":
            identity = tool("otool", "-D", file).splitlines()[1:]
            linked = [v for v in linked if v not in identity]
        dependencies[file.name] = []
        for dep in linked:
            if dep.startswith(("/usr/lib/", "/System/Library/")):
                continue
            kind, _, target = dep.partition("/")
            checked(
                kind in {"@rpath", "@loader_path", "@executable_path"} and target in names,
                f"unresolved local library {file.name} -> {dep}",
            )
            dependencies[file.name].append(target)
    for binary in programs:
        if dependencies[binary.name]:
            checked(
                any(
                    "path " + marker + " (offset" in tool("otool", "-l", binary)
                    for marker in ("@executable_path", "@loader_path")
                ),
                f"missing sibling rpath {binary}",
            )
    return dependencies


def inspect(main, optional=None, *, macos=False):
    runtime = main / "runtime"
    instance = main / "instance"
    info = json.loads((main / "verification.json").read_text())
    pin = info["horizon"]
    checked(info["target"] == "aarch64-apple-darwin" and len(pin) == 40, "target")
    checked(info["enabled_by_default"] == ["slimefun"], "default plugins")
    checked(info["client_started"] is False and info["server_started"] is False, "verification scope")
    checked(
        not any((runtime / name).exists() for name in ("native-mods.json", "horizon-native-mods")),
        "native overlay",
    )
    checked(set(files(instance / "horizon-mods")) == {"slimefun.hmod"}, "mods folder")
    checked(
        (instance / "horizon-mods.txt").read_text().splitlines() == ["mod.slimefun:true"], "active mods"
    )
    checked(
        set(files(instance / "panel-plugins")) == {"slimefun.toml", "pigeonauth.toml"}, "panel plugins"
    )
    authcard = tomllib.loads((instance / "panel-plugins/pigeonauth.toml").read_text())
    checked(authcard["title"] == "PigeonAuth" and not authcard.get("actions"), "auth card")
    checked(
        info["pigeonauth"]["version"] == "0.1.4"
        and digest(main / "auth/pigeon-auth") == info["pigeonauth"]["sha256"],
        "auth identity",
    )
    checked(info["external_sql_sync"] is False, "external SQL sync")
    checked(
        all(os.access(main / s, os.X_OK) for s in ["run-service.sh", "prepare-resources.py"]),
        "scripts are executable",
    )
    checked(
        set(files(instance))
        == {
            "server.toml",
            "horizon-mods.txt",
            "horizon-mods/slimefun.hmod",
            "panel-plugins/pigeonauth.toml",
            "panel-plugins/slimefun.toml",
        },
        "no active secrets or player data",
    )
    cfg = tomllib.loads((instance / "server.toml").read_text())
    checked(
        cfg["engine"]["path"] == "../runtime/horizon-engine"
        and cfg["engine"]["resources"] == "resources",
        "local paths",
    )
    checked(
        cfg["server"]["port"] == 25567
        and cfg["server"]["bind"] == "127.0.0.1"
        and cfg["server"]["online_mode"]
        and cfg["server"]["whitelist"]
        and not cfg["server"]["accept_older_clients"]
        and not cfg["transfer"]["enabled"],
        "candidate defaults",
    )
    checked(cfg["panel"] == {"bind": "127.0.0.1:18133", "public_url": ""}, "candidate panel")
    checked(
        json.loads((main / "prepare/research-lock.json").read_text())["minecraft"]["version"]
        == "26.4.1",
        "resource release",
    )
    checked(
        (
            main / "prepare/mods/horizon/src/test/java/dev/horizonlab/parity/PrepareWorker.java"
        ).is_file(),
        "missing preparation source",
    )
    for f in files(main):
        item = PurePosixPath(f)
        checked(
            not set(item.parts)
            & {"target", ".git", ".local", "world", "playerdata", "node_modules", "__pycache__"},
            f,
        )
        checked(
            item.name
            not in (
                ".panel-access-key",
                ".pigeonauth-key",
                "accounts.json",
                "eula.txt",
                "forwarding.secret",
            )
            and item.suffix.lower()
            not in {
                ".jar",
                ".class",
                ".pkcs12",
                ".sqlite",
                ".sqlite3",
                ".db",
                ".pem",
                ".p12",
                ".key",
                ".pfx",
            },
            f,
        )

    card = tomllib.loads((instance / "panel-plugins/slimefun.toml").read_text())
    checked([action["command"] for action in card["actions"]] == ["slimefun status"], "panel command")
    with (runtime / "horizon-wasm-std.wasm").open("rb") as stream:
        checked(stream.read(4) == b"\0asm", "standard library")
    plugins = {v["id"]: v for v in info["plugins"]}
    packages = [inspect_package(instance / "horizon-mods/slimefun.hmod", pin, plugins["slimefun"])]
    if optional:
        overlay = optional / "runtime"
        report = json.loads((overlay / "native-mods.json").read_text())
        checked(report["target"] == "server" and report["horizon"] == pin, "server ABI")
        (plugin,) = report["mods"]
        (library,) = report["libraries"]
        addon = json.loads((optional / "verification.json").read_text())
        checked(addon["horizon"] == pin and addon["target"] == info["target"], "optional server pin")
        checked(
            addon["plugins"] == [plugin] and plugin["id"] == "purtmarsarea", "native package record"
        )
        checked(library["mod"] == "purtmarsarea" and library["kind"] == "mod", "native library record")
        checked(library["file"] == Path(library["file"]).name, "native library path")
        checked(digest(overlay / library["file"]) == library["sha256"], "native library checksum")
        expected = [pin, "purtmarsarea", plugin["version"], info["rustc"]]
        checked(library["identity"].split() == expected, "library compiler identity")
        packages.append(
            inspect_package(
                optional / "packages/purtmarsarea.hmod",
                pin,
                plugin,
                overlay / "horizon-native-mods/purtmarsarea",
            )
        )
        cfg = tomllib.loads((optional / "instance/panel-plugins/purtmarsarea.toml").read_text())
        checked(cfg["actions"][0]["command"] == "purtmarsarea status", "area panel command")
    result = {"horizon": pin, "plugins": packages, "checked_files": hashes(main)}
    if optional:
        result["optional_files"] = hashes(optional)
    if macos:
        result["verified_arm64_programs_and_libraries"] = inspect_macos(
            runtime, optional / "runtime" if optional else None
        )
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("main", type=Path)
    parser.add_argument("--optional", type=Path)
    parser.add_argument(
        "--macos", action="store_true", help="also inspect Mach-O dependencies and signatures"
    )
    args = parser.parse_args()
    print(json.dumps(inspect(args.main, args.optional, macos=args.macos), indent=2))
