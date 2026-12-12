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
  - `Buffer` = `Vec<Line>`, `Line { text, scale }`; `Pos { line, byte col }`; every edit goes through `Buffer::replace`
  - `Tab`: cursor, selection anchor, undo/redo stacks of `Edit { at, removed, inserted }` (consecutive plain typing merges),
    dirty = `undo.len() != saved_depth`, CRLF preserved on save, scroll offset in px
  - keys: arrows/Home/End/PageUp/PageDown (+Shift select, Ctrl/Alt word, Ctrl+Home/End), Backspace/Delete, Enter (keeps indent),
    Tab (spaces), Ctrl/Cmd+A/C/X/V/Z, Ctrl+Shift+Z / Ctrl+Y redo, Ctrl+S save; mouse click/drag/double (word)/triple (line), wheel
  - Ctrl+W on a dirty tab warns; a second Ctrl+W discards. Re-`open` of a dirty file just switches to it
  - paint: one `canvas`; visible `Row`s only, line numbers gutter, per-row `shape_line`, selection quads, cursor bar
  - mixed sizes/images next: geometry already goes through `line_h`/`y_of`/`font_px` (per-line `scale`); per-span sizes need a span
    list on `Line` (shape with several `TextRun`s), images need a line/block kind that reports its own height
- `src/main.rs`: arg dispatch, `Root` view (tabs + status bar around the editor canvas), focus cue = accent bar

## Build
- `scripts/build-vt.sh` pins ghostty commit + Zig version, outputs to git-ignored `data/vt`
- `build.rs` compiles the shim, links `libghostty-vt`, embeds rpath to `data/vt/lib`

## Gaps (prototype)
- terminal: no drag autoscroll, no rectangle/shift-extend selection, selection is not shown while scrolled by wheel in
  mouse-reporting apps, full repaint per frame, color emoji render monochrome-ish
- editor: no syntax highlight, search, soft wrap, horizontal scroll, tab-char rendering (tabs in files draw as a glyph), IME,
  line-ending/encoding choice (UTF-8 only), cursor blink, external-change detection; `y_of` is O(lines) per call (fine for prototype);
  whole-file text is cloned per visible row each frame; per-span font sizes and images not yet implemented (see editor notes)
- one terminal per window; macOS path compiled by design only (untested)
