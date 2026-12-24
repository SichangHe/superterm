//! The `:`, `/` and `?` command line and the `:` commands.
use super::*;

impl Tab {
    pub(super) fn cmd_key(&mut self, tok: &str, kind: char) -> Act {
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
                let sel = self.anchor.is_some().then(|| self.visual_range());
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
        Act::None
    }

    /// A line number, `.` or `$` at the start of `s`, and what follows it.
    fn ex_address<'a>(&self, s: &'a str) -> Option<(usize, &'a str)> {
        let last = self.nlines() - 1;
        if let Some(r) = s.strip_prefix('.') {
            return Some((self.cursor.line, r));
        }
        if let Some(r) = s.strip_prefix('$') {
            return Some((last, r));
        }
        let end = run_end(s, 0, |c| c.is_ascii_digit());
        (end > 0).then(|| (s[..end].parse::<usize>().unwrap_or(1).saturating_sub(1).min(last), &s[end..]))
    }

    /// The lines a `:` command names (first and last), if any, and the command itself.
    fn ex_range<'a>(&self, s: &'a str) -> (Option<(usize, usize)>, &'a str) {
        if let Some(r) = s.strip_prefix("'<,'>") {
            return (None, r);
        }
        if let Some(r) = s.strip_prefix('%') {
            return (Some((0, self.nlines() - 1)), r);
        }
        let Some((a, s)) = self.ex_address(s) else { return (None, s) };
        let (b, s) = match s.strip_prefix(',') {
            Some(r) => self.ex_address(r).unwrap_or((a, r)),
            None => (a, s),
        };
        (Some((a.min(b), a.max(b))), s)
    }

    /// Runs a `:` command; `vis` are the first and last line that were selected.
    fn ex(&mut self, line: &str, vis: Option<(usize, usize)>) -> Act {
        let cur = self.cursor.line;
        let (range, s) = self.ex_range(line.trim_start_matches([' ', ':']));
        let range = range.or(vis);
        let s = s.trim();
        // the name is all letters, or one other character
        let (cmd, arg) = match s.find(|c: char| !c.is_alphabetic()) {
            Some(0) => s.split_at(s.chars().next().map_or(0, char::len_utf8)),
            Some(i) => s.split_at(i),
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
                return if self.write_msg() { Act::Quit(true) } else { Act::None };
            }
            "q" | "quit" | "close" | "bd" | "bdelete" | "bw" | "bwipeout" | "clo" | "qa" | "qall" | "quita" | "quitall" | "only" => return Act::Quit(bang),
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
                let (a, b) = range.unwrap_or((cur, cur));
                self.apply(self.lines(a, b), "d", None, false, &mut NoClip);
            }
            "s" | "substitute" => self.substitute(arg, range.unwrap_or((cur, cur))),
            "j" | "join" => {
                let (a, b) = range.unwrap_or((cur, (cur + 1).min(self.nlines() - 1)));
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
                self.set_line(l, &new);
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
