# Resource usage
(authored by agents unless marked 🧑)

🧑 Rule: "Do not stress disks, understand CPU/RAM/IO stress; check and make sure no code you run does, including third-party code."

Checked: 2026-12-18, commit e549c8f. Static reading only; nothing was run or measured for this check.

## Build (heavy, one-off)
- `scripts/build-vt.sh`: downloads Zig (~50 MB, SHA-256 verified), shallow-fetches one pinned Ghostty commit, then `zig build` of libghostty-vt.
  - CPU: zig uses all cores by default; run it under a CPU/memory cap.
  - disk: writes `data/` (~1.2 GB incl. Zig cache); skips download/fetch when already present.
- `cargo build`: GPUI and its dependency tree; CPU-heavy, multi-core; `target/` ~4-5 GB debug.
  - cap jobs (e.g. `-j`) and memory; put `CARGO_TARGET_DIR` on local disk, not network storage.
- `build.rs`: compiles one small C file; no network, no extra disk.

## App at runtime (light)
- one reader thread per terminal, blocking on the pty (no busy loop); one control-socket thread.
- disk writes: only when the user saves a file in the editor or clicks a Markdown checkbox (rewrites that file, at most 16 MB).
- CPU: repaints the full terminal each frame; output-heavy child programs raise CPU, not disk.
- memory: unbounded in-memory channel for pty output; a program flooding output faster than rendering can grow RAM.

## Playtest (`scripts/playtest.sh`, moderate)
- seven parts in parallel, each with its own copy of the following; all together ran in about 35 s pinned to one core (2026-12-23).
- starts Xvfb, the app (software Vulkan, so rendering uses CPU), throwaway tmux servers, and optionally a throwaway sshd on 127.0.0.1:2298.
- all are killed on exit by a trap.
- writes small test files and ~70 PNG screenshots (few MB) into one `mktemp -d` dir; it does not delete that dir, so remove it after looking.
- no large files, no loops over the filesystem.

## Third-party code
- Zig, Ghostty, GPUI, image, smol, html5ever, pulldown-cmark, libc, cc: only their build and the behavior above were reviewed, not their internals.
