//! Modal (Vim/Neovim-style) editing for the editor pane, following the maintainer's LazyVim setup:
//! normal/insert/visual(char, line) modes, counts, operators + motions + text objects, registers via the
//! system clipboard (`clipboard=unnamed`), `.` repeat, `u`/`Ctrl+R` by change group, `/` search, `:` commands,
//! `jk`/`kj` to leave insert, relative line numbers, 3-line scrolloff. Child of `editor`, so it works on `Tab` internals.
//! Input is a stream of key tokens (`"x"`, `"<Esc>"`, `"<C-r>"`, ...); clipboard access goes through `Clip` (testable).
use super::*;
use std::time::{Duration, Instant};

pub trait Clip {
    fn read(&mut self) -> Option<String>;
    fn write(&mut self, s: String);
}

impl Clip for App {
    fn read(&mut self) -> Option<String> {
        self.read_from_clipboard().and_then(|c| c.text())
    }
    fn write(&mut self, s: String) {
        self.write_to_clipboard(ClipboardItem::new_string(s));
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    /// `:`, `/` or `?` command line.
    Cmd(char),
}

/// What the editor (not the tab) must do after a key.
#[derive(Debug, PartialEq)]
pub enum Act {
    None,
    Quit(bool),
    NextTab(isize),
    Reload,
    SetModal(bool),
}

pub struct Vim {
    pub on: bool,
    pub mode: Mode,
    pending: Vec<String>,
    reg: String,
    reg_line: bool,
    /// What we last put on the system clipboard (to know whether it is still our linewise register).
    reg_clip: String,
    cmdline: String,
    last_find: Option<(char, char)>,
    last_search: Option<(String, bool, bool)>,
    cur: Vec<String>,
    last_change: Vec<String>,
    rec: bool,
    pub changed: bool,
    replaying: bool,
    recent: Vec<(String, Instant)>,
    pub msg: String,
    pub page: usize,
    /// First/last fully visible lines, refreshed by the editor before each key.
    pub top: usize,
    pub bottom: usize,
}

impl Vim {
    pub fn new(on: bool) -> Vim {
        Vim { on, mode: Mode::Normal, pending: vec![], reg: String::new(), reg_line: false, reg_clip: String::new(), cmdline: String::new(), last_find: None, last_search: None, cur: vec![], last_change: vec![], rec: false, changed: false, replaying: false, recent: vec![], msg: String::new(), page: 20, top: 0, bottom: 20 }
    }

    pub fn label(&self) -> String {
        match self.mode {
            Mode::Cmd(c) => format!("{c}{}\u{258f}", self.cmdline),
            _ if !self.msg.is_empty() => self.msg.clone(),
            Mode::Normal => format!("NORMAL {}", self.pending.join("")),
            Mode::Insert => "-- INSERT --".into(),
            Mode::Visual => "-- VISUAL --".into(),
            Mode::VisualLine => "-- VISUAL LINE --".into(),
        }
    }

    pub fn is_visual(&self) -> bool {
        matches!(self.mode, Mode::Visual | Mode::VisualLine)
    }
}

enum Res {
    More,
    Bad,
    Done(Act),
}

struct Mo {
    to: Pos,
    incl: bool,
    line: bool,
    keep_want: bool,
}

enum M {
    More,
    Bad,
    Ok(Mo),
}

/// Operator target: `b` exclusive for charwise, lines `a.line..=b.line` when `line`.
struct Range {
    a: Pos,
    b: Pos,
    line: bool,
}

fn cls(c: char, big: bool) -> u8 {
    if c == '\n' || c == ' ' || c == '\t' {
        1
    } else if big || is_word(c) {
        2
    } else {
        3
    }
}

fn comment_of(path: &str) -> (&'static str, &'static str) {
    match path.rsplit_once('.').map(|x| x.1).unwrap_or("") {
        "rs" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "java" | "go" | "swift" | "kt" | "zig" | "css" => ("//", ""),
        "lua" | "sql" | "hs" => ("--", ""),
        "vim" => ("\"", ""),
        "tex" => ("%", ""),
        "md" | "markdown" | "html" | "xml" => ("<!--", "-->"),
        _ => ("#", ""),
    }
}

impl Tab {
    pub fn vim_selection(&self) -> Option<(Pos, Pos)> {
        if !self.vim.is_visual() {
            return None;
        }
        let r = self.visual_range();
        Some(if r.line { (Pos { line: r.a.line, col: 0 }, r.b) } else { (r.a, r.b) })
    }

    fn visual_range(&self) -> Range {
        let anc = self.anchor.unwrap_or(self.cursor);
        let (lo, hi) = (anc.min(self.cursor), anc.max(self.cursor));
        if self.vim.mode == Mode::VisualLine {
            return Range { a: Pos { line: lo.line, col: 0 }, b: Pos { line: hi.line, col: self.ll(hi.line) }, line: true };
        }
        let t = &self.buf.lines[hi.line].text;
        let b = match t[hi.col..].chars().next() {
            Some(c) => Pos { line: hi.line, col: hi.col + c.len_utf8() },
            None if hi.line + 1 < self.buf.lines.len() => Pos { line: hi.line + 1, col: 0 },
            None => hi,
        };
        Range { a: lo, b, line: false }
    }

    // ---- small helpers ----

    fn ll(&self, l: usize) -> usize {
        self.buf.lines[l].text.len()
    }

    fn nlines(&self) -> usize {
        self.buf.lines.len()
    }

    fn first_nb(&self, l: usize) -> Pos {
        let t = &self.buf.lines[l].text;
        Pos { line: l, col: t.len() - t.trim_start().len() }
    }

    fn last_col(&self, l: usize) -> usize {
        self.buf.lines[l].text.char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn clamp_normal(&mut self) {
        let c = self.cursor;
        let m = self.vim.mode;
        if m == Mode::Insert || matches!(m, Mode::Cmd(_)) {
            return;
        }
        if c.col >= self.ll(c.line) {
            self.cursor.col = self.last_col(c.line);
        }
    }

    fn indent_of(&self, l: usize) -> String {
        self.buf.lines[l].text.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    fn ch_at(&self, p: Pos) -> Option<char> {
        match self.buf.lines[p.line].text[p.col..].chars().next() {
            Some(c) => Some(c),
            None if p.line + 1 < self.nlines() => Some('\n'),
            None => None,
        }
    }

    fn fwd(&self, p: Pos) -> Option<Pos> {
        let t = &self.buf.lines[p.line].text;
        match t[p.col..].chars().next() {
            Some(c) => Some(Pos { line: p.line, col: p.col + c.len_utf8() }),
            None if p.line + 1 < self.nlines() => Some(Pos { line: p.line + 1, col: 0 }),
            None => None,
        }
    }

    fn back(&self, p: Pos) -> Option<Pos> {
        match self.buf.lines[p.line].text[..p.col].chars().next_back() {
            Some(c) => Some(Pos { line: p.line, col: p.col - c.len_utf8() }),
            None if p.line > 0 => Some(Pos { line: p.line - 1, col: self.ll(p.line - 1) }),
            None => None,
        }
    }

    fn cls_at(&self, p: Pos, big: bool) -> u8 {
        self.ch_at(p).map_or(1, |c| cls(c, big))
    }

    fn empty_line(&self, p: Pos) -> bool {
        self.ll(p.line) == 0
    }

    fn w_fwd(&self, mut p: Pos, big: bool) -> Pos {
        let start = p;
        let c0 = self.cls_at(p, big);
        if c0 > 1 {
            while self.cls_at(p, big) == c0 {
                match self.fwd(p) {
                    Some(n) => p = n,
                    None => return p,
                }
            }
        }
        loop {
            if self.cls_at(p, big) != 1 || (p != start && self.empty_line(p)) {
                return p;
            }
            match self.fwd(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
    }

    fn e_fwd(&self, mut p: Pos, big: bool) -> Pos {
        if let Some(n) = self.fwd(p) {
            p = n;
        }
        while self.cls_at(p, big) == 1 {
            match self.fwd(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = self.cls_at(p, big);
        while let Some(n) = self.fwd(p).filter(|n| self.cls_at(*n, big) == c) {
            p = n;
        }
        p
    }

    fn b_back(&self, mut p: Pos, big: bool) -> Pos {
        if let Some(n) = self.back(p) {
            p = n;
        }
        while self.cls_at(p, big) == 1 {
            if self.empty_line(p) {
                return p;
            }
            match self.back(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = self.cls_at(p, big);
        while let Some(n) = self.back(p).filter(|n| self.cls_at(*n, big) == c) {
            p = n;
        }
        p
    }

    fn ge_back(&self, mut p: Pos, big: bool) -> Pos {
        let c0 = self.cls_at(p, big);
        if c0 > 1 {
            while self.cls_at(p, big) == c0 {
                match self.back(p) {
                    Some(n) => p = n,
                    None => return p,
                }
            }
        }
        while self.cls_at(p, big) == 1 && !self.empty_line(p) {
            match self.back(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        p
    }

    fn paragraph(&self, line: usize, down: bool) -> Pos {
        let n = self.nlines();
        let mut l = line;
        let blank = |l: usize| self.ll(l) == 0;
        if down {
            while l + 1 < n && blank(l) {
                l += 1;
            }
            while l + 1 < n && !blank(l) {
                l += 1;
            }
            if blank(l) { Pos { line: l, col: 0 } } else { self.buf.end() }
        } else {
            while l > 0 && blank(l) {
                l -= 1;
            }
            while l > 0 && !blank(l) {
                l -= 1;
            }
            Pos { line: l, col: 0 }
        }
    }

    fn matching(&self, p: Pos) -> Option<Pos> {
        let t = &self.buf.lines[p.line].text;
        let (i, c) = t[p.col..].char_indices().find(|(_, c)| "()[]{}".contains(*c)).map(|(i, c)| (p.col + i, c))?;
        let (open, close, fwd) = match c {
            '(' => ('(', ')', true),
            '[' => ('[', ']', true),
            '{' => ('{', '}', true),
            ')' => ('(', ')', false),
            ']' => ('[', ']', false),
            _ => ('{', '}', false),
        };
        let mut q = Pos { line: p.line, col: i };
        let mut depth = 0i32;
        loop {
            match self.ch_at(q) {
                Some(x) if x == open => depth += if fwd { 1 } else { -1 },
                Some(x) if x == close => depth += if fwd { -1 } else { 1 },
                _ => {}
            }
            if depth == 0 {
                return Some(q);
            }
            q = if fwd { self.fwd(q)? } else { self.back(q)? };
        }
    }

    fn find_char(&self, kind: char, ch: char, count: usize) -> Option<Pos> {
        let t = &self.buf.lines[self.cursor.line].text;
        let c = self.cursor.col;
        let fwd = kind == 'f' || kind == 't';
        let mut col = c;
        for k in 0..count {
            let found = if fwd {
                let from = col + t[col..].chars().next().map_or(0, |x| x.len_utf8());
                // `t` repeated (`;`) must not stay stuck before the same char
                let from = if kind == 't' && k == 0 && count == 1 && t[from..].starts_with(ch) { from + ch.len_utf8() } else { from };
                t.get(from..)?.char_indices().find(|(_, x)| *x == ch).map(|(i, _)| from + i)
            } else {
                t[..col].char_indices().rev().find(|(_, x)| *x == ch).map(|(i, _)| i)
            };
            col = found?;
        }
        let col = match kind {
            't' => col - t[..col].chars().next_back().map_or(0, |x| x.len_utf8()),
            'T' => col + ch.len_utf8(),
            _ => col,
        };
        Some(Pos { line: c_line(self), col })
    }

    fn find_pat(&self, pat: &str, from: Pos, fwd: bool, whole: bool) -> Option<Pos> {
        let ci = !pat.chars().any(|c| c.is_uppercase());
        let pat = if ci { pat.to_ascii_lowercase() } else { pat.to_string() };
        let n = self.nlines();
        let hit = |l: usize, lo: usize, hi: usize, last: bool| -> Option<usize> {
            let t = &self.buf.lines[l].text;
            let h = if ci { t.to_ascii_lowercase() } else { t.clone() };
            let ok = |i: usize| {
                !whole || (!h[..i].chars().next_back().is_some_and(is_word) && !h[i + pat.len()..].chars().next().is_some_and(is_word))
            };
            let hi = hi.min(h.len());
            let mut found = None;
            let mut s = lo;
            while s <= hi {
                let Some(i) = h.get(s..).and_then(|x| x.find(&pat)) else { break };
                let i = s + i;
                if i > hi {
                    break;
                }
                if ok(i) {
                    found = Some(i);
                    if !last {
                        return found;
                    }
                }
                s = i + 1;
                while !h.is_char_boundary(s) {
                    s += 1;
                }
            }
            found
        };
        if fwd {
            let start = from.col + self.buf.lines[from.line].text[from.col..].chars().next().map_or(1, |c| c.len_utf8());
            for k in 0..=n {
                let l = (from.line + k) % n;
                let (lo, hi) = if k == 0 { (start, usize::MAX) } else if k == n { (0, from.col) } else { (0, usize::MAX) };
                if let Some(c) = hit(l, lo, hi, false) {
                    return Some(Pos { line: l, col: c });
                }
            }
        } else {
            for k in 0..=n {
                let l = (from.line + n - k % n) % n;
                let (hi, ok) = if k == 0 { (from.col.checked_sub(1), true) } else { (Some(usize::MAX), true) };
                let _ = ok;
                if let Some(hi) = hi {
                    if let Some(c) = hit(l, 0, hi, true) {
                        if k == n && c <= from.col {
                            continue;
                        }
                        return Some(Pos { line: l, col: c });
                    }
                }
            }
        }
        None
    }

    fn word_under(&self) -> Option<String> {
        let t = &self.buf.lines[self.cursor.line].text;
        let c = t[self.cursor.col..].char_indices().find(|(_, c)| is_word(*c)).map(|(i, _)| self.cursor.col + i)?;
        let mut a = c;
        while let Some(x) = t[..a].chars().next_back().filter(|x| is_word(*x)) {
            a -= x.len_utf8();
        }
        let mut b = c;
        while let Some(x) = t[b..].chars().next().filter(|x| is_word(*x)) {
            b += x.len_utf8();
        }
        Some(t[a..b].to_string())
    }

    // ---- registers ----

    fn yank(&mut self, text: String, line: bool, black: bool, clip: &mut dyn Clip) {
        if black {
            return;
        }
        let clipped = if line { format!("{text}\n") } else { text.clone() };
        self.vim.reg = text;
        self.vim.reg_line = line;
        self.vim.reg_clip = clipped.clone();
        clip.write(clipped);
    }

    /// Register contents `(text, linewise)`: the system clipboard, using our own linewise flag when it is still ours.
    fn reg_get(&self, clip: &mut dyn Clip) -> Option<(String, bool)> {
        let s = clip.read().or_else(|| (!self.vim.reg.is_empty()).then(|| self.vim.reg_clip.clone()))?;
        let s = s.replace("\r\n", "\n");
        if s == self.vim.reg_clip {
            return Some((self.vim.reg.clone(), self.vim.reg_line));
        }
        Some(match s.strip_suffix('\n') {
            Some(x) => (x.to_string(), true),
            None => (s, false),
        })
    }

    // ---- token entry ----

    pub fn vim_key(&mut self, tok: &str, clip: &mut dyn Clip) -> Act {
        self.vim.msg.clear();
        let replay = self.vim.replaying;
        if !replay {
            if self.vim.mode == Mode::Normal && self.vim.pending.is_empty() {
                self.vim.cur.clear();
                self.vim.rec = true;
                self.vim.changed = false;
            }
            if self.vim.rec {
                self.vim.cur.push(tok.to_string());
            }
        }
        if self.vim.pending.is_empty() && !matches!(self.vim.mode, Mode::Insert | Mode::Cmd(_)) {
            self.group += 1;
        }
        let act = match self.vim.mode {
            Mode::Insert => self.insert_key(tok, clip),
            Mode::Cmd(k) => self.cmd_key(tok, k, clip),
            _ => self.normal_key(tok, clip),
        };
        if !replay && self.vim.rec {
            match self.vim.mode {
                Mode::Normal if self.vim.pending.is_empty() => {
                    self.vim.rec = false;
                    if self.vim.changed {
                        self.vim.last_change = self.vim.cur.clone();
                    }
                }
                Mode::Visual | Mode::VisualLine | Mode::Cmd(_) => self.vim.rec = false,
                _ => {}
            }
        }
        act
    }

    fn to_normal(&mut self) {
        self.vim.mode = Mode::Normal;
        self.anchor = None;
        self.vim.pending.clear();
        self.clamp_normal();
    }

    fn insert_key(&mut self, tok: &str, clip: &mut dyn Clip) -> Act {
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

    fn leave_insert(&mut self) {
        if self.cursor.col > 0 {
            self.cursor = self.back(self.cursor).unwrap_or(self.cursor);
        }
        self.to_normal();
    }

    fn insert_at_cursor(&mut self, text: &str) {
        let c = self.cursor;
        self.edit(c, c, text);
    }

    fn cmd_key(&mut self, tok: &str, kind: char, clip: &mut dyn Clip) -> Act {
        match tok {
            "<Esc>" | "<C-c>" => {
                self.vim.cmdline.clear();
                self.to_normal();
            }
            "<BS>" | "<C-h>" => {
                if self.vim.cmdline.pop().is_none() {
                    self.to_normal();
                }
            }
            "<C-u>" => self.vim.cmdline.clear(),
            "<CR>" => {
                let line = std::mem::take(&mut self.vim.cmdline);
                let was_visual = self.anchor.is_some();
                let sel = was_visual.then(|| self.visual_range());
                self.to_normal();
                if kind == ':' {
                    return self.ex(&line, sel.map(|r| (r.a.line, r.b.line)));
                }
                if !line.is_empty() {
                    self.vim.last_search = Some((line, kind == '/', false));
                }
                self.search_next(false, 1);
            }
            t if !t.starts_with('<') => self.vim.cmdline.push_str(t),
            _ => {}
        }
        let _ = clip;
        Act::None
    }

    fn search_next(&mut self, reverse: bool, count: usize) -> bool {
        let Some((pat, fwd, whole)) = self.vim.last_search.clone() else {
            self.vim.msg = "E35: No previous regular expression".into();
            return false;
        };
        let mut p = self.cursor;
        for _ in 0..count {
            match self.find_pat(&pat, p, fwd != reverse, whole) {
                Some(n) => p = n,
                None => {
                    self.vim.msg = format!("E486: Pattern not found: {pat}");
                    return false;
                }
            }
        }
        self.cursor = p;
        true
    }

    // ---- ex commands ----

    fn ex(&mut self, line: &str, vis: Option<(usize, usize)>) -> Act {
        let line = line.trim_start_matches([' ', ':']);
        let last = self.nlines() - 1;
        let cur = self.cursor.line;
        let mut s = line;
        let parse_addr = |s: &mut &str| -> Option<usize> {
            let t = *s;
            if let Some(r) = t.strip_prefix('.') {
                *s = r;
                return Some(cur);
            }
            if let Some(r) = t.strip_prefix('$') {
                *s = r;
                return Some(last);
            }
            let d: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
            if d.is_empty() {
                return None;
            }
            *s = &t[d.len()..];
            Some(d.parse::<usize>().unwrap_or(1).saturating_sub(1).min(last))
        };
        let mut range = vis;
        if let Some(r) = s.strip_prefix("'<,'>") {
            s = r;
        } else if let Some(r) = s.strip_prefix('%') {
            s = r;
            range = Some((0, last));
        } else if let Some(a) = parse_addr(&mut s) {
            let b = if let Some(r) = s.strip_prefix(',') {
                s = r;
                parse_addr(&mut s).unwrap_or(a)
            } else {
                a
            };
            range = Some((a.min(b), a.max(b)));
        }
        let s = s.trim();
        let (cmd, arg) = match s.find(|c: char| !c.is_alphabetic()) {
            Some(i) if s[..i].is_empty() => (&s[..1.min(s.len())], &s[1.min(s.len())..]),
            Some(i) => (&s[..i], &s[i..]),
            None => (s, ""),
        };
        let bang = arg.starts_with('!');
        if cmd.is_empty() {
            if let Some((_, b)) = range {
                self.cursor = self.first_nb(b);
            }
            return Act::None;
        }
        match cmd {
            "w" | "write" | "up" | "update" | "wa" | "wall" => {
                self.write_msg();
            }
            "wq" | "x" | "xit" | "exit" | "wqa" | "wqall" | "xa" | "xall" => {
                if self.write_msg() {
                    return Act::Quit(true);
                }
                return Act::None;
            }
            "q" | "quit" | "close" | "bd" | "bdelete" | "bw" | "bwipeout" | "clo" => return Act::Quit(bang),
            "qa" | "qall" | "quita" | "quitall" | "only" => return Act::Quit(bang),
            "e" | "edit" if bang => return Act::Reload,
            "bn" | "bnext" | "tabn" | "tabnext" => return Act::NextTab(1),
            "bp" | "bprevious" | "bN" | "tabp" | "tabprevious" => return Act::NextTab(-1),
            "noh" | "nohlsearch" => {}
            "set" | "se" => {
                for a in arg.split_whitespace() {
                    match a {
                        "novim" | "nomodal" => return Act::SetModal(false),
                        "vim" | "modal" => return Act::SetModal(true),
                        _ => {}
                    }
                }
            }
            "d" | "delete" => {
                if let Some((a, b)) = range.or(Some((cur, cur))) {
                    self.apply(Range { a: Pos { line: a, col: 0 }, b: Pos { line: b, col: self.ll(b) }, line: true }, "d", None, false, &mut NoClip);
                }
            }
            "s" | "substitute" => self.substitute(arg, range.unwrap_or((cur, cur))),
            "j" | "join" => {
                let (a, b) = range.unwrap_or((cur, (cur + 1).min(last)));
                self.cursor = Pos { line: a, col: 0 };
                self.join(b.saturating_sub(a).max(1), true);
            }
            _ => self.vim.msg = format!("E492: Not an editor command: {s}"),
        }
        Act::None
    }

    fn write_msg(&mut self) -> bool {
        match self.save() {
            Ok(()) => {
                self.vim.msg = format!("\"{}\" {}L written", self.path.rsplit('/').next().unwrap_or(&self.path), self.nlines());
                true
            }
            Err(e) => {
                self.vim.msg = format!("E212: Can't write file: {e}");
                false
            }
        }
    }

    fn substitute(&mut self, arg: &str, (a, b): (usize, usize)) {
        let Some(d) = arg.chars().next() else { return };
        let mut parts = vec![String::new()];
        let mut esc = false;
        for c in arg[d.len_utf8()..].chars() {
            if esc {
                if c != d {
                    parts.last_mut().unwrap().push('\\');
                }
                parts.last_mut().unwrap().push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == d && parts.len() < 3 {
                parts.push(String::new());
            } else {
                parts.last_mut().unwrap().push(c);
            }
        }
        let (pat, rep) = (parts[0].clone(), parts.get(1).cloned().unwrap_or_default());
        let global = parts.get(2).is_some_and(|f| f.contains('g'));
        if pat.is_empty() {
            return;
        }
        let mut n = 0;
        for l in a..=b {
            let t = self.buf.lines[l].text.clone();
            let new = if global { t.replace(&pat, &rep) } else { t.replacen(&pat, &rep, 1) };
            if new != t {
                n += t.matches(&pat).count().min(if global { usize::MAX } else { 1 });
                self.edit(Pos { line: l, col: 0 }, Pos { line: l, col: t.len() }, &new);
                self.cursor = Pos { line: l, col: 0 };
            }
        }
        self.vim.msg = if n == 0 { format!("E486: Pattern not found: {pat}") } else { format!("{n} substitutions") };
    }

    fn join(&mut self, n: usize, spaces: bool) {
        for _ in 0..n {
            let l = self.cursor.line;
            if l + 1 >= self.nlines() {
                break;
            }
            let end = Pos { line: l, col: self.ll(l) };
            let next = self.buf.lines[l + 1].text.clone();
            let rest = next.trim_start();
            let cur_empty_or_ws = self.buf.lines[l].text.is_empty() || self.buf.lines[l].text.ends_with(' ');
            let sep = if spaces && !rest.is_empty() && !cur_empty_or_ws && !rest.starts_with(')') { " " } else { "" };
            let (rest, sep) = if spaces { (rest.to_string(), sep) } else { (next.clone(), "") };
            self.edit(end, Pos { line: l + 1, col: next.len() }, &format!("{sep}{rest}"));
            self.cursor = Pos { line: l, col: end.col + if sep.is_empty() && end.col > 0 { 0 } else { 0 } };
            if !sep.is_empty() {
                self.cursor.col = end.col;
            }
        }
    }

    // ---- normal / visual ----

    fn normal_key(&mut self, tok: &str, clip: &mut dyn Clip) -> Act {
        let mut p = std::mem::take(&mut self.vim.pending);
        p.push(tok.to_string());
        if tok == "<Esc>" || tok == "<C-c>" || tok == "<C-[>" {
            if self.vim.is_visual() {
                self.to_normal();
            }
            return Act::None;
        }
        let res = self.exec(&p, clip);
        match res {
            Res::More => {
                self.vim.pending = p;
                Act::None
            }
            Res::Bad => {
                self.clamp_normal();
                Act::None
            }
            Res::Done(a) => {
                self.clamp_normal();
                a
            }
        }
    }

    fn enter_insert(&mut self) {
        self.vim.mode = Mode::Insert;
        self.anchor = None;
        self.want = None;
    }

    fn exec(&mut self, p: &[String], clip: &mut dyn Clip) -> Res {
        let vis = self.vim.is_visual();
        let mut i = 0;
        let mut count: Option<usize> = None;
        let mut black = false;
        loop {
            let Some(t) = p.get(i) else { return Res::More };
            if t.len() == 1 && t.as_bytes()[0].is_ascii_digit() && (t != "0" || count.is_some()) {
                count = Some(count.unwrap_or(0) * 10 + (t.as_bytes()[0] - b'0') as usize);
                i += 1;
            } else if t == "\"" {
                let Some(r) = p.get(i + 1) else { return Res::More };
                black = r == "_";
                i += 2;
            } else {
                break;
            }
        }
        let mut t = p[i].clone();
        i += 1;
        if matches!(t.as_str(), "g" | "z" | "[" | "]") {
            let Some(n) = p.get(i) else { return Res::More };
            t = format!("{t}{n}");
            i += 1;
        }
        let n = count.unwrap_or(1);
        let done = Res::Done(Act::None);
        match t.as_str() {
            "d" | "c" | "y" | "<" | ">" | "gu" | "gU" | "g~" | "gc" => {
                if vis {
                    let r = self.visual_range();
                    self.vim.mode = Mode::Normal;
                    self.anchor = None;
                    self.apply(r, &t, None, black, clip);
                    return done;
                }
                return self.exec_op(&t, p, i, count, black, clip);
            }
            "x" | "<Del>" if vis => return self.vis_op("d", black, clip),
            "s" if vis => return self.vis_op("c", black, clip),
            "u" if vis => return self.vis_op("gu", black, clip),
            "U" if vis => return self.vis_op("gU", black, clip),
            "~" if vis => return self.vis_op("g~", black, clip),
            "D" | "X" | "Y" | "C" | "S" | "R" if vis => {
                self.vim.mode = Mode::VisualLine;
                return self.vis_op(if t == "Y" { "y" } else if t == "C" || t == "S" || t == "R" { "c" } else { "d" }, black, clip);
            }
            "o" | "O" if vis => {
                let a = self.anchor.unwrap_or(self.cursor);
                self.anchor = Some(self.cursor);
                self.cursor = a;
                return done;
            }
            "J" if vis => {
                let r = self.visual_range();
                self.to_normal();
                self.cursor = Pos { line: r.a.line, col: 0 };
                self.join((r.b.line - r.a.line).max(1), true);
                return done;
            }
            "p" | "P" if vis => {
                let Some((text, line)) = self.reg_get(clip) else { return Res::Bad };
                let r = self.visual_range();
                self.vim.mode = Mode::Normal;
                self.anchor = None;
                self.apply(Range { a: r.a, b: r.b, line: r.line }, "d", None, black, clip);
                self.put(&text, line, !(r.line && !line) && self.cursor.col < self.ll(self.cursor.line) && !(r.b.line >= self.nlines()), 1, r.line, !r.line && r.b.col >= self.ll(self.cursor.line) && self.cursor.col + 1 >= self.ll(self.cursor.line));
                return done;
            }
            ":" if vis => {
                self.vim.mode = Mode::Cmd(':');
                self.vim.cmdline.clear();
                self.vim.pending.clear();
                // the visual range is kept in the anchor until Enter
                return done;
            }
            "i" | "a" if vis => {
                let Some(o) = p.get(i) else { return Res::More };
                return match self.text_object(&t, o) {
                    Some(r) => {
                        let end = if r.line { Pos { line: r.b.line, col: 0 } } else { self.back(r.b).unwrap_or(r.b) };
                        if r.line {
                            self.vim.mode = Mode::VisualLine;
                        }
                        let a = if self.anchor.is_some_and(|a| a != self.cursor) { self.anchor.unwrap() } else { r.a };
                        self.anchor = Some(a.min(r.a));
                        self.cursor = end;
                        done
                    }
                    None => Res::Bad,
                };
            }
            "v" | "V" => {
                let want = if t == "v" { Mode::Visual } else { Mode::VisualLine };
                if self.vim.mode == want {
                    self.to_normal();
                } else {
                    self.vim.mode = want;
                    self.anchor.get_or_insert(self.cursor);
                }
                return done;
            }
            "<C-v>" => {
                self.vim.mode = Mode::Visual;
                self.anchor.get_or_insert(self.cursor);
                self.vim.msg = "visual block mode is not supported; using visual".into();
                return done;
            }
            "gv" => return done,
            _ => {}
        }
        if !vis {
            match t.as_str() {
                "x" | "<Del>" | "X" | "D" | "C" | "s" | "S" | "Y" => {
                    let c = self.cursor;
                    let len = self.ll(c.line);
                    return match t.as_str() {
                        "x" | "<Del>" => {
                            self.op_motion("d", "l", n, black, clip);
                            done
                        }
                        "X" => {
                            if c.col > 0 {
                                self.op_motion("d", "h", n, black, clip);
                            }
                            done
                        }
                        "s" => {
                            if len == 0 {
                                self.enter_insert();
                            } else {
                                self.op_motion("c", "l", n, black, clip);
                            }
                            done
                        }
                        "D" | "C" => {
                            let b = if n > 1 { Pos { line: (c.line + n - 1).min(self.nlines() - 1), col: 0 } } else { c };
                            let b = Pos { line: b.line, col: self.ll(b.line) };
                            self.apply(Range { a: c, b, line: false }, if t == "D" { "d" } else { "c" }, None, black, clip);
                            done
                        }
                        "S" => {
                            let l1 = (c.line + n - 1).min(self.nlines() - 1);
                            self.apply(Range { a: Pos { line: c.line, col: 0 }, b: Pos { line: l1, col: 0 }, line: true }, "c", None, black, clip);
                            done
                        }
                        _ => {
                            let l1 = (c.line + n - 1).min(self.nlines() - 1);
                            self.apply(Range { a: Pos { line: c.line, col: 0 }, b: Pos { line: l1, col: 0 }, line: true }, "y", None, black, clip);
                            done
                        }
                    };
                }
                "i" | "a" | "I" | "A" | "o" | "O" | "gI" | "gi" => {
                    let c = self.cursor;
                    let len = self.ll(c.line);
                    match t.as_str() {
                        "a" if len > 0 => self.cursor.col = c.col + self.buf.lines[c.line].text[c.col..].chars().next().map_or(0, |x| x.len_utf8()),
                        "I" => self.cursor = self.first_nb(c.line),
                        "gI" => self.cursor.col = 0,
                        "A" => self.cursor.col = len,
                        "o" | "O" => {
                            let ind = self.indent_of(c.line);
                            let at = if t == "o" { Pos { line: c.line, col: len } } else { Pos { line: c.line, col: 0 } };
                            let text = if t == "o" { format!("\n{ind}") } else { format!("{ind}\n") };
                            self.edit(at, at, &text);
                            self.cursor = Pos { line: if t == "o" { c.line + 1 } else { c.line }, col: ind.len() };
                        }
                        _ => {}
                    }
                    self.enter_insert();
                    return done;
                }
                "r" => {
                    let Some(ch) = p.get(i) else { return Res::More };
                    let Some(ch) = ch.chars().next().filter(|_| !ch.starts_with('<') || ch == "<") else { return Res::Bad };
                    let c = self.cursor;
                    let txt = &self.buf.lines[c.line].text;
                    if txt[c.col..].chars().count() < n {
                        return Res::Bad;
                    }
                    let end = txt[c.col..].char_indices().nth(n).map_or(txt.len(), |(i, _)| c.col + i);
                    self.edit(c, Pos { line: c.line, col: end }, &ch.to_string().repeat(n));
                    self.cursor = Pos { line: c.line, col: end - ch.len_utf8() };
                    return done;
                }
                "~" => {
                    let c = self.cursor;
                    let txt = self.buf.lines[c.line].text.clone();
                    if c.col < txt.len() {
                        let end = txt[c.col..].char_indices().nth(n).map_or(txt.len(), |(i, _)| c.col + i);
                        let sw = swap_case(&txt[c.col..end]);
                        self.edit(Pos { line: c.line, col: c.col }, Pos { line: c.line, col: end }, &sw);
                        self.cursor = Pos { line: c.line, col: end };
                    }
                    return done;
                }
                "J" | "gJ" => {
                    self.join(n.max(2) - 1, t == "J");
                    return done;
                }
                "p" | "P" => {
                    let Some((text, line)) = self.reg_get(clip) else { return Res::Bad };
                    self.put(&text, line, t == "p", n, false, false);
                    return done;
                }
                "u" => {
                    for _ in 0..n {
                        self.vim_undo(true);
                    }
                    return done;
                }
                "<C-r>" => {
                    for _ in 0..n {
                        self.vim_undo(false);
                    }
                    return done;
                }
                "." => {
                    let keys = self.vim.last_change.clone();
                    self.vim.replaying = true;
                    for k in &keys {
                        self.vim_key(k, clip);
                    }
                    self.vim.replaying = false;
                    self.vim.changed = false;
                    return done;
                }
                ":" => {
                    self.vim.mode = Mode::Cmd(':');
                    self.vim.cmdline = if count.is_some() { format!(".,.+{}", n - 1) } else { String::new() };
                    return done;
                }
                "/" | "?" => {
                    self.vim.mode = Mode::Cmd(t.chars().next().unwrap());
                    self.vim.cmdline.clear();
                    return done;
                }
                "n" | "N" => {
                    self.search_next(t == "N", n);
                    return done;
                }
                "*" | "#" => {
                    let Some(w) = self.word_under() else { return Res::Bad };
                    self.vim.last_search = Some((w, t == "*", true));
                    self.search_next(false, n);
                    return done;
                }
                "<A-j>" | "<A-k>" => {
                    self.move_line(t == "<A-j>");
                    return done;
                }
                "]b" | "<Tab>" if t == "]b" => return Res::Done(Act::NextTab(1)),
                "[b" => return Res::Done(Act::NextTab(-1)),
                "ZZ" => return Res::Done(if self.write_msg() { Act::Quit(true) } else { Act::None }),
                "ZQ" => return Res::Done(Act::Quit(true)),
                "zz" | "zt" | "zb" => {
                    let y = self.y_of(self.cursor.line);
                    let h = self.view_h;
                    self.scroll = match t.as_str() {
                        "zt" => y,
                        "zz" => y - h / 2.,
                        _ => y + self.line_h(self.cursor.line) - h,
                    }
                    .max(0.);
                    return done;
                }
                "<Space>" => {}
                _ => {}
            }
        }
        // plain motion (moves cursor; in visual mode extends)
        if t == "<C-d>" || t == "<C-u>" || t == "<C-f>" || t == "<C-b>" || t == "<PageDown>" || t == "<PageUp>" {
            let page = self.vim.page.max(2);
            let d = match t.as_str() {
                "<C-d>" => page / 2,
                "<C-u>" => page / 2,
                _ => page.saturating_sub(2).max(1),
            } * count.unwrap_or(1);
            let down = matches!(t.as_str(), "<C-d>" | "<C-f>" | "<PageDown>");
            let l = if down { (self.cursor.line + d).min(self.nlines() - 1) } else { self.cursor.line.saturating_sub(d) };
            self.cursor = self.first_nb(l);
            self.want = None;
            return done;
        }
        let mut j = i;
        match self.motion(&t, p, &mut j, count, false) {
            M::More => Res::More,
            M::Bad => Res::Bad,
            M::Ok(m) => {
                self.cursor = m.to;
                if !m.keep_want {
                    self.want = None;
                }
                done
            }
        }
    }

    fn vis_op(&mut self, op: &str, black: bool, clip: &mut dyn Clip) -> Res {
        let r = self.visual_range();
        self.vim.mode = Mode::Normal;
        self.anchor = None;
        self.apply(r, op, None, black, clip);
        Res::Done(Act::None)
    }

    /// Runs `op` over motion `mo` repeated `n` times from the cursor (for `x`, `X`, `s`).
    fn op_motion(&mut self, op: &str, mo: &str, n: usize, black: bool, clip: &mut dyn Clip) {
        let p = [mo.to_string()];
        let mut i = 1;
        if let M::Ok(m) = self.motion(mo, &p, &mut i, Some(n), true) {
            self.finish_op(op, m, None, black, clip);
        }
    }

    fn exec_op(&mut self, op: &str, p: &[String], mut i: usize, count: Option<usize>, black: bool, clip: &mut dyn Clip) -> Res {
        let mut c2: Option<usize> = None;
        while let Some(t) = p.get(i) {
            if t.len() == 1 && t.as_bytes()[0].is_ascii_digit() && (t != "0" || c2.is_some()) {
                c2 = Some(c2.unwrap_or(0) * 10 + (t.as_bytes()[0] - b'0') as usize);
                i += 1;
            } else {
                break;
            }
        }
        let count = match (count, c2) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
        };
        let Some(t) = p.get(i) else { return Res::More };
        let mut t = t.clone();
        i += 1;
        if t == "g" {
            let Some(n) = p.get(i) else { return Res::More };
            t = format!("g{n}");
            i += 1;
        }
        let n = count.unwrap_or(1);
        let c = self.cursor;
        let same = t == op || t == format!("g{op}") && op.len() == 1 || (op.len() == 2 && t == op[1..]) || (op.len() == 2 && t == op);
        if same {
            if c.line + n > self.nlines() && n > 1 && c.line + 1 == self.nlines() {
                return Res::Bad;
            }
            let l1 = (c.line + n - 1).min(self.nlines() - 1);
            self.apply(Range { a: Pos { line: c.line, col: 0 }, b: Pos { line: l1, col: self.ll(l1) }, line: true }, op, Some(c), black, clip);
            return Res::Done(Act::None);
        }
        if t == "i" || t == "a" {
            let Some(o) = p.get(i) else { return Res::More };
            return match self.text_object(&t, o) {
                Some(r) => {
                    self.apply(r, op, None, black, clip);
                    Res::Done(Act::None)
                }
                None => Res::Bad,
            };
        }
        match self.motion(&t, p, &mut i, count, true) {
            M::More => Res::More,
            M::Bad => Res::Bad,
            M::Ok(m) => {
                let wch = (t == "w" || t == "W") && op == "c" && self.cls_at(c, t == "W") != 1;
                let m = if wch { self.cw_motion(c, n, t == "W", m) } else { m };
                self.finish_op(op, m, Some(c), black, clip);
                Res::Done(Act::None)
            }
        }
    }

    /// `cw` behaves like `ce` (does not eat the whitespace after the word).
    fn cw_motion(&self, c: Pos, n: usize, big: bool, m: Mo) -> Mo {
        let mut p = c;
        for k in 0..n {
            let c0 = self.cls_at(p, big);
            let nxt = self.fwd(p).filter(|x| self.cls_at(*x, big) == c0 && c0 != 1);
            p = if k == 0 && nxt.is_none() { p } else { self.e_fwd(p, big) };
            if k == 0 && nxt.is_some() {
                while let Some(x) = self.fwd(p).filter(|x| self.cls_at(*x, big) == c0) {
                    p = x;
                }
            }
        }
        let _ = m;
        Mo { to: p, incl: true, line: false, keep_want: false }
    }

    fn finish_op(&mut self, op: &str, m: Mo, from: Option<Pos>, black: bool, clip: &mut dyn Clip) {
        let c = from.unwrap_or(self.cursor);
        let (a, mut b) = (c.min(m.to), c.max(m.to));
        if m.line {
            let (la, lb) = (a.line, b.line);
            self.apply(Range { a: Pos { line: la, col: 0 }, b: Pos { line: lb, col: self.ll(lb) }, line: true }, op, Some(c), black, clip);
            return;
        }
        if m.incl {
            b = self.fwd(b).filter(|x| x.line == b.line).unwrap_or(b);
            if self.ch_at(b) == Some('\n') && self.ll(b.line) == b.col && b.col > 0 {
                // inclusive up to the last char of the line
            }
        } else if b.col == 0 && b.line > a.line {
            // exclusive motion ending at column 0: stop at the end of the previous line (:help exclusive)
            b = Pos { line: b.line - 1, col: self.ll(b.line - 1) };
            if a.col <= self.first_nb(a.line).col {
                self.apply(Range { a: Pos { line: a.line, col: 0 }, b: Pos { line: b.line, col: b.col }, line: true }, op, Some(c), black, clip);
                return;
            }
        }
        self.apply(Range { a, b, line: false }, op, Some(c), black, clip);
    }

    /// Applies operator `op` to `r`.
    fn apply(&mut self, r: Range, op: &str, orig: Option<Pos>, black: bool, clip: &mut dyn Clip) {
        let _ = orig;
        let n = self.nlines();
        match (op, r.line) {
            ("y", _) | ("d", _) | ("c", _) => {}
            _ => {}
        }
        let text = if r.line { (r.a.line..=r.b.line).map(|l| self.buf.lines[l].text.as_str()).collect::<Vec<_>>().join("\n") } else { self.buf.slice(r.a, r.b) };
        match op {
            "y" => {
                self.yank(text, r.line, black, clip);
                self.cursor = if r.line { Pos { line: r.a.line.min(orig.map_or(usize::MAX, |o| o.line)), col: orig.map_or(0, |o| if o.line == r.a.line { o.col } else { 0 }) } } else { r.a };
                if r.line && orig.is_none() {
                    self.cursor = Pos { line: r.a.line, col: 0 };
                }
                self.clamp_normal();
            }
            "d" | "c" => {
                self.yank(text, r.line, black, clip);
                if r.line && op == "c" {
                    let ind = self.indent_of(r.a.line);
                    self.edit(Pos { line: r.a.line, col: 0 }, Pos { line: r.b.line, col: self.ll(r.b.line) }, &ind);
                    self.cursor = Pos { line: r.a.line, col: ind.len() };
                } else if r.line {
                    let (a, b) = if r.b.line + 1 < n {
                        (Pos { line: r.a.line, col: 0 }, Pos { line: r.b.line + 1, col: 0 })
                    } else if r.a.line > 0 {
                        (Pos { line: r.a.line - 1, col: self.ll(r.a.line - 1) }, Pos { line: r.b.line, col: self.ll(r.b.line) })
                    } else {
                        (Pos { line: 0, col: 0 }, Pos { line: r.b.line, col: self.ll(r.b.line) })
                    };
                    self.edit(a, b, "");
                    let l = r.a.line.min(self.nlines() - 1);
                    self.cursor = self.first_nb(l);
                } else {
                    self.edit(r.a, r.b, "");
                    self.cursor = r.a;
                }
                self.want = None;
                if op == "c" {
                    self.enter_insert();
                } else {
                    self.clamp_normal();
                }
            }
            "<" | ">" => {
                for l in r.a.line..=r.b.line {
                    let t = self.buf.lines[l].text.clone();
                    if t.is_empty() {
                        continue;
                    }
                    if op == ">" {
                        self.edit(Pos { line: l, col: 0 }, Pos { line: l, col: 0 }, &" ".repeat(TAB_WIDTH));
                    } else {
                        let k = t.chars().take_while(|c| *c == ' ').count().min(TAB_WIDTH);
                        let k = if k == 0 && t.starts_with('\t') { 1 } else { k };
                        self.edit(Pos { line: l, col: 0 }, Pos { line: l, col: k }, "");
                    }
                }
                self.cursor = self.first_nb(r.a.line);
            }
            "gu" | "gU" | "g~" => {
                let new = match op {
                    "gu" => text.to_lowercase(),
                    "gU" => text.to_uppercase(),
                    _ => swap_case(&text),
                };
                if r.line {
                    for (k, l) in (r.a.line..=r.b.line).enumerate() {
                        let t = self.buf.lines[l].text.clone();
                        let s = new.split('\n').nth(k).unwrap_or("").to_string();
                        self.edit(Pos { line: l, col: 0 }, Pos { line: l, col: t.len() }, &s);
                    }
                    self.cursor = Pos { line: r.a.line, col: orig.map_or(0, |o| o.col) };
                } else {
                    self.edit(r.a, r.b, &new);
                    self.cursor = r.a;
                }
            }
            "gc" => {
                let (pre, post) = comment_of(&self.path);
                let lines: Vec<usize> = (r.a.line..=r.b.line).filter(|l| !self.buf.lines[*l].text.trim().is_empty()).collect();
                let all = lines.iter().all(|l| self.buf.lines[*l].text.trim_start().starts_with(pre));
                let min_ind = lines.iter().map(|l| self.indent_of(*l).len()).min().unwrap_or(0);
                for l in lines {
                    let t = self.buf.lines[l].text.clone();
                    if all {
                        let ind = self.indent_of(l).len();
                        let mut end = ind + pre.len();
                        if t[end..].starts_with(' ') {
                            end += 1;
                        }
                        self.edit(Pos { line: l, col: ind }, Pos { line: l, col: end }, "");
                        if !post.is_empty() {
                            let t = self.buf.lines[l].text.clone();
                            if let Some(s) = t.trim_end().strip_suffix(post) {
                                let s = s.trim_end().len();
                                self.edit(Pos { line: l, col: s }, Pos { line: l, col: t.len() }, "");
                            }
                        }
                    } else {
                        self.edit(Pos { line: l, col: min_ind }, Pos { line: l, col: min_ind }, &format!("{pre} "));
                        if !post.is_empty() {
                            let e = Pos { line: l, col: self.ll(l) };
                            self.edit(e, e, &format!(" {post}"));
                        }
                    }
                }
                self.cursor = Pos { line: r.a.line, col: orig.map_or(0, |o| o.col) };
                self.clamp_normal();
            }
            _ => {}
        }
        self.anchor = None;
    }

    fn put(&mut self, text: &str, line: bool, after: bool, n: usize, _vis_line: bool, _eol: bool) {
        let c = self.cursor;
        if line {
            let body = vec![text; n].join("\n");
            if after {
                let e = Pos { line: c.line, col: self.ll(c.line) };
                self.edit(e, e, &format!("\n{body}"));
                self.cursor = self.first_nb(c.line + 1);
            } else {
                let s = Pos { line: c.line, col: 0 };
                self.edit(s, s, &format!("{body}\n"));
                self.cursor = self.first_nb(c.line);
            }
        } else {
            let body = text.repeat(n);
            let at = if after && self.ll(c.line) > 0 { Pos { line: c.line, col: c.col + self.buf.lines[c.line].text[c.col..].chars().next().map_or(0, |x| x.len_utf8()) } } else { c };
            self.edit(at, at, &body);
            // cursor on the last pasted char (single line) or at the start (multi-line)
            if body.contains('\n') {
                self.cursor = at;
            } else {
                self.cursor = self.back(self.cursor).unwrap_or(self.cursor);
            }
        }
        self.want = None;
    }

    fn move_line(&mut self, down: bool) {
        let l = self.cursor.line;
        let n = self.nlines();
        if (down && l + 1 >= n) || (!down && l == 0) {
            return;
        }
        let (a, b) = if down { (l, l + 1) } else { (l - 1, l) };
        let ta = self.buf.lines[a].text.clone();
        let tb = self.buf.lines[b].text.clone();
        self.edit(Pos { line: a, col: 0 }, Pos { line: b, col: tb.len() }, &format!("{tb}\n{ta}"));
        self.cursor = Pos { line: if down { l + 1 } else { l - 1 }, col: self.cursor.col.min(self.ll(if down { l + 1 } else { l - 1 })) };
    }

    fn vim_undo(&mut self, undo: bool) {
        let stack = |s: &Self| if undo { s.undo.last().map(|e| (e.group, e.at)) } else { s.redo.last().map(|e| (e.group, e.at)) };
        let Some((g, _)) = stack(self) else {
            self.vim.msg = if undo { "Already at oldest change".into() } else { "Already at newest change".into() };
            return;
        };
        let mut at = None::<Pos>;
        while let Some((gg, a)) = stack(self) {
            if gg != g {
                break;
            }
            at = Some(at.map_or(a, |x| x.min(a)));
            self.undo_redo(undo);
        }
        if let Some(a) = at {
            self.cursor = Pos { line: a.line.min(self.nlines() - 1), col: a.col };
            if self.cursor.col > self.ll(self.cursor.line) {
                self.cursor.col = self.ll(self.cursor.line);
            }
        }
        self.anchor = None;
        self.clamp_normal();
    }

    // ---- motions ----

    fn motion(&mut self, t: &str, p: &[String], i: &mut usize, count: Option<usize>, op: bool) -> M {
        let c = self.cursor;
        let n = count.unwrap_or(1);
        let mo = |to: Pos, incl: bool, line: bool| M::Ok(Mo { to, incl, line, keep_want: false });
        let last = self.nlines() - 1;
        match t {
            "h" | "<Left>" | "<BS>" | "<C-h>" => {
                let mut q = c;
                for _ in 0..n {
                    match self.back(q).filter(|x| x.line == q.line) {
                        Some(x) => q = x,
                        None => break,
                    }
                }
                if q == c { M::Bad } else { mo(q, false, false) }
            }
            "l" | "<Right>" | " " => {
                let mut q = c;
                let lim = if op { self.ll(c.line) } else { self.last_col(c.line) };
                for _ in 0..n {
                    match self.fwd(q).filter(|x| x.line == q.line && x.col <= lim) {
                        Some(x) => q = x,
                        None => break,
                    }
                }
                if q == c && !(op && c.col < self.ll(c.line)) { M::Bad } else { mo(q, false, false) }
            }
            "j" | "k" | "<Down>" | "<Up>" | "<C-n>" | "<C-p>" | "gj" | "gk" | "+" | "-" | "<CR>" => {
                let down = matches!(t, "j" | "<Down>" | "<C-n>" | "gj" | "+" | "<CR>");
                let nl = if down { (c.line + n).min(last) } else { c.line.saturating_sub(n) };
                if nl == c.line {
                    return M::Bad;
                }
                if matches!(t, "+" | "-" | "<CR>") {
                    return mo(self.first_nb(nl), false, true);
                }
                let want = *self.want.get_or_insert_with(|| self.buf.lines[c.line].text[..c.col].chars().count());
                let tx = &self.buf.lines[nl].text;
                let mut col = tx.char_indices().nth(want).map_or(tx.len(), |(i, _)| i);
                if !op && col >= tx.len() {
                    col = self.last_col(nl);
                }
                M::Ok(Mo { to: Pos { line: nl, col }, incl: false, line: true, keep_want: true })
            }
            "0" | "<Home>" => mo(Pos { line: c.line, col: 0 }, false, false),
            "^" | "_" => mo(self.first_nb((c.line + n - 1).min(last)), false, t == "_" && false),
            "$" | "<End>" => {
                let l = (c.line + n - 1).min(last);
                self.want = Some(usize::MAX);
                M::Ok(Mo { to: Pos { line: l, col: if op { self.ll(l) } else { self.last_col(l) } }, incl: false, line: false, keep_want: true })
            }
            "g_" => {
                let l = (c.line + n - 1).min(last);
                let tx = &self.buf.lines[l].text;
                let e = tx.trim_end().len();
                mo(Pos { line: l, col: tx[..e].char_indices().next_back().map_or(0, |(i, _)| i) }, true, false)
            }
            "w" | "W" => {
                let big = t == "W";
                let mut q = c;
                for _ in 0..n {
                    q = self.w_fwd(q, big);
                }
                if op && q.line > c.line && self.buf.lines[q.line].text[..q.col].trim().is_empty() {
                    q = Pos { line: q.line - 1, col: self.ll(q.line - 1) };
                }
                if op && q == c {
                    q = Pos { line: c.line, col: self.ll(c.line) };
                }
                mo(q, false, false)
            }
            "b" | "B" => {
                let mut q = c;
                for _ in 0..n {
                    q = self.b_back(q, t == "B");
                }
                if q == c { M::Bad } else { mo(q, false, false) }
            }
            "e" | "E" => {
                let mut q = c;
                for _ in 0..n {
                    q = self.e_fwd(q, t == "E");
                }
                mo(q, true, false)
            }
            "ge" | "gE" => {
                let mut q = c;
                for _ in 0..n {
                    q = self.ge_back(q, t == "gE");
                }
                mo(q, true, false)
            }
            "gg" => mo(self.first_nb(count.map_or(0, |n| (n - 1).min(last))), false, true),
            "G" => mo(self.first_nb(count.map_or(last, |n| (n - 1).min(last))), false, true),
            "H" => mo(self.first_nb((self.vim.top + n - 1).min(last).max(self.vim.top.min(last))), false, true),
            "L" => mo(self.first_nb(self.vim.bottom.saturating_sub(n - 1).min(last)), false, true),
            "M" => mo(self.first_nb(((self.vim.top + self.vim.bottom.min(last)) / 2).min(last)), false, true),
            "}" | "{" => {
                let mut q = c;
                for _ in 0..n {
                    q = self.paragraph(q.line, t == "}");
                }
                mo(q, false, false)
            }
            "%" => match self.matching(c) {
                Some(q) => mo(q, true, false),
                None => M::Bad,
            },
            "f" | "F" | "t" | "T" => {
                let Some(ch) = p.get(*i) else { return M::More };
                *i += 1;
                let Some(ch) = ch.chars().next() else { return M::Bad };
                self.vim.last_find = Some((t.chars().next().unwrap(), ch));
                match self.find_char(t.chars().next().unwrap(), ch, n) {
                    Some(q) => mo(q, matches!(t, "f" | "t"), false),
                    None => M::Bad,
                }
            }
            ";" | "," => {
                let Some((k, ch)) = self.vim.last_find else { return M::Bad };
                let k = if t == "," { match k { 'f' => 'F', 'F' => 'f', 't' => 'T', _ => 't' } } else { k };
                match self.find_char(k, ch, n) {
                    Some(q) => mo(q, matches!(k, 'f' | 't'), false),
                    None => M::Bad,
                }
            }
            "n" | "N" | "*" | "#" if op => M::Bad,
            _ => M::Bad,
        }
    }

    fn text_object(&self, k: &str, o: &str) -> Option<Range> {
        let inner = k == "i";
        let c = self.cursor;
        let t = &self.buf.lines[c.line].text;
        let ch = |a: usize, b: usize| Some(Range { a: Pos { line: c.line, col: a }, b: Pos { line: c.line, col: b }, line: false });
        match o {
            "w" | "W" => {
                let big = o == "W";
                let kind = |x: char| cls(x, big);
                let cur = t[c.col..].chars().next()?;
                let k0 = kind(cur);
                let (mut a, mut b) = (c.col, c.col);
                while let Some(x) = t[..a].chars().next_back().filter(|x| kind(*x) == k0) {
                    a -= x.len_utf8();
                }
                while let Some(x) = t[b..].chars().next().filter(|x| kind(*x) == k0) {
                    b += x.len_utf8();
                }
                if !inner {
                    let b0 = b;
                    if k0 != 1 {
                        while let Some(x) = t[b..].chars().next().filter(|x| kind(*x) == 1) {
                            b += x.len_utf8();
                        }
                    }
                    if k0 == 1 || b == b0 {
                        if k0 != 1 {
                            while let Some(x) = t[..a].chars().next_back().filter(|x| kind(*x) == 1) {
                                a -= x.len_utf8();
                            }
                        } else {
                            while let Some(x) = t[b..].chars().next().filter(|x| kind(*x) != 1) {
                                b += x.len_utf8();
                            }
                        }
                    }
                }
                ch(a, b)
            }
            "\"" | "'" | "`" => {
                let q = o.chars().next()?;
                let idx: Vec<usize> = t.char_indices().filter(|(_, x)| *x == q).map(|(i, _)| i).collect();
                let (s, e) = idx.chunks(2).filter(|w| w.len() == 2).map(|w| (w[0], w[1])).find(|(s, e)| c.col <= *e && c.col >= *s).or_else(|| idx.chunks(2).filter(|w| w.len() == 2).map(|w| (w[0], w[1])).find(|(s, _)| *s >= c.col))?;
                if inner {
                    ch(s + 1, e)
                } else {
                    let mut b = e + 1;
                    let mut a = s;
                    if t[b..].starts_with(' ') {
                        while t[b..].starts_with(' ') {
                            b += 1;
                        }
                    } else {
                        while t[..a].ends_with(' ') {
                            a -= 1;
                        }
                    }
                    ch(a, b)
                }
            }
            "(" | ")" | "b" | "[" | "]" | "{" | "}" | "B" | "<" | ">" => {
                let (open, close) = match o {
                    "(" | ")" | "b" => ('(', ')'),
                    "[" | "]" => ('[', ']'),
                    "{" | "}" | "B" => ('{', '}'),
                    _ => ('<', '>'),
                };
                // search backwards for the unmatched opener, then forward for its closer
                let mut q = c;
                let mut depth = 0;
                let start = loop {
                    match self.ch_at(q) {
                        Some(x) if x == close && q != c => depth += 1,
                        Some(x) if x == open => {
                            if depth == 0 {
                                break q;
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                    q = self.back(q)?;
                };
                let mut q = start;
                let mut depth = 0;
                let end = loop {
                    match self.ch_at(q) {
                        Some(x) if x == open => depth += 1,
                        Some(x) if x == close => {
                            depth -= 1;
                            if depth == 0 {
                                break q;
                            }
                        }
                        _ => {}
                    }
                    q = self.fwd(q)?;
                };
                if !inner {
                    return Some(Range { a: start, b: self.fwd(end)?, line: false });
                }
                let (mut a, mut b) = (self.fwd(start)?, end);
                // `i{` over a multi-line block: whole lines inside
                if a.line < b.line && a.col == self.ll(a.line) && self.buf.lines[b.line].text[..b.col].trim().is_empty() {
                    a = Pos { line: a.line + 1, col: 0 };
                    b = Pos { line: b.line - 1, col: self.ll(b.line - 1) };
                    if a.line > b.line {
                        return None;
                    }
                    return Some(Range { a, b, line: true });
                }
                if a.col == self.ll(a.line) && a.line < b.line {
                    a = Pos { line: a.line + 1, col: 0 };
                }
                Some(Range { a, b, line: false })
            }
            "p" => {
                let blank = |l: usize| self.buf.lines[l].text.trim().is_empty();
                let n = self.nlines();
                let b0 = blank(c.line);
                let (mut a, mut b) = (c.line, c.line);
                while a > 0 && blank(a - 1) == b0 {
                    a -= 1;
                }
                while b + 1 < n && blank(b + 1) == b0 {
                    b += 1;
                }
                if !inner {
                    if b + 1 < n {
                        b += 1;
                        while b + 1 < n && blank(b + 1) != b0 && blank(b + 1) == !b0 && false {
                            b += 1;
                        }
                        let nb = blank(b);
                        while b + 1 < n && blank(b + 1) == nb {
                            b += 1;
                        }
                    } else {
                        while a > 0 && blank(a - 1) != b0 {
                            a -= 1;
                        }
                    }
                }
                Some(Range { a: Pos { line: a, col: 0 }, b: Pos { line: b, col: self.ll(b) }, line: true })
            }
            _ => None,
        }
    }
}

fn c_line(t: &Tab) -> usize {
    t.cursor.line
}

fn swap_case(s: &str) -> String {
    s.chars().map(|c| if c.is_uppercase() { c.to_lowercase().next().unwrap_or(c) } else { c.to_uppercase().next().unwrap_or(c) }).collect()
}

struct NoClip;
impl Clip for NoClip {
    fn read(&mut self) -> Option<String> {
        None
    }
    fn write(&mut self, _: String) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Mem(Option<String>);
    impl Clip for Mem {
        fn read(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn write(&mut self, s: String) {
            self.0 = Some(s);
        }
    }

    /// Runs `keys` (space separated tokens, `_` = a literal space) on `text`, returns (buffer text, clipboard).
    fn run(text: &str, keys: &str) -> (String, Option<String>) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("st-vim-test-{}-{}.txt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::write(&path, text).unwrap();
        let mut t = Tab::open_with(path.to_str().unwrap(), true).unwrap();
        let mut clip = Mem::default();
        for k in keys.split(' ') {
            let k = if k == "_" { " " } else { k };
            t.vim_key(k, &mut clip);
        }
        let _ = std::fs::remove_file(path);
        let mut out = t.buf.text();
        if t.eol {
            out.push('\n');
        }
        (out, clip.0)
    }

    fn keys(s: &str) -> String {
        let mut out = vec![];
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == '<' && s[s.len() - it.clone().count() - 1..].contains('>') && s[s.len() - it.clone().count()..].find('>').is_some_and(|k| k < 6) {
                let mut t = String::from("<");
                for x in it.by_ref() {
                    t.push(x);
                    if x == '>' {
                        break;
                    }
                }
                out.push(t);
            } else {
                out.push(if c == ' ' { "_".into() } else { c.to_string() });
            }
        }
        out.join(" ")
    }

    #[test]
    fn operators_and_motions() {
        assert_eq!(run("one two three\n", &keys("dw")).0, "two three\n");
        assert_eq!(run("one two three\n", &keys("wdw")).0, "one three\n");
        assert_eq!(run("one two three\n", &keys("2dw")).0, "three\n");
        assert_eq!(run("a\nb\nc\n", &keys("dd")).0, "b\nc\n");
        assert_eq!(run("a\nb\nc\n", &keys("jdd")).0, "a\nc\n");
        assert_eq!(run("a\nb\nc\n", &keys("Gdd")).0, "a\nb\n");
        assert_eq!(run("a\nb\nc\n", &keys("2dd")).0, "c\n");
        assert_eq!(run("one two three\n", &keys("cwONE<Esc>")).0, "ONE two three\n");
        assert_eq!(run("one two\n", &keys("wD")).0, "one \n");
        assert_eq!(run("foo(bar, baz)\n", &keys("fbci(X<Esc>")).0, "foo(X)\n");
        assert_eq!(run("say \"hi there\" ok\n", &keys("fhdi\"")).0, "say \"\" ok\n");
        assert_eq!(run("abc\n", &keys("xp")).0, "bac\n");
        assert_eq!(run("a b\n", &keys("ywwP")).0, "a a b\n");
    }

    #[test]
    fn insert_undo_dot_visual() {
        assert_eq!(run("x\n", &keys("ihello<Esc>")).0, "hellox\n");
        assert_eq!(run("x\n", &keys("Ahi<Esc>u")).0, "x\n");
        assert_eq!(run("x\n", &keys("ofoo<Esc>")).0, "x\nfoo\n");
        assert_eq!(run("x\n", &keys("Oup<Esc>")).0, "up\nx\n");
        assert_eq!(run("a b c d\n", &keys("dw.")).0, "c d\n");
        assert_eq!(run("a\nb\nc\n", &keys("dd.")).0, "c\n");
        assert_eq!(run("a b c\n", &keys("viwy$p")).0, "a b ca\n");
        assert_eq!(run("one two\n", &keys("ved")).0, " two\n");
        assert_eq!(run("a\nb\nc\n", &keys("Vjd")).0, "c\n");
        assert_eq!(run("hi\n", &keys("Ahello")).0, "hihello\n");
        assert_eq!(run("a\n", &keys("ijk")).0, "a\n");
        assert_eq!(run("a\n", &keys("ixjk")).0, "xa\n");
        assert_eq!(run("a\nb\n", &keys("yyjp")).0, "a\nb\na\n");
        assert_eq!(run("a b\n", &keys("ihi<Esc>u<C-r>")).0, "hia b\n");
        assert_eq!(run("a b\n", &keys(">>")).0, "    a b\n");
    }

    #[test]
    fn ex_search_misc() {
        let ex = |s: &str| s.chars().map(|c| if c == ' ' { "_".to_string() } else { c.to_string() }).chain(["<CR>".to_string()]).collect::<Vec<_>>().join(" ");
        assert_eq!(run("a b a\n", &ex(":s/a/z/g")).0, "z b z\n");
        assert_eq!(run("one\ntwo\n", &ex(":%s/o/0/")).0, "0ne\ntw0\n");
        assert_eq!(run("a\nb\nc\n", &ex(":2d")).0, "a\nc\n");
        assert_eq!(run("one two\n", &keys("~")).0, "One two\n");
        assert_eq!(run("a\nb\n", &keys("J")).0, "a b\n");
        assert_eq!(run("foo bar\nbaz foo\n", &keys("*x")).0, "foo bar\nbaz oo\n");
        assert_eq!(run("a(b)\n", &keys("f(%x")).0, "a(b\n");
        assert_eq!(run("a b\n", &keys("rz")).0, "z b\n");
        assert_eq!(run("a\n\nb\n", &keys("d}")).0, "\nb\n");
    }
}
