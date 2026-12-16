//! Normal and visual mode: motions, operators, and the other commands.

use crate::buffer::{Pos, block_cols, clusters, col_at_vcol, str_width, vcol_of};
use crate::editor::{Editor, MapMode, R, VKind, VisDot, cancel, want_col};
use crate::insert::{BlockIns, Ins};
use crate::key::Key;
use crate::uni;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MK {
    Excl,
    Incl,
    Line,
}

pub struct Target {
    pub pos: Pos,
    pub kind: MK,
    /// Remember the old position in the jump list.
    pub jump: bool,
    /// Vertical motion: keep the wanted column.
    pub keep: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Dedent,
    Filter,
    Tilde,
    Lower,
    Upper,
    Rot13,
    Format,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RK {
    /// `s..e`, end exclusive.
    Char,
    /// Lines `s.line..=e.line`.
    Line,
    /// Display columns `l..r` of lines `s.line..=e.line`.
    Block { l: usize, r: usize, eol: bool },
}

#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub s: Pos,
    pub e: Pos,
    pub kind: RK,
}

pub fn make_indent(w: usize, ts: usize, et: bool) -> String {
    if et {
        " ".repeat(w)
    } else {
        "\t".repeat(w / ts) + &" ".repeat(w % ts)
    }
}

fn map_case(op: Op, c: char, out: &mut String) {
    match op {
        Op::Upper => uni::to_upper(c, out),
        Op::Lower => uni::to_lower(c, out),
        Op::Tilde => uni::swap_case(c, out),
        Op::Rot13 => out.push(match c {
            'a'..='z' => (((c as u8 - b'a') + 13) % 26 + b'a') as char,
            'A'..='Z' => (((c as u8 - b'A') + 13) % 26 + b'A') as char,
            _ => c,
        }),
        _ => out.push(c),
    }
}

impl Editor {
    fn target(pos: Pos, kind: MK) -> R<Option<Target>> {
        Ok(Some(Target {
            pos,
            kind,
            jump: false,
            keep: false,
        }))
    }

    fn jump_target(pos: Pos, kind: MK) -> R<Option<Target>> {
        Ok(Some(Target {
            pos,
            kind,
            jump: true,
            keep: false,
        }))
    }

    fn vertical(&self, down: bool, n: usize, first_nonblank: bool) -> R<Option<Target>> {
        let cur = self.cursor();
        let b = self.buf();
        let line = if down {
            if cur.line >= b.last() {
                return cancel();
            }
            cur.line.saturating_add(n).min(b.last())
        } else {
            if cur.line == 0 {
                return cancel();
            }
            cur.line.saturating_sub(n)
        };
        let col = if first_nonblank {
            b.first_nonblank(line)
        } else {
            want_col(&b.lines[line], self.win().want, self.opts.tabstop)
        };
        Ok(Some(Target {
            pos: Pos::new(line, col),
            kind: MK::Line,
            jump: false,
            keep: !first_nonblank,
        }))
    }

    fn do_find(
        &self,
        ch: char,
        fwd: bool,
        till: bool,
        n: usize,
        repeat: bool,
    ) -> R<Option<Target>> {
        let cur = self.cursor();
        match self.buf().find_char(cur, ch, fwd, till, n, repeat) {
            Some(col) => Self::target(
                Pos::new(cur.line, col),
                if fwd { MK::Incl } else { MK::Excl },
            ),
            None => cancel(),
        }
    }

    /// Interprets `k` as a motion. `Ok(None)` means it is not one; for a
    /// `g` prefix the key that followed is then left in `self.gkey`.
    pub fn motion(&mut self, k: Key, count: Option<usize>, op: bool) -> R<Option<Target>> {
        let n = count.unwrap_or(1);
        let cur = self.cursor();
        let ts = self.opts.tabstop;
        match k {
            Key::Char('h') | Key::Left | Key::Backspace | Key::Ctrl('h') => {
                let b = self.buf();
                let mut p = cur;
                for _ in 0..n {
                    if p.col == 0 {
                        break;
                    }
                    p.col = b.prev_col(p.line, p.col);
                }
                if p == cur {
                    cancel()
                } else {
                    Self::target(p, MK::Excl)
                }
            }
            Key::Char('l') | Key::Right | Key::Char(' ') => {
                let b = self.buf();
                let mut p = cur;
                let len = b.len(p.line);
                for _ in 0..n {
                    if p.col >= len {
                        break;
                    }
                    p.col = b.next_col(p.line, p.col);
                }
                if !op {
                    p = b.clamp(p, false);
                }
                if p == cur {
                    cancel()
                } else {
                    Self::target(p, MK::Excl)
                }
            }
            Key::Char('j') | Key::Down | Key::Ctrl('j') | Key::Ctrl('n') => {
                self.vertical(true, n, false)
            }
            Key::Char('k') | Key::Up | Key::Ctrl('p') => self.vertical(false, n, false),
            Key::Char('+') | Key::Enter => self.vertical(true, n, true),
            Key::Char('-') => self.vertical(false, n, true),
            Key::Char('_') => {
                let b = self.buf();
                let line = (cur.line + n - 1).min(b.last());
                Self::target(Pos::new(line, b.first_nonblank(line)), MK::Line)
            }
            Key::Char('0') | Key::Home => Self::target(Pos::new(cur.line, 0), MK::Excl),
            Key::Char('^') => Self::target(
                Pos::new(cur.line, self.buf().first_nonblank(cur.line)),
                MK::Excl,
            ),
            Key::Char('$') | Key::End => {
                let b = self.buf();
                let line = (cur.line + n - 1).min(b.last());
                let p = b.clamp(Pos::new(line, usize::MAX), false);
                self.win_mut().want = usize::MAX;
                Ok(Some(Target {
                    pos: p,
                    kind: MK::Incl,
                    jump: false,
                    keep: true,
                }))
            }
            Key::Char('|') => {
                let col = col_at_vcol(&self.buf().lines[cur.line], n - 1, ts);
                Self::target(Pos::new(cur.line, col), MK::Excl)
            }
            Key::Char(c @ ('w' | 'W')) => {
                let b = self.buf();
                let big = c == 'W';
                let mut p = cur;
                for i in 0..n {
                    let q = b.word_fwd(p, big);
                    // Under an operator the last word does not drag the
                    // line break along.
                    if op && i == n - 1 && q.line > p.line && !b.lines[p.line].is_empty() {
                        p = Pos::new(p.line, b.len(p.line));
                        break;
                    }
                    if q == p {
                        break;
                    }
                    p = q;
                }
                Self::target(p, MK::Excl)
            }
            Key::Char(c @ ('b' | 'B')) => {
                let b = self.buf();
                let mut p = cur;
                for _ in 0..n {
                    p = b.word_back(p, c == 'B');
                }
                Self::target(p, MK::Excl)
            }
            Key::Char(c @ ('e' | 'E')) => {
                let b = self.buf();
                let mut p = cur;
                for _ in 0..n {
                    p = b.word_end(p, c == 'E');
                }
                Self::target(p, MK::Incl)
            }
            Key::Char('G') => {
                let b = self.buf();
                let line = count.map_or(b.last(), |c| c - 1).min(b.last());
                Self::jump_target(Pos::new(line, b.first_nonblank(line)), MK::Line)
            }
            Key::Char('g') => {
                let k2 = self.next_key();
                match k2 {
                    Key::Char('g') => {
                        let b = self.buf();
                        let line = count.map_or(0, |c| c - 1).min(b.last());
                        Self::jump_target(Pos::new(line, b.first_nonblank(line)), MK::Line)
                    }
                    Key::Char(c @ ('e' | 'E')) => {
                        let b = self.buf();
                        let mut p = cur;
                        for _ in 0..n {
                            p = b.word_end_back(p, c == 'E');
                        }
                        Self::target(p, MK::Incl)
                    }
                    Key::Char('_') => {
                        let b = self.buf();
                        let line = (cur.line + n - 1).min(b.last());
                        let len = b.lines[line].trim_end().len();
                        Self::target(
                            b.clamp(Pos::new(line, len.saturating_sub(1)), false),
                            MK::Incl,
                        )
                    }
                    Key::Char('j') | Key::Down => self.vertical(true, n, false),
                    Key::Char('k') | Key::Up => self.vertical(false, n, false),
                    Key::Char('0') | Key::Char('^') | Key::Char('$') | Key::Home | Key::End => {
                        self.motion(k2, count, op)
                    }
                    Key::Char(c @ ('*' | '#')) => self.star(c == '*', false, n),
                    _ => {
                        self.gkey = Some(k2);
                        Ok(None)
                    }
                }
            }
            Key::Char(c @ ('f' | 'F' | 't' | 'T')) => {
                let ch = match self.next_key() {
                    Key::Char(ch) => ch,
                    Key::Tab => '\t',
                    _ => return cancel(),
                };
                let (fwd, till) = (c == 'f' || c == 't', c == 't' || c == 'T');
                self.last_find = Some((ch, fwd, till));
                self.do_find(ch, fwd, till, n, false)
            }
            Key::Char(c @ (';' | ',')) => {
                let Some((ch, fwd, till)) = self.last_find else {
                    return cancel();
                };
                self.do_find(ch, fwd == (c == ';'), till, n, true)
            }
            Key::Char('%') => {
                let b = self.buf();
                match count {
                    Some(c) if c <= 100 => {
                        let line = ((c * b.lines.len()).div_ceil(100)).clamp(1, b.lines.len()) - 1;
                        Self::jump_target(Pos::new(line, b.first_nonblank(line)), MK::Line)
                    }
                    Some(_) => cancel(),
                    None => match b.match_pair(cur) {
                        Some(p) => Self::jump_target(p, MK::Incl),
                        None => cancel(),
                    },
                }
            }
            Key::Char(c @ ('{' | '}')) => {
                let b = self.buf();
                let mut p = cur;
                for _ in 0..n {
                    p = if c == '}' {
                        b.para_fwd(p.line)
                    } else {
                        b.para_back(p.line)
                    };
                }
                Self::jump_target(p, MK::Excl)
            }
            Key::Char(c @ ('(' | ')')) => {
                let b = self.buf();
                let mut p = cur;
                for _ in 0..n {
                    let next = if c == ')' {
                        b.sentence_fwd(p)
                    } else {
                        b.sentence_back(p)
                    };
                    match next {
                        Some(q) => p = q,
                        None if p == cur => return cancel(),
                        None => break,
                    }
                }
                Self::jump_target(p, MK::Excl)
            }
            Key::Char(c @ ('H' | 'M' | 'L')) => {
                let (top, th) = (self.win().top, self.win().th.max(1));
                let b = self.buf();
                let bot = (top + th - 1).min(b.last());
                let line = match c {
                    'H' => (top + n - 1).min(bot),
                    'L' => bot.saturating_sub(n - 1).max(top),
                    _ => (top + bot) / 2,
                };
                Self::jump_target(Pos::new(line, b.first_nonblank(line)), MK::Line)
            }
            Key::Char(c @ ('n' | 'N')) => {
                let fwd = self.search_fwd == (c == 'n');
                let p = self.do_search(fwd, n, cur)?;
                Self::jump_target(p, MK::Excl)
            }
            Key::Char(c @ ('*' | '#')) => self.star(c == '*', true, n),
            Key::Char(c @ ('/' | '?')) => {
                let fwd = c == '/';
                let Some(input) = self.read_cmdline(c, "") else {
                    return cancel();
                };
                let pat = crate::ex::split_delim(&input, c).0;
                if !pat.is_empty() {
                    self.set_search(&pat)?;
                }
                self.search_fwd = fwd;
                let p = self.do_search(fwd, n, cur)?;
                Self::jump_target(p, MK::Excl)
            }
            Key::Char(c @ ('\'' | '`')) => {
                let Key::Char(m) = self.next_key() else {
                    return cancel();
                };
                let p = self.get_mark(m).ok_or("E20: Mark not set")?;
                if c == '\'' {
                    Self::jump_target(
                        Pos::new(p.line, self.buf().first_nonblank(p.line)),
                        MK::Line,
                    )
                } else {
                    Self::jump_target(p, MK::Excl)
                }
            }
            _ => Ok(None),
        }
    }

    /// `*` `#` `g*` `g#`
    fn star(&mut self, fwd: bool, whole: bool, n: usize) -> R<Option<Target>> {
        let cur = self.cursor();
        let (col, word) = match self.buf().word_at(cur) {
            Some((c, w)) => (c, w.to_string()),
            None => return Err("E348: No string under cursor".into()),
        };
        let pat = if whole { format!("\\<{word}\\>") } else { word };
        self.set_search(&pat)?;
        self.hist[1].push(pat);
        self.search_fwd = fwd;
        let p = self.do_search(fwd, n, Pos::new(cur.line, col))?;
        Self::jump_target(p, MK::Excl)
    }

    pub fn goto(&mut self, t: Target) {
        if t.jump {
            self.push_jump();
        }
        let p = self.buf().clamp(t.pos, false);
        if t.keep {
            self.win_mut().cursor = p;
        } else {
            self.set_cursor(p);
        }
    }

    fn motion_range(&self, cur: Pos, t: &Target) -> Range {
        let b = self.buf();
        let (s, mut e) = if t.pos < cur {
            (t.pos, cur)
        } else {
            (cur, t.pos)
        };
        match t.kind {
            MK::Line => Range {
                s,
                e,
                kind: RK::Line,
            },
            MK::Incl => {
                if e.col < b.len(e.line) {
                    e.col = b.next_col(e.line, e.col);
                }
                Range {
                    s,
                    e,
                    kind: RK::Char,
                }
            }
            MK::Excl => {
                if e.col == 0 && e.line > s.line {
                    if s.col <= b.first_nonblank(s.line) {
                        return Range {
                            s,
                            e: Pos::new(e.line - 1, 0),
                            kind: RK::Line,
                        };
                    }
                    e = Pos::new(e.line - 1, b.len(e.line - 1));
                }
                Range {
                    s,
                    e,
                    kind: RK::Char,
                }
            }
        }
    }

    /// Reads the rest of an operator command (`d` was typed: now `w`, `d`,
    /// `ip`, ...) and applies it.
    pub fn operator(
        &mut self,
        op: Op,
        opkey: char,
        g: bool,
        count: Option<usize>,
        reg: Option<char>,
    ) -> R {
        let mut k = self.next_key();
        let mut c2: Option<usize> = None;
        while let Key::Char(d) = k {
            if d.is_ascii_digit() && (d != '0' || c2.is_some()) {
                c2 = Some(
                    c2.unwrap_or(0)
                        .saturating_mul(10)
                        .saturating_add(d as usize - '0' as usize),
                );
                k = self.next_key();
            } else {
                break;
            }
        }
        let total = match (count, c2) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1).saturating_mul(b.unwrap_or(1))),
        };
        let n = total.unwrap_or(1);
        let cur = self.cursor();
        let last = self.buf().last();

        let mut doubled = k == Key::Char(opkey);
        if g && !doubled && k == Key::Char('g') {
            let k2 = self.next_key();
            if k2 == Key::Char(opkey) {
                doubled = true;
            } else {
                self.unread(k2);
            }
        }
        let range = if doubled {
            Range {
                s: Pos::new(cur.line, 0),
                e: Pos::new(cur.line.saturating_add(n - 1).min(last), 0),
                kind: RK::Line,
            }
        } else if matches!(k, Key::Char('i') | Key::Char('a')) {
            let obj = self.next_key();
            self.text_object(k == Key::Char('a'), obj, n)?
        } else if op == Op::Change
            && matches!(k, Key::Char('w') | Key::Char('W'))
            && self.buf().char_at(cur).is_some_and(|c| !c.is_whitespace())
        {
            // `cw` on a word changes to the end of the word, like `ce`,
            // except that it stays on a one-character word.
            let big = k == Key::Char('W');
            let b = self.buf();
            let mut e = b.obj_word(cur, big, false, 1).1;
            for _ in 1..n {
                let last_char = Pos::new(e.line, b.prev_col(e.line, e.col));
                let p = b.word_end(last_char, big);
                e = Pos::new(p.line, b.next_col(p.line, p.col));
            }
            Range {
                s: cur,
                e,
                kind: RK::Char,
            }
        } else {
            match self.motion(k, total, true)? {
                Some(t) => self.motion_range(cur, &t),
                None => return cancel(),
            }
        };
        self.apply_op(op, range, reg)
    }

    pub fn text_object(&mut self, around: bool, k: Key, n: usize) -> R<Range> {
        let cur = self.cursor();
        let b = self.buf();
        let pair = |o: char, c: char| -> R<Range> {
            let (s, e, lines) = b.obj_pair(cur, o, c, around).ok_or_else(String::new)?;
            Ok(Range {
                s,
                e,
                kind: if lines { RK::Line } else { RK::Char },
            })
        };
        match k {
            Key::Char(c @ ('w' | 'W')) => {
                let (s, e) = b.obj_word(cur, c == 'W', around, n);
                Ok(Range {
                    s,
                    e,
                    kind: RK::Char,
                })
            }
            Key::Char(q @ ('"' | '\'' | '`')) => {
                let (s, e) = b.obj_quote(cur, q, around).ok_or_else(String::new)?;
                Ok(Range {
                    s,
                    e,
                    kind: RK::Char,
                })
            }
            Key::Char('(' | ')' | 'b') => pair('(', ')'),
            Key::Char('[' | ']') => pair('[', ']'),
            Key::Char('{' | '}' | 'B') => pair('{', '}'),
            Key::Char('<' | '>') => pair('<', '>'),
            Key::Char('s') => {
                let (s, e) = b.obj_sentence(cur, around, n).ok_or_else(String::new)?;
                Ok(Range {
                    s,
                    e,
                    kind: RK::Char,
                })
            }
            Key::Char('p') => {
                let (s, e) = b.obj_para(cur.line, around, n);
                Ok(Range {
                    s: Pos::new(s, 0),
                    e: Pos::new(e, 0),
                    kind: RK::Line,
                })
            }
            _ => cancel(),
        }
    }

    pub fn extract(&self, r: &Range) -> String {
        let b = self.buf();
        let ts = self.opts.tabstop;
        match r.kind {
            RK::Char => b.text_range(r.s, r.e),
            RK::Line => {
                let mut t = b.lines[r.s.line..=r.e.line].join("\n");
                t.push('\n');
                t
            }
            RK::Block { l, r: rr, eol } => (r.s.line..=r.e.line)
                .map(|i| {
                    let (a, z) = block_cols(&b.lines[i], l, rr, eol, ts);
                    &b.lines[i][a..z]
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    pub fn delete_range(&mut self, r: &Range) {
        let ts = self.opts.tabstop;
        let b = self.buf_mut();
        match r.kind {
            RK::Char => {
                b.delete(r.s, r.e);
            }
            RK::Line => {
                b.delete_lines(r.s.line, r.e.line);
            }
            RK::Block { l, r: rr, eol } => {
                for i in r.s.line..=r.e.line {
                    let (a, z) = block_cols(&b.lines[i], l, rr, eol, ts);
                    b.delete(Pos::new(i, a), Pos::new(i, z));
                }
            }
        }
    }

    /// Byte ranges, per line, covered by a range.
    fn segments(&self, r: &Range) -> Vec<(usize, usize, usize)> {
        let b = self.buf();
        let ts = self.opts.tabstop;
        (r.s.line..=r.e.line.min(b.last()))
            .map(|i| match r.kind {
                RK::Line => (i, 0, b.len(i)),
                RK::Char => (
                    i,
                    if i == r.s.line { r.s.col } else { 0 },
                    if i == r.e.line { r.e.col } else { b.len(i) },
                ),
                RK::Block { l, r: rr, eol } => {
                    let (a, z) = block_cols(&b.lines[i], l, rr, eol, ts);
                    (i, a, z)
                }
            })
            .collect()
    }

    /// Rewrites every character of a range through `f`.
    fn map_range(&mut self, r: &Range, f: impl Fn(char, &mut String)) {
        for (i, a, z) in self.segments(r) {
            let b = self.buf_mut();
            let z = z.min(b.len(i));
            if a >= z {
                continue;
            }
            let old = &b.lines[i][a..z];
            let mut new = String::with_capacity(old.len());
            old.chars().for_each(|c| f(c, &mut new));
            if new != old {
                b.delete(Pos::new(i, a), Pos::new(i, z));
                b.insert(Pos::new(i, a), &new);
            }
        }
    }

    pub fn shift_lines(&mut self, a: usize, b: usize, right: bool, amount: usize) {
        let (sw, ts, et) = (self.opts.sw(), self.opts.tabstop, self.opts.expandtab);
        let buf = self.buf_mut();
        for l in a..=b.min(buf.last()) {
            if buf.lines[l].is_empty() {
                continue;
            }
            let ind = buf.indent(l).to_string();
            let w = str_width(&ind, ts);
            let nw = if right {
                w + sw * amount
            } else {
                w.saturating_sub(sw * amount)
            };
            let new = make_indent(nw, ts, et);
            if new != ind {
                buf.delete(Pos::new(l, 0), Pos::new(l, ind.len()));
                buf.insert(Pos::new(l, 0), &new);
            }
        }
    }

    /// `gq`: re-wraps paragraphs to 'textwidth' (79 when unset).
    fn format_lines(&mut self, a: usize, z: usize) {
        let ts = self.opts.tabstop;
        let tw = if self.opts.textwidth == 0 {
            79
        } else {
            self.opts.textwidth
        };
        let b = self.buf_mut();
        let mut out: Vec<String> = Vec::new();
        let mut i = a;
        while i <= z {
            if b.lines[i].trim().is_empty() {
                out.push(String::new());
                i += 1;
                continue;
            }
            let indent = b.indent(i).to_string();
            let iw = str_width(&indent, ts);
            let mut cur = String::new();
            let mut width = 0;
            while i <= z && !b.lines[i].trim().is_empty() {
                for word in b.lines[i].split_whitespace() {
                    let ww = str_width(word, ts);
                    if !cur.is_empty() && iw + width + 1 + ww > tw {
                        out.push(format!("{indent}{cur}"));
                        cur.clear();
                        width = 0;
                    }
                    if !cur.is_empty() {
                        cur.push(' ');
                        width += 1;
                    }
                    cur.push_str(word);
                    width += ww;
                }
                i += 1;
            }
            out.push(format!("{indent}{cur}"));
        }
        if out[..] != b.lines[a..=z] {
            b.replace_lines(a, z, &out);
        }
        let end = a + out.len() - 1;
        let p = self.buf().fnb_pos(end);
        self.set_cursor(p);
    }

    pub fn apply_op(&mut self, op: Op, r: Range, reg: Option<char>) -> R {
        let linewise = r.kind == RK::Line;
        let block = matches!(r.kind, RK::Block { .. });
        let nl = r.e.line - r.s.line + 1;
        let cur = self.cursor();
        match op {
            Op::Yank => {
                let text = self.extract(&r);
                self.set_reg(reg, text, linewise, block, false);
                let b = self.buf_mut();
                b.marks.insert('[', r.s);
                b.marks.insert(']', r.e);
                if linewise {
                    let p = self.buf().clamp(
                        Pos::new(r.s.line, if cur.line == r.s.line { cur.col } else { 0 }),
                        false,
                    );
                    self.win_mut().cursor = p;
                } else {
                    self.set_cursor(r.s);
                }
                if nl >= 3 {
                    self.info(format!("{nl} lines yanked"));
                }
            }
            Op::Delete => {
                let text = self.extract(&r);
                if text.is_empty() {
                    return cancel();
                }
                self.set_reg(reg, text, linewise, block, true);
                self.delete_range(&r);
                let b = self.buf();
                let p = if linewise {
                    b.fnb_pos(r.s.line)
                } else {
                    b.clamp(r.s, false)
                };
                self.set_cursor(p);
                self.dot_ok = true;
                if linewise && nl >= 3 {
                    self.info(format!("{nl} fewer lines"));
                }
            }
            Op::Change => {
                let text = self.extract(&r);
                self.set_reg(reg, text, linewise, block, true);
                match r.kind {
                    RK::Char => {
                        self.buf_mut().delete(r.s, r.e);
                        self.win_mut().cursor = r.s;
                        self.insert_mode(Ins::default())?;
                    }
                    RK::Line => {
                        let ai = self.opts.autoindent;
                        let b = self.buf_mut();
                        let ind = if ai { b.indent(r.s.line).len() } else { 0 };
                        let e = Pos::new(r.e.line, b.len(r.e.line));
                        b.delete(Pos::new(r.s.line, ind), e);
                        self.win_mut().cursor = Pos::new(r.s.line, ind);
                        self.insert_mode(Ins::default())?;
                    }
                    RK::Block { l, .. } => {
                        self.delete_range(&r);
                        let ts = self.opts.tabstop;
                        let col = col_at_vcol(&self.buf().lines[r.s.line], l, ts);
                        self.win_mut().cursor = Pos::new(r.s.line, col);
                        let block = Some(BlockIns {
                            first: r.s.line + 1,
                            last: r.e.line,
                            vcol: l,
                            append: false,
                            eol: false,
                        });
                        self.insert_mode(Ins {
                            block,
                            ..Default::default()
                        })?;
                    }
                }
            }
            Op::Indent | Op::Dedent => {
                let n = self.op_count.max(1);
                self.shift_lines(r.s.line, r.e.line, op == Op::Indent, n);
                let p = self.buf().fnb_pos(r.s.line);
                self.set_cursor(p);
                self.dot_ok = true;
                if nl >= 3 {
                    self.info(format!(
                        "{nl} lines {}ed 1 time",
                        if op == Op::Indent { ">" } else { "<" }
                    ));
                }
            }
            Op::Tilde | Op::Lower | Op::Upper | Op::Rot13 => {
                self.map_range(&r, |c, out| map_case(op, c, out));
                let p = self.buf().clamp(r.s, false);
                self.set_cursor(p);
                self.dot_ok = true;
            }
            Op::Filter => {
                let pre = if nl == 1 && r.s.line == cur.line {
                    ".!".to_string()
                } else {
                    format!("{},{}!", r.s.line + 1, r.e.line + 1)
                };
                self.set_cursor(Pos::new(r.s.line, 0));
                if let Some(line) = self.read_cmdline(':', &pre) {
                    self.run_ex_line(&line)?;
                    self.dot_ok = true;
                }
            }
            Op::Format => {
                self.format_lines(r.s.line, r.e.line);
                self.dot_ok = true;
            }
        }
        Ok(())
    }

    /// `p` `P` `gp` `gP`
    pub fn put(&mut self, reg: Option<char>, before: bool, count: usize, cursor_after: bool) -> R {
        let r = self
            .get_reg(reg)
            .ok_or_else(|| format!("E353: Nothing in register {}", reg.unwrap_or('"')))?;
        let cur = self.cursor();
        let ts = self.opts.tabstop;
        let count = count.clamp(1, 100_000);
        if r.linewise {
            let mut one = r.text.clone();
            if !one.ends_with('\n') {
                one.push('\n');
            }
            let text = one.repeat(count);
            let at = if before { cur.line } else { cur.line + 1 };
            let nl = text.matches('\n').count();
            let b = self.buf_mut();
            b.insert_lines(at, &text);
            b.marks.insert('[', Pos::new(at, 0));
            b.marks.insert(']', Pos::new(at + nl - 1, 0));
            let p = if cursor_after {
                Pos::new((at + nl).min(b.last()), 0)
            } else {
                b.fnb_pos(at)
            };
            self.set_cursor(p);
            if nl >= 3 {
                self.info(format!("{nl} more lines"));
            }
        } else if r.block {
            let segs: Vec<&str> = r.text.split('\n').collect();
            let width = segs.iter().map(|s| str_width(s, ts)).max().unwrap_or(0);
            let b = self.buf_mut();
            let line0 = &b.lines[cur.line];
            let mut vc = vcol_of(line0, cur.col, ts);
            if !before && !b.cluster_at(cur).is_empty() {
                vc += b.width_at(cur, vc, ts);
            }
            for (i, seg) in segs.iter().enumerate() {
                let l = cur.line + i;
                if l > b.last() {
                    b.insert_lines(l, "");
                }
                let lw = str_width(&b.lines[l], ts);
                if lw < vc {
                    let len = b.len(l);
                    b.insert(Pos::new(l, len), &" ".repeat(vc - lw));
                }
                let col = col_at_vcol(&b.lines[l], vc, ts);
                let mut s = seg.to_string();
                if col < b.len(l) {
                    s.push_str(&" ".repeat(width - str_width(seg, ts)));
                }
                b.insert(Pos::new(l, col), &s.repeat(count));
            }
            let col = col_at_vcol(&self.buf().lines[cur.line], vc, ts);
            self.set_cursor(Pos::new(cur.line, col));
        } else {
            let text = r.text.repeat(count);
            let b = self.buf_mut();
            let mut at = cur;
            if !before && b.len(cur.line) > 0 {
                at.col = b.next_col(cur.line, cur.col);
            }
            let end = b.insert(at, &text);
            b.marks.insert('[', at);
            b.marks.insert(']', end);
            let p = if cursor_after {
                end
            } else if text.contains('\n') {
                at
            } else {
                Pos::new(end.line, b.prev_col(end.line, end.col))
            };
            self.set_cursor(p);
        }
        self.dot_ok = true;
        Ok(())
    }

    /// Joins `count` line breaks starting at line `first`.
    pub fn join_lines(&mut self, first: usize, count: usize, spaces: bool) {
        let b = self.buf_mut();
        let mut pos = None;
        for _ in 0..count {
            if first >= b.last() {
                break;
            }
            let len = b.len(first);
            if !spaces {
                b.delete(Pos::new(first, len), Pos::new(first + 1, 0));
                pos = Some(Pos::new(first, len));
                continue;
            }
            let next = &b.lines[first + 1];
            let lead = next.len() - next.trim_start().len();
            let no_space = len == 0
                || lead == next.len()
                || next[lead..].starts_with(')')
                || b.lines[first].ends_with([' ', '\t']);
            b.delete(Pos::new(first, len), Pos::new(first + 1, lead));
            if !no_space {
                b.insert(Pos::new(first, len), " ");
            }
            pos = Some(Pos::new(first, len));
        }
        if let Some(p) = pos {
            let p = self.buf().clamp(p, false);
            self.set_cursor(p);
        }
    }

    /// Reads the optional `"x` register and count that start a command.
    fn prefix(&mut self, first: Key, mode: MapMode) -> R<(Key, Option<char>, Option<usize>)> {
        let mut k = first;
        let mut reg = None;
        let mut count: Option<usize> = None;
        loop {
            match k {
                Key::Char('"') => {
                    let Key::Char(c) = self.next_key() else {
                        return cancel();
                    };
                    reg = Some(c);
                }
                Key::Char(c) if c.is_ascii_digit() && (c != '0' || count.is_some()) => {
                    let d = c as usize - '0' as usize;
                    count = Some(
                        count
                            .unwrap_or(0)
                            .saturating_mul(10)
                            .saturating_add(d)
                            .min(1_000_000_000),
                    );
                }
                _ => break,
            }
            k = self.next_key_m(mode);
        }
        self.cmd_start = self.rec_keys.len().saturating_sub(1);
        self.cmd_reg = reg;
        self.cmd_count = count;
        Ok((k, reg, count))
    }

    fn chars_range(&self, n: usize, back: bool) -> Range {
        let cur = self.cursor();
        let b = self.buf();
        let mut p = cur;
        for _ in 0..n {
            if back {
                if p.col == 0 {
                    break;
                }
                p.col = b.prev_col(p.line, p.col);
            } else {
                if p.col >= b.len(p.line) {
                    break;
                }
                p.col = b.next_col(p.line, p.col);
            }
        }
        if back {
            Range {
                s: p,
                e: cur,
                kind: RK::Char,
            }
        } else {
            Range {
                s: cur,
                e: p,
                kind: RK::Char,
            }
        }
    }

    fn lines_range(&self, n: usize) -> Range {
        let cur = self.cursor();
        let last = self.buf().last();
        Range {
            s: Pos::new(cur.line, 0),
            e: Pos::new(cur.line.saturating_add(n - 1).min(last), 0),
            kind: RK::Line,
        }
    }

    pub fn normal_cmd(&mut self, first: Key) -> R {
        let (k, reg, count) = self.prefix(first, MapMode::Normal)?;
        let n = count.unwrap_or(1);
        let simple_op = match k {
            Key::Char('d') => Some((Op::Delete, 'd')),
            Key::Char('c') => Some((Op::Change, 'c')),
            Key::Char('y') => Some((Op::Yank, 'y')),
            Key::Char('<') => Some((Op::Dedent, '<')),
            Key::Char('>') => Some((Op::Indent, '>')),
            Key::Char('!') => Some((Op::Filter, '!')),
            _ => None,
        };
        if let Some((op, key)) = simple_op {
            return self.operator(op, key, false, count, reg);
        }
        if let Some(t) = self.motion(k, count, false)? {
            self.goto(t);
            return Ok(());
        }
        if let Some(g) = self.gkey.take() {
            return self.g_cmd(g, count, reg);
        }
        let cur = self.cursor();
        match k {
            Key::Char('i') | Key::Insert => self.insert_mode(Ins {
                count: n,
                ..Default::default()
            }),
            Key::Char('a') => {
                let b = self.buf();
                if b.len(cur.line) > 0 {
                    let c = b.next_col(cur.line, cur.col);
                    self.win_mut().cursor.col = c;
                }
                self.insert_mode(Ins {
                    count: n,
                    ..Default::default()
                })
            }
            Key::Char('I') => {
                let c = self.buf().first_nonblank(cur.line);
                self.win_mut().cursor.col = c;
                self.insert_mode(Ins {
                    count: n,
                    ..Default::default()
                })
            }
            Key::Char('A') => {
                let c = self.buf().len(cur.line);
                self.win_mut().cursor.col = c;
                self.insert_mode(Ins {
                    count: n,
                    ..Default::default()
                })
            }
            Key::Char(c @ ('o' | 'O')) => self.open_line(c == 'O'),
            Key::Char('x') | Key::Delete => {
                let r = self.chars_range(n, false);
                self.apply_op(Op::Delete, r, reg)
            }
            Key::Char('X') => {
                let r = self.chars_range(n, true);
                self.apply_op(Op::Delete, r, reg)
            }
            Key::Char(c @ ('D' | 'C')) => {
                let b = self.buf();
                let line = cur.line.saturating_add(n - 1).min(b.last());
                let r = Range {
                    s: cur,
                    e: Pos::new(line, b.len(line)),
                    kind: RK::Char,
                };
                if c == 'C' {
                    self.apply_op(Op::Change, r, reg)
                } else {
                    self.apply_op(Op::Delete, r, reg)
                }
            }
            Key::Char('s') => {
                let r = self.chars_range(n, false);
                self.apply_op(Op::Change, r, reg)
            }
            Key::Char('S') => {
                let r = self.lines_range(n);
                self.apply_op(Op::Change, r, reg)
            }
            Key::Char('Y') => {
                let r = self.lines_range(n);
                self.apply_op(Op::Yank, r, reg)
            }
            Key::Char(c @ ('p' | 'P')) => self.put(reg, c == 'P', n, false),
            Key::Char('r') => {
                let c = match self.next_key() {
                    Key::Char(c) => c,
                    Key::Enter => '\n',
                    Key::Tab => '\t',
                    _ => return cancel(),
                };
                let r = self.chars_range(n, false);
                if clusters(&self.buf().text_range(r.s, r.e)).count() < n {
                    return cancel();
                }
                let b = self.buf_mut();
                b.delete(r.s, r.e);
                if c == '\n' {
                    b.insert(cur, "\n");
                    let p = self.buf().fnb_pos(cur.line + 1);
                    self.set_cursor(p);
                } else {
                    let s: String = std::iter::repeat_n(c, n).collect();
                    let end = b.insert(cur, &s);
                    self.set_cursor(Pos::new(cur.line, end.col - c.len_utf8()));
                }
                self.dot_ok = true;
                Ok(())
            }
            Key::Char('R') => self.insert_mode(Ins {
                count: n,
                replace: true,
                ..Default::default()
            }),
            Key::Char('J') => {
                self.join_lines(cur.line, n.max(2) - 1, true);
                self.dot_ok = true;
                Ok(())
            }
            Key::Char('~') => {
                let r = self.chars_range(n, false);
                if r.s == r.e {
                    return cancel();
                }
                self.map_range(&r, |c, out| map_case(Op::Tilde, c, out));
                self.set_cursor(r.e);
                self.dot_ok = true;
                Ok(())
            }
            Key::Char('u') => {
                for _ in 0..n {
                    match self.buf_mut().undo() {
                        Some(p) => {
                            let p = self.buf().clamp(p, false);
                            self.set_cursor(p);
                        }
                        None => {
                            self.info("Already at oldest change");
                            break;
                        }
                    }
                }
                Ok(())
            }
            Key::Ctrl('r') => {
                for _ in 0..n {
                    match self.buf_mut().redo() {
                        Some(p) => {
                            let p = self.buf().clamp(p, false);
                            self.set_cursor(p);
                        }
                        None => {
                            self.info("Already at newest change");
                            break;
                        }
                    }
                }
                Ok(())
            }
            Key::Char('.') => self.dot_repeat(count),
            Key::Char('&') => self.exec_ex("s"),
            Key::Char('q') => {
                if let Some((r, mut keys)) = self.macro_rec.take() {
                    if keys.last() == Some(&Key::Char('q')) {
                        keys.pop();
                    }
                    let text: String = keys.iter().map(|k| k.to_char()).collect();
                    self.set_reg(Some(r), text, false, false, false);
                    return Ok(());
                }
                let Key::Char(c) = self.next_key() else {
                    return cancel();
                };
                if !c.is_ascii_alphanumeric() {
                    return cancel();
                }
                if c.is_ascii_lowercase() || c.is_ascii_digit() {
                    self.regs.remove(&c);
                }
                self.macro_rec = Some((c, Vec::new()));
                Ok(())
            }
            Key::Char('@') => {
                let Key::Char(mut c) = self.next_key() else {
                    return cancel();
                };
                if c == '@' {
                    c = self.last_macro.ok_or("E748: No previously used register")?;
                }
                if c == ':' {
                    let l = self.last_ex.clone();
                    for _ in 0..n {
                        self.exec_ex(&l)?;
                    }
                    return Ok(());
                }
                let r = self
                    .get_reg(Some(c))
                    .ok_or_else(|| format!("E353: Nothing in register {c}"))?;
                self.last_macro = Some(c);
                let keys: Vec<Key> = r.text.chars().map(Key::from_char).collect();
                let reps = n.min(1_000_000 / keys.len().max(1)).max(1);
                for _ in 0..reps {
                    for k in keys.iter().rev() {
                        self.queue.push_front(*k);
                    }
                }
                Ok(())
            }
            Key::Char('m') => {
                let Key::Char(c) = self.next_key() else {
                    return cancel();
                };
                if !(c.is_ascii_alphabetic() || matches!(c, '\'' | '`' | '<' | '>' | '[' | ']')) {
                    return cancel();
                }
                let c = if c == '`' { '\'' } else { c };
                self.buf_mut().marks.insert(c, cur);
                Ok(())
            }
            Key::Char('v') => self.start_visual(VKind::Char),
            Key::Char('V') => self.start_visual(VKind::Line),
            Key::Ctrl('v') => self.start_visual(VKind::Block),
            Key::Char(':') => {
                let init = match count {
                    Some(c) if c > 1 => format!(".,.+{}", c - 1),
                    Some(_) => ".".into(),
                    None => String::new(),
                };
                match self.read_cmdline(':', &init) {
                    Some(line) => self.run_ex_line(&line),
                    None => Ok(()),
                }
            }
            Key::Char('Z') => match self.next_key() {
                Key::Char('Z') => self.exec_ex("x"),
                Key::Char('Q') => self.exec_ex("q!"),
                _ => cancel(),
            },
            Key::Char('z') => {
                let k2 = self.next_key();
                let th = self.win().th.max(1);
                if let Some(c) = count {
                    let p = self.buf().fnb_pos(c - 1);
                    self.set_cursor(p);
                }
                let line = self.cursor().line;
                let fnb = matches!(k2, Key::Enter | Key::Char('.') | Key::Char('-'));
                let top = match k2 {
                    Key::Char('t') | Key::Enter => line,
                    Key::Char('z') | Key::Char('.') => line.saturating_sub(th / 2),
                    Key::Char('b') | Key::Char('-') => (line + 1).saturating_sub(th),
                    _ => return cancel(),
                };
                self.win_mut().top = top;
                if fnb {
                    let p = self.buf().fnb_pos(line);
                    self.set_cursor(p);
                }
                Ok(())
            }
            Key::Char('K') => {
                let word = self
                    .buf()
                    .word_at(cur)
                    .map(|w| w.1.to_string())
                    .ok_or_else(String::new)?;
                self.shell_interactive(&format!("man {word}"), None);
                Ok(())
            }
            Key::Ctrl('g') => {
                self.file_info();
                Ok(())
            }
            Key::Ctrl('l') => {
                self.term.force_redraw();
                Ok(())
            }
            Key::Ctrl('z') => {
                self.suspend();
                Ok(())
            }
            Key::Ctrl('^') => self.exec_ex("b#"),
            Key::Ctrl('o') => {
                self.jump_back(n);
                Ok(())
            }
            Key::Tab => {
                self.jump_fwd(n);
                Ok(())
            }
            Key::Ctrl('a') => self.increment(n as i64),
            Key::Ctrl('x') => self.increment(-(n as i64)),
            Key::Ctrl('e' | 'y' | 'd' | 'u' | 'f' | 'b') | Key::PageDown | Key::PageUp => {
                self.scroll(k, count)
            }
            Key::Ctrl('w') => {
                let k2 = self.next_key();
                self.window_cmd(k2)
            }
            Key::Paste => {
                let text = self.paste_buf.clone();
                if text.is_empty() {
                    return Ok(());
                }
                let end = self.buf_mut().insert(cur, &text);
                let p = self
                    .buf()
                    .clamp(Pos::new(end.line, end.col.saturating_sub(1)), false);
                self.set_cursor(p);
                self.dot_ok = true;
                Ok(())
            }
            Key::F(1) => self.exec_ex("help"),
            Key::Ctrl('c') => {
                self.info("Type  :qa!  and press <Enter> to abandon all changes and exit rsvi");
                Ok(())
            }
            Key::Esc => Ok(()),
            _ => cancel(),
        }
    }

    /// Commands that start with `g` and are not motions.
    fn g_cmd(&mut self, g: Key, count: Option<usize>, reg: Option<char>) -> R {
        let n = count.unwrap_or(1);
        let cur = self.cursor();
        match g {
            Key::Char('~') => self.operator(Op::Tilde, '~', true, count, reg),
            Key::Char('u') => self.operator(Op::Lower, 'u', true, count, reg),
            Key::Char('U') => self.operator(Op::Upper, 'U', true, count, reg),
            Key::Char('?') => self.operator(Op::Rot13, '?', true, count, reg),
            Key::Char('q') => self.operator(Op::Format, 'q', true, count, reg),
            Key::Char('J') => {
                self.join_lines(cur.line, n.max(2) - 1, false);
                self.dot_ok = true;
                Ok(())
            }
            Key::Char(c @ ('p' | 'P')) => self.put(reg, c == 'P', n, true),
            Key::Char('v') => {
                let (kind, a, c, want) = self.last_visual.ok_or_else(String::new)?;
                let b = self.buf();
                let (a, c) = (b.clamp(a, false), b.clamp(c, false));
                self.vstart = a;
                self.set_cursor(c);
                self.win_mut().want = want;
                self.visual = Some(kind);
                Ok(())
            }
            Key::Char('i') => {
                if let Some(p) = self.buf().marks.get(&'^').copied() {
                    let p = self.buf().clamp(p, true);
                    self.win_mut().cursor = p;
                }
                self.insert_mode(Ins {
                    count: n,
                    ..Default::default()
                })
            }
            Key::Char('I') => {
                self.win_mut().cursor.col = 0;
                self.insert_mode(Ins {
                    count: n,
                    ..Default::default()
                })
            }
            Key::Char('a') => {
                // Every code point of the character under the cursor.
                let parts: Vec<String> = self
                    .buf()
                    .cluster_at(cur)
                    .chars()
                    .map(|c| {
                        let shown = if crate::term::char_cells(c) == 0 {
                            format!(" {c}")
                        } else {
                            c.escape_debug().to_string()
                        };
                        let name = uni::name(c).map(|n| format!(", {n}")).unwrap_or_default();
                        format!(
                            "<{shown}> {}, Hex {:02x}, Oct {:03o}{name}",
                            c as u32, c as u32, c as u32
                        )
                    })
                    .collect();
                if parts.is_empty() {
                    self.info("NUL");
                } else {
                    self.info(parts.join("  "));
                }
                Ok(())
            }
            Key::Char('f') => {
                let line = &self.buf().lines[cur.line];
                let is_f = |c: char| !c.is_whitespace() && !"\"'<>()[]{},;|".contains(c);
                let s = line[..cur.col.min(line.len())]
                    .rfind(|c| !is_f(c))
                    .map_or(0, |i| i + 1);
                let e = line[s..].find(|c| !is_f(c)).map_or(line.len(), |i| s + i);
                let name = line[s..e].trim_end_matches([':', '.']).to_string();
                if name.is_empty() {
                    return Err("E446: No file name under cursor".into());
                }
                self.exec_ex(&format!("e {name}"))
            }
            Key::Char('d') => {
                let (_, word) = self
                    .buf()
                    .word_at(cur)
                    .ok_or("E348: No string under cursor")?;
                let pat = format!("\\<{word}\\>");
                self.set_search(&pat)?;
                self.search_fwd = true;
                self.push_jump();
                let last = self.buf().last();
                let from = Pos::new(last, self.buf().len(last));
                let p = self.do_search(true, 1, from)?;
                self.msg = None;
                self.set_cursor(p);
                Ok(())
            }
            Key::Char('&') => self.exec_ex("%&&"),
            _ => cancel(),
        }
    }

    fn start_visual(&mut self, kind: VKind) -> R {
        self.visual = Some(kind);
        self.vstart = self.cursor();
        Ok(())
    }

    fn open_line(&mut self, above: bool) -> R {
        let cur = self.cursor();
        let ai = self.opts.autoindent;
        let b = self.buf_mut();
        let ind = if ai {
            b.indent(cur.line).to_string()
        } else {
            String::new()
        };
        let p = if above {
            b.insert(Pos::new(cur.line, 0), &format!("{ind}\n"));
            Pos::new(cur.line, ind.len())
        } else {
            let len = b.len(cur.line);
            b.insert(Pos::new(cur.line, len), &format!("\n{ind}"));
            Pos::new(cur.line + 1, ind.len())
        };
        self.win_mut().cursor = p;
        self.insert_mode(Ins {
            ai: !ind.is_empty(),
            ..Default::default()
        })
    }

    fn dot_repeat(&mut self, count: Option<usize>) -> R {
        let Some(mut d) = self.dot.clone() else {
            return cancel();
        };
        if count.is_some() {
            d.count = count;
            if let Some(dd) = &mut self.dot {
                dd.count = count;
            }
        }
        let mut keys: Vec<Key> = Vec::new();
        if let Some(r) = d.reg {
            keys.push(Key::Char('"'));
            keys.push(Key::Char(r));
        }
        if let Some(c) = d.count {
            keys.extend(c.to_string().chars().map(Key::Char));
        }
        keys.extend(d.keys.iter().copied());
        for k in keys.into_iter().rev() {
            self.queue.push_front(k);
        }
        if let Some(v) = d.visual {
            // Rebuild a selection of the same shape at the cursor.
            let ts = self.opts.tabstop;
            let cur = self.cursor();
            let b = self.buf();
            let line = (cur.line + v.lines).min(b.last());
            let text = &b.lines[line];
            let col = match v.kind {
                VKind::Line => 0,
                VKind::Char if v.lines == 0 => clusters(&text[cur.col.min(text.len())..])
                    .nth(v.cols.saturating_sub(1))
                    .map_or(text.len(), |(i, _)| cur.col + i),
                VKind::Char => clusters(text).nth(v.cols).map_or(text.len(), |(i, _)| i),
                VKind::Block => {
                    let l = vcol_of(&b.lines[cur.line], cur.col, ts);
                    col_at_vcol(text, l + v.cols.saturating_sub(1), ts)
                }
            };
            let end = b.clamp(Pos::new(line, col), false);
            self.vstart = cur;
            self.visual = Some(v.kind);
            self.set_cursor(end);
            if v.eol {
                self.win_mut().want = usize::MAX;
            }
        }
        let saved = std::mem::take(&mut self.rec_keys);
        self.in_dot += 1;
        let k = self.next_key();
        let r = if self.visual.is_some() {
            self.visual_cmd(k)
        } else {
            self.normal_cmd(k)
        };
        self.in_dot -= 1;
        if self.visual.is_some() {
            self.exit_visual();
        }
        self.rec_keys = saved;
        self.dot_ok = false;
        self.pending_vis = None;
        r
    }

    /// Ctrl-A / Ctrl-X
    fn increment(&mut self, delta: i64) -> R {
        let cur = self.cursor();
        let line = self.buf().lines[cur.line].clone();
        let b = line.as_bytes();
        let mut i = 0;
        let (s, e) = loop {
            while i < b.len() && !b[i].is_ascii_digit() {
                i += 1;
            }
            if i >= b.len() {
                return cancel();
            }
            let s = i;
            let hex = b[i] == b'0'
                && matches!(b.get(i + 1), Some(b'x' | b'X'))
                && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
            if hex {
                i += 2;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
            } else {
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i > cur.col {
                break (s, i);
            }
        };
        let text = &line[s..e];
        let (start, new) =
            if let Some(h) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                let v = u64::from_str_radix(h, 16).map_err(|_| String::new())?;
                (
                    s,
                    format!(
                        "{}{:0w$x}",
                        &text[..2],
                        v.wrapping_add(delta as u64),
                        w = h.len()
                    ),
                )
            } else {
                let neg = s > 0 && b[s - 1] == b'-';
                let v: i64 = text.parse().map_err(|_| String::new())?;
                let v = if neg { -v } else { v };
                (
                    if neg { s - 1 } else { s },
                    v.saturating_add(delta).to_string(),
                )
            };
        let buf = self.buf_mut();
        buf.delete(Pos::new(cur.line, start), Pos::new(cur.line, e));
        buf.insert(Pos::new(cur.line, start), &new);
        self.set_cursor(Pos::new(cur.line, start + new.len() - 1));
        self.dot_ok = true;
        Ok(())
    }

    fn scroll(&mut self, k: Key, count: Option<usize>) -> R {
        let th = self.win().th.max(1);
        let last = self.buf().last();
        let so = self.opts.scrolloff.min((th - 1) / 2);
        let w = self.win_mut();
        let mut line = w.cursor.line;
        match k {
            Key::Ctrl('e') => {
                w.top = (w.top + count.unwrap_or(1)).min(last);
                line = line.max((w.top + so).min(last));
            }
            Key::Ctrl('y') => {
                w.top = w.top.saturating_sub(count.unwrap_or(1));
                line = line.min((w.top + th - 1).saturating_sub(so));
            }
            Key::Ctrl('d') => {
                if line >= last {
                    return cancel();
                }
                let n = count.unwrap_or(th / 2).max(1);
                line = (line + n).min(last);
                w.top = (w.top + n).min(last);
            }
            Key::Ctrl('u') => {
                if line == 0 {
                    return cancel();
                }
                let n = count.unwrap_or(th / 2).max(1);
                line = line.saturating_sub(n);
                w.top = w.top.saturating_sub(n);
            }
            Key::Ctrl('f') | Key::PageDown => {
                if w.top >= last {
                    return cancel();
                }
                let n = count.unwrap_or(1) * th.saturating_sub(2).max(1);
                w.top = (w.top + n).min(last);
                line = line.max((w.top + so).min(last));
            }
            _ => {
                if w.top == 0 {
                    return cancel();
                }
                let n = count.unwrap_or(1) * th.saturating_sub(2).max(1);
                w.top = w.top.saturating_sub(n);
                line = line.min((w.top + th - 1).saturating_sub(so));
            }
        }
        let b = self.buf();
        let line = line.min(last);
        let col = want_col(&b.lines[line], self.win().want, self.opts.tabstop);
        let p = b.clamp(Pos::new(line, col), false);
        self.win_mut().cursor = p;
        Ok(())
    }

    pub fn window_cmd(&mut self, k: Key) -> R {
        match k {
            Key::Char('s') | Key::Ctrl('s') => self.split(false),
            Key::Char('v') | Key::Ctrl('v') => self.split(true),
            Key::Char('n') | Key::Ctrl('n') => return self.exec_ex("new"),
            Key::Char('c') => return self.close_window(),
            Key::Char('q') | Key::Ctrl('q') => return self.exec_ex("q"),
            Key::Char('o') | Key::Ctrl('o') => self.only_window(),
            Key::Char('w')
            | Key::Ctrl('w')
            | Key::Char('W')
            | Key::Char('p')
            | Key::Char('t')
            | Key::Char('b') => {
                let order = self.window_order();
                let i = order.iter().position(|&w| w == self.cur_win).unwrap_or(0);
                let n = order.len();
                self.cur_win = order[match k {
                    Key::Char('W') | Key::Char('p') => (i + n - 1) % n,
                    Key::Char('t') => 0,
                    Key::Char('b') => n - 1,
                    _ => (i + 1) % n,
                }];
            }
            Key::Char('h') | Key::Ctrl('h') | Key::Left | Key::Backspace => {
                return self.win_dir('h');
            }
            Key::Char('j') | Key::Ctrl('j') | Key::Down => return self.win_dir('j'),
            Key::Char('k') | Key::Ctrl('k') | Key::Up => return self.win_dir('k'),
            Key::Char('l') | Key::Ctrl('l') | Key::Right => return self.win_dir('l'),
            Key::Char('=') => {}
            _ => return cancel(),
        }
        Ok(())
    }

    // ---- visual mode ---------------------------------------------------

    pub fn visual_range(&self) -> Range {
        let Some(sel) = self.selection() else {
            let c = self.cursor();
            return Range {
                s: c,
                e: c,
                kind: RK::Char,
            };
        };
        let b = self.buf();
        let ts = self.opts.tabstop;
        match sel.kind {
            VKind::Line => Range {
                s: Pos::new(sel.s.line, 0),
                e: Pos::new(sel.e.line, 0),
                kind: RK::Line,
            },
            VKind::Char => {
                let mut e = sel.e;
                if sel.eol && e.line < b.last() {
                    // `v$` takes the line break too.
                    e = Pos::new(e.line + 1, 0);
                } else if e.col < b.len(e.line) {
                    e.col = b.next_col(e.line, e.col);
                }
                Range {
                    s: sel.s,
                    e,
                    kind: RK::Char,
                }
            }
            VKind::Block => {
                let col = col_at_vcol(&b.lines[sel.s.line], sel.l, ts);
                Range {
                    s: Pos::new(sel.s.line, col),
                    e: Pos::new(sel.e.line, 0),
                    kind: RK::Block {
                        l: sel.l,
                        r: sel.r,
                        eol: sel.eol,
                    },
                }
            }
        }
    }

    /// Remembers the shape of the selection for `.`.
    fn vis_dot(&mut self) {
        let Some(sel) = self.selection() else { return };
        let b = self.buf();
        let lines = sel.e.line - sel.s.line;
        let cols = match sel.kind {
            VKind::Line => 0,
            VKind::Char if lines == 0 => {
                clusters(&b.lines[sel.s.line][sel.s.col..sel.e.col]).count() + 1
            }
            VKind::Char => clusters(&b.lines[sel.e.line][..sel.e.col]).count(),
            VKind::Block => sel.r - sel.l,
        };
        self.pending_vis = Some(VisDot {
            kind: sel.kind,
            lines,
            cols,
            eol: sel.eol,
        });
    }

    fn visual_op(&mut self, op: Op, force_line: bool, n: usize, reg: Option<char>) -> R {
        let mut r = self.visual_range();
        if force_line {
            match &mut r.kind {
                RK::Block { eol, .. } => *eol = true,
                k => *k = RK::Line,
            }
        }
        self.vis_dot();
        self.exit_visual();
        self.op_count = n;
        let res = self.apply_op(op, r, reg);
        self.op_count = 1;
        res
    }

    pub fn visual_cmd(&mut self, first: Key) -> R {
        let (k, reg, count) = self.prefix(first, MapMode::Visual)?;
        let n = count.unwrap_or(1);
        let kind = self.visual.unwrap_or(VKind::Char);
        let op = match k {
            Key::Char('d') | Key::Char('x') | Key::Delete => Some((Op::Delete, false)),
            Key::Char('X') | Key::Char('D') => Some((Op::Delete, true)),
            Key::Char('y') => Some((Op::Yank, false)),
            Key::Char('Y') => Some((Op::Yank, kind != VKind::Block)),
            Key::Char('c') | Key::Char('s') => Some((Op::Change, false)),
            Key::Char('C') | Key::Char('S') | Key::Char('R') => Some((Op::Change, true)),
            Key::Char('<') => Some((Op::Dedent, false)),
            Key::Char('>') => Some((Op::Indent, false)),
            Key::Char('~') => Some((Op::Tilde, false)),
            Key::Char('u') => Some((Op::Lower, false)),
            Key::Char('U') => Some((Op::Upper, false)),
            Key::Char('!') => Some((Op::Filter, false)),
            _ => None,
        };
        if let Some((op, force_line)) = op {
            return self.visual_op(op, force_line, n, reg);
        }
        match k {
            Key::Esc | Key::Ctrl('c') => {
                self.exit_visual();
                Ok(())
            }
            Key::Char('v') | Key::Char('V') | Key::Ctrl('v') => {
                let new = match k {
                    Key::Char('v') => VKind::Char,
                    Key::Char('V') => VKind::Line,
                    _ => VKind::Block,
                };
                if new == kind {
                    self.exit_visual();
                } else {
                    self.visual = Some(new);
                }
                Ok(())
            }
            Key::Char('o') | Key::Char('O') => {
                let c = self.cursor();
                let s = self.vstart;
                self.vstart = c;
                self.set_cursor(s);
                Ok(())
            }
            Key::Char('i') | Key::Char('a') => {
                let obj = self.next_key();
                let r = self.text_object(k == Key::Char('a'), obj, n)?;
                let b = self.buf();
                match r.kind {
                    RK::Line => {
                        self.visual = Some(VKind::Line);
                        self.vstart = r.s;
                        self.set_cursor(Pos::new(r.e.line, 0));
                    }
                    _ => {
                        if r.e <= r.s {
                            return cancel();
                        }
                        let e = if r.e.col == 0 {
                            Pos::new(r.e.line - 1, b.len(r.e.line - 1))
                        } else {
                            Pos::new(r.e.line, b.prev_col(r.e.line, r.e.col))
                        };
                        self.vstart = r.s;
                        self.set_cursor(e);
                    }
                }
                Ok(())
            }
            Key::Char(':') => {
                self.exit_visual();
                match self.read_cmdline(':', "'<,'>") {
                    Some(l) => self.run_ex_line(&l),
                    None => Ok(()),
                }
            }
            Key::Char('J') => {
                let r = self.visual_range();
                self.vis_dot();
                self.exit_visual();
                self.join_lines(r.s.line, (r.e.line - r.s.line).max(1), true);
                self.dot_ok = true;
                Ok(())
            }
            Key::Char('r') => {
                let c = match self.next_key() {
                    Key::Char(c) => c,
                    _ => return cancel(),
                };
                let r = self.visual_range();
                self.vis_dot();
                self.exit_visual();
                self.map_range(&r, |_, out| out.push(c));
                let p = self.buf().clamp(r.s, false);
                self.set_cursor(p);
                self.dot_ok = true;
                Ok(())
            }
            Key::Char('p') | Key::Char('P') => self.visual_put(reg),
            Key::Char(c @ ('I' | 'A')) => {
                let r = self.visual_range();
                let append = c == 'A';
                self.vis_dot();
                self.exit_visual();
                let ts = self.opts.tabstop;
                match r.kind {
                    RK::Block { l, r: rr, eol } => {
                        let vc = if append { rr } else { l };
                        let line = r.s.line;
                        let b = self.buf_mut();
                        let col = if append && eol {
                            b.len(line)
                        } else {
                            let w = str_width(&b.lines[line], ts);
                            if append && w < vc {
                                let len = b.len(line);
                                b.insert(Pos::new(line, len), &" ".repeat(vc - w));
                            }
                            col_at_vcol(&b.lines[line], vc, ts)
                        };
                        self.win_mut().cursor = Pos::new(line, col);
                        let block = Some(BlockIns {
                            first: line + 1,
                            last: r.e.line,
                            vcol: vc,
                            append,
                            eol,
                        });
                        self.insert_mode(Ins {
                            block,
                            ..Default::default()
                        })
                    }
                    RK::Line => {
                        let b = self.buf();
                        let p = if append {
                            Pos::new(r.e.line, b.len(r.e.line))
                        } else {
                            Pos::new(r.s.line, 0)
                        };
                        self.win_mut().cursor = p;
                        self.insert_mode(Ins::default())
                    }
                    RK::Char => {
                        self.win_mut().cursor = if append {
                            self.buf().clamp(r.e, true)
                        } else {
                            r.s
                        };
                        self.insert_mode(Ins::default())
                    }
                }
            }
            _ => {
                if let Some(t) = self.motion(k, count, false)? {
                    self.goto(t);
                    return Ok(());
                }
                match self.gkey.take() {
                    Some(Key::Char('v')) => {
                        let (kind, a, c, want) = self.last_visual.ok_or_else(String::new)?;
                        self.exit_visual();
                        let b = self.buf();
                        let (a, c) = (b.clamp(a, false), b.clamp(c, false));
                        self.vstart = a;
                        self.set_cursor(c);
                        self.win_mut().want = want;
                        self.visual = Some(kind);
                        Ok(())
                    }
                    Some(Key::Char('~')) => self.visual_op(Op::Tilde, false, n, reg),
                    Some(Key::Char('u')) => self.visual_op(Op::Lower, false, n, reg),
                    Some(Key::Char('U')) => self.visual_op(Op::Upper, false, n, reg),
                    Some(Key::Char('?')) => self.visual_op(Op::Rot13, false, n, reg),
                    Some(Key::Char('q')) => self.visual_op(Op::Format, false, n, reg),
                    Some(Key::Char('J')) => {
                        let r = self.visual_range();
                        self.vis_dot();
                        self.exit_visual();
                        self.join_lines(r.s.line, (r.e.line - r.s.line).max(1), false);
                        self.dot_ok = true;
                        Ok(())
                    }
                    _ => cancel(),
                }
            }
        }
    }

    /// `p` in visual mode: replace the selection with a register.
    fn visual_put(&mut self, reg: Option<char>) -> R {
        let content = self
            .get_reg(reg)
            .ok_or_else(|| format!("E353: Nothing in register {}", reg.unwrap_or('"')))?;
        let r = self.visual_range();
        self.vis_dot();
        self.exit_visual();
        let deleted = self.extract(&r);
        let whole = r.kind == RK::Line && r.s.line == 0 && r.e.line == self.buf().last();
        self.delete_range(&r);
        match r.kind {
            RK::Line => {
                let b = self.buf_mut();
                b.insert_lines(r.s.line, &content.text);
                if whole {
                    let last = b.last();
                    b.delete_lines(last, last);
                }
                let p = self.buf().fnb_pos(r.s.line);
                self.set_cursor(p);
            }
            _ => {
                let text = if content.linewise {
                    format!("\n{}", content.text)
                } else {
                    content.text.clone()
                };
                let b = self.buf_mut();
                let at = b.clamp(r.s, true);
                let end = b.insert(at, &text);
                let p = if text.contains('\n') {
                    at
                } else {
                    Pos::new(end.line, b.prev_col(end.line, end.col))
                };
                let p = self.buf().clamp(p, false);
                self.set_cursor(p);
            }
        }
        self.set_reg(
            None,
            deleted,
            r.kind == RK::Line,
            matches!(r.kind, RK::Block { .. }),
            true,
        );
        self.dot_ok = true;
        Ok(())
    }
}
