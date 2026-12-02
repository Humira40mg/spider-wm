use crate::color::Color;
use crate::draw::TextStyle;
use serde::{Deserialize, Serialize};

/// Colours and fonts shared by the bar, widgets and popups.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Theme {
    pub font: String,
    pub font_size: f32,
    pub fg: Color,
    pub bg: Color,
    /// Highlight colour (current group, focused border, buttons…).
    pub accent: Color,
    /// Secondary/inactive text.
    pub dim: Color,
    pub urgent: Color,
    /// Horizontal padding around widget content.
    pub padding: f32,
}

impl Default for Theme {
    fn default() -> Self {
        // Catppuccin-ish palette.
        Theme {
            font: "Noto Sans".into(),
            font_size: 14.0,
            fg: Color::rgb(0xcd, 0xd6, 0xf4),
            bg: Color::rgb(0x1e, 0x1e, 0x2e),
            accent: Color::rgb(0x89, 0xb4, 0xfa),
            dim: Color::rgb(0x6c, 0x70, 0x86),
            urgent: Color::rgb(0xf3, 0x8b, 0xa8),
            padding: 6.0,
        }
    }
}

impl Theme {
    pub fn text(&self) -> TextStyle {
        TextStyle::new(self.font.clone(), self.font_size, self.fg)
    }
    pub fn text_color(&self, c: Color) -> TextStyle {
        TextStyle::new(self.font.clone(), self.font_size, c)
    }
}

static CURRENT: std::sync::RwLock<Option<Theme>> = std::sync::RwLock::new(None);

/// Sets the theme used by default for new popups (the window manager calls
/// this with the user's theme so widget popups match the bar).
pub fn set_current(t: Theme) {
    *CURRENT.write().unwrap() = Some(t);
}

/// The current default theme.
pub fn current() -> Theme {
    CURRENT.read().unwrap().clone().unwrap_or_default()
}
