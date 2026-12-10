#!/usr/bin/env bash
# Regression check under Xvfb with real key events: tab-switch focus, F6, Ctrl+W confirm,
# emoji/CJK output. Screenshots land in a temp dir (printed). Prints only failures.
# Run `cargo build` first.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d /tmp/playtest.XXX)
cleanup() { kill "${app:-}" "${xvfb:-}" 2>/dev/null; }
trap cleanup EXIT
rc=0
fail() { echo "FAIL: $*" >&2; rc=1; }
shot() { import -window root "$work/$1.png"; }

gcc -o "$work/xkeys" "$root/scripts/xkeys.c" -lX11 -lXtst || { echo "FAIL: build xkeys"; exit 1; }
keys() { "$work/xkeys" "$@"; sleep 0.4; }
bin=$root/target/debug/superterm
export DISPLAY=:96 XDG_RUNTIME_DIR=$work SHELL=/bin/bash
Xvfb :96 -screen 0 1280x720x24 2>/dev/null & xvfb=$!
sleep 1
export PATH=$root/target/debug:$PATH
printf 'one\n' > "$work/a.txt"; printf 'two\n' > "$work/b.txt"
(cd "$work" && PS1='$ ' exec "$bin") & app=$!
sock=$work/superterm-$app.sock
for _ in $(seq 50); do [ -S "$sock" ] && break; sleep 0.2; done
[ -S "$sock" ] || { echo "FAIL: no control socket"; exit 1; }
export SUPERTERM_SOCK=$sock
sleep 1
"$bin" send 'cd '"$work"'; superterm open a.txt; superterm open b.txt\n'
sleep 1
"$bin" send 'printf "emoji 😀🚀 cjk 你好世界|\\n"\n'
sleep 0.5
keys ctrl+Prior; shot switched; keys 't:A'; shot typedA; keys ctrl+s
grep -q '^A$' "$work/a.txt" || fail "typing after Ctrl+PageUp did not reach tab a"
keys ctrl+Next 't:B'; keys ctrl+s
grep -q '^B'  "$work/b.txt" || fail "typing after Ctrl+PageDown did not reach tab b"
keys F6; shot terminal-focus; keys F6; keys 't:y'; shot editor-focus
grep -q y "$work/b.txt" && fail "unsaved edit reached disk"
keys ctrl+w; shot confirm
keys Escape; keys ctrl+s
grep -q y "$work/b.txt" || fail "tab closed or lost focus after cancelled Ctrl+W"
keys 't:q' ctrl+w Tab Return; shot after-discard
grep -q q "$work/b.txt" && fail "discard still saved"
echo "screenshots: $work"
exit $rc
