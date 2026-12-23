//! Editor pane: line-based buffer with undo, selection, clipboard, scrolling and GPUI painting.
//!
//! Layout is per line: every `Line` carries a derived `layout::Style` (font scale, styled spans, image kind),
//! and all geometry goes through `Tab::line_h` / `Tab::y_of`. `Tab::restyle` re-derives styles after each edit
//! (Markdown for `.md`); painting is one loop over visible rows (`Row`) shaping each line with one `TextRun` per span.
use crate::layout::{self, Face, Kind, Span, Style};
use crate::term::FONT;
use gpui::{canvas, fill, point, px, rgb, size, App, Bounds, ClipboardItem, ContentMask, Font, FontStyle, FontWeight, Hsla, IntoElement, KeyDownEvent, Modifiers, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, Styled, TextRun, Window};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc};

mod vim;
use vim::{Act, Mode, Vim};

#[cfg(target_os = "macos")]
pub const PROSE_FONT: &str = "Helvetica Neue";
#[cfg(not(target_os = "macos"))]
pub const PROSE_FONT: &str = "DejaVu Sans";
/// Inline images are fitted into this box (px) and padded vertically.
const IMG_MAX: (f32, f32) = (640., 240.);
const IMG_PAD: f32 = 6.;

/// A decoded image ready to paint, with its natural size.
#[derive(Clone)]
pub struct Img {
    pub data: Arc<gpui::RenderImage>,
    pub w: f32,
    pub h: f32,
}

pub fn load_image(path: &std::path::Path) -> Option<Img> {
    let mut rgba = image::open(path).ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    for p in rgba.chunks_exact_mut(4) {
        p.swap(0, 2); // GPUI wants BGRA
    }
    let frame = image::Frame::new(rgba);
    Some(Img { data: Arc::new(gpui::RenderImage::new(smallvec::SmallVec::from_elem(frame, 1))), w: w as f32, h: h as f32 })
}

const BASE_PX: f32 = 14.0;
const LINE_SCALE: f32 = 1.4;
const GUTTER_PAD: f32 = 10.0;
const TAB_WIDTH: usize = 4;
const BG: u32 = 0x1e1e1e;
const FG: u32 = 0xd4d4d4;
const DIM: u32 = 0x6e7681;
const SEL_BG: u32 = 0x264f78;

/// Buffer position: line index and byte column (always on a char boundary).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

/// One buffer line: its text plus display `style` (font scale, spans, kind) derived by `layout`.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub style: Style,
}

/// Text storage: lines without terminators.
#[derive(Debug)]
pub struct Buffer {
    pub lines: Vec<Line>,
}

/// End position after inserting `text` at `at`.
fn end_of(at: Pos, text: &str) -> Pos {
    match text.rsplit_once('\n') {
        None => Pos { line: at.line, col: at.col + text.len() },
        Some((head, tail)) => Pos { line: at.line + head.matches('\n').count() + 1, col: tail.len() },
    }
}

impl Buffer {
    pub fn from_text(text: &str) -> Buffer {
        Buffer { lines: text.split('\n').map(|t| Line { text: t.to_string(), style: Style::default() }).collect() }
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    pub fn end(&self) -> Pos {
        let line = self.lines.len() - 1;
        Pos { line, col: self.lines[line].text.len() }
    }

    pub fn slice(&self, a: Pos, b: Pos) -> String {
        if a.line == b.line {
            return self.lines[a.line].text[a.col..b.col].to_string();
        }
        let mut s = self.lines[a.line].text[a.col..].to_string();
        for l in &self.lines[a.line + 1..b.line] {
            s.push('\n');
            s.push_str(&l.text);
        }
        s.push('\n');
        s.push_str(&self.lines[b.line].text[..b.col]);
        s
    }

    /// Replaces `a..b` with `text`; returns the end of the inserted text. New lines get default style until `Tab::restyle`.
    pub fn replace(&mut self, a: Pos, b: Pos, text: &str) -> Pos {
        let tail = self.lines[b.line].text[b.col..].to_string();
        let mut joined = format!("{}{}{}", &self.lines[a.line].text[..a.col], text, tail);
        let mut new: Vec<Line> = joined.split('\n').map(|t| Line { text: t.to_string(), style: Style::default() }).collect();
        joined.clear();
        self.lines.splice(a.line..=b.line, new.drain(..));
        end_of(a, text)
    }
}

struct Edit {
    at: Pos,
    removed: String,
    inserted: String,
    /// Further plain typing may be merged into this entry.
    mergeable: bool,
    /// Vim undo unit: `u` reverts every entry of the newest group.
    group: u64,
}

/// One open file.
pub struct Tab {
    pub path: String,
    pub buf: Buffer,
    cursor: Pos,
    /// Selection anchor; the selection is `anchor..cursor` (either order).
    anchor: Option<Pos>,
    /// Desired column in chars for vertical movement.
    want: Option<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// `undo.len()` at the last save/load, `None` once unreachable.
    saved_depth: Option<usize>,
    crlf: bool,
    /// Markdown layout rules apply (by file extension).
    rich: bool,
    images: HashMap<String, Option<Img>>,
    /// Vertical scroll offset in px.
    scroll: f32,
    vim: Vim,
    /// The file ends with a newline that is not in the buffer (modal editing).
    eol: bool,
    /// Current undo group (bumped per normal-mode command in modal editing).
    group: u64,
    /// Height of the painted text area in px, refreshed before each key.
    view_h: f32,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Tab {
    /// `modal`: Vim semantics, where the final newline is not an extra empty line (restored on save).
    pub fn open_with(path: &str, modal: bool) -> std::io::Result<Tab> {
        if !std::fs::metadata(path)?.is_file() {
            return Err(std::io::Error::other("not a regular file")); // a FIFO or device would hang the UI
        }
        let raw = std::fs::read_to_string(path)?;
        let crlf = raw.contains("\r\n");
        let mut text = if crlf { raw.replace("\r\n", "\n") } else { raw };
        let eol = modal && text.len() > 1 && text.ends_with('\n');
        if eol {
            text.pop();
        }
        let rich = matches!(path.rsplit_once('.'), Some((_, "md" | "markdown")));
        let mut t = Tab { path: path.into(), buf: Buffer::from_text(&text), cursor: Pos::default(), anchor: None, want: None, undo: vec![], redo: vec![], saved_depth: Some(0), crlf, rich, images: HashMap::new(), scroll: 0., vim: Vim::new(modal), group: 0, view_h: 0., eol };
        t.restyle();
        Ok(t)
    }

    pub fn dirty(&self) -> bool {
        self.saved_depth != Some(self.undo.len())
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        let mut text = self.buf.text();
        if self.eol {
            text.push('\n');
        }
        std::fs::write(&self.path, if self.crlf { text.replace('\n', "\r\n") } else { text })?;
        self.saved_depth = Some(self.undo.len());
        if let Some(e) = self.undo.last_mut() {
            e.mergeable = false;
        }
        Ok(())
    }

    /// Re-derives every line's display style from its text (called after any buffer change) and loads new images.
    fn restyle(&mut self) {
        if !self.rich {
            return;
        }
        let styles = layout::markdown(self.buf.lines.iter().map(|l| l.text.as_str()));
        let dir = std::path::Path::new(&self.path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for (l, st) in self.buf.lines.iter_mut().zip(styles) {
            l.style = st;
        }
        for l in &mut self.buf.lines {
            if let Kind::Image(p) = &l.style.kind {
                let img = self.images.entry(p.clone()).or_insert_with(|| load_image(&dir.join(p)));
                if img.is_none() {
                    l.style.kind = Kind::Text; // unreadable image: stay a text line
                }
            }
        }
    }

    /// The image drawn in place of `line`'s text: only for image lines the cursor is not on.
    fn image_of(&self, line: usize) -> Option<&Img> {
        let Kind::Image(p) = &self.buf.lines[line].style.kind else { return None };
        if self.cursor.line == line {
            return None;
        }
        self.images.get(p)?.as_ref()
    }

    /// Display size of an image fitted into `IMG_MAX`, never upscaled.
    fn img_size(img: &Img) -> (f32, f32) {
        let k = (IMG_MAX.0 / img.w).min(IMG_MAX.1 / img.h).min(1.);
        (img.w * k, img.h * k)
    }

    fn font_px(&self, line: usize) -> f32 {
        BASE_PX * self.buf.lines[line].style.scale
    }

    fn line_h(&self, line: usize) -> f32 {
        match self.image_of(line) {
            Some(img) => Self::img_size(img).1 + 2. * IMG_PAD,
            None => (self.font_px(line) * LINE_SCALE).round(),
        }
    }

    fn y_of(&self, line: usize) -> f32 {
        (0..line).map(|i| self.line_h(i)).sum()
    }

    fn total_h(&self) -> f32 {
        self.y_of(self.buf.lines.len())
    }

    fn selection(&self) -> Option<(Pos, Pos)> {
        if self.vim.on {
            return self.vim_selection();
        }
        let a = self.anchor.filter(|a| *a != self.cursor)?;
        Some((a.min(self.cursor), a.max(self.cursor)))
    }

    // ---- editing ----

    fn edit(&mut self, a: Pos, b: Pos, text: &str) {
        let removed = self.buf.slice(a, b);
        let end = self.buf.replace(a, b, text);
        self.restyle();
        self.vim.changed = true;
        let plain = removed.is_empty() && text.chars().count() == 1 && !text.contains('\n') && !text.starts_with(' ');
        if !self.redo.is_empty() {
            self.redo.clear();
            if self.saved_depth.is_some_and(|d| d > self.undo.len()) {
                self.saved_depth = None;
            }
        }
        match self.undo.last_mut() {
            Some(l) if plain && l.mergeable && l.group == self.group && l.removed.is_empty() && end_of(l.at, &l.inserted) == a => l.inserted.push_str(text),
            _ => self.undo.push(Edit { at: a, removed, inserted: text.to_string(), mergeable: plain, group: self.group }),
        }
        self.cursor = end;
        self.anchor = None;
        self.want = None;
    }

    /// Takes over the mark of a `[ ]` that was just flipped in the file, as an undoable edit; false if the text differs.
    pub fn flip_mark(&mut self, (line, col): (usize, usize), mark: char) -> bool {
        let around = self.buf.lines.get(line).and_then(|l| l.text.as_bytes().get(col.wrapping_sub(1)..col + 2));
        if !matches!(around, Some([b'[', _, b']'])) {
            return false;
        }
        let (cursor, want) = (self.cursor, self.want);
        self.group += 1;
        self.edit(Pos { line, col }, Pos { line, col: col + 1 }, mark.encode_utf8(&mut [0; 4]));
        if let Some(e) = self.undo.last_mut() {
            e.mergeable = false;
        }
        self.group += 1;
        (self.cursor, self.want) = (cursor, want);
        self.saved_depth = Some(self.undo.len());
        true
    }

    fn insert(&mut self, text: &str) {
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        self.edit(a, b, text);
    }

    fn undo_redo(&mut self, undo: bool) {
        let e = if undo { self.undo.pop() } else { self.redo.pop() };
        let Some(mut e) = e else { return };
        let (from, to) = if undo { (e.inserted.clone(), e.removed.clone()) } else { (e.removed.clone(), e.inserted.clone()) };
        self.buf.replace(e.at, end_of(e.at, &from), &to);
        self.restyle();
        self.cursor = end_of(e.at, &to);
        self.anchor = None;
        self.want = None;
        e.mergeable = false;
        if undo { self.redo.push(e) } else { self.undo.push(e) }
    }

    fn delete(&mut self, forward: bool, by_word: bool) {
        if let Some((a, b)) = self.selection() {
            return self.edit(a, b, "");
        }
        let other = if forward { self.next(self.cursor, by_word) } else { self.prev(self.cursor, by_word) };
        let (a, b) = (self.cursor.min(other), self.cursor.max(other));
        if a != b {
            self.edit(a, b, "");
        }
    }

    // ---- movement ----

    fn prev(&self, p: Pos, word: bool) -> Pos {
        let mut p = p;
        loop {
            let t = &self.buf.lines[p.line].text;
            match t[..p.col].chars().next_back() {
                None if p.line == 0 => return p,
                None => p = Pos { line: p.line - 1, col: self.buf.lines[p.line - 1].text.len() },
                Some(c) => {
                    p.col -= c.len_utf8();
                    if !word {
                        return p;
                    }
                    if is_word(c) {
                        while let Some(c) = self.buf.lines[p.line].text[..p.col].chars().next_back().filter(|c| is_word(*c)) {
                            p.col -= c.len_utf8();
                        }
                        return p;
                    }
                    if !c.is_whitespace() {
                        return p;
                    }
                }
            }
            if !word {
                return p;
            }
        }
    }

    fn next(&self, p: Pos, word: bool) -> Pos {
        let mut p = p;
        loop {
            let t = &self.buf.lines[p.line].text;
            match t[p.col..].chars().next() {
                None if p.line + 1 == self.buf.lines.len() => return p,
                None => p = Pos { line: p.line + 1, col: 0 },
                Some(c) => {
                    p.col += c.len_utf8();
                    if !word {
                        return p;
                    }
                    if is_word(c) {
                        while let Some(c) = self.buf.lines[p.line].text[p.col..].chars().next().filter(|c| is_word(*c)) {
                            p.col += c.len_utf8();
                        }
                        return p;
                    }
                    if !c.is_whitespace() {
                        return p;
                    }
                }
            }
            if !word {
                return p;
            }
        }
    }

    /// Moves the cursor; `extend` keeps/starts a selection.
    fn go(&mut self, to: Pos, extend: bool, keep_want: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
        if !keep_want {
            self.want = None;
        }
    }

    fn vertical(&mut self, delta: isize, extend: bool) {
        let want = *self.want.get_or_insert_with(|| self.buf.lines[self.cursor.line].text[..self.cursor.col].chars().count());
        let n = self.buf.lines.len() as isize;
        let line = (self.cursor.line as isize + delta).clamp(0, n - 1) as usize;
        let t = &self.buf.lines[line].text;
        let col = t.char_indices().nth(want).map_or(t.len(), |(i, _)| i);
        let to = if self.cursor.line as isize + delta < 0 {
            Pos { line: 0, col: 0 }
        } else if self.cursor.line as isize + delta >= n {
            self.buf.end()
        } else {
            Pos { line, col }
        };
        self.go(to, extend, true);
    }

    fn line_start(&self) -> Pos {
        // smart home: first non-blank, then column 0
        let t = &self.buf.lines[self.cursor.line].text;
        let ind = t.len() - t.trim_start().len();
        Pos { line: self.cursor.line, col: if self.cursor.col == ind { 0 } else { ind } }
    }

    fn select_word(&mut self) {
        let t = &self.buf.lines[self.cursor.line].text;
        let c = self.cursor.col;
        let kind = |ch: char| if is_word(ch) { 0 } else if ch.is_whitespace() { 1 } else { 2 };
        let at = t[c..].chars().next().or_else(|| t[..c].chars().next_back()).map_or(1, kind);
        let mut a = c;
        while let Some(ch) = t[..a].chars().next_back().filter(|ch| kind(*ch) == at) {
            a -= ch.len_utf8();
        }
        let mut b = c;
        while let Some(ch) = t[b..].chars().next().filter(|ch| kind(*ch) == at) {
            b += ch.len_utf8();
        }
        self.anchor = Some(Pos { line: self.cursor.line, col: a });
        self.cursor.col = b;
    }

    fn ensure_visible(&mut self, view_h: f32) {
        // scrolloff=3 in modal mode
        let m = if self.vim.on { 3. * (BASE_PX * LINE_SCALE).round() } else { 0. };
        let top = self.y_of(self.cursor.line);
        let bottom = top + self.line_h(self.cursor.line);
        if top - m < self.scroll {
            self.scroll = (top - m).max(0.);
        } else if bottom + m > self.scroll + view_h {
            self.scroll = bottom + m - view_h;
        }
        self.clamp_scroll(view_h);
    }

    fn clamp_scroll(&mut self, view_h: f32) {
        self.scroll = self.scroll.min(self.total_h() - view_h / 2.).max(0.);
    }
}

/// Result of an editor key press, for `Root` to act on.
pub enum KeyResult {
    Ignored,
    Handled,
    /// The last tab was closed.
    Emptied,
}

pub struct Editor {
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Status text shown in the tab bar (save result, discard prompt).
    pub status: String,
    /// Tab index awaiting a second Ctrl+W to discard unsaved changes.
    confirm_close: Option<usize>,
    /// Modal (Vim) editing on; `SUPERTERM_VIM=0` or `:set novim` turns it off.
    modal: bool,
    /// Painted text area (window coordinates), written during paint, read by mouse handlers.
    area: Rc<Cell<Bounds<Pixels>>>,
}

fn font() -> Font {
    Font { family: FONT.into(), features: Default::default(), fallbacks: None, weight: FontWeight::NORMAL, style: FontStyle::Normal }
}

fn shape(text: &str, px_size: f32, color: Hsla, window: &Window) -> gpui::ShapedLine {
    let run = TextRun { len: text.len(), font: font(), color, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(text.to_string().into(), px(px_size), &[run], None)
}

/// Shapes a styled line: one `TextRun` per span (face, weight, color).
fn shape_styled(text: &str, spans: &[Span], px_size: f32, window: &Window) -> gpui::ShapedLine {
    let run = |len: usize, face: Face, bold: bool, color: Option<u32>| {
        let mut f = font();
        if face == Face::Prose {
            f.family = PROSE_FONT.into();
        }
        if bold {
            f.weight = FontWeight::BOLD;
        }
        TextRun { len, font: f, color: rgb(color.unwrap_or(FG)).into(), background_color: None, underline: None, strikethrough: None }
    };
    let mut runs = vec![];
    let mut at = 0;
    for s in spans {
        if s.range.start > at {
            runs.push(run(s.range.start - at, Face::Mono, false, None));
        }
        runs.push(run(s.range.len(), s.style.face, s.style.bold, s.style.color));
        at = s.range.end;
    }
    if at < text.len() || runs.is_empty() {
        runs.push(run(text.len() - at, Face::Mono, false, None));
    }
    window.text_system().shape_line(text.to_string().into(), px(px_size), &runs, None)
}

fn x_at(line: &gpui::ShapedLine, col: usize, text: &str) -> Pixels {
    if text.is_empty() { px(0.) } else { line.x_for_index(col.min(text.len())) }
}

/// Key as a Vim-style token (`x`, `<Esc>`, `<C-r>`, `<A-j>`); `None` for keys that mean nothing in modal editing.
fn vim_token(ks: &gpui::Keystroke) -> Option<String> {
    let m = ks.modifiers;
    let key = ks.key.as_str();
    let named = match key {
        "escape" => "Esc",
        "enter" => "CR",
        "backspace" => "BS",
        "tab" => "Tab",
        "delete" => "Del",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        _ => "",
    };
    if !named.is_empty() {
        return Some(format!("<{named}>"));
    }
    if key == "space" && !is_cmd(&m) {
        return Some(" ".into());
    }
    if key.chars().count() == 1 && (is_cmd(&m) || m.alt) {
        let k = key.to_lowercase();
        return Some(format!("<{}-{k}>", if m.alt && !is_cmd(&m) { "A" } else { "C" }));
    }
    ks.key_char.as_deref().filter(|s| s.chars().count() == 1 && s.chars().all(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c))).map(String::from)
}

fn is_cmd(m: &Modifiers) -> bool {
    m.control || m.platform
}

impl Editor {
    pub fn new() -> Editor {
        Editor { tabs: vec![], active: 0, status: String::new(), confirm_close: None, modal: std::env::var("SUPERTERM_VIM").map_or(true, |v| v != "0"), area: Rc::new(Cell::new(Bounds::default())) }
    }

    pub fn open(&mut self, path: &str) -> std::io::Result<()> {
        self.confirm_close = None;
        match self.tabs.iter().position(|t| t.path == path) {
            Some(i) => {
                // never clobber unsaved edits with a reload, and keep undo and cursor if the file is unchanged
                if !self.tabs[i].dirty() {
                    let new = Tab::open_with(path, self.modal)?;
                    if new.buf.text() != self.tabs[i].buf.text() {
                        self.tabs[i] = new;
                    }
                }
                self.active = i;
            }
            None => {
                self.tabs.push(Tab::open_with(path, self.modal)?);
                self.active = self.tabs.len() - 1;
            }
        }
        self.status.clear();
        Ok(())
    }

    /// Re-reads tab `i` from disk, dropping its edits.
    pub fn reload(&mut self, i: usize) -> std::io::Result<()> {
        self.tabs[i] = Tab::open_with(&self.tabs[i].path, self.modal)?;
        Ok(())
    }

    fn view_h(&self) -> f32 {
        self.area.get().size.height.into()
    }

    fn act(&mut self, act: Act) -> KeyResult {
        let n = self.tabs.len();
        match act {
            Act::None => KeyResult::Handled,
            Act::NextTab(d) => {
                self.active = (self.active as isize + d).rem_euclid(n as isize) as usize;
                KeyResult::Handled
            }
            Act::Reload => {
                let path = self.tabs[self.active].path.clone();
                match Tab::open_with(&path, true) {
                    Ok(nt) => self.tabs[self.active] = nt,
                    Err(e) => self.status = format!("E484: {e}"),
                }
                KeyResult::Handled
            }
            Act::SetModal(on) => {
                self.modal = on;
                for t in &mut self.tabs {
                    if on && !t.eol && !t.dirty() && t.buf.lines.len() > 1 && t.buf.lines.last().is_some_and(|l| l.text.is_empty()) {
                        t.buf.lines.pop(); // the final newline is not a line in modal editing
                        t.eol = true;
                        t.cursor.line = t.cursor.line.min(t.buf.lines.len() - 1);
                    }
                    if !on && t.eol {
                        t.buf.lines.push(Line { text: String::new(), style: Style::default() });
                        t.eol = false;
                    }
                    t.vim.on = on;
                    t.vim.mode = Mode::Normal;
                    t.anchor = None;
                }
                self.status = format!("modal editing {}", if on { "on" } else { "off" });
                KeyResult::Handled
            }
            Act::Quit(force) => {
                if !force && self.tabs[self.active].dirty() {
                    self.status = "E37: No write since last change (add ! to override)".into();
                    return KeyResult::Handled;
                }
                self.tabs.remove(self.active);
                self.active = self.active.min(n.saturating_sub(2));
                self.status.clear();
                if n == 1 { KeyResult::Emptied } else { KeyResult::Handled }
            }
        }
    }

    pub fn key(&mut self, ev: &KeyDownEvent, cx: &mut App) -> KeyResult {
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let n = self.tabs.len();
        let key = ks.key.as_str();
        let was_confirming = self.confirm_close.take();
        if key == "w" && is_cmd(&m) {
            if self.tabs[self.active].dirty() && was_confirming != Some(self.active) {
                self.confirm_close = Some(self.active);
                self.status = "unsaved changes: Ctrl+S to save, Ctrl+W again to discard".into();
                return KeyResult::Handled;
            }
            self.tabs.remove(self.active);
            self.active = self.active.min(n.saturating_sub(2));
            self.status.clear();
            return if n == 1 { KeyResult::Emptied } else { KeyResult::Handled };
        }
        if m.control && (key == "pageup" || key == "pagedown") {
            self.active = if key == "pageup" { (self.active + n - 1) % n } else { (self.active + 1) % n };
            return KeyResult::Handled;
        }
        if key == "f7" {
            return self.act(Act::SetModal(!self.modal));
        }
        let vh = self.view_h();
        let page = ((vh / (BASE_PX * LINE_SCALE).round()) as isize - 1).max(1);
        let line_h = (BASE_PX * LINE_SCALE).round();
        let t = &mut self.tabs[self.active];
        if t.vim.on && !(is_cmd(&m) && (m.shift || key == "s")) {
            let Some(tok) = vim_token(ks) else { return KeyResult::Ignored };
            t.view_h = vh;
            t.vim.page = page as usize + 1;
            t.vim.top = (t.scroll / line_h) as usize;
            t.vim.bottom = ((t.scroll + vh) / line_h) as usize;
            let act = t.vim_key(&tok, cx);
            t.ensure_visible(vh);
            self.status = t.vim.label();
            return self.act(act);
        }
        let sh = m.shift;
        let word = m.control || m.alt;
        let cmd = is_cmd(&m);
        match key {
            "s" if cmd => {
                self.status = match t.save() {
                    Ok(()) => format!("saved {} lines", t.buf.lines.len()),
                    Err(e) => format!("save failed: {e}"),
                };
                return KeyResult::Handled;
            }
            "z" if cmd && !sh => t.undo_redo(true),
            "z" if cmd => t.undo_redo(false),
            "y" if cmd => t.undo_redo(false),
            "a" if cmd => {
                t.anchor = Some(Pos::default());
                t.cursor = t.buf.end();
            }
            "c" | "x" if cmd => {
                if let Some((a, b)) = t.selection() {
                    cx.write_to_clipboard(ClipboardItem::new_string(t.buf.slice(a, b)));
                    if key == "x" {
                        t.edit(a, b, "");
                    }
                }
            }
            "v" if cmd => {
                if let Some(s) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    t.insert(&s.replace("\r\n", "\n").replace('\r', "\n"));
                }
            }
            "left" => {
                let to = match t.selection() {
                    Some((a, _)) if !sh && !word => a,
                    _ => t.prev(t.cursor, word),
                };
                t.go(to, sh, false)
            }
            "right" => {
                let to = match t.selection() {
                    Some((_, b)) if !sh && !word => b,
                    _ => t.next(t.cursor, word),
                };
                t.go(to, sh, false)
            }
            "up" => t.vertical(-1, sh),
            "down" => t.vertical(1, sh),
            "pageup" => t.vertical(-page, sh),
            "pagedown" => t.vertical(page, sh),
            "home" if m.control => t.go(Pos::default(), sh, false),
            "end" if m.control => t.go(t.buf.end(), sh, false),
            "home" => t.go(t.line_start(), sh, false),
            "end" => t.go(Pos { line: t.cursor.line, col: t.buf.lines[t.cursor.line].text.len() }, sh, false),
            "backspace" => t.delete(false, word),
            "delete" => t.delete(true, word),
            "enter" => {
                let l = &t.buf.lines[t.cursor.line].text;
                let indent: String = l[..t.cursor.col.min(l.len())].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                t.insert(&format!("\n{indent}"));
            }
            "tab" if !cmd => {
                let col = t.buf.lines[t.cursor.line].text[..t.cursor.col].chars().count();
                t.insert(&" ".repeat(TAB_WIDTH - col % TAB_WIDTH));
            }
            "space" if !cmd => t.insert(" "),
            _ => {
                let text = ks.key_char.as_deref().filter(|s| !cmd && !s.is_empty() && s.chars().all(|c| !c.is_control() && !('\u{f700}'..='\u{f8ff}').contains(&c)));
                match text {
                    Some(s) => t.insert(s),
                    None => return KeyResult::Ignored,
                }
            }
        }
        t.ensure_visible(vh);
        KeyResult::Handled
    }

    pub fn scroll(&mut self, ev: &ScrollEvent) {
        let vh = self.view_h();
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let dy: f32 = ev.delta.pixel_delta(px(BASE_PX * LINE_SCALE)).y.into();
        t.scroll -= dy;
        t.clamp_scroll(vh);
    }

    fn gutter_w(&self, window: &Window) -> f32 {
        let t = &self.tabs[self.active];
        let digits = t.buf.lines.len().to_string().len().max(3);
        let w: f32 = shape("0", BASE_PX, rgb(FG).into(), window).width().into();
        w * digits as f32 + GUTTER_PAD * 2.
    }

    /// Buffer position under window point `p`.
    fn hit(&self, p: Point<Pixels>, window: &Window) -> Pos {
        let area = self.area.get();
        let t = &self.tabs[self.active];
        let y = f32::from(p.y - area.origin.y) + t.scroll;
        let (mut line, mut top) = (0, 0.);
        while line + 1 < t.buf.lines.len() && top + t.line_h(line) <= y {
            top += t.line_h(line);
            line += 1;
        }
        let text = &t.buf.lines[line].text;
        let x = (f32::from(p.x - area.origin.x) - self.gutter_w(window)).max(0.);
        let l = &t.buf.lines[line];
        let col = if text.is_empty() || t.image_of(line).is_some() { 0 } else { shape_styled(text, &l.style.spans, t.font_px(line), window).closest_index_for_x(px(x)) };
        Pos { line, col }
    }

    pub fn mouse_down(&mut self, ev: &MouseDownEvent, window: &Window) {
        self.confirm_close = None;
        if self.tabs.is_empty() {
            return;
        }
        let at = self.hit(ev.position, window);
        let vh = self.view_h();
        let t = &mut self.tabs[self.active];
        match ev.click_count {
            1 => {
                let keep = ev.modifiers.shift;
                t.go(at, keep, false);
                if !keep {
                    t.anchor = Some(at);
                }
            }
            2 => {
                t.cursor = at;
                t.select_word();
            }
            _ => {
                t.anchor = Some(Pos { line: at.line, col: 0 });
                t.cursor = if at.line + 1 < t.buf.lines.len() { Pos { line: at.line + 1, col: 0 } } else { t.buf.end() };
            }
        }
        t.ensure_visible(vh);
    }

    pub fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &Window) {
        if self.tabs.is_empty() || ev.pressed_button != Some(gpui::MouseButton::Left) {
            return;
        }
        let at = self.hit(ev.position, window);
        let vh = self.view_h();
        let t = &mut self.tabs[self.active];
        t.cursor = at;
        t.ensure_visible(vh);
    }

    /// Painting element for the active tab.
    pub fn view(&mut self, focused: bool, window: &Window) -> impl IntoElement {
        let gutter = self.gutter_w(window);
        let vh = self.view_h();
        let t = &mut self.tabs[self.active];
        t.clamp_scroll(vh);
        let scroll = t.scroll;
        // rows that intersect the viewport (+ one screenful of slack for the first frame, where the area is unknown)
        let mut rows = vec![];
        let mut y = 0.;
        let limit = scroll + if vh > 0. { vh } else { 4000. };
        for (i, l) in t.buf.lines.iter().enumerate() {
            let h = t.line_h(i);
            if y + h > scroll && y < limit {
                rows.push((i, y - scroll, h, BASE_PX * l.style.scale, l.text.clone(), l.style.spans.clone(), t.image_of(i).cloned()));
            }
            y += h;
        }
        let (cursor, sel) = (t.cursor, t.selection());
        let (rel, block) = (t.vim.on, t.vim.on && t.vim.mode != Mode::Insert);
        let cwidth = shape("0", BASE_PX, rgb(FG).into(), window).width();
        let area = self.area.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                area.set(bounds);
                window.paint_quad(fill(bounds, rgb(BG)));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if rel {
                        // colorcolumn=80
                        let x = gutter + f32::from(cwidth) * 80.;
                        window.paint_quad(fill(Bounds::new(bounds.origin + point(px(x), px(0.)), size(px(1.), bounds.size.height)), rgb(0x333333)));
                    }
                    for (i, ry, h, fpx, text, spans, img) in &rows {
                        let origin = bounds.origin + point(px(gutter), px(*ry));
                        let shaped = shape_styled(text, spans, *fpx, window);
                        if let Some((a, b)) = sel.filter(|(a, b)| (a.line..=b.line).contains(i)) {
                            let c0 = if *i == a.line { a.col } else { 0 };
                            let c1 = if *i == b.line { b.col } else { text.len() };
                            let x0 = x_at(&shaped, c0, text);
                            let mut x1 = x_at(&shaped, c1, text);
                            if *i < b.line {
                                x1 += px(*fpx * 0.6);
                            }
                            window.paint_quad(fill(Bounds::new(origin + point(x0, px(0.)), size(x1 - x0, px(*h))), rgb(SEL_BG)));
                        }
                        let label = if rel { cursor.line.abs_diff(*i).to_string() } else { (i + 1).to_string() };
                        let num = shape(&label, BASE_PX, rgb(if rel && cursor.line == *i { FG } else { DIM }).into(), window);
                        let _ = num.paint(bounds.origin + point(px(gutter - GUTTER_PAD) - num.width(), px(*ry)), px(*h), gpui::TextAlign::Left, None, window, cx);
                        if let Some(img) = img {
                            let (w, ih) = Tab::img_size(img);
                            let ib = Bounds::new(origin + point(px(0.), px(IMG_PAD)), size(px(w), px(ih)));
                            let _ = window.paint_image(ib, ib, Default::default(), img.data.clone(), 0, false);
                        } else if !text.is_empty() {
                            let _ = shaped.paint(origin, px(*h), gpui::TextAlign::Left, None, window, cx);
                        }
                        if cursor.line == *i && img.is_none() {
                            let x = x_at(&shaped, cursor.col, text);
                            let color = if focused { rgb(0xffffff) } else { rgb(DIM) };
                            let w = if block {
                                let next = text[cursor.col.min(text.len())..].chars().next().map_or(0, |c| c.len_utf8());
                                if next > 0 { x_at(&shaped, cursor.col + next, text) - x } else { px(*fpx * 0.6) }
                            } else {
                                px(2.)
                            };
                            let color = if block && focused { gpui::hsla(0., 0., 1., 0.55) } else { color.into() };
                            window.paint_quad(fill(Bounds::new(origin + point(x, px(0.)), size(w, px(*h))), color));
                        }
                    }
                });
            },
        )
        .size_full()
    }
}
