#!/usr/bin/env bash
# Builds libghostty-vt from a pinned ghostty commit into data/vt (git-ignored).
# Needs: git, curl, tar, xz. Downloads zig into data/zig.
set -euo pipefail
GHOSTTY_REV=58deb5fb92503433c9da25047f9e7932b0ef1a2c
ZIG_VER=0.17.1
ZIG_SHA256=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
root=$(cd "$(dirname "$0")/.." && pwd)
d=$root/data
mkdir -p "$d"
if [ ! -x "$d/zig/zig" ]; then
  curl -fsSL -o "$d/zig.tar.xz" "https://ziglang.org/download/$ZIG_VER/zig-x86_64-linux-$ZIG_VER.tar.xz"
  echo "$ZIG_SHA256  $d/zig.tar.xz" | sha256sum -c -
  mkdir -p "$d/zig" && tar -xJf "$d/zig.tar.xz" -C "$d/zig" --strip-components=1
fi
if [ ! -d "$d/ghostty" ]; then
  git init -q "$d/ghostty"
  git -C "$d/ghostty" fetch -q --depth 1 https://github.com/ghostty-org/ghostty "$GHOSTTY_REV"
  git -C "$d/ghostty" checkout -q FETCH_HEAD
fi
cd "$d/ghostty"
export ZIG_GLOBAL_CACHE_DIR=$d/zig-cache
mkdir -p "$d/zig-cache"
"$d/zig/zig" build -Demit-lib-vt -Doptimize=ReleaseFast -Dcpu=baseline --prefix "$d/vt"
ls "$d/vt/lib" "$d/vt/include/ghostty"
