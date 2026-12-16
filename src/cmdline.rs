//! The command line: editing, history, completion and incremental search.

use crate::editor::{CmdLine, Editor, expand_home, find_next};
use crate::ex::COMMANDS;
use crate::key::Key;

/// File names completing `token`.
fn path_candidates(token: &str) -> Vec<String> {
    let (dir, prefix) = match token.rfind('/') {
        Some(i) => (&token[..=i], &token[i + 1..]),
        None => ("", token),
    };
    let real = if dir.is_empty() {
        ".".into()
    } else {
        expand_home(dir)
    };
    let Ok(rd) = std::fs::read_dir(real) else {
        return Vec::new();
    };
    let mut out: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with(prefix) || (name.starts_with('.') && !prefix.starts_with('.')) {
                return None;
            }
            let is_dir = e.path().is_dir();
            Some(format!("{dir}{name}{}", if is_dir { "/" } else { "" }))
        })
        .collect();
    out.sort();
    out
}

impl Editor {
    /// Reads a line at the bottom of the screen. `None` when cancelled.
    pub fn read_cmdline(&mut self, prompt: char, init: &str) -> Option<String> {
        let is_search = prompt == '/' || prompt == '?';
        let kind = usize::from(is_search);
        let saved = (self.cursor(), self.win().top, self.win().left);
        let mut hidx = self.hist[kind].len();
        let mut hprefix: Option<String> = None;
        let mut tabs: Option<(usize, Vec<String>, usize)> = None;
        let text: Vec<char> = init.chars().collect();
        self.cmd = Some(CmdLine {
            prompt,
            pos: text.len(),
            text,
        });
        let result = loop {
            let k = self.next_key();
            let Some(mut c) = self.cmd.take() else {
                break None;
            };
            if !matches!(k, Key::Tab | Key::BackTab) {
                tabs = None;
            }
            if !matches!(k, Key::Up | Key::Down | Key::Ctrl('p') | Key::Ctrl('n')) {
                hprefix = None;
                hidx = self.hist[kind].len();
            }
            let mut done: Option<Option<String>> = None;
            match k {
                Key::Enter | Key::Ctrl('j') => done = Some(Some(c.text.iter().collect())),
                Key::Esc | Key::Ctrl('c') => done = Some(None),
                Key::Backspace | Key::Ctrl('h') => {
                    if c.text.is_empty() {
                        done = Some(None);
                    } else if c.pos > 0 {
                        c.pos -= 1;
                        c.text.remove(c.pos);
                    }
                }
                Key::Delete => {
                    if c.pos < c.text.len() {
                        c.text.remove(c.pos);
                    }
                }
                Key::Left => c.pos = c.pos.saturating_sub(1),
                Key::Right => c.pos = (c.pos + 1).min(c.text.len()),
                Key::Home | Key::Ctrl('b') => c.pos = 0,
                Key::End | Key::Ctrl('e') => c.pos = c.text.len(),
                Key::Ctrl('w') => {
                    let mut s = c.pos;
                    while s > 0 && c.text[s - 1].is_whitespace() {
                        s -= 1;
                    }
                    let word = s > 0 && crate::motion::is_word(c.text[s - 1]);
                    while s > 0
                        && !c.text[s - 1].is_whitespace()
                        && crate::motion::is_word(c.text[s - 1]) == word
                    {
                        s -= 1;
                    }
                    c.text.drain(s..c.pos);
                    c.pos = s;
                }
                Key::Ctrl('u') => {
                    c.text.drain(..c.pos);
                    c.pos = 0;
                }
                Key::Up | Key::Ctrl('p') => {
                    let prefix = hprefix
                        .get_or_insert_with(|| c.text.iter().collect())
                        .clone();
                    let h = &self.hist[kind];
                    if let Some(i) = (0..hidx).rev().find(|&i| h[i].starts_with(&prefix)) {
                        hidx = i;
                        c.text = h[i].chars().collect();
                        c.pos = c.text.len();
                    }
                }
                Key::Down | Key::Ctrl('n') => {
                    let prefix = hprefix
                        .get_or_insert_with(|| c.text.iter().collect())
                        .clone();
                    let h = &self.hist[kind];
                    match (hidx + 1..h.len()).find(|&i| h[i].starts_with(&prefix)) {
                        Some(i) => {
                            hidx = i;
                            c.text = h[i].chars().collect();
                        }
                        None => {
                            hidx = h.len();
                            c.text = prefix.chars().collect();
                        }
                    }
                    c.pos = c.text.len();
                }
                Key::Ctrl('r') => {
                    let k2 = self.next_key();
                    let ins = match k2 {
                        Key::Ctrl('w') => {
                            self.buf().word_at(self.cursor()).map(|w| w.1.to_string())
                        }
                        Key::Char(r) => self.get_reg(Some(r)).map(|r| r.text),
                        _ => None,
                    };
                    if let Some(s) = ins {
                        let s: Vec<char> = s
                            .trim_end_matches('\n')
                            .chars()
                            .map(|ch| if ch == '\n' { '\r' } else { ch })
                            .collect();
                        let n = s.len();
                        c.text.splice(c.pos..c.pos, s);
                        c.pos += n;
                    }
                }
                Key::Ctrl('v') => {
                    let ch = self.next_key().to_char();
                    c.text.insert(c.pos, ch);
                    c.pos += 1;
                }
                Key::Tab | Key::BackTab if prompt == ':' => {
                    if tabs.is_none() {
                        let head: String = c.text[..c.pos].iter().collect();
                        let st = c.text[..c.pos]
                            .iter()
                            .rposition(|ch| ch.is_whitespace())
                            .map_or(0, |i| i + 1);
                        let token: String = c.text[st..c.pos].iter().collect();
                        let cands = if head.contains(char::is_whitespace) {
                            path_candidates(&token)
                        } else {
                            let mut v: Vec<String> = COMMANDS
                                .iter()
                                .map(|c| c.0)
                                .filter(|n| n.starts_with(&token) && n.len() > 1)
                                .map(String::from)
                                .collect();
                            v.sort();
                            v
                        };
                        tabs = Some((st, cands, usize::MAX));
                    }
                    if let Some((st, cands, idx)) = &mut tabs
                        && !cands.is_empty()
                    {
                        let n = cands.len();
                        *idx = match (k, *idx) {
                            (Key::Tab, usize::MAX) => 0,
                            (Key::Tab, i) => (i + 1) % n,
                            (_, usize::MAX) => n - 1,
                            (_, i) => (i + n - 1) % n,
                        };
                        let new: Vec<char> = cands[*idx].chars().collect();
                        let len = new.len();
                        c.text.splice(*st..c.pos, new);
                        c.pos = *st + len;
                    }
                }
                Key::Tab => {
                    c.text.insert(c.pos, '\t');
                    c.pos += 1;
                }
                Key::Paste => {
                    let s: Vec<char> = self
                        .paste_buf
                        .trim_end_matches('\n')
                        .chars()
                        .map(|ch| if ch == '\n' { ' ' } else { ch })
                        .collect();
                    let n = s.len();
                    c.text.splice(c.pos..c.pos, s);
                    c.pos += n;
                }
                Key::Char(ch) => {
                    c.text.insert(c.pos, ch);
                    c.pos += 1;
                }
                _ => {}
            }
            let pat: String = c.text.iter().collect();
            self.cmd = Some(c);
            if let Some(d) = done {
                break d;
            }
            if is_search && self.opts.incsearch {
                self.inc_re = None;
                let mut target = saved.0;
                if !pat.is_empty()
                    && let Ok(re) =
                        crate::vimre::translate(&pat, self.opts.ignorecase, self.opts.smartcase)
                {
                    if let Some((p, _)) =
                        find_next(self.buf(), &re, saved.0, prompt == '/', self.opts.wrapscan)
                    {
                        target = p;
                    }
                    self.inc_re = Some(re);
                }
                let w = self.win_mut();
                w.cursor = target;
                if target == saved.0 {
                    w.top = saved.1;
                }
            }
        };
        self.cmd = None;
        self.inc_re = None;
        let w = self.win_mut();
        w.cursor = saved.0;
        w.top = saved.1;
        w.left = saved.2;
        if let Some(s) = &result
            && !s.is_empty()
            && self.hist[kind].last() != Some(s)
        {
            self.hist[kind].push(s.clone());
        }
        result
    }
}
