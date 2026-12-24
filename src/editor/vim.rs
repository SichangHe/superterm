//! Modal (Vim/Neovim-style) editing for the editor pane, following the maintainer's LazyVim setup:
//! normal/insert/visual(char, line) modes, counts, operators + motions + text objects, registers via the
//! system clipboard (`clipboard=unnamed`), `.` repeat, `u`/`Ctrl+R` by change group, `/` search, `:` commands,
//! `jk`/`kj` to leave insert, relative line numbers, 3-line scrolloff. Child of `editor`, so it works on `Tab` internals.
//! Input is a stream of key tokens (`"x"`, `"<Esc>"`, `"<C-r>"`, ...); clipboard access goes through `Clip` (testable).
use super::*;
use std::time::{Duration, Instant};

mod ex;
mod insert;
mod motion;
mod normal;
mod object;
mod operator;
mod text;
#[cfg(test)]
mod tests;
use normal::{Cmd, read_count, read_name};
use text::{cls, run_end, run_start, swap_case};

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

impl Tab {
    pub fn vim_selection(&self) -> Option<(Pos, Pos)> {
        if !self.vim.is_visual() {
            return None;
        }
        let r = self.visual_range();
        Some(if r.line { (Pos { line: r.a.line, col: 0 }, r.b) } else { (r.a, r.b) })
    }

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
            Mode::Insert => self.insert_key(tok),
            Mode::Cmd(k) => self.cmd_key(tok, k),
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

    /// Puts the cursor on a character of its line, also when its column came from another line or an older text.
    fn clamp_normal(&mut self) {
        let c = self.cursor;
        let m = self.vim.mode;
        if m == Mode::Insert || matches!(m, Mode::Cmd(_)) {
            return;
        }
        if c.col >= self.ll(c.line) {
            self.cursor.col = self.last_col(c.line);
        }
        while !self.buf.lines[c.line].text.is_char_boundary(self.cursor.col) {
            self.cursor.col -= 1;
        }
    }
}
