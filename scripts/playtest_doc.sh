# Part `doc` of `playtest.sh`: the document pane (`superterm view`) used like a person would: real clicks on checkboxes
# and links, wheel and keys, a hostile HTML page.
click() { keys "mv:$1,$2" bd:1 bu:1; }
part_doc() {
{
  printf '# Trip plan\n\nPack *light*, bring `map.pdf`, ~~skis~~ and **water**. See [the map](map.html), [costs](#costs) or [the web](https://example.com/a?b=1).\n\n'
  printf -- '- [ ] buy tickets\n- [x] book hotel\n- [a trap](javascript:alert)\n  1. nested\n\n> quoted words\n\n'
  printf '| item | cost |\n|---|---|\n| hotel | `200` |\n| [train](map.html#east) | 90 |\n\n```\ncode  kept\n  as is\n```\n\n'
  printf 'filler paragraph %s\n\n' $(seq 40)
  printf '## Costs\n\nfinal section\n'
} > "$work/plan.md"
cp "$work/plan.md" "$work/plan.orig"
# a page must contact nobody: this server records every request
port=$((20000 + RANDOM % 10000))
python3 -m http.server --bind 127.0.0.1 --directory "$work/bin" "$port" 2> "$work/http.log" & http=$!
cat > "$work/map.html" <<H
<!doctype html><title>Map</title><style>body{display:none}</style>
<script>fetch('http://127.0.0.1:$port/script');document.title='PWNED'</script>
<h1>Map page</h1><p onclick="evil()">Back to <a href="plan.md">the plan</a>.</p>
<label><input type="checkbox"> seen it</label>
<iframe src="/etc/passwd"></iframe><img src="http://127.0.0.1:$port/track.png" alt="tracker">
<h2 id="east">East</h2><p>East side.</p>
H
map_x=1057 costs_x=1117 web_x=1185 seen_x=676 seen_y=151
"$bin" send "clear; superterm view plan.md\n"; sleep 1.5; shot doc-top

# --- checkboxes write exactly one character of the Markdown file ---
click 692 151; sed -i 's/\[ \] buy/[x] buy/' "$work/plan.orig"
check "$work/plan.md" "$(cat "$work/plan.orig")" "click ticks the box in the file"
click 692 182; sed -i 's/\[x\] book/[ ] book/' "$work/plan.orig"
check "$work/plan.md" "$(cat "$work/plan.orig")" "click unticks the box in the file"
shot doc-ticked
printf 'added outside\n' | tee -a "$work/plan.orig" >> "$work/plan.md"
click 692 182
check "$work/plan.md" "$(cat "$work/plan.orig")" "a file changed outside is not overwritten"
shot doc-outside
click 692 182; sed -i 's/\[ \] book/[x] book/' "$work/plan.orig"
check "$work/plan.md" "$(cat "$work/plan.orig")" "after the reload a click works again"

# --- links ---
click "$web_x" 120; click 730 213; shot doc-trap
check "$work/browser.txt" "https://example.com/a?b=1" "only the web link reaches the browser"
click "$costs_x" 120; shot doc-anchor
keys BackSpace wheel:8,900,400; shot doc-wheel
keys t:G; shot doc-end
keys t:gg; click "$map_x" 120; shot doc-html
cp "$work/map.html" "$work/map.orig"
click "$seen_x" "$seen_y"; shot doc-html-ticked
check "$work/map.html" "$(cat "$work/map.orig")" "an HTML file is never written"
kill -0 "$http" || fail "request recorder not running"
grep GET "$work/http.log" && fail "opening a page made a network request"

# --- together with the editor ---
keys BackSpace t:e; shot doc-edit                # source of plan.md in the (modal) editor
keys t:x; "$bin" view "$work/plan.md"; sleep 0.7
click 692 151; shot doc-unsaved
check "$work/plan.md" "$(cat "$work/plan.orig")" "a box is not written over unsaved edits"
"$bin" open "$work/plan.md"; sleep 0.7
keys t:u t::q Return; shot doc-after-editor      # closing the editor returns to the document

# --- a tick made here is an undoable edit in an open editor tab ---
"$bin" open "$work/plan.md"; sleep 0.7
"$bin" view "$work/plan.md"; sleep 0.7
click 692 151; "$bin" open "$work/plan.md"; sleep 0.7; shot doc-flip-in-editor
grep -q '\[ \] buy' "$work/plan.md" || fail "tick with the file open in the editor"
keys t:u t::w Return t::q Return
check "$work/plan.md" "$(cat "$work/plan.orig")" "undo in the editor takes the tick back"

# --- a FIFO must not hang the app; the terminal still works after closing the pane ---
mkfifo "$work/pipe.md"; "$bin" view "$work/pipe.md"; sleep 0.7; shot doc-fifo
"$bin" open "$work/pipe.md"; sleep 0.7
keys t:q "t:touch $work/alive.txt" Return
[ -e "$work/alive.txt" ] || fail "terminal gets the keys once the document is closed"
shot doc-closed
}
