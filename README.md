# Super term

(authored by agents unless marked 🧑)

A native (macOS first, Linux too) terminal with an editor pane summoned from the shell:
the inverse of VS Code (terminal first, editor on demand).
Terminal emulation is [libghostty-vt](https://github.com/ghostty-org/ghostty); UI is [GPUI](https://crates.io/crates/gpui) (Zed's framework, pinned `=0.3.0`).

Status: prototype. No license chosen yet. See [docs/design.md](docs/design.md) for design and gaps.

## Build

Needs: Rust, a C compiler (Linux also: X11/xcb, Vulkan, fontconfig dev files), `git`, `curl`, `xz`.

```sh
scripts/build-vt.sh   # downloads Zig + pinned ghostty, builds libghostty-vt into data/vt (slow, once)
cargo build
```

## Run

```sh
target/debug/superterm
```

Inside its shell:

```sh
superterm open FILE   # open FILE in the editor pane (put target/debug on PATH)
superterm send TEXT   # type TEXT into the terminal (escapes: \n \r \t \e)
```

Keys: `F6` swap focus terminal/editor, `Ctrl+W` close editor tab, `Ctrl+PageUp/Down` switch tabs,
`Ctrl+Shift+C/V` (Linux) / `Cmd+C/V` (mac) copy/paste. Drag selects (double/triple click: word/line), wheel scrolls history.
Apps that enable mouse reporting get the mouse; hold Shift to select instead. 
Editor pane (non-modal): type to edit, arrows/Home/End/PageUp/PageDown (Shift selects, Ctrl word-wise), Ctrl+A/C/X/V,
Ctrl+Z undo, Ctrl+Shift+Z / Ctrl+Y redo, Ctrl+S save, mouse click/drag/double/triple click, wheel. A dot on the tab marks unsaved
changes; Ctrl+W on one asks for a second Ctrl+W to discard.

## tmux, ssh, Neovim

No built-in multiplexer: use real `tmux` (your prefix, splits, mouse, OSC 52 clipboard all work) and real `ssh`.
`superterm open FILE` also works inside tmux started earlier; over ssh forward the socket with `ssh -R REMOTE.sock:$SUPERTERM_SOCK host`.
For truecolor in remote tmux add `set -as terminal-features ',xterm-256color:RGB'`. Rationale and gaps: [docs/design.md](docs/design.md).

## Test

`scripts/playtest.sh` runs the app under Xvfb with Mesa lavapipe (software Vulkan), drives it with
real X events (XTEST) and `superterm send/open`, and prints the screenshot dir. Look at the PNGs.
