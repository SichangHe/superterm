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

/// Runs cases of (text, keys, text wanted). The wanted texts are what Vim gives, except for `gc`, which it lacks.
fn check(cases: &[(&str, &str, &str)]) {
    for (text, k, want) in cases {
        assert_eq!(run(text, &keys(k)).0, *want, "{k} on {text:?}");
    }
}

#[test]
fn visual_put() {
    check(&[
        ("a\nb\nc\n", "yyjVp", "a\na\nc\n"),
        ("a\nb\nc\n", "yyGVp", "a\nb\na\n"),
        ("a\nb\n", "yyVGp", "a\n"),
        ("a\nb\nc\n", "yyjVpGp", "a\na\nc\nb\n"),
        ("one two x\n", "yiwwviwp", "one one x\n"),
        ("one two x\n", "yiwwviwpx", "one on x\n"),
        ("ab cd\nx\n", "yiwjVp", "ab cd\nab\n"),
        ("a\nxyz\n", "yyjlvp", "a\nx\na\nz\n"),
        ("ab\ncd\nef\n", "vjygglvjp", "aab\nc\nef\n"),
    ]);
}

#[test]
fn replace_with_wider_character() {
    check(&[
        ("abc\n", "réx", "bc\n"),
        ("日本\n", "raix<Esc>", "xa本\n"),
        ("日本語\n", "2raix<Esc>", "axa語\n"),
    ]);
}

#[test]
fn refused_key_stops_repeat() {
    check(&[
        ("say \"hi\"\nplain text\n", "ci\"x.y<Esc>j.", "say \"x.y\"\nplain text\n"),
        ("a\nb\nc\n", "2cc.<Esc>j.", ".\nc\n"),
    ]);
}

#[test]
fn cursor_stays_on_a_character() {
    check(&[
        ("é\nab\n", "jlgukix<Esc>", "xé\nab\n"),
        ("x日本\n", "$gccix<Esc>", "# xx日本\n"),
    ]);
}

#[test]
fn non_ascii_command() {
    check(&[
        ("a\n", ":—<CR>ix<Esc>", "xa\n"),
    ]);
}

#[test]
fn huge_count() {
    check(&[
        ("a\nb\nc\n", "j18446744073709551615dd", "a\n"),
    ]);
}

/// Random keys on text with wide characters: no panic, and the cursor stays on a character.
/// `VIM_FUZZ=SEED,ROUNDS` runs other or more keys.
#[test]
fn random_keys_do_not_crash() {
    const KEYS: &str = "h j k l w b e 0 $ ^ G gg f t ; , % { } d c y x s r . p P J ~ u <C-r> v V o O i a I A g U > < \" _ / ? : n N * # é 日 — ( ) ' <Esc> <Esc> <Esc> <CR> <BS> <Del> <Tab> <C-d> <C-u> <A-j> <A-k> 1 2 3 S D C X Y";
    let toks: Vec<&str> = KEYS.split(' ').collect();
    let conf = std::env::var("VIM_FUZZ").unwrap_or("1,300".into());
    let (seed, rounds) = conf.split_once(',').unwrap();
    let mut x = seed.parse::<u64>().unwrap().wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 32) as usize % n
    };
    let path = std::env::temp_dir().join(format!("st-vim-fuzz-{}.txt", std::process::id()));
    for _ in 0..rounds.parse::<usize>().unwrap() {
        std::fs::write(&path, "é日本 (ab) \"ß\"\n\n  x—y İ z\n\tlast 語\n").unwrap();
        let mut t = Tab::open_with(path.to_str().unwrap(), true).unwrap();
        t.path = "/nonexistent/fuzz.txt".into(); // `:w` must write nowhere
        let (mut clip, mut typed) = (Mem::default(), vec![]);
        while typed.len() < 60 && t.buf.text().len() < 2000 {
            let k = toks[next(toks.len())];
            typed.push(k);
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.vim_key(k, &mut clip);
                t.vim_selection();
            }));
            let c = t.cursor;
            assert!(ok.is_ok() && t.buf.lines.get(c.line).is_some_and(|l| l.text.is_char_boundary(c.col)), "after {}", typed.join(" "));
        }
    }
    let _ = std::fs::remove_file(path);
}
