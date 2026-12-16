//! End-to-end tests: keystrokes go through the real command loop of an
//! editor attached to an in-memory terminal.

use crate::buffer::Pos;
use crate::editor::Editor;
use crate::key::parse_keys;
use crate::term::Term;

fn ed(text: &str) -> Editor {
    let mut e = Editor::new(Term::headless(40, 10));
    e.buf_mut().set_bytes(text.as_bytes());
    e
}

/// Types keys (mapping notation), one undo step per call.
fn feed(e: &mut Editor, keys: &str) {
    e.run_keys(parse_keys(keys));
    e.commit_undo();
}

fn text(e: &Editor) -> String {
    e.buf().lines.join("\n")
}

/// Runs `keys` on `input` and returns the buffer.
fn run(input: &str, keys: &str) -> String {
    let mut e = ed(input);
    feed(&mut e, keys);
    text(&e)
}

fn cur(e: &Editor) -> (usize, usize) {
    let p = e.cursor();
    (p.line, p.col)
}

fn msg(e: &Editor) -> String {
    e.msg.clone().map(|m| m.0).unwrap_or_default()
}

#[test]
fn deletes() {
    assert_eq!(run("one two three", "dw"), "two three");
    assert_eq!(run("one two three", "d2w"), "three");
    assert_eq!(run("one two three", "2dw"), "three");
    assert_eq!(run("one two three", "wdw"), "one three");
    assert_eq!(run("one two", "wdw"), "one ");
    assert_eq!(run("one\ntwo", "dw"), "\ntwo");
    assert_eq!(run("a\nb\nc", "dd"), "b\nc");
    assert_eq!(run("a\nb\nc", "2dd"), "c");
    assert_eq!(run("a\nb\nc", "jdd"), "a\nc");
    assert_eq!(run("a\nb\nc", "Gdd"), "a\nb");
    assert_eq!(run("a\nb\nc", "dj"), "c");
    assert_eq!(run("a\nb\nc", "jdk"), "c");
    assert_eq!(run("a\nb\nc", "dG"), "");
    assert_eq!(run("a\nb\nc", "Gdgg"), "");
    assert_eq!(run("hello world", "wD"), "hello ");
    assert_eq!(run("hello world", "wd$"), "hello ");
    assert_eq!(run("hello world", "wd0"), "world");
    assert_eq!(run("hello", "x"), "ello");
    assert_eq!(run("hello", "3x"), "lo");
    assert_eq!(run("hello", "$X"), "helo");
    assert_eq!(run("hello", "$9x"), "hell");
    assert_eq!(run("a b\n\nc d\ne", "d}"), "\nc d\ne");
    assert_eq!(run("ab cd", "$db"), "ab d");
    assert_eq!(run("foo.bar baz", "de"), ".bar baz");
    assert_eq!(run("foo.bar baz", "dE"), " baz");
    assert_eq!(run("foo.bar baz", "dW"), "baz");
    assert_eq!(run("a b c d", "wd2e"), "a ");
}

#[test]
fn delete_cursor_position() {
    let mut e = ed("a\n  b\nc");
    feed(&mut e, "dd");
    assert_eq!(cur(&e), (0, 2));
    feed(&mut e, "jdd");
    assert_eq!(text(&e), "  b");
    assert_eq!(cur(&e), (0, 2));
    let mut e = ed("abc");
    feed(&mut e, "$x");
    assert_eq!(cur(&e), (0, 1));
}

#[test]
fn changes() {
    assert_eq!(run("one two", "cwxx<Esc>"), "xx two");
    assert_eq!(run("one two", "cexx<Esc>"), "xx two");
    assert_eq!(run("one  two", "c2wxx<Esc>"), "xx");
    assert_eq!(run("a b", "cwx<Esc>"), "x b");
    assert_eq!(run("one two", "wciwxx<Esc>"), "one xx");
    assert_eq!(run("a\nb\nc", "jccxx<Esc>"), "a\nxx\nc");
    assert_eq!(run("a\nb\nc", "2ccxx<Esc>"), "xx\nc");
    assert_eq!(run("hello world", "wCxx<Esc>"), "hello xx");
    assert_eq!(run("hello", "sxx<Esc>"), "xxello");
    assert_eq!(run("hello", "2sxx<Esc>"), "xxllo");
    assert_eq!(run("hello\nworld", "Sxx<Esc>"), "xx\nworld");
    assert_eq!(run("f(a, b)", "fact)x<Esc>"), "f(x)");
    assert_eq!(run("f(a, b)", "fbci(x<Esc>"), "f(x)");
    assert_eq!(run("x = \"abc\";", "ci\"y<Esc>"), "x = \"y\";");
    assert_eq!(run("one   two", "wbelcwX<Esc>"), "oneXtwo");
}

#[test]
fn autoindent() {
    let mut e = ed("  foo");
    feed(&mut e, ":set ai<CR>");
    feed(&mut e, "obar<Esc>");
    assert_eq!(text(&e), "  foo\n  bar");
    feed(&mut e, "o<Esc>");
    assert_eq!(text(&e), "  foo\n  bar\n");
    feed(&mut e, "kccnew<Esc>");
    assert_eq!(text(&e), "  foo\n  new\n");
    feed(&mut e, "Oup<CR>x<Esc>");
    assert_eq!(text(&e), "  foo\n  up\n  x\n  new\n");
    feed(&mut e, "A<CR><CR>y<Esc>");
    assert_eq!(text(&e), "  foo\n  up\n  x\n\n  y\n  new\n");
    assert_eq!(run("  foo", "obar<Esc>"), "  foo\nbar");
}

#[test]
fn yank_put() {
    assert_eq!(run("a\nb", "yyp"), "a\na\nb");
    assert_eq!(run("a\nb", "yyjP"), "a\na\nb");
    assert_eq!(run("a\nb", "yy3p"), "a\na\na\na\nb");
    assert_eq!(run("a\nb", "yjGp"), "a\nb\na\nb");
    assert_eq!(run("one two", "ywP"), "one one two");
    assert_eq!(run("one two", "yw$p"), "one twoone ");
    assert_eq!(run("one two", "wyiw0P"), "twoone two");
    assert_eq!(run("ab", "xp"), "ba");
    assert_eq!(run("a\nb", "ddp"), "b\na");
    assert_eq!(run("a\nb", "\"qyyj\"qp"), "a\nb\na");
    assert_eq!(run("a\nb", "\"ayyj\"Ayy\"ap"), "a\nb\na\nb");
    assert_eq!(run("a b", "yw\"_dwP"), "a b");
    assert_eq!(run("a\nb\nc", "yyjdd\"0p"), "a\nc\na");
    assert_eq!(run("a\nb\nc", "ddjdd\"1p\"2p"), "b\nc\na");
    assert_eq!(run("abc", "ylgp"), "aabc");
    assert_eq!(run("a\nb", "Yp"), "a\na\nb");
    let mut e = ed("x\na\nb\nc");
    feed(&mut e, "jy2j");
    assert_eq!(msg(&e), "3 lines yanked");
    feed(&mut e, "ggP");
    assert_eq!(text(&e), "a\nb\nc\nx\na\nb\nc");
    assert_eq!(cur(&e), (0, 0));
}

#[test]
fn inserts() {
    assert_eq!(run("bc", "ia<Esc>"), "abc");
    assert_eq!(run("ac", "ab<Esc>"), "abc");
    assert_eq!(run("ab", "Ac<Esc>"), "abc");
    assert_eq!(run("  bc", "$Ia<Esc>"), "  abc");
    assert_eq!(run("a", "ob<Esc>"), "a\nb");
    assert_eq!(run("b", "Oa<Esc>"), "a\nb");
    assert_eq!(run("", "3ia<Esc>"), "aaa");
    assert_eq!(run("x", "3Aab<Esc>"), "xababab");
    assert_eq!(run("", "ia<CR>b<Esc>"), "a\nb");
    assert_eq!(run("", "iabc<BS><BS>x<Esc>"), "ax");
    assert_eq!(run("ab\ncd", "ji<BS>X<Esc>"), "abXcd");
    assert_eq!(run("", "ione two<C-w>x<Esc>"), "one x");
    assert_eq!(run("", "i  one two<C-u>x<Esc>"), "  x");
    assert_eq!(run("abc", "yiwA <C-r>\"<Esc>"), "abc abc");
    assert_eq!(run("abc", "li<Left>X<Right><Right>Y<Esc>"), "XabYc");
    assert_eq!(run("abc", "i<Del><Esc>"), "bc");
    assert_eq!(run("abcd", "Rxy<Esc>"), "xycd");
    assert_eq!(run("abcd", "Rxyz<BS><BS>q<Esc>"), "xqcd");
    assert_eq!(run("ab", "$Rxyz<Esc>"), "axyz");
    assert_eq!(run("", "i<C-v><Tab>x<Esc>"), "\tx");
    assert_eq!(run("abc", "A<C-o>0X<Esc>"), "Xabc");
    assert_eq!(run("foobar\n\n", "jifo<C-n><Esc>"), "foobar\nfoobar");
    assert_eq!(run("above\n\n", "ji<C-y><C-y><Esc>"), "above\nab");
    let mut e = ed("abc");
    feed(&mut e, "A<Esc>");
    assert_eq!(cur(&e), (0, 2));
    feed(&mut e, "i<Esc>");
    assert_eq!(cur(&e), (0, 1));
}

#[test]
fn expandtab_and_shifts() {
    let mut e = ed("a\nb");
    feed(&mut e, ":set et sw=4 sts=4<CR>");
    feed(&mut e, "I<Tab><Esc>");
    assert_eq!(text(&e), "    a\nb");
    feed(&mut e, "I<Tab>x<BS><BS><Esc>");
    assert_eq!(text(&e), "    a\nb");
    feed(&mut e, ">j");
    assert_eq!(text(&e), "        a\n    b");
    feed(&mut e, "<lt><lt>");
    assert_eq!(text(&e), "    a\n    b");
    feed(&mut e, "Vj2>");
    assert_eq!(text(&e), "            a\n            b");
    feed(&mut e, ":%<lt><CR>");
    assert_eq!(text(&e), "        a\n        b");
    feed(&mut e, "A<C-d><C-d><C-t><Esc>");
    assert_eq!(text(&e), "        a\n    b");
    assert_eq!(run("a", ">>"), "\ta");
    assert_eq!(run("\t\ta", "<lt><lt>"), "\ta");
    assert_eq!(run("a\n\nb", "3>>"), "\ta\n\n\tb");
}

#[test]
fn dot_repeat() {
    assert_eq!(run("a b c d", "dw."), "c d");
    assert_eq!(run("a b c d e", "dw2."), "d e");
    assert_eq!(run("a b c d e f", "2dw."), "e f");
    assert_eq!(run("a\nb\nc", "A;<Esc>j.j."), "a;\nb;\nc;");
    assert_eq!(run("a\nb", "ix<Esc>j."), "xa\nxb");
    assert_eq!(run("a b c", "cwx<Esc>w.w."), "x x x");
    assert_eq!(run("abcdef", "x.."), "def");
    assert_eq!(run("a\nb\nc\nd", "dd.."), "d");
    assert_eq!(run("a\nb", "yyp."), "a\na\na\nb");
    assert_eq!(run("a\nb\nc", ">>j."), "\ta\n\tb\nc");
    assert_eq!(run("ab\ncd", "rxj."), "xb\nxd");
    assert_eq!(run("a\nb\nc\nd", "oq<Esc>jj."), "a\nq\nb\nc\nq\nd");
    assert_eq!(run("abcd\nefgh", "vld j0."), "cd\ngh");
    assert_eq!(run("a\nb\nc\nd\ne", "Vjdj."), "c");
    assert_eq!(run("abc abc", "ciwX<Esc>w."), "X X");
    assert_eq!(run("1\n1", "5<C-a>j."), "6\n6");
    assert_eq!(run("a b\nc d", "\"adwj0.\"ap"), "b\ndc ");
    assert_eq!(run("a\nb", "3ix<Esc>j."), "xxxa\nxxxb");
}

#[test]
fn undo_redo() {
    let mut e = ed("one two");
    feed(&mut e, "dw");
    feed(&mut e, "ix<Esc>");
    assert_eq!(text(&e), "xtwo");
    feed(&mut e, "u");
    assert_eq!(text(&e), "two");
    feed(&mut e, "u");
    assert_eq!(text(&e), "one two");
    assert!(!e.buf().modified());
    feed(&mut e, "u");
    assert_eq!(msg(&e), "Already at oldest change");
    feed(&mut e, "<C-r><C-r>");
    assert_eq!(text(&e), "xtwo");
    feed(&mut e, "u");
    feed(&mut e, "Ay<Esc>");
    feed(&mut e, "<C-r>");
    assert_eq!(text(&e), "twoy");
    feed(&mut e, ":undo<CR>");
    assert_eq!(text(&e), "two");
    // A whole insert, including line breaks, is one step.
    feed(&mut e, "oa<CR>b<CR>c<Esc>");
    assert_eq!(text(&e), "two\na\nb\nc");
    feed(&mut e, "u");
    assert_eq!(text(&e), "two");
    assert_eq!(cur(&e), (0, 2));
}

#[test]
fn visual() {
    assert_eq!(run("one two", "vwd"), "wo");
    assert_eq!(run("one two", "ved"), " two");
    assert_eq!(run("a\nb\nc", "Vjd"), "c");
    assert_eq!(run("a\nb\nc", "jVkd"), "c");
    assert_eq!(run("abc\ndef", "lvjd"), "af");
    assert_eq!(run("abc\ndef", "v$d"), "def");
    assert_eq!(run("abc\ndef", "v$y$p"), "abcabc\n\ndef");
    assert_eq!(run("hello", "vlU"), "HEllo");
    assert_eq!(run("HeLLo", "v$u"), "hello");
    assert_eq!(run("HeLLo", "v$~"), "hEllO");
    assert_eq!(run("one two", "wviwyP"), "one twotwo");
    assert_eq!(run("one two", "viwcX<Esc>"), "X two");
    assert_eq!(run("a b", "vawd"), "b");
    assert_eq!(run("abcd", "lvlohd"), "d");
    assert_eq!(run("a\nb\nc", "VjJ"), "a b\nc");
    assert_eq!(run("abc", "vlrx"), "xxc");
    assert_eq!(run("a\nb\nc", "Vj>"), "\ta\n\tb\nc");
    assert_eq!(run("abc", "vly$p"), "abcab");
    assert_eq!(run("one two", "yiwwviwp"), "one one");
    assert_eq!(run("one two", "yiwwviwp$p"), "one onetwo");
    assert_eq!(run("a\nb\nc", "yyjVp"), "a\na\nc");
    assert_eq!(run("a\nb", "yyVGp"), "a");
    assert_eq!(run("(a b)", "lvi(d"), "()");
    assert_eq!(run("x\n\na\nb\n\ny", "jjvipd"), "x\n\n\ny");
    assert_eq!(run("abcd", "vl<Esc>gvd"), "cd");
    assert_eq!(run("abc\ndef", "vjD"), "");
    assert_eq!(run("abc\ndef", "vY$p"), "abc\nabc\ndef");
    assert_eq!(run("ab", "v<Esc>x"), "b");
    assert_eq!(run("a\nb\nc", "Vj:d<CR>"), "c");
    assert_eq!(run("a\nb\nc", "Vj<Esc>:'<lt>,'>d<CR>"), "c");
    assert_eq!(run("abc\ndef", "vjIX<Esc>"), "Xabc\ndef");
    assert_eq!(run("abc\ndef", "vjAX<Esc>"), "abc\ndXef");
}

#[test]
fn visual_block() {
    assert_eq!(run("abcd\nefgh\nijkl", "l<C-v>jld"), "ad\neh\nijkl");
    assert_eq!(run("abcd\nefgh", "<C-v>jIxx<Esc>"), "xxabcd\nxxefgh");
    assert_eq!(run("abcd\nefgh", "l<C-v>jAxx<Esc>"), "abxxcd\nefxxgh");
    assert_eq!(
        run("abcd\nef\nijkl", "l<C-v>jj$AX<Esc>"),
        "abcdX\nefX\nijklX"
    );
    assert_eq!(run("abcd\nefgh", "l<C-v>jlcX<Esc>"), "aXd\neXh");
    assert_eq!(run("abcd\nefgh", "<C-v>jly$p"), "abcdab\nefghef");
    assert_eq!(run("abcd\nefgh", "<C-v>jlyGo<Esc>p"), "abcd\nefgh\nab\nef");
    assert_eq!(run("abcd\nefgh", "l<C-v>jlrx"), "axxd\nexxh");
    assert_eq!(run("abcd\nefgh", "l<C-v>jlU"), "aBCd\neFGh");
    assert_eq!(run("abcd\ne\nijkl", "ll<C-v>jjd"), "abd\ne\nijl");
    assert_eq!(run("abcd\nefgh", "l<C-v>j$d"), "a\ne");
    assert_eq!(run("abcd\nefgh\nijkl", "<C-v>jlD"), "\n\nijkl");
    assert_eq!(run("abcd\nefgh\nab\ncd", "<C-v>jdjj."), "bcd\nfgh\nb\nd");
    assert_eq!(run("a\tb\nxxxxxxxxxx", "j4l<C-v>kd"), "ab\nxxxxxx");
}

#[test]
fn text_objects() {
    assert_eq!(run("f(a(b)c)", "fbdi("), "f(a()c)");
    assert_eq!(run("f(a(b)c)", "fbda("), "f(ac)");
    assert_eq!(run("f(a(b)c)", "fb2l",), "f(a(b)c)");
    assert_eq!(run("f(a(b)c)", "fcdi)"), "f()");
    assert_eq!(run("f(a(b)c)", "fcdib"), "f()");
    assert_eq!(run("x[1, 2]", "f1di["), "x[]");
    assert_eq!(run("a <b c> d", "fbda>"), "a  d");
    assert_eq!(run("say \"hi\" now", "da\""), "say now");
    assert_eq!(run("say 'hi' now", "fhdi'"), "say '' now");
    assert_eq!(run("a `b` c", "di`"), "a `` c");
    assert_eq!(run("fn x() {\n    a;\n    b;\n}", "jdi{"), "fn x() {\n}");
    assert_eq!(run("fn x() {\n    a;\n    b;\n}", "jdiB"), "fn x() {\n}");
    assert_eq!(run("fn x() {\n    a;\n}", "jda{"), "fn x() ");
    assert_eq!(run("{ a }", "di{"), "{}");
    assert_eq!(run("one two three", "wdaw"), "one three");
    assert_eq!(run("one two three", "wdiw"), "one  three");
    assert_eq!(run("one two", "wdaw"), "one");
    assert_eq!(run("one, two", "daW"), "two");
    assert_eq!(run("a b c d", "d2aw"), "c d");
    assert_eq!(run("a\nb\n\nc\nd\n\ne", "dap"), "c\nd\n\ne");
    assert_eq!(run("a\nb\n\nc\nd\n\ne", "dip"), "\nc\nd\n\ne");
    assert_eq!(run("a\n\nb", "Gdap"), "a");
    assert_eq!(run("one two", "wyiwvep"), "one two");
    assert_eq!(run("no parens", "di("), "no parens");
}

#[test]
fn motions() {
    let mut e = ed("one two three\n  four five\n\nsix");
    for (keys, want) in [
        ("w", (0, 4)),
        ("w", (0, 8)),
        ("b", (0, 4)),
        ("e", (0, 6)),
        ("$", (0, 12)),
        ("0", (0, 0)),
        ("j", (1, 0)),
        ("^", (1, 2)),
        ("$", (1, 10)),
        ("k", (0, 12)),
        ("j", (1, 10)),
        ("gg", (0, 0)),
        ("G", (3, 0)),
        ("2G", (1, 2)),
        ("3|", (1, 2)),
        ("fv", (1, 9)),
        ("Ff", (1, 7)),
        (";", (1, 2)),
        (",", (1, 7)),
        ("tv", (1, 8)),
        ("0tv", (1, 8)),
        (";", (1, 8)),
        ("T ", (1, 7)),
        ("}", (2, 0)),
        ("{", (0, 0)),
        ("3l", (0, 3)),
        ("jj", (2, 0)),
        ("j", (3, 2)),
        ("gg3lj", (1, 3)),
        ("+", (2, 0)),
        ("-", (1, 2)),
        ("ge", (0, 12)),
        ("G$h", (3, 1)),
        ("gg$j", (1, 10)),
        ("gg_", (0, 0)),
        ("g_", (0, 12)),
        ("50%", (1, 2)),
        ("ggW", (0, 4)),
        ("B", (0, 0)),
        ("E", (0, 2)),
        ("5j", (3, 2)),
        ("9k", (0, 2)),
        ("l<BS>", (0, 2)),
        ("<Space>", (0, 3)),
        ("<Down>", (1, 3)),
        ("<End>", (1, 10)),
        ("<Home>", (1, 0)),
    ] {
        feed(&mut e, keys);
        assert_eq!(cur(&e), want, "after {keys}");
    }
    let mut e = ed("if (a[1] == {x}) {\n  y\n}");
    for (keys, want) in [
        ("%", (0, 15)),
        ("%", (0, 3)),
        ("$%", (2, 0)),
        ("%", (0, 17)),
        ("0f[%", (0, 7)),
        ("``", (0, 5)),
    ] {
        feed(&mut e, keys);
        assert_eq!(cur(&e), want, "after {keys}");
    }
    assert_eq!(run("ab\tcd", "dfc"), "d");
    assert_eq!(run("a,b,c", "dt,"), ",b,c");
    assert_eq!(run("a,b,c", "d2f,"), "c");
    assert_eq!(run("a,b,c", "$dF,"), "a,bc");
    assert_eq!(run("a,b,c", "$dT,"), "a,b,c");
    assert_eq!(run("a,b,c", "$d2T,"), "a,c");
    assert_eq!(run("ab", "dfz"), "ab");
    assert_eq!(run("{a}", "d%"), "");
    assert_eq!(run("a\nb\nc\nd", "jd2j"), "a");
    assert_eq!(run("a\nb\nc\nd", "d2G"), "c\nd");
    assert_eq!(run("a b", "dl"), " b");
    assert_eq!(run("a b", "$dh"), "ab");
    assert_eq!(run("a b", "d_"), "");
    assert_eq!(run("a\nb", "jdj"), "a\nb");
    assert_eq!(run("héllo wörld", "wdw"), "héllo ");
    assert_eq!(run("日本語 text", "dw"), "text");
    assert_eq!(run("日本語", "lx"), "日語");
}

#[test]
fn searching() {
    let mut e = ed("foo bar\nbaz foo\nFoo foo");
    for (keys, want) in [
        ("/foo<CR>", (1, 4)),
        ("n", (2, 4)),
        ("n", (0, 0)),
        ("N", (2, 4)),
        ("?ba.<CR>", (1, 0)),
        ("n", (0, 4)),
        ("N", (1, 0)),
        ("gg*", (1, 4)),
        ("#", (0, 0)),
        ("/\\cfoo<CR>", (1, 4)),
        ("n", (2, 0)),
        ("/<CR>", (2, 4)),
        ("gg/o\\+ b<CR>", (0, 1)),
        ("/\\<foo$<CR>", (1, 4)),
        ("gg2/foo<CR>", (2, 4)),
    ] {
        feed(&mut e, keys);
        assert_eq!(cur(&e), want, "after {keys}");
    }
    feed(&mut e, "/nothing<CR>");
    assert_eq!(msg(&e), "E486: Pattern not found: nothing");
    feed(&mut e, "gg:set nowrapscan<CR>?foo<CR>");
    assert_eq!(cur(&e), (0, 0));
    feed(&mut e, ":set ws ic<CR>/FOO<CR>");
    assert_eq!(cur(&e), (1, 4));
    feed(&mut e, ":set scs<CR>/Foo<CR>");
    assert_eq!(cur(&e), (2, 0));
    assert_eq!(run("a foo b foo", "d/foo<CR>"), "foo b foo");
    assert_eq!(run("a foo b foo", "/foo<CR>dn"), "a foo");
    assert_eq!(run("a foo b foo", "$d?foo<CR>"), "a foo b o");
    assert_eq!(run("x\nfoo\ny", "d/foo<CR>"), "foo\ny");
    assert_eq!(run("a/b a/b", "/a\\/b<CR>x"), "a/b /b");
    assert_eq!(run("word other word", "*x"), "word other ord");
    assert_eq!(run("in inner in", "*iX<Esc>"), "in inner Xin");
    assert_eq!(run("in inner in", "g*iX<Esc>"), "in Xinner in");
}

#[test]
fn substitute() {
    assert_eq!(run("a a\na", ":s/a/b/<CR>"), "b a\na");
    assert_eq!(run("a a\na", ":s/a/b/g<CR>"), "b b\na");
    assert_eq!(run("a a\na", ":%s/a/b/g<CR>"), "b b\nb");
    assert_eq!(run("a a\na", ":2s/a/b<CR>"), "a a\nb");
    assert_eq!(run("ab", ":s/\\(a\\)\\(b\\)/\\2\\1/<CR>"), "ba");
    assert_eq!(run("ab", ":s/\\v(a)(b)/\\2-\\1-&/<CR>"), "b-a-ab");
    assert_eq!(run("foo bar", ":s/\\w\\+/\\u&/g<CR>"), "Foo Bar");
    assert_eq!(run("foo bar", ":s/\\w\\+/\\U&/<CR>"), "FOO bar");
    assert_eq!(run("a/b", ":s#/#-#<CR>"), "a-b");
    assert_eq!(run("a/b", ":s/\\//-/<CR>"), "a-b");
    assert_eq!(run("a,b,c", ":s/,/\\r/g<CR>"), "a\nb\nc");
    assert_eq!(run("a,b\nc,d", ":%s/,/\\r/<CR>"), "a\nb\nc\nd");
    assert_eq!(run("aXa", ":s/x/-/i<CR>"), "a-a");
    assert_eq!(run("abc", ":s/b//<CR>"), "ac");
    assert_eq!(run("abc", ":s/$/!/<CR>"), "abc!");
    assert_eq!(run("abc", ":s/^/> /<CR>"), "> abc");
    assert_eq!(run("abc", ":s/x*/-/g<CR>"), "-a-b-c-");
    assert_eq!(run("a.b", ":s/./x/g<CR>"), "xxx");
    assert_eq!(run("a.b", ":s/\\./x/g<CR>"), "axb");
    assert_eq!(run("a&b", ":s/b/[\\&]/<CR>"), "a&[&]");
    assert_eq!(run("aa\naa\naa", ":s/a/b/<CR>j:&&<CR>j&"), "ba\nba\nba");
    assert_eq!(run("aa\naa", ":s/a/b/g<CR>j:&&<CR>"), "bb\nbb");
    assert_eq!(run("aa\naa", ":s/a/b/g<CR>:%&&<CR>"), "bb\nbb");
    assert_eq!(run("aa\naa", ":s/a/b/g<CR>jg&"), "bb\nbb");
    assert_eq!(run("foo\nbar foo", "/foo<CR>:%s//x/<CR>"), "x\nbar x");
    assert_eq!(run("a\na\na\na", ":2,3s/a/b/<CR>"), "a\nb\nb\na");
    assert_eq!(run("a\na\na\na", ":s/a/b/ 2<CR>"), "b\nb\na\na");
    assert_eq!(run("a b", ":s/a/x/ | s/b/y/<CR>"), "x y");
    assert_eq!(run("a|b", ":s/a\\|b/x/g<CR>"), "x|x");
    let mut e = ed("a\na\na");
    feed(&mut e, ":%s/a/b/<CR>");
    assert_eq!(msg(&e), "3 substitutions on 3 lines");
    assert_eq!(cur(&e), (2, 0));
    feed(&mut e, ":%s/b//gn<CR>");
    assert_eq!(msg(&e), "3 matches on 3 lines");
    assert_eq!(text(&e), "b\nb\nb");
    feed(&mut e, ":s/zzz/y/<CR>");
    assert_eq!(msg(&e), "E486: Pattern not found: zzz");
    feed(&mut e, ":s/zzz/y/e<CR>");
    assert_eq!(msg(&e), "");
    feed(&mut e, "u");
    assert_eq!(text(&e), "a\na\na");
}

#[test]
fn global() {
    assert_eq!(run("a1\nb\na2\nc", ":g/a/d<CR>"), "b\nc");
    assert_eq!(run("a1\nb\na2\nc", ":v/a/d<CR>"), "a1\na2");
    assert_eq!(run("a1\nb\na2\nc", ":g!/a/d<CR>"), "a1\na2");
    assert_eq!(run("a\nb\nc", ":g/./m0<CR>"), "c\nb\na");
    assert_eq!(run("a\nb\na", ":g/a/s/a/x/<CR>"), "x\nb\nx");
    assert_eq!(run("a\nb\na", ":g/a/normal Ay<CR>"), "ay\nb\nay");
    assert_eq!(run("a\nb\nc\nd", ":g/b\\|d/normal ddkP<CR>"), "b\nd\na\nc");
    assert_eq!(run("a\nb\nc", ":g/b/t.<CR>"), "a\nb\nb\nc");
    assert_eq!(run("a\nb\nc\nd", ":2,3g/./d<CR>"), "a\nd");
    assert_eq!(run("a\n\nb\n\n", ":g/^$/d<CR>"), "a\nb");
    assert_eq!(run("a\na\na\na", ":g/a/j<CR>"), "a a\na a");
    assert_eq!(run("a\nb", ":g/a/d | s/b/c/<CR>"), "c");
    let mut e = ed("foo 1\nbar\nfoo 2");
    feed(&mut e, ":g/foo<CR>");
    assert_eq!(msg(&e), "foo 1\nfoo 2");
    feed(&mut e, ":g/foo/#<CR>");
    assert_eq!(msg(&e), "  1 foo 1\n  3 foo 2");
    feed(&mut e, ":g/zzz/d<CR>");
    assert_eq!(msg(&e), "E486: Pattern not found: zzz");
    // One undo step for the whole command.
    feed(&mut e, ":g/foo/d<CR>");
    assert_eq!(text(&e), "bar");
    feed(&mut e, "u");
    assert_eq!(text(&e), "foo 1\nbar\nfoo 2");
}

#[test]
fn ex_lines() {
    assert_eq!(run("a\nb\nc\nd", ":2,3d<CR>"), "a\nd");
    assert_eq!(run("a\nb\nc\nd", ":2;+1d<CR>"), "a\nd");
    assert_eq!(run("a\nb\nc\nd", ":.,$d<CR>"), "");
    assert_eq!(run("a\nb\nc\nd", ":2,d<CR>"), "c\nd");
    assert_eq!(run("a\nb\nc\nd", ":$d<CR>"), "a\nb\nc");
    assert_eq!(run("a\nb\nc\nd", ":%d<CR>"), "");
    assert_eq!(run("a\nb\nc\nd", ":d 2<CR>"), "c\nd");
    assert_eq!(run("a\nb\nc\nd", ":2d x|$put x<CR>"), "a\nc\nd\nb");
    assert_eq!(run("a\nb\nc\nd", ":/c/d<CR>"), "a\nb\nd");
    assert_eq!(run("a\nb\nc\nd", "G:?b?,.d<CR>"), "a");
    assert_eq!(run("a\nb\nc\nd", ":/b/,/c/d<CR>"), "a\nd");
    assert_eq!(run("a\nb\nc\nd", ":/b/+1d<CR>"), "a\nb\nd");
    assert_eq!(run("a\nb\nc\nd", "jmxgg:'x,$d<CR>"), "a");
    assert_eq!(run("a\nb\nc\nd", ":2ka<CR>:'ad<CR>"), "a\nc\nd");
    assert_eq!(run("a\nb\nc\nd", ":3,4m0<CR>"), "c\nd\na\nb");
    assert_eq!(run("a\nb\nc\nd", ":1m$<CR>"), "b\nc\nd\na");
    assert_eq!(run("a\nb\nc\nd", ":1,2m3<CR>"), "c\na\nb\nd");
    assert_eq!(run("a\nb\nc\nd", ":m+1<CR>"), "b\na\nc\nd");
    assert_eq!(run("a\nb", ":t.<CR>"), "a\na\nb");
    assert_eq!(run("a\nb", ":1,2t$<CR>"), "a\nb\na\nb");
    assert_eq!(run("a\nb", ":2co0<CR>"), "b\na\nb");
    assert_eq!(run("a\nb\nc", ":1,3j<CR>"), "a b c");
    assert_eq!(run("a\n b\nc", ":j!<CR>"), "a b\nc");
    assert_eq!(run("a\nb\nc", ":2,3><CR>"), "a\n\tb\n\tc");
    assert_eq!(run("a\nb\nc", ":2,3normal Ax<CR>"), "a\nbx\ncx");
    assert_eq!(run("a\nb\nc", ":normal 2ddp<CR>"), "c\na\nb");
    assert_eq!(run("a b", ":normal dwix<CR>"), "xb");
    assert_eq!(run("c\na\nb\na", ":sort<CR>"), "a\na\nb\nc");
    assert_eq!(run("c\na\nb\na", ":sort u<CR>"), "a\nb\nc");
    assert_eq!(run("c\na\nb\na", ":sort!<CR>"), "c\nb\na\na");
    assert_eq!(run("10\n9\n-1\nx2", ":sort n<CR>"), "-1\nx2\n9\n10");
    assert_eq!(run("c\nb\na\nz", ":1,3sort<CR>"), "a\nb\nc\nz");
    assert_eq!(run("a\nb", ":2<CR>x"), "a\n");
    assert_eq!(run("a\nb\nc", ":$<CR>x"), "a\nb\n");
    assert_eq!(run("a\nb\nc", ":+2<CR>x"), "a\nb\n");
    assert_eq!(
        run("a\nb\nc", ":yank<CR>:$put<CR>:0put<CR>"),
        "a\na\nb\nc\na"
    );
    assert_eq!(run("a\tb", ":set et ts=4<CR>:retab<CR>"), "a   b");
    assert_eq!(run("        a", ":retab<CR>"), "\ta");
    let mut e = ed("a\nb\nc");
    feed(&mut e, ":9d<CR>");
    assert_eq!(msg(&e), "E16: Invalid range");
    feed(&mut e, ":frobnicate<CR>");
    assert_eq!(msg(&e), "E492: Not an editor command: frobnicate");
    feed(&mut e, ":=<CR>");
    assert_eq!(msg(&e), "3");
    feed(&mut e, ":2,3p<CR>");
    assert_eq!(msg(&e), "b\nc");
    feed(&mut e, ":echo \"hi\"<CR>");
    assert_eq!(msg(&e), "hi");
    feed(&mut e, ":2m1<CR>");
    assert_eq!(text(&e), "a\nb\nc");
    feed(&mut e, ":1,2m1<CR>");
    assert_eq!(msg(&e), "E134: Cannot move a range of lines into itself");
}

#[test]
fn shell_commands() {
    assert_eq!(run("b\na\nc", ":%!sort<CR>"), "a\nb\nc");
    assert_eq!(run("b\na\nc", ":1,2!sort<CR>"), "a\nb\nc");
    assert_eq!(run("b\na\nc", "!jsort<CR>"), "a\nb\nc");
    assert_eq!(run("hello\nx", "!!tr a-z A-Z<CR>"), "HELLO\nx");
    assert_eq!(run("b\na\nc", "!Gsort -r<CR>"), "c\nb\na");
    assert_eq!(run("x", ":r !echo hi<CR>"), "x\nhi");
    assert_eq!(run("x", ":0r !printf 'a\\nb\\n'<CR>"), "a\nb\nx");
    assert_eq!(run("b\na", "!jsort<CR>:1d<CR>u"), "b\na");
    let mut e = ed("x");
    feed(&mut e, ":.!exit 3<CR>");
    assert!(msg(&e).starts_with("shell returned 3"), "{}", msg(&e));
    assert_eq!(text(&e), "x");
}

#[test]
fn macros() {
    assert_eq!(run("a\nb\nc", "qaA!<Esc>jq"), "a!\nb\nc");
    let mut e = ed("a\nb\nc\nd");
    // Recording needs typed keys; replaying a register is enough here.
    feed(&mut e, ":2<CR>");
    e.set_reg(Some('a'), "A!\x1bj".into(), false, false, false);
    feed(&mut e, "@a");
    assert_eq!(text(&e), "a\nb!\nc\nd");
    feed(&mut e, "@@");
    assert_eq!(text(&e), "a\nb!\nc!\nd");
    feed(&mut e, "gg3@a");
    assert_eq!(text(&e), "a!\nb!!\nc!!\nd");
    // A failing command stops a macro.
    e.set_reg(Some('b'), "0fzx".into(), false, false, false);
    feed(&mut e, "@b");
    assert_eq!(text(&e), "a!\nb!!\nc!!\nd");
    // Recursion runs until a motion fails.
    e.set_reg(Some('c'), "Ax\x1bj@c".into(), false, false, false);
    feed(&mut e, "gg@c");
    assert_eq!(text(&e), "a!x\nb!!x\nc!!x\ndx");
    feed(&mut e, "u");
    assert_eq!(text(&e), "a!\nb!!\nc!!\nd");
    feed(&mut e, ":s/a/z/<CR>j@:");
    assert_eq!(text(&e), "z!\nb!!\nc!!\nd");
    feed(&mut e, "gg\"dyy");
    e.set_reg(Some('e'), "dd".into(), false, false, false);
    feed(&mut e, "@e@e");
    assert_eq!(text(&e), "c!!\nd");
}

#[test]
fn recorded_macro_from_typed_keys() {
    let mut e = ed("a\nb\nc");
    e.fake.extend(parse_keys("qaA!<Esc>jq@a"));
    while !e.fake.is_empty() || !e.queue.is_empty() {
        e.step();
    }
    assert_eq!(text(&e), "a!\nb!\nc");
    assert_eq!(e.regs[&'a'].text, "A!\x1bj");
}

#[test]
fn mappings() {
    let mut e = ed("a\nb\nc\nd");
    feed(
        &mut e,
        ":nmap Q dd<CR>:imap jk <lt>Esc><CR>:nnoremap <lt>C-k> ix<lt>Esc><CR>:vmap q d<CR>:map gz G<CR>",
    );
    let typed = |e: &mut Editor, keys: &str| {
        e.fake.extend(parse_keys(keys));
        while !e.fake.is_empty() || !e.typeahead.is_empty() || !e.queue.is_empty() {
            e.step();
        }
    };
    typed(&mut e, "Q");
    assert_eq!(text(&e), "b\nc\nd");
    typed(&mut e, "ihijkx");
    assert_eq!(text(&e), "hb\nc\nd");
    typed(&mut e, "ijxk");
    assert_eq!(text(&e), "hjxkb\nc\nd");
    typed(&mut e, "<Esc><C-k>");
    assert_eq!(text(&e), "hjxxkb\nc\nd");
    typed(&mut e, "gzx");
    assert_eq!(text(&e), "hjxxkb\nc\n");
    typed(&mut e, "ggvlq");
    assert_eq!(text(&e), "xxkb\nc\n");
    // The right-hand side is not mapped again.
    typed(&mut e, ":nmap x dd<CR>:nmap dd x<CR>x");
    assert_eq!(text(&e), "c\n");
    typed(&mut e, ":nunmap x<CR>x");
    assert_eq!(text(&e), "\n");
    typed(&mut e, ":nunmap zz<CR>");
    assert_eq!(msg(&e), "E31: No such mapping");
}

#[test]
fn marks_and_jumps() {
    let mut e = ed("a\nb\n  c\nd\ne");
    feed(&mut e, "jjlmaggd'a");
    assert_eq!(text(&e), "d\ne");
    let mut e = ed("abcdef\nxyz");
    feed(&mut e, "llmajd`a");
    assert_eq!(text(&e), "abz");
    let mut e = ed("a\nb\nc\nd\ne");
    feed(&mut e, "3Gmxgg'x");
    assert_eq!(cur(&e), (2, 0));
    feed(&mut e, "''");
    assert_eq!(cur(&e), (0, 0));
    feed(&mut e, "G<C-o>");
    assert_eq!(cur(&e), (0, 0));
    feed(&mut e, "<C-o>");
    assert_eq!(cur(&e), (2, 0));
    feed(&mut e, "<Tab><Tab>");
    assert_eq!(cur(&e), (4, 0));
    feed(&mut e, "'q");
    assert_eq!(msg(&e), "E20: Mark not set");
    // Marks follow the text when lines above are removed or added.
    feed(&mut e, "4Gmyggdd'y");
    assert_eq!(cur(&e), (2, 0));
    feed(&mut e, "ggOnew<Esc>'y");
    assert_eq!(cur(&e), (3, 0));
}

#[test]
fn misc_edits() {
    assert_eq!(run("abc", "rx"), "xbc");
    assert_eq!(run("abc", "2rx"), "xxc");
    assert_eq!(run("abc", "5rx"), "abc");
    assert_eq!(run("a b", "lr<CR>"), "a\nb");
    assert_eq!(run("abc", "~"), "Abc");
    assert_eq!(run("abc", "2~~"), "ABC");
    assert_eq!(run("a\nb", "J"), "a b");
    assert_eq!(run("a\n  b", "J"), "a b");
    assert_eq!(run("a\n  b", "gJ"), "a  b");
    assert_eq!(run("a\nb\nc", "3J"), "a b c");
    assert_eq!(run("a \nb", "J"), "a b");
    assert_eq!(run("f(\n)", "J"), "f()");
    assert_eq!(run("\nb", "J"), "b");
    assert_eq!(run("one two", "gUiw"), "ONE two");
    assert_eq!(run("one two", "gUU"), "ONE TWO");
    assert_eq!(run("one two", "gUgU"), "ONE TWO");
    assert_eq!(run("ONE two", "g~~"), "one TWO");
    assert_eq!(run("ONE\nTWO\nx", "guj"), "one\ntwo\nx");
    assert_eq!(run("ONE\nTWO\nX", "Gkgugg"), "one\ntwo\nX");
    assert_eq!(run("abc", "g??"), "nop");
    assert_eq!(run("x 9 y", "<C-a>"), "x 10 y");
    assert_eq!(run("x 9 y", "5<C-x>"), "x 4 y");
    assert_eq!(run("x -1 y", "3<C-a>"), "x 2 y");
    assert_eq!(run("x 0 y", "<C-x>"), "x -1 y");
    assert_eq!(run("0xff", "<C-a>"), "0x100");
    assert_eq!(run("a1 b2", "$<C-a>"), "a1 b3");
    assert_eq!(run("none", "<C-a>"), "none");
    assert_eq!(
        run("aaa bbb ccc ddd", ":set tw=8<CR>gqq"),
        "aaa bbb\nccc ddd"
    );
    assert_eq!(run("a\nb\n\nc\nd", "gqG"), "a b\n\nc d");
    assert_eq!(
        run("", ":set tw=10<CR>iaaa bbb ccc ddd<Esc>"),
        "aaa bbb\nccc ddd"
    );
    assert_eq!(run("a b", "wi<C-o>~x<Esc>"), "a Bx");
    let mut e = ed("héllo");
    feed(&mut e, "lga");
    assert_eq!(
        msg(&e),
        "<é> 233, Hex e9, Oct 351, LATIN SMALL LETTER E WITH ACUTE"
    );
}

#[test]
fn registers() {
    let mut e = ed("one\ntwo\nthree");
    feed(&mut e, "yiwjdd");
    assert_eq!(e.regs[&'0'].text, "one");
    assert_eq!(e.regs[&'1'].text, "two\n");
    assert_eq!(e.regs[&'"'].text, "two\n");
    feed(&mut e, "x");
    assert_eq!(e.regs[&'-'].text, "t");
    assert_eq!(e.regs[&'1'].text, "two\n");
    feed(&mut e, "dd");
    assert_eq!(e.regs[&'1'].text, "hree\n");
    assert_eq!(e.regs[&'2'].text, "two\n");
    feed(&mut e, "\"_dd");
    assert_eq!(e.regs[&'"'].text, "hree\n");
    feed(&mut e, ":reg<CR>");
    assert!(msg(&e).contains("\"1   hree$"), "{}", msg(&e));
    feed(&mut e, "\"zp");
    assert_eq!(msg(&e), "E353: Nothing in register z");
    feed(&mut e, ":s/x/y/e<CR>ix<Esc>");
    assert_eq!(e.get_reg(Some(':')).unwrap().text, "s/x/y/e");
    assert_eq!(e.get_reg(Some('.')).unwrap().text, "x");
}

#[test]
fn buffers_and_windows() {
    let dir = std::env::temp_dir().join(format!("rsvi-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (fa, fb) = (dir.join("a.txt"), dir.join("b.rs"));
    std::fs::write(&fa, "alpha\n").unwrap();
    std::fs::write(&fb, "fn main() {}\n").unwrap();
    let mut e = ed("");
    feed(&mut e, &format!(":e {}<CR>", fa.display()));
    assert_eq!(text(&e), "alpha");
    assert_eq!(e.bufs.len(), 1, "the empty start buffer is dropped");
    feed(&mut e, &format!(":e {}<CR>", fb.display()));
    assert_eq!(text(&e), "fn main() {}");
    assert_eq!(e.buf().lang.map(|l| l.name), Some("rust"));
    feed(&mut e, "<C-^>");
    assert_eq!(text(&e), "alpha");
    feed(&mut e, "x:bn<CR>");
    assert_eq!(
        msg(&e),
        "E37: No write since last change (add ! to override)"
    );
    feed(&mut e, ":w<CR>");
    assert!(msg(&e).ends_with("1L, 5B written"), "{}", msg(&e));
    assert_eq!(std::fs::read_to_string(&fa).unwrap(), "lpha\n");
    feed(&mut e, ":bn<CR>");
    assert_eq!(text(&e), "fn main() {}");
    feed(&mut e, ":b a.txt<CR>ggix<Esc>:set hidden<CR>:bp<CR>:q<CR>");
    assert!(msg(&e).starts_with("E162"), "{}", msg(&e));
    assert!(!e.quit);
    feed(&mut e, ":wa<CR>:q<CR>");
    assert!(e.quit);
    assert_eq!(std::fs::read_to_string(&fa).unwrap(), "xlpha\n");

    let mut e = ed("one\ntwo");
    feed(&mut e, ":sp<CR>");
    assert_eq!(e.wins.len(), 2);
    feed(&mut e, "dd<C-w>j");
    assert_eq!(text(&e), "two");
    feed(&mut e, ":vs<CR><C-w>l<C-w>k");
    assert_eq!(e.wins.len(), 3);
    let top = e.cur_win;
    feed(&mut e, "<C-w>j<C-w>h<C-w>w<C-w>W<C-w>t");
    assert_eq!(e.cur_win, top);
    feed(&mut e, ":q<CR>");
    assert_eq!(e.wins.len(), 2);
    feed(&mut e, ":only<CR>:q<CR>");
    assert!(msg(&e).starts_with("E37"));
    feed(&mut e, &format!(":w {}<CR>", dir.join("new.txt").display()));
    feed(&mut e, ":new<CR>ihi<Esc>:wq<CR>");
    assert_eq!(msg(&e), "E32: No file name");
    feed(&mut e, ":q!<CR>");
    assert_eq!(e.wins.len(), 1);
    feed(&mut e, &format!(":r {}<CR>", fb.display()));
    assert_eq!(text(&e), "two\nfn main() {}");
    feed(
        &mut e,
        &format!(":2w! {}<CR>:e! {}<CR>", fa.display(), fa.display()),
    );
    assert_eq!(text(&e), "fn main() {}");
    feed(&mut e, ":bd<CR>:ls<CR>");
    assert!(!msg(&e).contains("a.txt"), "{}", msg(&e));
    feed(&mut e, ":help<CR>");
    assert_eq!(e.wins.len(), 2);
    assert!(text(&e).starts_with("# rsvi"));
    feed(&mut e, "dd:q<CR>:qa!<CR>");
    assert!(e.quit);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn options() {
    let mut e = ed("x");
    feed(&mut e, ":set nu ts=4 noai<CR>:set ts? nu? ai?<CR>");
    assert_eq!(msg(&e), "  ts=4\n  nu\nnoai");
    feed(&mut e, ":set nonu! sw+=2<CR>");
    assert_eq!(msg(&e), "E518: Unknown option: nonu");
    feed(&mut e, ":set invnu sw+=2<CR>:set sw?<CR>");
    assert_eq!(msg(&e), "  sw=10");
    assert!(!e.opts.number);
    feed(&mut e, ":set mouse=a<CR>");
    assert_eq!(msg(&e), "E538: No mouse support");
    feed(
        &mut e,
        ":set nocompatible ttyfast bs=2<CR>:set ft=rust<CR>:set ft?<CR>",
    );
    assert_eq!(msg(&e), "  filetype=rust");
    feed(&mut e, ":set bogus<CR>");
    assert_eq!(msg(&e), "E518: Unknown option: bogus");
}

#[test]
fn rendering() {
    let mut e = ed("fn main() {\n\tlet x = 1;\n}\n");
    feed(&mut e, ":set nu ts=4 ls=2<CR>");
    e.render();
    assert_eq!(e.term.row_text(0).trim_end(), "  1 fn main() {");
    assert_eq!(e.term.row_text(1).trim_end(), "  2     let x = 1;");
    assert_eq!(e.term.row_text(3).trim_end(), "~");
    assert!(e.term.row_text(8).starts_with(" [No Name]"));
    feed(&mut e, "x");
    e.render();
    assert!(
        e.term.row_text(8).starts_with(" [No Name] [+]"),
        "{}",
        e.term.row_text(8)
    );

    // Long lines wrap; with nowrap the window scrolls sideways.
    let long: String = (0..100)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let mut e = ed(&format!("{long}\nshort"));
    e.render();
    assert_eq!(e.term.row_text(0), &long[..40]);
    assert_eq!(e.term.row_text(2).trim_end(), &long[80..]);
    assert_eq!(e.term.row_text(3).trim_end(), "short");
    feed(&mut e, ":set nowrap<CR>$");
    e.render();
    assert_eq!(e.term.row_text(0), &long[60..]);
    assert_eq!(e.term.row_text(1).trim_end(), "");
    feed(&mut e, "0");
    e.render();
    assert_eq!(e.term.row_text(1).trim_end(), "short");

    // Scrolling follows the cursor.
    let many: String = (1..=50).map(|i| format!("line {i}\n")).collect();
    let mut e = ed(&many);
    feed(&mut e, "G");
    e.render();
    assert_eq!(e.term.row_text(8).trim_end(), "line 50");
    assert_eq!(e.term.row_text(0).trim_end(), "line 42");
    feed(&mut e, "ggzt<C-d>");
    e.render();
    assert_eq!(cur(&e), (4, 0));
    assert_eq!(e.term.row_text(0).trim_end(), "line 5");
    feed(&mut e, "<C-f>");
    e.render();
    assert_eq!(e.term.row_text(0).trim_end(), "line 12");
    feed(&mut e, "25Gzz");
    e.render();
    assert_eq!(e.term.row_text(4).trim_end(), "line 25");
    feed(&mut e, "zb");
    e.render();
    assert_eq!(e.term.row_text(8).trim_end(), "line 25");
    feed(&mut e, "<C-e><C-e>");
    e.render();
    assert_eq!(cur(&e).0, 24);
    assert_eq!(e.term.row_text(6).trim_end(), "line 25");
    feed(&mut e, "HjL");
    assert_eq!(cur(&e).0, 26);
    feed(&mut e, "M");
    assert_eq!(cur(&e).0, 22);
    feed(&mut e, ":set so=3<CR>gg");
    e.render();
    feed(&mut e, "7j");
    e.render();
    assert_eq!(e.term.row_text(0).trim_end(), "line 3");

    // Splits draw both windows with status lines and a separator.
    let mut e = ed("left");
    feed(&mut e, ":vs<CR>");
    e.render();
    let row = e.term.row_text(0);
    assert!(row.starts_with("left") && row.contains("│left"), "{row}");
    assert_eq!(e.term.row_text(8).matches("[No Name]").count(), 2);
}

#[test]
fn wide_and_odd_text() {
    let mut e = ed("日本語\tx\n\u{1}ctl\ne\u{301}!");
    e.render();
    assert_eq!(e.term.row_text(0).trim_end(), "日本語  x");
    assert_eq!(e.term.row_text(1).trim_end(), "^Actl");
    assert_eq!(e.term.row_text(2).trim_end(), "e\u{301}!");
    feed(&mut e, "$");
    assert_eq!(e.cursor(), Pos::new(0, 10));
    feed(&mut e, "jx");
    assert_eq!(text(&e), "日本語\tx\n\u{1}ct\ne\u{301}!");
    feed(&mut e, ":set list<CR>");
    e.render();
    assert_eq!(e.term.row_text(0).trim_end(), "日本語>-x$");
}

#[test]
fn cell_widths() {
    use crate::term::char_cells;
    for (c, w) in [
        ('a', 1),
        ('é', 1),
        ('\u{301}', 0),  // combining acute
        ('\u{20dd}', 0), // enclosing circle
        ('\u{200d}', 0), // zero width joiner
        ('\u{fe0f}', 0), // variation selector
        ('\u{1161}', 0), // Hangul medial vowel
        ('\u{600}', 1),  // Arabic number sign
        ('日', 2),
        ('한', 2),
        ('Ａ', 2),
        ('😀', 2),
        ('ｱ', 1),       // halfwidth katakana
        ('¡', 1),       // ambiguous width
        ('\u{93e}', 1), // spacing mark
    ] {
        assert_eq!(char_cells(c), w, "U+{:04X}", c as u32);
    }
}

/// A family emoji (three people joined), a flag, a decomposed é, Korean
/// written with conjoining jamo, and Devanagari with a vowel sign.
const FAMILY: &str = "👨\u{200d}👩\u{200d}👧";
const FLAG: &str = "🇯🇵";

#[test]
fn grapheme_clusters() {
    // The cursor steps over whole characters.
    let line = format!("a{FAMILY}b{FLAG}e\u{301}c");
    let mut e = ed(&line);
    let stops: Vec<usize> = (0..6)
        .map(|_| {
            let c = e.cursor().col;
            feed(&mut e, "l");
            c
        })
        .collect();
    let fam = 1 + FAMILY.len();
    assert_eq!(
        stops,
        [
            0,
            1,
            fam,
            fam + 1,
            fam + 1 + FLAG.len(),
            fam + 1 + FLAG.len() + 3
        ]
    );
    feed(&mut e, "0lh");
    assert_eq!(e.cursor().col, 0);
    feed(&mut e, "$hh");
    assert_eq!(e.cursor().col, fam + 1);

    // Deleting, replacing and yanking take the whole character.
    assert_eq!(run(&line, "lx"), format!("ab{FLAG}e\u{301}c"));
    assert_eq!(run(&line, "$hx"), format!("a{FAMILY}b{FLAG}c"));
    assert_eq!(run(&line, "$X"), format!("a{FAMILY}b{FLAG}c"));
    assert_eq!(run(&line, "3lrz"), format!("a{FAMILY}bze\u{301}c"));
    assert_eq!(
        run(&line, "lylP"),
        format!("a{FAMILY}{FAMILY}b{FLAG}e\u{301}c")
    );
    assert_eq!(run(&line, "lvly$p"), format!("{line}{FAMILY}b"));
    assert_eq!(run(&line, "ld2l"), format!("a{FLAG}e\u{301}c"));
    assert_eq!(run(&line, "A<BS><BS>!<Esc>"), format!("a{FAMILY}b{FLAG}!"));
    assert_eq!(run(&line, "lRxy<Esc>"), format!("axy{FLAG}e\u{301}c"));
    assert_eq!(run(&line, "lRxy<BS><BS><Esc>"), line);
    assert_eq!(run(&line, "l3~"), format!("a{FAMILY}B{FLAG}e\u{301}c"));
    assert_eq!(run("e\u{301}e\u{301}", "vy$p"), "e\u{301}e\u{301}e\u{301}");
    assert_eq!(
        run("가각", "lx"),
        "가",
        "jamo syllables are one character each"
    );
    assert_eq!(run("\u{1100}\u{1161}\u{11a8}x", "x"), "x");
    assert_eq!(run("कि!", "x"), "!");

    // Search and other jumps never leave the cursor inside a character.
    let mut e = ed(&format!("xx{FAMILY}yy"));
    feed(&mut e, "/👩<CR>");
    assert_eq!(e.cursor().col, 2);
    feed(&mut e, "0f👧");
    assert_eq!(e.cursor().col, 2);
}

#[test]
fn cluster_rendering() {
    let mut e = ed(&format!(
        "a{FAMILY}b{FLAG}c\n{FAMILY}{FAMILY}\n\u{301}x\n❤\u{fe0f}!"
    ));
    e.render();
    // Each sequence takes two cells; the cluster stays whole in its cell.
    assert_eq!(e.term.row_text(0).trim_end(), format!("a{FAMILY}b{FLAG}c"));
    assert_eq!(
        e.term.row_text(0).chars().filter(|c| *c == ' ').count(),
        40 - 7
    );
    assert_eq!(e.term.row_text(2).trim_end(), " \u{301}x");
    assert_eq!(e.term.row_text(3).trim_end(), "❤\u{fe0f}!");
    feed(&mut e, "$");
    assert_eq!(
        crate::buffer::vcol_of(&e.buf().lines[0], e.cursor().col, 8),
        6
    );
    // Block selections cut on display columns.
    assert_eq!(run(&format!("{FAMILY}x\nabc"), "<C-v>jld"), "x\nc");
    assert_eq!(
        run(&format!("{FAMILY}x\nabc"), "jll<C-v>kd"),
        format!("{FAMILY}\nab")
    );
}

#[test]
fn case_mapping() {
    assert_eq!(run("straße", "gUU"), "STRASSE");
    assert_eq!(run("ǅ ǆ Ǆ", "g~~"), "ǆ Ǆ ǆ");
    assert_eq!(run("ÉCOLE Ωmega", "guu"), "école ωmega");
    assert_eq!(run("ﬁn", "~"), "FIn");
    assert_eq!(run("élan", ":s/\\w\\+/\\u&/<CR>"), "Élan");
    assert_eq!(run("b\nÄ\na\nä\nB", ":sort i<CR>"), "a\nb\nB\nÄ\nä");
    assert_eq!(run("b\nÄ\na\nä\nB", ":sort iu<CR>"), "a\nb\nÄ");
    assert_eq!(run("b\nÄ\na\nz\nB", ":sort<CR>"), "B\na\nb\nz\nÄ");
    assert_eq!(run("b\nÄ\na\nz\nB", ":sort l<CR>"), "a\nÄ\nb\nB\nz");
    // Smart case notices capitals outside ASCII.
    let mut e = ed("école\nÉcole");
    feed(&mut e, ":set ic scs<CR>/École<CR>");
    assert_eq!(cur(&e), (1, 0));
    feed(&mut e, "/école<CR>");
    assert_eq!(cur(&e), (0, 0));
}

#[test]
fn word_classes() {
    // Scripts written without spaces break into words where the script
    // changes.
    assert_eq!(run("日本語のテキストです", "dw"), "のテキストです");
    assert_eq!(run("日本語のテキストです", "wdw"), "日本語テキストです");
    assert_eq!(run("日本語のテキストです", "wwdiw"), "日本語のです");
    assert_eq!(run("コーヒーを飲む", "dw"), "を飲む");
    assert_eq!(run("한국어 text", "dw"), "text");
    assert_eq!(run("naïve café", "dw"), "café");
    assert_eq!(run("cafe\u{301} au lait", "dw"), "au lait");
    assert_eq!(run("cafe\u{301} au lait", "diw"), " au lait");
    assert_eq!(run("x😀y", "wdw"), "xy");
    assert_eq!(run("привет, мир", "wdw"), "приветмир");
    assert_eq!(run("a_b٣ c", "dw"), "c");
    assert_eq!(run("über uns", "*x"), "ber uns");
}

#[test]
fn sentences() {
    let text = "One two. Three four!  Five\nsix? Seven.\n\nNext para. Last one.";
    let mut e = ed(text);
    for (keys, want) in [
        (")", (0, 9)),
        (")", (0, 22)),
        (")", (1, 5)),
        (")", (2, 0)),
        (")", (3, 0)),
        (")", (3, 11)),
        (")", (3, 19)),
        ("(", (3, 11)),
        ("(", (3, 0)),
        ("(", (2, 0)),
        ("(", (1, 5)),
        ("(", (0, 22)),
        ("2(", (0, 0)),
        ("3)", (1, 5)),
        ("gg4l(", (0, 0)),
        ("``", (0, 4)),
    ] {
        feed(&mut e, keys);
        assert_eq!(cur(&e), want, "after {keys}");
    }
    feed(&mut e, "gg(");
    assert_eq!(cur(&e), (0, 0));
    assert_eq!(
        run(text, "d)"),
        "Three four!  Five\nsix? Seven.\n\nNext para. Last one."
    );
    assert_eq!(
        run(text, "wwwwd("),
        "One two. four!  Five\nsix? Seven.\n\nNext para. Last one."
    );
    assert_eq!(
        run(text, "wwwdis"),
        "One two.   Five\nsix? Seven.\n\nNext para. Last one."
    );
    assert_eq!(
        run(text, "wwwdas"),
        "One two. Five\nsix? Seven.\n\nNext para. Last one."
    );
    assert_eq!(
        run(text, "wwwd2as"),
        "One two. Seven.\n\nNext para. Last one."
    );
    assert_eq!(
        run(text, "jcisX<Esc>"),
        "One two. Three four!  X Seven.\n\nNext para. Last one."
    );
    assert_eq!(
        run(text, "G$das"),
        "One two. Three four!  Five\nsix? Seven.\n\nNext para."
    );
    assert_eq!(
        run(text, "wwwvisy$p").lines().next(),
        Some("One two. Three four!  FiveThree four!")
    );
    assert_eq!(run(text, "jjdis"), text);
    // Abbreviations and decimals do not end a sentence.
    assert_eq!(run("It costs 3.5 units, e.g. here. Done.", "d)"), "Done.");
    assert_eq!(run("これは文です。次の文です。", "d)"), "次の文です。");
}

#[test]
fn character_info() {
    let mut e = ed(&format!("€e\u{301}{FLAG}"));
    feed(&mut e, "ga");
    assert_eq!(msg(&e), "<€> 8364, Hex 20ac, Oct 20254, EURO SIGN");
    feed(&mut e, "lga");
    assert_eq!(
        msg(&e),
        "<e> 101, Hex 65, Oct 145, LATIN SMALL LETTER E  < \u{301}> 769, Hex 301, Oct 1401, COMBINING ACUTE ACCENT"
    );
    feed(&mut e, "lga");
    assert!(
        msg(&e).contains("REGIONAL INDICATOR SYMBOL LETTER J") && msg(&e).contains("LETTER P"),
        "{}",
        msg(&e)
    );
}
