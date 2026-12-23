# Sourced by the playtests: starts the app on the first free Xvfb display from `:$disp` up in the temp dir `$work` and defines the drivers.
# Prints only failures. Run `cargo build` first.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d /tmp/playtest.XXX)
cleanup() { kill "${app:-}" "${xvfb:-}" 2>/dev/null; }
trap cleanup EXIT
rc=0
fail() { echo "FAIL: $*" >&2; rc=1; }
check() { [ "$(cat "$1" 2>/dev/null)" = "$2" ] || fail "$3: want (<) and got (>) differ: $(diff <(echo "$2") "$1" 2>&1 | head -n 12)"; }
shot() { import -window root "$work/$1.png"; }

gcc -o "$work/xkeys" "$root/scripts/xkeys.c" -lX11 -lXtst || { echo "FAIL: build xkeys"; exit 1; }
keys() { "$work/xkeys" "$@"; sleep 0.5; }
bin=${CARGO_TARGET_DIR:-$root/target}/debug/superterm
while [ -e /tmp/.X$disp-lock ] || [ -e /tmp/.X11-unix/X$disp ]; do disp=$((disp + 1)); done
export DISPLAY=:$disp XDG_RUNTIME_DIR=$work SHELL=/bin/bash
icd=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
[ -e "$icd" ] && export VK_DRIVER_FILES=$icd
Xvfb :$disp -screen 0 1280x720x24 2>/dev/null & xvfb=$!
sleep 1
# `gio`/`xdg-open` stand in for the system browser: they record the link they are asked to open
mkdir "$work/bin"
printf '#!/bin/sh\nfor url; do :; done\necho "$url" >> "%s/browser.txt"\n' "$work" | tee "$work/bin/gio" > "$work/bin/xdg-open"
chmod +x "$work/bin/"*
export PATH=$work/bin:${CARGO_TARGET_DIR:-$root/target}/debug:$PATH
printf 'one\n' > "$work/a.txt"; printf 'two\n' > "$work/b.txt"
(cd "$work" && PS1='$ ' exec "$bin" 2> "$work/app.log") & app=$!
sock=$work/superterm-$app.sock
for _ in $(seq 100); do [ -S "$sock" ] && break; sleep 0.2; done
[ -S "$sock" ] || { echo "FAIL: no control socket"; exit 1; }
export SUPERTERM_SOCK=$sock
sleep 4
