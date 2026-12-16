//! Terminal layer: raw mode, input decoding and a cell-diffing renderer.
//!
//! Everything here is built on `oscall` (termios, poll, signals) plus plain
//! escape sequences. Mouse reporting is never requested; on entry it is
//! explicitly switched off in case a previous program left it enabled.

use crate::buffer::{cluster_width, clusters};
use crate::key::Key;
use intl::unicode::{GeneralCategory as Gc, east_asian_width, general_category};
use oscall::event::{self, Interest};
use oscall::io::unix::termios::{self, Termios};
use oscall::process::unix::signals;
use oscall::{BorrowedHandle, ErrorKind, OwnedHandle};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

pub const BOLD: u8 = 1;
pub const UNDERLINE: u8 = 2;
pub const REVERSE: u8 = 4;
pub const DIM: u8 = 8;
pub const ITALIC: u8 = 16;

/// Colours are indices into the terminal's palette (0-15 are the ANSI
/// colours, so the user's terminal theme applies).
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Style {
    pub fg: Option<u8>,
    pub bg: Option<u8>,
    pub attr: u8,
}

impl Style {
    pub const NONE: Style = Style {
        fg: None,
        bg: None,
        attr: 0,
    };
    pub const fn fg(c: u8) -> Style {
        Style {
            fg: Some(c),
            bg: None,
            attr: 0,
        }
    }
    pub const fn attr(a: u8) -> Style {
        Style {
            fg: None,
            bg: None,
            attr: a,
        }
    }
    pub const fn with(mut self, a: u8) -> Style {
        self.attr |= a;
        self
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Cell {
    /// `'\0'` marks a cell covered by the character to its left.
    ch: char,
    /// The rest of the grapheme cluster: combining marks, joiners.
    ext: Option<Box<str>>,
    style: Style,
}

const BLANK: Cell = Cell {
    ch: ' ',
    ext: None,
    style: Style::NONE,
};

pub enum Input {
    Key(Key),
    Paste(String),
    Resize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
    Underline,
}

#[derive(PartialEq)]
enum Fill {
    Data,
    Timeout,
    Resize,
}

/// Alternate screen, mouse reporting off, bracketed paste on, autowrap off.
const ENTER: &str =
    "\x1b[?1049h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004h\x1b[?7l\x1b[2J";
const LEAVE: &str = "\x1b[0m\x1b[?7h\x1b[?2004l\x1b[0 q\x1b[?25h\x1b[?1049l";

/// How long to wait for the rest of an escape sequence before deciding a
/// lone ESC byte was the Escape key.
const ESC_WAIT: Duration = Duration::from_millis(30);

static WINCH_FD: AtomicI32 = AtomicI32::new(-1);
static RESTORE: Mutex<Option<(i32, Termios)>> = Mutex::new(None);

extern "C" fn on_winch(_: i32) {
    let fd = WINCH_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        // SAFETY: the pipe lives as long as the process; write is a plain
        // system call.
        let h = unsafe { BorrowedHandle::borrow_raw(fd) };
        let _ = oscall::io::write(h, &[1]);
    }
}

/// Puts the terminal back in its original state. Safe to call at any time,
/// including from a panic hook.
pub fn emergency_restore() {
    if let Ok(mut g) = RESTORE.lock()
        && let Some((fd, saved)) = g.take()
    {
        // SAFETY: the tty stays open for the life of the process.
        let h = unsafe { BorrowedHandle::borrow_raw(fd) };
        let _ = oscall::io::write(h, LEAVE.as_bytes());
        let _ = termios::tcsetattr(h, termios::TCSANOW, &saved);
    }
}

pub struct Term {
    /// `None` when running headless (tests).
    tty: Option<File>,
    saved: Option<Termios>,
    pipe_r: Option<OwnedHandle>,
    _pipe_w: Option<OwnedHandle>,
    inbuf: VecDeque<u8>,
    pending: VecDeque<Input>,
    pub w: usize,
    pub h: usize,
    cells: Vec<Cell>,
    prev: Vec<Cell>,
    force: bool,
    shape: Option<CursorShape>,
}

/// Splits a cluster into the character that gets the cell and the rest.
/// A cluster that starts with a combining mark is given a space to sit on.
pub fn split_cluster(g: &str) -> (char, &str) {
    match g.chars().next() {
        Some(c) if char_cells(c) > 0 || (c as u32) < 0x20 => (c, &g[c.len_utf8()..]),
        _ => (' ', g),
    }
}

/// Number of screen cells `c` takes: 0 for combining marks and invisible
/// format characters, 2 for East Asian wide characters, else 1.
pub fn char_cells(c: char) -> usize {
    if c.is_ascii() {
        return 1;
    }
    match general_category(c) {
        Gc::NonspacingMark | Gc::EnclosingMark => 0,
        // Format characters are invisible, except the Arabic and Syriac
        // number and verse signs, which draw a glyph.
        Gc::Format => match c as u32 {
            0x600..=0x605 | 0x6DD | 0x70F | 0x890 | 0x891 | 0x8E2 | 0x110BD | 0x110CD => 1,
            _ => 0,
        },
        // Hangul medial vowels and final consonants join the leading one.
        _ if matches!(c as u32, 0x1160..=0x11FF | 0xD7B0..=0xD7FF) => 0,
        _ if east_asian_width(c).is_wide() => 2,
        _ => 1,
    }
}

impl Term {
    pub fn new() -> std::io::Result<Term> {
        let tty = File::options().read(true).write(true).open("/dev/tty")?;
        let (pipe_r, pipe_w) = oscall::io::pipe()?;
        oscall::io::set_nonblocking(&pipe_r, true)?;
        oscall::io::set_nonblocking(&pipe_w, true)?;
        WINCH_FD.store(pipe_w.as_raw(), Ordering::Relaxed);
        // SAFETY: the handler only performs a write system call.
        unsafe {
            signals::set_signal_handler(
                signals::SIGWINCH,
                on_winch,
                signals::HandlerFlags::RESTART,
            )?;
        }
        let mut t = Term {
            tty: Some(tty),
            saved: None,
            pipe_r: Some(pipe_r),
            _pipe_w: Some(pipe_w),
            inbuf: VecDeque::new(),
            pending: VecDeque::new(),
            w: 80,
            h: 24,
            cells: Vec::new(),
            prev: Vec::new(),
            force: true,
            shape: None,
        };
        t.update_size();
        Ok(t)
    }

    /// A terminal that draws into memory only and never has input.
    #[cfg(test)]
    pub fn headless(w: usize, h: usize) -> Term {
        Term {
            tty: None,
            saved: None,
            pipe_r: None,
            _pipe_w: None,
            inbuf: VecDeque::new(),
            pending: VecDeque::new(),
            w,
            h,
            cells: vec![BLANK; w * h],
            prev: vec![BLANK; w * h],
            force: true,
            shape: None,
        }
    }

    pub fn is_headless(&self) -> bool {
        self.tty.is_none()
    }

    /// The text of one screen row of the current frame.
    #[cfg(test)]
    pub fn row_text(&self, y: usize) -> String {
        let mut out = String::new();
        for c in &self.cells[y * self.w..(y + 1) * self.w] {
            if c.ch != '\0' {
                out.push(c.ch);
                out.push_str(c.ext.as_deref().unwrap_or(""));
            }
        }
        out
    }

    fn write(&mut self, data: &[u8]) {
        if let Some(t) = &mut self.tty {
            let _ = t.write_all(data);
            let _ = t.flush();
        }
    }

    fn update_size(&mut self) {
        let Some(tty) = &self.tty else { return };
        if let Ok(sz) = oscall::io::terminal_size(tty)
            && sz.columns() > 0
            && sz.rows() > 0
        {
            self.w = sz.columns() as usize;
            self.h = sz.rows() as usize;
        }
        self.cells = vec![BLANK; self.w * self.h];
        self.prev = vec![BLANK; self.w * self.h];
        self.force = true;
    }

    /// Switches to raw mode and the alternate screen.
    pub fn enter(&mut self) {
        let Some(tty) = &self.tty else { return };
        if self.saved.is_none()
            && let Ok(saved) = termios::tcgetattr(tty)
        {
            let mut raw = saved;
            termios::cfmakeraw(&mut raw);
            raw.c_cc[termios::VMIN] = 1;
            raw.c_cc[termios::VTIME] = 0;
            let _ = termios::tcsetattr(tty, termios::TCSADRAIN, &raw);
            self.saved = Some(saved);
            if let Ok(mut g) = RESTORE.lock() {
                *g = Some((oscall::AsHandle::as_handle(tty).as_raw(), saved));
            }
        }
        self.write(ENTER.as_bytes());
        self.shape = None;
        self.update_size();
    }

    /// Restores the terminal (used on exit, suspend and for `:!`).
    pub fn leave(&mut self) {
        self.write(LEAVE.as_bytes());
        if let Some(saved) = self.saved.take()
            && let Some(tty) = &self.tty
        {
            let _ = termios::tcsetattr(tty, termios::TCSADRAIN, &saved);
        }
        if let Ok(mut g) = RESTORE.lock() {
            *g = None;
        }
    }

    /// In cooked mode: waits for the user to press Enter.
    pub fn wait_enter(&mut self, prompt: &str) {
        self.write(prompt.as_bytes());
        let Some(tty) = &self.tty else { return };
        let mut b = [0u8; 64];
        loop {
            match oscall::io::read(tty, &mut b) {
                Ok(0) => break,
                Ok(n) if b[..n].contains(&b'\n') || b[..n].contains(&b'\r') => break,
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        self.inbuf.clear();
    }

    pub fn force_redraw(&mut self) {
        self.force = true;
    }

    fn fatal(&mut self) -> ! {
        self.leave();
        eprintln!("rsvi: lost the terminal");
        std::process::exit(1)
    }

    fn fill(&mut self, timeout: Option<Duration>) -> Fill {
        loop {
            let (Some(tty), Some(pipe_r)) = (&self.tty, &self.pipe_r) else {
                return Fill::Timeout;
            };
            let (tr, pr) = {
                let mut entries = [
                    event::unix::poll_entry(tty, Interest::READABLE),
                    event::unix::poll_entry(pipe_r, Interest::READABLE),
                ];
                match event::poll(&mut entries, timeout) {
                    Ok(0) => return Fill::Timeout,
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => self.fatal(),
                }
                (entries[0].readiness(), entries[1].readiness())
            };
            if pr.is_readable() {
                let mut b = [0u8; 64];
                while matches!(oscall::io::read(pipe_r, &mut b), Ok(n) if n > 0) {}
                self.update_size();
                self.pending.push_back(Input::Resize);
                return Fill::Resize;
            }
            if tr.is_readable() {
                let mut b = [0u8; 4096];
                match oscall::io::read(tty, &mut b) {
                    Ok(0) => self.fatal(),
                    Ok(n) => {
                        self.inbuf.extend(&b[..n]);
                        return Fill::Data;
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => self.fatal(),
                }
            }
        }
    }

    /// Makes sure `n` bytes are buffered, waiting briefly for a sequence in
    /// flight.
    fn need(&mut self, n: usize, wait: Duration) -> bool {
        while self.inbuf.len() < n {
            if self.fill(Some(wait)) == Fill::Timeout {
                return false;
            }
        }
        true
    }

    /// True when input is already waiting (no blocking).
    pub fn has_input(&mut self) -> bool {
        if !self.pending.is_empty() || !self.inbuf.is_empty() {
            return true;
        }
        self.fill(Some(Duration::ZERO)) != Fill::Timeout
    }

    /// Checks, without blocking, whether the user typed Ctrl-C. Used to
    /// break out of long-running macros.
    pub fn interrupted(&mut self) -> bool {
        self.fill(Some(Duration::ZERO));
        if let Some(i) = self.inbuf.iter().position(|&b| b == 3) {
            self.inbuf.drain(..=i);
            return true;
        }
        false
    }

    /// Next input event; `None` when `timeout` expires first.
    pub fn read(&mut self, timeout: Option<Duration>) -> Option<Input> {
        loop {
            if let Some(i) = self.pending.pop_front() {
                return Some(i);
            }
            if self.inbuf.is_empty() {
                match self.fill(timeout) {
                    Fill::Timeout => return None,
                    Fill::Resize => continue,
                    Fill::Data => {}
                }
            }
            self.parse();
        }
    }

    fn key(&mut self, k: Key) {
        self.pending.push_back(Input::Key(k));
    }

    fn parse(&mut self) {
        let Some(b) = self.inbuf.pop_front() else {
            return;
        };
        match b {
            0x1b => self.parse_esc(),
            0x00 => self.key(Key::Ctrl('@')),
            0x09 => self.key(Key::Tab),
            0x0d => self.key(Key::Enter),
            0x7f => self.key(Key::Backspace),
            0x01..=0x1a => self.key(Key::Ctrl((b + 0x60) as char)),
            0x1c..=0x1f => self.key(Key::Ctrl((b + 0x40) as char)),
            0x20..=0x7e => self.key(Key::Char(b as char)),
            _ => {
                let len = match b {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => 1,
                };
                let mut bytes = vec![b];
                if len > 1 && self.need(len - 1, ESC_WAIT) {
                    for i in 0..len - 1 {
                        bytes.push(self.inbuf[i]);
                    }
                }
                match std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|s| s.chars().next())
                {
                    Some(c) => {
                        self.inbuf.drain(..len - 1);
                        self.key(Key::Char(c));
                    }
                    // Not UTF-8: take the byte as Latin-1.
                    None => self.key(Key::Char(b as char)),
                }
            }
        }
    }

    fn parse_esc(&mut self) {
        if !self.need(1, ESC_WAIT) {
            return self.key(Key::Esc);
        }
        match self.inbuf[0] {
            b'[' => {
                self.inbuf.pop_front();
                self.parse_csi();
            }
            b'O' => {
                self.inbuf.pop_front();
                if !self.need(1, ESC_WAIT) {
                    self.key(Key::Esc);
                    return self.key(Key::Char('O'));
                }
                let c = self.inbuf.pop_front().unwrap_or(0);
                if let Some(k) = final_key(c) {
                    self.key(k);
                }
            }
            // Alt-x arrives as ESC x: treat it as Escape followed by x.
            _ => self.key(Key::Esc),
        }
    }

    fn parse_csi(&mut self) {
        let mut params = String::new();
        let fin = loop {
            if !self.need(1, ESC_WAIT) {
                return;
            }
            let c = self.inbuf.pop_front().unwrap_or(b'~');
            if (0x40..=0x7e).contains(&c) {
                break c;
            }
            params.push(c as char);
        };
        let first: u32 = params
            .split(';')
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
        if fin == b'M' && params.is_empty() {
            // Legacy mouse report from a terminal we never asked: drop it.
            if self.need(3, ESC_WAIT) {
                self.inbuf.drain(..3);
            }
            return;
        }
        if fin != b'~' {
            if !params.starts_with('<')
                && let Some(k) = final_key(fin)
            {
                self.key(k);
            }
            return;
        }
        let k = match first {
            1 | 7 => Key::Home,
            2 => Key::Insert,
            3 => Key::Delete,
            4 | 8 => Key::End,
            5 => Key::PageUp,
            6 => Key::PageDown,
            11..=15 => Key::F((first - 10) as u8),
            17..=21 => Key::F((first - 11) as u8),
            23 | 24 => Key::F((first - 12) as u8),
            200 => return self.parse_paste(),
            _ => return,
        };
        self.key(k);
    }

    fn parse_paste(&mut self) {
        const END: &[u8] = b"\x1b[201~";
        let mut data: Vec<u8> = Vec::new();
        loop {
            if self.inbuf.is_empty() && self.fill(Some(Duration::from_secs(2))) == Fill::Timeout {
                break;
            }
            while let Some(b) = self.inbuf.pop_front() {
                data.push(b);
                if data.ends_with(END) {
                    data.truncate(data.len() - END.len());
                    let text = String::from_utf8_lossy(&data)
                        .replace("\r\n", "\n")
                        .replace('\r', "\n");
                    self.pending.push_back(Input::Paste(text));
                    return;
                }
            }
        }
        let text = String::from_utf8_lossy(&data)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        self.pending.push_back(Input::Paste(text));
    }

    // ---- drawing -------------------------------------------------------

    /// Starts a new frame with every cell blank.
    pub fn begin(&mut self) {
        self.cells.fill(BLANK);
    }

    /// Draws one character; returns the number of columns it took.
    pub fn put(&mut self, x: usize, y: usize, ch: char, style: Style) -> usize {
        let w = char_cells(ch);
        if w == 0 {
            // A lone combining character joins the cell before it.
            if x > 0 {
                self.put_ext(x - 1, y, ch.encode_utf8(&mut [0; 4]));
            }
            return 0;
        }
        self.put_wide(x, y, ch, "", w, style)
    }

    /// Draws a grapheme cluster: its first character, the rest of it, and
    /// the `w` columns the whole takes. Returns the columns used.
    pub fn put_wide(
        &mut self,
        x: usize,
        y: usize,
        ch: char,
        ext: &str,
        w: usize,
        style: Style,
    ) -> usize {
        if y >= self.h || x >= self.w || w == 0 {
            return 0;
        }
        let ch = if (ch as u32) < 0x20 || ch == '\x7f' {
            '?'
        } else {
            ch
        };
        let i = y * self.w + x;
        if x + w > self.w {
            // No room for all of it: leave the edge blank.
            for c in &mut self.cells[i..(y + 1) * self.w] {
                *c = Cell {
                    ch: ' ',
                    ext: None,
                    style,
                };
            }
            return self.w - x;
        }
        for c in &mut self.cells[i + 1..i + w] {
            *c = Cell {
                ch: '\0',
                ext: None,
                style,
            };
        }
        self.cells[i] = Cell {
            ch,
            ext: (!ext.is_empty()).then(|| ext.into()),
            style,
        };
        w
    }

    /// Appends combining characters to the cell at `x`.
    pub fn put_ext(&mut self, x: usize, y: usize, ext: &str) {
        if y < self.h && x < self.w {
            let mut i = y * self.w + x;
            // Step back onto the character that owns this cell.
            while self.cells[i].ch == '\0' && i > y * self.w {
                i -= 1;
            }
            let c = &mut self.cells[i];
            let mut s = String::from(c.ext.as_deref().unwrap_or(""));
            s.push_str(ext);
            c.ext = Some(s.into());
        }
    }

    /// Draws a string clipped at `max_x`; returns the column after it.
    pub fn put_str(
        &mut self,
        mut x: usize,
        y: usize,
        s: &str,
        style: Style,
        max_x: usize,
    ) -> usize {
        for (_, g) in clusters(s) {
            let g = if g == "\t" { " " } else { g };
            let w = cluster_width(g, 0, 8);
            if x + w > max_x.min(self.w) {
                break;
            }
            let (ch, ext) = split_cluster(g);
            x += self.put_wide(x, y, ch, ext, w, style);
        }
        x
    }

    pub fn fill_row(&mut self, x0: usize, x1: usize, y: usize, ch: char, style: Style) {
        for x in x0..x1.min(self.w) {
            self.put(x, y, ch, style);
        }
    }

    /// Sends the rows that changed since the last frame.
    pub fn flush(&mut self, cursor: Option<(usize, usize)>, shape: CursorShape) {
        let mut out = String::with_capacity(4096);
        out.push_str("\x1b[?2026h\x1b[?25l");
        let mut cur = Style::NONE;
        out.push_str("\x1b[0m");
        for y in 0..self.h {
            let row = y * self.w..(y + 1) * self.w;
            if !self.force && self.cells[row.clone()] == self.prev[row.clone()] {
                continue;
            }
            let _ = write!(out, "\x1b[{};1H", y + 1);
            for c in &self.cells[row] {
                if c.ch == '\0' {
                    continue;
                }
                if c.style != cur {
                    sgr(&mut out, c.style);
                    cur = c.style;
                }
                out.push(c.ch);
                out.push_str(c.ext.as_deref().unwrap_or(""));
            }
        }
        out.push_str("\x1b[0m");
        if self.shape != Some(shape) {
            out.push_str(match shape {
                CursorShape::Block => "\x1b[2 q",
                CursorShape::Bar => "\x1b[6 q",
                CursorShape::Underline => "\x1b[4 q",
            });
            self.shape = Some(shape);
        }
        if let Some((x, y)) = cursor {
            let _ = write!(out, "\x1b[{};{}H\x1b[?25h", y + 1, x + 1);
        }
        out.push_str("\x1b[?2026l");
        self.write(out.as_bytes());
        self.prev.clone_from_slice(&self.cells);
        self.force = false;
    }
}

fn final_key(c: u8) -> Option<Key> {
    Some(match c {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'Z' => Key::BackTab,
        b'P' => Key::F(1),
        b'Q' => Key::F(2),
        b'R' => Key::F(3),
        b'S' => Key::F(4),
        _ => return None,
    })
}

fn sgr(out: &mut String, s: Style) {
    out.push_str("\x1b[0");
    for (bit, code) in [
        (BOLD, 1),
        (DIM, 2),
        (ITALIC, 3),
        (UNDERLINE, 4),
        (REVERSE, 7),
    ] {
        if s.attr & bit != 0 {
            let _ = write!(out, ";{code}");
        }
    }
    for (color, base) in [(s.fg, 30u32), (s.bg, 40u32)] {
        match color {
            Some(c @ 0..=7) => {
                let _ = write!(out, ";{}", base + c as u32);
            }
            Some(c @ 8..=15) => {
                let _ = write!(out, ";{}", base + 60 + (c as u32 - 8));
            }
            Some(c) => {
                let _ = write!(out, ";{};5;{}", base + 8, c);
            }
            None => {}
        }
    }
    out.push('m');
}
