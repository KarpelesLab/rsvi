//! Cursor motions and text objects, as pure functions over a buffer.
//!
//! Each line is treated as its characters followed by a virtual newline at
//! `col == len`, which lets word motions cross lines uniformly.

use crate::buffer::{Buffer, Pos, clusters};

pub use crate::uni::is_word;
use crate::uni::word_class as cls;

impl Buffer {
    fn ch(&self, p: Pos) -> char {
        self.lines[p.line][p.col..].chars().next().unwrap_or('\n')
    }

    fn fwd(&self, p: Pos) -> Option<Pos> {
        if p.col < self.len(p.line) {
            Some(Pos::new(p.line, self.next_col(p.line, p.col)))
        } else if p.line < self.last() {
            Some(Pos::new(p.line + 1, 0))
        } else {
            None
        }
    }

    fn back(&self, p: Pos) -> Option<Pos> {
        if p.col > 0 {
            Some(Pos::new(p.line, self.prev_col(p.line, p.col)))
        } else if p.line > 0 {
            Some(Pos::new(p.line - 1, self.len(p.line - 1)))
        } else {
            None
        }
    }

    /// `w` / `W`
    pub fn word_fwd(&self, start: Pos, big: bool) -> Pos {
        let mut p = start;
        let c0 = cls(self.ch(p), big);
        if c0 != 0 {
            while cls(self.ch(p), big) == c0 {
                match self.fwd(p) {
                    Some(n) => p = n,
                    None => return p,
                }
            }
        }
        loop {
            if cls(self.ch(p), big) != 0 {
                return p;
            }
            if self.lines[p.line].is_empty() && p != start {
                return p;
            }
            match self.fwd(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
    }

    /// `e` / `E`
    pub fn word_end(&self, start: Pos, big: bool) -> Pos {
        let Some(mut p) = self.fwd(start) else {
            return start;
        };
        while cls(self.ch(p), big) == 0 {
            match self.fwd(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = cls(self.ch(p), big);
        while let Some(n) = self.fwd(p) {
            if cls(self.ch(n), big) != c {
                break;
            }
            p = n;
        }
        p
    }

    /// `b` / `B`
    pub fn word_back(&self, start: Pos, big: bool) -> Pos {
        let Some(mut p) = self.back(start) else {
            return start;
        };
        while cls(self.ch(p), big) == 0 {
            if self.lines[p.line].is_empty() {
                return p;
            }
            match self.back(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        let c = cls(self.ch(p), big);
        while let Some(n) = self.back(p) {
            if cls(self.ch(n), big) != c {
                break;
            }
            p = n;
        }
        p
    }

    /// `ge` / `gE`
    pub fn word_end_back(&self, start: Pos, big: bool) -> Pos {
        let mut p = start;
        let c0 = cls(self.ch(p), big);
        if c0 != 0 {
            while cls(self.ch(p), big) == c0 {
                match self.back(p) {
                    Some(n) => p = n,
                    None => return Pos::new(0, 0),
                }
            }
        }
        while cls(self.ch(p), big) == 0 {
            if self.lines[p.line].is_empty() && p != start {
                return p;
            }
            match self.back(p) {
                Some(n) => p = n,
                None => return p,
            }
        }
        p
    }

    /// `}`
    pub fn para_fwd(&self, line: usize) -> Pos {
        let n = self.lines.len();
        let mut l = line;
        while l < n && self.lines[l].is_empty() {
            l += 1;
        }
        while l < n && !self.lines[l].is_empty() {
            l += 1;
        }
        if l >= n {
            Pos::new(n - 1, self.len(n - 1))
        } else {
            Pos::new(l, 0)
        }
    }

    /// `{`
    pub fn para_back(&self, line: usize) -> Pos {
        let mut l = line as isize;
        while l >= 0 && self.lines[l as usize].is_empty() {
            l -= 1;
        }
        while l >= 0 && !self.lines[l as usize].is_empty() {
            l -= 1;
        }
        Pos::new(l.max(0) as usize, 0)
    }

    /// Scans from `start` (which holds `c`) for the matching `other`.
    pub fn find_match(&self, start: Pos, c: char, other: char, fwd: bool) -> Option<Pos> {
        let mut depth = 1usize;
        let mut p = start;
        loop {
            p = if fwd { self.fwd(p)? } else { self.back(p)? };
            if p.col >= self.len(p.line) {
                continue;
            }
            let ch = self.ch(p);
            if ch == c {
                depth += 1;
            } else if ch == other {
                depth -= 1;
                if depth == 0 {
                    return Some(p);
                }
            }
        }
    }

    /// `%`: the bracket matching the first one at or after the cursor.
    pub fn match_pair(&self, p: Pos) -> Option<Pos> {
        const PAIRS: &str = "()[]{}";
        let line = &self.lines[p.line];
        let (off, c) = line
            .get(p.col..)?
            .char_indices()
            .find(|(_, c)| PAIRS.contains(*c))?;
        let start = Pos::new(p.line, p.col + off);
        let idx = PAIRS.find(c)?;
        let other = PAIRS.as_bytes()[idx ^ 1] as char;
        self.find_match(start, c, other, idx % 2 == 0)
    }

    /// `f` `F` `t` `T`: column of the `n`th `c` on the line. `repeat` is
    /// set for `;` and `,`, where `t`/`T` must skip an adjacent match.
    pub fn find_char(
        &self,
        p: Pos,
        c: char,
        fwd: bool,
        till: bool,
        n: usize,
        repeat: bool,
    ) -> Option<usize> {
        let line = &self.lines[p.line];
        let hits: Vec<usize> = if fwd {
            line.char_indices()
                .filter(|&(i, ch)| i > p.col && ch == c)
                .map(|(i, _)| i)
                .filter(|&i| !(till && repeat && self.prev_col(p.line, i) == p.col))
                .collect()
        } else {
            line.char_indices()
                .rev()
                .filter(|&(i, ch)| i < p.col && ch == c)
                .map(|(i, _)| i)
                .filter(|&i| !(till && repeat && self.next_col(p.line, i) == p.col))
                .collect()
        };
        let i = *hits.get(n.checked_sub(1)?)?;
        Some(match (till, fwd) {
            (false, _) => i,
            (true, true) => self.prev_col(p.line, i),
            (true, false) => self.next_col(p.line, i),
        })
    }

    /// The keyword at or after the cursor, as (start col, text).
    pub fn word_at(&self, p: Pos) -> Option<(usize, &str)> {
        let line = &self.lines[p.line];
        let mut s = p.col.min(line.len());
        if !line[s..].chars().next().is_some_and(is_word) {
            s += line[s..].find(is_word)?;
        } else {
            while let Some((i, c)) = line[..s].char_indices().next_back() {
                if !is_word(c) {
                    break;
                }
                s = i;
            }
        }
        let e = line[s..]
            .find(|c| !is_word(c))
            .map_or(line.len(), |i| s + i);
        Some((s, &line[s..e]))
    }

    // ---- text objects (ranges are end-exclusive) ------------------------

    /// `iw` `aw` `iW` `aW`
    pub fn obj_word(&self, p: Pos, big: bool, around: bool, count: usize) -> (Pos, Pos) {
        let line = &self.lines[p.line];
        // One entry per character as the user sees it, classed by its base.
        let chars: Vec<(usize, char)> = clusters(line)
            .map(|(i, g)| (i, g.chars().next().unwrap_or(' ')))
            .collect();
        if chars.is_empty() {
            return (p, p);
        }
        let n = chars.len();
        let i = chars.iter().position(|&(b, _)| b >= p.col).unwrap_or(n - 1);
        let class = |i: usize| cls(chars[i].1, big);
        let mut s = i;
        while s > 0 && class(s - 1) == class(i) {
            s -= 1;
        }
        let mut e = i;
        for k in 0..count.max(1) {
            if k > 0 {
                if e + 1 >= n {
                    break;
                }
                e += 1;
            }
            let c = class(e);
            while e + 1 < n && class(e + 1) == c {
                e += 1;
            }
            if around {
                if c == 0 {
                    if e + 1 < n {
                        e += 1;
                        let c2 = class(e);
                        while e + 1 < n && class(e + 1) == c2 {
                            e += 1;
                        }
                    }
                } else if e + 1 < n && class(e + 1) == 0 {
                    while e + 1 < n && class(e + 1) == 0 {
                        e += 1;
                    }
                } else if k == 0 {
                    while s > 0 && class(s - 1) == 0 {
                        s -= 1;
                    }
                }
            }
        }
        let end = chars.get(e + 1).map_or(line.len(), |c| c.0);
        (Pos::new(p.line, chars[s].0), Pos::new(p.line, end))
    }

    /// `i"` `a"` and friends, on the cursor line.
    pub fn obj_quote(&self, p: Pos, q: char, around: bool) -> Option<(Pos, Pos)> {
        let line = &self.lines[p.line];
        let mut qs = Vec::new();
        let mut esc = false;
        for (i, c) in line.char_indices() {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == q {
                qs.push(i);
            }
        }
        for pair in qs.chunks(2) {
            if pair.len() < 2 || p.col > pair[1] {
                continue;
            }
            let (a, b) = (pair[0], pair[1]);
            if !around {
                return Some((Pos::new(p.line, a + 1), Pos::new(p.line, b)));
            }
            let (mut s, mut e) = (a, b + 1);
            let trailing = line[e..].len() - line[e..].trim_start_matches([' ', '\t']).len();
            if trailing > 0 {
                e += trailing;
            } else {
                s = line[..s].trim_end_matches([' ', '\t']).len();
            }
            return Some((Pos::new(p.line, s), Pos::new(p.line, e)));
        }
        None
    }

    /// `i(` `a{` etc. The bool is true when the inner part is whole lines.
    pub fn obj_pair(
        &self,
        p: Pos,
        open: char,
        close: char,
        around: bool,
    ) -> Option<(Pos, Pos, bool)> {
        let here = self.char_at(p);
        let s = if here == Some(open) {
            p
        } else {
            self.find_match(p, close, open, false)?
        };
        let e = self.find_match(s, open, close, true)?;
        if around {
            return Some((s, Pos::new(e.line, e.col + close.len_utf8()), false));
        }
        let is = Pos::new(s.line, s.col + open.len_utf8());
        if s.line < e.line
            && is.col >= self.len(s.line)
            && self.lines[e.line][..e.col].trim().is_empty()
        {
            if e.line - s.line < 2 {
                return Some((is, is, false));
            }
            return Some((Pos::new(s.line + 1, 0), Pos::new(e.line - 1, 0), true));
        }
        Some((is, e, false))
    }

    /// The paragraph around `line` as one string (line breaks become
    /// spaces, so offsets map back to positions) and its first line.
    fn para_text(&self, line: usize) -> (String, usize) {
        let blank = |l: usize| self.lines[l].trim().is_empty();
        let (mut s, mut e) = (line, line);
        while s > 0 && !blank(s - 1) {
            s -= 1;
        }
        while e < self.last() && !blank(e + 1) {
            e += 1;
        }
        (self.lines[s..=e].join(" "), s)
    }

    fn para_pos(&self, first: usize, mut off: usize) -> Pos {
        let mut l = first;
        while off > self.len(l) && l < self.last() {
            off -= self.len(l) + 1;
            l += 1;
        }
        Pos::new(l, off.min(self.len(l)))
    }

    fn para_off(&self, first: usize, p: Pos) -> usize {
        (first..p.line).map(|l| self.len(l) + 1).sum::<usize>() + p.col
    }

    /// `)`: the start of the next sentence. A blank line ends a sentence
    /// and is a stop of its own.
    pub fn sentence_fwd(&self, p: Pos) -> Option<Pos> {
        let blank = |l: usize| self.lines[l].trim().is_empty();
        if blank(p.line) {
            let l = (p.line..=self.last()).find(|&l| !blank(l))?;
            return Some(Pos::new(l, self.first_nonblank(l)));
        }
        let (text, first) = self.para_text(p.line);
        let at = self.para_off(first, p);
        if let Some(&(s, _)) = crate::uni::sentences(&text).iter().find(|r| r.0 > at) {
            return Some(self.para_pos(first, s));
        }
        let end = self.para_pos(first, text.len());
        if end.line < self.last() {
            Some(Pos::new(end.line + 1, 0))
        } else if p < end {
            Some(end)
        } else {
            None
        }
    }

    /// `(`: the start of this sentence, or of the one before.
    pub fn sentence_back(&self, p: Pos) -> Option<Pos> {
        let blank = |l: usize| self.lines[l].trim().is_empty();
        let (line, at) = if blank(p.line) {
            let l = (0..p.line).rev().find(|&l| !blank(l))?;
            (l, usize::MAX)
        } else {
            (p.line, 0)
        };
        let (text, first) = self.para_text(line);
        let at = if at == 0 { self.para_off(first, p) } else { at };
        match crate::uni::sentences(&text).iter().rev().find(|r| r.0 < at) {
            Some(&(s, _)) => Some(self.para_pos(first, s)),
            None if first > 0 => Some(Pos::new(first - 1, 0)),
            None => None,
        }
    }

    /// `is` `as`: `count` sentences from the one under the cursor. `as`
    /// takes the white space after them, or before when there is none.
    pub fn obj_sentence(&self, p: Pos, around: bool, count: usize) -> Option<(Pos, Pos)> {
        if self.lines[p.line].trim().is_empty() {
            return None;
        }
        let (text, first) = self.para_text(p.line);
        let at = self.para_off(first, p);
        let all = crate::uni::sentences(&text);
        let i = all.iter().rposition(|r| r.0 <= at).unwrap_or(0);
        let j = (i + count.max(1) - 1).min(all.len().checked_sub(1)?);
        let (mut s, mut e) = (all[i].0, all[j].1);
        let body = text[..e].trim_end().len();
        if !around {
            e = body;
        } else if e == body {
            s = text[..s].trim_end().len();
        }
        Some((self.para_pos(first, s), self.para_pos(first, e)))
    }

    /// `ip` `ap`: first and last line.
    pub fn obj_para(&self, line: usize, around: bool, count: usize) -> (usize, usize) {
        let blank = |l: usize| self.lines[l].trim().is_empty();
        let last = self.last();
        let b0 = blank(line);
        let mut s = line;
        while s > 0 && blank(s - 1) == b0 {
            s -= 1;
        }
        let mut e = line;
        for k in 0..count.max(1) {
            if k > 0 {
                if e >= last {
                    break;
                }
                e += 1;
            }
            let b = blank(e);
            while e < last && blank(e + 1) == b {
                e += 1;
            }
            if around {
                if e < last {
                    e += 1;
                    let b2 = blank(e);
                    while e < last && blank(e + 1) == b2 {
                        e += 1;
                    }
                } else if !b {
                    while s > 0 && blank(s - 1) {
                        s -= 1;
                    }
                }
            }
        }
        (s, e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(s: &str) -> Buffer {
        let mut b = Buffer::new(1);
        b.set_bytes(s.as_bytes());
        b
    }
    fn p(l: usize, c: usize) -> Pos {
        Pos::new(l, c)
    }

    #[test]
    fn words() {
        let b = buf("foo bar.baz\n\n  qux\n");
        assert_eq!(b.word_fwd(p(0, 0), false), p(0, 4));
        assert_eq!(b.word_fwd(p(0, 4), false), p(0, 7));
        assert_eq!(b.word_fwd(p(0, 4), true), p(1, 0));
        assert_eq!(b.word_fwd(p(0, 8), false), p(1, 0));
        assert_eq!(b.word_fwd(p(1, 0), false), p(2, 2));
        assert_eq!(b.word_fwd(p(2, 2), false), p(2, 5));
        assert_eq!(b.word_end(p(0, 0), false), p(0, 2));
        assert_eq!(b.word_end(p(0, 2), false), p(0, 6));
        assert_eq!(b.word_end(p(0, 10), false), p(2, 4));
        assert_eq!(b.word_back(p(2, 2), false), p(1, 0));
        assert_eq!(b.word_back(p(1, 0), false), p(0, 8));
        assert_eq!(b.word_back(p(0, 8), false), p(0, 7));
        assert_eq!(b.word_back(p(0, 2), false), p(0, 0));
        assert_eq!(b.word_end_back(p(0, 5), false), p(0, 2));
        assert_eq!(b.word_end_back(p(2, 3), false), p(1, 0));
    }

    #[test]
    fn pairs_and_find() {
        let b = buf("fn a(b: [u8; 2]) {\n    x(1);\n}\n");
        assert_eq!(b.match_pair(p(0, 0)), Some(p(0, 15)));
        assert_eq!(b.match_pair(p(0, 17)), Some(p(2, 0)));
        assert_eq!(b.match_pair(p(2, 0)), Some(p(0, 17)));
        assert_eq!(b.find_char(p(0, 0), 'b', true, false, 1, false), Some(5));
        assert_eq!(b.find_char(p(0, 0), 'b', true, true, 1, false), Some(4));
        assert_eq!(b.find_char(p(0, 9), 'a', false, true, 1, false), Some(4));
        assert_eq!(b.find_char(p(0, 0), 'z', true, false, 1, false), None);
        assert_eq!(
            b.obj_pair(p(1, 5), '{', '}', false),
            Some((p(1, 0), p(1, 0), true))
        );
        assert_eq!(
            b.obj_pair(p(0, 10), '(', ')', false),
            Some((p(0, 5), p(0, 15), false))
        );
        assert_eq!(
            b.obj_pair(p(0, 10), '[', ']', true),
            Some((p(0, 8), p(0, 15), false))
        );
    }

    #[test]
    fn objects() {
        let b = buf("say \"hi there\" now\n\npara two\nmore\n");
        assert_eq!(b.obj_word(p(0, 1), false, false, 1), (p(0, 0), p(0, 3)));
        assert_eq!(b.obj_word(p(0, 1), false, true, 1), (p(0, 0), p(0, 4)));
        assert_eq!(b.obj_word(p(0, 16), false, true, 1), (p(0, 14), p(0, 18)));
        assert_eq!(b.obj_quote(p(0, 7), '"', false), Some((p(0, 5), p(0, 13))));
        assert_eq!(b.obj_quote(p(0, 0), '"', true), Some((p(0, 4), p(0, 15))));
        assert_eq!(b.obj_para(2, false, 1), (2, 3));
        assert_eq!(b.obj_para(0, true, 1), (0, 1));
        assert_eq!(b.word_at(p(0, 3)), Some((5, "hi")));
        assert_eq!(b.word_at(p(0, 6)), Some((5, "hi")));
    }

    #[test]
    fn paragraphs() {
        let b = buf("a\nb\n\nc\n");
        assert_eq!(b.para_fwd(0), p(2, 0));
        assert_eq!(b.para_fwd(2), p(3, 1));
        assert_eq!(b.para_back(3), p(2, 0));
        assert_eq!(b.para_back(2), p(0, 0));
    }
}
