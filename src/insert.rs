//! Insert and Replace mode.

use crate::buffer::{Pos, col_at_vcol, str_width, vcol_of};
use crate::editor::{Editor, MapMode, Mode, R, want_col};
use crate::key::Key;
use crate::motion::is_word;

/// After a blockwise `I`, `A` or `c`: repeat the typed text on these lines.
#[derive(Default, Clone, Copy)]
pub struct BlockIns {
    pub first: usize,
    pub last: usize,
    pub vcol: usize,
    pub append: bool,
    pub eol: bool,
}

#[derive(Default)]
pub struct Ins {
    pub count: usize,
    pub replace: bool,
    /// The line holds only automatic indent, to be removed if nothing is typed.
    pub ai: bool,
    pub block: Option<BlockIns>,
}

struct Comp {
    start: usize,
    base: String,
    cands: Vec<String>,
    idx: usize,
    cur_len: usize,
}

impl Editor {
    fn ins_text(&mut self, s: &str) {
        let cur = self.cursor();
        let end = self.buf_mut().insert(cur, s);
        self.win_mut().cursor = end;
    }

    fn ins_char(&mut self, c: char, replace: bool, replaced: &mut Vec<Option<String>>) {
        let cur = self.cursor();
        // A combining mark joins the character just typed and replaces
        // nothing.
        if replace && (crate::term::char_cells(c) > 0 || cur.col == 0) {
            let b = self.buf_mut();
            match b.cluster_at(cur).to_string() {
                old if old.is_empty() => replaced.push(None),
                old => {
                    b.delete(cur, Pos::new(cur.line, cur.col + old.len()));
                    replaced.push(Some(old));
                }
            }
        }
        let mut tmp = [0u8; 4];
        self.ins_text(c.encode_utf8(&mut tmp));
        let tw = self.opts.textwidth;
        if tw > 0 && !c.is_whitespace() {
            self.auto_wrap(tw);
        }
    }

    /// 'textwidth': break the line at the last blank before the limit.
    fn auto_wrap(&mut self, tw: usize) {
        let ts = self.opts.tabstop;
        let ai = self.opts.autoindent;
        let cur = self.cursor();
        let b = self.buf_mut();
        let line = &b.lines[cur.line];
        if vcol_of(line, cur.col, ts) <= tw {
            return;
        }
        let fnb = b.first_nonblank(cur.line);
        let Some(sp) = line[..cur.col].rfind([' ', '\t']).filter(|&i| i > fnb) else {
            return;
        };
        let start = line[..sp].trim_end_matches([' ', '\t']).len();
        let ind = if ai {
            b.indent(cur.line).to_string()
        } else {
            String::new()
        };
        let tail = cur.col - (sp + 1);
        b.delete(Pos::new(cur.line, start), Pos::new(cur.line, sp + 1));
        b.insert(Pos::new(cur.line, start), &format!("\n{ind}"));
        self.win_mut().cursor = Pos::new(cur.line + 1, ind.len() + tail);
    }

    fn ins_newline(&mut self, ai_pending: &mut bool) {
        let cur = self.cursor();
        let ai = self.opts.autoindent;
        let b = self.buf_mut();
        let ind = if ai {
            let i = b.indent(cur.line);
            i[..i.len().min(cur.col)].to_string()
        } else {
            String::new()
        };
        let line = &b.lines[cur.line];
        if *ai_pending && !line.is_empty() && line.trim().is_empty() {
            // The line only holds indent we added: leave it empty.
            let len = line.len();
            b.delete(Pos::new(cur.line, 0), Pos::new(cur.line, len));
            b.insert(Pos::new(cur.line, 0), &format!("\n{ind}"));
        } else {
            if ai {
                let ws =
                    line[cur.col..].len() - line[cur.col..].trim_start_matches([' ', '\t']).len();
                b.delete(cur, Pos::new(cur.line, cur.col + ws));
            }
            b.insert(cur, &format!("\n{ind}"));
        }
        *ai_pending = !ind.is_empty();
        self.win_mut().cursor = Pos::new(cur.line + 1, ind.len());
    }

    /// Words starting with `base`, nearest first.
    fn collect_words(&self, base: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let cur_buf = self.win().buf;
        let line = self.cursor().line;
        let mut scan = |text: &str| {
            for w in text.split(|c| !is_word(c)) {
                if w.len() > base.len() && w.starts_with(base) && !out.iter().any(|o| o == w) {
                    out.push(w.to_string());
                }
            }
        };
        let b = self.buf();
        let n = b.lines.len();
        for i in 0..n {
            scan(&b.lines[(line + i) % n]);
        }
        for (id, b) in &self.bufs {
            if *id != cur_buf {
                b.lines.iter().for_each(|l| scan(l));
            }
        }
        out.truncate(500);
        out
    }

    pub fn insert_mode(&mut self, ins: Ins) -> R {
        let mode = if ins.replace {
            Mode::Replace
        } else {
            Mode::Insert
        };
        self.mode = mode;
        let start = self.cursor();
        let ts = self.opts.tabstop;
        let mut typed = String::new();
        let mut replaced: Vec<Option<String>> = Vec::new();
        let mut ai = ins.ai;
        let mut comp: Option<Comp> = None;
        loop {
            let k = self.next_key_m(MapMode::Insert);
            self.msg = None;
            if !matches!(k, Key::Ctrl('n') | Key::Ctrl('p')) {
                comp = None;
            }
            let cur = self.cursor();
            match k {
                Key::Esc | Key::Ctrl('c') => break,
                Key::Char(c) => {
                    self.ins_char(c, ins.replace, &mut replaced);
                    typed.push(c);
                    ai = false;
                }
                Key::Tab => {
                    let s = if self.opts.expandtab {
                        let sts = self.opts.sts();
                        let v = vcol_of(&self.buf().lines[cur.line], cur.col, ts);
                        " ".repeat(sts - v % sts)
                    } else {
                        "\t".to_string()
                    };
                    for c in s.chars() {
                        self.ins_char(c, ins.replace, &mut replaced);
                    }
                    typed.push_str(&s);
                    ai = false;
                }
                Key::Enter | Key::Ctrl('j') => {
                    self.ins_newline(&mut ai);
                    typed.push('\n');
                    replaced.clear();
                }
                Key::Backspace | Key::Ctrl('h') => {
                    let et = self.opts.expandtab;
                    let sts = self.opts.sts();
                    let b = self.buf_mut();
                    if ins.replace {
                        if cur.col > 0 {
                            let p = Pos::new(cur.line, b.prev_col(cur.line, cur.col));
                            if let Some(old) = replaced.pop() {
                                let gone = b.delete(p, cur).chars().count();
                                if let Some(old) = old {
                                    b.insert(p, &old);
                                }
                                typed.truncate(
                                    typed.char_indices().nth_back(gone - 1).map_or(0, |x| x.0),
                                );
                            }
                            self.win_mut().cursor = p;
                        }
                    } else if cur.col == 0 {
                        if cur.line > 0 {
                            let len = b.len(cur.line - 1);
                            b.delete(Pos::new(cur.line - 1, len), cur);
                            self.win_mut().cursor = Pos::new(cur.line - 1, len);
                            typed.pop();
                        }
                    } else {
                        let line = &b.lines[cur.line];
                        let n = if et && line[..cur.col].bytes().all(|c| c == b' ') {
                            (cur.col - 1) % sts + 1
                        } else {
                            cur.col - b.prev_col(cur.line, cur.col)
                        };
                        let chars = line[cur.col - n..cur.col].chars().count();
                        b.delete(Pos::new(cur.line, cur.col - n), cur);
                        self.win_mut().cursor.col = cur.col - n;
                        for _ in 0..chars {
                            typed.pop();
                        }
                    }
                }
                Key::Delete => {
                    let b = self.buf_mut();
                    if cur.col < b.len(cur.line) {
                        let e = Pos::new(cur.line, b.next_col(cur.line, cur.col));
                        b.delete(cur, e);
                    } else if cur.line < b.last() {
                        b.delete(cur, Pos::new(cur.line + 1, 0));
                    }
                }
                Key::Ctrl('w') => {
                    let b = self.buf_mut();
                    if cur.col == 0 {
                        if cur.line > 0 {
                            let len = b.len(cur.line - 1);
                            b.delete(Pos::new(cur.line - 1, len), cur);
                            self.win_mut().cursor = Pos::new(cur.line - 1, len);
                            typed.pop();
                        }
                    } else {
                        let p = b.word_back(cur, false);
                        let s = if p.line == cur.line {
                            p
                        } else {
                            Pos::new(cur.line, 0)
                        };
                        let n = b.lines[cur.line][s.col..cur.col].chars().count();
                        b.delete(s, cur);
                        self.win_mut().cursor = s;
                        for _ in 0..n {
                            typed.pop();
                        }
                    }
                }
                Key::Ctrl('u') => {
                    let b = self.buf_mut();
                    let fnb = b.first_nonblank(cur.line);
                    let s = Pos::new(cur.line, if cur.col > fnb { fnb } else { 0 });
                    b.delete(s, cur);
                    self.win_mut().cursor = s;
                    typed.clear();
                }
                Key::Ctrl(c @ ('t' | 'd')) => {
                    let before = self.buf().len(cur.line);
                    if before == 0 && c == 't' {
                        // shift_lines skips empty lines; indent this one anyway.
                        let ind =
                            crate::normal::make_indent(self.opts.sw(), ts, self.opts.expandtab);
                        self.ins_text(&ind);
                    } else {
                        self.shift_lines(cur.line, cur.line, c == 't', 1);
                        let after = self.buf().len(cur.line);
                        let col = (cur.col + after).saturating_sub(before).min(after);
                        self.win_mut().cursor.col = col;
                    }
                    ai = false;
                }
                Key::Ctrl('r') => {
                    if let Key::Char(c) = self.next_key()
                        && let Some(r) = self.get_reg(Some(c))
                    {
                        self.ins_text(&r.text);
                        typed.push_str(&r.text);
                        ai = false;
                    }
                }
                Key::Ctrl('v') => {
                    let c = match self.next_key() {
                        Key::Enter => '\r',
                        k => k.to_char(),
                    };
                    self.ins_char(c, ins.replace, &mut replaced);
                    typed.push(c);
                    ai = false;
                }
                Key::Ctrl(c @ ('e' | 'y')) => {
                    let b = self.buf();
                    let other = if c == 'e' {
                        cur.line + 1
                    } else {
                        cur.line.wrapping_sub(1)
                    };
                    if other <= b.last() {
                        let v = vcol_of(&b.lines[cur.line], cur.col, ts);
                        let col = col_at_vcol(&b.lines[other], v, ts);
                        if let Some(ch) = b.char_at(Pos::new(other, col)) {
                            self.ins_char(ch, ins.replace, &mut replaced);
                            typed.push(ch);
                        }
                    }
                }
                Key::Ctrl('n') | Key::Ctrl('p') => {
                    if comp.is_none() {
                        let line = &self.buf().lines[cur.line][..cur.col];
                        let st = line
                            .char_indices()
                            .rev()
                            .take_while(|(_, c)| is_word(*c))
                            .last()
                            .map_or(cur.col, |(i, _)| i);
                        let base = line[st..].to_string();
                        let cands = self.collect_words(&base);
                        if cands.is_empty() {
                            self.err("E486: Pattern not found");
                            continue;
                        }
                        comp = Some(Comp {
                            start: st,
                            cur_len: base.len(),
                            idx: cands.len(),
                            base,
                            cands,
                        });
                    }
                    let Some(c) = comp.as_mut() else { continue };
                    let n = c.cands.len() + 1;
                    c.idx = if k == Key::Ctrl('n') {
                        (c.idx + 1) % n
                    } else {
                        (c.idx + n - 1) % n
                    };
                    let word = c.cands.get(c.idx).unwrap_or(&c.base).clone();
                    let (s, old_len) = (Pos::new(cur.line, c.start), c.cur_len);
                    c.cur_len = word.len();
                    let msg = if c.idx < c.cands.len() {
                        format!("match {} of {}", c.idx + 1, c.cands.len())
                    } else {
                        "Back at original".to_string()
                    };
                    let b = self.buf_mut();
                    let old = b.delete(s, Pos::new(cur.line, s.col + old_len));
                    b.insert(s, &word);
                    self.win_mut().cursor = Pos::new(cur.line, s.col + word.len());
                    if typed.ends_with(&old) {
                        typed.truncate(typed.len() - old.len());
                        typed.push_str(&word);
                    }
                    self.info(msg);
                    ai = false;
                }
                Key::Ctrl('o') => {
                    self.mode = Mode::Normal;
                    let k2 = self.next_key();
                    if let Err(e) = self.normal_cmd(k2)
                        && !e.is_empty()
                    {
                        self.err(e);
                    }
                    if self.visual.is_some() {
                        self.exit_visual();
                    }
                    self.mode = mode;
                    let p = self.buf().clamp(self.cursor(), true);
                    self.win_mut().cursor = p;
                    typed.clear();
                    replaced.clear();
                    ai = false;
                }
                Key::Paste => {
                    let text = self.paste_buf.clone();
                    self.ins_text(&text);
                    typed.push_str(&text);
                    ai = false;
                }
                Key::Left
                | Key::Right
                | Key::Up
                | Key::Down
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown => {
                    let th = self.win().th.max(1);
                    let b = self.buf();
                    let want = self.win().want;
                    let vert = |line: usize| Pos::new(line, want_col(&b.lines[line], want, ts));
                    let (p, keep) = match k {
                        Key::Left if cur.col > 0 => {
                            (Pos::new(cur.line, b.prev_col(cur.line, cur.col)), false)
                        }
                        Key::Right if cur.col < b.len(cur.line) => {
                            (Pos::new(cur.line, b.next_col(cur.line, cur.col)), false)
                        }
                        Key::Up if cur.line > 0 => (vert(cur.line - 1), true),
                        Key::Down if cur.line < b.last() => (vert(cur.line + 1), true),
                        Key::PageUp => (vert(cur.line.saturating_sub(th)), true),
                        Key::PageDown => (vert((cur.line + th).min(b.last())), true),
                        Key::Home => (Pos::new(cur.line, 0), false),
                        Key::End => (Pos::new(cur.line, b.len(cur.line)), false),
                        _ => (cur, true),
                    };
                    if keep {
                        self.win_mut().cursor = p;
                    } else {
                        self.set_cursor(p);
                    }
                    typed.clear();
                    replaced.clear();
                    ai = false;
                }
                _ => {}
            }
            if !matches!(k, Key::Up | Key::Down | Key::PageUp | Key::PageDown) {
                let c = self.cursor();
                let v = vcol_of(&self.buf().lines[c.line], c.col, ts);
                self.win_mut().want = v;
            }
        }

        // Automatic indent nobody typed after is removed again.
        let cur = self.cursor();
        if ai {
            let b = self.buf_mut();
            let line = &b.lines[cur.line];
            if !line.is_empty() && line.trim().is_empty() {
                let len = line.len();
                b.delete(Pos::new(cur.line, 0), Pos::new(cur.line, len));
                self.win_mut().cursor.col = 0;
            }
        }
        if ins.count > 1 && !typed.is_empty() && !ins.replace {
            let text = typed.repeat(ins.count.min(100_000) - 1);
            self.ins_text(&text);
        }
        let mut end = self.cursor();
        if let Some(bi) = ins.block
            && !typed.is_empty()
            && !typed.contains('\n')
        {
            let b = self.buf_mut();
            for l in bi.first..=bi.last.min(b.last()) {
                let w = str_width(&b.lines[l], ts);
                let col = if bi.append && bi.eol {
                    b.len(l)
                } else if w < bi.vcol {
                    if !bi.append {
                        continue;
                    }
                    let len = b.len(l);
                    b.insert(Pos::new(l, len), &" ".repeat(bi.vcol - w));
                    b.len(l)
                } else {
                    col_at_vcol(&b.lines[l], bi.vcol, ts)
                };
                b.insert(Pos::new(l, col), &typed);
            }
            end = start;
        }
        self.last_insert = typed;
        self.buf_mut().marks.insert('^', end);
        let b = self.buf();
        let p = if ins.block.is_some() || end.col == 0 {
            end
        } else {
            Pos::new(end.line, b.prev_col(end.line, end.col))
        };
        let p = b.clamp(p, false);
        self.mode = Mode::Normal;
        self.set_cursor(p);
        self.dot_ok = true;
        Ok(())
    }
}
