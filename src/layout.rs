//! Rich-layout rules: turn buffer lines into display styling (font scale, per-span font/weight/color,
//! inline-image lines). Pure functions over `Line`s so new formats can be added beside `markdown`;
//! the editor re-runs the active rule after every edit and renders from the resulting fields only.
use std::ops::Range;

pub const CODE_COLOR: u32 = 0xce9178;
pub const HEAD_COLOR: u32 = 0x9cdcfe;
pub const MARK_COLOR: u32 = 0x6e7681;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Face {
    Mono,
    Prose,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanStyle {
    pub face: Face,
    pub bold: bool,
    pub color: Option<u32>,
}

/// A styled byte range of a line. Spans of a styled line tile its text; an empty list means "all mono, default color".
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: SpanStyle,
}

/// What a line shows when the cursor is elsewhere.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Kind {
    #[default]
    Text,
    /// Whole line is `![alt](path)`; drawn as the image unless the cursor is on it.
    Image(String),
}

/// Display attributes of one line, derived from its text (never stored in the file).
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub scale: f32,
    pub spans: Vec<Span>,
    pub kind: Kind,
}

impl Default for Style {
    fn default() -> Style {
        Style { scale: 1.0, spans: vec![], kind: Kind::Text }
    }
}

const PROSE: SpanStyle = SpanStyle { face: Face::Prose, bold: false, color: None };

fn push(spans: &mut Vec<Span>, range: Range<usize>, style: SpanStyle) {
    if !range.is_empty() {
        spans.push(Span { range, style });
    }
}

/// Styles every line as Markdown: ATX headings (larger, bold), fenced code (mono), inline `code` (mono),
/// prose in a proportional face, and lines that are exactly `![alt](path)` as image lines.
pub fn markdown<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<Style> {
    let mut fence = false;
    lines
        .map(|t| {
            if t.trim_start().starts_with("```") {
                fence = !fence;
                let s = SpanStyle { face: Face::Mono, bold: false, color: Some(MARK_COLOR) };
                return Style { scale: 1.0, spans: if t.is_empty() { vec![] } else { vec![Span { range: 0..t.len(), style: s }] }, kind: Kind::Text };
            }
            if fence {
                let s = SpanStyle { face: Face::Mono, bold: false, color: Some(CODE_COLOR) };
                return Style { scale: 1.0, spans: if t.is_empty() { vec![] } else { vec![Span { range: 0..t.len(), style: s }] }, kind: Kind::Text };
            }
            if let Some(path) = image_path(t) {
                return Style { scale: 1.0, spans: vec![Span { range: 0..t.len(), style: PROSE }], kind: Kind::Image(path.to_string()) };
            }
            let level = t.bytes().take_while(|b| *b == b'#').count();
            let (scale, base, start) = if (1..=6).contains(&level) && t[level..].starts_with(' ') {
                let sc = [2.0, 1.7, 1.45, 1.25, 1.1, 1.0][level - 1];
                let mut spans = vec![];
                push(&mut spans, 0..level + 1, SpanStyle { face: Face::Prose, bold: true, color: Some(MARK_COLOR) });
                (sc, SpanStyle { face: Face::Prose, bold: true, color: Some(HEAD_COLOR) }, Some(spans))
            } else {
                (1.0, PROSE, None)
            };
            let mut spans = start.unwrap_or_default();
            let mut at = spans.last().map_or(0, |s| s.range.end);
            let body = &t[at..];
            let mut rest = body;
            // inline code: `...` pairs on one line
            while let Some(i) = rest.find('`') {
                let Some(j) = rest[i + 1..].find('`') else { break };
                let (a, b) = (at + i, at + i + 1 + j + 1);
                push(&mut spans, at..a, base);
                push(&mut spans, a..b, SpanStyle { face: Face::Mono, bold: false, color: Some(CODE_COLOR) });
                at = b;
                rest = &t[at..];
            }
            push(&mut spans, at..t.len(), base);
            Style { scale, spans, kind: Kind::Text }
        })
        .collect()
}

fn image_path(t: &str) -> Option<&str> {
    let t = t.trim();
    let inner = t.strip_prefix("![")?.strip_suffix(')')?;
    let (alt, path) = inner.split_once("](")?;
    (!alt.contains(']') && !path.is_empty() && !path.contains(')')).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_code_images() {
        let s = markdown("# Title\nsome `code` here\n![x](a.png)\n```\n# not heading\n```".lines());
        assert_eq!(s[0].scale, 2.0);
        assert_eq!(s[1].spans.iter().filter(|s| s.style.face == Face::Mono).count(), 1);
        assert_eq!(s[2].kind, Kind::Image("a.png".into()));
        assert_eq!(s[4].scale, 1.0);
        assert_eq!(s[4].spans[0].style.face, Face::Mono);
    }
}
