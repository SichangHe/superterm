//! Operators (`d c y < > gu gU g~ gc`) on a range, the register, and the other changes: put, join, move, undo.
use super::*;

impl Tab {
    /// Runs `op` over motion `mo` repeated `n` times from the cursor (for `x`, `X`, `s`).
    pub(super) fn op_motion(&mut self, op: &str, mo: &str, n: usize, black: bool, clip: &mut dyn Clip) {
        let p = [mo.to_string()];
        let mut i = 1;
        if let M::Ok(m) = self.motion(mo, &p, &mut i, Some(n), true) {
            self.finish_op(op, m, None, black, clip);
        }
    }

    pub(super) fn exec_op(&mut self, op: &str, p: &[String], mut i: usize, count: Option<usize>, black: bool, clip: &mut dyn Clip) -> Res {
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
    pub(super) fn apply(&mut self, r: Range, op: &str, orig: Option<Pos>, black: bool, clip: &mut dyn Clip) {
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

    pub(super) fn put(&mut self, text: &str, line: bool, after: bool, n: usize, _vis_line: bool, _eol: bool) {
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

    pub(super) fn join(&mut self, n: usize, spaces: bool) {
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

    pub(super) fn move_line(&mut self, down: bool) {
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

    pub(super) fn vim_undo(&mut self, undo: bool) {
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
