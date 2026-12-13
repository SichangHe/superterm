//! Terminal state (libghostty-vt + pty) and its GPUI painting, key encoding and wheel scrolling.
use crate::pty::Pty;
use crate::vt::{KeyPress, Mode, MouseAction, Select, Snapshot, Vt, FLAG_BOLD, FLAG_ITALIC, FLAG_SELECTED, FLAG_UNDERLINE_MASK};
use gpui::{canvas, ScrollEvent, ClipboardItem, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Point, Styled, fill, point, px, rgb, size, App, Bounds, Context, Font, FontStyle, FontWeight, Hsla, IntoElement, Keystroke, Pixels, TextRun, UnderlineStyle, Window};

#[cfg(target_os = "macos")]
pub const FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const FONT: &str = "DejaVu Sans Mono";
const FONT_PX: f32 = 15.0;
/// Line height as a multiple of the font size.
const LINE_SCALE: f32 = 1.25;
/// Accent colour marking the focused pane.
pub const ACCENT: u32 = 0x3794ff;
/// Background of selected cells.
const SELECTION_BG: u32 = 0x264f78;
/// Height of the pane's top border; the grid starts below it.
pub const PANE_BORDER_PX: f32 = 3.0;

/// Finds OSC 52 clipboard writes (`ESC ] 52 ; SEL ; BASE64 BEL|ST`) in the pty stream, across chunks.
/// Reads (`?`) are ignored on purpose: remote programs must not read the local clipboard.
#[derive(Default)]
pub struct Osc52 {
    buf: Vec<u8>,
}

fn b64(s: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for &c in s.iter().filter(|c| **c != b'=' && !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

impl Osc52 {
    pub fn scan(&mut self, bytes: &[u8]) -> Vec<String> {
        const START: &[u8] = b"\x1b]52;";
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            let Some(i) = self.buf.windows(START.len()).position(|w| w == START) else {
                // keep a possible partial prefix
                let keep = self.buf.len().min(START.len() - 1);
                self.buf.drain(..self.buf.len() - keep);
                return out;
            };
            let body = &self.buf[i + START.len()..];
            let Some(end) = body.iter().position(|&c| c == 7 || c == 0x1b) else {
                if body.len() > 4 << 20 {
                    self.buf.clear();
                } else {
                    self.buf.drain(..i);
                }
                return out;
            };
            if let Some(data) = body[..end].iter().position(|&c| c == b';').map(|p| &body[p + 1..end]) {
                if data != b"?" {
                    if let Some(t) = b64(data).and_then(|d| String::from_utf8(d).ok()) {
                        out.push(t);
                    }
                }
            }
            let cut = i + START.len() + end;
            self.buf.drain(..cut);
        }
    }
}

pub struct Term {
    osc52: Osc52,
    vt: Vt,
    pty: Pty,
    /// Cell width in px.
    cell_w: Pixels,
    /// Viewport cell where a selection drag started.
    sel_anchor: Option<(u16, u16)>,
    /// Button whose press was reported to the app, until its release.
    reported: Option<MouseButton>,
    /// Fractional wheel lines not yet applied.
    scroll_rem: f32,
}

/// Spawns a thread forwarding pty output; the channel closes when the shell exits.
pub fn spawn_reader(pty: Pty) -> smol::channel::Receiver<Vec<u8>> {
    let (tx, rx) = smol::channel::unbounded();
    std::thread::spawn(move || loop {
        pty.wait_readable();
        match pty.read() {
            Ok(Some(b)) if b.is_empty() => {}
            Ok(Some(b)) => {
                if tx.send_blocking(b).is_err() {
                    return;
                }
            }
            _ => return,
        }
    });
    rx
}

fn font(bold: bool, italic: bool) -> Font {
    Font {
        family: FONT.into(),
        features: Default::default(),
        fallbacks: None,
        weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
    }
}

fn color(c: u32) -> Hsla {
    rgb(c).into()
}

/// `GHOSTTY_KEY_*` for a gpui key name (the unshifted key); 0 = unidentified.
fn ghostty_key(name: &str) -> u32 {
    const NAMED: [(&str, u32); 21] = [
        ("backspace", 53), ("enter", 58), ("space", 63), ("tab", 64), ("delete", 68), ("end", 69), ("home", 71),
        ("insert", 72), ("pagedown", 73), ("pageup", 74), ("down", 75), ("left", 76), ("right", 77), ("up", 78),
        ("escape", 120), ("`", 1), ("\\", 2), ("[", 3), ("]", 4), (",", 5), ("=", 16),
    ];
    const PUNCT: [(&str, u32); 5] = [("-", 46), (".", 47), ("'", 48), (";", 49), ("/", 50)];
    if let Some((_, k)) = NAMED.iter().chain(&PUNCT).find(|(n, _)| *n == name) {
        return *k;
    }
    match (name.as_bytes(), name.len()) {
        ([c @ b'a'..=b'z'], 1) => 20 + (c - b'a') as u32,
        ([c @ b'0'..=b'9'], 1) => 6 + (c - b'0') as u32,
        ([b'f', ..], 2..=3) => name[1..].parse::<u32>().ok().filter(|n| (1..=25).contains(n)).map_or(0, |n| 120 + n),
        _ => 0,
    }
}

/// `GHOSTTY_MODS_*` bits.
fn ghostty_mods(m: &Modifiers) -> u16 {
    m.shift as u16 | (m.control as u16) << 1 | (m.alt as u16) << 2 | (m.platform as u16) << 3
}

fn ghostty_button(b: MouseButton) -> i32 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 3,
        _ => 0,
    }
}

impl Term {
    pub fn new(pty: Pty, cx: &App) -> Option<Term> {
        let ts = cx.text_system();
        let id = ts.resolve_font(&font(false, false));
        let cell_w = ts.advance(id, px(FONT_PX), 'm').ok()?.width;
        Some(Term { osc52: Osc52::default(), vt: Vt::new(80, 24)?, pty, cell_w, sel_anchor: None, reported: None, scroll_rem: 0. })
    }

    pub fn cell_h(&self, _window: &Window) -> Pixels {
        px((FONT_PX * LINE_SCALE).round())
    }

    pub fn send(&self, bytes: &[u8]) {
        self.pty.write(bytes);
    }

    /// Feeds pty output to the emulator and writes its query replies back.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let clips = self.osc52.scan(bytes);
        self.vt.write(bytes);
        let reply = self.vt.take_reply();
        self.pty.write(&reply);
        clips
    }

    pub fn key_down(&mut self, ks: &Keystroke, repeat: bool, cx: &mut Context<crate::Root>) {
        let m = ks.modifiers;
        let copy = ks.key == "c" && if cfg!(target_os = "macos") { m.platform } else { m.control && m.shift };
        let paste = (ks.key == "v" && (m.platform || (m.control && m.shift))) || (ks.key == "insert" && m.shift);
        if copy {
            self.copy_selection(cx);
        } else if paste {
            if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.paste(&t);
            }
        } else if let Some(b) = self.encode_key(ks, repeat) {
            self.vt.select(Select::Clear, (0, 0), (0, 0));
            self.vt.scroll_bottom();
            self.pty.write(&b);
        }
    }

    /// Terminal bytes for a key press; `None` for app shortcuts and keys with no terminal meaning.
    fn encode_key(&mut self, ks: &Keystroke, repeat: bool) -> Option<Vec<u8>> {
        let m = ks.modifiers;
        let key = ghostty_key(&ks.key);
        if key == 0 || (cfg!(target_os = "macos") && m.platform) {
            return None;
        }
        let text = ks.key_char.as_deref().filter(|t| t.chars().all(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c))).unwrap_or("");
        let consumed = if m.shift && !text.is_empty() { 1 } else { 0 };
        let unshifted = ks.key.chars().next().filter(|_| ks.key.chars().count() == 1).unwrap_or(if ks.key == "space" { ' ' } else { '\0' });
        let bytes = self.vt.encode_key(&KeyPress { key, mods: ghostty_mods(&m), consumed, text, unshifted, repeat });
        (!bytes.is_empty()).then_some(bytes)
    }

    pub fn paste(&mut self, text: &str) {
        let bytes = self.vt.encode_paste(text);
        self.vt.scroll_bottom();
        self.pty.write(&bytes);
    }

    /// Copies the selection to the clipboard (and the primary selection on Linux).
    fn copy_selection(&mut self, cx: &mut Context<crate::Root>) {
        let Some(text) = self.vt.selection_text() else { return };
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        cx.write_to_primary(ClipboardItem::new_string(text.clone()));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Viewport position in cell units, clamped to the grid.
    fn cell_at(&self, pos: Point<Pixels>, window: &Window) -> (f32, f32) {
        let x = (pos.x / self.cell_w).clamp(0., self.vt.cols as f32 - 0.001);
        let y = ((pos.y - px(PANE_BORDER_PX)) / self.cell_h(window)).clamp(0., self.vt.rows as f32 - 0.001);
        (x, y)
    }

    fn cell_u16(&self, pos: Point<Pixels>, window: &Window) -> (u16, u16) {
        let (x, y) = self.cell_at(pos, window);
        (x as u16, y as u16)
    }

    /// Mouse events go to the app when it asked for them, unless Shift forces local selection.
    fn reporting(&self, m: &Modifiers) -> bool {
        self.vt.mouse_tracking() && !m.shift
    }

    pub fn mouse_down(&mut self, ev: &MouseDownEvent, window: &Window, cx: &mut Context<crate::Root>) {
        if self.reporting(&ev.modifiers) {
            self.reported = Some(ev.button);
            let at = self.cell_at(ev.position, window);
            let b = self.vt.encode_mouse(MouseAction::Press, ghostty_button(ev.button), ghostty_mods(&ev.modifiers), at, true);
            self.pty.write(&b);
            return;
        }
        let cell = self.cell_u16(ev.position, window);
        match (ev.button, ev.click_count) {
            (MouseButton::Left, 1) => {
                self.vt.select(Select::Clear, cell, cell);
                self.sel_anchor = Some(cell);
            }
            (MouseButton::Left, 2) => self.select_and_copy(Select::Word, cell, cx),
            (MouseButton::Left, _) => self.select_and_copy(Select::Line, cell, cx),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            (MouseButton::Middle, _) => {
                if let Some(t) = cx.read_from_primary().and_then(|c| c.text()) {
                    self.paste(&t);
                }
            }
            _ => {}
        }
    }

    fn select_and_copy(&mut self, kind: Select, cell: (u16, u16), cx: &mut Context<crate::Root>) {
        self.sel_anchor = None;
        if self.vt.select(kind, cell, cell) {
            self.copy_selection(cx);
        }
    }

    pub fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &Window) {
        if self.reporting(&ev.modifiers) {
            let at = self.cell_at(ev.position, window);
            let held = self.reported.map_or(0, ghostty_button);
            let b = self.vt.encode_mouse(MouseAction::Motion, held, ghostty_mods(&ev.modifiers), at, self.reported.is_some());
            self.pty.write(&b);
        } else if let (Some(anchor), Some(MouseButton::Left)) = (self.sel_anchor, ev.pressed_button) {
            let cell = self.cell_u16(ev.position, window);
            self.vt.select(Select::Range, anchor, cell);
        }
    }

    pub fn mouse_up(&mut self, ev: &MouseUpEvent, window: &Window, cx: &mut Context<crate::Root>) {
        if self.reported.take().is_some() {
            let at = self.cell_at(ev.position, window);
            let b = self.vt.encode_mouse(MouseAction::Release, ghostty_button(ev.button), ghostty_mods(&ev.modifiers), at, false);
            self.pty.write(&b);
        } else if self.sel_anchor.take().is_some() {
            self.copy_selection(cx);
        }
    }

    /// Wheel: reported to the app when it tracks the mouse, arrow keys on the alternate screen
    /// (alternate scroll mode), else scrolls history. Positive `lines` go towards history.
    pub fn scroll(&mut self, lines: f32, ev: &ScrollEvent, window: &Window) {
        self.scroll_rem += lines;
        let n = self.scroll_rem.trunc();
        self.scroll_rem -= n;
        let up = n > 0.;
        for _ in 0..n.abs() as usize {
            if self.reporting(&ev.modifiers) {
                let at = self.cell_at(ev.position, window);
                let b = self.vt.encode_mouse(MouseAction::Press, if up { 4 } else { 5 }, ghostty_mods(&ev.modifiers), at, false);
                self.pty.write(&b);
            } else if self.vt.mode(Mode::AltScreen) && self.vt.mode(Mode::AlternateScroll) {
                let key = if up { 78 } else { 75 };
                let b = self.vt.encode_key(&KeyPress { key, mods: 0, consumed: 0, text: "", unshifted: '\0', repeat: false });
                self.pty.write(&b);
            } else {
                self.vt.scroll(if up { -1 } else { 1 });
            }
        }
    }

    /// Resizes the grid to fit `w` x `h` px, then returns the painting element.
    pub fn view(&mut self, w: Pixels, h: Pixels, window: &Window, _cx: &mut App) -> impl IntoElement {
        let (cw, ch) = (self.cell_w, self.cell_h(window));
        let cols = ((w / cw) as u16).max(2);
        let rows = ((h / ch) as u16).max(2);
        if (cols, rows) != (self.vt.cols, self.vt.rows) {
            self.vt.resize(cols, rows);
            self.pty.resize(cols, rows);
        }
        let snap = self.vt.snapshot();
        canvas(|_, _, _| (), move |bounds, _, window, cx| paint(snap, cols as usize, bounds, (cw, ch), window, cx))
            .size_full()
    }
}

fn paint(snap: Option<Snapshot>, cols: usize, bounds: Bounds<Pixels>, (cw, ch): (Pixels, Pixels), window: &mut Window, cx: &mut App) {
    let Some(snap) = snap else { return };
    window.paint_quad(fill(bounds, color(snap.bg)));
    for (i, c) in snap.cells.iter().enumerate() {
        let n_cols = c.n_cols();
        if n_cols == 0 {
            continue;
        }
        let (col, row) = (i % cols, i / cols);
        let origin = bounds.origin + point(cw * col as f32, ch * row as f32);
        let w = cw * n_cols as f32;
        let is_cursor = snap.cursor == Some((col as u32, row as u32));
        let selected = c.flags & FLAG_SELECTED != 0;
        let (fg, bg) = if is_cursor { (c.bg, c.fg) } else if selected { (c.fg, SELECTION_BG) } else { (c.fg, c.bg) };
        if bg != snap.bg || is_cursor {
            window.paint_quad(fill(Bounds::new(origin, size(w, ch)), color(bg)));
        }
        let glyph = char::from_u32(c.cp).filter(|g| *g != ' ' && c.cp != 0);
        let underline = c.flags & FLAG_UNDERLINE_MASK != 0;
        if glyph.is_none() && !underline {
            continue;
        }
        let text = glyph.map_or(" ".to_string(), String::from);
        let run = TextRun {
            len: text.len(),
            font: font(c.flags & FLAG_BOLD != 0, c.flags & FLAG_ITALIC != 0),
            color: color(fg),
            background_color: None,
            underline: underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(color(fg)), wavy: false }),
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text.into(), px(FONT_PX), &[run], Some(w));
        let _ = line.paint(origin, ch, gpui::TextAlign::Left, None, window, cx);
    }
}
