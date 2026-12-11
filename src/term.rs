//! Terminal state (libghostty-vt + pty) and its GPUI painting, key encoding and wheel scrolling.
use crate::pty::Pty;
use crate::vt::{Snapshot, Vt, FLAG_BOLD, FLAG_ITALIC, FLAG_UNDERLINE_MASK};
use gpui::{canvas, Styled, fill, point, px, rgb, size, App, Bounds, Context, Font, FontStyle, FontWeight, Hsla, IntoElement, Keystroke, Pixels, TextRun, UnderlineStyle, Window};

#[cfg(target_os = "macos")]
pub const FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const FONT: &str = "DejaVu Sans Mono";
const FONT_PX: f32 = 15.0;
/// Line height as a multiple of the font size.
const LINE_SCALE: f32 = 1.25;
/// Accent colour marking the focused pane.
pub const ACCENT: u32 = 0x3794ff;

pub struct Term {
    vt: Vt,
    pty: Pty,
    /// Cell width in px.
    cell_w: Pixels,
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

/// Bytes a key press sends to the shell; `None` for keys with no terminal meaning.
fn key_bytes(ks: &Keystroke) -> Option<Vec<u8>> {
    let m = ks.modifiers;
    if m.platform {
        return None;
    }
    let seq = match ks.key.as_str() {
        "enter" => "\r",
        "backspace" => "\x7f",
        "tab" if m.shift => "\x1b[Z",
        "tab" => "\t",
        "escape" => "\x1b",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "right" => "\x1b[C",
        "left" => "\x1b[D",
        "home" => "\x1b[H",
        "end" => "\x1b[F",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "delete" => "\x1b[3~",
        "insert" => "\x1b[2~",
        _ => "",
    };
    if !seq.is_empty() {
        return Some(seq.as_bytes().to_vec());
    }
    let ch = if ks.key == "space" { ' ' } else { ks.key_char.as_deref().unwrap_or(&ks.key).chars().next()? };
    if ks.key.chars().count() != 1 && ks.key != "space" && ks.key_char.is_none() {
        return None;
    }
    let mut out = Vec::new();
    if m.alt {
        out.push(0x1b);
    }
    if m.control && ks.key.len() == 1 && ks.key.is_ascii() {
        out.push(ks.key.as_bytes()[0].to_ascii_uppercase() & 0x1f);
    } else if m.control && ks.key == "space" {
        out.push(0);
    } else {
        out.extend(ch.to_string().into_bytes());
    }
    Some(out)
}

impl Term {
    pub fn new(pty: Pty, cx: &App) -> Option<Term> {
        let ts = cx.text_system();
        let id = ts.resolve_font(&font(false, false));
        let cell_w = ts.advance(id, px(FONT_PX), 'm').ok()?.width;
        Some(Term { vt: Vt::new(80, 24)?, pty, cell_w })
    }

    pub fn cell_h(&self, _window: &Window) -> Pixels {
        px((FONT_PX * LINE_SCALE).round())
    }

    pub fn send(&self, bytes: &[u8]) {
        self.pty.write(bytes);
    }

    /// Feeds pty output to the emulator and writes its query replies back.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.vt.write(bytes);
        let reply = self.vt.take_reply();
        self.pty.write(&reply);
    }

    pub fn key_down(&mut self, ks: &Keystroke, cx: &mut Context<crate::Root>) {
        let m = ks.modifiers;
        let paste = (ks.key == "v" && (m.platform || (m.control && m.shift))) || (ks.key == "insert" && m.shift);
        if paste {
            if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.vt.scroll_bottom();
                self.pty.write(t.as_bytes());
            }
        } else if let Some(b) = key_bytes(ks) {
            self.vt.scroll_bottom();
            self.pty.write(&b);
        }
    }

    /// Scrolls the viewport; positive lines go down (towards the prompt), negative up into scrollback.
    pub fn scroll(&mut self, lines: f32) {
        self.vt.scroll(lines.round() as isize);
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
        let (fg, bg) = if is_cursor { (c.bg, c.fg) } else { (c.fg, c.bg) };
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
