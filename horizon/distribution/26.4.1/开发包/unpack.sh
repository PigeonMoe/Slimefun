#!/bin/sh
# Unpack only the three dedicated server SDK layers from this verified kit.
set -eu
umask 077
cd "$(CDPATH='' cd -P "$(dirname "$0")" && pwd)"
if [ -e server-sdk ] || [ -L server-sdk ]; then
    printf '%s\n' "server-sdk 已存在，未覆盖。请将开发包解压到新目录。" >&2
    exit 1
fi
/usr/bin/shasum -a 256 -c SHA256SUMS
work=$(mktemp -d "$PWD/.sdk.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
for part in runtime api engine; do
    /usr/bin/tar -xf "$part-aarch64-apple-darwin-server.tar.xz" -C "$work"
done
test -f "$work/horizon-prebuilt.json"
(
    cd "$work"
    /usr/bin/shasum -a 256 -c ../SERVER-FILES.sha256 > /dev/null
)
if [ -e server-sdk ] || [ -L server-sdk ]; then
    echo 'server-sdk 已存在，未覆盖。' >&2
    exit 1
fi
mv "$work" server-sdk
trap - EXIT
printf 'Horizon 26.4.1 专用服务端 SDK 已校验并导出至 %s/server-sdk\n' "$PWD"
