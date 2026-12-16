//! A small table-driven lexer for syntax highlighting.
//!
//! One pass per line; the only state carried between lines is "inside a
//! block comment" or "inside a multi-line string".

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hl {
    #[default]
    Normal,
    Comment,
    Str,
    Number,
    Keyword,
    Type,
    Const,
    Func,
    PreProc,
    Special,
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Normal,
    /// Inside a block comment, with nesting depth.
    Comment(u8),
    /// Inside the string kind with this index in `Lang::strings`.
    Str(u8),
}

pub struct StrDef {
    open: &'static str,
    close: &'static str,
    multiline: bool,
    escape: bool,
}

const fn sd(open: &'static str, close: &'static str, multiline: bool, escape: bool) -> StrDef {
    StrDef {
        open,
        close,
        multiline,
        escape,
    }
}

/// `#` at the start of a line begins a preprocessor directive.
const PREPROC: u8 = 1;
/// Rust: `'a'` is a char, `'a` a lifetime, `name!` a macro.
const RUST: u8 = 2;
/// Identifiers starting with an uppercase letter are types.
const UPPER_TYPES: u8 = 4;
/// `name(` is a function.
const FUNCS: u8 = 8;
/// `$name` and `${...}` are variables.
const DOLLAR: u8 = 16;
/// `key:` at the start of a line (YAML); identifiers may contain `-`.
const KEY_COLON: u8 = 32;
/// `key =` (TOML, INI).
const KEY_EQ: u8 = 64;
const MARKDOWN: u8 = 128;

pub struct Lang {
    pub name: &'static str,
    exts: &'static [&'static str],
    files: &'static [&'static str],
    line_comments: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    nested: bool,
    strings: &'static [StrDef],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    consts: &'static [&'static str],
    flags: u8,
}

const C_STRINGS: &[StrDef] = &[sd("\"", "\"", false, true), sd("'", "'", false, true)];
const C_KEYWORDS: &[&str] = &[
    "auto",
    "break",
    "case",
    "const",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extern",
    "for",
    "goto",
    "if",
    "inline",
    "register",
    "restrict",
    "return",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "volatile",
    "while",
    "class",
    "namespace",
    "template",
    "typename",
    "public",
    "private",
    "protected",
    "virtual",
    "override",
    "final",
    "new",
    "delete",
    "try",
    "catch",
    "throw",
    "using",
    "operator",
    "friend",
    "explicit",
    "constexpr",
    "noexcept",
    "this",
    "static_cast",
    "dynamic_cast",
    "const_cast",
    "reinterpret_cast",
    "decltype",
    "mutable",
];
const C_TYPES: &[&str] = &[
    "void",
    "char",
    "short",
    "int",
    "long",
    "float",
    "double",
    "signed",
    "unsigned",
    "bool",
    "size_t",
    "ssize_t",
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uintptr_t",
    "intptr_t",
    "off_t",
    "FILE",
    "wchar_t",
    "string",
    "vector",
];

pub static LANGS: &[Lang] = &[
    Lang {
        name: "rust",
        exts: &["rs"],
        files: &[],
        line_comments: &["//"],
        block: Some(("/*", "*/")),
        nested: true,
        strings: &[
            sd("r#\"", "\"#", true, false),
            sd("r\"", "\"", true, false),
            sd("b\"", "\"", true, true),
            sd("\"", "\"", true, true),
        ],
        keywords: &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
            "mut", "pub", "ref", "return", "self", "static", "struct", "super", "trait", "type",
            "unsafe", "use", "where", "while",
        ],
        types: &[
            "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32",
            "i64", "i128", "isize", "f32", "f64", "Self",
        ],
        consts: &["true", "false", "None", "Some", "Ok", "Err"],
        flags: RUST | UPPER_TYPES | FUNCS,
    },
    Lang {
        name: "c",
        exts: &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "hxx", "m"],
        files: &[],
        line_comments: &["//"],
        block: Some(("/*", "*/")),
        nested: false,
        strings: C_STRINGS,
        keywords: C_KEYWORDS,
        types: C_TYPES,
        consts: &["true", "false", "NULL", "nullptr"],
        flags: PREPROC | FUNCS,
    },
    Lang {
        name: "go",
        exts: &["go"],
        files: &[],
        line_comments: &["//"],
        block: Some(("/*", "*/")),
        nested: false,
        strings: &[
            sd("`", "`", true, false),
            sd("\"", "\"", false, true),
            sd("'", "'", false, true),
        ],
        keywords: &[
            "break",
            "case",
            "chan",
            "const",
            "continue",
            "default",
            "defer",
            "else",
            "fallthrough",
            "for",
            "func",
            "go",
            "goto",
            "if",
            "import",
            "interface",
            "map",
            "package",
            "range",
            "return",
            "select",
            "struct",
            "switch",
            "type",
            "var",
        ],
        types: &[
            "bool",
            "byte",
            "rune",
            "string",
            "error",
            "int",
            "int8",
            "int16",
            "int32",
            "int64",
            "uint",
            "uint8",
            "uint16",
            "uint32",
            "uint64",
            "uintptr",
            "float32",
            "float64",
            "complex64",
            "complex128",
            "any",
        ],
        consts: &["true", "false", "nil", "iota"],
        flags: FUNCS,
    },
    Lang {
        name: "python",
        exts: &["py", "pyi"],
        files: &[],
        line_comments: &["#"],
        block: None,
        nested: false,
        strings: &[
            sd("\"\"\"", "\"\"\"", true, true),
            sd("'''", "'''", true, true),
            sd("\"", "\"", false, true),
            sd("'", "'", false, true),
        ],
        keywords: &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in",
            "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
            "with", "yield", "match", "case",
        ],
        types: &[
            "int", "float", "str", "bytes", "bool", "list", "dict", "set", "tuple", "object",
        ],
        consts: &["True", "False", "None", "self"],
        flags: FUNCS,
    },
    Lang {
        name: "javascript",
        exts: &["js", "mjs", "cjs", "jsx", "ts", "tsx"],
        files: &[],
        line_comments: &["//"],
        block: Some(("/*", "*/")),
        nested: false,
        strings: &[
            sd("`", "`", true, true),
            sd("\"", "\"", false, true),
            sd("'", "'", false, true),
        ],
        keywords: &[
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "debugger",
            "default",
            "delete",
            "do",
            "else",
            "export",
            "extends",
            "finally",
            "for",
            "from",
            "function",
            "if",
            "import",
            "in",
            "instanceof",
            "let",
            "new",
            "of",
            "return",
            "static",
            "super",
            "switch",
            "this",
            "throw",
            "try",
            "typeof",
            "var",
            "void",
            "while",
            "with",
            "yield",
            "interface",
            "type",
            "enum",
            "implements",
            "namespace",
            "declare",
            "readonly",
            "as",
            "public",
            "private",
            "protected",
        ],
        types: &[
            "string", "number", "boolean", "any", "unknown", "never", "object", "symbol", "bigint",
        ],
        consts: &["true", "false", "null", "undefined", "NaN", "Infinity"],
        flags: FUNCS | UPPER_TYPES,
    },
    Lang {
        name: "sh",
        exts: &["sh", "bash", "zsh", "ebuild", "eclass"],
        files: &[".bashrc", ".zshrc", ".profile", "PKGBUILD"],
        line_comments: &["#"],
        block: None,
        nested: false,
        strings: &[sd("\"", "\"", true, true), sd("'", "'", true, false)],
        keywords: &[
            "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
            "esac", "in", "function", "return", "local", "export", "readonly", "declare", "set",
            "unset", "shift", "exit", "break", "continue", "source", "eval", "exec", "trap",
        ],
        types: &[],
        consts: &["true", "false"],
        flags: DOLLAR,
    },
    Lang {
        name: "make",
        exts: &["mk"],
        files: &["Makefile", "makefile", "GNUmakefile"],
        line_comments: &["#"],
        block: None,
        nested: false,
        strings: &[sd("\"", "\"", false, true), sd("'", "'", false, false)],
        keywords: &[
            "ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "include", "define", "endef",
            "export",
        ],
        types: &[],
        consts: &[],
        flags: DOLLAR | KEY_COLON,
    },
    Lang {
        name: "toml",
        exts: &["toml", "ini", "cfg", "conf"],
        files: &["Cargo.lock"],
        line_comments: &["#", ";"],
        block: None,
        nested: false,
        strings: &[
            sd("\"\"\"", "\"\"\"", true, true),
            sd("'''", "'''", true, false),
            sd("\"", "\"", false, true),
            sd("'", "'", false, false),
        ],
        keywords: &[],
        types: &[],
        consts: &["true", "false"],
        flags: KEY_EQ,
    },
    Lang {
        name: "json",
        exts: &["json", "jsonc"],
        files: &[],
        line_comments: &["//"],
        block: None,
        nested: false,
        strings: &[sd("\"", "\"", false, true)],
        keywords: &[],
        types: &[],
        consts: &["true", "false", "null"],
        flags: 0,
    },
    Lang {
        name: "yaml",
        exts: &["yaml", "yml"],
        files: &[],
        line_comments: &["#"],
        block: None,
        nested: false,
        strings: &[sd("\"", "\"", false, true), sd("'", "'", false, false)],
        keywords: &[],
        types: &[],
        consts: &["true", "false", "null", "yes", "no"],
        flags: KEY_COLON,
    },
    Lang {
        name: "markdown",
        exts: &["md", "markdown"],
        files: &[],
        line_comments: &[],
        block: None,
        nested: false,
        strings: &[sd("```", "```", true, false)],
        keywords: &[],
        types: &[],
        consts: &[],
        flags: MARKDOWN,
    },
    Lang {
        name: "vim",
        exts: &["vim"],
        files: &[".rsvirc", "rsvirc", ".vimrc", ".exrc"],
        line_comments: &["\""],
        block: None,
        nested: false,
        strings: &[sd("'", "'", false, false)],
        keywords: &[
            "set", "map", "nmap", "imap", "vmap", "noremap", "nnoremap", "inoremap", "vnoremap",
            "syntax", "source", "unmap",
        ],
        types: &[],
        consts: &[],
        flags: 0,
    },
];

pub fn by_name(name: &str) -> Option<&'static Lang> {
    let name = match name {
        "cpp" | "objc" => "c",
        "typescript" | "ts" | "js" => "javascript",
        "bash" | "zsh" => "sh",
        "ini" | "conf" => "toml",
        "rs" => "rust",
        "py" => "python",
        "md" => "markdown",
        n => n,
    };
    LANGS.iter().find(|l| l.name == name)
}

/// Picks a language from the file name, falling back to a `#!` line.
pub fn detect(path: &Path, first_line: &str) -> Option<&'static Lang> {
    let file = path.file_name().and_then(|f| f.to_str()).unwrap_or("");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if let Some(l) = LANGS
        .iter()
        .find(|l| l.files.contains(&file) || (!ext.is_empty() && l.exts.contains(&ext)))
    {
        return Some(l);
    }
    let shebang = first_line.strip_prefix("#!")?;
    let prog = shebang
        .split(['/', ' '])
        .rfind(|s| !s.is_empty() && !s.starts_with('-'))?;
    match prog {
        p if p.starts_with("python") => by_name("python"),
        "sh" | "bash" | "zsh" | "dash" | "ksh" => by_name("sh"),
        "node" | "deno" | "bun" => by_name("javascript"),
        _ => None,
    }
}

fn paint(out: &mut Option<&mut Vec<Hl>>, from: usize, to: usize, h: Hl) {
    if let Some(o) = out {
        let to = to.min(o.len());
        if from < to {
            o[from..to].fill(h);
        }
    }
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn markdown(line: &str, state: State, out: &mut Option<&mut Vec<Hl>>) -> State {
    let n = line.len();
    let t = line.trim_start();
    if t.starts_with("```") {
        paint(out, 0, n, Hl::Special);
        return if state == State::Normal {
            State::Str(0)
        } else {
            State::Normal
        };
    }
    if state != State::Normal {
        paint(out, 0, n, Hl::Str);
        return state;
    }
    if t.starts_with('#') {
        paint(out, 0, n, Hl::Title);
    } else if t.starts_with('>') {
        paint(out, 0, n, Hl::Comment);
    } else {
        let lead = n - t.len();
        if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
            paint(out, lead, lead + 1, Hl::Special);
        }
        let b = line.as_bytes();
        let mut i = 0;
        while i < n {
            if b[i] == b'`'
                && let Some(j) = line[i + 1..].find('`')
            {
                paint(out, i, i + j + 2, Hl::Str);
                i += j + 2;
                continue;
            }
            i += 1;
        }
    }
    State::Normal
}

/// Lexes one line. When `out` is given it receives one class per byte.
/// Returns the state at the start of the next line.
pub fn highlight(
    lang: &Lang,
    line: &str,
    mut state: State,
    mut out: Option<&mut Vec<Hl>>,
) -> State {
    let b = line.as_bytes();
    let n = b.len();
    if let Some(o) = out.as_mut() {
        o.clear();
        o.resize(n, Hl::Normal);
    }
    let out = &mut out;
    if lang.flags & MARKDOWN != 0 {
        return markdown(line, state, out);
    }
    let mut i = 0;
    'outer: loop {
        match state {
            State::Comment(depth) => {
                let Some((open, close)) = lang.block else {
                    return State::Normal;
                };
                let start = i;
                let mut d = depth;
                loop {
                    if i >= n {
                        paint(out, start, n, Hl::Comment);
                        return State::Comment(d);
                    }
                    if b[i..].starts_with(close.as_bytes()) {
                        i += close.len();
                        d -= 1;
                        if d == 0 {
                            break;
                        }
                    } else if lang.nested && b[i..].starts_with(open.as_bytes()) {
                        i += open.len();
                        d = d.saturating_add(1);
                    } else {
                        i += 1;
                    }
                }
                paint(out, start, i, Hl::Comment);
                state = State::Normal;
            }
            State::Str(idx) => {
                let Some(def) = lang.strings.get(idx as usize) else {
                    return State::Normal;
                };
                let start = i;
                loop {
                    if i >= n {
                        paint(out, start, n, Hl::Str);
                        return if def.multiline {
                            State::Str(idx)
                        } else {
                            State::Normal
                        };
                    }
                    if def.escape && b[i] == b'\\' {
                        i += 2;
                    } else if b[i..].starts_with(def.close.as_bytes()) {
                        i += def.close.len();
                        break;
                    } else {
                        i += 1;
                    }
                }
                paint(out, start, i, Hl::Str);
                state = State::Normal;
            }
            State::Normal => {
                if i >= n {
                    return State::Normal;
                }
                let c = b[i];
                let prev_ident = i > 0 && ident_byte(b[i - 1]);
                if c.is_ascii_whitespace() {
                    i += 1;
                    continue;
                }
                if lang.flags & PREPROC != 0 && c == b'#' && line[..i].trim().is_empty() {
                    paint(out, i, n, Hl::PreProc);
                    return State::Normal;
                }
                for lc in lang.line_comments {
                    if b[i..].starts_with(lc.as_bytes()) {
                        // A lone `#` glued to a word (`$#`, `a#b`) is not a comment.
                        if lc.len() == 1 && i > 0 && !b[i - 1].is_ascii_whitespace() {
                            continue;
                        }
                        paint(out, i, n, Hl::Comment);
                        return State::Normal;
                    }
                }
                if let Some((open, _)) = lang.block
                    && b[i..].starts_with(open.as_bytes())
                {
                    paint(out, i, i + open.len(), Hl::Comment);
                    i += open.len();
                    state = State::Comment(1);
                    continue;
                }
                for (idx, def) in lang.strings.iter().enumerate() {
                    if b[i..].starts_with(def.open.as_bytes())
                        && !(def.open.as_bytes()[0].is_ascii_alphabetic() && prev_ident)
                    {
                        paint(out, i, i + def.open.len(), Hl::Str);
                        i += def.open.len();
                        state = State::Str(idx as u8);
                        continue 'outer;
                    }
                }
                if lang.flags & RUST != 0 && c == b'\'' {
                    let rest = &line[i + 1..];
                    let end = if rest.starts_with('\\') {
                        rest.char_indices()
                            .skip(1)
                            .take(10)
                            .find(|&(_, ch)| ch == '\'')
                            .map(|(j, _)| j)
                    } else {
                        rest.chars()
                            .next()
                            .map(char::len_utf8)
                            .filter(|&l| rest[l..].starts_with('\''))
                    };
                    if let Some(j) = end {
                        paint(out, i, i + j + 2, Hl::Str);
                        i += j + 2;
                    } else {
                        let mut j = i + 1;
                        while j < n && ident_byte(b[j]) {
                            j += 1;
                        }
                        paint(out, i, j, Hl::Special);
                        i = j;
                    }
                    continue;
                }
                if lang.flags & DOLLAR != 0 && c == b'$' && i + 1 < n {
                    let mut j = i + 1;
                    if b[j] == b'{' || b[j] == b'(' {
                        let close = if b[j] == b'{' { b'}' } else { b')' };
                        while j < n && b[j] != close {
                            j += 1;
                        }
                        j = (j + 1).min(n);
                    } else {
                        while j < n
                            && (ident_byte(b[j]) || (j == i + 1 && b"@*#?$!<^".contains(&b[j])))
                        {
                            j += 1;
                        }
                    }
                    paint(out, i, j, Hl::Special);
                    i = j;
                    continue;
                }
                if c.is_ascii_digit() && !prev_ident {
                    let mut j = i + 1;
                    while j < n
                        && (b[j].is_ascii_alphanumeric()
                            || b[j] == b'_'
                            || (b[j] == b'.' && j + 1 < n && b[j + 1].is_ascii_digit()))
                    {
                        j += 1;
                    }
                    paint(out, i, j, Hl::Number);
                    i = j;
                    continue;
                }
                if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
                    let dash = lang.flags & KEY_COLON != 0;
                    let mut j = i + 1;
                    while j < n && (ident_byte(b[j]) || (dash && (b[j] == b'-' || b[j] == b'.'))) {
                        j += 1;
                    }
                    let word = &line[i..j];
                    let after = line[j..].trim_start().as_bytes().first().copied();
                    let hl = if lang.keywords.contains(&word) {
                        Hl::Keyword
                    } else if lang.types.contains(&word) {
                        Hl::Type
                    } else if lang.consts.contains(&word) {
                        Hl::Const
                    } else if (lang.flags & KEY_COLON != 0
                        && b.get(j) == Some(&b':')
                        && line[..i].trim().is_empty())
                        || (lang.flags & KEY_EQ != 0 && after == Some(b'='))
                    {
                        Hl::Type
                    } else if lang.flags & RUST != 0
                        && b.get(j) == Some(&b'!')
                        && b.get(j + 1) != Some(&b'=')
                    {
                        Hl::PreProc
                    } else if lang.flags & FUNCS != 0 && b.get(j) == Some(&b'(') {
                        Hl::Func
                    } else if lang.flags & UPPER_TYPES != 0 && c.is_ascii_uppercase() {
                        if word.len() > 1 && word.bytes().all(|x| !x.is_ascii_lowercase()) {
                            Hl::Const
                        } else {
                            Hl::Type
                        }
                    } else {
                        Hl::Normal
                    };
                    paint(out, i, j, hl);
                    i = j;
                    continue;
                }
                if lang.flags & KEY_EQ != 0 && c == b'[' && line[..i].trim().is_empty() {
                    paint(out, i, n, Hl::Title);
                    return State::Normal;
                }
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hl(lang: &str, line: &str, st: State) -> (Vec<Hl>, State) {
        let mut v = Vec::new();
        let s = highlight(by_name(lang).unwrap(), line, st, Some(&mut v));
        (v, s)
    }

    #[test]
    fn rust_basics() {
        let (v, s) = hl("rust", "let x = \"a\\\"b\"; // hi", State::Normal);
        assert_eq!(s, State::Normal);
        assert_eq!(v[0], Hl::Keyword);
        assert_eq!(v[4], Hl::Normal);
        assert_eq!(v[8], Hl::Str);
        assert_eq!(v[13], Hl::Str);
        assert_eq!(v[14], Hl::Normal);
        assert_eq!(v[16], Hl::Comment);
        let (v, _) = hl("rust", "fn f<'a>(c: char) { g('x'); 42u8 }", State::Normal);
        assert_eq!(v[5], Hl::Special);
        assert_eq!(v[12], Hl::Type);
        assert_eq!(v[20], Hl::Func);
        assert_eq!(v[22], Hl::Str);
        assert_eq!(v[28], Hl::Number);
    }

    #[test]
    fn multiline_state() {
        let (_, s) = hl("rust", "a /* b /* c */", State::Normal);
        assert_eq!(s, State::Comment(1));
        let (v, s) = hl("rust", "d */ e", s);
        assert_eq!(s, State::Normal);
        assert_eq!(v[0], Hl::Comment);
        assert_eq!(v[5], Hl::Normal);
        let (_, s) = hl("python", "x = \"\"\"doc", State::Normal);
        assert_eq!(s, State::Str(0));
        let (_, s) = hl("c", "char *s = \"unterminated", State::Normal);
        assert_eq!(s, State::Normal);
    }

    #[test]
    fn detection() {
        assert_eq!(
            detect(Path::new("a/b.rs"), "").map(|l| l.name),
            Some("rust")
        );
        assert_eq!(
            detect(Path::new("Makefile"), "").map(|l| l.name),
            Some("make")
        );
        assert_eq!(
            detect(Path::new("run"), "#!/usr/bin/env python3").map(|l| l.name),
            Some("python")
        );
        assert_eq!(
            detect(Path::new("run"), "#!/bin/sh -e").map(|l| l.name),
            Some("sh")
        );
        assert!(detect(Path::new("notes.txt"), "hello").is_none());
    }

    #[test]
    fn non_ascii_is_safe() {
        for l in LANGS {
            highlight(
                l,
                "é'ü\"日本 $ñ # ünï 'a",
                State::Normal,
                Some(&mut Vec::new()),
            );
            highlight(l, "é*/ü\"\"\"", State::Comment(1), Some(&mut Vec::new()));
            highlight(l, "\\", State::Str(0), Some(&mut Vec::new()));
        }
    }
}
