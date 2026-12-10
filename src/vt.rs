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
