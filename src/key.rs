//! Key representation, register encoding and `<Key>` notation.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Char(char),
    /// Control chord, stored with the lowercase letter (or one of `@ \ ] ^ _`).
    Ctrl(char),
    Esc,
    Enter,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Insert,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
    /// A bracketed paste arrived; its text is in `Editor::paste_buf`.
    Paste,
}

/// Keys with no natural character, encoded in the private use area when
/// stored in a register (for macros).
const SPECIAL: &[(Key, &str)] = &[
    (Key::BackTab, "S-Tab"),
    (Key::Delete, "Del"),
    (Key::Insert, "Insert"),
    (Key::Up, "Up"),
    (Key::Down, "Down"),
    (Key::Left, "Left"),
    (Key::Right, "Right"),
    (Key::Home, "Home"),
    (Key::End, "End"),
    (Key::PageUp, "PageUp"),
    (Key::PageDown, "PageDown"),
    (Key::Paste, "Paste"),
];

impl Key {
    pub fn to_char(self) -> char {
        match self {
            Key::Char(c) => c,
            Key::Ctrl(c) => ((c.to_ascii_uppercase() as u8) ^ 0x40) as char,
            Key::Esc => '\x1b',
            Key::Enter => '\r',
            Key::Tab => '\t',
            Key::Backspace => '\x7f',
            Key::F(n) => char::from_u32(0xE100 + n as u32).unwrap_or(' '),
            k => {
                let i = SPECIAL.iter().position(|s| s.0 == k).unwrap_or(0);
                char::from_u32(0xE000 + i as u32).unwrap_or(' ')
            }
        }
    }

    pub fn from_char(c: char) -> Key {
        match c {
            '\x1b' => Key::Esc,
            '\r' | '\n' => Key::Enter,
            '\t' => Key::Tab,
            '\x7f' => Key::Backspace,
            '\0'..='\x1f' => Key::Ctrl(((c as u8) ^ 0x40).to_ascii_lowercase() as char),
            '\u{E000}'..='\u{E0FF}' => SPECIAL
                .get(c as usize - 0xE000)
                .map(|s| s.0)
                .unwrap_or(Key::Char(c)),
            '\u{E100}'..='\u{E1FF}' => Key::F((c as u32 - 0xE100) as u8),
            _ => Key::Char(c),
        }
    }

    /// Human readable form, used for the pending-command display and `:map`.
    pub fn show(self) -> String {
        match self {
            Key::Char(' ') => "<Space>".into(),
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("^{}", c.to_ascii_uppercase()),
            Key::Esc => "<Esc>".into(),
            Key::Enter => "<CR>".into(),
            Key::Tab => "<Tab>".into(),
            Key::Backspace => "<BS>".into(),
            Key::F(n) => format!("<F{n}>"),
            k => {
                let name = SPECIAL
                    .iter()
                    .find(|s| s.0 == k)
                    .map(|s| s.1)
                    .unwrap_or("?");
                format!("<{name}>")
            }
        }
    }
}

pub fn show_keys(keys: &[Key]) -> String {
    keys.iter().map(|k| k.show()).collect()
}

fn named(name: &str) -> Option<Vec<Key>> {
    let l = name.to_ascii_lowercase();
    let k = match l.as_str() {
        "esc" => Key::Esc,
        "cr" | "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "s-tab" => Key::BackTab,
        "bs" | "backspace" => Key::Backspace,
        "del" | "delete" => Key::Delete,
        "insert" => Key::Insert,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "space" => Key::Char(' '),
        "lt" => Key::Char('<'),
        "bar" => Key::Char('|'),
        "bslash" | "leader" => Key::Char('\\'),
        "nul" => Key::Ctrl('@'),
        "nop" => return Some(vec![]),
        _ => {
            if let Some(r) = l.strip_prefix("c-") {
                let mut it = r.chars();
                let c = it.next()?;
                if it.next().is_some() {
                    return None;
                }
                match c {
                    'i' => Key::Tab,
                    'm' => Key::Enter,
                    '[' => Key::Esc,
                    _ => Key::Ctrl(c),
                }
            } else {
                let r = l.strip_prefix('f')?;
                Key::F(r.parse().ok()?)
            }
        }
    };
    Some(vec![k])
}

/// Parses mapping notation such as `jk`, `<C-w>l` or `<Esc>:w<CR>`.
pub fn parse_keys(s: &str) -> Vec<Key> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '<'
            && let Some(j) = cs[i + 1..].iter().position(|&c| c == '>')
        {
            let name: String = cs[i + 1..i + 1 + j].iter().collect();
            if let Some(ks) = named(&name) {
                out.extend(ks);
                i += j + 2;
                continue;
            }
        }
        out.push(Key::from_char(cs[i]));
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notation() {
        assert_eq!(
            parse_keys("j<Esc><C-w>x<lt>"),
            vec![
                Key::Char('j'),
                Key::Esc,
                Key::Ctrl('w'),
                Key::Char('x'),
                Key::Char('<')
            ]
        );
        assert_eq!(parse_keys("<Nop>"), vec![]);
        assert_eq!(
            parse_keys("a<b"),
            vec![Key::Char('a'), Key::Char('<'), Key::Char('b')]
        );
    }

    #[test]
    fn register_roundtrip() {
        for k in [
            Key::Esc,
            Key::Ctrl('w'),
            Key::Up,
            Key::F(5),
            Key::Char('é'),
            Key::Ctrl('^'),
            Key::Paste,
        ] {
            assert_eq!(Key::from_char(k.to_char()), k);
        }
    }
}
