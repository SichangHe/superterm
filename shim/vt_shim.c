// Thin flat-struct wrapper over libghostty-vt so Rust FFI stays tiny.
#include <stdlib.h>
#include <string.h>
#include <ghostty/vt.h>

typedef struct {
  uint32_t cp;     // first codepoint, 0 = empty.
  uint32_t fg;     // 0xRRGGBB, already resolved (inverse applied).
  uint32_t bg;     // 0xRRGGBB, already resolved (inverse applied).
  uint32_t flags;  // GHOSTTY_STYLE_FLAG_* bits | underline style << 8.
} StCell;
#define ST_WIDE_SHIFT 28  // GhosttyCellWide in the top flag bits.

typedef struct {
  GhosttyTerminal term;
  GhosttyRenderState rs;
  GhosttyRenderStateRowIterator rows;
  GhosttyRenderStateRowCells cells;
  uint8_t reply[4096];  // Bytes the terminal wants sent back to the pty.
  size_t n_reply;
  uint32_t default_fg, default_bg;
} StVt;

static void on_write_pty(GhosttyTerminal t, void* ud, const uint8_t* d, size_t n) {
  (void)t;
  StVt* vt = ud;
  if (n > sizeof vt->reply - vt->n_reply) n = sizeof vt->reply - vt->n_reply;
  memcpy(vt->reply + vt->n_reply, d, n);
  vt->n_reply += n;
}

static uint32_t pack(GhosttyColorRgb c) { return (uint32_t)c.r << 16 | (uint32_t)c.g << 8 | c.b; }

static uint32_t resolve(GhosttyStyleColor c, const GhosttyRenderStateColors* cs, uint32_t def) {
  if (c.tag == GHOSTTY_STYLE_COLOR_RGB) return pack(c.value.rgb);
  if (c.tag == GHOSTTY_STYLE_COLOR_PALETTE) return pack(cs->palette[c.value.palette]);
  return def;
}

StVt* st_vt_new(uint16_t cols, uint16_t rows) {
  StVt* vt = calloc(1, sizeof *vt);
  if (!vt) return NULL;
  if (ghostty_terminal_new(NULL, &vt->term, cols, rows) != GHOSTTY_SUCCESS ||
      ghostty_render_state_new(NULL, &vt->rs) != GHOSTTY_SUCCESS ||
      ghostty_render_state_row_iterator_new(NULL, &vt->rows) != GHOSTTY_SUCCESS ||
      ghostty_render_state_row_cells_new(NULL, &vt->cells) != GHOSTTY_SUCCESS) {
    free(vt);  // Leaks partial handles; only reachable on OOM.
    return NULL;
  }
  ghostty_terminal_set(vt->term, GHOSTTY_TERMINAL_OPT_USERDATA, vt);
  ghostty_terminal_set(vt->term, GHOSTTY_TERMINAL_OPT_WRITE_PTY, (const void*)on_write_pty);
  return vt;
}

void st_vt_free(StVt* vt) {
  ghostty_render_state_row_cells_free(vt->cells);
  ghostty_render_state_row_iterator_free(vt->rows);
  ghostty_render_state_free(vt->rs);
  ghostty_terminal_free(vt->term);
  free(vt);
}

void st_vt_write(StVt* vt, const uint8_t* d, size_t n) { ghostty_terminal_vt_write(vt->term, d, n); }

void st_vt_resize(StVt* vt, uint16_t cols, uint16_t rows) {
  ghostty_terminal_resize(vt->term, cols, rows, 1, 1);
}

void st_vt_scroll(StVt* vt, intptr_t delta) {
  GhosttyTerminalScrollViewport sv = {.tag = GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA, .value = {.delta = delta}};
  ghostty_terminal_scroll_viewport(vt->term, sv);
}

void st_vt_scroll_bottom(StVt* vt) {
  GhosttyTerminalScrollViewport sv = {.tag = GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM};
  ghostty_terminal_scroll_viewport(vt->term, sv);
}

size_t st_vt_take_reply(StVt* vt, uint8_t* out, size_t cap) {
  size_t n = vt->n_reply < cap ? vt->n_reply : cap;
  memcpy(out, vt->reply, n);
  memmove(vt->reply, vt->reply + n, vt->n_reply - n);
  vt->n_reply -= n;
  return n;
}

// Fills `out` (cols*rows cells, row-major) and cursor (x, y, visible).
// Returns 0 on success.
int st_vt_snapshot(StVt* vt, StCell* out, size_t n_out, uint32_t* cur_x, uint32_t* cur_y, uint32_t* cur_visible, uint32_t* bg) {
  if (ghostty_render_state_update(vt->rs, vt->term) != GHOSTTY_SUCCESS) return 1;
  GhosttyRenderStateColors cs = GHOSTTY_INIT_SIZED(GhosttyRenderStateColors);
  ghostty_render_state_get(vt->rs, GHOSTTY_RENDER_STATE_DATA_COLORS, &cs);
  uint32_t dfg = pack(cs.foreground), dbg = pack(cs.background);
  *bg = dbg;
  GhosttyRenderStateCursor cur = GHOSTTY_INIT_SIZED(GhosttyRenderStateCursor);
  ghostty_render_state_get(vt->rs, GHOSTTY_RENDER_STATE_DATA_CURSOR, &cur);
  *cur_visible = cur.visible && cur.viewport_has_value;
  *cur_x = cur.viewport_x;
  *cur_y = cur.viewport_y;
  ghostty_render_state_get(vt->rs, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &vt->rows);
  size_t i = 0;
  while (ghostty_render_state_row_iterator_next(vt->rows)) {
    ghostty_render_state_row_get(vt->rows, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &vt->cells);
    while (ghostty_render_state_row_cells_next(vt->cells) && i < n_out) {
      StCell* c = &out[i++];
      uint32_t n = 0;
      ghostty_render_state_row_cells_get(vt->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN, &n);
      GhosttyStyle st = {0};
      ghostty_render_state_row_cells_get(vt->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &st);
      uint32_t fg = resolve(st.fg_color, &cs, dfg), bgc = resolve(st.bg_color, &cs, dbg);
      c->cp = 0;
      if (n > 0) {
        uint32_t cps[4];
        GhosttyCodepointBuffer buf = {.ptr = cps, .cap = 4};
        ghostty_render_state_row_cells_get(vt->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, &buf);
        c->cp = buf.len ? cps[0] : 0;
      }
      GhosttyCell raw = 0;
      GhosttyCellWide wide = GHOSTTY_CELL_WIDE_NARROW;
      ghostty_render_state_row_cells_get(vt->cells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &raw);
      ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &wide);
      c->flags = st.flags | (uint32_t)wide << ST_WIDE_SHIFT;
      c->fg = (st.flags & GHOSTTY_STYLE_FLAG_INVERSE) ? bgc : fg;
      c->bg = (st.flags & GHOSTTY_STYLE_FLAG_INVERSE) ? fg : bgc;
    }
  }
  ghostty_render_state_clean(vt->rs);
  return 0;
}
