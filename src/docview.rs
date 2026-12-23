//! Document pane: draws a `doc::Doc` natively beside the terminal and handles links, checkboxes and scrolling.
//!
//! What a document can cause, always through a user's click: open a web or mail link in the system browser, show another
//! local file in this pane, or flip one of its own `[ ]` marks. It has no way to reach the terminal.
use crate::doc::{self, Block, Body, Doc, Rich, Target, BOX_OFF, BOX_ON};
use crate::editor::{load_image, Img, PROSE_FONT};
use crate::term::{ACCENT, FONT};
use gpui::{prelude::*, *};
use std::{collections::HashMap, io::{Seek, SeekFrom, Write}, ops::Range, path::{Path, PathBuf}};

const BASE_PX: f32 = 15.;
const HEAD_SCALE: [f32; 7] = [1., 1.9, 1.55, 1.3, 1.15, 1., 0.9];
const INDENT_PX: f32 = 24.;
const PAD_PX: f32 = 20.;
const LINE_SCROLL_PX: f32 = 60.;
const IMG_MAX_H_PX: f32 = 480.;
const MAX_FILE_BYTES: u64 = 16 << 20;
const FG: u32 = 0xd4d4d4;
const HEAD_FG: u32 = 0xf0f0f0;
const DIM: u32 = 0x8b949e;
const CODE_FG: u32 = 0xce9178;
const PANEL_BG: u32 = 0x2b2b2b;
const LINE_FG: u32 = 0x444444;

/// Requests that need the rest of the app.
pub enum DocEvent {
    Close,
    /// Show the file's source in the editor.
    Edit(PathBuf),
    /// Checkbox click; `Root` calls `toggle` unless the file has unsaved edits in the editor.
    Toggle(usize),
}

pub struct DocView {
    pub path: PathBuf,
    /// File content `doc` was built from.
    src: String,
    doc: Doc,
    list: ListState,
    images: HashMap<String, Option<Img>>,
    history: Vec<(PathBuf, ListOffset)>,
    pub status: String,
    /// Target of the link under the mouse.
    hover: Option<String>,
    pub focus: FocusHandle,
}

impl EventEmitter<DocEvent> for DocView {}

fn is_html(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// Resolves `..` and symlinks, so that one file has one path.
pub fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.into())
}

fn is_doc(path: &Path) -> bool {
    is_html(path) || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// Accepts only a regular file of sane size (a FIFO or device would hang the UI).
fn check_file(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.is_file() && meta.len() <= MAX_FILE_BYTES { Ok(()) } else { Err("not a regular file under 16 MB".into()) }
}

fn read(path: &Path) -> Result<String, String> {
    check_file(path)?;
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

/// Overwrites one byte in place, so a failure cannot lose the rest of the file.
fn write_byte(path: &Path, at: usize, byte: u8) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(at as u64))?;
    f.write_all(&[byte])
}

impl DocView {
    /// A failure to read `path` shows in the pane's status text.
    pub fn open(path: &Path, focus: FocusHandle) -> DocView {
        let mut v = DocView {
            path: canonical(path),
            src: String::new(),
            doc: Doc::default(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            images: HashMap::new(),
            history: vec![],
            status: String::new(),
            hover: None,
            focus,
        };
        if let Err(e) = v.load(path, ListOffset::default()) {
            v.status = e;
        }
        v
    }

    /// Shows `path`; on error the current document stays.
    fn load(&mut self, path: &Path, at: ListOffset) -> Result<(), String> {
        let src = read(path)?;
        self.doc = if is_html(path) { doc::html(&src) } else { doc::markdown(&src) };
        self.src = src;
        self.path = canonical(path);
        self.images.clear();
        self.hover = None;
        self.status.clear();
        self.list.reset(self.doc.blocks.len());
        self.list.scroll_to(at);
        Ok(())
    }

    pub fn reload(&mut self) {
        let at = self.list.logical_scroll_top();
        if let Err(e) = self.load(&self.path.clone(), at) {
            self.status = e;
        }
    }

    /// Follows a link from the shown document, remembering where to come back to.
    pub fn go(&mut self, path: &Path, anchor: &str) {
        let path = &canonical(path);
        let from = (self.path.clone(), self.list.logical_scroll_top());
        if *path != self.path {
            if let Err(e) = self.load(path, ListOffset::default()) {
                self.status = format!("{}: {e}", path.display());
                return;
            }
        }
        self.status.clear();
        match self.doc.anchors.get(anchor) {
            Some(ix) => self.list.scroll_to(ListOffset { item_ix: *ix, offset_in_item: px(0.) }),
            None if anchor.is_empty() || anchor == "top" => self.list.scroll_to(ListOffset::default()),
            None => self.status = format!("no section #{anchor}"),
        }
        self.history.push(from);
    }

    fn back(&mut self) {
        let Some((path, at)) = self.history.pop() else { return };
        if path == self.path {
            self.list.scroll_to(at);
        } else if let Err(e) = self.load(&path, at) {
            self.status = format!("{}: {e}", path.display());
        }
    }

    fn follow(&mut self, link: usize, cx: &mut Context<Self>) {
        let Some(href) = self.doc.links.get(link).cloned() else { return };
        self.hover = None; // so that the outcome shows
        match doc::target(&href) {
            Target::Web(url) => {
                self.status = "opened in browser".into();
                cx.open_url(&url);
            }
            Target::Local { path, anchor } => {
                let path = if path.is_empty() { self.path.clone() } else { self.path.parent().unwrap_or(Path::new("/")).join(path) };
                if path == self.path || is_doc(&path) {
                    self.go(&path, &anchor);
                } else if let Err(e) = check_file(&path) {
                    self.status = format!("{}: {e}", path.display());
                } else {
                    cx.emit(DocEvent::Edit(path));
                }
            }
            Target::Refused => self.status = format!("link not followed: {href}"),
        }
        cx.notify();
    }

    /// Flips a checkbox. A Markdown one is written to the file, unless the file changed since it was read;
    /// returns the byte written and its offset.
    pub fn toggle(&mut self, ix: usize) -> Option<(usize, char)> {
        let check = self.doc.checks.get_mut(ix)?;
        let Some(at) = check.src else {
            check.on = !check.on;
            self.status = "HTML checkbox: not saved to the file".into();
            return None;
        };
        let mark = if check.on { ' ' } else { 'x' };
        match read(&self.path) {
            Err(e) => self.status = e,
            Ok(now) if now != self.src => {
                self.reload();
                self.status = "file had changed: reloaded, click again".into();
            }
            Ok(_) => match write_byte(&self.path, at, mark as u8) {
                Err(e) => self.status = format!("not saved: {e}"),
                Ok(()) => {
                    check.on = !check.on;
                    self.src.replace_range(at..at + 1, mark.encode_utf8(&mut [0; 4]));
                    self.status = "saved".into();
                    return Some((at, mark));
                }
            },
        }
        None
    }

    /// Line and byte column of an offset into the source.
    pub fn line_col(&self, at: usize) -> (usize, usize) {
        let head = &self.src[..at];
        (head.matches('\n').count(), at - head.rfind('\n').map_or(0, |i| i + 1))
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        self.hover = None;
        let page = self.list.viewport_bounds().size.height - px(40.);
        match ev.keystroke.key.as_str() {
            "w" if ctrl => cx.emit(DocEvent::Close),
            "q" if !ctrl => cx.emit(DocEvent::Close),
            "e" if !ctrl => cx.emit(DocEvent::Edit(self.path.clone())),
            "r" if !ctrl => self.reload(),
            "left" if m.alt => self.back(),
            "backspace" => self.back(),
            "o" if ctrl => self.back(),
            "g" if m.shift => self.list.scroll_to_end(),
            "end" => self.list.scroll_to_end(),
            "g" | "home" => self.list.scroll_to(ListOffset::default()),
            "d" if ctrl => self.list.scroll_by(page / 2.),
            "u" if ctrl => self.list.scroll_by(-page / 2.),
            "space" if m.shift => self.list.scroll_by(-page),
            "space" | "pagedown" => self.list.scroll_by(page),
            "pageup" => self.list.scroll_by(-page),
            "j" | "down" => self.list.scroll_by(px(LINE_SCROLL_PX)),
            "k" | "up" => self.list.scroll_by(px(-LINE_SCROLL_PX)),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Wrapped text whose links and checkboxes react to the mouse.
    fn rich(&self, id: (usize, usize), rich: &Rich, size_px: f32, color: u32, cx: &mut Context<Self>) -> AnyElement {
        let mut text = rich.text.clone();
        let mut runs = vec![];
        let mut ranges: Vec<Range<usize>> = vec![];
        let mut acts = vec![];
        for (range, st) in &rich.spans {
            if let Some(c) = st.check {
                text.replace_range(range.clone(), if self.doc.checks.get(c).is_some_and(|c| c.on) { BOX_ON } else { BOX_OFF });
            }
            if st.check.is_some() || st.link.is_some() {
                ranges.push(range.clone());
                acts.push(*st);
            }
            let color: Hsla = rgb(if st.check.is_some() || st.link.is_some() { ACCENT } else if st.code { CODE_FG } else { color }).into();
            runs.push(TextRun {
                len: range.len(),
                font: Font {
                    family: if st.code { FONT } else { PROSE_FONT }.into(),
                    features: Default::default(),
                    fallbacks: None,
                    weight: if st.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                    style: if st.italic { FontStyle::Italic } else { FontStyle::Normal },
                },
                color,
                background_color: None,
                underline: st.link.map(|_| UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
                strikethrough: st.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
            });
        }
        let hover_view = cx.entity().downgrade();
        let hovers: Vec<_> = ranges.iter().cloned().zip(acts.iter().map(|a| a.link)).collect();
        let styled = StyledText::new(text).with_runs(runs);
        let layout = styled.layout().clone();
        let id = id.0 * 4096 + id.1;
        // `InteractiveText` loses a click whose press and release fall into one frame, so its own handler only sets the
        // hand cursor and the wrapping `div` takes the click.
        let body = InteractiveText::new(("doc-text", id), styled)
            .on_click(ranges.clone(), |_, _, _| {})
            .on_hover(move |at, _, _, cx| {
                let link = at.and_then(|at| hovers.iter().find(|(r, _)| r.contains(&at))).and_then(|(_, l)| *l);
                let _ = hover_view.update(cx, |this, cx| {
                    let hover = link.and_then(|l| this.doc.links.get(l).cloned());
                    if hover != this.hover {
                        this.hover = hover;
                        cx.notify();
                    }
                });
            });
        div()
            .id(("doc-click", id))
            .text_size(px(size_px))
            .line_height(px((size_px * 1.5).round()))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                let ClickEvent::Mouse(ev) = ev else { return };
                let range_at = |p| layout.index_for_position(p).ok().and_then(|at| ranges.iter().position(|r| r.contains(&at)));
                let Some(i) = range_at(ev.up.position).filter(|i| range_at(ev.down.position) == Some(*i)) else { return };
                match acts[i] {
                    doc::Style { check: Some(c), .. } => cx.emit(DocEvent::Toggle(c)),
                    doc::Style { link: Some(l), .. } => this.follow(l, cx),
                    _ => {}
                }
            }))
            .child(body)
            .into_any_element()
    }

    /// Local image, decoded on first sight. Remote images are never fetched, so opening a document contacts nobody.
    fn image(&mut self, src: &str) -> Option<Img> {
        if let Some(img) = self.images.get(src) {
            return img.clone();
        }
        let img = match doc::target(src) {
            Target::Local { path, .. } => Some(self.path.parent().unwrap_or(Path::new("/")).join(path)).filter(|p| p.is_file()).and_then(|p| load_image(&p)),
            _ => None,
        };
        self.images.insert(src.into(), img.clone());
        img
    }

    fn block(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(Block { indent, quote, marker, body }) = self.doc.blocks.get(ix).cloned() else { return div().into_any_element() };
        let indent_px = indent.min(8) as f32 * INDENT_PX;
        let (in_table, last_row) = match body {
            Body::Row { last, .. } => (true, last),
            _ => (false, false),
        };
        let inner = match body {
            Body::Text { rich, level } => {
                let size_px = BASE_PX * HEAD_SCALE[level as usize];
                self.rich((ix, 0), &rich, size_px, if level > 0 { HEAD_FG } else if quote { DIM } else { FG }, cx)
            }
            Body::Pre(rich) => div().bg(rgb(PANEL_BG)).rounded_md().p_2().child(self.rich((ix, 0), &rich, BASE_PX * 0.9, FG, cx)).into_any_element(),
            Body::Rule => div().h(px(1.)).my_2().bg(rgb(LINE_FG)).into_any_element(),
            Body::Image { src, alt, link } => match self.image(&src) {
                Some(i) => {
                    let max_w = (f32::from(self.list.viewport_bounds().size.width) - 2. * PAD_PX - indent_px).max(80.);
                    let k = (max_w / i.w).min(IMG_MAX_H_PX / i.h).min(1.);
                    let pic = img(ImageSource::Render(i.data)).w(px(i.w * k)).h(px(i.h * k));
                    match link {
                        Some(l) => div().id(("doc-img", ix)).child(pic).on_click(cx.listener(move |this, _, _, cx| this.follow(l, cx))).into_any_element(),
                        None => pic.into_any_element(),
                    }
                }
                None => {
                    let text = format!("[image: {}]", if alt.is_empty() { &src } else { &alt });
                    let rich = Rich { spans: vec![(0..text.len(), doc::Style { link, italic: true, ..Default::default() })], text };
                    self.rich((ix, 0), &rich, BASE_PX, DIM, cx)
                }
            },
            Body::Row { cells, n_cols, head, .. } => {
                let mut tr = div().flex().border_t_1().border_x_1().border_color(rgb(LINE_FG)).when(last_row, |d| d.border_b_1()).when(head, |d| d.bg(rgb(PANEL_BG)));
                for c in 0..n_cols {
                    let cell = cells.get(c).filter(|c| !c.text.is_empty()).map(|cell| self.rich((ix, c), cell, BASE_PX, FG, cx));
                    tr = tr.child(div().flex_1().min_w_0().px_2().py_1().children(cell));
                }
                tr.into_any_element()
            }
        };
        let marker_px = px(BASE_PX * 1.5);
        div()
            .w_full()
            .flex()
            .px(px(PAD_PX))
            .when(!in_table, |d| d.py(px(4.)))
            .when(last_row, |d| d.pb(px(8.)))
            .when(ix == 0, |d| d.pt(px(PAD_PX)))
            .child(
                div()
                    .w(px(indent_px))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .pr_2()
                    .text_size(px(BASE_PX))
                    .line_height(marker_px)
                    .font_family(PROSE_FONT)
                    .text_color(rgb(DIM))
                    .when(quote, |d| d.border_r_2().border_color(rgb(LINE_FG)).mr_2())
                    .children(marker),
            )
            .child(div().flex_1().min_w_0().child(inner))
            .into_any_element()
    }
}

impl Render for DocView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let file = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let name = self.doc.title.as_ref().map_or(file.clone(), |t| format!("{file} \u{2013} {t}"));
        let note = self.hover.clone().unwrap_or_else(|| self.status.clone());
        let back = (!self.history.is_empty()).then(|| {
            div().id("doc-back").px_2().py_1().cursor_pointer().text_color(rgb(ACCENT)).child("\u{2190}").on_click(cx.listener(|this, _, _, cx| {
                this.back();
                cx.notify();
            }))
        });
        div()
            .id("doc")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev, _, cx| this.key(ev, cx)))
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.hover = None; // the text moved away from the mouse
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            .flex()
            .flex_col()
            .size_full()
            .border_t_3()
            .border_color(rgb(if focused { ACCENT } else { PANEL_BG }))
            .text_color(rgb(FG))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .bg(rgb(PANEL_BG))
                    .children(back)
                    .child(div().px_3().py_1().bg(rgb(0x3c3c3c)).child(name))
                    .child(div().px_3().py_1().text_color(rgb(0x9cdcfe)).child(note)),
            )
            .child(list(self.list.clone(), cx.processor(|this, ix, _, cx| this.block(ix, cx))).flex_1().min_h_0())
    }
}
