//! Terminal widget: libghostty-vt state drawn with cairo, fed by a pty.
use crate::pty::Pty;
use crate::vt::{Vt, FLAG_BOLD, FLAG_ITALIC, FLAG_UNDERLINE_MASK};
use gtk::cairo::{Context, FontSlant, FontWeight, ImageSurface};
use gtk::gdk::{self, keys::constants as k, ModifierType};
use gtk::glib::{self, IOCondition, Propagation};
use gtk::pango;
use gtk::prelude::*;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const FONT: &str = "DejaVu Sans Mono";
const FONT_PX: f64 = 15.0;
/// Accent colour marking the focused pane (terminal bar, editor tab strip).
pub const ACCENT: u32 = 0x3794ff;
const FOCUS_BAR_PX: f64 = 3.0;
const SCROLL_ROWS: isize = 3;

pub struct Term {
    pub area: gtk::DrawingArea,
    vt: RefCell<Vt>,
    pty: Pty,
    /// Cell `(width, height, ascent)` in px.
    cell: (f64, f64, f64),
}

fn rgb(cr: &Context, c: u32) {
    cr.set_source_rgb(
        (c >> 16 & 255) as f64 / 255.,
        (c >> 8 & 255) as f64 / 255.,
        (c & 255) as f64 / 255.,
    );
}

fn set_font(cr: &Context, bold: bool, italic: bool) {
    let slant = if italic {
        FontSlant::Italic
    } else {
        FontSlant::Normal
    };
    cr.select_font_face(
        FONT,
        slant,
        if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        },
    );
    cr.set_font_size(FONT_PX);
}

fn cell_metrics() -> Option<(f64, f64, f64)> {
    let cr = Context::new(&ImageSurface::create(gtk::cairo::Format::ARgb32, 1, 1).ok()?).ok()?;
    set_font(&cr, false, false);
    let fe = cr.font_extents().ok()?;
    Some((
        cr.text_extents("M").ok()?.x_advance().ceil(),
        fe.height().ceil(),
        fe.ascent().ceil(),
    ))
}

/// Bytes a key press sends to the shell; `None` for keys with no terminal meaning.
fn key_bytes(ev: &gdk::EventKey) -> Option<Vec<u8>> {
    let key = ev.keyval();
    let st = ev.state();
    let ctrl = st.contains(ModifierType::CONTROL_MASK);
    let esc = |s: &str| Some(format!("\x1b{s}").into_bytes());
    let named = match key {
        k::Return | k::KP_Enter => Some("\r"),
        k::BackSpace => Some("\x7f"),
        k::Tab => Some("\t"),
        k::ISO_Left_Tab => return esc("[Z"),
        k::Escape => Some("\x1b"),
        k::Up => return esc("[A"),
        k::Down => return esc("[B"),
        k::Right => return esc("[C"),
        k::Left => return esc("[D"),
        k::Home => return esc("[H"),
        k::End => return esc("[F"),
        k::Page_Up => return esc("[5~"),
        k::Page_Down => return esc("[6~"),
        k::Delete => return esc("[3~"),
        k::Insert => return esc("[2~"),
        _ => None,
    };
    if let Some(s) = named {
        return Some(s.as_bytes().to_vec());
    }
    let ch = key.to_unicode().filter(|c| !c.is_control())?;
    let mut out = Vec::new();
    if st.contains(ModifierType::MOD1_MASK) {
        out.push(0x1b);
    }
    if ctrl && ch.is_ascii() {
        out.push(ch.to_ascii_uppercase() as u8 & 0x1f);
    } else {
        out.extend(ch.to_string().into_bytes());
    }
    Some(out)
}

impl Term {
    /// Spawns the shell and wires pty input, drawing, resize, keys and wheel.
    pub fn new(sock: &Path) -> Result<Rc<Term>, String> {
        let (cols, rows) = (80, 24);
        let area = gtk::DrawingArea::new();
        area.set_can_focus(true);
        area.add_events(
            gdk::EventMask::KEY_PRESS_MASK
                | gdk::EventMask::SCROLL_MASK
                | gdk::EventMask::BUTTON_PRESS_MASK,
        );
        let term = Rc::new(Term {
            area,
            vt: RefCell::new(Vt::new(cols, rows).ok_or("libghostty-vt init failed")?),
            pty: Pty::spawn(cols, rows, sock).map_err(|e| format!("pty: {e}"))?,
            cell: cell_metrics().ok_or("font metrics failed")?,
        });
        let t = term.clone();
        term.area.connect_draw(move |_, cr| {
            t.draw(cr);
            Propagation::Stop
        });
        term.area.connect_focus_in_event(|a, _| {
            a.queue_draw();
            Propagation::Proceed
        });
        term.area.connect_focus_out_event(|a, _| {
            a.queue_draw();
            Propagation::Proceed
        });
        let t = term.clone();
        term.area
            .connect_size_allocate(move |_, r| t.fit(r.width(), r.height()));
        let t = term.clone();
        term.area
            .connect_key_press_event(move |_, ev| match key_bytes(ev) {
                Some(b) => {
                    t.vt.borrow_mut().scroll_bottom();
                    t.pty.write(&b);
                    Propagation::Stop
                }
                None => Propagation::Proceed,
            });
        let t = term.clone();
        term.area.connect_scroll_event(move |_, ev| {
            let d = match ev.direction() {
                gdk::ScrollDirection::Up => -SCROLL_ROWS,
                gdk::ScrollDirection::Down => SCROLL_ROWS,
                _ => 0,
            };
            t.vt.borrow_mut().scroll(d);
            t.area.queue_draw();
            Propagation::Stop
        });
        term.area.connect_button_press_event(|a, _| {
            a.grab_focus();
            Propagation::Stop
        });
        let t = term.clone();
        glib::source::unix_fd_add_local(
            term.pty.fd,
            IOCondition::IN | IOCondition::HUP,
            move |_, _| t.on_pty_ready(),
        );
        Ok(term)
    }

    pub fn send(&self, bytes: &[u8]) {
        self.pty.write(bytes);
    }

    fn on_pty_ready(&self) -> glib::ControlFlow {
        match self.pty.read() {
            Ok(Some(bytes)) => {
                let mut vt = self.vt.borrow_mut();
                vt.write(&bytes);
                let reply = vt.take_reply();
                drop(vt);
                self.pty.write(&reply);
                self.area.queue_draw();
                glib::ControlFlow::Continue
            }
            _ => {
                gtk::main_quit();
                glib::ControlFlow::Break
            }
        }
    }

    fn fit(&self, w_px: i32, h_px: i32) {
        let cols = ((w_px as f64 / self.cell.0) as u16).max(2);
        let rows = ((h_px as f64 / self.cell.1) as u16).max(2);
        let mut vt = self.vt.borrow_mut();
        if (cols, rows) != (vt.cols, vt.rows) {
            vt.resize(cols, rows);
            self.pty.resize(cols, rows);
        }
    }

    fn draw(&self, cr: &Context) {
        let Some(snap) = self.vt.borrow_mut().snapshot() else {
            return;
        };
        let (cw, ch, _) = self.cell;
        rgb(cr, snap.bg);
        let _ = cr.paint();
        let cols = self.vt.borrow().cols as usize;
        let layout = self.area.create_pango_layout(None);
        for (i, c) in snap.cells.iter().enumerate() {
            let n_cols = c.n_cols();
            if n_cols == 0 {
                continue;
            }
            let (x, y) = ((i % cols) as f64 * cw, (i / cols) as f64 * ch);
            let w = n_cols as f64 * cw;
            let is_cursor = snap.cursor == Some(((i % cols) as u32, (i / cols) as u32));
            let (fg, bg) = if is_cursor {
                (c.bg, c.fg)
            } else {
                (c.fg, c.bg)
            };
            if bg != snap.bg || is_cursor {
                rgb(cr, bg);
                cr.rectangle(x, y, w, ch);
                let _ = cr.fill();
            }
            if let Some(g) = char::from_u32(c.cp).filter(|g| *g != ' ' && c.cp != 0) {
                let mut font = pango::FontDescription::from_string(FONT);
                font.set_absolute_size(FONT_PX * pango::SCALE as f64);
                if c.flags & FLAG_BOLD != 0 {
                    font.set_weight(pango::Weight::Bold);
                }
                if c.flags & FLAG_ITALIC != 0 {
                    font.set_style(pango::Style::Italic);
                }
                let attrs = pango::AttrList::new();
                let ch16 = |shift: u32| (fg >> shift & 255) as u16 * 257;
                attrs.insert(pango::AttrColor::new_foreground(ch16(16), ch16(8), ch16(0)));
                layout.set_font_description(Some(&font));
                layout.set_attributes(Some(&attrs));
                layout.set_text(&g.to_string());
                gtk::render_layout(&self.area.style_context(), cr, x, y, &layout);
            }
            if c.flags & FLAG_UNDERLINE_MASK != 0 {
                cr.rectangle(x, y + ch - 2.0, w, 1.0);
                let _ = cr.fill();
            }
        }
        if self.area.has_focus() {
            rgb(cr, ACCENT);
            cr.rectangle(0., 0., self.area.allocated_width() as f64, FOCUS_BAR_PX);
            let _ = cr.fill();
        }
    }
}
