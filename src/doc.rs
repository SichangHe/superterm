//! Document model: Markdown or HTML source -> flat list of `Block`s for `docview` to draw. Pure, no IO.
//!
//! Markdown is first turned into HTML, so both formats share one path. There is no script or CSS engine:
//! `<script>` and other active elements are dropped here, so a document is only data.
use html5ever::{parse_document, tendril::TendrilSink, tree_builder::TreeBuilderOpts, ParseOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use pulldown_cmark::{Event, Options, Parser};
use std::{collections::HashMap, hash::{BuildHasher, Hasher, RandomState}, ops::Range};

/// Checkbox glyphs; same byte length, so a toggle keeps every span range valid.
pub const BOX_OFF: &str = "\u{2610}";
pub const BOX_ON: &str = "\u{2611}";
/// Elements nested deeper are dropped, which bounds the recursion on hostile input.
const MAX_DEPTH: usize = 200;
/// Further cells of a table row are dropped, which bounds the work of drawing one row.
const MAX_COLS: usize = 64;
/// Elements that carry no readable content or would be active in a browser.
const SKIPPED: [&str; 12] = ["script", "style", "head", "template", "iframe", "object", "embed", "svg", "canvas", "audio", "video", "select"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    /// Index into `Doc::links`.
    pub link: Option<usize>,
    /// Index into `Doc::checks`.
    pub check: Option<usize>,
}

/// Text with styled byte ranges that tile it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rich {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
}

impl Rich {
    fn push(&mut self, s: &str, style: Style) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        match self.spans.last_mut() {
            Some((r, st)) if *st == style => r.end = self.text.len(),
            _ => self.spans.push((start..self.text.len(), style)),
        }
    }

    fn trim_end(&mut self) {
        let n = self.text.trim_end().len();
        self.text.truncate(n);
        self.spans.retain(|(r, _)| r.start < n);
        if let Some((r, _)) = self.spans.last_mut() {
            r.end = r.end.min(n);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// `level`: heading level 1..=6, or 0 for prose.
    Text { rich: Rich, level: u8 },
    Pre(Rich),
    Image { src: String, alt: String, link: Option<usize> },
    /// One table row; `last` closes the table.
    Row { cells: Vec<Rich>, n_cols: usize, head: bool, last: bool },
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub indent: usize,
    pub quote: bool,
    /// List bullet or number, on the first block of an item.
    pub marker: Option<String>,
    pub body: Body,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub on: bool,
    /// Byte offset of the character between the brackets of `[ ]` in the Markdown source; `None` for HTML inputs.
    pub src: Option<usize>,
}

#[derive(Debug, Default)]
pub struct Doc {
    pub title: Option<String>,
    pub blocks: Vec<Block>,
    pub links: Vec<String>,
    pub checks: Vec<Check>,
    /// Element ids and heading slugs -> block index.
    pub anchors: HashMap<String, usize>,
}

/// Where a clicked link leads.
#[derive(Debug, PartialEq)]
pub enum Target {
    /// Handed to the system browser or mail program.
    Web(String),
    /// A path as written (relative to the document), and an anchor in it. An empty path is the document itself.
    Local { path: String, anchor: String },
    Refused,
}

/// Classifies a link; only web, mail and local file links are followed (no `javascript:`, `data:` or app schemes).
pub fn target(href: &str) -> Target {
    let href = href.trim();
    if href.chars().any(char::is_control) {
        return Target::Refused;
    }
    let scheme = href.split_once(':').map(|(s, _)| s).filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    let local = match scheme.map(str::to_ascii_lowercase).as_deref() {
        Some("http" | "https" | "mailto") => return Target::Web(href.into()),
        Some("file") => match href[5..].strip_prefix("//") {
            Some(p) if p.starts_with('/') => p,
            _ => return Target::Refused,
        },
        Some(_) => return Target::Refused,
        None if href.starts_with("//") => return Target::Web(format!("https:{href}")),
        None => href,
    };
    let (path, anchor) = local.split_once('#').unwrap_or((local, ""));
    let path = path.split_once('?').map_or(path, |(p, _)| p);
    Target::Local { path: percent_decode(path), anchor: percent_decode(anchor) }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |k: usize| b.get(i + k).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(1), hex(2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn markdown(src: &str) -> Doc {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut tasks = vec![];
    // random, so that raw HTML in the document cannot pose as one of its task marks
    let task_attr = format!("data-task-{:x}", RandomState::new().build_hasher().finish());
    let events = Parser::new_ext(src, opts).into_offset_iter().map(|(ev, range)| match ev {
        Event::TaskListMarker(on) => {
            tasks.push(range.start + 1);
            Event::InlineHtml(format!("<input type=checkbox {task_attr}={}{}>", tasks.len() - 1, if on { " checked" } else { "" }).into())
        }
        ev => ev,
    });
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, events);
    build(&out, tasks, task_attr)
}

pub fn html(src: &str) -> Doc {
    build(src, vec![], String::new())
}

fn build(src: &str, tasks: Vec<usize>, task_attr: String) -> Doc {
    let opts = ParseOpts { tree_builder: TreeBuilderOpts { scripting_enabled: false, ..Default::default() }, ..Default::default() };
    let dom = parse_document(RcDom::default(), opts).one(src);
    let mut b = Builder { tasks, task_attr, ..Default::default() };
    b.walk(&dom.document, &Ctx::default());
    b.flush(&Ctx::default(), 0);
    b.doc
}

/// Inherited state while walking down the element tree.
#[derive(Clone, Default)]
struct Ctx {
    depth: usize,
    indent: usize,
    quote: bool,
    pre: bool,
    /// Inside a table cell, where nested blocks become line breaks.
    cell: bool,
    style: Style,
}

#[derive(Default)]
struct Builder {
    doc: Doc,
    cur: Rich,
    marker: Option<String>,
    /// Ids waiting for the next block.
    ids: Vec<String>,
    /// Source offsets of the task marks, which `task_attr` attributes index.
    tasks: Vec<usize>,
    task_attr: String,
    /// Slug -> how many headings had it.
    slugs: HashMap<String, usize>,
}

fn attr(node: &Handle, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else { return None };
    attrs.borrow().iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string())
}

fn tag(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

fn text_of(node: &Handle) -> String {
    node.children
        .borrow()
        .iter()
        .filter_map(|c| match &c.data {
            NodeData::Text { contents } => Some(contents.borrow().to_string()),
            _ => None,
        })
        .collect()
}

/// GitHub-style heading anchor.
fn slug(text: &str) -> String {
    text.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).map(|c| if c == ' ' { '-' } else { c }).collect()
}

impl Builder {
    fn emit(&mut self, cx: &Ctx, body: Body) {
        for id in self.ids.drain(..) {
            self.doc.anchors.entry(id).or_insert(self.doc.blocks.len());
        }
        self.doc.blocks.push(Block { indent: cx.indent, quote: cx.quote, marker: self.marker.take(), body });
    }

    /// Ends the current run of inline text.
    fn flush(&mut self, cx: &Ctx, level: u8) {
        if cx.cell {
            if !self.cur.text.is_empty() && !self.cur.text.ends_with('\n') {
                self.cur.push("\n", Style::default());
            }
            return;
        }
        let mut rich = std::mem::take(&mut self.cur);
        rich.trim_end();
        if rich.text.is_empty() {
            return;
        }
        if level > 0 {
            let base = slug(&rich.text);
            let n = self.slugs.entry(base.clone()).or_default();
            self.ids.push(if *n == 0 { base } else { format!("{base}-{n}") });
            *n += 1;
        }
        if rich.text.starts_with([BOX_OFF, BOX_ON].map(|s| s.chars().next().unwrap_or_default())) {
            self.marker = None; // the box replaces the bullet
        }
        self.emit(cx, if cx.pre { Body::Pre(rich) } else { Body::Text { rich, level } });
    }

    fn text(&mut self, s: &str, cx: &Ctx) {
        if cx.pre {
            return self.cur.push(s, cx.style);
        }
        let mut out = String::new();
        for c in s.chars() {
            if !matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                out.push(c);
            } else if !(if out.is_empty() { &self.cur.text } else { &out }).ends_with([' ', '\n']) && !(out.is_empty() && self.cur.text.is_empty()) {
                out.push(' ');
            }
        }
        self.cur.push(&out, cx.style);
    }

    fn children(&mut self, node: &Handle, cx: &Ctx) {
        for c in node.children.borrow().iter() {
            self.walk(c, cx);
        }
    }

    /// Children as their own block(s).
    fn block(&mut self, node: &Handle, outer: &Ctx, inner: &Ctx, level: u8) {
        self.flush(outer, 0);
        self.children(node, inner);
        self.flush(inner, level);
    }

    fn walk(&mut self, node: &Handle, cx: &Ctx) {
        if let NodeData::Text { contents } = &node.data {
            return self.text(&contents.borrow(), cx);
        }
        if cx.depth > MAX_DEPTH {
            return;
        }
        let mut sub = Ctx { depth: cx.depth + 1, ..cx.clone() };
        let name = tag(node);
        if name == "head" {
            let title = node.children.borrow().iter().find(|c| tag(c) == "title").map(|t| text_of(t).trim().to_string());
            self.doc.title = title.filter(|t| !t.is_empty());
        }
        if SKIPPED.contains(&name) || attr(node, "hidden").is_some() {
            return;
        }
        let id = attr(node, "id").or_else(|| attr(node, "name").filter(|_| name == "a"));
        match name {
            "b" | "strong" | "th" | "dt" | "summary" => sub.style.bold = true,
            "i" | "em" | "cite" | "var" | "dfn" => sub.style.italic = true,
            "code" | "kbd" | "samp" | "tt" => sub.style.code = true,
            "s" | "del" | "strike" => sub.style.strike = true,
            _ => {}
        }
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(cx, 0);
                self.ids.extend(id);
                self.block(node, cx, &sub, name.as_bytes()[1] - b'0');
            }
            "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "nav" | "aside" | "figure" | "figcaption" | "address" | "details" | "summary" | "dl" | "dt"
            | "form" | "fieldset" | "legend" | "body" | "caption" | "center" => {
                self.flush(cx, 0);
                self.ids.extend(id);
                self.block(node, cx, &sub, 0);
            }
            "blockquote" | "dd" => {
                self.flush(cx, 0);
                self.ids.extend(id);
                sub.quote |= name == "blockquote";
                sub.indent += 1;
                self.block(node, cx, &sub, 0);
            }
            "pre" => {
                self.flush(cx, 0);
                self.ids.extend(id);
                sub.pre = true;
                sub.style.code = true;
                self.block(node, cx, &sub, 0);
            }
            "ul" | "ol" | "menu" => {
                self.flush(cx, 0);
                self.ids.extend(id);
                sub.indent += 1;
                let mut n: i64 = attr(node, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
                for c in node.children.borrow().iter() {
                    if tag(c) == "li" {
                        self.marker = Some(if name == "ol" { format!("{n}.") } else { "\u{2022}".into() });
                        n = n.saturating_add(1);
                    }
                    self.walk(c, &sub);
                }
                self.flush(&sub, 0);
                self.marker = None;
            }
            "li" => {
                // the marker belongs to this item, so end the previous text without spending it
                let marker = self.marker.take();
                self.flush(cx, 0);
                self.marker = marker;
                self.ids.extend(id);
                self.block(node, cx, &sub, 0);
            }
            "table" if !cx.cell => {
                self.flush(cx, 0);
                let mut ids = std::mem::take(&mut self.ids);
                ids.extend(id);
                let mut rows = vec![];
                self.rows(node, &Ctx { cell: true, ..sub }, &mut rows);
                let n_cols = rows.iter().map(|(_, _, r)| r.len()).max().unwrap_or(0);
                let n_rows = rows.len();
                self.ids.splice(..0, ids);
                for (i, (ids, head, cells)) in rows.into_iter().enumerate() {
                    self.ids.extend(ids);
                    self.emit(cx, Body::Row { cells, n_cols, head, last: i + 1 == n_rows });
                }
            }
            "td" | "th" => {
                // only reached for tables inside a cell, which are flattened
                self.children(node, &sub);
                self.text(" ", cx);
            }
            "tr" => self.block(node, cx, &sub, 0),
            "hr" => {
                self.flush(cx, 0);
                if !cx.cell {
                    self.emit(cx, Body::Rule);
                }
            }
            "br" => self.cur.push("\n", cx.style),
            "img" => {
                let (src, alt) = (attr(node, "src").unwrap_or_default(), attr(node, "alt").unwrap_or_default());
                if cx.cell {
                    return self.cur.push(&format!("[image: {alt}]"), cx.style);
                }
                self.flush(cx, 0);
                self.ids.extend(id);
                self.emit(cx, Body::Image { src, alt, link: cx.style.link });
            }
            "input" if attr(node, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox")) => {
                let on = attr(node, "checked").is_some();
                let mut style = cx.style;
                if attr(node, "disabled").is_none() {
                    let src = attr(node, &self.task_attr).and_then(|t| t.parse::<usize>().ok()).and_then(|t| self.tasks.get(t).copied());
                    self.doc.checks.push(Check { on, src });
                    style.check = Some(self.doc.checks.len() - 1);
                }
                self.cur.push(if on { BOX_ON } else { BOX_OFF }, style);
                self.cur.push(" ", cx.style);
            }
            "a" => {
                self.ids.extend(id);
                if let Some(href) = attr(node, "href") {
                    self.doc.links.push(href);
                    sub.style.link = Some(self.doc.links.len() - 1);
                }
                self.children(node, &sub);
            }
            _ => {
                self.ids.extend(id);
                self.children(node, &sub);
            }
        }
    }

    /// Collects table rows (ids inside, is header, cells) through `thead`/`tbody`/`tfoot`.
    fn rows(&mut self, node: &Handle, cx: &Ctx, out: &mut Vec<(Vec<String>, bool, Vec<Rich>)>) {
        for c in node.children.borrow().iter() {
            match tag(c) {
                "thead" | "tbody" | "tfoot" => self.rows(c, cx, out),
                "tr" => {
                    self.ids.extend(attr(c, "id"));
                    let mut row = vec![];
                    let mut head = true;
                    for cell in c.children.borrow().iter().filter(|x| matches!(tag(x), "td" | "th")).take(MAX_COLS) {
                        head &= tag(cell) == "th";
                        self.ids.extend(attr(cell, "id"));
                        let style = Style { bold: tag(cell) == "th", ..cx.style };
                        self.children(cell, &Ctx { style, ..cx.clone() });
                        let mut rich = std::mem::take(&mut self.cur);
                        rich.trim_end();
                        row.push(rich);
                    }
                    if !row.is_empty() {
                        out.push((std::mem::take(&mut self.ids), head, row));
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(d: &Doc) -> Vec<(Option<&str>, &str)> {
        d.blocks
            .iter()
            .filter_map(|b| match &b.body {
                Body::Text { rich, .. } | Body::Pre(rich) => Some((b.marker.as_deref(), rich.text.as_str())),
                _ => None,
            })
            .collect()
    }

    fn assert_tiled(r: &Rich) {
        let mut at = 0;
        for (s, _) in &r.spans {
            assert_eq!(s.start, at);
            assert!(r.text.get(s.clone()).is_some());
            at = s.end;
        }
        assert_eq!(at, r.text.len());
    }

    #[test]
    fn markdown_tasks_point_into_source() {
        let src = "# Plan é\n\n- [ ] one **b**\n- [x] two\n  - [ ] deep\n\n1. a\n2. b\n";
        let d = markdown(src);
        let at: Vec<_> = d.checks.iter().map(|c| (c.on, &src[c.src.unwrap() - 1..c.src.unwrap() + 2])).collect();
        assert_eq!(at, [(false, "[ ]"), (true, "[x]"), (false, "[ ]")]);
        assert_eq!(
            texts(&d),
            [(None, "Plan é"), (None, "☐ one b"), (None, "☑ two"), (None, "☐ deep"), (Some("1."), "a"), (Some("2."), "b")]
        );
        assert_eq!(d.anchors["plan-é"], 0);
        for b in &d.blocks {
            if let Body::Text { rich, .. } = &b.body {
                assert_tiled(rich);
            }
        }
    }

    #[test]
    fn html_is_data_only() {
        let d = html("<title> T </title><style>x{}</style><script>evil()</script><p onclick=evil()>Hi\n  <a href=x.md>there</a> !<iframe src=/etc/passwd></iframe><noscript>plain</noscript><p hidden>no<div><input type=checkbox checked data-task=0> done</div>");
        assert_eq!(d.title.as_deref(), Some("T"));
        assert_eq!(texts(&d), [(None, "Hi there !plain"), (None, "☑ done")]);
        assert_eq!(d.checks, [Check { on: true, src: None }]);
        assert_eq!(d.links, ["x.md"]);
    }

    #[test]
    fn tables_pre_images() {
        let d = markdown("| a | b |\n|---|---|\n| `c` | [l](#x) |\n\n```\nl1\n  l2\n```\n\n![p](p.png)\n\n---\n");
        let rows: Vec<_> = d.blocks.iter().filter_map(|b| match &b.body {
            Body::Row { cells, n_cols, head, last } => Some((cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), *n_cols, *head, *last)),
            _ => None,
        }).collect();
        assert_eq!(rows, [(vec!["a", "b"], 2, true, false), (vec!["c", "l"], 2, false, true)]);
        assert_eq!(texts(&d), [(None, "l1\n  l2")]);
        assert!(matches!(&d.blocks[3].body, Body::Image { src, .. } if src == "p.png"));
        assert_eq!(d.blocks[4].body, Body::Rule);
    }

    #[test]
    fn raw_html_cannot_pose_as_a_task() {
        let d = markdown("<input type=checkbox data-task=0> harmless\n\n- [ ] approve\n");
        assert_eq!(d.checks.iter().map(|c| c.src.is_some()).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn anchors() {
        let d = markdown(&"# a\n\n".repeat(20_000));
        assert_eq!((d.anchors["a"], d.anchors["a-1"], d.anchors["a-19999"]), (0, 1, 19_999));
        let d = html("<p>x<table id=t><tr><td>1<tr id=r><td>2</table>");
        assert_eq!((d.anchors["t"], d.anchors["r"]), (1, 2));
    }

    #[test]
    fn deep_nesting_is_bounded() {
        html(&("<div>".repeat(5_000) + "x"));
        markdown(&(">".repeat(5_000) + "x"));
    }

    #[test]
    fn link_targets() {
        let local = |p: &str, a: &str| Target::Local { path: p.into(), anchor: a.into() };
        assert_eq!(target("HTTPS://a.b/c"), Target::Web("HTTPS://a.b/c".into()));
        assert_eq!(target("a%20b.md#s-1"), local("a b.md", "s-1"));
        assert_eq!(target("#top"), local("", "top"));
        assert_eq!(target("file:///x/y.html"), local("/x/y.html", ""));
        for bad in ["javascript:alert(1)", "data:text/html,x", "vscode://file/x", "java\nscript:x", "file://host/x"] {
            assert_eq!(target(bad), Target::Refused, "{bad}");
        }
    }
}
