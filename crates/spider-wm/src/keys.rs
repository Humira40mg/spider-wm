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

/// Keysym for a key name: any X11 keysym name (`Return`, `eacute`,
/// `ampersand`, `XF86AudioMute`…), or a single character (`a`, `é`, `&`).
pub fn keysym(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // Single character: letters are bound by their lowercase keysym.
        let c = c.to_lowercase().next().unwrap_or(c);
        let cp = c as u32;
        return Some(match cp {
            // Latin-1 keysyms equal the code point.
            0x20..=0x7e | 0xa0..=0xff => cp,
            // Other characters: Unicode keysyms.
            _ => 0x0100_0000 | cp,
        });
    }
    let alias = match name {
        "Enter" => "Return",
        "Esc" => "Escape",
        "Space" => "space",
        "Del" => "Delete",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        other => other,
    };
    let table = &crate::keysym_table::KEYSYMS;
    if let Ok(i) = table.binary_search_by(|(n, _)| n.cmp(&alias)) {
        return Some(table[i].1);
    }
    // Tolerate case mistakes ("return", "xf86audiomute").
    table.iter().find(|(n, _)| n.eq_ignore_ascii_case(alias)).map(|(_, v)| *v)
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
    let ks = match key.strip_prefix("code:").or_else(|| key.strip_prefix("keycode:")) {
        Some(c) => KEYCODE_FLAG | c.parse::<u8>().map_err(|_| format!("bad keycode `{c}`"))? as u32,
        None => keysym(key).ok_or(format!("unknown key `{key}`"))?,
    };
    Ok((mask, ks))
}

/// Marks a physical key (`code:49`) in the keysym slot of a binding: the
/// key at that position, whatever the layout (49 = left of `1`).
pub const KEYCODE_FLAG: u32 = 0x8000_0000;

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
        self.level(code, 0)
    }

    /// Keysym at a shift level (0 = plain, 1 = with Shift).
    pub fn level(&self, code: u8, level: usize) -> u32 {
        if code < self.min || self.per <= level {
            return 0;
        }
        self.syms.get((code - self.min) as usize * self.per + level).copied().unwrap_or(0)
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
        // AZERTY: named keysyms and direct characters.
        assert_eq!(parse_binding("mod+eacute", MOD4), Ok((MOD4, 0xe9)));
        assert_eq!(parse_binding("mod+é", MOD4), Ok((MOD4, 0xe9)));
        assert_eq!(parse_binding("mod+ampersand", MOD4), Ok((MOD4, 0x26)));
        assert_eq!(parse_binding("mod+parenleft", MOD4), Ok((MOD4, 0x28)));
        assert_eq!(parse_binding("mod+Q", MOD4), Ok((MOD4, 'q' as u32)));
        assert_eq!(keysym("XF86AudioPlay"), Some(0x1008ff14));
        assert_eq!(keysym("return"), Some(0xff0d));
        assert!(parse_binding("hyper+a", MOD4).is_err());
        assert_eq!(parse_binding("mod+shift+code:49", MOD4), Ok((MOD4 | SHIFT, KEYCODE_FLAG | 49)));
        assert!(parse_binding("mod+code:999", MOD4).is_err());
        assert_eq!(parse_button("mod+1", MOD4), Ok((MOD4, 1)));
        assert_eq!(parse_button("mod+shift+right", MOD1), Ok((MOD1 | SHIFT, 3)));
    }
}
