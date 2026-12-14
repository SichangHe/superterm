#!/usr/bin/env bash
# Drives the GPUI app under Xvfb (lavapipe software Vulkan) with real X events: typing, colors,
# emoji/CJK, scrollback wheel, resize, `superterm open/send`, focus swap. Screenshots land in a
# temp dir (printed). Prints only failures. Run `cargo build` first.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d /tmp/playtest.XXX)
cleanup() { kill "${app:-}" "${xvfb:-}" 2>/dev/null; tmux -L st kill-server 2>/dev/null; tmux -L st2 kill-server 2>/dev/null; }
trap cleanup EXIT
rc=0
fail() { echo "FAIL: $*" >&2; rc=1; }
check() { [ "$(cat "$1" 2>/dev/null)" = "$2" ] || fail "$3: want [$2] got [$(cat "$1" 2>/dev/null)]"; }
shot() { import -window root "$work/$1.png"; }

gcc -o "$work/xkeys" "$root/scripts/xkeys.c" -lX11 -lXtst || { echo "FAIL: build xkeys"; exit 1; }
keys() { "$work/xkeys" "$@"; sleep 0.5; }
bin=${CARGO_TARGET_DIR:-$root/target}/debug/superterm
export DISPLAY=:96 XDG_RUNTIME_DIR=$work SHELL=/bin/bash
icd=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
[ -e "$icd" ] && export VK_DRIVER_FILES=$icd
Xvfb :96 -screen 0 1280x720x24 2>/dev/null & xvfb=$!
sleep 1
export PATH=${CARGO_TARGET_DIR:-$root/target}/debug:$PATH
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

# --- input: selection/clipboard, paste, mouse reporting, key encoding, vim, tmux ---

# --- editor: edit, select, clipboard, undo/redo, save, scroll, mouse, discard confirm ---
printf 'hello\nworld\n' > "$work/e.txt"; printf 'abcdefgh\n' > "$work/m.txt"; seq -f 'line %g of the big file' 1 300 > "$work/big.txt"
"$bin" send "clear; superterm open $work/e.txt; superterm open $work/m.txt; superterm open $work/big.txt\n"; sleep 1.5
keys F6 F7 ctrl+End; shot ed-big-end   # F7: the editor starts modal; these cases cover the non-modal mode
keys Page_Up Page_Up Up; shot ed-big-scrolled
keys wheel:-5,700,300; shot ed-big-wheel
keys ctrl+w                                    # big.txt clean: closes without prompt
keys ctrl+Prior                                # previous tab: e.txt
keys ctrl+Home t:START Return shift+Down ctrl+c ctrl+End ctrl+v t:end
shot ed-edited
keys ctrl+z ctrl+z ctrl+y ctrl+s; shot ed-saved
check "$work/e.txt" "$(printf 'START\nhello\nworld\nhello\n')" "editor edit/undo/redo/save"
keys t:zz BackSpace shift+Left; shot ed-select
keys ctrl+x ctrl+s
check "$work/e.txt" "$(printf 'START\nhello\nworld\nhello\n')" "editor cut roundtrip"
keys t:dirty; shot ed-dirty
keys ctrl+w; shot ed-confirm-discard           # dirty: first Ctrl+W only warns
keys ctrl+w                                    # second discards
check "$work/e.txt" "$(printf 'START\nhello\nworld\nhello\n')" "discard leaves file untouched"
# mouse: click between `c` and `d` (text starts x=497, cell ~8.4px, line 1 y=47 at 900x500) in m.txt, type, save
keys "mv:523,47" bd:1 bu:1 t:_ ctrl+s; shot ed-click
check "$work/m.txt" "abc_defgh" "editor click positions cursor"
keys ctrl+w ctrl+w                             # close m.txt and a.txt: editor empty, back to terminal

# --- rich layout: Markdown headings, inline code, inline image (hidden while the cursor is on its line), still editable ---
python3 - "$work/pic.png" <<'PY'
import sys, zlib, struct
w, h = 320, 160
raw = b''.join(b'\0' + b''.join(bytes((x * 255 // w, y * 255 // h, 160)) for x in range(w)) for y in range(h))
def ch(t, d): c = struct.pack('>I', len(d)) + t + d; return c + struct.pack('>I', zlib.crc32(t + d))
open(sys.argv[1], 'wb').write(b'\x89PNG\r\n\x1a\n' + ch(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) + ch(b'IDAT', zlib.compress(raw)) + ch(b'IEND', b''))
PY
printf '# Big Title\n\n## Section\n\nProse with `mono code` inside.\n\n![pic](pic.png)\n\nafter image\n' > "$work/r.md"
"$bin" send "clear; superterm open $work/r.md\n"; sleep 1.5
keys F6 ctrl+Home; shot md-top               # cursor on heading line
keys Down Down Down Down Down Down; shot md-image-raw     # cursor on the image line: raw markdown shown
keys Down; shot md-image-shown               # cursor moved off: image drawn
keys ctrl+Home t:X ctrl+s
check "$work/r.md" "$(printf 'X# Big Title\n\n## Section\n\nProse with `mono code` inside.\n\n![pic](pic.png)\n\nafter image\n')" "markdown stays editable and saves plain text"
keys ctrl+w

# --- modal editing (LazyVim-style): F7 turns it on again; checks go through `:w` and the saved file ---
printf 'alpha beta gamma\nsecond line\nthird line\nfourth\n' > "$work/v.txt"
"$bin" send "clear; superterm open $work/v.txt\n"; sleep 1.5
keys F6 F7; shot vim-normal
keys t:dw j t:cwSECOND Escape j t:x; shot vim-edited
keys t::w Return; shot vim-written
check "$work/v.txt" "$(printf 'beta gamma\nSECOND line\nthirdline\nfourth\n')" "vim: dw, cw, x, :w"
keys t:gg t:yyjp; shot vim-paste
keys t:u; keys ctrl+r; keys t::w Return
check "$work/v.txt" "$(printf 'beta gamma\nSECOND line\nbeta gamma\nthirdline\nfourth\n')" "vim: yy p, u, Ctrl+R"
keys t:G t:onew space t:tail t:jk; keys t::w Return; shot vim-insert-jk
check "$work/v.txt" "$(printf 'beta gamma\nSECOND line\nbeta gamma\nthirdline\nfourth\nnew tail\n')" "vim: o, insert text, jk leaves insert"
keys t:gg t:Vj t:d; keys t:dd t:.; keys t::w Return
check "$work/v.txt" "$(printf 'fourth\nnew tail\n')" "vim: linewise visual d, dd, dot repeat"
keys t:2yy; shot vim-visual
keys F6; "$bin" send 'cat > '"$work"'/vclip.txt\n'; sleep 0.5; keys ctrl+shift+v Return ctrl+d
check "$work/vclip.txt" "$(printf 'fourth\nnew tail')" "vim: yank goes to the system clipboard"
"$bin" send 'printf "\\e]52;c;%s\\a" $(printf from-term | base64)\n'; sleep 0.5
keys F6 t:gg t:A space Escape t:p; keys t::w Return
check "$work/v.txt" "$(printf 'fourth from-term\nnew tail\n')" "vim: p pastes the system clipboard"
keys t:gg t:cc t:ab; keys ctrl+c t:0 t:yiw t::%s/ab/XY/ Return t::w Return; shot vim-substitute
check "$work/v.txt" "$(printf 'XY\nnew tail\n')" "vim: cc, Ctrl+C, :%s, :w"
keys t:ix Escape t::q Return; shot vim-q-refused
keys t::q! Return; sleep 0.5; shot vim-closed
"$bin" send 'clear\n'
at() { echo "$((9 * $1 + 8)),$((3 + 19 * $2 + 9))"; }  # cell COL ROW -> pixel centre
drag() { keys "mv:$(at $1 $2)" bd:1 "mv:$(at $3 $4)" bu:1; }
send() { "$bin" send "$1"; sleep 0.5; }
# `cap N FILE` captures N raw bytes the terminal sends the shell, shown as `cat -v`, into FILE.
printf '%s\n' 'cap() { stty raw -echo; head -c "$1" | cat -v > "$2"; stty sane; }' > "$work/cap.sh"
send ". $work/cap.sh; clear; echo SELECT-ME-please\n"
shot sel-before
drag 0 0 15 0; shot sel-drag
keys ctrl+shift+c
send 'cat > '"$work"'/paste1.txt\n'; keys ctrl+shift+v Return ctrl+d
check "$work/paste1.txt" "SELECT-ME-please" "drag-select copy -> paste roundtrip"
send 'clear; echo alpha beta-gamma delta\n'
keys "mv:$(at 8 0)" bd:1 bu:1 bd:1 bu:1; shot sel-word      # double click on `beta-gamma`
keys ctrl+shift+c
send 'cat > '"$work"'/paste2.txt\n'; keys ctrl+shift+v Return ctrl+d
check "$work/paste2.txt" "beta-gamma" "double-click word copy"
send 'clear; echo line one; echo line two\n'
keys "mv:$(at 3 0)" bd:1 bu:1 bd:1 bu:1 bd:1 bu:1; shot sel-line
keys ctrl+shift+c
send 'cat > '"$work"'/paste3.txt\n'; keys ctrl+shift+v Return ctrl+d
check "$work/paste3.txt" "line one" "triple-click line copy"
# bracketed paste: the clipboard still holds `line one`
send 'printf "\\e[?2004h"; cap 20 '"$work"'/bp.txt; printf "\\e[?2004l"\n'
keys ctrl+shift+v
check "$work/bp.txt" '^[[200~line one^[[201~' "bracketed paste"
# key encoder: app cursor keys, kitty keyboard, alt
send 'printf "\\e[?1h"; cap 3 '"$work"'/k1.txt; printf "\\e[?1l"\n'; keys Up
check "$work/k1.txt" '^[OA' "app cursor mode Up"
send 'printf "\\e[>1u"; cap 5 '"$work"'/k2.txt; printf "\\e[<u"\n'; keys Escape
check "$work/k2.txt" '^[[27u' "kitty disambiguate Escape"
send 'cap 2 '"$work"'/k3.txt\n'; keys alt+b
check "$work/k3.txt" '^[b' "alt+b"
# mouse reporting (SGR press+release = 2 x 10 bytes)
send 'printf "\\e[?1000h\\e[?1006h"; cap 18 '"$work"'/m1.txt; printf "\\e[?1000l"\n'
keys "mv:$(at 5 3)" bd:1 bu:1
check "$work/m1.txt" '^[[<0;6;4M^[[<0;6;4m' "SGR mouse click report"
send 'clear\n'
# vim with mouse: click moves the cursor
seq -f 'line %g abcdefghijklmnop' 1 40 > "$work/v.txt"
send "vim -u NONE -N -c 'set mouse=a ttymouse=sgr' $work/v.txt\n"; sleep 1
keys "mv:$(at 12 4)" bd:1 bu:1
send ":call writefile([line('.').','.col('.')], '$work/vim.txt')\n"
check "$work/vim.txt" "5,13" "vim click position"
drag 8 6 20 9; shot vim-visual-drag
keys Escape; keys wheel:5; shot vim-wheel
send ':qa!\n'
# tmux with mouse: click selects pane
printf 'set -g mouse on\n' > "$work/tmux.conf"
send 'clear; tmux -L st -f '"$work"'/tmux.conf new -s st \\; split-window -h\n'; sleep 1
keys ctrl+b t:c; sleep 0.5; shot tmux-ctrl-b-c; keys ctrl+b t:p
keys "mv:$(at 5 5)" bd:1 bu:1
send 'echo $TMUX_PANE > '"$work"'/tmux1.txt\n'
keys "mv:$(at 70 5)" bd:1 bu:1
send 'echo $TMUX_PANE > '"$work"'/tmux2.txt\n'; shot tmux-split
check "$work/tmux1.txt" "%0" "tmux click left pane"
check "$work/tmux2.txt" "%1" "tmux click right pane"
send 'seq 1 200\n'; keys wheel:-10,700,300; shot tmux-wheel
send 'q'; send 'tmux -L st kill-server\n'

# --- ssh + tmux with the maintainer's tmux.conf semantics (prefix C-a, hjkl navigate, v/b split, mouse, clipboard) ---
cat > "$work/mytmux.conf" <<'EOF'
unbind C-b
set -g prefix C-a
bind C-a send-prefix
bind h select-pane -L
bind j select-pane -D
bind k select-pane -U
bind l select-pane -R
bind-key v split-window -h
bind-key b split-window
set -s escape-time 0
set -g mouse on
set -g default-terminal "xterm-256color"
set -s set-clipboard on
set -g allow-passthrough on
set-option -g pane-active-border-style fg=red
EOF
send 'clear\n'
# OSC 52 write -> app clipboard (paste proves it); read request (?) must not leak the clipboard
send 'printf "\\e]52;c;%s\\a" $(printf osc52-ok | base64); sleep 0.3; cat > '"$work"'/osc1.txt\n'; keys ctrl+shift+v Return ctrl+d
check "$work/osc1.txt" "osc52-ok" "OSC 52 clipboard write"
send 'stty raw -echo; printf "\\e]52;c;?\\a"; timeout 1 head -c 4 | cat -v > '"$work"'/osc2.txt; stty sane; printf done\n'
sleep 1.5
check "$work/osc2.txt" "" "OSC 52 read query gets no reply"
# tmux (user conf) local
send 'clear; tmux -L st -f '"$work"'/mytmux.conf new -s st\n'; sleep 1
keys ctrl+a t:v; sleep 0.4
send 'echo $TMUX_PANE > '"$work"'/t1.txt\n'
keys ctrl+a t:h; send 'echo $TMUX_PANE > '"$work"'/t2.txt\n'
keys ctrl+a t:l; send 'echo $TMUX_PANE > '"$work"'/t3.txt\n'
keys ctrl+a t:b; sleep 0.4; shot tmux-myconf-splits
check "$work/t1.txt" "%1" "tmux prefix C-a v splits and focuses new pane"
check "$work/t2.txt" "%0" "tmux C-a h moves left"
check "$work/t3.txt" "%1" "tmux C-a l moves right"
# tmux -> OSC 52 to superterm (set-clipboard on)
send 'tmux set-buffer -w tmux-clip; cat > '"$work"'/osc3.txt\n'; keys ctrl+shift+v Return ctrl+d
check "$work/osc3.txt" "tmux-clip" "tmux set-clipboard -> OSC 52 -> app clipboard"
# `superterm open` from inside tmux started without the env var (stale/missing SUPERTERM_SOCK)
printf 'from tmux\n' > "$work/tm.txt"
send 'env -u SUPERTERM_SOCK '"$bin"' open '"$work"'/tm.txt\n'; sleep 1; shot tmux-open-editor
tmux -L st kill-server 2>/dev/null; sleep 0.5; send 'clear\n'

# ssh to a private throwaway sshd on 127.0.0.1 (no real accounts/keys touched)
sd=$work/sshd; mkdir -p "$sd"
ssh-keygen -q -t ed25519 -N "" -f "$sd/hk"; ssh-keygen -q -t ed25519 -N "" -f "$sd/ck"; cp "$sd/ck.pub" "$sd/auth"
printf 'Port 2298\nListenAddress 127.0.0.1\nHostKey %s/hk\nAuthorizedKeysFile %s/auth\nPidFile %s/pid\nUsePAM no\nPasswordAuthentication no\nStrictModes no\nAllowStreamLocalForwarding yes\nStreamLocalBindUnlink yes\n' "$sd" "$sd" "$sd" > "$sd/sshd.conf"
if /usr/sbin/sshd -f "$sd/sshd.conf" -E "$sd/log" 2>/dev/null; then
  trap 'kill $(cat "$sd/pid") 2>/dev/null; cleanup' EXIT
  sleep 1
  S="ssh -tt -p 2298 -i $sd/ck -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -R $work/remote.sock:$sock 127.0.0.1"
  send "clear; $S\n"; sleep 2
  send ". $work/cap.sh; echo \$TERM \${COLORTERM:-none} > $work/s1.txt; PS1='ssh\$ '; clear\n"
  check "$work/s1.txt" "xterm-256color none" "ssh gets TERM, COLORTERM not forwarded"
  # remote `superterm open` through the forwarded socket
  printf 'from ssh\n' > "$work/sh.txt"
  send "LD_LIBRARY_PATH=$LD_LIBRARY_PATH SUPERTERM_SOCK=$work/remote.sock $bin open $work/sh.txt\n"; sleep 1; shot ssh-open-editor
  keys F6 ctrl+w F6
  # key encodings over ssh
  send 'printf "\\e[?1h"; cap 3 '"$work"'/sk1.txt; printf "\\e[?1l"\n'; sleep 2; keys Up
  check "$work/sk1.txt" '^[OA' "ssh: app cursor Up"
  send 'cap 2 '"$work"'/sk2.txt\n'; sleep 2; keys alt+b
  check "$work/sk2.txt" '^[b' "ssh: alt+b"
  # tmux inside ssh: true color must survive without COLORTERM (terminal-features RGB, see design.md)
  printf 'set -as terminal-features ",xterm-256color:RGB"\n' >> "$work/mytmux.conf"
  send "tmux -L st2 -f $work/mytmux.conf new -s s2\n"; sleep 1.2
  send "tmux display -p '#{client_termfeatures}' > $work/feat.txt\n"
  grep -q RGB "$work/feat.txt" || fail "tmux over ssh lacks RGB: $(cat "$work/feat.txt")"
  send 'printf "\\e[48;2;255;128;0m  truecolor-in-tmux-over-ssh  \\e[0m\\n"\n'; shot ssh-tmux-truecolor
  keys ctrl+a t:v; sleep 0.4
  send 'tmux set-buffer -w ssh-tmux-clip; cat > '"$work"'/osc4.txt\n'; keys ctrl+shift+v Return ctrl+d
  check "$work/osc4.txt" "ssh-tmux-clip" "OSC 52 through tmux over ssh"
  # vim (stands in for nvim) with mouse inside tmux over ssh
  seq -f 'line %g abcdefghijklmnop' 1 40 > "$work/v2.txt"
  send "vim -u NONE -N -c 'set mouse=a ttymouse=sgr' $work/v2.txt\n"; sleep 1
  keys "mv:$(at 60 4)" bd:1 bu:1
  send ":call writefile([line('.').','.col('.')], '$work/vim2.txt')\n"; sleep 0.5; shot ssh-tmux-vim
  [ -s "$work/vim2.txt" ] || fail "vim over ssh+tmux: mouse click not delivered"
  send ':qa!\n'; tmux -L st2 kill-server 2>/dev/null; sleep 0.5; send 'exit\n'
else
  echo "SKIP: cannot start a user sshd (no /usr/sbin/sshd); ssh cases not run" >&2
fi
echo "screenshots: $work"
exit $rc
