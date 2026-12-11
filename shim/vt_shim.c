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
#define ST_FLAG_SELECTED (1u << 27)

typedef struct {
  GhosttyTerminal term;
  GhosttyRenderState rs;
  GhosttyRenderStateRowIterator rows;
  GhosttyRenderStateRowCells cells;
  uint8_t reply[4096];  // Bytes the terminal wants sent back to the pty.
  size_t n_reply;
  uint32_t default_fg, default_bg;
  GhosttyKeyEncoder key_enc;
  GhosttyKeyEvent key_ev;
  GhosttyMouseEncoder mouse_enc;
  GhosttyMouseEvent mouse_ev;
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

void st_vt_resize(StVt* vt, uint16_t cols, uint16_t rows);

StVt* st_vt_new(uint16_t cols, uint16_t rows) {
  StVt* vt = calloc(1, sizeof *vt);
  if (!vt) return NULL;
  if (ghostty_terminal_new(NULL, &vt->term, cols, rows) != GHOSTTY_SUCCESS ||
      ghostty_render_state_new(NULL, &vt->rs) != GHOSTTY_SUCCESS ||
      ghostty_render_state_row_iterator_new(NULL, &vt->rows) != GHOSTTY_SUCCESS ||
      ghostty_render_state_row_cells_new(NULL, &vt->cells) != GHOSTTY_SUCCESS ||
      ghostty_key_encoder_new(NULL, &vt->key_enc) != GHOSTTY_SUCCESS ||
      ghostty_key_event_new(NULL, &vt->key_ev) != GHOSTTY_SUCCESS ||
      ghostty_mouse_encoder_new(NULL, &vt->mouse_enc) != GHOSTTY_SUCCESS ||
      ghostty_mouse_event_new(NULL, &vt->mouse_ev) != GHOSTTY_SUCCESS) {
    free(vt);  // Leaks partial handles; only reachable on OOM.
    return NULL;
  }
  ghostty_terminal_set(vt->term, GHOSTTY_TERMINAL_OPT_USERDATA, vt);
  ghostty_terminal_set(vt->term, GHOSTTY_TERMINAL_OPT_WRITE_PTY, (const void*)on_write_pty);
  st_vt_resize(vt, cols, rows);
  bool track = true;
  ghostty_mouse_encoder_set(vt->mouse_enc, GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL, &track);
  return vt;
}

void st_vt_free(StVt* vt) {
  ghostty_mouse_event_free(vt->mouse_ev);
  ghostty_mouse_encoder_free(vt->mouse_enc);
  ghostty_key_event_free(vt->key_ev);
  ghostty_key_encoder_free(vt->key_enc);
  ghostty_render_state_row_cells_free(vt->cells);
  ghostty_render_state_row_iterator_free(vt->rows);
  ghostty_render_state_free(vt->rs);
  ghostty_terminal_free(vt->term);
  free(vt);
}

void st_vt_write(StVt* vt, const uint8_t* d, size_t n) { ghostty_terminal_vt_write(vt->term, d, n); }

void st_vt_resize(StVt* vt, uint16_t cols, uint16_t rows) {
  ghostty_terminal_resize(vt->term, cols, rows, 1, 1);
  // Mouse positions are passed in cell units, so a cell is 1x1.
  GhosttyMouseEncoderSize sz = GHOSTTY_INIT_SIZED(GhosttyMouseEncoderSize);
  sz.screen_width = cols;
  sz.screen_height = rows;
  sz.cell_width = sz.cell_height = 1;
  ghostty_mouse_encoder_set(vt->mouse_enc, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, &sz);
}

static bool mode_on(StVt* vt, GhosttyMode m) {
  GhosttyTerminalModeConfig c = {.mode = m};
  return ghostty_terminal_get(vt->term, GHOSTTY_TERMINAL_DATA_MODE, &c) == GHOSTTY_SUCCESS && c.value;
}

// Mode ids: 0 bracketed paste, 1 alt screen, 2 alternate scroll.
bool st_vt_mode(StVt* vt, int which) {
  return mode_on(vt, which == 0 ? GHOSTTY_MODE_BRACKETED_PASTE : which == 1 ? GHOSTTY_MODE_ALT_SCREEN_SAVE_CURSOR_CLEAR_ENTER : GHOSTTY_MODE_MOUSE_ALTERNATE_SCROLL);
}

bool st_vt_mouse_tracking(StVt* vt) {
  bool on = false;
  ghostty_terminal_get(vt->term, GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, &on);
  return on;
}

// Encodes a key press/repeat for the terminal's current modes. Returns bytes written (0 = none).
size_t st_vt_key(StVt* vt, uint32_t key, uint16_t mods, uint16_t consumed, const char* utf8, size_t n_utf8,
                 uint32_t unshifted, int repeat, uint8_t* out, size_t cap) {
  ghostty_key_encoder_set_from_terminal(vt->key_enc, vt->term);
#ifdef __APPLE__
  GhosttyOptionAsAlt oa = GHOSTTY_OPTION_AS_ALT_TRUE;
  ghostty_key_encoder_set(vt->key_enc, GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT, &oa);
#endif
  ghostty_key_event_set_action(vt->key_ev, repeat ? GHOSTTY_KEY_ACTION_REPEAT : GHOSTTY_KEY_ACTION_PRESS);
  ghostty_key_event_set_key(vt->key_ev, key);
  ghostty_key_event_set_mods(vt->key_ev, mods);
  ghostty_key_event_set_consumed_mods(vt->key_ev, consumed);
  ghostty_key_event_set_unshifted_codepoint(vt->key_ev, unshifted);
  ghostty_key_event_set_utf8(vt->key_ev, (GhosttyString){.ptr = (const uint8_t*)utf8, .len = n_utf8});
  size_t n = 0;
  return ghostty_key_encoder_encode(vt->key_enc, vt->key_ev, out, cap, &n) == GHOSTTY_SUCCESS ? n : 0;
}

// Encodes a mouse event at cell-unit position (x, y); button 0 = none. Returns bytes written.
size_t st_vt_mouse(StVt* vt, int action, int button, uint16_t mods, float x, float y, int any_pressed, uint8_t* out, size_t cap) {
  ghostty_mouse_encoder_set_from_terminal(vt->mouse_enc, vt->term);
  ghostty_mouse_encoder_set(vt->mouse_enc, GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, &(bool){any_pressed});
  ghostty_mouse_event_set_action(vt->mouse_ev, action);
  if (button) ghostty_mouse_event_set_button(vt->mouse_ev, button);
  else ghostty_mouse_event_clear_button(vt->mouse_ev);
  ghostty_mouse_event_set_mods(vt->mouse_ev, mods);
  ghostty_mouse_event_set_position(vt->mouse_ev, (GhosttyMousePosition){x, y});
  size_t n = 0;
  return ghostty_mouse_encoder_encode(vt->mouse_enc, vt->mouse_ev, out, cap, &n) == GHOSTTY_SUCCESS ? n : 0;
}

// Encodes pasted text (modified in place) as bracketed or plain; returns bytes written.
size_t st_vt_paste(StVt* vt, char* data, size_t n, uint8_t* out, size_t cap) {
  size_t w = 0;
  return ghostty_paste_encode(data, n, mode_on(vt, GHOSTTY_MODE_BRACKETED_PASTE), out, cap, &w) == GHOSTTY_SUCCESS ? w : 0;
}

static bool ref_at(StVt* vt, uint16_t x, uint16_t y, GhosttyGridRef* ref) {
  *ref = (GhosttyGridRef){0};
  GhosttyPoint p = {.tag = GHOSTTY_POINT_TAG_VIEWPORT, .value = {.coordinate = {x, y}}};
  return ghostty_terminal_grid_ref(vt->term, p, ref) == GHOSTTY_SUCCESS;
}

// Sets the selection from viewport cells: kind 0 = range (x0,y0)..(x1,y1), 1 = word at (x0,y0), 2 = line at (x0,y0).
// kind < 0 clears. Returns 1 when a selection is set.
int st_vt_select(StVt* vt, int kind, uint16_t x0, uint16_t y0, uint16_t x1, uint16_t y1) {
  if (kind < 0) return ghostty_terminal_set(vt->term, GHOSTTY_TERMINAL_OPT_SELECTION, NULL), 0;
  GhosttySelection sel = {0};
  GhosttyGridRef a, b;
  if (!ref_at(vt, x0, y0, &a) || !ref_at(vt, x1, y1, &b)) return 0;
  if (kind == 0) {
    sel.start = a;
    sel.end = b;
  } else if (kind == 1) {
    GhosttyTerminalSelectWordOptions o = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectWordOptions);
    o.ref = a;
    if (ghostty_terminal_select_word(vt->term, &o, &sel) != GHOSTTY_SUCCESS) return 0;
  } else {
    GhosttyTerminalSelectLineOptions o = GHOSTTY_INIT_SIZED(GhosttyTerminalSelectLineOptions);
    o.ref = a;
    if (ghostty_terminal_select_line(vt->term, &o, &sel) != GHOSTTY_SUCCESS) return 0;
  }
  return ghostty_terminal_set(vt->term, GHOSTTY_TERMINAL_OPT_SELECTION, &sel) == GHOSTTY_SUCCESS;
}

// Copies the selected text (unwrapped, trimmed) into out; returns its length (0 = no selection), truncated to cap.
size_t st_vt_selection_text(StVt* vt, uint8_t* out, size_t cap) {
  GhosttySelection sel;
  if (ghostty_terminal_get(vt->term, GHOSTTY_TERMINAL_DATA_SELECTION, &sel) != GHOSTTY_SUCCESS) return 0;
  GhosttyFormatter f;
  if (ghostty_formatter_terminal_new(NULL, &f, vt->term) != GHOSTTY_SUCCESS) return 0;
  bool yes = true;
  ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_UNWRAP, &yes);
  ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_TRIM, &yes);
  ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_SELECTION, &sel);
  uint8_t* buf = NULL;
  size_t n = 0;
  if (ghostty_formatter_format_alloc(f, NULL, &buf, &n) != GHOSTTY_SUCCESS) n = 0;
  if (n > cap) n = cap;
  if (n) memcpy(out, buf, n);
  ghostty_free(NULL, buf, n);
  ghostty_formatter_free(f);
  return n;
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
    GhosttyRenderStateRowSelection rsel = GHOSTTY_INIT_SIZED(GhosttyRenderStateRowSelection);
    bool has_sel = ghostty_render_state_row_get(vt->rows, GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &rsel) == GHOSTTY_SUCCESS;
    uint32_t col = 0;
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
      if (has_sel && col >= rsel.start_x && col <= rsel.end_x) c->flags |= ST_FLAG_SELECTED;
      col++;
      c->fg = (st.flags & GHOSTTY_STYLE_FLAG_INVERSE) ? bgc : fg;
      c->bg = (st.flags & GHOSTTY_STYLE_FLAG_INVERSE) ? fg : bgc;
    }
  }
  ghostty_render_state_clean(vt->rs);
  return 0;
}
