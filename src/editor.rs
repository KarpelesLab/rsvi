//! Editor state: buffers, windows, registers, the key queue, searching and
//! rendering. The command interpreters live in `normal`, `insert`,
//! `cmdline` and `ex`.

use crate::buffer::{Buffer, Pos, char_width, col_at_vcol, vcol_of};
use crate::key::{Key, show_keys};
use crate::syntax::{self, Hl};
use crate::term::{self, BOLD, CursorShape, ITALIC, Input, REVERSE, Style, Term};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Command result. An empty error string cancels silently (like a beep).
pub type R<T = ()> = Result<T, String>;

pub fn cancel<T>() -> R<T> {
    Err(String::new())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Replace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VKind {
    Char,
    Line,
    Block,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapMode {
    Normal = 0,
    Visual = 1,
    Insert = 2,
}

#[derive(Clone, Default, Debug)]
pub struct Register {
    pub text: String,
    pub linewise: bool,
    pub block: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Clone)]
pub struct Window {
    pub buf: usize,
    pub cursor: Pos,
    /// Display column the cursor wants to be in when moving vertically
    /// (`usize::MAX` after `$`).
    pub want: usize,
    pub top: usize,
    pub left: usize,
    pub rect: Rect,
    /// Rows of text (the rect minus the status line).
    pub th: usize,
    pub status: bool,
    /// Screen position of the cursor at the last draw.
    pub scr: (usize, usize),
    pub alt: Option<usize>,
    pub jumps: Vec<(usize, Pos)>,
    pub jump_idx: usize,
}

pub enum Layout {
    Leaf(usize),
    /// `true`: children side by side; `false`: stacked.
    Split(bool, Vec<Layout>),
}

impl Layout {
    fn split(&mut self, target: usize, new: usize, side: bool) -> bool {
        match self {
            Layout::Leaf(id) if *id == target => {
                *self = Layout::Split(side, vec![Layout::Leaf(new), Layout::Leaf(target)]);
                true
            }
            Layout::Leaf(_) => false,
            Layout::Split(s, kids) => {
                if *s == side
                    && let Some(i) = kids
                        .iter()
                        .position(|k| matches!(k, Layout::Leaf(id) if *id == target))
                {
                    kids.insert(i, Layout::Leaf(new));
                    return true;
                }
                kids.iter_mut().any(|k| k.split(target, new, side))
            }
        }
    }

    fn remove(&mut self, target: usize) -> bool {
        let Layout::Split(_, kids) = self else {
            return false;
        };
        if let Some(i) = kids
            .iter()
            .position(|k| matches!(k, Layout::Leaf(id) if *id == target))
        {
            kids.remove(i);
        } else if !kids.iter_mut().any(|k| k.remove(target)) {
            return false;
        }
        if kids.len() == 1
            && let Some(only) = kids.pop()
        {
            *self = only;
        }
        true
    }

    pub fn leaves(&self, out: &mut Vec<usize>) {
        match self {
            Layout::Leaf(id) => out.push(*id),
            Layout::Split(_, kids) => kids.iter().for_each(|k| k.leaves(out)),
        }
    }

    fn place(&self, r: Rect, out: &mut Vec<(usize, Rect)>) {
        match self {
            Layout::Leaf(id) => out.push((*id, r)),
            Layout::Split(side, kids) => {
                let n = kids.len().max(1);
                if *side {
                    let total = r.w.saturating_sub(n - 1);
                    let mut x = r.x;
                    for (i, k) in kids.iter().enumerate() {
                        let w = total / n + usize::from(i < total % n);
                        k.place(
                            Rect {
                                x,
                                y: r.y,
                                w,
                                h: r.h,
                            },
                            out,
                        );
                        x += w + 1;
                    }
                } else {
                    let mut y = r.y;
                    for (i, k) in kids.iter().enumerate() {
                        let h = r.h / n + usize::from(i < r.h % n);
                        k.place(
                            Rect {
                                x: r.x,
                                y,
                                w: r.w,
                                h,
                            },
                            out,
                        );
                        y += h;
                    }
                }
            }
        }
    }
}

pub struct Options {
    pub number: bool,
    pub relativenumber: bool,
    pub tabstop: usize,
    pub shiftwidth: usize,
    pub softtabstop: usize,
    pub expandtab: bool,
    pub autoindent: bool,
    pub ignorecase: bool,
    pub smartcase: bool,
    pub hlsearch: bool,
    pub incsearch: bool,
    pub wrap: bool,
    pub list: bool,
    pub scrolloff: usize,
    pub textwidth: usize,
    pub wrapscan: bool,
    pub syntax: bool,
    pub showmode: bool,
    pub showcmd: bool,
    pub ruler: bool,
    pub laststatus: usize,
    pub hidden: bool,
}

impl Default for Options {
    /// Vim's defaults.
    fn default() -> Options {
        Options {
            number: false,
            relativenumber: false,
            tabstop: 8,
            shiftwidth: 8,
            softtabstop: 0,
            expandtab: false,
            autoindent: false,
            ignorecase: false,
            smartcase: false,
            hlsearch: false,
            incsearch: false,
            wrap: true,
            list: false,
            scrolloff: 0,
            textwidth: 0,
            wrapscan: true,
            syntax: true,
            showmode: true,
            showcmd: true,
            ruler: true,
            laststatus: 1,
            hidden: false,
        }
    }
}

impl Options {
    pub fn sw(&self) -> usize {
        if self.shiftwidth == 0 {
            self.tabstop.max(1)
        } else {
            self.shiftwidth
        }
    }
    pub fn sts(&self) -> usize {
        if self.softtabstop == 0 {
            self.tabstop.max(1)
        } else {
            self.softtabstop
        }
    }
}

pub struct CmdLine {
    pub prompt: char,
    pub text: Vec<char>,
    pub pos: usize,
}

/// What `.` repeats.
#[derive(Clone)]
pub struct Dot {
    pub reg: Option<char>,
    pub count: Option<usize>,
    pub keys: Vec<Key>,
    pub visual: Option<VisDot>,
}

/// Shape of the visual selection an operator was applied to, so `.` can
/// rebuild it at the cursor.
#[derive(Clone, Copy)]
pub struct VisDot {
    pub kind: VKind,
    pub lines: usize,
    /// Characters (single-line charwise), end column in characters
    /// (multi-line charwise) or display columns (blockwise).
    pub cols: usize,
    pub eol: bool,
}

/// The current visual selection, normalised.
#[derive(Clone, Copy)]
pub struct Sel {
    pub kind: VKind,
    pub s: Pos,
    /// Last selected position (inclusive).
    pub e: Pos,
    pub l: usize,
    pub r: usize,
    pub eol: bool,
}

pub struct Editor {
    pub term: Term,
    pub bufs: BTreeMap<usize, Buffer>,
    next_buf: usize,
    pub wins: BTreeMap<usize, Window>,
    next_win: usize,
    pub cur_win: usize,
    pub layout: Layout,
    pub opts: Options,
    pub regs: HashMap<char, Register>,
    pub mode: Mode,
    pub visual: Option<VKind>,
    pub vstart: Pos,
    pub last_visual: Option<(VKind, Pos, Pos, usize)>,
    pub cmd: Option<CmdLine>,
    pub msg: Option<(String, bool)>,
    overlay: Option<(Vec<String>, String)>,

    // input
    pub queue: VecDeque<Key>,
    pub typeahead: VecDeque<Key>,
    /// Keys standing in for the keyboard (tests).
    pub fake: VecDeque<Key>,
    pub no_typed: usize,
    queued: usize,
    pub paste_buf: String,
    pub maps: [Vec<(Vec<Key>, Vec<Key>)>; 3],
    map_mode: Option<MapMode>,

    // repeat and macros
    pub rec_keys: Vec<Key>,
    pub cmd_start: usize,
    pub cmd_reg: Option<char>,
    pub cmd_count: Option<usize>,
    pub dot: Option<Dot>,
    pub dot_ok: bool,
    pub in_dot: usize,
    pub pending_vis: Option<VisDot>,
    pub macro_rec: Option<(char, Vec<Key>)>,
    pub last_macro: Option<char>,
    pub gkey: Option<Key>,
    pub op_count: usize,

    // search
    pub search: Option<Regex>,
    pub search_pat: String,
    pub search_fwd: bool,
    pub hl_on: bool,
    pub inc_re: Option<Regex>,
    pub last_find: Option<(char, bool, bool)>,
    pub last_sub: Option<(Vec<crate::vimre::Rep>, String)>,

    pub hist: [Vec<String>; 2],
    pub last_ex: String,
    pub last_insert: String,
    pub last_shell: String,
    pub gout: Option<Vec<String>>,
    pub in_global: bool,
    pub quit: bool,
    pub exit_code: i32,
}

const LINENR: Style = Style::fg(3);
const NONTEXT: Style = Style::fg(12);
const SEARCH: Style = Style {
    fg: Some(0),
    bg: Some(11),
    attr: 0,
};
const ERRMSG: Style = Style {
    fg: Some(15),
    bg: Some(1),
    attr: 0,
};

fn hl_style(h: Hl) -> Style {
    match h {
        Hl::Normal => Style::NONE,
        Hl::Comment => Style::fg(8).with(ITALIC),
        Hl::Str => Style::fg(2),
        Hl::Number | Hl::Const => Style::fg(3),
        Hl::Keyword => Style::fg(5),
        Hl::Type => Style::fg(6),
        Hl::Func => Style::fg(12),
        Hl::PreProc => Style::fg(13),
        Hl::Special => Style::fg(11),
        Hl::Title => Style::fg(12).with(BOLD),
    }
}

struct DCell {
    ch: char,
    comb: char,
    w: usize,
    byte: usize,
    vcol: usize,
    style: Style,
}

fn layout_cells(text: &str, ts: usize, list: bool, hl: &[Hl], limit: usize) -> Vec<DCell> {
    let mut v = 0;
    let mut out: Vec<DCell> = Vec::new();
    for (i, c) in text.char_indices() {
        if v > limit {
            break;
        }
        let style = hl.get(i).map_or(Style::NONE, |h| hl_style(*h));
        if c == '\t' {
            let w = ts - v % ts;
            for k in 0..w {
                let (ch, style) = match (list, k) {
                    (false, _) => (' ', style),
                    (true, 0) => ('>', NONTEXT),
                    (true, _) => ('-', NONTEXT),
                };
                out.push(DCell {
                    ch,
                    comb: '\0',
                    w: 1,
                    byte: i,
                    vcol: v + k,
                    style,
                });
            }
            v += w;
        } else if (c as u32) < 0x20 || c == '\x7f' {
            let shown = ((c as u8) ^ 0x40) as char;
            out.push(DCell {
                ch: '^',
                comb: '\0',
                w: 1,
                byte: i,
                vcol: v,
                style: NONTEXT,
            });
            out.push(DCell {
                ch: shown,
                comb: '\0',
                w: 1,
                byte: i,
                vcol: v + 1,
                style: NONTEXT,
            });
            v += 2;
        } else {
            let w = term::char_cells(c);
            if w == 0 {
                match out.last_mut() {
                    Some(last) if last.comb == '\0' && last.ch != '\0' => last.comb = c,
                    _ => {}
                }
                continue;
            }
            out.push(DCell {
                ch: c,
                comb: '\0',
                w,
                byte: i,
                vcol: v,
                style,
            });
            v += w;
        }
    }
    out
}

/// Number of screen rows `text` takes when wrapped at `tw`, and the row
/// the character at byte `col` lands on.
fn rows_and_cursor(text: &str, col: Option<usize>, ts: usize, tw: usize) -> (usize, usize) {
    let tw = tw.max(1);
    let (mut x, mut row, mut v, mut crow) = (0, 0, 0, 0);
    for (i, c) in text.char_indices() {
        let w = char_width(c, v, ts);
        v += w;
        if c == '\t' || (c as u32) < 0x20 || c == '\x7f' {
            for _ in 0..w {
                if x + 1 > tw {
                    row += 1;
                    x = 0;
                }
                x += 1;
            }
        } else {
            if x + w > tw {
                row += 1;
                x = 0;
            }
            x += w;
        }
        if Some(i) == col {
            crow = row;
        }
    }
    if col.is_some_and(|c| c >= text.len()) {
        if x >= tw {
            row += 1;
        }
        crow = row;
    }
    (row + 1, crow)
}

/// Finds the next match after (or before) `from`. The bool says whether
/// the search wrapped around the end of the buffer.
pub fn find_next(b: &Buffer, re: &Regex, from: Pos, fwd: bool, wrap: bool) -> Option<(Pos, bool)> {
    let n = b.lines.len();
    let from = Pos::new(from.line.min(n - 1), from.col);
    if fwd {
        let line = &b.lines[from.line];
        if from.col < line.len() {
            let start = b.next_col(from.line, from.col);
            if let Some(m) = re.find_at(line, start) {
                return Some((Pos::new(from.line, m.start()), false));
            }
        }
        for l in from.line + 1..n {
            if let Some(m) = re.find(&b.lines[l]) {
                return Some((Pos::new(l, m.start()), false));
            }
        }
        if wrap {
            for l in 0..=from.line {
                if let Some(m) = re.find(&b.lines[l]) {
                    return Some((Pos::new(l, m.start()), true));
                }
            }
        }
    } else {
        let last_before = |l: usize, limit: usize| {
            re.find_iter(&b.lines[l])
                .take_while(|m| m.start() < limit)
                .last()
                .map(|m| m.start())
        };
        if let Some(c) = last_before(from.line, from.col) {
            return Some((Pos::new(from.line, c), false));
        }
        for l in (0..from.line).rev() {
            if let Some(c) = last_before(l, usize::MAX) {
                return Some((Pos::new(l, c), false));
            }
        }
        if wrap {
            for l in (from.line..n).rev() {
                if let Some(c) = last_before(l, usize::MAX) {
                    return Some((Pos::new(l, c), true));
                }
            }
        }
    }
    None
}

fn clip_tools(copy: bool) -> Vec<Vec<&'static str>> {
    let mut v = Vec::new();
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        v.push(if copy {
            vec!["wl-copy"]
        } else {
            vec!["wl-paste", "-n"]
        });
    }
    if std::env::var_os("DISPLAY").is_some() {
        v.push(if copy {
            vec!["xclip", "-selection", "clipboard"]
        } else {
            vec!["xclip", "-selection", "clipboard", "-o"]
        });
        v.push(if copy {
            vec!["xsel", "-b", "-i"]
        } else {
            vec!["xsel", "-b", "-o"]
        });
    }
    if cfg!(target_os = "macos") {
        v.push(if copy {
            vec!["pbcopy"]
        } else {
            vec!["pbpaste"]
        });
    }
    v
}

fn clip_set(text: &str) -> bool {
    for tool in clip_tools(true) {
        let child = Command::new(tool[0])
            .args(&tool[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut c) = child {
            if let Some(mut i) = c.stdin.take() {
                let _ = i.write_all(text.as_bytes());
            }
            if c.wait().is_ok_and(|s| s.success()) {
                return true;
            }
        }
    }
    false
}

fn clip_get() -> Option<String> {
    for tool in clip_tools(false) {
        let out = Command::new(tool[0])
            .args(&tool[1..])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        if let Ok(o) = out
            && o.status.success()
        {
            return Some(String::from_utf8_lossy(&o.stdout).into_owned());
        }
    }
    None
}

fn shell_command(cmd: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new("sh");
    c.arg("-c").arg(cmd);
    // The editor ignores SIGINT while a child owns the terminal; the child
    // itself must get the default action back.
    // SAFETY: resetting a signal disposition is async-signal-safe.
    unsafe {
        c.pre_exec(|| {
            let _ = oscall::process::unix::signals::default_signal(
                oscall::process::unix::signals::SIGINT,
            );
            Ok(())
        });
    }
    c
}

pub fn expand_home(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest);
    }
    if s == "~"
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home);
    }
    PathBuf::from(s)
}

fn absolute(p: &Path) -> PathBuf {
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()))
}

impl Editor {
    pub fn new(term: Term) -> Editor {
        let mut bufs = BTreeMap::new();
        bufs.insert(1, Buffer::new(1));
        let mut wins = BTreeMap::new();
        wins.insert(
            1,
            Window {
                buf: 1,
                cursor: Pos::default(),
                want: 0,
                top: 0,
                left: 0,
                rect: Rect::default(),
                th: 1,
                status: false,
                scr: (0, 0),
                alt: None,
                jumps: Vec::new(),
                jump_idx: 0,
            },
        );
        let mut e = Editor {
            term,
            bufs,
            next_buf: 2,
            wins,
            next_win: 2,
            cur_win: 1,
            layout: Layout::Leaf(1),
            opts: Options::default(),
            regs: HashMap::new(),
            mode: Mode::Normal,
            visual: None,
            vstart: Pos::default(),
            last_visual: None,
            cmd: None,
            msg: None,
            overlay: None,
            queue: VecDeque::new(),
            typeahead: VecDeque::new(),
            fake: VecDeque::new(),
            no_typed: 0,
            queued: 0,
            paste_buf: String::new(),
            maps: [Vec::new(), Vec::new(), Vec::new()],
            map_mode: None,
            rec_keys: Vec::new(),
            cmd_start: 0,
            cmd_reg: None,
            cmd_count: None,
            dot: None,
            dot_ok: false,
            in_dot: 0,
            pending_vis: None,
            macro_rec: None,
            last_macro: None,
            gkey: None,
            op_count: 1,
            search: None,
            search_pat: String::new(),
            search_fwd: true,
            hl_on: false,
            inc_re: None,
            last_find: None,
            last_sub: None,
            hist: [Vec::new(), Vec::new()],
            last_ex: String::new(),
            last_insert: String::new(),
            last_shell: String::new(),
            gout: None,
            in_global: false,
            quit: false,
            exit_code: 0,
        };
        e.layout_rects();
        e
    }

    // ---- accessors -----------------------------------------------------

    pub fn win(&self) -> &Window {
        &self.wins[&self.cur_win]
    }

    pub fn win_mut(&mut self) -> &mut Window {
        self.wins
            .get_mut(&self.cur_win)
            .expect("current window exists")
    }

    pub fn buf(&self) -> &Buffer {
        &self.bufs[&self.win().buf]
    }

    pub fn buf_mut(&mut self) -> &mut Buffer {
        let id = self.win().buf;
        self.bufs.get_mut(&id).expect("window buffer exists")
    }

    pub fn cursor(&self) -> Pos {
        self.win().cursor
    }

    /// Moves the cursor and remembers its column for vertical motions.
    pub fn set_cursor(&mut self, p: Pos) {
        let ts = self.opts.tabstop;
        let p = self.buf().clamp(p, true);
        let v = vcol_of(&self.buf().lines[p.line], p.col, ts);
        let w = self.win_mut();
        w.cursor = p;
        w.want = v;
    }

    /// Keeps the cursor on a character (normal mode).
    pub fn fix_cursor(&mut self) {
        let eol_ok = self.mode != Mode::Normal;
        let p = self.buf().clamp(self.cursor(), eol_ok);
        self.win_mut().cursor = p;
        if let Some(k) = self.visual {
            let _ = k;
            self.vstart = self.buf().clamp(self.vstart, false);
        }
    }

    pub fn info(&mut self, s: impl Into<String>) {
        self.msg = Some((s.into(), false));
    }

    pub fn err(&mut self, s: impl Into<String>) {
        self.msg = Some((s.into(), true));
    }

    pub fn commit_undo(&mut self) {
        for b in self.bufs.values_mut() {
            b.commit();
        }
    }

    // ---- input ---------------------------------------------------------

    /// A key the user typed (never from the queue). Redraws first.
    pub fn read_typed(&mut self, timeout: Option<Duration>) -> Option<Key> {
        if let Some(k) = self.typeahead.pop_front() {
            return Some(k);
        }
        if let Some(k) = self.fake.pop_front() {
            if let Some((_, v)) = &mut self.macro_rec {
                v.push(k);
            }
            return Some(k);
        }
        if self.no_typed > 0 || self.term.is_headless() {
            return Some(Key::Esc);
        }
        loop {
            if !self.term.has_input() {
                self.render();
            }
            let k = match self.term.read(timeout)? {
                Input::Resize => continue,
                Input::Paste(s) => {
                    self.paste_buf = s;
                    Key::Paste
                }
                Input::Key(k) => k,
            };
            if let Some((_, v)) = &mut self.macro_rec {
                v.push(k);
            }
            return Some(k);
        }
    }

    fn read_mapped(&mut self) -> Key {
        let first = self.read_typed(None).unwrap_or(Key::Esc);
        let Some(mode) = self.map_mode else {
            return first;
        };
        if self.maps[mode as usize].is_empty() {
            return first;
        }
        let mut seq = vec![first];
        loop {
            let maps = &self.maps[mode as usize];
            let exact = maps.iter().find(|(l, _)| *l == seq).map(|(_, r)| r.clone());
            let longer = maps
                .iter()
                .any(|(l, _)| l.len() > seq.len() && l.starts_with(&seq));
            if longer && let Some(k) = self.read_typed(Some(Duration::from_millis(1000))) {
                seq.push(k);
                continue;
            }
            if let Some(rhs) = exact {
                for k in rhs.into_iter().rev() {
                    self.queue.push_front(k);
                }
                // An empty right-hand side (<Nop>) swallows the keys.
                return match self.queue.pop_front() {
                    Some(k) => k,
                    None => self.read_mapped(),
                };
            }
            // Not a mapping after all: the first key stands for itself and
            // the rest is looked at again.
            for k in seq.drain(1..).rev() {
                self.typeahead.push_front(k);
            }
            return seq[0];
        }
    }

    /// Next key of the command being typed, from the queue (macros, `.`,
    /// mappings) or the terminal.
    pub fn next_key(&mut self) -> Key {
        let k = match self.queue.pop_front() {
            Some(k) => {
                self.queued += 1;
                if self.queued.is_multiple_of(2000) && self.term.interrupted() {
                    self.queue.clear();
                    self.err("Interrupted");
                    Key::Esc
                } else {
                    k
                }
            }
            None => self.read_mapped(),
        };
        self.map_mode = None;
        self.rec_keys.push(k);
        k
    }

    /// Like `next_key`, with the mappings of `mode` applied to typed keys.
    pub fn next_key_m(&mut self, mode: MapMode) -> Key {
        self.map_mode = Some(mode);
        self.next_key()
    }

    /// Puts back a key just returned by `next_key`.
    pub fn unread(&mut self, k: Key) {
        self.queue.push_front(k);
        self.rec_keys.pop();
    }

    /// Runs one complete command.
    pub fn step(&mut self) {
        self.rec_keys.clear();
        self.dot_ok = false;
        self.pending_vis = None;
        self.gkey = None;
        let visual = self.visual.is_some();
        let k = self.next_key_m(if visual {
            MapMode::Visual
        } else {
            MapMode::Normal
        });
        self.msg = None;
        let r = if visual {
            self.visual_cmd(k)
        } else {
            self.normal_cmd(k)
        };
        if let Err(e) = r {
            if !e.is_empty() {
                self.err(e);
            }
            self.queue.clear();
        }
        if self.dot_ok && self.in_dot == 0 {
            let start = self.cmd_start.min(self.rec_keys.len());
            self.dot = Some(Dot {
                reg: self.cmd_reg,
                count: self.cmd_count,
                keys: self.rec_keys[start..].to_vec(),
                visual: self.pending_vis.take(),
            });
        }
        self.dot_ok = false;
        self.mode = Mode::Normal;
        self.fix_cursor();
    }

    /// The main loop.
    pub fn run(&mut self) {
        while !self.quit {
            if self.queue.is_empty() {
                self.commit_undo();
            }
            self.step();
        }
        self.commit_undo();
    }

    /// Executes keys as if typed, to completion (`:normal`, tests).
    pub fn run_keys(&mut self, keys: Vec<Key>) {
        let saved_q = std::mem::replace(&mut self.queue, keys.into());
        let saved_ta = std::mem::take(&mut self.typeahead);
        self.no_typed += 1;
        while !self.queue.is_empty() && !self.quit {
            self.step();
        }
        if self.visual.is_some() {
            self.exit_visual();
        }
        self.no_typed -= 1;
        self.queue = saved_q;
        self.typeahead = saved_ta;
    }

    // ---- registers -----------------------------------------------------

    pub fn get_reg(&mut self, name: Option<char>) -> Option<Register> {
        let text = |s: String| {
            Some(Register {
                text: s,
                linewise: false,
                block: false,
            })
        };
        match name.unwrap_or('"') {
            '%' => text(self.buf().name()),
            ':' => text(self.last_ex.clone()),
            '.' => text(self.last_insert.clone()),
            '/' => text(self.search_pat.clone()),
            '_' => None,
            '+' | '*' => match clip_get() {
                Some(t) => Some(Register {
                    linewise: t.ends_with('\n'),
                    text: t,
                    block: false,
                }),
                None => self.regs.get(&'+').cloned(),
            },
            c => self.regs.get(&c.to_ascii_lowercase()).cloned(),
        }
        .filter(|r| !r.text.is_empty())
    }

    pub fn set_reg(
        &mut self,
        name: Option<char>,
        text: String,
        linewise: bool,
        block: bool,
        delete: bool,
    ) {
        let mut reg = Register {
            text,
            linewise,
            block,
        };
        match name {
            Some('_') => return,
            Some('+') | Some('*') => {
                clip_set(&reg.text);
                self.regs.insert('+', reg.clone());
            }
            Some(c) if c.is_ascii_uppercase() => {
                let e = self.regs.entry(c.to_ascii_lowercase()).or_default();
                if reg.linewise && !e.text.is_empty() && !e.text.ends_with('\n') {
                    e.text.push('\n');
                }
                e.text.push_str(&reg.text);
                e.linewise |= reg.linewise;
                e.block = false;
                reg = e.clone();
            }
            Some(c) => {
                self.regs.insert(c, reg.clone());
            }
            None if delete => {
                if reg.text.contains('\n') {
                    for i in (1..9u8).rev() {
                        if let Some(r) = self.regs.remove(&((b'0' + i) as char)) {
                            self.regs.insert((b'0' + i + 1) as char, r);
                        }
                    }
                    self.regs.insert('1', reg.clone());
                } else {
                    self.regs.insert('-', reg.clone());
                }
            }
            None => {
                self.regs.insert('0', reg.clone());
            }
        }
        self.regs.insert('"', reg);
    }

    // ---- marks and jumps -----------------------------------------------

    pub fn get_mark(&self, c: char) -> Option<Pos> {
        let c = if c == '`' { '\'' } else { c };
        let p = *self.buf().marks.get(&c)?;
        Some(self.buf().clamp(p, false))
    }

    pub fn push_jump(&mut self) {
        let p = self.cursor();
        let bid = self.win().buf;
        self.buf_mut().marks.insert('\'', p);
        let w = self.win_mut();
        w.jumps.truncate(w.jump_idx);
        w.jumps.retain(|&(b, q)| !(b == bid && q.line == p.line));
        w.jumps.push((bid, p));
        if w.jumps.len() > 100 {
            w.jumps.remove(0);
        }
        w.jump_idx = w.jumps.len();
    }

    fn jump_to(&mut self, bid: usize, p: Pos) {
        if !self.bufs.contains_key(&bid) {
            return;
        }
        if bid != self.win().buf {
            self.switch_buf(bid);
        }
        let p = self.buf().clamp(p, false);
        self.set_cursor(p);
    }

    pub fn jump_back(&mut self, n: usize) {
        for _ in 0..n {
            let (bid, cur) = (self.win().buf, self.cursor());
            let w = self.win_mut();
            if w.jump_idx == 0 {
                break;
            }
            if w.jump_idx == w.jumps.len() {
                w.jumps.push((bid, cur));
            }
            w.jump_idx -= 1;
            let (b, p) = w.jumps[w.jump_idx];
            self.jump_to(b, p);
        }
    }

    pub fn jump_fwd(&mut self, n: usize) {
        for _ in 0..n {
            let w = self.win_mut();
            if w.jump_idx + 1 >= w.jumps.len() {
                break;
            }
            w.jump_idx += 1;
            let (b, p) = w.jumps[w.jump_idx];
            self.jump_to(b, p);
        }
    }

    // ---- visual --------------------------------------------------------

    pub fn selection(&self) -> Option<Sel> {
        let kind = self.visual?;
        let ts = self.opts.tabstop;
        let b = self.buf();
        let a = b.clamp(self.vstart, false);
        let c = b.clamp(self.cursor(), false);
        let (s, e) = if a <= c { (a, c) } else { (c, a) };
        let span = |p: Pos| {
            let line = &b.lines[p.line];
            let v = vcol_of(line, p.col, ts);
            let end = v + b.char_at(p).map_or(1, |ch| char_width(ch, v, ts));
            // On a tab the cursor sits in its last column.
            (
                if b.char_at(p) == Some('\t') {
                    end - 1
                } else {
                    v
                },
                end,
            )
        };
        let ((al, ar), (cl, cr)) = (span(a), span(c));
        Some(Sel {
            kind,
            s,
            e,
            l: al.min(cl),
            r: ar.max(cr),
            eol: self.win().want == usize::MAX,
        })
    }

    pub fn exit_visual(&mut self) {
        if let Some(kind) = self.visual.take() {
            let (a, c) = (self.vstart, self.cursor());
            let want = self.win().want;
            self.last_visual = Some((kind, a, c, want));
            let b = self.buf_mut();
            b.marks.insert('<', a.min(c));
            b.marks.insert('>', a.max(c));
        }
    }

    // ---- search --------------------------------------------------------

    pub fn set_search(&mut self, pat: &str) -> R {
        let re = crate::vimre::translate(pat, self.opts.ignorecase, self.opts.smartcase)?;
        self.search = Some(re);
        self.search_pat = pat.to_string();
        self.hl_on = true;
        Ok(())
    }

    pub fn do_search(&mut self, fwd: bool, count: usize, from: Pos) -> R<Pos> {
        let re = self
            .search
            .clone()
            .ok_or("E35: No previous regular expression")?;
        let mut p = from;
        let mut wrapped = false;
        for _ in 0..count.max(1) {
            match find_next(self.buf(), &re, p, fwd, self.opts.wrapscan) {
                Some((q, w)) => {
                    p = q;
                    wrapped |= w;
                }
                None => return Err(format!("E486: Pattern not found: {}", self.search_pat)),
            }
        }
        self.hl_on = true;
        if wrapped {
            self.info(if fwd {
                "search hit BOTTOM, continuing at TOP"
            } else {
                "search hit TOP, continuing at BOTTOM"
            });
        }
        Ok(p)
    }

    // ---- buffers -------------------------------------------------------

    pub fn new_buf(&mut self) -> usize {
        let id = self.next_buf;
        self.next_buf += 1;
        self.bufs.insert(id, Buffer::new(id));
        id
    }

    /// Finds or loads the buffer for `path`.
    pub fn open_file(&mut self, path: &Path) -> R<usize> {
        let abs = absolute(path);
        if let Some(b) = self
            .bufs
            .values()
            .find(|b| b.path.as_deref().map(absolute).as_ref() == Some(&abs))
        {
            return Ok(b.id);
        }
        if path.is_dir() {
            return Err(format!("\"{}\" is a directory", path.display()));
        }
        let mut b = Buffer::new(self.next_buf);
        let existed = b
            .load(path)
            .map_err(|e| format!("E484: Can't open file {}: {e}", path.display()))?;
        b.path = Some(path.to_path_buf());
        b.lang = syntax::detect(path, &b.lines[0]);
        let bytes: usize = b.lines.iter().map(|l| l.len() + 1).sum::<usize>() - usize::from(!b.eol);
        self.info(if existed {
            format!(
                "\"{}\" {}{}L, {}B",
                path.display(),
                if b.readonly { "[readonly] " } else { "" },
                b.lines.len(),
                bytes
            )
        } else {
            format!("\"{}\" [New]", path.display())
        });
        let id = b.id;
        self.next_buf += 1;
        self.bufs.insert(id, b);
        Ok(id)
    }

    /// Fails when leaving the current buffer would hide unsaved changes.
    pub fn check_abandon(&self, bang: bool) -> R {
        let b = self.buf();
        let elsewhere = self
            .wins
            .iter()
            .any(|(id, w)| *id != self.cur_win && w.buf == b.id);
        if bang || self.opts.hidden || elsewhere || !b.modified() {
            Ok(())
        } else {
            Err("E37: No write since last change (add ! to override)".into())
        }
    }

    pub fn switch_buf(&mut self, id: usize) {
        let old = self.win().buf;
        if old == id || !self.bufs.contains_key(&id) {
            return;
        }
        let cur = self.cursor();
        if let Some(b) = self.bufs.get_mut(&old) {
            b.last_cursor = cur;
        }
        let p = self.bufs[&id].last_cursor;
        let w = self.win_mut();
        w.alt = Some(old);
        w.buf = id;
        w.left = 0;
        let p = self.bufs[&id].clamp(p, false);
        self.set_cursor(p);
        let w = self.win_mut();
        w.top = p.line.saturating_sub(w.th / 2);
        self.drop_if_pristine(old);
    }

    /// Forgets an untouched, unnamed, empty buffer nobody shows.
    fn drop_if_pristine(&mut self, id: usize) {
        let pristine = self.bufs.get(&id).is_some_and(|b| {
            b.path.is_none()
                && b.scratch.is_none()
                && !b.modified()
                && b.lines.len() == 1
                && b.lines[0].is_empty()
        });
        if pristine && !self.wins.values().any(|w| w.buf == id) {
            self.bufs.remove(&id);
            for w in self.wins.values_mut() {
                if w.alt == Some(id) {
                    w.alt = None;
                }
            }
        }
    }

    /// Removes a buffer; windows showing it move to another one.
    pub fn delete_buf(&mut self, id: usize) {
        let other = self.bufs.keys().copied().find(|&b| b != id);
        let other = match other {
            Some(o) => o,
            None => self.new_buf(),
        };
        let cur_win = self.cur_win;
        let wins: Vec<usize> = self
            .wins
            .iter()
            .filter(|(_, w)| w.buf == id)
            .map(|(i, _)| *i)
            .collect();
        for w in wins {
            self.cur_win = w;
            let target = self
                .win()
                .alt
                .filter(|a| *a != id && self.bufs.contains_key(a))
                .unwrap_or(other);
            self.switch_buf(target);
        }
        self.cur_win = cur_win;
        self.bufs.remove(&id);
        for w in self.wins.values_mut() {
            if w.alt == Some(id) {
                w.alt = None;
            }
            w.jumps.retain(|j| j.0 != id);
            w.jump_idx = w.jump_idx.min(w.jumps.len());
        }
    }

    // ---- windows -------------------------------------------------------

    pub fn layout_rects(&mut self) {
        let area = Rect {
            x: 0,
            y: 0,
            w: self.term.w,
            h: self.term.h.saturating_sub(1),
        };
        let mut out = Vec::new();
        self.layout.place(area, &mut out);
        let status = self.opts.laststatus >= 2 || out.len() > 1;
        for (id, r) in out {
            if let Some(w) = self.wins.get_mut(&id) {
                w.rect = r;
                w.status = status;
                w.th = r.h.saturating_sub(usize::from(status));
            }
        }
    }

    pub fn window_order(&self) -> Vec<usize> {
        let mut v = Vec::new();
        self.layout.leaves(&mut v);
        v
    }

    /// Splits the current window; the new one (above or left) is current.
    pub fn split(&mut self, side: bool) {
        let id = self.next_win;
        self.next_win += 1;
        let w = self.win().clone();
        self.wins.insert(id, w);
        self.layout.split(self.cur_win, id, side);
        self.cur_win = id;
        self.layout_rects();
    }

    pub fn close_window(&mut self) -> R {
        if self.wins.len() <= 1 {
            return Err("E444: Cannot close last window".into());
        }
        let order = self.window_order();
        let i = order.iter().position(|&w| w == self.cur_win).unwrap_or(0);
        let cur = self.cursor();
        self.buf_mut().last_cursor = cur;
        self.layout.remove(self.cur_win);
        self.wins.remove(&self.cur_win);
        let order = self.window_order();
        self.cur_win = order[i.min(order.len() - 1)];
        self.layout_rects();
        Ok(())
    }

    pub fn only_window(&mut self) {
        let cur = self.cur_win;
        self.wins.retain(|id, _| *id == cur);
        self.layout = Layout::Leaf(cur);
        self.layout_rects();
    }

    /// Moves to the window in a direction (`h` `j` `k` `l`).
    pub fn win_dir(&mut self, dir: char) -> R {
        self.layout_rects();
        let w = self.win();
        let (r, (cx, cy)) = (w.rect, w.scr);
        let (cx, cy) = (
            cx.clamp(r.x, r.x + r.w.saturating_sub(1)),
            cy.clamp(r.y, r.y + r.h.saturating_sub(1)),
        );
        let point = match dir {
            'h' if r.x >= 2 => (r.x - 2, cy),
            'l' => (r.x + r.w + 1, cy),
            'k' if r.y >= 1 => (cx, r.y - 1),
            'j' => (cx, r.y + r.h),
            // No window that way: nothing to do.
            _ => return Ok(()),
        };
        let hit = self.wins.iter().find(|(_, w)| {
            let r = w.rect;
            point.0 >= r.x && point.0 < r.x + r.w && point.1 >= r.y && point.1 < r.y + r.h
        });
        match hit {
            Some((id, _)) => {
                self.cur_win = *id;
                Ok(())
            }
            None => Ok(()),
        }
    }

    // ---- shell ---------------------------------------------------------

    /// Runs a command with the terminal handed over to it.
    pub fn shell_interactive(&mut self, cmd: &str, input: Option<&[u8]>) {
        if self.term.is_headless() {
            return;
        }
        use oscall::process::unix::signals;
        self.term.leave();
        let _ = signals::ignore_signal(signals::SIGINT);
        let mut c = shell_command(cmd);
        if input.is_some() {
            c.stdin(Stdio::piped());
        }
        let status = c.spawn().and_then(|mut child| {
            if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
                let _ = stdin.write_all(data);
            }
            child.wait()
        });
        let _ = signals::default_signal(signals::SIGINT);
        let note = match status {
            Ok(s) if s.success() => String::new(),
            Ok(s) => format!("\r\nshell returned {}\r\n", s.code().unwrap_or(-1)),
            Err(e) => format!("\r\ncannot run command: {e}\r\n"),
        };
        self.term
            .wait_enter(&format!("{note}\r\nPress ENTER to continue"));
        self.term.enter();
    }

    /// Runs a command with `input` on its stdin and returns its output.
    pub fn shell_capture(&mut self, cmd: &str, input: &str) -> R<String> {
        let mut child = shell_command(cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("E485: Can't run command: {e}"))?;
        let stdin = child.stdin.take();
        let data = input.to_string();
        let writer = std::thread::spawn(move || {
            if let Some(mut s) = stdin {
                let _ = s.write_all(data.as_bytes());
            }
        });
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let _ = writer.join();
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        let errs = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() && text.is_empty() {
            return Err(format!(
                "shell returned {}: {}",
                out.status.code().unwrap_or(-1),
                errs.trim()
            ));
        }
        text.push_str(&errs);
        Ok(text)
    }

    pub fn suspend(&mut self) {
        if self.term.is_headless() {
            return;
        }
        use oscall::process::unix::signals;
        self.term.leave();
        let _ = signals::raise(signals::SIGTSTP);
        self.term.enter();
    }

    // ---- messages ------------------------------------------------------

    /// Output of a command: collected under `:global`, otherwise shown.
    pub fn emit(&mut self, lines: Vec<String>) {
        match &mut self.gout {
            Some(g) => g.extend(lines),
            None => self.pager(lines),
        }
    }

    /// Shows lines of output, pausing when they do not fit the last line.
    pub fn pager(&mut self, lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        let w = self.term.w.max(20);
        if lines.len() == 1 && lines[0].chars().count() + 12 < w {
            self.info(lines.into_iter().next().unwrap_or_default());
            return;
        }
        if self.no_typed > 0 || self.term.is_headless() {
            self.info(lines.join("\n"));
            return;
        }
        // Wrap long lines so nothing is cut off.
        let mut rows: Vec<String> = Vec::new();
        for l in &lines {
            let cs: Vec<char> = l.chars().map(|c| if c == '\t' { ' ' } else { c }).collect();
            if cs.is_empty() {
                rows.push(String::new());
            }
            for chunk in cs.chunks(w - 1) {
                rows.push(chunk.iter().collect());
            }
        }
        let mut i = 0;
        loop {
            let page = self.term.h.saturating_sub(1).max(1);
            let end = (i + page).min(rows.len());
            let more = end < rows.len();
            let prompt = if more {
                "-- More --"
            } else {
                "Press ENTER or type command to continue"
            };
            self.overlay = Some((rows[i..end].to_vec(), prompt.to_string()));
            let k = self.read_typed(None).unwrap_or(Key::Esc);
            self.overlay = None;
            if !more {
                if k == Key::Char(':') {
                    self.typeahead.push_front(k);
                }
                break;
            }
            match k {
                Key::Char('q') | Key::Esc | Key::Ctrl('c') => break,
                Key::Char('j') | Key::Enter | Key::Down => i += 1,
                _ => i = end,
            }
        }
    }

    pub fn file_info(&mut self) {
        let b = self.buf();
        let n = b.lines.len();
        let line = self.cursor().line + 1;
        let msg = format!(
            "\"{}\"{}{} {} line{} --{}%--",
            b.name(),
            if b.modified() { " [Modified]" } else { "" },
            if b.readonly { " [readonly]" } else { "" },
            n,
            if n == 1 { "" } else { "s" },
            line * 100 / n
        );
        self.info(msg);
    }

    // ---- rendering -----------------------------------------------------

    pub fn render(&mut self) {
        let (w, h) = (self.term.w, self.term.h);
        if w < 4 || h < 2 {
            return;
        }
        self.layout_rects();
        self.term.begin();
        let mut cursor = None;
        let ids: Vec<usize> = self.wins.keys().copied().collect();
        for id in ids {
            let c = self.draw_window(id);
            if id == self.cur_win {
                cursor = c;
            }
        }
        if let Some(c) = self.draw_bottom() {
            cursor = Some(c);
        }
        if let Some((lines, prompt)) = &self.overlay {
            let n = lines.len().min(h - 1);
            let y0 = h - 1 - n;
            for (i, l) in lines.iter().take(n).enumerate() {
                self.term.fill_row(0, w, y0 + i, ' ', Style::NONE);
                self.term.put_str(0, y0 + i, l, Style::NONE, w);
            }
            self.term.fill_row(0, w, h - 1, ' ', Style::NONE);
            let x = self
                .term
                .put_str(0, h - 1, prompt, Style::fg(10).with(BOLD), w);
            cursor = Some((x.min(w - 1), h - 1));
        }
        let shape = match (self.cmd.is_some() || self.overlay.is_some(), self.mode) {
            (true, _) | (_, Mode::Insert) => CursorShape::Bar,
            (_, Mode::Replace) => CursorShape::Underline,
            _ => CursorShape::Block,
        };
        self.term.flush(cursor, shape);
    }

    fn draw_window(&mut self, id: usize) -> Option<(usize, usize)> {
        let is_cur = id == self.cur_win;
        let insertish = self.mode != Mode::Normal;
        let sel = if is_cur { self.selection() } else { None };
        let re = match (&self.inc_re, &self.search) {
            (Some(r), _) => Some(r.clone()),
            (None, Some(r)) if self.opts.hlsearch && self.hl_on => Some(r.clone()),
            _ => None,
        };
        let Editor {
            term,
            bufs,
            wins,
            opts,
            ..
        } = self;
        let win = wins.get_mut(&id)?;
        let buf = bufs.get_mut(&win.buf)?;
        let r = win.rect;
        if r.w == 0 || r.h == 0 {
            return None;
        }
        win.cursor = buf.clamp(win.cursor, is_cur && insertish);
        let th = win.th;
        let nl = buf.lines.len();
        let ts = opts.tabstop.max(1);
        let numw = if opts.number || opts.relativenumber {
            nl.to_string().len().max(3) + 1
        } else {
            0
        };
        let numw = numw.min(r.w.saturating_sub(1));
        let tw = (r.w - numw).max(1);
        let cur = win.cursor;

        // Scroll so the cursor is visible.
        let mut skip = 0;
        if th > 0 {
            let so = opts.scrolloff.min(th.saturating_sub(1) / 2);
            win.top = win.top.min(nl - 1);
            if cur.line < win.top + so {
                win.top = cur.line.saturating_sub(so);
            }
            let bot = (cur.line + so).min(nl - 1);
            if bot >= win.top + th {
                win.top = bot + 1 - th;
            }
            if opts.wrap {
                win.left = 0;
                let rows = |l: usize| rows_and_cursor(&buf.lines[l], None, ts, tw).0;
                for target in [bot, cur.line] {
                    let mut sum: usize = (win.top..=target).map(rows).sum();
                    while sum > th && win.top < cur.line {
                        sum -= rows(win.top);
                        win.top += 1;
                    }
                    if sum <= th {
                        break;
                    }
                }
                if win.top == cur.line {
                    let crow = rows_and_cursor(&buf.lines[cur.line], Some(cur.col), ts, tw).1;
                    if crow >= th {
                        skip = crow + 1 - th;
                    }
                }
            } else {
                let line = &buf.lines[cur.line];
                let v0 = vcol_of(line, cur.col, ts);
                let cw = buf.char_at(cur).map_or(1, |c| char_width(c, v0, ts));
                let v1 = if insertish { v0 } else { v0 + cw - 1 };
                if v0 < win.left {
                    win.left = v0;
                }
                if v1 >= win.left + tw {
                    win.left = v1 + 1 - tw;
                }
            }
        }

        let lang = if opts.syntax { buf.lang } else { None };
        if let Some(lang) = lang {
            let want = win.top.min(nl - 1);
            while buf.hl_cache.len() <= want {
                let i = buf.hl_cache.len();
                let st = if i == 0 {
                    syntax::State::Normal
                } else {
                    syntax::highlight(lang, &buf.lines[i - 1], buf.hl_cache[i - 1], None)
                };
                buf.hl_cache.push(st);
            }
        }

        let mut hlbuf: Vec<Hl> = Vec::new();
        let mut cursor_xy = None;
        let mut y = 0;
        let mut line = win.top;
        let limit = if opts.wrap {
            tw * (th + skip + 1)
        } else {
            win.left + tw
        };
        while y < th {
            let sy = r.y + y;
            if line >= nl {
                term.put(r.x, sy, '~', NONTEXT);
                y += 1;
                line += 1;
                continue;
            }
            let text = &buf.lines[line];
            hlbuf.clear();
            if let Some(lang) = lang {
                let st = buf.hl_cache[line];
                let end = syntax::highlight(lang, text, st, Some(&mut hlbuf));
                if buf.hl_cache.len() == line + 1 {
                    buf.hl_cache.push(end);
                }
            }
            let mut cells = layout_cells(text, ts, opts.list, &hlbuf, limit);
            if let Some(re) = &re {
                for m in re.find_iter(text) {
                    for c in cells
                        .iter_mut()
                        .filter(|c| c.byte >= m.start() && c.byte < m.end())
                    {
                        c.style = SEARCH;
                    }
                }
            }
            // Visual selection.
            let mut sel_eol = false;
            if let Some(s) = &sel
                && line >= s.s.line
                && line <= s.e.line
            {
                match s.kind {
                    VKind::Line => {
                        cells.iter_mut().for_each(|c| c.style.attr |= REVERSE);
                        sel_eol = true;
                    }
                    VKind::Char => {
                        let a = if line == s.s.line { s.s.col } else { 0 };
                        let z = if line == s.e.line {
                            s.e.col
                        } else {
                            usize::MAX
                        };
                        cells
                            .iter_mut()
                            .filter(|c| c.byte >= a && c.byte <= z)
                            .for_each(|c| c.style.attr |= REVERSE);
                        sel_eol = line < s.e.line || text.is_empty();
                    }
                    VKind::Block => {
                        let rr = if s.eol { usize::MAX } else { s.r };
                        cells
                            .iter_mut()
                            .filter(|c| c.vcol >= s.l && c.vcol < rr)
                            .for_each(|c| c.style.attr |= REVERSE);
                    }
                }
            }
            let cur_idx = if line == cur.line {
                if cur.col >= text.len() {
                    Some(cells.len())
                } else if insertish {
                    cells.iter().position(|c| c.byte == cur.col)
                } else {
                    cells.iter().rposition(|c| c.byte == cur.col)
                }
            } else {
                None
            };
            let eol_cell = if sel_eol {
                Some((' ', Style::attr(REVERSE)))
            } else if opts.list {
                Some(('$', NONTEXT))
            } else {
                None
            };
            let x0 = r.x + numw;
            let line_skip = if line == win.top { skip } else { 0 };

            if numw > 0 && line_skip == 0 {
                let (num, style) = if opts.relativenumber && line != cur.line {
                    (line.abs_diff(cur.line), LINENR)
                } else if opts.relativenumber && !opts.number {
                    (0, LINENR)
                } else {
                    (
                        line + 1,
                        if opts.relativenumber {
                            LINENR.with(BOLD)
                        } else {
                            LINENR
                        },
                    )
                };
                let s = format!("{:>width$} ", num, width = numw - 1);
                term.put_str(r.x, sy, &s, style, r.x + numw);
            }

            if opts.wrap {
                let (mut x, mut row) = (0usize, 0usize);
                let place = |row: usize, x: usize| -> Option<(usize, usize)> {
                    let ry = (y + row).checked_sub(line_skip)?;
                    (row >= line_skip && ry < th).then_some((x0 + x, r.y + ry))
                };
                for (i, c) in cells.iter().enumerate() {
                    if x + c.w > tw {
                        row += 1;
                        x = 0;
                    }
                    if let Some((sx, py)) = place(row, x) {
                        term.put(sx, py, c.ch, c.style);
                        if c.comb != '\0' {
                            term.put_comb(sx, py, c.comb);
                        }
                        if cur_idx == Some(i) {
                            cursor_xy = Some((sx, py));
                        }
                    }
                    x += c.w;
                }
                if x >= tw && (eol_cell.is_some() || cur_idx == Some(cells.len())) {
                    row += 1;
                    x = 0;
                }
                if let Some((sx, py)) = place(row, x) {
                    if let Some((ch, st)) = eol_cell {
                        term.put(sx, py, ch, st);
                    }
                    if cur_idx == Some(cells.len()) {
                        cursor_xy = Some((sx, py));
                    }
                }
                y += (row + 1).saturating_sub(line_skip).max(1);
            } else {
                let left = win.left;
                for (i, c) in cells.iter().enumerate() {
                    if c.vcol < left {
                        continue;
                    }
                    let x = c.vcol - left;
                    if x + c.w > tw {
                        break;
                    }
                    term.put(x0 + x, sy, c.ch, c.style);
                    if c.comb != '\0' {
                        term.put_comb(x0 + x, sy, c.comb);
                    }
                    if cur_idx == Some(i) {
                        cursor_xy = Some((x0 + x, sy));
                    }
                }
                let total = cells.last().map_or(0, |c| c.vcol + c.w);
                if total >= left && total - left < tw {
                    if let Some((ch, st)) = eol_cell {
                        term.put(x0 + total - left, sy, ch, st);
                    }
                    if cur_idx == Some(cells.len()) {
                        cursor_xy = Some((x0 + total - left, sy));
                    }
                }
                y += 1;
            }
            line += 1;
        }

        // Status line.
        if win.status {
            let sy = r.y + r.h - 1;
            let st = if is_cur {
                Style::attr(REVERSE | BOLD)
            } else {
                Style::attr(REVERSE)
            };
            term.fill_row(r.x, r.x + r.w, sy, ' ', st);
            let mut left = format!(" {}", buf.name());
            if buf.modified() {
                left.push_str(" [+]");
            }
            if buf.readonly {
                left.push_str(" [RO]");
            }
            let end = term.put_str(r.x, sy, &left, st, r.x + r.w);
            if opts.ruler {
                let right = ruler_text(buf, cur, win.top, th, ts);
                let rw = right.chars().count() + 1;
                if end + rw + 1 < r.x + r.w {
                    term.put_str(r.x + r.w - rw, sy, &right, st, r.x + r.w);
                }
            }
        }
        if r.x > 0 {
            for yy in r.y..r.y + r.h {
                term.put(r.x - 1, yy, '│', Style::NONE);
            }
        }
        let c = cursor_xy.unwrap_or((r.x + numw, r.y));
        win.scr = c;
        (th > 0).then_some(c)
    }

    /// Draws the command/message line; returns the cursor when it is there.
    fn draw_bottom(&mut self) -> Option<(usize, usize)> {
        let (w, y) = (self.term.w, self.term.h - 1);
        if let Some(c) = &self.cmd {
            // Keep the cursor in view on long command lines.
            let avail = w.saturating_sub(2).max(1);
            let start = c.pos.saturating_sub(avail - 1);
            let shown: String = c.text[start..]
                .iter()
                .map(|&ch| if (ch as u32) < 0x20 { '?' } else { ch })
                .collect();
            self.term.put(0, y, c.prompt, Style::NONE);
            self.term.put_str(1, y, &shown, Style::NONE, w);
            let x: usize = c.text[start..c.pos]
                .iter()
                .map(|&ch| term::char_cells(ch).max(1))
                .sum();
            return Some(((1 + x).min(w - 1), y));
        }
        let mut right_edge = w;
        if self.opts.ruler && !self.win().status && w > 40 {
            let win = self.win();
            let text = ruler_text(
                self.buf(),
                win.cursor,
                win.top,
                win.th,
                self.opts.tabstop.max(1),
            );
            right_edge = w - 18;
            self.term.put_str(right_edge, y, &text, Style::NONE, w);
        }
        if self.opts.showcmd
            && self.mode == Mode::Normal
            && !self.rec_keys.is_empty()
            && right_edge > 30
        {
            let s = show_keys(&self.rec_keys);
            let tail: String = s
                .chars()
                .rev()
                .take(10)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            right_edge -= 11;
            self.term
                .put_str(right_edge, y, &tail, Style::NONE, right_edge + 10);
        }
        if let Some((m, is_err)) = &self.msg {
            let first = m.lines().next().unwrap_or("");
            let style = if *is_err { ERRMSG } else { Style::NONE };
            self.term
                .put_str(0, y, first, style, right_edge.saturating_sub(1));
        } else {
            let mut label = String::new();
            if self.opts.showmode {
                label.push_str(match (self.mode, self.visual) {
                    (Mode::Insert, _) => "-- INSERT --",
                    (Mode::Replace, _) => "-- REPLACE --",
                    (_, Some(VKind::Char)) => "-- VISUAL --",
                    (_, Some(VKind::Line)) => "-- VISUAL LINE --",
                    (_, Some(VKind::Block)) => "-- VISUAL BLOCK --",
                    _ => "",
                });
            }
            if let Some((r, _)) = &self.macro_rec {
                label.push_str(&format!(
                    "{}recording @{r}",
                    if label.is_empty() { "" } else { " " }
                ));
            }
            self.term.put_str(
                0,
                y,
                &label,
                Style::attr(BOLD),
                right_edge.saturating_sub(1),
            );
        }
        None
    }
}

fn ruler_text(buf: &Buffer, cur: Pos, top: usize, th: usize, ts: usize) -> String {
    let nl = buf.lines.len();
    let line = &buf.lines[cur.line.min(nl - 1)];
    let col = cur.col.min(line.len());
    let v = vcol_of(line, col, ts);
    let chars = line[..col].chars().count();
    let pos = if line.is_empty() {
        format!("{},0-1", cur.line + 1)
    } else if v == chars {
        format!("{},{}", cur.line + 1, chars + 1)
    } else {
        format!("{},{}-{}", cur.line + 1, chars + 1, v + 1)
    };
    let pct = if top == 0 && top + th >= nl {
        "All".to_string()
    } else if top == 0 {
        "Top".to_string()
    } else if top + th >= nl {
        "Bot".to_string()
    } else {
        format!("{}%", top * 100 / (nl - th.min(nl - 1)).max(1))
    };
    format!("{pos:<13} {pct}")
}

/// Used by `j`/`k` and friends: the byte column for a wanted display column.
pub fn want_col(line: &str, want: usize, ts: usize) -> usize {
    if want == usize::MAX {
        line.len()
    } else {
        col_at_vcol(line, want, ts)
    }
}
