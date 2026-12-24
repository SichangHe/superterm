//! Text objects: `iw`, `a"`, `i(`, `ap`, ...
use super::*;

impl Tab {
    pub(super) fn text_object(&self, k: &str, o: &str) -> Option<Range> {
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
