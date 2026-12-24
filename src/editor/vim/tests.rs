use super::*;

#[derive(Default)]
struct Mem(Option<String>);
impl Clip for Mem {
    fn read(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn write(&mut self, s: String) {
        self.0 = Some(s);
    }
}

/// Runs `keys` (space separated tokens, `_` = a literal space) on `text`, returns (buffer text, clipboard).
fn run(text: &str, keys: &str) -> (String, Option<String>) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!("st-vim-test-{}-{}.txt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::write(&path, text).unwrap();
    let mut t = Tab::open_with(path.to_str().unwrap(), true).unwrap();
    let mut clip = Mem::default();
    for k in keys.split(' ') {
        let k = if k == "_" { " " } else { k };
        t.vim_key(k, &mut clip);
    }
    let _ = std::fs::remove_file(path);
    let mut out = t.buf.text();
    if t.eol {
        out.push('\n');
    }
    (out, clip.0)
}

fn keys(s: &str) -> String {
    let mut out = vec![];
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '<' && s[s.len() - it.clone().count() - 1..].contains('>') && s[s.len() - it.clone().count()..].find('>').is_some_and(|k| k < 6) {
            let mut t = String::from("<");
            for x in it.by_ref() {
                t.push(x);
                if x == '>' {
                    break;
                }
            }
            out.push(t);
        } else {
            out.push(if c == ' ' { "_".into() } else { c.to_string() });
        }
    }
    out.join(" ")
}

#[test]
fn operators_and_motions() {
    assert_eq!(run("one two three\n", &keys("dw")).0, "two three\n");
    assert_eq!(run("one two three\n", &keys("wdw")).0, "one three\n");
    assert_eq!(run("one two three\n", &keys("2dw")).0, "three\n");
    assert_eq!(run("a\nb\nc\n", &keys("dd")).0, "b\nc\n");
    assert_eq!(run("a\nb\nc\n", &keys("jdd")).0, "a\nc\n");
    assert_eq!(run("a\nb\nc\n", &keys("Gdd")).0, "a\nb\n");
    assert_eq!(run("a\nb\nc\n", &keys("2dd")).0, "c\n");
    assert_eq!(run("one two three\n", &keys("cwONE<Esc>")).0, "ONE two three\n");
    assert_eq!(run("one two\n", &keys("wD")).0, "one \n");
    assert_eq!(run("foo(bar, baz)\n", &keys("fbci(X<Esc>")).0, "foo(X)\n");
    assert_eq!(run("say \"hi there\" ok\n", &keys("fhdi\"")).0, "say \"\" ok\n");
    assert_eq!(run("abc\n", &keys("xp")).0, "bac\n");
    assert_eq!(run("a b\n", &keys("ywwP")).0, "a a b\n");
}

#[test]
fn insert_undo_dot_visual() {
    assert_eq!(run("x\n", &keys("ihello<Esc>")).0, "hellox\n");
    assert_eq!(run("x\n", &keys("Ahi<Esc>u")).0, "x\n");
    assert_eq!(run("x\n", &keys("ofoo<Esc>")).0, "x\nfoo\n");
    assert_eq!(run("x\n", &keys("Oup<Esc>")).0, "up\nx\n");
    assert_eq!(run("a b c d\n", &keys("dw.")).0, "c d\n");
    assert_eq!(run("a\nb\nc\n", &keys("dd.")).0, "c\n");
    assert_eq!(run("a b c\n", &keys("viwy$p")).0, "a b ca\n");
    assert_eq!(run("one two\n", &keys("ved")).0, " two\n");
    assert_eq!(run("a\nb\nc\n", &keys("Vjd")).0, "c\n");
    assert_eq!(run("hi\n", &keys("Ahello")).0, "hihello\n");
    assert_eq!(run("a\n", &keys("ijk")).0, "a\n");
    assert_eq!(run("a\n", &keys("ixjk")).0, "xa\n");
    assert_eq!(run("a\nb\n", &keys("yyjp")).0, "a\nb\na\n");
    assert_eq!(run("a b\n", &keys("ihi<Esc>u<C-r>")).0, "hia b\n");
    assert_eq!(run("a b\n", &keys(">>")).0, "    a b\n");
}

#[test]
fn ex_search_misc() {
    let ex = |s: &str| s.chars().map(|c| if c == ' ' { "_".to_string() } else { c.to_string() }).chain(["<CR>".to_string()]).collect::<Vec<_>>().join(" ");
    assert_eq!(run("a b a\n", &ex(":s/a/z/g")).0, "z b z\n");
    assert_eq!(run("one\ntwo\n", &ex(":%s/o/0/")).0, "0ne\ntw0\n");
    assert_eq!(run("a\nb\nc\n", &ex(":2d")).0, "a\nc\n");
    assert_eq!(run("one two\n", &keys("~")).0, "One two\n");
    assert_eq!(run("a\nb\n", &keys("J")).0, "a b\n");
    assert_eq!(run("foo bar\nbaz foo\n", &keys("*x")).0, "foo bar\nbaz oo\n");
    assert_eq!(run("a(b)\n", &keys("f(%x")).0, "a(b\n");
    assert_eq!(run("a b\n", &keys("rz")).0, "z b\n");
    assert_eq!(run("a\n\nb\n", &keys("d}")).0, "\nb\n");
}

#[test]
fn text_objects() {
    for (text, k, want) in [
        ("one two three\n", "wdiw", "one  three\n"),
        ("one two three\n", "wdaw", "one three\n"),
        ("one two\n", "wdaw", "one\n"),
        ("a.b c\n", "daW", "c\n"),
        ("x 'a b' y\n", "da'", "x y\n"),
        ("f(a, (b), c)\n", "fbda(", "f(a, , c)\n"),
        ("f(a, (b), c)\n", "fcdib", "f()\n"),
        ("{\n    a\n    b\n}\n", "jdi{", "{\n}\n"),
        ("a\nb\n\n\nc\n", "dap", "c\n"),
        ("a\n\nb\nc\n", "Gdip", "a\n\n"),
        ("one two three\n", "wviwd", "one  three\n"),
    ] {
        assert_eq!(run(text, &keys(k)).0, want, "{k} on {text:?}");
    }
}

#[test]
fn case_comment_indent_visual() {
    for (text, k, want) in [
        ("one two\n", "gUw", "ONE two\n"),
        ("One Two\n", "g~~", "oNE tWO\n"),
        ("ONE\nTWO\nX\n", "2guu", "one\ntwo\nX\n"),
        ("  a\n\n    b\n", "gcG", "  # a\n\n  #   b\n"),
        ("# a\n#b\n", "Vjgc", "a\nb\n"),
        ("      a\n\tb\n", "<j", "  a\nb\n"),
        ("a b c\n", "vU", "A b c\n"),
        ("ab\ncd\nef\n", "vjX", "ef\n"),
        ("a\nb\nc\n", "VjJ", "a b\nc\n"),
        ("one two\n", "yiwwviwp", "one one\n"),
        ("abc\n", "2rx", "xxc\n"),
        ("abc\n", "4rx", "abc\n"),
        ("a\nb\n", "2cchi<Esc>", "hi\n"),
        ("  a b\n", "ccx<Esc>", "  x\n"),
        ("one two three\n", "2cwx<Esc>", "x three\n"),
        ("a b c d e f g\n", "2d3w", "g\n"),
    ] {
        assert_eq!(run(text, &keys(k)).0, want, "{k} on {text:?}");
    }
}
