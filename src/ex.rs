//! Ex commands (the `:` command line).

use crate::buffer::{Pos, str_width};
use crate::editor::{Editor, MapMode, R, cancel, expand_home};
use crate::key::{Key, parse_keys, show_keys};
use crate::normal::{Op, RK, Range, make_indent};
use crate::syntax;
use crate::vimre;
use std::path::PathBuf;

/// Command names with the shortest accepted abbreviation. Earlier entries
/// win when an abbreviation is ambiguous.
pub const COMMANDS: &[(&str, usize)] = &[
    ("write", 1),
    ("wq", 2),
    ("wall", 2),
    ("wqall", 3),
    ("quit", 1),
    ("qall", 2),
    ("xit", 1),
    ("xall", 2),
    ("exit", 3),
    ("edit", 1),
    ("enew", 3),
    ("read", 1),
    ("delete", 1),
    ("yank", 1),
    ("put", 2),
    ("move", 1),
    ("copy", 2),
    ("t", 1),
    ("join", 1),
    ("substitute", 1),
    ("global", 1),
    ("vglobal", 1),
    ("normal", 4),
    ("nohlsearch", 3),
    ("set", 2),
    ("registers", 3),
    ("display", 2),
    ("marks", 5),
    ("mark", 2),
    ("k", 1),
    ("ls", 2),
    ("buffers", 7),
    ("files", 5),
    ("buffer", 1),
    ("bnext", 2),
    ("bprevious", 2),
    ("bNext", 2),
    ("bfirst", 2),
    ("blast", 2),
    ("bdelete", 2),
    ("split", 2),
    ("vsplit", 2),
    ("new", 3),
    ("vnew", 3),
    ("close", 3),
    ("only", 2),
    ("undo", 1),
    ("redo", 3),
    ("number", 2),
    ("print", 1),
    ("cd", 2),
    ("pwd", 2),
    ("source", 2),
    ("help", 1),
    ("version", 2),
    ("sort", 3),
    ("retab", 3),
    ("shell", 2),
    ("file", 1),
    ("update", 2),
    ("upgrade", 3),
    ("saveas", 3),
    ("next", 1),
    ("previous", 4),
    ("Next", 1),
    ("syntax", 2),
    ("setfiletype", 4),
    ("map", 3),
    ("noremap", 2),
    ("nmap", 2),
    ("nnoremap", 2),
    ("vmap", 2),
    ("vnoremap", 2),
    ("xmap", 2),
    ("xnoremap", 2),
    ("imap", 2),
    ("inoremap", 3),
    ("unmap", 3),
    ("nunmap", 3),
    ("vunmap", 3),
    ("xunmap", 3),
    ("iunmap", 2),
    ("mapclear", 4),
    ("echo", 2),
    ("stop", 2),
    ("suspend", 3),
    ("cquit", 2),
    ("redraw", 4),
    ("wincmd", 4),
];

fn resolve(name: &str) -> Option<&'static str> {
    if let Some(c) = COMMANDS.iter().find(|c| c.0 == name) {
        return Some(c.0);
    }
    COMMANDS
        .iter()
        .find(|c| c.0.starts_with(name) && name.len() >= c.1)
        .map(|c| c.0)
}

/// Splits at the first unescaped `d`; `\d` becomes `d`, other escapes are
/// kept. Returns the part before and the rest after the delimiter.
pub fn split_delim(s: &str, d: char) -> (String, String) {
    let mut out = String::new();
    let mut it = s.char_indices();
    while let Some((i, c)) = it.next() {
        if c == '\\' {
            match it.next() {
                Some((_, n)) if n == d => out.push(d),
                Some((_, n)) => {
                    out.push('\\');
                    out.push(n);
                }
                None => out.push('\\'),
            }
        } else if c == d {
            return (out, s[i + c.len_utf8()..].to_string());
        } else {
            out.push(c);
        }
    }
    (out, String::new())
}

/// Splits a command line at an unescaped `|`.
fn split_bar(s: &str) -> (String, Option<String>) {
    let mut out = String::new();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c == '\\' && it.peek().is_some_and(|n| n.1 == '|') {
            out.push('|');
            it.next();
        } else if c == '|' {
            return (out, Some(s[i + 1..].to_string()));
        } else {
            out.push(c);
        }
    }
    (out, None)
}

/// A parsed line range: 1-based line numbers, `n` addresses given.
struct Rg {
    n: usize,
    a: i64,
    b: i64,
}

fn skip_ws(cs: &[char], i: &mut usize) {
    while cs.get(*i).is_some_and(|c| c.is_whitespace()) {
        *i += 1;
    }
}

fn number(cs: &[char], i: &mut usize) -> Option<i64> {
    let s = *i;
    while cs.get(*i).is_some_and(|c| c.is_ascii_digit()) {
        *i += 1;
    }
    cs[s..*i].iter().collect::<String>().parse().ok()
}

const HELP: &str = include_str!("help.txt");

const IGNORED_OPTIONS: &[&str] = &[
    "compatible",
    "cp",
    "ttyfast",
    "lazyredraw",
    "magic",
    "esckeys",
    "visualbell",
    "errorbells",
    "belloff",
    "encoding",
    "enc",
    "fileencoding",
    "fenc",
    "backspace",
    "bs",
    "smarttab",
    "sta",
    "backup",
    "writebackup",
    "swapfile",
    "paste",
    "title",
    "background",
    "bg",
    "termguicolors",
    "cursorline",
    "cul",
    "showmatch",
    "sm",
    "wildmenu",
    "history",
    "undolevels",
    "nrformats",
    "modeline",
    "modelines",
    "autoread",
    "ttimeout",
    "ttimeoutlen",
    "timeout",
    "timeoutlen",
    "display",
    "smartindent",
    "si",
    "cindent",
];

enum Opt<'a> {
    B(&'a mut bool),
    N(&'a mut usize),
}

const OPTION_NAMES: &[&str] = &[
    "autoindent",
    "expandtab",
    "hidden",
    "hlsearch",
    "ignorecase",
    "incsearch",
    "laststatus",
    "list",
    "number",
    "relativenumber",
    "ruler",
    "scrolloff",
    "shiftwidth",
    "showcmd",
    "showmode",
    "smartcase",
    "softtabstop",
    "syntax",
    "tabstop",
    "textwidth",
    "wrap",
    "wrapscan",
];

impl Editor {
    fn opt(&mut self, name: &str) -> Option<Opt<'_>> {
        let o = &mut self.opts;
        Some(match name {
            "number" | "nu" => Opt::B(&mut o.number),
            "relativenumber" | "rnu" => Opt::B(&mut o.relativenumber),
            "expandtab" | "et" => Opt::B(&mut o.expandtab),
            "autoindent" | "ai" => Opt::B(&mut o.autoindent),
            "ignorecase" | "ic" => Opt::B(&mut o.ignorecase),
            "smartcase" | "scs" => Opt::B(&mut o.smartcase),
            "hlsearch" | "hls" => Opt::B(&mut o.hlsearch),
            "incsearch" | "is" => Opt::B(&mut o.incsearch),
            "wrap" => Opt::B(&mut o.wrap),
            "list" => Opt::B(&mut o.list),
            "wrapscan" | "ws" => Opt::B(&mut o.wrapscan),
            "showmode" | "smd" => Opt::B(&mut o.showmode),
            "showcmd" | "sc" => Opt::B(&mut o.showcmd),
            "ruler" | "ru" => Opt::B(&mut o.ruler),
            "hidden" | "hid" => Opt::B(&mut o.hidden),
            "tabstop" | "ts" => Opt::N(&mut o.tabstop),
            "shiftwidth" | "sw" => Opt::N(&mut o.shiftwidth),
            "softtabstop" | "sts" => Opt::N(&mut o.softtabstop),
            "scrolloff" | "so" => Opt::N(&mut o.scrolloff),
            "textwidth" | "tw" => Opt::N(&mut o.textwidth),
            "laststatus" | "ls" => Opt::N(&mut o.laststatus),
            _ => return None,
        })
    }

    fn show_opt(&mut self, name: &str) -> R<String> {
        match name {
            "filetype" | "ft" | "syntax" | "syn" => {
                return Ok(format!(
                    "  filetype={}",
                    self.buf().lang.map_or("", |l| l.name)
                ));
            }
            "fileformat" | "ff" => {
                return Ok(format!(
                    "  fileformat={}",
                    if self.buf().crlf { "dos" } else { "unix" }
                ));
            }
            "readonly" | "ro" => {
                return Ok(format!(
                    "{}readonly",
                    if self.buf().readonly { "  " } else { "no" }
                ));
            }
            _ => {}
        }
        match self.opt(name) {
            Some(Opt::B(b)) => Ok(format!("{}{name}", if *b { "  " } else { "no" })),
            Some(Opt::N(n)) => Ok(format!("  {name}={n}")),
            None => Err(format!("E518: Unknown option: {name}")),
        }
    }

    fn ex_set(&mut self, args: &str) -> R {
        let args = args.trim();
        if args.is_empty() || args == "all" {
            let mut lines = vec!["--- Options ---".to_string()];
            for name in OPTION_NAMES {
                lines.push(self.show_opt(name)?);
            }
            lines.push(self.show_opt("filetype")?);
            lines.push(self.show_opt("fileformat")?);
            self.pager(lines);
            return Ok(());
        }
        let mut shown = Vec::new();
        for item in args.split_whitespace() {
            if let Some((name, val)) = item.split_once(['=', ':']) {
                let (name, add) = match name.strip_suffix('+') {
                    Some(n) => (n, 1i64),
                    None => match name.strip_suffix('-') {
                        Some(n) => (n, -1),
                        None => (name, 0),
                    },
                };
                match name {
                    "filetype" | "ft" | "syntax" | "syn" => {
                        self.buf_mut().lang = syntax::by_name(val);
                        self.buf_mut().hl_cache.clear();
                        continue;
                    }
                    "fileformat" | "ff" => {
                        self.buf_mut().crlf = match val {
                            "dos" => true,
                            "unix" => false,
                            _ => return Err(format!("E474: Invalid argument: {item}")),
                        };
                        continue;
                    }
                    "mouse" => return Err("E538: No mouse support".into()),
                    n if IGNORED_OPTIONS.contains(&n) => continue,
                    _ => {}
                }
                let v: usize = val
                    .parse()
                    .map_err(|_| format!("E521: Number required after =: {item}"))?;
                match self.opt(name) {
                    Some(Opt::N(n)) => {
                        *n = match add {
                            1 => n.saturating_add(v),
                            -1 => n.saturating_sub(v),
                            _ => v,
                        };
                    }
                    Some(Opt::B(_)) => return Err(format!("E474: Invalid argument: {item}")),
                    None => return Err(format!("E518: Unknown option: {name}")),
                }
            } else if let Some(name) = item.strip_suffix('?') {
                shown.push(self.show_opt(name)?);
            } else {
                let (name, action) = if let Some(n) = item.strip_suffix('!') {
                    (n, 2)
                } else if self.opt(item).is_some() || IGNORED_OPTIONS.contains(&item) {
                    (item, 1)
                } else if let Some(n) = item.strip_prefix("inv") {
                    (n, 2)
                } else if let Some(n) = item.strip_prefix("no") {
                    (n, 0)
                } else {
                    (item, 1)
                };
                if IGNORED_OPTIONS.contains(&name) {
                    continue;
                }
                match name {
                    "mouse" => return Err("E538: No mouse support".into()),
                    "readonly" | "ro" => {
                        let b = self.buf_mut();
                        b.readonly = if action == 2 {
                            !b.readonly
                        } else {
                            action == 1
                        };
                        continue;
                    }
                    _ => {}
                }
                match self.opt(name) {
                    Some(Opt::B(b)) => *b = if action == 2 { !*b } else { action == 1 },
                    Some(Opt::N(_)) if action == 1 => shown.push(self.show_opt(name)?),
                    Some(Opt::N(_)) => return Err(format!("E474: Invalid argument: {item}")),
                    None => return Err(format!("E518: Unknown option: {name}")),
                }
            }
        }
        self.opts.tabstop = self.opts.tabstop.clamp(1, 64);
        self.opts.shiftwidth = self.opts.shiftwidth.min(64);
        self.opts.softtabstop = self.opts.softtabstop.min(64);
        self.term.force_redraw();
        if !shown.is_empty() {
            self.pager(shown);
        }
        Ok(())
    }

    // ---- ranges --------------------------------------------------------

    fn parse_addr(&mut self, cs: &[char], i: &mut usize, base: i64) -> R<Option<i64>> {
        let last = self.buf().lines.len() as i64;
        let mut v: Option<i64> = match cs.get(*i) {
            Some(c) if c.is_ascii_digit() => number(cs, i),
            Some('.') => {
                *i += 1;
                Some(base)
            }
            Some('$') => {
                *i += 1;
                Some(last)
            }
            Some('\'') => {
                let m = *cs.get(*i + 1).ok_or("E20: Mark not set")?;
                *i += 2;
                Some(self.get_mark(m).ok_or("E20: Mark not set")?.line as i64 + 1)
            }
            Some(&d @ ('/' | '?')) => {
                let rest: String = cs[*i + 1..].iter().collect();
                let (pat, after) = split_delim(&rest, d);
                *i = cs.len() - after.chars().count();
                if !pat.is_empty() {
                    self.set_search(&pat)?;
                }
                let line = (base.clamp(1, last) - 1) as usize;
                let from = if d == '/' {
                    Pos::new(line, self.buf().len(line))
                } else {
                    Pos::new(line, 0)
                };
                Some(self.do_search(d == '/', 1, from)?.line as i64 + 1)
            }
            _ => None,
        };
        loop {
            skip_ws(cs, i);
            let sign = match cs.get(*i) {
                Some('+') => 1,
                Some('-') => -1,
                _ => break,
            };
            *i += 1;
            let n = number(cs, i).unwrap_or(1);
            v = Some(v.unwrap_or(base) + sign * n);
        }
        Ok(v)
    }

    fn parse_range(&mut self, cs: &[char], i: &mut usize) -> R<Rg> {
        let cur = self.cursor().line as i64 + 1;
        let last = self.buf().lines.len() as i64;
        skip_ws(cs, i);
        if cs.get(*i) == Some(&'%') {
            *i += 1;
            return Ok(Rg {
                n: 2,
                a: 1,
                b: last,
            });
        }
        let mut addrs: Vec<i64> = Vec::new();
        let mut base = cur;
        let mut need = false;
        loop {
            skip_ws(cs, i);
            let a = self.parse_addr(cs, i, base)?;
            skip_ws(cs, i);
            let sep = matches!(cs.get(*i), Some(',') | Some(';'));
            match a {
                Some(v) => addrs.push(v),
                None if need || sep => addrs.push(base),
                None => break,
            }
            match cs.get(*i) {
                Some(',') => *i += 1,
                Some(';') => {
                    base = addrs.last().copied().unwrap_or(cur).clamp(1, last);
                    *i += 1;
                }
                _ => break,
            }
            need = true;
        }
        let n = addrs.len();
        let b = addrs.last().copied().unwrap_or(cur);
        let a = if n >= 2 { addrs[n - 2] } else { b };
        Ok(Rg { n, a, b })
    }

    /// The 0-based line range of a command.
    fn lines(&self, rg: &Rg, all: bool) -> R<(usize, usize)> {
        let last = self.buf().lines.len() as i64;
        if rg.n == 0 {
            let c = self.cursor().line;
            return Ok(if all { (0, last as usize - 1) } else { (c, c) });
        }
        let (a, b) = if rg.a > rg.b {
            (rg.b, rg.a)
        } else {
            (rg.a, rg.b)
        };
        if a < 0 || b > last {
            return Err("E16: Invalid range".into());
        }
        Ok(((a.max(1) - 1) as usize, (b.max(1) - 1) as usize))
    }

    // ---- files ---------------------------------------------------------

    /// Expands `%` and `#` in a command argument.
    fn expand_arg(&self, s: &str) -> R<String> {
        let mut out = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '\\' if matches!(it.peek(), Some('%') | Some('#')) => out.extend(it.next()),
                '%' => {
                    let p = self
                        .buf()
                        .path
                        .as_ref()
                        .ok_or("E499: Empty file name for '%'")?;
                    out.push_str(&p.display().to_string());
                }
                '#' => {
                    let alt = self
                        .win()
                        .alt
                        .and_then(|a| self.bufs.get(&a))
                        .and_then(|b| b.path.as_ref());
                    out.push_str(&alt.ok_or("E23: No alternate file")?.display().to_string());
                }
                _ => out.push(c),
            }
        }
        Ok(out)
    }

    fn file_arg(&self, s: &str) -> R<PathBuf> {
        Ok(expand_home(&self.expand_arg(s.trim())?))
    }

    fn write_buf(
        &mut self,
        id: usize,
        to: Option<PathBuf>,
        range: Option<(usize, usize)>,
        bang: bool,
    ) -> R<String> {
        let b = self.bufs.get_mut(&id).ok_or("E86: Buffer does not exist")?;
        let own = match (&to, &b.path) {
            (None, _) => true,
            (Some(_), None) => range.is_none(),
            (Some(t), Some(p)) => t == p,
        };
        let path = match to {
            Some(t) => t,
            None => b.path.clone().ok_or("E32: No file name")?,
        };
        if own && b.path.is_none() {
            b.path = Some(path.clone());
            b.lang = syntax::detect(&path, &b.lines[0]);
            b.hl_cache.clear();
            if path.exists() && !bang {
                b.path = None;
                return Err("E13: File exists (add ! to override)".into());
            }
        } else if !own && path.exists() && !bang {
            return Err("E13: File exists (add ! to override)".into());
        }
        if own && !bang {
            if b.readonly {
                return Err("E45: 'readonly' option is set (add ! to override)".into());
            }
            if b.changed_on_disk() {
                return Err(
                    "E13: The file has been changed since reading it (add ! to override)".into(),
                );
            }
            if range.is_some() {
                return Err("E140: Use ! to write partial buffer".into());
            }
        }
        let (nl, nb) = b
            .write(&path, range)
            .map_err(|e| format!("E212: Can't open file for writing: {e}"))?;
        Ok(format!("\"{}\" {}L, {}B written", path.display(), nl, nb))
    }

    fn ex_quit(&mut self, bang: bool) -> R {
        if self.wins.len() > 1 {
            self.check_abandon(bang)?;
            return self.close_window();
        }
        self.quit_all(bang)
    }

    fn quit_all(&mut self, bang: bool) -> R {
        if !bang && let Some(b) = self.bufs.values().find(|b| b.modified()) {
            return Err(if b.id == self.win().buf {
                "E37: No write since last change (add ! to override)".to_string()
            } else {
                format!(
                    "E162: No write since last change for buffer \"{}\"",
                    b.name()
                )
            });
        }
        self.quit = true;
        Ok(())
    }

    fn write_all(&mut self) -> R {
        let ids: Vec<usize> = self
            .bufs
            .values()
            .filter(|b| b.modified())
            .map(|b| b.id)
            .collect();
        for id in ids {
            self.write_buf(id, None, None, false)?;
        }
        Ok(())
    }

    fn goto_buf(&mut self, id: usize, bang: bool) -> R {
        if id == self.win().buf {
            return Ok(());
        }
        if !self.bufs.contains_key(&id) {
            return Err(format!("E86: Buffer {id} does not exist"));
        }
        self.check_abandon(bang)?;
        self.switch_buf(id);
        self.file_info();
        Ok(())
    }

    fn cycle_buf(&mut self, delta: isize, bang: bool) -> R {
        let ids: Vec<usize> = self
            .bufs
            .values()
            .filter(|b| b.scratch.is_none())
            .map(|b| b.id)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let cur = self.win().buf;
        let i = ids.iter().position(|&i| i == cur).unwrap_or(0) as isize;
        let n = ids.len() as isize;
        self.goto_buf(ids[(i + delta).rem_euclid(n) as usize], bang)
    }

    // ---- individual commands ------------------------------------------

    fn ex_substitute(&mut self, rg: &Rg, args: &str, amp: bool) -> R<Option<String>> {
        let t = args.trim_start();
        let first = t.chars().next();
        let full = !amp
            && first
                .is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace() && !"|\"&".contains(c));
        let (parts, flags) = if let (true, Some(d)) = (full, first) {
            let (pat, rest) = split_delim(&t[d.len_utf8()..], d);
            let (rep, flags) = split_delim(&rest, d);
            if !pat.is_empty() {
                self.set_search(&pat)?;
            }
            (vimre::parse_replacement(&rep), flags)
        } else {
            let (parts, old) = self
                .last_sub
                .clone()
                .ok_or("E35: No previous regular expression")?;
            match t.strip_prefix('&') {
                Some(more) => (parts, format!("{old}{more}")),
                None => (parts, t.to_string()),
            }
        };
        let mut re = self
            .search
            .clone()
            .ok_or("E35: No previous regular expression")?;
        self.hl_on = true;

        // Flags, an optional count, then possibly `| next command`.
        let (flags, next) = split_bar(&flags);
        let fl: String = flags
            .chars()
            .take_while(|c| "&cegiInp#lr".contains(*c))
            .collect();
        let count: Option<usize> = flags[fl.len()..].trim().parse().ok();
        self.last_sub = Some((parts.clone(), fl.replace(['c', 'n'], "")));
        let (global, confirm, count_only) = (fl.contains('g'), fl.contains('c'), fl.contains('n'));
        if fl.contains('i') {
            re = regex::Regex::new(&format!("(?i){}", re.as_str())).map_err(|e| e.to_string())?;
        }
        let (mut a, mut end) = self.lines(rg, false)?;
        if let Some(c) = count {
            a = end;
            end = (a + c.max(1) - 1).min(self.buf().last());
        }

        let (mut total, mut changed) = (0usize, 0usize);
        let mut all = !confirm;
        let mut quit = false;
        let mut last_line = None;
        let mut l = a;
        while l <= end && !quit {
            let text = self.buf().lines[l].clone();
            if !re.is_match(&text) {
                l += 1;
                continue;
            }
            let mut out = String::new();
            let mut done = 0;
            let mut here = 0;
            for caps in re.captures_iter(&text) {
                let Some(m) = caps.get(0) else { continue };
                let yes = all
                    || match self.confirm_sub(l, m.start()) {
                        'y' => true,
                        'a' => {
                            all = true;
                            true
                        }
                        'l' => {
                            quit = true;
                            true
                        }
                        'q' => {
                            quit = true;
                            false
                        }
                        _ => false,
                    };
                if yes {
                    out.push_str(&text[done..m.start()]);
                    vimre::expand(&parts, &caps, &mut out);
                    done = m.end();
                    here += 1;
                }
                if !global || quit {
                    break;
                }
            }
            if here > 0 {
                total += here;
                changed += 1;
                if !count_only {
                    out.push_str(&text[done..]);
                    let added = out.matches('\n').count();
                    self.buf_mut().replace_line(l, &out);
                    l += added;
                    end += added;
                    last_line = Some(l);
                }
            }
            l += 1;
        }
        self.msg = None;
        if total == 0 {
            if !fl.contains('e') && !confirm {
                return Err(format!("E486: Pattern not found: {}", self.search_pat));
            }
        } else if count_only {
            self.info(format!(
                "{total} match{} on {changed} line{}",
                plural_es(total),
                plural(changed)
            ));
        } else if changed > 2 {
            self.info(format!(
                "{total} substitution{} on {changed} lines",
                plural(total)
            ));
        }
        if let Some(l) = last_line {
            let p = self.buf().fnb_pos(l);
            self.set_cursor(p);
        }
        Ok(next)
    }

    /// Asks about one match of `:s///c`.
    fn confirm_sub(&mut self, line: usize, col: usize) -> char {
        self.set_cursor(Pos::new(line, col));
        self.info("replace with this match (y/n/a/q/l)?");
        loop {
            match self.read_typed(None) {
                Some(Key::Char(c @ ('y' | 'n' | 'a' | 'q' | 'l'))) => return c,
                Some(Key::Esc) | Some(Key::Ctrl('c')) | None => return 'q',
                _ => {}
            }
        }
    }

    fn ex_global(&mut self, rg: &Rg, args: &str, invert: bool) -> R {
        if self.in_global {
            return Err("E147: Cannot do :global recursive".into());
        }
        let t = args.trim_start();
        let d = t
            .chars()
            .next()
            .ok_or("E35: No previous regular expression")?;
        let (pat, cmd) = split_delim(&t[d.len_utf8()..], d);
        if !pat.is_empty() {
            self.set_search(&pat)?;
        }
        let re = self
            .search
            .clone()
            .ok_or("E35: No previous regular expression")?;
        let cmd = if cmd.trim().is_empty() {
            "p".to_string()
        } else {
            cmd
        };
        let (a, b) = self.lines(rg, true)?;
        let bid = self.win().buf;
        let hits: Vec<Option<usize>> = (a..=b)
            .filter(|&l| re.is_match(&self.buf().lines[l]) != invert)
            .map(Some)
            .collect();
        if hits.is_empty() {
            return Err(format!("E486: Pattern not found: {}", self.search_pat));
        }
        let n = hits.len();
        self.buf_mut().tracked = hits;
        self.in_global = true;
        self.gout = Some(Vec::new());
        let mut result = Ok(());
        for i in 0..n {
            if self.win().buf != bid || self.quit {
                break;
            }
            let Some(l) = self.buf().tracked.get(i).copied().flatten() else {
                continue;
            };
            self.set_cursor(Pos::new(l, 0));
            if let Err(e) = self.exec_ex(&cmd) {
                result = Err(e);
                break;
            }
        }
        self.in_global = false;
        if let Some(b) = self.bufs.get_mut(&bid) {
            b.tracked.clear();
        }
        let out = self.gout.take().unwrap_or_default();
        self.pager(out);
        let p = self.buf().fnb_pos(self.cursor().line);
        self.set_cursor(p);
        result
    }

    fn ex_map(&mut self, name: &str, args: &str) -> R {
        let modes: &[MapMode] = match name.chars().next() {
            Some('n') if name != "noremap" => &[MapMode::Normal],
            Some('v') | Some('x') => &[MapMode::Visual],
            Some('i') => &[MapMode::Insert],
            _ => &[MapMode::Normal, MapMode::Visual],
        };
        let mut a = args.trim_start();
        while let Some(rest) = ["<silent>", "<buffer>", "<nowait>", "<expr>"]
            .iter()
            .find_map(|p| a.strip_prefix(p))
        {
            a = rest.trim_start();
        }
        if a.is_empty() {
            let mut lines = Vec::new();
            for m in modes {
                let tag = ["n", "v", "i"][*m as usize];
                for (l, r) in &self.maps[*m as usize] {
                    lines.push(format!("{tag}  {:<12} {}", show_keys(l), show_keys(r)));
                }
            }
            if lines.is_empty() {
                lines.push("No mapping found".into());
            }
            self.pager(lines);
            return Ok(());
        }
        let (lhs, rhs) = a
            .split_once(char::is_whitespace)
            .ok_or("E474: Invalid argument")?;
        let (l, r) = (parse_keys(lhs), parse_keys(rhs.trim_start()));
        if l.is_empty() {
            return Err("E474: Invalid argument".into());
        }
        for m in modes {
            let v = &mut self.maps[*m as usize];
            v.retain(|(k, _)| *k != l);
            v.push((l.clone(), r.clone()));
        }
        Ok(())
    }

    fn ex_unmap(&mut self, name: &str, args: &str) -> R {
        let modes: &[MapMode] = match name.chars().next() {
            Some('n') => &[MapMode::Normal],
            Some('v') | Some('x') => &[MapMode::Visual],
            Some('i') => &[MapMode::Insert],
            _ => &[MapMode::Normal, MapMode::Visual],
        };
        let l = parse_keys(args.trim());
        let mut found = false;
        for m in modes {
            let v = &mut self.maps[*m as usize];
            let before = v.len();
            v.retain(|(k, _)| *k != l);
            found |= v.len() != before;
        }
        if found {
            Ok(())
        } else {
            Err("E31: No such mapping".into())
        }
    }

    fn ex_sort(&mut self, rg: &Rg, args: &str, reverse: bool) -> R {
        let (a, b) = self.lines(rg, true)?;
        let (numeric, icase, unique) = (args.contains('n'), args.contains('i'), args.contains('u'));
        // `l`: dictionary order (Unicode collation) instead of code point order.
        let locale = args.contains('l');
        let mut v: Vec<String> = self.buf().lines[a..=b].to_vec();
        let num = |l: &String| -> i64 {
            let s = l.trim_start_matches(|c: char| !c.is_ascii_digit() && c != '-');
            let end = s
                .char_indices()
                .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && c == '-')))
                .map_or(s.len(), |x| x.0);
            s[..end].parse().unwrap_or(i64::MIN)
        };
        if numeric {
            v.sort_by_key(num);
        } else if locale {
            v.sort_by(|x, y| crate::uni::collate(x, y));
        } else if icase {
            v.sort_by_cached_key(|l| crate::uni::fold(l));
        } else {
            v.sort();
        }
        if reverse {
            v.reverse();
        }
        if unique {
            v.dedup_by(|x, y| {
                if icase {
                    crate::uni::fold(x) == crate::uni::fold(y)
                } else {
                    x == y
                }
            });
        }
        if v[..] != self.buf().lines[a..=b] {
            self.buf_mut().replace_lines(a, b, &v);
        }
        let p = self.buf().fnb_pos(a);
        self.set_cursor(p);
        Ok(())
    }

    fn ex_retab(&mut self, rg: &Rg) -> R {
        let (a, b) = self.lines(rg, true)?;
        let (ts, et) = (self.opts.tabstop, self.opts.expandtab);
        for l in a..=b {
            let line = &self.buf().lines[l];
            if !line.contains('\t') && et {
                continue;
            }
            let new = if et {
                let mut out = String::new();
                let mut v = 0;
                for c in line.chars() {
                    let w = crate::buffer::char_width(c, v, ts);
                    if c == '\t' {
                        out.push_str(&" ".repeat(w));
                    } else {
                        out.push(c);
                    }
                    v += w;
                }
                out
            } else {
                let ind = self.buf().indent(l);
                format!(
                    "{}{}",
                    make_indent(str_width(ind, ts), ts, false),
                    &line[ind.len()..]
                )
            };
            if new != *line {
                self.buf_mut().replace_line(l, &new);
            }
        }
        Ok(())
    }

    fn ex_help(&mut self) -> R {
        let id = match self.bufs.values().find(|b| b.scratch.is_some()) {
            Some(b) => b.id,
            None => {
                let id = self.new_buf();
                if let Some(b) = self.bufs.get_mut(&id) {
                    b.set_bytes(HELP.as_bytes());
                    b.scratch = Some("[Help]".into());
                    b.readonly = true;
                    b.lang = syntax::by_name("markdown");
                }
                id
            }
        };
        if let Some((w, _)) = self.wins.iter().find(|(_, w)| w.buf == id) {
            self.cur_win = *w;
            return Ok(());
        }
        self.split(false);
        self.switch_buf(id);
        Ok(())
    }

    fn ex_read(&mut self, rg: &Rg, args: &str, bang: bool) -> R {
        let a = args.trim();
        let text = if bang || a.starts_with('!') {
            let cmd = self.expand_arg(a.trim_start_matches('!'))?;
            self.shell_capture(&cmd, "")?
        } else {
            let p = if a.is_empty() {
                self.buf().path.clone().ok_or("E32: No file name")?
            } else {
                self.file_arg(a)?
            };
            let bytes = std::fs::read(&p)
                .map_err(|e| format!("E484: Can't open file {}: {e}", p.display()))?;
            String::from_utf8_lossy(&bytes).replace("\r\n", "\n")
        };
        if text.is_empty() {
            return Ok(());
        }
        let at = if rg.n == 0 {
            self.cursor().line + 1
        } else {
            rg.b.clamp(0, self.buf().lines.len() as i64) as usize
        };
        let n = text.trim_end_matches('\n').matches('\n').count() + 1;
        self.buf_mut().insert_lines(at, &text);
        let p = self.buf().fnb_pos(at);
        self.set_cursor(p);
        if n >= 3 {
            self.info(format!("{n} more lines"));
        }
        Ok(())
    }

    /// Runs a typed command line and remembers it for `@:`.
    pub fn run_ex_line(&mut self, line: &str) -> R {
        if !line.trim().is_empty() {
            self.last_ex = line.to_string();
        }
        self.exec_ex(line)
    }

    /// Runs the commands of a file (`:source`, the rc file).
    pub fn source(&mut self, path: &std::path::Path) -> R {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("E484: Can't open file {}: {e}", path.display()))?;
        for (i, line) in text.lines().enumerate() {
            self.exec_ex(line)
                .map_err(|e| format!("{}:{}: {e}", path.display(), i + 1))?;
        }
        Ok(())
    }

    pub fn exec_ex(&mut self, input: &str) -> R {
        let s = input.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
        if s.is_empty() || s.starts_with('"') {
            return Ok(());
        }
        let cs: Vec<char> = s.chars().collect();
        let mut i = 0;
        let rg = self.parse_range(&cs, &mut i)?;
        skip_ws(&cs, &mut i);
        if i >= cs.len() {
            // A bare range: go to that line.
            let (_, b) = self.lines(&rg, false)?;
            self.push_jump();
            let p = self.buf().fnb_pos(b);
            self.set_cursor(p);
            return Ok(());
        }
        let start = i;

        let mut arg_prefix = String::new();
        let alpha = cs[i].is_ascii_alphabetic();
        let name: &str = if alpha {
            while i < cs.len() && cs[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word: String = cs[start..i].iter().collect();
            match resolve(&word) {
                Some(n) => n,
                // `:ka` is `:k a`.
                None if word.len() == 2 && word.starts_with('k') => {
                    arg_prefix = word[1..].to_string();
                    "k"
                }
                None => return Err(format!("E492: Not an editor command: {s}")),
            }
        } else {
            i += 1;
            match cs[start] {
                '!' => "!",
                '&' => "&",
                '=' => "=",
                '#' => "number",
                '>' => ">",
                '<' => "<",
                _ => return Err(format!("E492: Not an editor command: {s}")),
            }
        };
        let mut bang = false;
        if alpha && cs.get(i) == Some(&'!') {
            bang = true;
            i += 1;
        }
        let rest: String = cs[i..].iter().collect();
        let rest = format!("{arg_prefix}{rest}");
        let is_map = name.ends_with("map") && name != "mapclear";
        let whole_line = matches!(
            name,
            "global" | "vglobal" | "normal" | "!" | "echo" | "substitute" | "&"
        ) || is_map
            || (matches!(name, "read" | "write") && (bang || rest.trim_start().starts_with('!')));
        let (args, next) = if whole_line {
            (rest, None)
        } else {
            split_bar(&rest)
        };
        let next = match self.ex_one(name, &rg, bang, &args)? {
            Some(n) => Some(n),
            None => next,
        };
        match next {
            Some(n) => self.exec_ex(&n),
            None => Ok(()),
        }
    }

    /// Runs one command; may return a following `|` command.
    fn ex_one(&mut self, name: &str, rg: &Rg, bang: bool, args: &str) -> R<Option<String>> {
        let a = args.trim();
        let cur = self.cursor();
        match name {
            "write" | "update" => {
                if let Some(cmd) = a.strip_prefix('!') {
                    let (x, y) = self.lines(rg, true)?;
                    let data = self.buf().serialize(x, y);
                    let cmd = self.expand_arg(cmd)?;
                    self.shell_interactive(&cmd, Some(&data));
                    return Ok(None);
                }
                if name == "update" && !self.buf().modified() {
                    return Ok(None);
                }
                let to = if a.is_empty() {
                    None
                } else {
                    Some(self.file_arg(a)?)
                };
                let range = if rg.n > 0 {
                    Some(self.lines(rg, true)?)
                } else {
                    None
                };
                let id = self.win().buf;
                let msg = self.write_buf(id, to, range, bang)?;
                self.info(msg);
            }
            "wq" | "xit" | "exit" => {
                if name == "wq" || self.buf().modified() || !a.is_empty() {
                    let to = if a.is_empty() {
                        None
                    } else {
                        Some(self.file_arg(a)?)
                    };
                    let id = self.win().buf;
                    self.write_buf(id, to, None, bang)?;
                }
                self.ex_quit(bang)?;
            }
            "wall" => self.write_all()?,
            "wqall" | "xall" => {
                self.write_all()?;
                self.quit_all(bang)?;
            }
            "quit" => self.ex_quit(bang)?,
            "close" => {
                self.check_abandon(bang)?;
                self.close_window()?;
            }
            "qall" => self.quit_all(bang)?,
            "cquit" => {
                self.exit_code = 1;
                self.quit = true;
            }
            "edit" => {
                if a.is_empty() {
                    if self.buf().modified() && !bang {
                        return Err("E37: No write since last change (add ! to override)".into());
                    }
                    let p = self.buf().path.clone().ok_or("E32: No file name")?;
                    let b = self.buf_mut();
                    b.load(&p)
                        .map_err(|e| format!("E484: Can't open file {}: {e}", p.display()))?;
                    b.lang = syntax::detect(&p, &b.lines[0]);
                    let p = self.buf().clamp(cur, false);
                    self.set_cursor(p);
                } else {
                    let p = self.file_arg(a)?;
                    self.check_abandon(bang)?;
                    let id = self.open_file(&p)?;
                    if id != self.win().buf {
                        self.push_jump();
                        self.switch_buf(id);
                    }
                }
            }
            "enew" => {
                self.check_abandon(bang)?;
                let id = self.new_buf();
                self.switch_buf(id);
            }
            "read" => self.ex_read(rg, args, bang)?,
            "file" => {
                if !a.is_empty() {
                    let p = self.file_arg(a)?;
                    let b = self.buf_mut();
                    b.lang = syntax::detect(&p, &b.lines[0]);
                    b.path = Some(p);
                    b.mtime = None;
                    b.hl_cache.clear();
                }
                self.file_info();
            }
            "saveas" => {
                let p = self.file_arg(a)?;
                if p.exists() && !bang {
                    return Err("E13: File exists (add ! to override)".into());
                }
                let b = self.buf_mut();
                b.lang = syntax::detect(&p, &b.lines[0]);
                b.path = Some(p);
                b.mtime = None;
                b.readonly = false;
                b.hl_cache.clear();
                let id = self.win().buf;
                let msg = self.write_buf(id, None, None, true)?;
                self.info(msg);
            }
            "delete" | "yank" => {
                let mut words = a.split_whitespace();
                let mut reg = None;
                let mut count: Option<usize> = None;
                for w in words.by_ref() {
                    match w.parse() {
                        Ok(n) => count = Some(n),
                        Err(_) => reg = w.chars().next(),
                    }
                }
                let (mut x, mut y) = self.lines(rg, false)?;
                if let Some(c) = count {
                    x = y;
                    y = (x + c.max(1) - 1).min(self.buf().last());
                }
                let r = Range {
                    s: Pos::new(x, 0),
                    e: Pos::new(y, 0),
                    kind: RK::Line,
                };
                if name == "delete" {
                    self.apply_op(Op::Delete, r, reg)?;
                } else {
                    self.apply_op(Op::Yank, r, reg)?;
                    self.win_mut().cursor = cur;
                }
            }
            "put" => {
                let reg = a.chars().next();
                let mut r = self
                    .get_reg(reg)
                    .ok_or_else(|| format!("E353: Nothing in register {}", reg.unwrap_or('"')))?;
                if !r.text.ends_with('\n') {
                    r.text.push('\n');
                }
                let line = if rg.n == 0 { cur.line as i64 + 1 } else { rg.b };
                let at = (if bang { line - 1 } else { line })
                    .clamp(0, self.buf().lines.len() as i64) as usize;
                let n = r.text.matches('\n').count();
                self.buf_mut().insert_lines(at, &r.text);
                let p = self.buf().fnb_pos(at + n - 1);
                self.set_cursor(p);
            }
            "move" | "copy" | "t" => {
                let (x, y) = self.lines(rg, false)?;
                let cs: Vec<char> = a.chars().collect();
                let mut i = 0;
                let dest = self
                    .parse_addr(&cs, &mut i, cur.line as i64 + 1)?
                    .ok_or("E14: Invalid address")?;
                let nl = self.buf().lines.len() as i64;
                if dest < 0 || dest > nl {
                    return Err("E16: Invalid range".into());
                }
                let dest = dest as usize;
                let n = y - x + 1;
                if name == "move" {
                    if dest > x && dest <= y + 1 {
                        if dest == y + 1 || dest == x {
                            return Ok(None);
                        }
                        return Err("E134: Cannot move a range of lines into itself".into());
                    }
                    let b = self.buf_mut();
                    let text = b.delete_lines(x, y);
                    let at = if dest > y { dest - n } else { dest };
                    b.insert_lines(at, &text);
                    let p = self.buf().fnb_pos(at + n - 1);
                    self.set_cursor(p);
                } else {
                    let b = self.buf_mut();
                    let text = b.lines[x..=y].join("\n");
                    b.insert_lines(dest, &text);
                    let p = self.buf().fnb_pos(dest + n - 1);
                    self.set_cursor(p);
                }
            }
            "join" => {
                let (x, y) = self.lines(rg, false)?;
                let joins = if rg.n >= 2 {
                    (y - x).max(1)
                } else {
                    a.parse::<usize>().map_or(1, |c| c.max(2) - 1)
                };
                self.join_lines(x, joins, !bang);
            }
            ">" | "<" => {
                let (x, y) = self.lines(rg, false)?;
                let amount = 1 + a.chars().take_while(|c| c.to_string() == name).count();
                self.shift_lines(x, y, name == ">", amount);
                let p = self.buf().fnb_pos(y);
                self.set_cursor(p);
            }
            "substitute" => return self.ex_substitute(rg, args, false),
            "&" => return self.ex_substitute(rg, args, true),
            "global" => self.ex_global(rg, args, bang)?,
            "vglobal" => self.ex_global(rg, args, true)?,
            "normal" => {
                let keys: Vec<Key> = args
                    .strip_prefix(' ')
                    .unwrap_or(args)
                    .chars()
                    .map(Key::from_char)
                    .collect();
                if rg.n == 0 {
                    self.run_keys(keys);
                } else {
                    let (x, y) = self.lines(rg, false)?;
                    for l in x..=y {
                        if l > self.buf().last() {
                            break;
                        }
                        self.set_cursor(Pos::new(l, 0));
                        self.run_keys(keys.clone());
                    }
                }
            }
            "!" => {
                let mut cmd = self.expand_arg(a)?;
                if cmd.contains('!') && !self.last_shell.is_empty() {
                    cmd = cmd.replace('!', &self.last_shell);
                }
                self.last_shell = cmd.clone();
                if rg.n == 0 {
                    self.shell_interactive(&cmd, None);
                } else {
                    let (x, y) = self.lines(rg, false)?;
                    let mut input = self.buf().lines[x..=y].join("\n");
                    input.push('\n');
                    let out = self.shell_capture(&cmd, &input)?;
                    let b = self.buf_mut();
                    if out.is_empty() {
                        b.delete_lines(x, y);
                    } else {
                        let new: Vec<String> = out
                            .strip_suffix('\n')
                            .unwrap_or(&out)
                            .split('\n')
                            .map(String::from)
                            .collect();
                        b.replace_lines(x, y, &new);
                    }
                    let p = self.buf().fnb_pos(x);
                    self.set_cursor(p);
                    let n = y - x + 1;
                    if n >= 3 {
                        self.info(format!("{n} lines filtered"));
                    }
                }
            }
            "shell" => {
                let sh = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
                self.shell_interactive(&sh, None);
            }
            "stop" | "suspend" => self.suspend(),
            "nohlsearch" => self.hl_on = false,
            "set" => self.ex_set(args)?,
            "syntax" => match a {
                "on" | "enable" | "" => self.opts.syntax = true,
                "off" => self.opts.syntax = false,
                _ => return Err(format!("E410: Invalid :syntax subcommand: {a}")),
            },
            "setfiletype" => {
                self.buf_mut().lang = syntax::by_name(a);
                self.buf_mut().hl_cache.clear();
            }
            "registers" | "display" => {
                let mut names: Vec<char> = self.regs.keys().copied().collect();
                names.sort();
                let mut lines = vec!["--- Registers ---".to_string()];
                for n in names {
                    let r = &self.regs[&n];
                    let shown: String = r
                        .text
                        .chars()
                        .take(200)
                        .map(|c| if c == '\n' { '$' } else { c })
                        .collect();
                    let kind = if r.linewise {
                        'l'
                    } else if r.block {
                        'b'
                    } else {
                        'c'
                    };
                    lines.push(format!("{kind}  \"{n}   {shown}"));
                }
                self.pager(lines);
            }
            "marks" => {
                let b = self.buf();
                let mut ms: Vec<(char, Pos)> = b.marks.iter().map(|(c, p)| (*c, *p)).collect();
                ms.sort();
                let mut lines = vec!["mark line  col text".to_string()];
                for (c, p) in ms {
                    let p = b.clamp(p, false);
                    lines.push(format!(
                        " {c}   {:>4} {:>4} {}",
                        p.line + 1,
                        p.col,
                        b.lines[p.line].trim()
                    ));
                }
                self.pager(lines);
            }
            "ls" | "buffers" | "files" => {
                let (cur_buf, alt) = (self.win().buf, self.win().alt);
                let lines = self
                    .bufs
                    .values()
                    .map(|b| {
                        let line = if b.id == cur_buf {
                            cur.line
                        } else {
                            b.last_cursor.line
                        };
                        format!(
                            "{:>3} {}{}{} \"{}\" line {}",
                            b.id,
                            if b.id == cur_buf {
                                '%'
                            } else if Some(b.id) == alt {
                                '#'
                            } else {
                                ' '
                            },
                            if self.wins.values().any(|w| w.buf == b.id) {
                                'a'
                            } else {
                                'h'
                            },
                            if b.modified() { '+' } else { ' ' },
                            b.name(),
                            line + 1
                        )
                    })
                    .collect();
                self.pager(lines);
            }
            "buffer" => {
                let id = if a.is_empty() {
                    return Ok(None);
                } else if a == "#" {
                    self.win()
                        .alt
                        .filter(|i| self.bufs.contains_key(i))
                        .ok_or("E23: No alternate file")?
                } else if let Ok(n) = a.parse::<usize>() {
                    n
                } else {
                    let hits: Vec<usize> = self
                        .bufs
                        .values()
                        .filter(|b| b.name().contains(a))
                        .map(|b| b.id)
                        .collect();
                    match hits[..] {
                        [one] => one,
                        [] => return Err(format!("E94: No matching buffer for {a}")),
                        _ => return Err(format!("E93: More than one match for {a}")),
                    }
                };
                self.goto_buf(id, bang)?;
            }
            "bnext" | "next" => self.cycle_buf(1, bang)?,
            "bprevious" | "bNext" | "previous" | "Next" => self.cycle_buf(-1, bang)?,
            "bfirst" | "blast" => {
                let mut ids = self
                    .bufs
                    .values()
                    .filter(|b| b.scratch.is_none())
                    .map(|b| b.id);
                let id = if name == "bfirst" {
                    ids.next()
                } else {
                    ids.next_back()
                };
                if let Some(id) = id {
                    self.goto_buf(id, bang)?;
                }
            }
            "bdelete" => {
                let id = if a.is_empty() {
                    self.win().buf
                } else {
                    a.parse().map_err(|_| "E474: Invalid argument")?
                };
                let b = self
                    .bufs
                    .get(&id)
                    .ok_or(format!("E516: No buffers were deleted: {a}"))?;
                if b.modified() && !bang {
                    return Err(format!(
                        "E89: No write since last change for buffer {id} (add ! to override)"
                    ));
                }
                self.delete_buf(id);
            }
            "split" | "vsplit" | "new" | "vnew" => {
                let side = name.starts_with('v');
                let target = if !a.is_empty() {
                    let p = self.file_arg(a)?;
                    Some(self.open_file(&p)?)
                } else if name.ends_with("new") {
                    Some(self.new_buf())
                } else {
                    None
                };
                self.split(side);
                if let Some(id) = target {
                    self.switch_buf(id);
                }
            }
            "only" => self.only_window(),
            "wincmd" => {
                let k = a
                    .chars()
                    .next()
                    .map(Key::from_char)
                    .ok_or("E471: Argument required")?;
                self.window_cmd(k)?;
            }
            "undo" => self.run_keys(vec![Key::Char('u')]),
            "redo" => self.run_keys(vec![Key::Ctrl('r')]),
            "mark" | "k" => {
                let c = a.chars().next().ok_or("E471: Argument required")?;
                let (_, y) = self.lines(rg, false)?;
                self.buf_mut().marks.insert(c, Pos::new(y, 0));
            }
            "=" => {
                let n = if rg.n == 0 {
                    self.buf().lines.len() as i64
                } else {
                    rg.b
                };
                self.emit(vec![n.to_string()]);
            }
            "print" | "number" => {
                let (x, y) = self.lines(rg, false)?;
                let b = self.buf();
                let numbered = name == "number" || a.contains('#');
                let out: Vec<String> = (x..=y)
                    .map(|l| {
                        if numbered {
                            format!("{:>3} {}", l + 1, b.lines[l])
                        } else {
                            b.lines[l].clone()
                        }
                    })
                    .collect();
                let p = self.buf().fnb_pos(y);
                self.set_cursor(p);
                self.emit(out);
            }
            "cd" => {
                let dir = if a.is_empty() {
                    expand_home("~")
                } else {
                    self.file_arg(a)?
                };
                std::env::set_current_dir(&dir)
                    .map_err(|e| format!("E344: Can't change directory: {e}"))?;
                self.info(dir.display().to_string());
            }
            "pwd" => {
                let d = std::env::current_dir().map_err(|e| e.to_string())?;
                self.info(d.display().to_string());
            }
            "source" => {
                let p = self.file_arg(a)?;
                self.source(&p)?;
            }
            "help" => self.ex_help()?,
            "version" => self.info(format!(
                "rsvi {} - a vim-style editor. No mouse.",
                env!("CARGO_PKG_VERSION")
            )),
            "upgrade" => {
                // The check and download block; say so before starting.
                self.info("Checking for a new release...");
                self.render();
                let msg = crate::upgrade::run(bang)?;
                self.info(msg);
            }
            "sort" => self.ex_sort(rg, a, bang)?,
            "retab" => self.ex_retab(rg)?,
            "echo" => {
                let t = a.trim_matches(['"', '\'']);
                self.emit(vec![t.to_string()]);
            }
            "redraw" => self.term.force_redraw(),
            "mapclear" => self.maps.iter_mut().for_each(Vec::clear),
            n if n.ends_with("unmap") => self.ex_unmap(n, args)?,
            n if n.ends_with("map") => self.ex_map(n, args)?,
            _ => return cancel(),
        }
        Ok(None)
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn plural_es(n: usize) -> &'static str {
    if n == 1 { "" } else { "es" }
}
