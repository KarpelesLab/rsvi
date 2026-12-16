//! Text buffer: lines, edit primitives, undo history and file I/O.

use crate::syntax;
use intl::unicode::graphemes;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A position in a buffer. `col` is a byte offset into the line, always on
/// a character boundary.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

/// One reversible edit: at `pos`, `removed` was replaced by `inserted`.
struct Change {
    pos: Pos,
    removed: String,
    inserted: String,
}

pub struct Buffer {
    pub id: usize,
    /// Never empty: an empty buffer holds one empty line.
    pub lines: Vec<String>,
    pub path: Option<PathBuf>,
    /// Scratch buffers (help) have a fixed name and are never "modified".
    pub scratch: Option<String>,
    pub readonly: bool,
    pub crlf: bool,
    pub eol: bool,
    pub latin1: bool,
    pub mtime: Option<SystemTime>,
    pub marks: HashMap<char, Pos>,
    /// Line numbers kept up to date across edits, used by `:global`.
    pub tracked: Vec<Option<usize>>,
    /// Where the cursor was when the buffer was last shown.
    pub last_cursor: Pos,
    pub lang: Option<&'static syntax::Lang>,
    /// `hl_cache[i]` is the lexer state at the start of line `i`.
    pub hl_cache: Vec<syntax::State>,
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    cur: Vec<Change>,
    saved_at: Option<usize>,
}

/// The grapheme clusters of a line with their byte offsets: what the
/// user sees as one character (a letter with its accents, a flag, an emoji
/// sequence) is one cursor position.
pub struct Clusters<'a> {
    s: &'a str,
    i: usize,
}

pub fn clusters(s: &str) -> Clusters<'_> {
    Clusters { s, i: 0 }
}

impl<'a> Iterator for Clusters<'a> {
    type Item = (usize, &'a str);

    fn next(&mut self) -> Option<(usize, &'a str)> {
        let b = self.s.as_bytes();
        let i = self.i;
        if i >= b.len() {
            return None;
        }
        // Two ASCII bytes in a row always break; skip the segmenter.
        let n = if b[i] < 0x80 && b.get(i + 1).is_none_or(|&c| c < 0x80) {
            1
        } else {
            graphemes(&self.s[i..]).next().map_or(b.len() - i, str::len)
        };
        self.i = i + n;
        Some((i, &self.s[i..i + n]))
    }
}

/// Byte offset at which the cluster holding byte `col` starts.
pub fn cluster_start(line: &str, col: usize) -> usize {
    let b = line.as_bytes();
    if col >= b.len() {
        return b.len();
    }
    let ascii_break = |i: usize| i == 0 || (b[i] < 0x80 && b[i - 1] < 0x80);
    if b[col] < 0x80 && ascii_break(col) {
        return col;
    }
    // Segment from the nearest place that is certainly a boundary.
    let mut i = col;
    while !ascii_break(i) {
        i -= 1;
    }
    let mut start = i;
    for (o, g) in clusters(&line[i..]) {
        start = i + o;
        if start + g.len() > col {
            break;
        }
    }
    start
}

/// Display width of `c` at display column `vcol`.
pub fn char_width(c: char, vcol: usize, ts: usize) -> usize {
    if c == '\t' {
        ts - vcol % ts
    } else if (c as u32) < 0x20 || c == '\x7f' {
        2
    } else {
        crate::term::char_cells(c)
    }
}

/// Display width of the cluster `g` at display column `vcol`.
pub fn cluster_width(g: &str, vcol: usize, ts: usize) -> usize {
    let mut it = g.chars();
    let Some(c) = it.next() else { return 0 };
    if c.is_ascii() && it.as_str().is_empty() {
        return char_width(c, vcol, ts);
    }
    let base = char_width(c, vcol, ts);
    let mut w = base;
    let mut emoji = false;
    for x in it {
        emoji |= x == '\u{fe0f}';
        w += crate::term::char_cells(x);
    }
    if base == 2 {
        // Emoji sequences and Hangul syllables draw as one wide glyph.
        2
    } else if emoji {
        w.max(2)
    } else {
        // A mark with nothing to sit on still takes a cell.
        w.max(1)
    }
}

/// Display column at which the character at byte `col` starts.
pub fn vcol_of(line: &str, col: usize, ts: usize) -> usize {
    let mut v = 0;
    for (i, g) in clusters(line) {
        if i >= col {
            break;
        }
        v += cluster_width(g, v, ts);
    }
    v
}

pub fn str_width(line: &str, ts: usize) -> usize {
    vcol_of(line, line.len(), ts)
}

/// Byte offset of the character covering display column `vcol`, or the
/// line length when the line is shorter.
pub fn col_at_vcol(line: &str, vcol: usize, ts: usize) -> usize {
    let mut v = 0;
    for (i, g) in clusters(line) {
        let w = cluster_width(g, v, ts);
        if vcol < v + w {
            return i;
        }
        v += w;
    }
    line.len()
}

/// Byte range of the characters of `line` that fall in display columns
/// `l..r` (to the end of the line when `eol`).
pub fn block_cols(line: &str, l: usize, r: usize, eol: bool, ts: usize) -> (usize, usize) {
    let mut v = 0;
    let (mut a, mut z) = (line.len(), line.len());
    let mut found = false;
    for (i, g) in clusters(line) {
        let w = cluster_width(g, v, ts);
        if !found && v + w > l {
            a = i;
            found = true;
        }
        if v >= r {
            z = i;
            break;
        }
        v += w;
    }
    if eol {
        z = line.len();
    }
    (a, z.max(a))
}

impl Buffer {
    pub fn new(id: usize) -> Buffer {
        Buffer {
            id,
            lines: vec![String::new()],
            path: None,
            scratch: None,
            readonly: false,
            crlf: false,
            eol: true,
            latin1: false,
            mtime: None,
            marks: HashMap::new(),
            tracked: Vec::new(),
            last_cursor: Pos::default(),
            lang: None,
            hl_cache: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            cur: Vec::new(),
            saved_at: Some(0),
        }
    }

    pub fn name(&self) -> String {
        if let Some(s) = &self.scratch {
            return s.clone();
        }
        match &self.path {
            Some(p) => p.display().to_string(),
            None => "[No Name]".into(),
        }
    }

    pub fn modified(&self) -> bool {
        self.scratch.is_none() && (!self.cur.is_empty() || self.saved_at != Some(self.undo.len()))
    }

    pub fn mark_saved(&mut self) {
        self.commit();
        self.saved_at = Some(self.undo.len());
    }

    pub fn len(&self, line: usize) -> usize {
        self.lines[line].len()
    }

    pub fn last(&self) -> usize {
        self.lines.len() - 1
    }

    /// Byte offset of the character after the one at `col`.
    pub fn next_col(&self, line: usize, col: usize) -> usize {
        let l = &self.lines[line];
        match l.get(col..) {
            Some(rest) => col + clusters(rest).next().map_or(0, |(_, g)| g.len()),
            None => l.len(),
        }
    }

    /// Byte offset of the character before the one at `col`.
    pub fn prev_col(&self, line: usize, col: usize) -> usize {
        let l = &self.lines[line];
        match col.min(l.len()) {
            0 => 0,
            c => cluster_start(l, c - 1),
        }
    }

    /// The whole character (grapheme cluster) at `p`; empty at the end of
    /// a line.
    pub fn cluster_at(&self, p: Pos) -> &str {
        self.lines
            .get(p.line)
            .and_then(|l| l.get(p.col..))
            .and_then(|rest| clusters(rest).next())
            .map_or("", |(_, g)| g)
    }

    /// Display width of the character at `p` (1 at the end of a line).
    pub fn width_at(&self, p: Pos, vcol: usize, ts: usize) -> usize {
        match self.cluster_at(p) {
            "" => 1,
            g => cluster_width(g, vcol, ts),
        }
    }

    pub fn char_at(&self, p: Pos) -> Option<char> {
        self.lines.get(p.line)?.get(p.col..)?.chars().next()
    }

    /// Brings `p` inside the buffer. With `eol_ok` the column may sit just
    /// past the last character (insert mode); otherwise it is on a character.
    pub fn clamp(&self, mut p: Pos, eol_ok: bool) -> Pos {
        p.line = p.line.min(self.last());
        let l = &self.lines[p.line];
        if p.col >= l.len() {
            p.col = l.len();
            if !eol_ok && p.col > 0 {
                p.col = self.prev_col(p.line, p.col);
            }
        } else {
            p.col = cluster_start(l, p.col);
        }
        p
    }

    pub fn indent(&self, line: usize) -> &str {
        let l = &self.lines[line];
        &l[..self.first_nonblank(line)]
    }

    pub fn first_nonblank(&self, line: usize) -> usize {
        let l = &self.lines[line];
        l.find(|c| c != ' ' && c != '\t').unwrap_or(l.len())
    }

    /// Like `first_nonblank` but stays on a character for blank lines.
    pub fn fnb_pos(&self, line: usize) -> Pos {
        let line = line.min(self.last());
        self.clamp(Pos::new(line, self.first_nonblank(line)), false)
    }

    pub fn text_range(&self, s: Pos, e: Pos) -> String {
        if s >= e {
            return String::new();
        }
        if s.line == e.line {
            return self.lines[s.line][s.col..e.col].to_string();
        }
        let mut out = String::from(&self.lines[s.line][s.col..]);
        out.push('\n');
        for l in s.line + 1..e.line {
            out.push_str(&self.lines[l]);
            out.push('\n');
        }
        out.push_str(&self.lines[e.line][..e.col]);
        out
    }

    /// Where text inserted at `pos` ends.
    pub fn end_of(pos: Pos, text: &str) -> Pos {
        match text.rfind('\n') {
            None => Pos::new(pos.line, pos.col + text.len()),
            Some(i) => Pos::new(pos.line + text.matches('\n').count(), text.len() - i - 1),
        }
    }

    // ---- raw primitives (no undo, no mark adjustment) -------------------

    fn raw_insert(&mut self, pos: Pos, text: &str) -> Pos {
        self.hl_cache.truncate(pos.line + 1);
        if !text.contains('\n') {
            self.lines[pos.line].insert_str(pos.col, text);
            return Pos::new(pos.line, pos.col + text.len());
        }
        let tail = self.lines[pos.line].split_off(pos.col);
        let mut parts = text.split('\n');
        self.lines[pos.line].push_str(parts.next().unwrap_or(""));
        let mut new: Vec<String> = parts.map(String::from).collect();
        let n = new.len();
        let last_len = new[n - 1].len();
        new[n - 1].push_str(&tail);
        self.lines.splice(pos.line + 1..pos.line + 1, new);
        Pos::new(pos.line + n, last_len)
    }

    fn raw_delete(&mut self, s: Pos, e: Pos) -> String {
        self.hl_cache.truncate(s.line + 1);
        if s.line == e.line {
            return self.lines[s.line].drain(s.col..e.col).collect();
        }
        let out = self.text_range(s, e);
        let tail = self.lines[e.line][e.col..].to_string();
        self.lines[s.line].truncate(s.col);
        self.lines[s.line].push_str(&tail);
        self.lines.drain(s.line + 1..=e.line);
        out
    }

    // ---- mark bookkeeping ----------------------------------------------

    /// Lines `first..=last` are going away; marks on them move to `to`.
    fn drop_lines(&mut self, first: usize, last: usize, to: usize) {
        let n = last - first + 1;
        for p in self.marks.values_mut() {
            if p.line > last {
                p.line -= n;
            } else if p.line >= first {
                p.line = to;
            }
        }
        for t in self.tracked.iter_mut() {
            if let Some(l) = *t {
                if l > last {
                    *t = Some(l - n);
                } else if l >= first {
                    *t = None;
                }
            }
        }
    }

    fn shift_marks(&mut self, from: usize, n: usize) {
        for p in self.marks.values_mut() {
            if p.line >= from {
                p.line += n;
            }
        }
        for l in self.tracked.iter_mut().flatten() {
            if *l >= from {
                *l += n;
            }
        }
    }

    // ---- recorded edits ------------------------------------------------

    /// Inserts `text` (which may contain newlines) and returns its end.
    pub fn insert(&mut self, pos: Pos, text: &str) -> Pos {
        if text.is_empty() {
            return pos;
        }
        let n = text.matches('\n').count();
        if n > 0 {
            let from = if pos.col == 0 && text.ends_with('\n') {
                pos.line
            } else {
                pos.line + 1
            };
            self.shift_marks(from, n);
        }
        let end = self.raw_insert(pos, text);
        self.marks.insert('.', pos);
        if let Some(last) = self.cur.last_mut()
            && Self::end_of(last.pos, &last.inserted) == pos
        {
            last.inserted.push_str(text);
            return end;
        }
        self.cur.push(Change {
            pos,
            removed: String::new(),
            inserted: text.to_string(),
        });
        end
    }

    /// Deletes `s..e` (end exclusive) and returns the removed text.
    pub fn delete(&mut self, s: Pos, e: Pos) -> String {
        if s >= e {
            return String::new();
        }
        if e.line > s.line {
            if s.col == 0 && e.col == 0 {
                self.drop_lines(s.line, e.line - 1, s.line);
            } else {
                self.drop_lines(s.line + 1, e.line, s.line);
            }
        }
        self.delete_rec(s, e)
    }

    fn delete_rec(&mut self, s: Pos, e: Pos) -> String {
        let t = self.raw_delete(s, e);
        self.marks.insert('.', s);
        self.cur.push(Change {
            pos: s,
            removed: t.clone(),
            inserted: String::new(),
        });
        t
    }

    /// Deletes whole lines; returns them, newline terminated.
    pub fn delete_lines(&mut self, first: usize, last: usize) -> String {
        let last = last.min(self.last());
        let mut text = self.lines[first..=last].join("\n");
        text.push('\n');
        if last < self.last() {
            self.delete(Pos::new(first, 0), Pos::new(last + 1, 0));
        } else if first > 0 {
            self.drop_lines(first, last, first - 1);
            let s = Pos::new(first - 1, self.len(first - 1));
            let e = Pos::new(last, self.len(last));
            self.delete_rec(s, e);
        } else {
            let e = Pos::new(last, self.len(last));
            self.delete(Pos::new(0, 0), e);
        }
        text
    }

    /// Inserts whole lines before line `at` (or after the last line).
    pub fn insert_lines(&mut self, at: usize, text: &str) {
        let t = text.strip_suffix('\n').unwrap_or(text);
        if at > self.last() {
            let l = self.last();
            let p = Pos::new(l, self.len(l));
            self.insert(p, &format!("\n{t}"));
        } else {
            self.insert(Pos::new(at, 0), &format!("{t}\n"));
        }
    }

    /// Replaces the content of one line; `new` may contain newlines.
    pub fn replace_line(&mut self, line: usize, new: &str) {
        let len = self.len(line);
        self.delete(Pos::new(line, 0), Pos::new(line, len));
        self.insert(Pos::new(line, 0), new);
    }

    /// Replaces lines `a..=b` with `new`.
    pub fn replace_lines(&mut self, a: usize, b: usize, new: &[String]) {
        let e = Pos::new(b, self.len(b));
        self.delete(Pos::new(a, 0), e);
        self.insert(Pos::new(a, 0), &new.join("\n"));
    }

    /// Closes the current undo step.
    pub fn commit(&mut self) {
        if self.cur.is_empty() {
            return;
        }
        if let Some(s) = self.saved_at
            && s > self.undo.len()
        {
            self.saved_at = None;
        }
        self.undo.push(std::mem::take(&mut self.cur));
        self.redo.clear();
    }

    /// Undoes one step; returns where the cursor should go.
    pub fn undo(&mut self) -> Option<Pos> {
        self.commit();
        let g = self.undo.pop()?;
        for c in g.iter().rev() {
            let end = Self::end_of(c.pos, &c.inserted);
            self.raw_delete(c.pos, end);
            self.raw_insert(c.pos, &c.removed);
        }
        let p = g.iter().map(|c| c.pos).min();
        self.redo.push(g);
        p
    }

    pub fn redo(&mut self) -> Option<Pos> {
        self.commit();
        let g = self.redo.pop()?;
        for c in g.iter() {
            let end = Self::end_of(c.pos, &c.removed);
            self.raw_delete(c.pos, end);
            self.raw_insert(c.pos, &c.inserted);
        }
        let p = g.iter().map(|c| c.pos).min();
        self.undo.push(g);
        p
    }

    // ---- files ---------------------------------------------------------

    /// Replaces the whole content and resets the history.
    pub fn set_bytes(&mut self, bytes: &[u8]) {
        let text = match std::str::from_utf8(bytes) {
            Ok(s) => {
                self.latin1 = false;
                s.to_string()
            }
            Err(_) => {
                self.latin1 = true;
                bytes.iter().map(|&b| b as char).collect()
            }
        };
        self.eol = text.ends_with('\n') || text.is_empty();
        let body = text.strip_suffix('\n').unwrap_or(&text);
        let mut lines: Vec<String> = body.split('\n').map(String::from).collect();
        self.crlf = !body.is_empty() && lines.iter().all(|l| l.ends_with('\r'));
        if self.crlf {
            for l in &mut lines {
                l.pop();
            }
        }
        self.lines = lines;
        self.undo.clear();
        self.redo.clear();
        self.cur.clear();
        self.saved_at = Some(0);
        self.hl_cache.clear();
        self.marks.clear();
    }

    /// Loads `path`. Returns false when the file does not exist yet.
    pub fn load(&mut self, path: &Path) -> io::Result<bool> {
        match std::fs::read(path) {
            Ok(bytes) => {
                self.set_bytes(&bytes);
                self.mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                self.readonly = std::fs::OpenOptions::new().append(true).open(path).is_err();
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.set_bytes(b"");
                self.mtime = None;
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    pub fn serialize(&self, a: usize, b: usize) -> Vec<u8> {
        let nl = if self.crlf { "\r\n" } else { "\n" };
        let mut text = self.lines[a..=b].join(nl);
        if self.eol || b < self.last() {
            text.push_str(nl);
        }
        if self.latin1 && text.chars().all(|c| (c as u32) < 256) {
            text.chars().map(|c| c as u8).collect()
        } else {
            text.into_bytes()
        }
    }

    /// Writes the buffer (or a line range) and returns (lines, bytes).
    pub fn write(
        &mut self,
        path: &Path,
        range: Option<(usize, usize)>,
    ) -> io::Result<(usize, usize)> {
        let (a, b) = range.unwrap_or((0, self.last()));
        let bytes = self.serialize(a, b);
        std::fs::write(path, &bytes)?;
        if range.is_none() && self.path.as_deref() == Some(path) {
            self.mark_saved();
            self.mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
            self.readonly = false;
        }
        Ok((b - a + 1, bytes.len()))
    }

    /// True when the file changed on disk since it was read or written.
    pub fn changed_on_disk(&self) -> bool {
        match (&self.path, self.mtime) {
            (Some(p), Some(t)) => std::fs::metadata(p)
                .and_then(|m| m.modified())
                .is_ok_and(|m| m != t),
            _ => false,
        }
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

    #[test]
    fn insert_delete_undo() {
        let mut b = buf("hello\nworld\n");
        let e = b.insert(Pos::new(0, 5), " there\nnew");
        assert_eq!(e, Pos::new(1, 3));
        assert_eq!(b.lines, ["hello there", "new", "world"]);
        b.commit();
        let d = b.delete(Pos::new(0, 5), Pos::new(2, 2));
        assert_eq!(d, " there\nnew\nwo");
        assert_eq!(b.lines, ["hellorld"]);
        b.commit();
        b.undo();
        assert_eq!(b.lines, ["hello there", "new", "world"]);
        b.undo();
        assert_eq!(b.lines, ["hello", "world"]);
        assert!(!b.modified());
        b.redo();
        b.redo();
        assert_eq!(b.lines, ["hellorld"]);
        assert!(b.modified());
    }

    #[test]
    fn line_ops() {
        let mut b = buf("a\nb\nc\n");
        assert_eq!(b.delete_lines(1, 2), "b\nc\n");
        assert_eq!(b.lines, ["a"]);
        b.insert_lines(1, "x\ny\n");
        assert_eq!(b.lines, ["a", "x", "y"]);
        b.insert_lines(0, "top");
        assert_eq!(b.lines, ["top", "a", "x", "y"]);
        assert_eq!(b.delete_lines(0, 9), "top\na\nx\ny\n");
        assert_eq!(b.lines, [""]);
    }

    #[test]
    fn tracked_lines_follow_edits() {
        let mut b = buf("a\nb\nc\nd\n");
        b.tracked = vec![Some(1), Some(3)];
        b.delete_lines(1, 1);
        assert_eq!(b.tracked, [None, Some(2)]);
        b.insert_lines(0, "z");
        assert_eq!(b.tracked, [None, Some(3)]);
    }

    #[test]
    fn widths() {
        assert_eq!(vcol_of("\tab", 1, 8), 8);
        assert_eq!(col_at_vcol("\tab", 3, 8), 0);
        assert_eq!(col_at_vcol("\tab", 9, 8), 2);
        assert_eq!(col_at_vcol("ab", 9, 8), 2);
        assert_eq!(block_cols("abcdef", 1, 3, false, 8), (1, 3));
        assert_eq!(block_cols("ab", 4, 6, false, 8), (2, 2));
        assert_eq!(block_cols("abcdef", 2, 3, true, 8), (2, 6));
    }

    #[test]
    fn crlf_and_eol() {
        let mut b = buf("a\r\nb\r\n");
        assert!(b.crlf);
        assert_eq!(b.lines, ["a", "b"]);
        assert_eq!(b.serialize(0, 1), b"a\r\nb\r\n");
        b = buf("x\ny");
        assert!(!b.eol);
        assert_eq!(b.serialize(0, 1), b"x\ny");
    }
}
