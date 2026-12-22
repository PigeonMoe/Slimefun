#!/usr/bin/env bash
set -euo pipefail
source_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
engine=$(cd -- "${1:?usage: build.sh HORIZON_CHECKOUT [test|build|lock]}" && pwd -P)
mode=${2:-test}
case "$mode" in test|build|lock) ;; *) echo 'Expected test, build or lock' >&2; exit 2 ;; esac
sdk=$(sed -nE 's/^sdk = "([0-9a-f]{40})"$/\1/p' "$source_dir/Cargo.toml")
if [[ -z "$sdk" || $(git -C "$engine" rev-parse HEAD) != "$sdk" || ! -f "$engine/crates/horizon-mod-api/Cargo.toml" ]]; then
    echo "Expected the PigeonMoe Horizon checkout at $sdk" >&2
    exit 1
fi
id=$(sed -nE 's/^id = "([a-z][a-z0-9_]*)"$/\1/p' "$source_dir/horizon-mod.toml")
if [[ ! "$id" =~ ^[a-z][a-z0-9_]*$ ]]; then
    echo 'Please use a lowercase module ID with letters, digits and underscores.' >&2
    exit 1
fi
RUSTUP_TOOLCHAIN="$(cat "$engine/tools/ci/rust-version")"
export RUSTUP_TOOLCHAIN
# Homebrew's rustc can precede rustup's shims on macOS.
if command -v rustup >/dev/null 2>&1; then
    rust_sysroot=$(rustup run "$RUSTUP_TOOLCHAIN" rustc --print sysroot)
    export PATH="$rust_sysroot/bin:$PATH"
fi
cd "$engine"
mkdir -p "$engine/target"
work=$(mktemp -d "$engine/target/wasm-example.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
cp "$source_dir/horizon-mod.toml" "$work/"
cp -R "$source_dir/src" "$work/"
sed 's#\.horizon/sdk/crates/horizon-mod-api#../../crates/horizon-mod-api#g' "$source_dir/Cargo.toml" >"$work/Cargo.toml"
if [[ "$mode" == lock ]]; then
    cargo generate-lockfile --manifest-path "$work/Cargo.toml"
    cp "$work/Cargo.lock" "$source_dir/"
    exit 0
fi
cp "$source_dir/Cargo.lock" "$work/"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$engine/target/example-check"}
mkdir -p "$CARGO_TARGET_DIR"
CARGO_TARGET_DIR=$(cd "$CARGO_TARGET_DIR" && pwd -P)
export CARGO_TARGET_DIR
cargo test --locked --manifest-path "$work/Cargo.toml"
if [[ "$mode" == build ]]; then
    cargo build --locked --manifest-path "$engine/Cargo.toml" -p cargo-horizon-mod
    tool="$CARGO_TARGET_DIR/debug/cargo-horizon-mod"
    (
        cd "$work"
        "$tool" build --wasm
        "$tool" check "target/horizon-mod/$id.hmod" --json
    )
    mkdir -p "$source_dir/target/horizon-mod"
    install -m 0644 "$work/target/horizon-mod/$id.hmod" "$source_dir/target/horizon-mod/"
fi
