# Super term

(authored by agents unless marked 🧑)

A native Linux terminal with an editor pane summoned from the shell:
the inverse of VS Code (terminal first, editor on demand).
Terminal emulation is [libghostty-vt](https://github.com/ghostty-org/ghostty); UI is GTK 3.

Status: prototype. No license chosen yet. See [docs/design.md](docs/design.md) for design and gaps.

## Build

Needs: Rust, GTK 3 dev files, a C compiler, `git`, `curl`, `xz`.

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

Keys: `F6` swap focus terminal/editor, `Ctrl+S` save, `Ctrl+W` close tab (confirms if unsaved),
Mouse wheel scrolls terminal history.

## Test

`scripts/demo.sh [OUT.png]` runs the app under Xvfb with real key events (XTEST),
checks that an edit made in the pane is saved to disk, and writes a screenshot.
