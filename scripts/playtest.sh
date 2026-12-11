#!/usr/bin/env bash
# Drives the GPUI app under Xvfb (lavapipe software Vulkan) with real X events: typing, colors,
# emoji/CJK, scrollback wheel, resize, `superterm open/send`, focus swap. Screenshots land in a
# temp dir (printed). Prints only failures. Run `cargo build` first.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d /tmp/playtest.XXX)
cleanup() { kill "${app:-}" "${xvfb:-}" 2>/dev/null; }
trap cleanup EXIT
rc=0
fail() { echo "FAIL: $*" >&2; rc=1; }
shot() { import -window root "$work/$1.png"; }

gcc -o "$work/xkeys" "$root/scripts/xkeys.c" -lX11 -lXtst || { echo "FAIL: build xkeys"; exit 1; }
keys() { "$work/xkeys" "$@"; sleep 0.5; }
bin=$root/target/debug/superterm
export DISPLAY=:96 XDG_RUNTIME_DIR=$work SHELL=/bin/bash
icd=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
[ -e "$icd" ] && export VK_DRIVER_FILES=$icd
Xvfb :96 -screen 0 1280x720x24 2>/dev/null & xvfb=$!
sleep 1
export PATH=$root/target/debug:$PATH
printf 'one\n' > "$work/a.txt"; printf 'two\n' > "$work/b.txt"
(cd "$work" && PS1='$ ' exec "$bin" 2> "$work/app.log") & app=$!
sock=$work/superterm-$app.sock
for _ in $(seq 100); do [ -S "$sock" ] && break; sleep 0.2; done
[ -S "$sock" ] || { echo "FAIL: no control socket"; exit 1; }
export SUPERTERM_SOCK=$sock
sleep 4
shot start
keys 't:echo typed-ok' Return; shot typed
"$bin" send 'printf "\\e[1mbold\\e[0m \\e[4munder\\e[0m \\e[31mred\\e[32mgreen\\e[44mbluebg\\e[0m \\e[38;2;255;128;0mtruecolor\\e[0m\\n"\n'
"$bin" send 'printf "emoji 😀🚀 cjk 你好世界|\\n"\n'
sleep 1; shot styles
"$bin" send 'seq 1 300\n'; sleep 1
keys wheel:-30; shot scrollback-up
keys wheel:60 t:x ctrl+u; shot scrollback-bottom
"$bin" send 'clear; cd '"$work"'; superterm open a.txt; superterm open b.txt\n'
sleep 1.5; shot editor-open
"$bin" send 'echo cols=$(tput cols)\n'; sleep 0.5; shot half-cols
keys F6; shot editor-focus; keys ctrl+w; shot after-close; keys F6; shot terminal-focus
keys resize:900,500; sleep 1; "$bin" send 'echo cols=$(tput cols) lines=$(tput lines)\n'; sleep 0.7; shot resized
echo "screenshots: $work"
exit $rc
