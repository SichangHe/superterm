# Design

(authored by agents unless marked 🧑)

## Shape
- one GTK window: `Paned[terminal | editor notebook]`; editor hidden until first `open`
- single-threaded; everything is a GLib fd source on the main loop
  - pty master fd -> `Term::on_pty_ready`
  - control socket fd -> `ctl::listen` callback

## Modules
- `shim/vt_shim.c`: flat C API over libghostty-vt (`StVt`)
  - `st_vt_snapshot`: render state -> `StCell[]` with resolved RGB (palette + inverse), cursor
  - `write_pty` effect buffered; `st_vt_take_reply` drains it (DA/DSR replies etc.)
  - why a shim: keeps Rust FFI to ~10 plain functions, no sized-struct ABI mirroring
- `src/vt.rs`: safe wrapper of the shim
- `src/pty.rs`: `forkpty` of `$SHELL`; sets `SUPERTERM_SOCK`, `TERM=xterm-256color`
- `src/term.rs`: `DrawingArea`, cairo cell grid draw, key->bytes, wheel scroll, resize -> vt + `TIOCSWINSZ`
- `src/editor.rs`: `Notebook` of `TextView` tabs; open/save/close
- `src/ctl.rs`: unix socket, one line per connection
  - `open ABS_PATH`, `send ESCAPED_TEXT`
  - client side is the same binary (`superterm open FILE`), found via `$SUPERTERM_SOCK` in the shell env
- `src/main.rs`: arg dispatch, window wiring, global keys (F6, Ctrl+S, Ctrl+W, Ctrl+PageUp/Down); focus cue = accent bar on terminal / notebook header; notebook is unfocusable so keys stay in views

## Build
- `scripts/build-vt.sh` pins ghostty commit + Zig version, outputs to git-ignored `data/vt`
- `build.rs` compiles the shim, links `libghostty-vt`, embeds rpath to `data/vt/lib`

## Gaps (prototype)
- terminal: no selection/copy/paste, no mouse reporting, no ligatures/wide-char/emoji handling,
  keys use a hand-written table (libghostty-vt key encoder not wired: app cursor mode, kitty keys),
  full redraw each frame, cairo toy text API
- editor: plain `TextView`; no syntax highlight, undo is GTK default, no external-change detection,
  no save prompt on close, no file picker, one pane position (right half)
- one terminal per window; no tabs/splits
- later: editor-side hooks into terminal (jump to `file:line` in output, cwd sync), LSP, GPU renderer
