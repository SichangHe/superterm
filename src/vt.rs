//! Safe wrapper over the C shim around libghostty-vt.
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Cell {
    /// First codepoint; 0 is empty.
    pub cp: u32,
    pub fg: u32,
    pub bg: u32,
    /// `GHOSTTY_STYLE_FLAG_*` bits.
    pub flags: u32,
}

pub const FLAG_BOLD: u32 = 1;
pub const FLAG_ITALIC: u32 = 2;
pub const FLAG_UNDERLINE_MASK: u32 = 0x700;
pub const FLAG_SELECTED: u32 = 1 << 27;
const WIDE_SHIFT: u32 = 28;

impl Cell {
    /// Columns drawn by this cell: 2 for a wide head, 0 for its spacer tail, else 1.
    pub fn n_cols(&self) -> u8 {
        match self.flags >> WIDE_SHIFT {
            1 => 2,
            2 => 0,
            _ => 1,
        }
    }
}

extern "C" {
    fn st_vt_new(cols: u16, rows: u16) -> *mut c_void;
    fn st_vt_free(vt: *mut c_void);
    fn st_vt_write(vt: *mut c_void, d: *const u8, n: usize);
    fn st_vt_resize(vt: *mut c_void, cols: u16, rows: u16);
    fn st_vt_scroll(vt: *mut c_void, delta: isize);
    fn st_vt_scroll_bottom(vt: *mut c_void);
    fn st_vt_take_reply(vt: *mut c_void, out: *mut u8, cap: usize) -> usize;
    fn st_vt_mode(vt: *mut c_void, which: i32) -> bool;
    fn st_vt_mouse_tracking(vt: *mut c_void) -> bool;
    fn st_vt_key(
        vt: *mut c_void,
        key: u32,
        mods: u16,
        consumed: u16,
        utf8: *const u8,
        n_utf8: usize,
        unshifted: u32,
        repeat: i32,
        out: *mut u8,
        cap: usize,
    ) -> usize;
    fn st_vt_mouse(
        vt: *mut c_void,
        action: i32,
        button: i32,
        mods: u16,
        x: f32,
        y: f32,
        any_pressed: i32,
        out: *mut u8,
        cap: usize,
    ) -> usize;
    fn st_vt_paste(vt: *mut c_void, data: *mut u8, n: usize, out: *mut u8, cap: usize) -> usize;
    fn st_vt_select(vt: *mut c_void, kind: i32, x0: u16, y0: u16, x1: u16, y1: u16) -> i32;
    fn st_vt_selection_text(vt: *mut c_void, out: *mut u8, cap: usize) -> usize;
    fn st_vt_snapshot(
        vt: *mut c_void,
        out: *mut Cell,
        n_out: usize,
        x: *mut u32,
        y: *mut u32,
        visible: *mut u32,
        bg: *mut u32,
    ) -> i32;
}

/// Terminal modes the UI branches on.
#[derive(Clone, Copy)]
pub enum Mode {
    AltScreen = 1,
    AlternateScroll = 2,
}

#[derive(Clone, Copy)]
pub enum MouseAction {
    Press = 0,
    Release = 1,
    Motion = 2,
}

/// What a selection is made of; coordinates are viewport cells.
#[derive(Clone, Copy)]
pub enum Select {
    Clear = -1,
    /// Cells between the two points.
    Range = 0,
    /// The word at the first point.
    Word = 1,
    /// The line at the first point.
    Line = 2,
}

/// A key press for the encoder: `key` is a `GHOSTTY_KEY_*` value, mods are `GHOSTTY_MODS_*` bits.
pub struct KeyPress<'a> {
    pub key: u32,
    pub mods: u16,
    pub consumed: u16,
    pub text: &'a str,
    pub unshifted: char,
    pub repeat: bool,
}

pub struct Snapshot {
    pub cells: Vec<Cell>,
    /// Cursor `(col, row)` when visible in the viewport.
    pub cursor: Option<(u32, u32)>,
    pub bg: u32,
}

pub struct Vt {
    raw: *mut c_void,
    pub cols: u16,
    pub rows: u16,
}

impl Vt {
    pub fn new(cols: u16, rows: u16) -> Option<Vt> {
        // SAFETY: plain constructor; null is handled.
        let raw = unsafe { st_vt_new(cols, rows) };
        (!raw.is_null()).then_some(Vt { raw, cols, rows })
    }

    pub fn write(&mut self, bytes: &[u8]) {
        // SAFETY: `raw` is live and the slice is valid for `len` bytes.
        unsafe { st_vt_write(self.raw, bytes.as_ptr(), bytes.len()) }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
        // SAFETY: `raw` is live.
        unsafe { st_vt_resize(self.raw, cols, rows) }
    }

    /// Scrolls the viewport; negative is up.
    pub fn scroll(&mut self, delta: isize) {
        // SAFETY: `raw` is live.
        unsafe { st_vt_scroll(self.raw, delta) }
    }

    pub fn scroll_bottom(&mut self) {
        // SAFETY: `raw` is live.
        unsafe { st_vt_scroll_bottom(self.raw) }
    }

    /// Bytes the terminal wants written back to the pty (query replies).
    pub fn take_reply(&mut self) -> Vec<u8> {
        let mut buf = [0u8; 4096];
        // SAFETY: `raw` is live and `buf` has the stated capacity.
        let n = unsafe { st_vt_take_reply(self.raw, buf.as_mut_ptr(), buf.len()) };
        buf[..n].to_vec()
    }

    pub fn mode(&self, m: Mode) -> bool {
        // SAFETY: `raw` is live.
        unsafe { st_vt_mode(self.raw, m as i32) }
    }

    /// Whether the app asked for mouse reports.
    pub fn mouse_tracking(&self) -> bool {
        // SAFETY: `raw` is live.
        unsafe { st_vt_mouse_tracking(self.raw) }
    }

    /// Bytes for a key press under the terminal's current modes (cursor keys, kitty protocol, ...).
    pub fn encode_key(&mut self, k: &KeyPress) -> Vec<u8> {
        let mut buf = [0u8; 64];
        // SAFETY: `raw` is live; `text` and `buf` are valid for the stated lengths.
        let n = unsafe {
            st_vt_key(self.raw, k.key, k.mods, k.consumed, k.text.as_ptr(), k.text.len(), k.unshifted as u32, k.repeat as i32, buf.as_mut_ptr(), buf.len())
        };
        buf[..n].to_vec()
    }

    /// Bytes for a mouse event at `(x, y)` in cell units (`button` 0 = none, 1 left, 2 right, 3 middle, 4/5 wheel).
    pub fn encode_mouse(&mut self, action: MouseAction, button: i32, mods: u16, (x, y): (f32, f32), any_pressed: bool) -> Vec<u8> {
        let mut buf = [0u8; 64];
        // SAFETY: `raw` is live and `buf` has the stated capacity.
        let n = unsafe { st_vt_mouse(self.raw, action as i32, button, mods, x, y, any_pressed as i32, buf.as_mut_ptr(), buf.len()) };
        buf[..n].to_vec()
    }

    /// Pasted text as the app expects it: bracketed when asked, control bytes neutralised.
    pub fn encode_paste(&mut self, text: &str) -> Vec<u8> {
        let mut data = text.as_bytes().to_vec();
        let mut out = vec![0u8; data.len() + 32];
        // SAFETY: `data` and `out` are valid for the stated lengths.
        let n = unsafe { st_vt_paste(self.raw, data.as_mut_ptr(), data.len(), out.as_mut_ptr(), out.len()) };
        out.truncate(n);
        out
    }

    /// Sets the selection (`b` is unused except for `Range`); returns whether one is set.
    pub fn select(&mut self, kind: Select, a: (u16, u16), b: (u16, u16)) -> bool {
        // SAFETY: `raw` is live.
        unsafe { st_vt_select(self.raw, kind as i32, a.0, a.1, b.0, b.1) != 0 }
    }

    pub fn selection_text(&mut self) -> Option<String> {
        let mut buf = vec![0u8; 1 << 20];
        // SAFETY: `raw` is live and `buf` has the stated capacity.
        let n = unsafe { st_vt_selection_text(self.raw, buf.as_mut_ptr(), buf.len()) };
        (n > 0).then(|| String::from_utf8_lossy(&buf[..n]).into_owned())
    }

    pub fn snapshot(&mut self) -> Option<Snapshot> {
        let mut cells = vec![Cell::default(); self.cols as usize * self.rows as usize];
        let (mut x, mut y, mut vis, mut bg) = (0, 0, 0, 0);
        // SAFETY: `cells` holds `len` writable cells; out-params are valid.
        let rc = unsafe {
            st_vt_snapshot(
                self.raw,
                cells.as_mut_ptr(),
                cells.len(),
                &mut x,
                &mut y,
                &mut vis,
                &mut bg,
            )
        };
        (rc == 0).then_some(Snapshot {
            cells,
            cursor: (vis != 0).then_some((x, y)),
            bg,
        })
    }
}

impl Drop for Vt {
    fn drop(&mut self) {
        // SAFETY: `raw` is live and never used after drop.
        unsafe { st_vt_free(self.raw) }
    }
}
