# Design

(authored by agents unless marked 🧑)

## Shape
- one GPUI window: `Root` view = terminal div | editor div (shown after first `open`)
- GPUI owns the main loop; blocking IO lives on threads that talk to `Root` over `smol` channels
  - pty reader thread (`term::spawn_reader`) -> bytes -> `Term::feed`
  - control socket thread (`ctl::listen`) -> `Cmd` -> `Root` (open tab / send to pty)
  - a child exit closes the pty channel -> `cx.quit()`

## Modules
- `shim/vt_shim.c`: flat C API over libghostty-vt (`StVt`)
  - `st_vt_snapshot`: render state -> `StCell[]` with resolved RGB (palette + inverse), cursor
  - `write_pty` effect buffered; `st_vt_take_reply` drains it (DA/DSR replies etc.)
  - why a shim: keeps Rust FFI to ~10 plain functions, no sized-struct ABI mirroring
- `src/vt.rs`: safe wrapper of the shim
- `src/pty.rs`: `forkpty` of `$SHELL`; sets `SUPERTERM_SOCK`, `TERM=xterm-256color`; `wait_readable` polls
- `src/term.rs`: `Term` (vt + pty); `view` resizes grid to the pane (vt + `TIOCSWINSZ`) and returns a `canvas`
  - paint: per-cell quad for bg, per-cell `shape_line` with `force_width` so wide/emoji cells stay on the grid
  - keys: gpui `Keystroke` -> `GHOSTTY_KEY_*` + mods -> libghostty-vt key encoder (shim `st_vt_key`)
    - encoder syncs cursor-key mode, kitty flags, modifyOtherKeys from the terminal on each press
    - mac Option-as-Alt is set in the shim under `__APPLE__`; consumed mods = shift when text present
    - not sent: key releases (kitty report-events), Cmd chords on mac
  - mouse: app tracking on and no Shift -> libghostty mouse encoder (`st_vt_mouse`), else local selection
    - positions are passed in cell units (encoder cell size 1x1), so SGR-pixels reports cells
    - wheel: reported to app; else arrow keys on alt screen with mode 1007; else scrolls history
  - selection: terminal-owned (`st_vt_select`; drag range, double = word, triple = line), painted via row selection flag
    - mouse-up / double / triple copy to clipboard (+ primary on Linux); middle click pastes primary (Linux)
    - Cmd+C (mac) / Ctrl+Shift+C copies; any typed key clears selection
  - paste: `ghostty_paste_encode` (bracketed iff mode 2004, strips control bytes)
- `src/ctl.rs`: unix socket, one line per connection
  - `open ABS_PATH`, `send ESCAPED_TEXT`
  - client side is the same binary (`superterm open FILE`), found via `$SUPERTERM_SOCK` in the shell env
- `src/editor.rs`: the editor pane (non-modal; modal keys may layer on `Editor::key` later)
  - `Buffer` = `Vec<Line>`, `Line { text, style }` (`style` = derived `layout::Style { scale, spans, kind }`); `Pos { line, byte col }`; every edit goes through `Buffer::replace`
  - `Tab`: cursor, selection anchor, undo/redo stacks of `Edit { at, removed, inserted }` (consecutive plain typing merges),
    dirty = `undo.len() != saved_depth`, CRLF preserved on save, scroll offset in px
  - keys: arrows/Home/End/PageUp/PageDown (+Shift select, Ctrl/Alt word, Ctrl+Home/End), Backspace/Delete, Enter (keeps indent),
    Tab (spaces), Ctrl/Cmd+A/C/X/V/Z, Ctrl+Shift+Z / Ctrl+Y redo, Ctrl+S save; mouse click/drag/double (word)/triple (line), wheel
  - Ctrl+W on a dirty tab warns; a second Ctrl+W discards. Re-`open` of a dirty file just switches to it
  - paint: one `canvas`; visible `Row`s only, line numbers gutter, per-row `shape_line`, selection quads, cursor bar
  - rich layout: `src/layout.rs` holds pure rules `lines -> Vec<Style>` (only `markdown` so far); `Tab::restyle` re-runs the rule after every
    edit/undo/load (`.md`/`.markdown` files), so text stays the plain file content and fully editable. Add a layout = add a rule + a trigger in `restyle`
  - `Style`: `scale` (heading sizes 2.0..1.0), `spans` (byte ranges tiling the line: face Mono/Prose, bold, color; shaped as several `TextRun`s),
    `kind` (`Text` or `Image(path)`). Markdown rules: `#`..`######` headings, fenced code and inline `code` mono, prose proportional face, `![alt](path)` alone on a line = image
  - image lines: drawn instead of text (fitted into 640x240, never upscaled, relative to the file dir, decoded once into `Tab::images`) unless the cursor is on the line, where the raw
    markdown shows for editing. `line_h` reports the image height, so scroll/hit-test/`y_of` need no special cases
- `src/main.rs`: arg dispatch, `Root` view (tabs + status bar around the editor canvas), focus cue = accent bar

## tmux, ssh, Neovim (macOS first)
Decision: no built-in multiplexer for now. The terminal's job is to be a faithful host for real `ssh`, real `tmux` and Neovim; the
workflow in the maintainer's configs (tmux prefix `C-a`, `h/j/k/l` pane moves, `v`/`b` splits, `mouse on`, `set-clipboard on`,
`allow-passthrough on`, `escape-time 0`, kitty `macos_option_as_alt`, `Cmd+Left/Right` = line start/end, `Cmd+T` tabs) keeps working unchanged.
Rationale:
- tmux is what survives ssh disconnects and is what the maintainer already uses on remotes; a built-in multiplexer would only cover
  local panes, duplicate it, and diverge from the muscle memory. Built-in panes/tabs cost a layout tree, per-pane pty/vt, focus and
  resize logic, so they are deferred until the real-tmux path is solid and a concrete gap appears (local tabs like kitty `Cmd+T`, and
  scrollback search, are the likely first ones)
- if panes are added later, `superterm open` must keep working from any of them: `SUPERTERM_SOCK` is per-window, not per-pane, so it already would
- what had to be made right instead (all covered by `scripts/playtest.sh`):
  - key encoding for `C-a` prefix, Alt-as-Meta (`ESC b`), app cursor mode, kitty keyboard, bracketed paste (existing)
  - mouse reporting for tmux `mouse on` and vim/nvim (existing); Shift bypasses to local selection
  - OSC 52 clipboard write (`src/term.rs` `Osc52`): scanned from the pty stream across chunk boundaries, base64 decoded into the system clipboard.
    tmux `set-clipboard on` emits it, also through ssh. Clipboard read (`?`) is deliberately ignored so remote programs cannot read the clipboard
  - `TERM=xterm-256color` + `COLORTERM=truecolor` locally. Over ssh `COLORTERM` is not forwarded, so tmux started remotely would drop to 256 colors:
    add `set -as terminal-features ',xterm-256color:RGB'` to tmux.conf (tested; the maintainer's tmux.conf lacks it). Neovim inside tmux then
    gets truecolor given `termguicolors` (LazyVim sets it)
  - `superterm open FILE` inside a tmux started before the window existed (stale/missing `SUPERTERM_SOCK`): `ctl::find_sock` falls back to the newest
    live `superterm-*.sock` in `$XDG_RUNTIME_DIR`/tmp. Better long-term: `set -ga update-environment SUPERTERM_SOCK` in tmux.conf
  - `superterm open FILE` over ssh: forward the control socket with `ssh -R /remote/path.sock:$SUPERTERM_SOCK host` (needs `StreamLocalBindUnlink yes` on the
    server) and set `SUPERTERM_SOCK` remotely. Tested with a throwaway sshd. Limitation: paths are sent as-is, so the editor opens the *local* file
    of that path, not the remote one
- Neovim is not installed in the test environment; vim stands in for it in the playtest (same mouse/keyboard protocols).
  The maintainer's kitty-scrollback.nvim relies on kitty remote control and has no equivalent here yet

## Build
- `scripts/build-vt.sh` pins ghostty commit + Zig version, outputs to git-ignored `data/vt`
- `build.rs` compiles the shim, links `libghostty-vt`, embeds rpath to `data/vt/lib`

## Gaps (prototype)
- terminal: no drag autoscroll, no rectangle/shift-extend selection, selection is not shown while scrolled by wheel in
  mouse-reporting apps, full repaint per frame, color emoji render monochrome-ish
- editor: no syntax highlight, search, soft wrap, horizontal scroll, tab-char rendering (tabs in files draw as a glyph), IME,
  line-ending/encoding choice (UTF-8 only), cursor blink, external-change detection; `y_of` is O(lines) per call (fine for prototype);
  whole-file text is cloned per visible row each frame
- rich layout: no per-span sizes (only per-line scale), no inline emphasis/links/lists/tables, images only as whole lines (no side-by-side/wrapping), no selection tint over images,
  cursor movement across an image line changes line heights (scroll can shift), restyle is O(lines) per edit, prose font is `DejaVu Sans` / `Helvetica Neue` hardcoded
- remote editing: `open` over ssh needs the local-path caveat above fixed (an OSC-based remote file protocol, with save-back, is the likely design;
  tmux `allow-passthrough on` would carry it); remote hosts also need a `superterm` client binary
- no built-in tabs/panes, no scrollback search/pager (kitty-scrollback.nvim replacement), no XTGETTCAP, OSC 52 only `c` payload text (no primary/cut-buffer split)
- one terminal per window; macOS path compiled by design only (untested)
