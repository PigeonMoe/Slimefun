#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
if [[ $# -ne 2 || ! -f "$1/tools/ci/rust-version" ]]; then
    echo "Usage: $0 HORIZON_CHECKOUT {test|build|check}" >&2
    exit 2
fi
case "$2" in test|build|check) ;; *) exit 2;; esac
here=$(cd "$(dirname "$0")" && pwd)
engine=$(cd "$1" && pwd)
export RUSTUP_TOOLCHAIN=$(cat "$engine/tools/ci/rust-version")
export PATH="$(rustup run "$RUSTUP_TOOLCHAIN" rustc --print sysroot)/bin:$PATH"
export SLIMEFUN_TOOLS=$(cd "$here/.." && pwd)
export HORIZON_SOURCE="$engine"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$here/../../target/pm-migrate"}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cp -R "$here/src" "$here/Cargo.lock" "$work/"
sdk=$(printf '%s' "$engine" | sed 's/["\\]/\\&/g; s/[&\\#]/\\&/g')
sed "s#\\.horizon/sdk/#$sdk/#g" "$here/Cargo.toml" > "$work/Cargo.toml"
extra=()
if [[ "$2" == test && -n "${HORIZON_TEST_RESOURCES:-}" ]]; then extra=(-- --include-ignored); fi
cargo "$2" --locked --manifest-path "$work/Cargo.toml" ${extra[@]+"${extra[@]}"}
