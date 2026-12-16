//! Translates Vim search patterns to the `regex` crate's syntax, and
//! expands `:s` replacement strings.
//!
//! Supported: magic mode (the default) and `\v` very-magic mode, groups,
//! alternation, `\+ \? \= \{n,m} \{-}`, `\< \>`, the usual character class
//! escapes, bracket expressions, `\c` / `\C`. Not supported (the regex crate
//! is linear-time): backreferences in patterns, `\zs`, `\ze`, lookaround.

use regex::{Captures, Regex, RegexBuilder};

fn esc(out: &mut String, c: char) {
    let mut b = [0u8; 4];
    out.push_str(&regex::escape(c.encode_utf8(&mut b)));
}

/// `{...}` multi: `i` is just past the opening brace.
fn brace(cs: &[char], i: &mut usize, out: &mut String) -> Result<(), String> {
    let mut body = String::new();
    loop {
        match cs.get(*i) {
            None => return Err("E554: Syntax error in \\{...}".into()),
            Some('}') => {
                *i += 1;
                break;
            }
            Some('\\') if cs.get(*i + 1) == Some(&'}') => {
                *i += 2;
                break;
            }
            Some(&c) => {
                body.push(c);
                *i += 1;
            }
        }
    }
    let (lazy, body) = match body.strip_prefix('-') {
        Some(b) => (true, b.to_string()),
        None => (false, body),
    };
    if !body.chars().all(|c| c.is_ascii_digit() || c == ',') {
        return Err("E554: Syntax error in \\{...}".into());
    }
    if body.is_empty() {
        out.push('*');
    } else if let Some(max) = body.strip_prefix(',') {
        out.push_str(&format!("{{0,{max}}}"));
    } else {
        out.push_str(&format!("{{{body}}}"));
    }
    if lazy {
        out.push('?');
    }
    Ok(())
}

/// `[...]` collection: `i` is just past the opening bracket. Returns false
/// (and emits a literal `[`) when there is no closing bracket.
fn bracket(cs: &[char], i: &mut usize, out: &mut String) -> bool {
    let mut j = *i;
    let mut s = String::from("[");
    if cs.get(j) == Some(&'^') {
        s.push('^');
        j += 1;
    }
    if cs.get(j) == Some(&']') {
        s.push_str("\\]");
        j += 1;
    }
    loop {
        let Some(&c) = cs.get(j) else {
            out.push_str("\\[");
            return false;
        };
        j += 1;
        match c {
            ']' => break,
            '[' if cs.get(j) == Some(&':') => {
                if let Some(end) = cs[j..].windows(2).position(|w| w == [':', ']']) {
                    s.push('[');
                    s.extend(&cs[j..j + end + 2]);
                    j += end + 2;
                } else {
                    s.push_str("\\[");
                }
            }
            '[' | '&' | '~' => {
                s.push('\\');
                s.push(c);
            }
            '\\' => match cs.get(j) {
                Some(&d) if "]\\^-dDwWsS".contains(d) => {
                    s.push('\\');
                    s.push(d);
                    j += 1;
                }
                Some(&d) if "etnr".contains(d) => {
                    s.push_str(match d {
                        'e' => "\\x1b",
                        't' => "\\t",
                        'n' => "\\n",
                        _ => "\\r",
                    });
                    j += 1;
                }
                _ => s.push_str("\\\\"),
            },
            _ => s.push(c),
        }
    }
    s.push(']');
    out.push_str(&s);
    *i = j;
    true
}

/// Converts a Vim pattern. The second value is `\c` (true) or `\C` (false)
/// when the pattern forces case handling.
pub fn to_rust(pat: &str) -> Result<(String, Option<bool>), String> {
    let cs: Vec<char> = pat.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut very = false;
    let mut case = None;
    // True where `^` anchors and `*` is literal: at the start of a branch.
    let mut at_start = true;
    while i < cs.len() {
        let c = cs[i];
        i += 1;
        let mut next_start = false;
        if c == '\\' {
            let Some(&d) = cs.get(i) else {
                out.push_str("\\\\");
                break;
            };
            i += 1;
            match d {
                'v' => {
                    very = true;
                    next_start = at_start;
                }
                'm' | 'M' | 'V' => {
                    very = false;
                    next_start = at_start;
                }
                'c' => {
                    case = Some(true);
                    next_start = at_start;
                }
                'C' => {
                    case = Some(false);
                    next_start = at_start;
                }
                '<' => out.push_str(r"\b{start}"),
                '>' => out.push_str(r"\b{end}"),
                'd' | 'D' | 'w' | 'W' | 's' | 'S' => {
                    out.push('\\');
                    out.push(d);
                }
                'a' => out.push_str("[A-Za-z]"),
                'A' => out.push_str("[^A-Za-z]"),
                'l' => out.push_str("[a-z]"),
                'L' => out.push_str("[^a-z]"),
                'u' => out.push_str("[A-Z]"),
                'U' => out.push_str("[^A-Z]"),
                'x' => out.push_str("[0-9A-Fa-f]"),
                'X' => out.push_str("[^0-9A-Fa-f]"),
                'h' => out.push_str("[A-Za-z_]"),
                'H' => out.push_str("[^A-Za-z_]"),
                'o' => out.push_str("[0-7]"),
                'i' | 'k' => out.push_str(r"\w"),
                'n' => out.push_str(r"\n"),
                't' => out.push_str(r"\t"),
                'r' => out.push_str(r"\r"),
                'e' => out.push_str(r"\x1b"),
                '1'..='9' => {
                    return Err("E65: Back references are not supported in patterns".into());
                }
                'z' => return Err("E68: \\zs and \\ze are not supported".into()),
                '@' => return Err("E59: Lookaround is not supported".into()),
                '%' => {
                    if cs.get(i) == Some(&'(') {
                        i += 1;
                        out.push_str("(?:");
                        next_start = true;
                    } else {
                        return Err("E71: Unsupported \\% item".into());
                    }
                }
                '(' if !very => {
                    out.push('(');
                    next_start = true;
                }
                ')' if !very => out.push(')'),
                '|' if !very => {
                    out.push('|');
                    next_start = true;
                }
                '+' if !very => out.push('+'),
                '?' | '=' if !very => out.push('?'),
                '{' if !very => brace(&cs, &mut i, &mut out)?,
                _ => esc(&mut out, d),
            }
        } else if very {
            match c {
                '<' => out.push_str(r"\b{start}"),
                '>' => out.push_str(r"\b{end}"),
                '=' => out.push('?'),
                '{' => brace(&cs, &mut i, &mut out)?,
                '%' if cs.get(i) == Some(&'(') => {
                    i += 1;
                    out.push_str("(?:");
                    next_start = true;
                }
                '[' => {
                    bracket(&cs, &mut i, &mut out);
                }
                '(' | '|' => {
                    out.push(c);
                    next_start = true;
                }
                ')' | '+' | '?' | '.' | '*' | '^' | '$' => out.push(c),
                '@' | '&' | '~' | '%' => esc(&mut out, c),
                _ => esc(&mut out, c),
            }
        } else {
            match c {
                '^' if at_start => out.push('^'),
                '$' if i == cs.len()
                    || (cs[i] == '\\' && matches!(cs.get(i + 1), Some('|') | Some(')'))) =>
                {
                    out.push('$')
                }
                '*' if !at_start => out.push('*'),
                '.' => out.push('.'),
                '[' => {
                    bracket(&cs, &mut i, &mut out);
                }
                _ => esc(&mut out, c),
            }
        }
        at_start = next_start;
    }
    Ok((out, case))
}

/// Compiles a Vim pattern, honouring 'ignorecase' and 'smartcase'.
pub fn translate(pat: &str, ignorecase: bool, smartcase: bool) -> Result<Regex, String> {
    let (rust, case) = to_rust(pat)?;
    let has_upper = {
        let mut up = false;
        let mut skip = false;
        for c in pat.chars() {
            if skip {
                skip = false;
            } else if c == '\\' {
                skip = true;
            } else if crate::uni::is_upper(c) {
                up = true;
            }
        }
        up
    };
    let ic = case.unwrap_or(ignorecase && !(smartcase && has_upper));
    RegexBuilder::new(&rust)
        .case_insensitive(ic)
        .build()
        .map_err(|e| {
            let msg = e.to_string();
            format!(
                "E383: Invalid search pattern: {}",
                msg.lines().last().unwrap_or("").trim()
            )
        })
}

/// One piece of a parsed `:s` replacement.
#[derive(Clone, Debug, PartialEq)]
pub enum Rep {
    Lit(String),
    Group(usize),
    /// `\u` `\l` `\U` `\L` `\E`
    Case(char),
}

pub fn parse_replacement(s: &str) -> Vec<Rep> {
    let mut out = Vec::new();
    let mut lit = String::new();
    let mut it = s.chars();
    let flush = |lit: &mut String, out: &mut Vec<Rep>| {
        if !lit.is_empty() {
            out.push(Rep::Lit(std::mem::take(lit)));
        }
    };
    while let Some(c) = it.next() {
        match c {
            '&' => {
                flush(&mut lit, &mut out);
                out.push(Rep::Group(0));
            }
            '\\' => match it.next() {
                Some(d @ '0'..='9') => {
                    flush(&mut lit, &mut out);
                    out.push(Rep::Group(d as usize - '0' as usize));
                }
                Some('n') | Some('r') => lit.push('\n'),
                Some('t') => lit.push('\t'),
                Some(d @ ('u' | 'l' | 'U' | 'L' | 'E' | 'e')) => {
                    flush(&mut lit, &mut out);
                    out.push(Rep::Case(if d == 'e' { 'E' } else { d }));
                }
                Some(d) => lit.push(d),
                None => lit.push('\\'),
            },
            '\r' => lit.push('\n'),
            _ => lit.push(c),
        }
    }
    flush(&mut lit, &mut out);
    out
}

pub fn expand(parts: &[Rep], caps: &Captures, out: &mut String) {
    let mut one: Option<bool> = None;
    let mut all: Option<bool> = None;
    let mut push = |text: &str, one: &mut Option<bool>, all: &Option<bool>| {
        for c in text.chars() {
            match one.take().or(*all) {
                Some(true) => crate::uni::to_upper(c, out),
                Some(false) => crate::uni::to_lower(c, out),
                None => out.push(c),
            }
        }
    };
    for p in parts {
        match p {
            Rep::Lit(s) => push(s, &mut one, &all),
            Rep::Group(n) => push(caps.get(*n).map_or("", |m| m.as_str()), &mut one, &all),
            Rep::Case('u') => one = Some(true),
            Rep::Case('l') => one = Some(false),
            Rep::Case('U') => all = Some(true),
            Rep::Case('L') => all = Some(false),
            Rep::Case(_) => {
                all = None;
                one = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pat: &str, text: &str) -> Option<String> {
        translate(pat, false, false)
            .unwrap()
            .find(text)
            .map(|m| m.as_str().to_string())
    }

    #[test]
    fn magic() {
        assert_eq!(m(r"a\+b", "xaaab"), Some("aaab".into()));
        assert_eq!(m(r"a+b", "aab a+b"), Some("a+b".into()));
        assert_eq!(m(r"\(foo\|bar\)x", "barx"), Some("barx".into()));
        assert_eq!(m(r"(x)", "x(x)"), Some("(x)".into()));
        assert_eq!(m(r"\<the\>", "other the"), Some("the".into()));
        assert_eq!(m(r"^a*", "aab"), Some("aa".into()));
        assert_eq!(m(r"*a", "b*a"), Some("*a".into()));
        assert_eq!(m(r"a^b$", "a^b$"), None);
        assert_eq!(m(r"a^b", "a^b"), Some("a^b".into()));
        assert_eq!(m(r"x\{2,3}", "xxxx"), Some("xxx".into()));
        assert_eq!(m(r"x\{-1,}", "xxxx"), Some("x".into()));
        assert_eq!(m(r"[a-c]\d\s", "zb7 "), Some("b7 ".into()));
        assert_eq!(m(r"[[:digit:]]\+", "ab123"), Some("123".into()));
        assert_eq!(m(r"a\.b", "axb a.b"), Some("a.b".into()));
        assert_eq!(m(r"foo$", "foo$ foo"), Some("foo".into()));
        assert_eq!(m(r"[", "a[b"), Some("[".into()));
        assert_eq!(m(r"\%(ab\)\+", "ababx"), Some("abab".into()));
    }

    #[test]
    fn very_magic_and_case() {
        assert_eq!(m(r"\v(a|b)+c", "abac"), Some("abac".into()));
        assert_eq!(m(r"\v<in>", "inner in"), Some("in".into()));
        assert_eq!(m(r"\cFOO", "foo"), Some("foo".into()));
        assert!(translate("foo", true, true).unwrap().is_match("FOO"));
        assert!(!translate("Foo", true, true).unwrap().is_match("foo"));
        assert!(to_rust(r"\(a\)\1").is_err());
    }

    #[test]
    fn replacement() {
        let re = translate(r"\(\w\+\) \(\w\+\)", false, false).unwrap();
        let caps = re.captures("hello world").unwrap();
        let mut out = String::new();
        expand(
            &parse_replacement(r"\2 \u\1 [&] \U\1\E!\n\&"),
            &caps,
            &mut out,
        );
        assert_eq!(out, "world Hello [hello world] HELLO!\n&");
    }
}
