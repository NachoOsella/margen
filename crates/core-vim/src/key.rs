//! Platform-independent input and Vim key notation.

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VimMods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VimKey {
    Char(char),
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

/// For printable keys, provide the character with Shift already applied (e.g. `H`, not `h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VimKeyEvent {
    pub key: VimKey,
    pub mods: VimMods,
}

impl VimKeyEvent {
    pub fn new(key: VimKey, mods: VimMods) -> Self {
        Self { key, mods }
    }

    pub fn character(c: char) -> Self {
        Self::new(VimKey::Char(c), VimMods::default())
    }

    pub(crate) fn normalized(mut self) -> Self {
        if let VimKey::Char(c) = self.key {
            if self.mods.ctrl || self.mods.alt || self.mods.meta {
                self.key = VimKey::Char(c.to_ascii_lowercase());
            } else if c != ' ' {
                self.mods.shift = false;
            }
        }
        self
    }

    pub(crate) fn plain_char(self) -> Option<char> {
        match self.normalized() {
            Self {
                key: VimKey::Char(c),
                mods,
            } if mods == VimMods::default() => Some(c),
            _ => None,
        }
    }

    pub(crate) fn escape(self) -> bool {
        self == Self::new(VimKey::Escape, VimMods::default()) || self.ctrl('[')
    }

    pub(crate) fn ctrl(self, c: char) -> bool {
        self.normalized()
            == Self::new(
                VimKey::Char(c),
                VimMods {
                    ctrl: true,
                    ..VimMods::default()
                },
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VimNotationError(String);

impl fmt::Display for VimNotationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid Vim key notation: {}", self.0)
    }
}

impl std::error::Error for VimNotationError {}

/// Parses adjacent characters and angle-bracket chords. Use `<lt>` for an unambiguous literal
/// `<`; bare `<` and `<<` are also accepted. Empty input is an empty sequence.
pub fn parse_sequence(mut input: &str) -> Result<Vec<VimKeyEvent>, VimNotationError> {
    let mut keys = Vec::new();
    while let Some(c) = input.chars().next() {
        if c == '<'
            && let Some(end) = input.find('>')
            && end > 1
            && !input[1..end].contains('<')
        {
            let token = &input[1..end];
            keys.push(parse_chord(token).ok_or_else(|| VimNotationError(token.to_owned()))?);
            input = &input[end + 1..];
            continue;
        }
        if c.is_control() {
            return Err(VimNotationError(format!("{c:?}")));
        }
        keys.push(VimKeyEvent::character(c));
        input = &input[c.len_utf8()..];
    }
    Ok(keys)
}

fn parse_chord(mut token: &str) -> Option<VimKeyEvent> {
    let mut mods = VimMods::default();
    while let Some((prefix, rest)) = token.split_once('-') {
        let modifier = match prefix.to_ascii_lowercase().as_str() {
            "c" | "ctrl" => &mut mods.ctrl,
            "a" | "alt" => &mut mods.alt,
            "s" | "shift" => &mut mods.shift,
            "m" | "meta" | "d" => &mut mods.meta,
            _ => break,
        };
        if *modifier {
            return None;
        }
        *modifier = true;
        token = rest;
    }
    let key = match token.to_ascii_lowercase().as_str() {
        "space" => VimKey::Char(' '),
        "lt" => VimKey::Char('<'),
        "gt" => VimKey::Char('>'),
        "esc" | "escape" => VimKey::Escape,
        "cr" | "enter" | "return" => VimKey::Enter,
        "tab" => VimKey::Tab,
        "bs" | "backspace" => VimKey::Backspace,
        "del" | "delete" => VimKey::Delete,
        "up" => VimKey::Up,
        "down" => VimKey::Down,
        "left" => VimKey::Left,
        "right" => VimKey::Right,
        "home" => VimKey::Home,
        "end" => VimKey::End,
        "pageup" => VimKey::PageUp,
        "pagedown" => VimKey::PageDown,
        _ if mods != VimMods::default() => {
            let mut chars = token.chars();
            let mut c = chars.next()?;
            if chars.next().is_some() || c.is_control() {
                return None;
            }
            if mods.shift && !(mods.ctrl || mods.alt || mods.meta) {
                let mut upper = c.to_uppercase();
                if let Some(single) = upper.next()
                    && upper.next().is_none()
                {
                    c = single;
                }
            }
            VimKey::Char(c)
        }
        _ => return None,
    };
    Some(VimKeyEvent::new(key, mods).normalized())
}

/// Serializes events in canonical Vim notation.
pub fn format_sequence(keys: &[VimKeyEvent]) -> String {
    keys.iter().map(ToString::to_string).collect()
}

impl fmt::Display for VimKeyEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { key, mods } = self.normalized();
        if let VimKey::Char(c) = key
            && mods == VimMods::default()
            && !matches!(c, ' ' | '<')
        {
            return write!(f, "{c}");
        }
        f.write_str("<")?;
        for (held, name) in [
            (mods.ctrl, "C-"),
            (mods.alt, "A-"),
            (mods.shift, "S-"),
            (mods.meta, "M-"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        match key {
            VimKey::Char(' ') => f.write_str("Space")?,
            VimKey::Char('<') => f.write_str("lt")?,
            VimKey::Char('>') => f.write_str("gt")?,
            VimKey::Char(c) => write!(f, "{c}")?,
            VimKey::Enter => f.write_str("CR")?,
            VimKey::Escape => f.write_str("Esc")?,
            VimKey::Tab => f.write_str("Tab")?,
            VimKey::Backspace => f.write_str("BS")?,
            VimKey::Delete => f.write_str("Del")?,
            VimKey::Up => f.write_str("Up")?,
            VimKey::Down => f.write_str("Down")?,
            VimKey::Left => f.write_str("Left")?,
            VimKey::Right => f.write_str("Right")?,
            VimKey::Home => f.write_str("Home")?,
            VimKey::End => f.write_str("End")?,
            VimKey::PageUp => f.write_str("PageUp")?,
            VimKey::PageDown => f.write_str("PageDown")?,
        }
        f.write_str(">")
    }
}
