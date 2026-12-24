//! The `:`, `/` and `?` command line and the `:` commands.
use super::*;

impl Tab {
    pub(super) fn cmd_key(&mut self, tok: &str, kind: char, clip: &mut dyn Clip) -> Act {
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

    pub(super) fn write_msg(&mut self) -> bool {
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
}

struct NoClip;
impl Clip for NoClip {
    fn read(&mut self) -> Option<String> {
        None
    }
    fn write(&mut self, _: String) {}
}
