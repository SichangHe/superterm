//! Operators (`d c y < > gu gU g~ gc`) on a range, the register, and the other changes: put, join, move, undo.
use super::*;

impl Tab {
    /// Runs `op` over motion `mo` repeated `n` times from the cursor (for `x`, `X`, `s`).
    pub(super) fn op_motion(&mut self, op: &str, mo: &str, n: usize, black: bool, clip: &mut dyn Clip) {
        if let M::Ok(m) = self.motion(mo, &[], Some(n), true) {
            self.finish_op(op, m, black, clip);
        }
    }

    /// Runs `op` from the cursor to the end of the line, or of the last of `n` lines (for `D`, `C`).
    pub(super) fn op_to_line_end(&mut self, op: &str, n: usize, black: bool, clip: &mut dyn Clip) {
        let line = self.line_down(n);
        self.apply(Range { a: self.cursor, b: Pos { line, col: self.ll(line) }, line: false }, op, None, black, clip);
    }

    /// An operator in normal mode, followed by itself (`dd`), a text object or a motion.
    pub(super) fn exec_op(&mut self, cmd: &Cmd, clip: &mut dyn Clip) -> Res {
        let (op, black) = (cmd.name.as_str(), cmd.black);
        let (count2, rest) = read_count(cmd.rest, None);
        let count = match (cmd.count, count2) {
            (None, None) => None,
            (a, b) => Some((a.unwrap_or(1) * b.unwrap_or(1)).min(normal::MAX_COUNT)),
        };
        let Some((t, rest)) = read_name(rest, &["g"]) else { return Res::More };
        let n = count.unwrap_or(1);
        let c = self.cursor;
        // `dd`, `dgd`; `gUgU`, `gUU`
        let same = t == op || if op.len() == 1 { t == format!("g{op}") } else { t == op[1..] };
        if same {
            if n > 1 && c.line + 1 == self.nlines() {
                return Res::Bad;
            }
            self.apply(self.lines(c.line, self.line_down(n)), op, Some(c), black, clip);
            return Res::Done(Act::None);
        }
        if t == "i" || t == "a" {
            let Some(o) = rest.first() else { return Res::More };
            let Some(r) = self.text_object(&t, o) else { return Res::Bad };
            self.apply(r, op, None, black, clip);
            return Res::Done(Act::None);
        }
        let mut m = match self.motion(&t, rest, count, true) {
            M::More => return Res::More,
            M::Bad => return Res::Bad,
            M::Ok(m) => m,
        };
        if op == "c" && (t == "w" || t == "W") && self.cls_at(c, t == "W") != 1 {
            m = self.cw_motion(c, n, t == "W");
        }
        self.finish_op(op, m, black, clip);
        Res::Done(Act::None)
    }

    /// Applies `op` from the cursor to where the motion `m` leads.
    fn finish_op(&mut self, op: &str, m: Mo, black: bool, clip: &mut dyn Clip) {
        let c = self.cursor;
        let (a, mut b) = (c.min(m.to), c.max(m.to));
        let mut line = m.line;
        if !line && m.incl {
            b = self.fwd(b).filter(|x| x.line == b.line).unwrap_or(b);
        } else if !line && b.col == 0 && b.line > a.line {
            // exclusive motion ending at column 0: stop at the end of the previous line (:help exclusive)
            b = Pos { line: b.line - 1, col: self.ll(b.line - 1) };
            line = a.col <= self.first_nb(a.line).col;
        }
        let r = if line { self.lines(a.line, b.line) } else { Range { a, b, line } };
        self.apply(r, op, Some(c), black, clip);
    }

    /// Applies operator `op` to `r`. On whole lines, `y`, `gu gU g~` and `gc` keep the column of `orig`, where the cursor was.
    pub(super) fn apply(&mut self, r: Range, op: &str, orig: Option<Pos>, black: bool, clip: &mut dyn Clip) {
        let orig_col = orig.map_or(0, |o| o.col);
        match op {
            "y" => {
                self.yank(&r, black, clip);
                let stays = r.line && orig.is_some_and(|o| o.line == r.a.line);
                self.cursor = if stays { Pos { line: r.a.line, col: orig_col } } else { r.a };
                self.clamp_normal();
            }
            "d" => {
                self.yank(&r, black, clip);
                self.delete_range(&r);
                self.want = None;
                self.clamp_normal();
            }
            "c" => {
                self.yank(&r, black, clip);
                // whole lines leave one line with the indentation of the first
                let keep = if r.line { self.indent_of(r.a.line) } else { String::new() };
                self.edit(r.a, r.b, &keep);
                self.cursor = Pos { line: r.a.line, col: r.a.col + keep.len() };
                self.want = None;
                self.enter_insert();
            }
            "<" | ">" => {
                for l in r.a.line..=r.b.line {
                    self.shift_line(l, op == ">");
                }
                self.cursor = self.first_nb(r.a.line);
            }
            "gu" => self.change_case(&r, orig_col, |s| s.to_lowercase()),
            "gU" => self.change_case(&r, orig_col, |s| s.to_uppercase()),
            "g~" => self.change_case(&r, orig_col, swap_case),
            "gc" => {
                self.toggle_comment(r.a.line, r.b.line);
                self.cursor = Pos { line: r.a.line, col: orig_col };
                self.clamp_normal();
            }
            _ => {}
        }
        self.anchor = None;
    }

    fn delete_range(&mut self, r: &Range) {
        if !r.line {
            self.edit(r.a, r.b, "");
            self.cursor = r.a;
            return;
        }
        // take the line break after the lines, or the one before them at the end of the file
        let (a, b) = if r.b.line + 1 < self.nlines() {
            (r.a, Pos { line: r.b.line + 1, col: 0 })
        } else if r.a.line > 0 {
            (Pos { line: r.a.line - 1, col: self.ll(r.a.line - 1) }, r.b)
        } else {
            (r.a, r.b)
        };
        self.edit(a, b, "");
        self.cursor = self.first_nb(r.a.line.min(self.nlines() - 1));
    }

    fn shift_line(&mut self, l: usize, right: bool) {
        let t = &self.buf.lines[l].text;
        let start = Pos { line: l, col: 0 };
        if t.is_empty() {
            return;
        }
        if right {
            self.edit(start, start, &" ".repeat(TAB_WIDTH));
        } else {
            let k = if t.starts_with('\t') { 1 } else { run_end(t, 0, |c| c == ' ').min(TAB_WIDTH) };
            self.edit(start, Pos { line: l, col: k }, "");
        }
    }

    fn change_case(&mut self, r: &Range, orig_col: usize, f: impl Fn(&str) -> String) {
        if !r.line {
            let new = f(&self.buf.slice(r.a, r.b));
            self.edit(r.a, r.b, &new);
            self.cursor = r.a;
            return;
        }
        for l in r.a.line..=r.b.line {
            let new = f(&self.buf.lines[l].text);
            self.set_line(l, &new);
        }
        self.cursor = Pos { line: r.a.line, col: orig_col };
    }

    /// `gc`: uncomments the lines if all of them are comments, else comments them.
    fn toggle_comment(&mut self, a: usize, b: usize) {
        let (pre, post) = comment_of(&self.path);
        let lines: Vec<usize> = (a..=b).filter(|l| !self.buf.lines[*l].text.trim().is_empty()).collect();
        let all = lines.iter().all(|l| self.buf.lines[*l].text.trim_start().starts_with(pre));
        let min_ind = lines.iter().map(|l| self.indent_of(*l).len()).min().unwrap_or(0);
        for l in lines {
            if all {
                self.uncomment_line(l, pre, post);
            } else {
                self.comment_line(l, min_ind, pre, post);
            }
        }
    }

    fn comment_line(&mut self, l: usize, col: usize, pre: &str, post: &str) {
        let at = Pos { line: l, col };
        self.edit(at, at, &format!("{pre} "));
        if !post.is_empty() {
            let end = Pos { line: l, col: self.ll(l) };
            self.edit(end, end, &format!(" {post}"));
        }
    }

    fn uncomment_line(&mut self, l: usize, pre: &str, post: &str) {
        let ind = self.indent_of(l).len();
        let mut end = ind + pre.len();
        if self.buf.lines[l].text[end..].starts_with(' ') {
            end += 1;
        }
        self.edit(Pos { line: l, col: ind }, Pos { line: l, col: end }, "");
        if post.is_empty() {
            return;
        }
        let t = &self.buf.lines[l].text;
        if let Some(s) = t.trim_end().strip_suffix(post) {
            let (from, to) = (s.trim_end().len(), t.len());
            self.edit(Pos { line: l, col: from }, Pos { line: l, col: to }, "");
        }
    }

    /// Replaces the text of line `l`.
    pub(super) fn set_line(&mut self, l: usize, new: &str) {
        self.edit(Pos { line: l, col: 0 }, Pos { line: l, col: self.ll(l) }, new);
    }

    pub(super) fn yank(&mut self, r: &Range, black: bool, clip: &mut dyn Clip) {
        if black {
            return;
        }
        let (text, line) = (self.buf.slice(r.a, r.b), r.line);
        let clipped = if line { format!("{text}\n") } else { text.clone() };
        self.vim.reg = text;
        self.vim.reg_line = line;
        self.vim.reg_clip = clipped.clone();
        clip.write(clipped);
    }

    /// Register contents `(text, linewise)`: the system clipboard, using our own linewise flag when it is still ours.
    pub(super) fn reg_get(&self, clip: &mut dyn Clip) -> Option<(String, bool)> {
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

    pub(super) fn put(&mut self, text: &str, line: bool, after: bool, n: usize) {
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
            let at = if after { Pos { line: c.line, col: c.col + self.char_len(c) } } else { c };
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

    pub(super) fn join(&mut self, n: usize, spaces: bool) {
        for _ in 0..n {
            let l = self.cursor.line;
            if l + 1 >= self.nlines() {
                break;
            }
            let end = Pos { line: l, col: self.ll(l) };
            let next = self.buf.lines[l + 1].text.clone();
            let joined = if spaces { next.trim_start() } else { &next };
            let t = &self.buf.lines[l].text;
            let needs_space = spaces && !t.is_empty() && !t.ends_with(' ') && !joined.is_empty() && !joined.starts_with(')');
            let sep = if needs_space { " " } else { "" };
            self.edit(end, Pos { line: l + 1, col: next.len() }, &format!("{sep}{joined}"));
            self.cursor = end;
        }
    }

    pub(super) fn move_line(&mut self, down: bool) {
        let l = self.cursor.line;
        let n = self.nlines();
        if (down && l + 1 >= n) || (!down && l == 0) {
            return;
        }
        let to = if down { l + 1 } else { l - 1 };
        let (a, b) = (l.min(to), l.max(to));
        let swapped = format!("{}\n{}", self.buf.lines[b].text, self.buf.lines[a].text);
        self.edit(Pos { line: a, col: 0 }, Pos { line: b, col: self.ll(b) }, &swapped);
        self.cursor = Pos { line: to, col: self.cursor.col.min(self.ll(to)) };
    }

    pub(super) fn vim_undo(&mut self, undo: bool) {
        // group and place of the next change to undo or redo
        let next = |s: &Self| if undo { s.undo.last() } else { s.redo.last() }.map(|e| (e.group, e.at));
        let Some((group, mut at)) = next(self) else {
            self.vim.msg = if undo { "Already at oldest change" } else { "Already at newest change" }.into();
            return;
        };
        while let Some((_, a)) = next(self).filter(|(g, _)| *g == group) {
            at = at.min(a);
            self.undo_redo(undo);
        }
        let line = at.line.min(self.nlines() - 1);
        self.cursor = Pos { line, col: at.col.min(self.ll(line)) };
        self.anchor = None;
        self.clamp_normal();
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
