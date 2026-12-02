//! Key and button binding parsing (`"mod+shift+Return"`), keysym tables.

use x11rb::protocol::xproto::ModMask;

pub const SHIFT: u16 = 1;
pub const LOCK: u16 = 2;
pub const CONTROL: u16 = 4;
pub const MOD1: u16 = 8;
pub const MOD2: u16 = 16;
pub const MOD3: u16 = 32;
pub const MOD4: u16 = 64;
pub const MOD5: u16 = 128;

/// Modifiers we ignore when matching (CapsLock, NumLock).
pub const IGNORED: [u16; 4] = [0, LOCK, MOD2, LOCK | MOD2];
pub const RELEVANT: u16 = SHIFT | CONTROL | MOD1 | MOD3 | MOD4 | MOD5;

pub fn modmask(name: &str) -> Option<u16> {
    Some(match name.to_ascii_lowercase().as_str() {
        "shift" => SHIFT,
        "control" | "ctrl" => CONTROL,
        "mod1" | "alt" => MOD1,
        "mod2" => MOD2,
        "mod3" => MOD3,
        "mod4" | "super" | "win" | "logo" => MOD4,
        "mod5" | "altgr" => MOD5,
        "lock" => LOCK,
        _ => return None,
    })
}

pub fn to_modmask(m: u16) -> ModMask {
    ModMask::from(m)
}

/// Keysym for a key name (X11 names: `Return`, `a`, `F1`, `XF86AudioMute`…).
pub fn keysym(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // Single printable character: Latin-1 keysyms equal the code point.
        if (' '..='~').contains(&c) {
            return Some(c.to_ascii_lowercase() as u32);
        }
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=35).contains(&n) {
            return Some(0xffbe + n - 1);
        }
    }
    let s = match name {
        "Return" | "Enter" => 0xff0d,
        "Tab" => 0xff09,
        "space" | "Space" => 0x20,
        "Escape" | "Esc" => 0xff1b,
        "BackSpace" => 0xff08,
        "Delete" => 0xffff,
        "Insert" => 0xff63,
        "Home" => 0xff50,
        "End" => 0xff57,
        "Prior" | "Page_Up" => 0xff55,
        "Next" | "Page_Down" => 0xff56,
        "Left" => 0xff51,
        "Up" => 0xff52,
        "Right" => 0xff53,
        "Down" => 0xff54,
        "Print" => 0xff61,
        "Pause" => 0xff13,
        "Menu" => 0xff67,
        "comma" => 0x2c,
        "period" => 0x2e,
        "slash" => 0x2f,
        "semicolon" => 0x3b,
        "apostrophe" => 0x27,
        "grave" => 0x60,
        "minus" => 0x2d,
        "equal" => 0x3d,
        "bracketleft" => 0x5b,
        "bracketright" => 0x5d,
        "backslash" => 0x5c,
        "plus" => 0x2b,
        "XF86AudioRaiseVolume" => 0x1008ff13,
        "XF86AudioLowerVolume" => 0x1008ff11,
        "XF86AudioMute" => 0x1008ff12,
        "XF86AudioMicMute" => 0x1008ffb2,
        "XF86AudioPlay" => 0x1008ff14,
        "XF86AudioPause" => 0x1008ff31,
        "XF86AudioStop" => 0x1008ff15,
        "XF86AudioNext" => 0x1008ff17,
        "XF86AudioPrev" => 0x1008ff16,
        "XF86MonBrightnessUp" => 0x1008ff02,
        "XF86MonBrightnessDown" => 0x1008ff03,
        "XF86Calculator" => 0x1008ff1d,
        "XF86Explorer" => 0x1008ff5d,
        "XF86HomePage" => 0x1008ff18,
        "XF86Mail" => 0x1008ff19,
        "XF86Search" => 0x1008ff1b,
        "XF86PowerOff" => 0x1008ff2a,
        "XF86Sleep" => 0x1008ff2f,
        _ => return None,
    };
    Some(s)
}

/// Parses `"mod+shift+Return"` into (modifier mask, keysym). `modkey` is the
/// mask that `mod` stands for.
pub fn parse_binding(s: &str, modkey: u16) -> Result<(u16, u32), String> {
    let parts: Vec<&str> = s.split('+').map(str::trim).collect();
    // Allow a literal "+" key: "mod++".
    let (mods, key) = if s.ends_with("++") {
        (&parts[..parts.len() - 2], "plus")
    } else {
        parts.split_last().map(|(k, m)| (m, *k)).ok_or("empty binding")?
    };
    let mut mask = 0;
    for m in mods {
        mask |= if m.eq_ignore_ascii_case("mod") { modkey } else { modmask(m).ok_or(format!("unknown modifier `{m}`"))? };
    }
    let ks = keysym(key).ok_or(format!("unknown key `{key}`"))?;
    Ok((mask, ks))
}

/// Parses `"mod+1"` into (modifier mask, button).
pub fn parse_button(s: &str, modkey: u16) -> Result<(u16, u8), String> {
    let (mods, btn) = s.rsplit_once('+').unwrap_or(("", s));
    let b = match btn.trim().to_ascii_lowercase().as_str() {
        "left" => 1,
        "middle" => 2,
        "right" => 3,
        "scroll_up" => 4,
        "scroll_down" => 5,
        n => n.parse::<u8>().map_err(|_| format!("bad button `{n}`"))?,
    };
    let mut mask = 0;
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        mask |= if m.eq_ignore_ascii_case("mod") { modkey } else { modmask(m).ok_or(format!("unknown modifier `{m}`"))? };
    }
    Ok((mask, b))
}

/// Keyboard mapping: keycode <-> keysym.
#[derive(Default)]
pub struct KeyMap {
    pub min: u8,
    pub per: usize,
    pub syms: Vec<u32>,
}

impl KeyMap {
    /// All keycodes producing `sym` (first two levels).
    pub fn keycodes(&self, sym: u32) -> Vec<u8> {
        let mut out = Vec::new();
        if self.per == 0 {
            return out;
        }
        for (i, chunk) in self.syms.chunks(self.per).enumerate() {
            if chunk.iter().take(2).any(|&s| s == sym) {
                out.push(self.min + i as u8);
            }
        }
        out
    }

    pub fn keysym(&self, code: u8) -> u32 {
        if code < self.min || self.per == 0 {
            return 0;
        }
        self.syms.get((code - self.min) as usize * self.per).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bindings() {
        assert_eq!(parse_binding("mod+Return", MOD4), Ok((MOD4, 0xff0d)));
        assert_eq!(parse_binding("mod+shift+Q", MOD4), Ok((MOD4 | SHIFT, 'q' as u32)));
        assert_eq!(parse_binding("control+alt+F2", MOD4), Ok((CONTROL | MOD1, 0xffbf)));
        assert_eq!(parse_binding("XF86AudioMute", MOD4), Ok((0, 0x1008ff12)));
        assert!(parse_binding("mod+Nope", MOD4).is_err());
        assert!(parse_binding("hyper+a", MOD4).is_err());
        assert_eq!(parse_button("mod+1", MOD4), Ok((MOD4, 1)));
        assert_eq!(parse_button("mod+shift+right", MOD1), Ok((MOD1 | SHIFT, 3)));
    }
}
