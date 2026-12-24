//! Normal and visual mode commands.
use super::*;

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

    pub(super) fn visual_range(&self) -> Range {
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
}
