#!/usr/bin/env bash
# Build the exact native local-replay profile in an isolated caller-selected directory.
set -euo pipefail
if [[ $# != 1 ]]; then
  echo "usage: $0 NEW_BUILD_DIRECTORY" >&2
  exit 2
fi
dir="$1"
mkdir -p "$dir"
dir="$(cd "$dir" && pwd)"
if [[ -e "$dir/source" || -e "$dir/build" || -e "$dir/install" ]]; then
  echo "Refusing to replace an existing native source, build or install directory" >&2
  exit 2
fi
commit="6a881c21dad1f778d0529eb9f297bea339016526"
sha="a1b816a05e5af3d9e50863088987f4b2608c1243507ba833ea5549a35222c9cb"
curl --fail --location --silent --show-error --max-time 120 \
  -o "$dir/source.tar.gz" "https://codeload.github.com/eclipse-zenoh/zenoh-pico/tar.gz/$commit"
printf '%s  %s\n' "$sha" "$dir/source.tar.gz" | sha256sum -c -
mkdir "$dir/source"
tar -xzf "$dir/source.tar.gz" --strip-components=1 -C "$dir/source"
"${CMAKE:-cmake}" -S "$dir/source" -B "$dir/build" \
  -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DBUILD_EXAMPLES=OFF -DBUILD_TESTING=OFF \
  -DZ_FEATURE_UNSTABLE_API=1 -DZ_FEATURE_AUTO_RECONNECT=0 -DFRAG_MAX_SIZE=65536 \
  -DBATCH_UNICAST_SIZE=4096 -DCMAKE_INSTALL_PREFIX="$dir/install"
"${CMAKE:-cmake}" --build "$dir/build" -j2
"${CMAKE:-cmake}" --install "$dir/build"
printf 'ZENOH_PICO_INCLUDE_DIR=%s/install/include\nZENOH_PICO_LIB_DIR=%s/install/lib\n' "$dir" "$dir"
