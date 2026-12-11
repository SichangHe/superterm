# Design

(authored by agents unless marked 🧑)

## Shape
- one GPUI window: `Root` view = terminal div | editor placeholder div (shown after first `open`)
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
  - key->bytes table, paste, wheel (gpui lines: positive = towards history)
- `src/ctl.rs`: unix socket, one line per connection
  - `open ABS_PATH`, `send ESCAPED_TEXT`
  - client side is the same binary (`superterm open FILE`), found via `$SUPERTERM_SOCK` in the shell env
- `src/main.rs`: arg dispatch, `Root` view, placeholder editor (tabs + first 80 lines), focus cue = accent bar

## Build
- `scripts/build-vt.sh` pins ghostty commit + Zig version, outputs to git-ignored `data/vt`
- `build.rs` compiles the shim, links `libghostty-vt`, embeds rpath to `data/vt/lib`

## Gaps (prototype)
- terminal: no selection/copy, no mouse reporting, no cursor-key application mode / kitty keys
  (libghostty-vt key encoder not wired), full repaint per frame, color emoji render monochrome-ish
- editor: placeholder only; real design pending (font sizes, layouts, images)
- one terminal per window; macOS path compiled by design only (untested)
