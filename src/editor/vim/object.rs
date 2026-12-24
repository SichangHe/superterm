//! Text objects: `iw`, `a"`, `i(`, `ap`, ...
use super::*;

impl Tab {
    pub(super) fn text_object(&self, k: &str, o: &str) -> Option<Range> {
        let inner = k == "i";
        match o {
            "w" | "W" => self.word_object(inner, o == "W"),
            "\"" | "'" | "`" => self.quote_object(inner, o.chars().next()?),
            "(" | ")" | "b" => self.bracket_object(inner, '(', ')'),
            "[" | "]" => self.bracket_object(inner, '[', ']'),
            "{" | "}" | "B" => self.bracket_object(inner, '{', '}'),
            "<" | ">" => self.bracket_object(inner, '<', '>'),
            "p" => Some(self.paragraph_object(inner)),
            _ => None,
        }
    }

    /// The part `a..b` of the cursor line.
    fn in_line(&self, a: usize, b: usize) -> Range {
        let line = self.cursor.line;
        Range { a: Pos { line, col: a }, b: Pos { line, col: b }, line: false }
    }

    fn word_object(&self, inner: bool, big: bool) -> Option<Range> {
        let col = self.cursor.col;
        let t = &self.buf.lines[self.cursor.line].text;
        let kind = |x: char| cls(x, big);
        let k0 = kind(t[col..].chars().next()?);
        let mut a = run_start(t, col, |x| kind(x) == k0);
        let mut b = run_end(t, col, |x| kind(x) == k0);
        if !inner && k0 == 1 {
            b = run_end(t, b, |x| kind(x) != 1);
        } else if !inner {
            // the space after the word, or before it if there is none after
            let word_end = b;
            b = run_end(t, b, |x| kind(x) == 1);
            if b == word_end {
                a = run_start(t, a, |x| kind(x) == 1);
            }
        }
        Some(self.in_line(a, b))
    }

    fn quote_object(&self, inner: bool, q: char) -> Option<Range> {
        let col = self.cursor.col;
        let t = &self.buf.lines[self.cursor.line].text;
        let at: Vec<usize> = t.match_indices(q).map(|(i, _)| i).collect();
        // the pair around the cursor, else the next pair
        let mut pairs = at.chunks_exact(2).map(|w| (w[0], w[1]));
        let (a, end) = pairs.clone().find(|(s, e)| (*s..=*e).contains(&col)).or_else(|| pairs.find(|(s, _)| *s >= col))?;
        if inner {
            return Some(self.in_line(a + 1, end));
        }
        let b = run_end(t, end + 1, |x| x == ' ');
        Some(self.in_line(if b == end + 1 { run_start(t, a, |x| x == ' ') } else { a }, b))
    }

    fn bracket_object(&self, inner: bool, open: char, close: char) -> Option<Range> {
        let start = self.unmatched_open(open, close)?;
        let end = self.partner(start, open, close, true)?;
        if !inner {
            return Some(Range { a: start, b: self.fwd(end)?, line: false });
        }
        let mut a = self.fwd(start)?;
        if a.line < end.line && a.col == self.ll(a.line) {
            // `i{` over a multi-line block: whole lines inside
            if self.buf.lines[end.line].text[..end.col].trim().is_empty() {
                return (a.line + 1 < end.line).then(|| self.lines(a.line + 1, end.line - 1));
            }
            a = Pos { line: a.line + 1, col: 0 };
        }
        Some(Range { a, b: end, line: false })
    }

    /// Searches backwards from the cursor for the bracket that is still open there.
    fn unmatched_open(&self, open: char, close: char) -> Option<Pos> {
        let mut q = self.cursor;
        let mut depth = 0;
        loop {
            match self.ch_at(q) {
                Some(x) if x == close && q != self.cursor => depth += 1,
                Some(x) if x == open && depth == 0 => return Some(q),
                Some(x) if x == open => depth -= 1,
                _ => {}
            }
            q = self.back(q)?;
        }
    }

    fn paragraph_object(&self, inner: bool) -> Range {
        let blank = |l: usize| self.buf.lines[l].text.trim().is_empty();
        // first and last line of the block of blank (or not blank) lines that `l` is in
        let first = |mut l: usize| {
            while l > 0 && blank(l - 1) == blank(l) {
                l -= 1;
            }
            l
        };
        let last = |mut l: usize| {
            while l + 1 < self.nlines() && blank(l + 1) == blank(l) {
                l += 1;
            }
            l
        };
        let (mut a, mut b) = (first(self.cursor.line), last(self.cursor.line));
        if !inner {
            if b + 1 < self.nlines() {
                b = last(b + 1);
            } else if a > 0 {
                a = first(a - 1);
            }
        }
        self.lines(a, b)
    }
}
