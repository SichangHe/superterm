//! Normal and visual mode commands.
use super::*;

const DONE: Res = Res::Done(Act::None);
/// Larger counts are cut to this, which keeps sums with line numbers and page sizes from overflowing.
pub(super) const MAX_COUNT: usize = 99_999;

/// The keys typed so far, split into their parts: `"_3dw` is the black hole register, the count 3, the name `d` and the rest `w`.
pub(super) struct Cmd<'a> {
    pub name: String,
    pub rest: &'a [String],
    pub count: Option<usize>,
    /// The `"_` register: do not touch the clipboard.
    pub black: bool,
}

impl<'a> Cmd<'a> {
    /// `None` when more keys are needed.
    fn parse(p: &'a [String]) -> Option<Cmd<'a>> {
        let (mut rest, mut count, mut black) = (p, None, false);
        loop {
            (count, rest) = read_count(rest, count);
            if rest.first()? != "\"" {
                break;
            }
            black = rest.get(1)? == "_";
            rest = &rest[2..];
        }
        let (name, rest) = read_name(rest, &["g", "z", "[", "]"])?;
        Some(Cmd { name, rest, count, black })
    }

    pub fn n(&self) -> usize {
        self.count.unwrap_or(1)
    }
}

/// Reads the digits at the start of `p` as a further part of `count`. A leading `0` is a motion, not a count.
pub(super) fn read_count(mut p: &[String], mut count: Option<usize>) -> (Option<usize>, &[String]) {
    while let Some((t, rest)) = p.split_first() {
        if t.len() != 1 || !t.as_bytes()[0].is_ascii_digit() || (t == "0" && count.is_none()) {
            break;
        }
        count = Some((count.unwrap_or(0) * 10 + (t.as_bytes()[0] - b'0') as usize).min(MAX_COUNT));
        p = rest;
    }
    (count, p)
}

/// Reads one key, or two when the first is one of `prefixes` (as in `gg`). `None` when more keys are needed.
pub(super) fn read_name<'a>(p: &'a [String], prefixes: &[&str]) -> Option<(String, &'a [String])> {
    let (t, rest) = p.split_first()?;
    if !prefixes.contains(&t.as_str()) {
        return Some((t.clone(), rest));
    }
    let (t2, rest) = rest.split_first()?;
    Some((format!("{t}{t2}"), rest))
}

impl Tab {
    pub(super) fn normal_key(&mut self, tok: &str, clip: &mut dyn Clip) -> Act {
        let mut p = std::mem::take(&mut self.vim.pending);
        p.push(tok.to_string());
        if tok == "<Esc>" || tok == "<C-c>" || tok == "<C-[>" {
            if self.vim.is_visual() {
                self.to_normal();
            }
            return Act::None;
        }
        let act = match self.exec(&p, clip) {
            Res::More => {
                self.vim.pending = p;
                return Act::None;
            }
            Res::Bad => Act::None,
            Res::Done(act) => act,
        };
        self.clamp_normal();
        act
    }

    fn exec(&mut self, p: &[String], clip: &mut dyn Clip) -> Res {
        let Some(cmd) = Cmd::parse(p) else { return Res::More };
        let res = if self.vim.is_visual() { self.visual_cmd(&cmd, clip) } else { self.normal_cmd(&cmd, clip) };
        res.unwrap_or_else(|| self.shared_cmd(&cmd))
    }

    /// Commands of visual mode only; `None` for any other key.
    fn visual_cmd(&mut self, cmd: &Cmd, clip: &mut dyn Clip) -> Option<Res> {
        let black = cmd.black;
        match cmd.name.as_str() {
            op @ ("d" | "c" | "y" | "<" | ">" | "gu" | "gU" | "g~" | "gc") => self.visual_op(op, black, clip),
            "x" | "<Del>" => self.visual_op("d", black, clip),
            "s" => self.visual_op("c", black, clip),
            "u" => self.visual_op("gu", black, clip),
            "U" => self.visual_op("gU", black, clip),
            "~" => self.visual_op("g~", black, clip),
            // capitals work on whole lines
            "D" | "X" => self.visual_lines_op("d", black, clip),
            "C" | "S" | "R" => self.visual_lines_op("c", black, clip),
            "Y" => self.visual_lines_op("y", black, clip),
            "o" | "O" => {
                let a = self.anchor.unwrap_or(self.cursor);
                self.anchor = Some(self.cursor);
                self.cursor = a;
            }
            "J" => {
                let r = self.visual_range();
                self.to_normal();
                self.cursor = Pos { line: r.a.line, col: 0 };
                self.join((r.b.line - r.a.line).max(1), true);
            }
            "p" | "P" => return Some(self.visual_put(black, clip)),
            // the visual range is kept in the anchor until Enter
            ":" => self.open_cmdline(':', String::new()),
            "i" | "a" => return Some(self.select_object(cmd)),
            _ => return None,
        }
        Some(DONE)
    }

    /// Commands of normal mode only; `None` for any other key.
    fn normal_cmd(&mut self, cmd: &Cmd, clip: &mut dyn Clip) -> Option<Res> {
        let (n, black) = (cmd.n(), cmd.black);
        match cmd.name.as_str() {
            "d" | "c" | "y" | "<" | ">" | "gu" | "gU" | "g~" | "gc" => return Some(self.exec_op(cmd, clip)),
            "x" | "<Del>" => self.op_motion("d", "l", n, black, clip),
            "X" if self.cursor.col == 0 => {}
            "X" => self.op_motion("d", "h", n, black, clip),
            "s" if self.ll(self.cursor.line) == 0 => self.enter_insert(),
            "s" => self.op_motion("c", "l", n, black, clip),
            "D" => self.op_to_line_end("d", n, black, clip),
            "C" => self.op_to_line_end("c", n, black, clip),
            "S" => self.apply(self.lines(self.cursor.line, self.line_down(n)), "c", None, black, clip),
            "Y" => self.apply(self.lines(self.cursor.line, self.line_down(n)), "y", None, black, clip),
            t @ ("i" | "a" | "I" | "A" | "o" | "O" | "gI" | "gi") => self.start_insert(t),
            "r" => return Some(self.replace_chars(cmd)),
            "~" => self.swap_case_chars(n),
            "J" => self.join(n.max(2) - 1, true),
            "gJ" => self.join(n.max(2) - 1, false),
            t @ ("p" | "P") => {
                let Some((text, line)) = self.reg_get(clip) else { return Some(Res::Bad) };
                self.put(&text, line, t == "p", n);
            }
            "u" => (0..n).for_each(|_| self.vim_undo(true)),
            "<C-r>" => (0..n).for_each(|_| self.vim_undo(false)),
            "." => self.repeat_change(clip),
            ":" => self.open_cmdline(':', cmd.count.map_or(String::new(), |n| format!(".,.+{}", n - 1))),
            "/" => self.open_cmdline('/', String::new()),
            "?" => self.open_cmdline('?', String::new()),
            t @ ("n" | "N") => self.search_next(t == "N", n),
            t @ ("*" | "#") => {
                let Some(w) = self.word_under() else { return Some(Res::Bad) };
                self.vim.last_search = Some((w, t == "*", true));
                self.search_next(false, n);
            }
            "<A-j>" => self.move_line(true),
            "<A-k>" => self.move_line(false),
            "]b" => return Some(Res::Done(Act::NextTab(1))),
            "[b" => return Some(Res::Done(Act::NextTab(-1))),
            "ZZ" => return Some(Res::Done(if self.write_msg() { Act::Quit(true) } else { Act::None })),
            "ZQ" => return Some(Res::Done(Act::Quit(true))),
            t @ ("zz" | "zt" | "zb") => self.scroll_cursor_to(t),
            _ => return None,
        }
        Some(DONE)
    }

    /// Commands that normal and visual mode share: switching visual mode, and moving the cursor (which extends the selection).
    fn shared_cmd(&mut self, cmd: &Cmd) -> Res {
        match cmd.name.as_str() {
            "v" => self.toggle_visual(Mode::Visual),
            "V" => self.toggle_visual(Mode::VisualLine),
            "<C-v>" => {
                self.vim.mode = Mode::Visual;
                self.anchor.get_or_insert(self.cursor);
                self.vim.msg = "visual block mode is not supported; using visual".into();
            }
            "gv" => {}
            "<C-d>" => self.scroll_lines(true, self.vim.page.max(2) / 2 * cmd.n()),
            "<C-u>" => self.scroll_lines(false, self.vim.page.max(2) / 2 * cmd.n()),
            "<C-f>" | "<PageDown>" => self.scroll_lines(true, self.vim.page.saturating_sub(2).max(1) * cmd.n()),
            "<C-b>" | "<PageUp>" => self.scroll_lines(false, self.vim.page.saturating_sub(2).max(1) * cmd.n()),
            t => match self.motion(t, cmd.rest, cmd.count, false) {
                M::More => return Res::More,
                M::Bad => return Res::Bad,
                M::Ok(m) => {
                    self.cursor = m.to;
                    if !m.keep_want {
                        self.want = None;
                    }
                }
            },
        }
        DONE
    }

    fn toggle_visual(&mut self, want: Mode) {
        if self.vim.mode == want {
            self.to_normal();
        } else {
            self.vim.mode = want;
            self.anchor.get_or_insert(self.cursor);
        }
    }

    fn scroll_lines(&mut self, down: bool, d: usize) {
        let l = if down { (self.cursor.line + d).min(self.nlines() - 1) } else { self.cursor.line.saturating_sub(d) };
        self.cursor = self.first_nb(l);
        self.want = None;
    }

    /// `zt`, `zz`, `zb`: scrolls so that the cursor line is at the top, middle or bottom.
    fn scroll_cursor_to(&mut self, t: &str) {
        let y = self.y_of(self.cursor.line);
        let h = self.view_h;
        self.scroll = match t {
            "zt" => y,
            "zz" => y - h / 2.,
            _ => y + self.line_h(self.cursor.line) - h,
        }
        .max(0.);
    }

    fn open_cmdline(&mut self, kind: char, text: String) {
        self.vim.mode = Mode::Cmd(kind);
        self.vim.cmdline = text;
    }

    fn start_insert(&mut self, t: &str) {
        let c = self.cursor;
        match t {
            "a" => self.cursor.col += self.char_len(c),
            "I" => self.cursor = self.first_nb(c.line),
            "gI" => self.cursor.col = 0,
            "A" => self.cursor.col = self.ll(c.line),
            "o" => {
                let ind = self.indent_of(c.line);
                let at = Pos { line: c.line, col: self.ll(c.line) };
                self.edit(at, at, &format!("\n{ind}"));
                self.cursor = Pos { line: c.line + 1, col: ind.len() };
            }
            "O" => {
                let ind = self.indent_of(c.line);
                let at = Pos { line: c.line, col: 0 };
                self.edit(at, at, &format!("{ind}\n"));
                self.cursor = Pos { line: c.line, col: ind.len() };
            }
            _ => {}
        }
        self.enter_insert();
    }

    /// `r`
    fn replace_chars(&mut self, cmd: &Cmd) -> Res {
        let Some(key) = cmd.rest.first() else { return Res::More };
        let Some(ch) = key.chars().next().filter(|_| !key.starts_with('<') || key == "<") else { return Res::Bad };
        let (c, n) = (self.cursor, cmd.n());
        if self.buf.lines[c.line].text[c.col..].chars().count() < n {
            return Res::Bad;
        }
        let end = self.chars_right(c, n);
        self.edit(c, end, &ch.to_string().repeat(n));
        self.cursor = Pos { line: c.line, col: c.col + ch.len_utf8() * (n - 1) };
        DONE
    }

    /// `~`
    fn swap_case_chars(&mut self, n: usize) {
        let c = self.cursor;
        if c.col < self.ll(c.line) {
            let end = self.chars_right(c, n);
            let swapped = swap_case(&self.buf.lines[c.line].text[c.col..end.col]);
            self.edit(c, end, &swapped);
            self.cursor = end;
        }
    }

    /// `.`: ends with the repeated command, also when that is refused here before all its keys are used
    /// (the rest was typed as text and must not run as commands).
    fn repeat_change(&mut self, clip: &mut dyn Clip) {
        let keys = self.vim.last_change.clone();
        self.vim.replaying = true;
        for k in &keys {
            self.vim_key(k, clip);
            if self.vim.mode == Mode::Normal && self.vim.pending.is_empty() {
                break;
            }
        }
        self.vim.replaying = false;
        self.vim.changed = false;
    }

    /// Returns to normal mode and gives the range that was selected.
    fn take_selection(&mut self) -> Range {
        let r = self.visual_range();
        self.vim.mode = Mode::Normal;
        self.anchor = None;
        r
    }

    fn visual_op(&mut self, op: &str, black: bool, clip: &mut dyn Clip) {
        let r = self.take_selection();
        self.apply(r, op, None, black, clip);
    }

    fn visual_lines_op(&mut self, op: &str, black: bool, clip: &mut dyn Clip) {
        self.vim.mode = Mode::VisualLine;
        self.visual_op(op, black, clip);
    }

    /// `p` in visual mode: replaces the selection with the register.
    fn visual_put(&mut self, black: bool, clip: &mut dyn Clip) -> Res {
        let Some((text, line)) = self.reg_get(clip) else { return Res::Bad };
        let r = self.take_selection();
        self.yank(&r, black, clip);
        // whole lines put inside a line split it
        let splits = line && !r.line;
        self.edit(r.a, r.b, &if splits { format!("\n{text}\n") } else { text.clone() });
        self.cursor = if line || r.line {
            self.first_nb(r.a.line + splits as usize)
        } else if text.is_empty() || text.contains('\n') {
            r.a
        } else {
            self.back(self.cursor).unwrap_or(r.a)
        };
        DONE
    }

    /// `i` or `a` and a text object in visual mode: extends the selection over it.
    fn select_object(&mut self, cmd: &Cmd) -> Res {
        let Some(o) = cmd.rest.first() else { return Res::More };
        let Some(r) = self.text_object(&cmd.name, o) else { return Res::Bad };
        self.anchor = Some(self.anchor.filter(|a| *a != self.cursor).map_or(r.a, |a| a.min(r.a)));
        if r.line {
            self.vim.mode = Mode::VisualLine;
            self.cursor = Pos { line: r.b.line, col: 0 };
        } else {
            self.cursor = self.back(r.b).unwrap_or(r.b);
        }
        DONE
    }

    pub(super) fn visual_range(&self) -> Range {
        let anc = self.anchor.unwrap_or(self.cursor);
        let (lo, hi) = (anc.min(self.cursor), anc.max(self.cursor));
        if self.vim.mode == Mode::VisualLine {
            return self.lines(lo.line, hi.line);
        }
        Range { a: lo, b: self.fwd(hi).unwrap_or(hi), line: false }
    }
}
