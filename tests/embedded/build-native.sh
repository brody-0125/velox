#!/usr/bin/env bash
# Build in a disposable copy. Neither the Velox workspace nor the upstream checkout is edited.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=${1:?pass an Ariel OS checkout}
out=${2:?pass a new output path}
sha=00b3173a5c2bdb04f1f416473c759adb948e1cf5
test "$(git -C "$repo" rev-parse HEAD)" = "$sha"
test ! -e "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$repo" archive "$sha" | tar -x -C "$work"
# Cargo resolves every workspace member. Only the thermometer example needs
# the external STM32 LCD driver, which the native sender never uses.
sed -i 's|^exclude = \[|exclude = ["examples/thermometer", |' "$work/Cargo.toml"
cp -R "$here/ariel-native" "$work/examples/velox-eit"
printf "\n  - velox-eit\n" >> "$work/examples/laze.yml"
(cd "$work" && laze build -C examples/velox-eit -b native)
mapfile -t binaries < <(find "$work" -type f -name velox-eit -executable)
test "${#binaries[@]}" = 1
install -m 755 "${binaries[0]}" "$out"
