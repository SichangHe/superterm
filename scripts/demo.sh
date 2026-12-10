#!/usr/bin/env bash
# End-to-end check under Xvfb: types into the terminal, opens a file in the editor,
# edits + saves it with real key events, and screenshots to $1 (default data/demo.png).
# Prints only failures. Run `cargo build` first.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$root/data/demo.png}
work=$(mktemp -d)
cleanup() { kill "${app:-}" "${xvfb:-}" 2>/dev/null; [ -n "${KEEP:-}" ] || rm -rf "$work"; }
trap cleanup EXIT
fail() { echo "FAIL: $* ($work)" >&2; import -window root "$out.fail.png" 2>/dev/null; exit 1; }

gcc -o "$work/xkeys" "$root/scripts/xkeys.c" -lX11 -lXtst || fail "build xkeys"
bin=$root/target/debug/superterm
export DISPLAY=:97 XDG_RUNTIME_DIR=$work SHELL=/bin/bash
Xvfb :97 -screen 0 1280x720x24 2>/dev/null & xvfb=$!
sleep 1
export PATH=$root/target/debug:$PATH
printf 'hello from superterm\n' > "$work/note.txt"
(cd "$work" && PS1='$ ' exec "$bin") & app=$!
sock=$work/superterm-$app.sock
for _ in $(seq 50); do [ -S "$sock" ] && break; sleep 0.2; done
[ -S "$sock" ] || fail "no control socket"
export SUPERTERM_SOCK=$sock
sleep 1
"$bin" send 'cd '"$work"'; superterm open note.txt\n'
sleep 1
"$bin" send 'ls --color=auto /; printf "\\e[1;31mbold red\\e[0m \\e[4munderline\\e[0m \\e[38;2;255;128;0mtruecolor\\e[0m\\n"\n'
"$work/xkeys" 'ctrl+End' 't:Edited in the pane.' Return 'ctrl+s' || fail "xkeys"
sleep 0.5
grep -q 'Edited in the pane.' "$work/note.txt" || fail "save did not reach disk"
"$work/xkeys" F6 't:cat note.txt' Return
sleep 0.5
mkdir -p "$(dirname "$out")"
import -window root "$out" || fail "screenshot"
echo "screenshot: $out"
