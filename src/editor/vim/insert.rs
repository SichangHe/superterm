//! Insert mode, with the maintainer's `jk` and math mappings.
use super::*;

impl Tab {
    pub(super) fn enter_insert(&mut self) {
        self.vim.mode = Mode::Insert;
        self.anchor = None;
        self.want = None;
    }

    fn leave_insert(&mut self) {
        if self.cursor.col > 0 {
            self.cursor = self.back(self.cursor).unwrap_or(self.cursor);
        }
        self.to_normal();
    }

    pub(super) fn insert_key(&mut self, tok: &str, clip: &mut dyn Clip) -> Act {
        let now = Instant::now();
        self.vim.recent.retain(|(_, t)| now.duration_since(*t) < Duration::from_millis(300));
        let prev: Vec<String> = self.vim.recent.iter().map(|(k, _)| k.clone()).collect();
        self.vim.recent.push((tok.to_string(), now));
        let c = self.cursor;
        match tok {
            "<Esc>" | "<C-c>" | "<C-[>" => {
                self.vim.recent.clear();
                self.leave_insert();
            }
            // jk / kj leave insert mode (maintainer's mapping)
            "k" | "j" if prev.last().is_some_and(|p| p != tok && (p == "j" || p == "k")) && self.buf.lines[c.line].text[..c.col].ends_with(['j', 'k']) => {
                self.vim.recent.clear();
                let a = Pos { line: c.line, col: c.col - 1 };
                if self.undo.last().is_some_and(|e| e.group == self.group && e.inserted.len() == 1 && e.removed.is_empty() && e.at == a) {
                    self.undo_redo(true);
                    self.redo.clear();
                } else {
                    self.edit(a, c, "");
                }
                self.leave_insert();
            }
            // <Space><Space>m -> $$<Left>; then another m -> display math block (maintainer's mappings)
            "m" if prev.len() >= 2 && prev[prev.len() - 2..].iter().all(|k| k == " ") && self.buf.lines[c.line].text[..c.col].ends_with("  ") => {
                self.edit(Pos { line: c.line, col: c.col - 2 }, c, "$$");
                self.cursor.col -= 1;
                self.vim.recent.clear();
                self.vim.recent.push(("<math>".into(), now));
            }
            "m" if prev.last().is_some_and(|p| p == "<math>") && self.buf.lines[c.line].text[..c.col].ends_with('$') && self.buf.lines[c.line].text[c.col..].starts_with('$') => {
                let a = Pos { line: c.line, col: c.col - 1 };
                let b = Pos { line: c.line, col: c.col + 1 };
                self.edit(a, b, "$$\n$$");
                self.cursor = Pos { line: a.line + 1, col: 0 };
                self.edit(self.cursor, self.cursor, "\n");
                self.cursor = Pos { line: a.line + 1, col: 0 };
                self.vim.recent.clear();
            }
            "<CR>" => {
                let ind = self.indent_of(c.line);
                let ind = if self.buf.lines[c.line].text[..c.col].trim().is_empty() { self.buf.lines[c.line].text[..c.col].to_string() } else { ind };
                self.insert_at_cursor(&format!("\n{ind}"));
            }
            "<BS>" | "<C-h>" => {
                if let Some(p) = self.back(c) {
                    self.edit(p, c, "");
                }
            }
            "<Del>" => {
                if let Some(p) = self.fwd(c) {
                    self.edit(c, p, "");
                }
            }
            "<C-w>" => {
                let p = self.prev(c, true);
                if p != c {
                    self.edit(p, c, "");
                }
            }
            "<C-u>" => {
                let a = Pos { line: c.line, col: 0 };
                if a != c {
                    self.edit(a, c, "");
                }
            }
            "<Tab>" => {
                let col = self.buf.lines[c.line].text[..c.col].chars().count();
                self.insert_at_cursor(&" ".repeat(TAB_WIDTH - col % TAB_WIDTH));
            }
            "<Left>" | "<Right>" | "<Up>" | "<Down>" | "<Home>" | "<End>" => {
                self.group += 1;
                let to = match tok {
                    "<Left>" => self.back(c).filter(|p| p.line == c.line),
                    "<Right>" => self.fwd(c).filter(|p| p.line == c.line),
                    "<Home>" => Some(Pos { line: c.line, col: 0 }),
                    "<End>" => Some(Pos { line: c.line, col: self.ll(c.line) }),
                    _ => {
                        let want = self.buf.lines[c.line].text[..c.col].chars().count();
                        let l = if tok == "<Up>" { c.line.checked_sub(1) } else { Some(c.line + 1).filter(|l| *l < self.nlines()) };
                        l.map(|l| Pos { line: l, col: self.buf.lines[l].text.char_indices().nth(want).map_or(self.ll(l), |(i, _)| i) })
                    }
                };
                if let Some(to) = to {
                    self.cursor = to;
                }
            }
            "<C-r>" | "<C-o>" | "<C-n>" | "<C-p>" => {}
            _ => {
                let _ = clip;
                if !tok.starts_with('<') || tok == "<" {
                    self.insert_at_cursor(tok);
                }
            }
        }
        Act::None
    }

    fn insert_at_cursor(&mut self, text: &str) {
        let c = self.cursor;
        self.edit(c, c, text);
    }
}
