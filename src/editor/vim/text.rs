//! Reading the buffer: characters, words, lines and indentation around a position.
use super::*;

pub(super) fn cls(c: char, big: bool) -> u8 {
    if c == '\n' || c == ' ' || c == '\t' {
        1
    } else if big || is_word(c) {
        2
    } else {
        3
    }
}

pub(super) fn swap_case(s: &str) -> String {
    s.chars().map(|c| if c.is_uppercase() { c.to_lowercase().next().unwrap_or(c) } else { c.to_uppercase().next().unwrap_or(c) }).collect()
}

/// Start of the run of characters before `at` that all fit.
pub(super) fn run_start(t: &str, at: usize, fits: impl Fn(char) -> bool) -> usize {
    t[..at].trim_end_matches(fits).len()
}

/// End of the run of characters from `at` on that all fit.
pub(super) fn run_end(t: &str, at: usize, fits: impl Fn(char) -> bool) -> usize {
    t.len() - t[at..].trim_start_matches(fits).len()
}

impl Tab {
    pub(super) fn ll(&self, l: usize) -> usize {
        self.buf.lines[l].text.len()
    }

    pub(super) fn nlines(&self) -> usize {
        self.buf.lines.len()
    }

    /// Whole lines `a..=b`.
    pub(super) fn lines(&self, a: usize, b: usize) -> Range {
        Range { a: Pos { line: a, col: 0 }, b: Pos { line: b, col: self.ll(b) }, line: true }
    }

    /// The last of `n` lines from the cursor line on.
    pub(super) fn line_down(&self, n: usize) -> usize {
        (self.cursor.line + n - 1).min(self.nlines() - 1)
    }

    /// Bytes of the character at `p`, 0 at the end of the line.
    pub(super) fn char_len(&self, p: Pos) -> usize {
        self.buf.lines[p.line].text[p.col..].chars().next().map_or(0, |c| c.len_utf8())
    }

    /// `n` characters right of `p`, at most the end of the line.
    pub(super) fn chars_right(&self, p: Pos, n: usize) -> Pos {
        let t = &self.buf.lines[p.line].text;
        Pos { line: p.line, col: t[p.col..].char_indices().nth(n).map_or(t.len(), |(i, _)| p.col + i) }
    }

    pub(super) fn first_nb(&self, l: usize) -> Pos {
        let t = &self.buf.lines[l].text;
        Pos { line: l, col: t.len() - t.trim_start().len() }
    }

    pub(super) fn last_col(&self, l: usize) -> usize {
        self.buf.lines[l].text.char_indices().next_back().map_or(0, |(i, _)| i)
    }

    pub(super) fn indent_of(&self, l: usize) -> String {
        self.buf.lines[l].text.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    pub(super) fn ch_at(&self, p: Pos) -> Option<char> {
        match self.buf.lines[p.line].text[p.col..].chars().next() {
            Some(c) => Some(c),
            None if p.line + 1 < self.nlines() => Some('\n'),
            None => None,
        }
    }

    pub(super) fn fwd(&self, p: Pos) -> Option<Pos> {
        let t = &self.buf.lines[p.line].text;
        match t[p.col..].chars().next() {
            Some(c) => Some(Pos { line: p.line, col: p.col + c.len_utf8() }),
            None if p.line + 1 < self.nlines() => Some(Pos { line: p.line + 1, col: 0 }),
            None => None,
        }
    }

    pub(super) fn back(&self, p: Pos) -> Option<Pos> {
        match self.buf.lines[p.line].text[..p.col].chars().next_back() {
            Some(c) => Some(Pos { line: p.line, col: p.col - c.len_utf8() }),
            None if p.line > 0 => Some(Pos { line: p.line - 1, col: self.ll(p.line - 1) }),
            None => None,
        }
    }

    pub(super) fn cls_at(&self, p: Pos, big: bool) -> u8 {
        self.ch_at(p).map_or(1, |c| cls(c, big))
    }

    pub(super) fn empty_line(&self, p: Pos) -> bool {
        self.ll(p.line) == 0
    }

    pub(super) fn word_under(&self) -> Option<String> {
        let t = &self.buf.lines[self.cursor.line].text;
        let c = t[self.cursor.col..].char_indices().find(|(_, c)| is_word(*c)).map(|(i, _)| self.cursor.col + i)?;
        Some(t[run_start(t, c, is_word)..run_end(t, c, is_word)].to_string())
    }
}
