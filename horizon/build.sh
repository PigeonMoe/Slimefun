#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
    echo "Usage: $0 HORIZON_CHECKOUT [check|test|build|probe|probe-lib]" >&2
    exit 2
fi

source_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
game_dir=$(cd -- "$1" && pwd)
mode=${2:-build}
case "$mode" in
    check|test|build) probe_target="" ;;
    probe) probe_target=--tests ;;
    probe-lib) probe_target=--lib ;;
    *) echo "Unknown mode: $mode" >&2; exit 2 ;;
esac

pin=$(sed -nE 's/^sdk = "([[:xdigit:]]{40})"$/\1/p' "$source_dir/Cargo.toml")
if [[ -n "$probe_target" ]]; then
    # A candidate SDK may have different transitive dependencies. Only the
    # scratch copy of Cargo.lock can change, and this mode never packs a mod.
    if [[ ! -f "$game_dir/crates/horizon-mod-api/Cargo.toml" ]]; then
        echo "Missing Horizon Mod API in $game_dir" >&2
        exit 1
    fi
    echo "Probing candidate SDK $game_dir $probe_target (release baseline: $pin)" >&2
    stage_dir="$source_dir/target"
elif [[ -z "$pin" ]] || ! git -C "$game_dir" merge-base --is-ancestor "$pin" HEAD; then
    echo "The Horizon checkout must contain API baseline $pin." >&2
    exit 1
else
    stage_dir="$game_dir/target"
fi

# cargo-horizon-mod also launches rustc and cargo. Use the engine's pinned
# toolchain for the entire process tree, including Homebrew rustup installs
# that have no cargo or rustc shims on PATH.
version_file="$game_dir/tools/ci/rust-version"
if [[ -s "$version_file" ]] && command -v rustup >/dev/null 2>&1; then
    RUSTUP_TOOLCHAIN=$(<"$version_file")
    export RUSTUP_TOOLCHAIN
    rust_sysroot=$(rustup run "$RUSTUP_TOOLCHAIN" rustc --print sysroot)
    export PATH="$rust_sysroot/bin:$PATH"
fi

mkdir -p "$stage_dir"
work=$(mktemp -d "$stage_dir/slimefun-mod.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

cp "$source_dir/horizon-mod.toml" "$work/"
cp -R "$source_dir/src" "$work/"
if [[ "$mode" == test || "$mode" == probe ]]; then
    mkdir -p "$work/tools/paper-storage-export"
    cp -R "$source_dir/tools/fixtures" "$work/tools/"
    cp -R "$source_dir/tools/paper-storage-export/fixtures" "$work/tools/paper-storage-export/"
fi
if [[ -f "$source_dir/Cargo.lock" ]]; then
    cp "$source_dir/Cargo.lock" "$work/"
fi

if [[ -n "$probe_target" ]]; then
    # Use an absolute path so Cargo inherits workspace metadata from Horizon.
    # Escape it for the TOML string and then for the sed replacement.
    sdk_dir=$(printf '%s' "$game_dir" | sed 's/["\\]/\\&/g; s/[&\\#]/\\&/g')
    sed "s#\.horizon/sdk/crates/horizon-mod-api#$sdk_dir/crates/horizon-mod-api#g" \
        "$source_dir/Cargo.toml" > "$work/Cargo.toml"
    CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$stage_dir/sdk-probe"} \
        cargo check "$probe_target" --manifest-path "$work/Cargo.toml"
    exit 0
fi

# Building inside the checkout uses its Mod API source without downloading an SDK.
sed 's#\.horizon/sdk/crates/horizon-mod-api#../../crates/horizon-mod-api#' \
    "$source_dir/Cargo.toml" > "$work/Cargo.toml"

case "$mode" in
    check|test)
        CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$game_dir/target/slimefun-check"} \
            cargo "$mode" --locked --manifest-path "$work/Cargo.toml"
        ;;
    build)
        tool_dir=${CARGO_TARGET_DIR:-"$game_dir/target"}
        mkdir -p "$tool_dir"
        tool_dir=$(cd -- "$tool_dir" && pwd)
        CARGO_TARGET_DIR="$tool_dir" cargo build \
            --manifest-path "$game_dir/Cargo.toml" --locked -p cargo-horizon-mod
        tool="$tool_dir/debug/cargo-horizon-mod"
        (
            cd -- "$work"
            "$tool" build --wasm
            "$tool" check target/horizon-mod/slimefun.hmod --json
            "$tool" wasm-std target/horizon-mod/horizon-wasm-std.wasm
        )
        install -d "$source_dir/target/horizon-mod"
        for file in slimefun.hmod horizon-wasm-std.wasm; do
            install -m 0644 "$work/target/horizon-mod/$file" \
                "$source_dir/target/horizon-mod/$file"
        done
        ;;
esac
