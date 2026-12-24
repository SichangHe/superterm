//! Where a motion such as `w`, `3j`, `%` or `fx` leads, and `/` search.
use super::*;

impl Tab {
    pub(super) fn motion(&mut self, t: &str, p: &[String], i: &mut usize, count: Option<usize>, op: bool) -> M {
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

    /// `cw` behaves like `ce` (does not eat the whitespace after the word).
    pub(super) fn cw_motion(&self, c: Pos, n: usize, big: bool, m: Mo) -> Mo {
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

    pub(super) fn search_next(&mut self, reverse: bool, count: usize) -> bool {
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
}

fn c_line(t: &Tab) -> usize {
    t.cursor.line
}
