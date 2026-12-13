//! Configuration: a TOML file (`~/.config/spider/config.toml`) for everything,
//! plus a Rust API ([`Config::widgets`]) for widgets written in Rust.

use serde::Deserialize;
use spider_extra::bar::BarStyle;
use spider_extra::widget::{Widget, WidgetSpec};
use spider_extra::{Color, Theme};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

/// The default configuration shipped with Spider (also used as reference).
pub const DEFAULT_CONFIG: &str = include_str!("../config/default.toml");

pub type WidgetFactory = Rc<dyn Fn(usize) -> Vec<Box<dyn Widget>>>;

#[derive(Deserialize, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub theme: Theme,
    pub layouts: Vec<LayoutSpec>,
    pub groups: Vec<GroupCfg>,
    pub keys: Vec<KeyCfg>,
    pub mouse: Vec<MouseCfg>,
    /// Key chords / modes: `[modes.resize]` → bindings active after `chord resize`.
    pub modes: HashMap<String, Vec<KeyCfg>>,
    pub bar: Option<BarCfg>,
    pub rules: Vec<RuleCfg>,
    pub scratchpads: Vec<ScratchCfg>,
    pub menus: Vec<MenuCfg>,
    /// Commands run once at startup.
    pub autostart: Vec<String>,
    /// System tray (XEMBED): `systray` bar widget or `toggle_systray` popup.
    pub systray: SystrayCfg,
    /// What the `spider-mcp` server (AI agents) may do.
    pub mcp: McpCfg,
    /// Rust-only: builds the bar widgets for a screen. Overrides `bar.widgets`.
    #[serde(skip)]
    pub widget_factory: Option<WidgetFactory>,
}

#[derive(Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// Modifier written as `mod` in bindings: mod4 (Super), mod1 (Alt)…
    pub modkey: String,
    pub terminal: String,
    pub launcher: String,
    pub border_width: u32,
    pub border_focus: Color,
    pub border_normal: Color,
    pub border_urgent: Color,
    pub border_floating: Option<Color>,
    /// Gap around every tiled window.
    pub margin: i32,
    /// No gaps and no border when a single window is tiled.
    pub smart_gaps: bool,
    pub focus_follows_mouse: bool,
    /// Move the pointer to the focused window on keyboard focus changes.
    pub cursor_warp: bool,
    /// Raise floating windows when clicked.
    pub bring_front_click: bool,
    /// Honour fullscreen requests from applications.
    pub auto_fullscreen: bool,
    /// Generate `mod+N` (view group N) and `mod+shift+N` (move window).
    pub group_keys: bool,
    /// Name announced through `_NET_WM_NAME` (some Java apps need "LG3D").
    pub wmname: String,
    /// WM_CLASS names (class or instance, case-insensitive) of windows that
    /// must keep rendering while hidden: instead of being unmapped (Iconic),
    /// they stay mapped off-screen (games, 3D viewports captured by tools…).
    pub keep_rendered: Vec<String>,
    /// What to do when an application asks to be activated
    /// (`_NET_ACTIVE_WINDOW`) or a new window opens on another screen.
    pub focus_on_window_activation: Activation,
}

/// `general.focus_on_window_activation`, as in Qtile.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Activation {
    /// Always switch to the window (may change group or screen).
    Focus,
    /// Focus it only when it is on the group shown on the focused screen;
    /// otherwise mark it urgent. New windows never move the focus to
    /// another screen.
    #[default]
    Smart,
    /// Never focus it; mark it urgent.
    Urgent,
    /// Ignore the request.
    Never,
}

impl Default for General {
    fn default() -> Self {
        General {
            modkey: "mod4".into(),
            terminal: "alacritty".into(),
            launcher: "rofi -show drun".into(),
            border_width: 2,
            border_focus: Color::rgb(0x89, 0xb4, 0xfa),
            border_normal: Color::rgb(0x31, 0x32, 0x44),
            border_urgent: Color::rgb(0xf3, 0x8b, 0xa8),
            border_floating: None,
            margin: 4,
            smart_gaps: false,
            focus_follows_mouse: true,
            cursor_warp: false,
            bring_front_click: true,
            auto_fullscreen: true,
            group_keys: true,
            wmname: "Spider".into(),
            keep_rendered: Vec::new(),
            focus_on_window_activation: Activation::Smart,
        }
    }
}

/// Policy enforced by `spider-mcp`, the Model Context Protocol server that
/// lets AI agents (Claude Code…) see and drive Spider.
#[derive(Deserialize, serde::Serialize, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct McpCfg {
    /// Window commands (focus, move, layouts, groups…). `spawn` has its own
    /// switch; `quit`, `restart` and `reload` are never allowed.
    pub allow_commands: bool,
    /// `spawn` runs any shell command: off by default.
    pub allow_spawn: bool,
    /// Screenshots of screens and windows.
    pub allow_screenshots: bool,
    /// WM_CLASS (class or instance) never captured, e.g. ["discord", "signal"].
    pub screenshot_exclude: Vec<String>,
    /// `ask` popups (questions with buttons answered by a click).
    pub allow_ask: bool,
}

impl Default for McpCfg {
    fn default() -> Self {
        McpCfg { allow_commands: true, allow_spawn: false, allow_screenshots: true, screenshot_exclude: Vec::new(), allow_ask: true }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct SystrayCfg {
    /// Take the tray selection. Default: only when the bar has a `systray`
    /// widget (the `toggle_systray` command also starts it on demand).
    pub enabled: Option<bool>,
    pub icon_size: u32,
    /// Space between icons.
    pub padding: u32,
    /// Vertical padding of the popup.
    pub padding_y: u32,
    /// Popup background (defaults to the theme background).
    pub background: Option<Color>,
    /// Popup corner radius.
    pub radius: f32,
    pub popup_min_width: u32,
    /// Distance of the popup from the top-right corner of the usable area.
    pub popup_margin: i32,
}

impl Default for SystrayCfg {
    fn default() -> Self {
        SystrayCfg {
            enabled: None,
            icon_size: 22,
            padding: 6,
            padding_y: 10,
            background: None,
            radius: 10.0,
            popup_min_width: 0,
            popup_margin: 10,
        }
    }
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutSpec {
    pub name: String,
    pub ratio: Option<f32>,
    pub nmaster: Option<usize>,
    pub columns: Option<usize>,
    pub margin: Option<i32>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct GroupCfg {
    pub name: String,
    /// Text shown in the GroupBox (defaults to the name).
    pub label: Option<String>,
    /// Layout used when the group starts (defaults to the first layout).
    pub layout: Option<String>,
    /// Windows matching these are sent to this group.
    pub matches: Vec<Match>,
    /// Commands spawned the first time the group is shown.
    pub spawn: Vec<String>,
    /// Preferred screen.
    pub screen: Option<usize>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct KeyCfg {
    /// e.g. `"mod+shift+Return"`.
    pub keys: String,
    /// A Spider command, e.g. `"spawn alacritty"`.
    pub command: String,
    #[serde(default)]
    pub desc: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MouseCfg {
    /// e.g. `"mod+1"` (left), `"mod+3"` (right).
    pub button: String,
    /// `move`, `resize`, or any Spider command.
    pub action: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
pub struct BarCfg {
    #[serde(flatten)]
    pub style: BarStyle,
    pub widgets: Vec<WidgetSpec>,
    /// Screens that get a bar (all when empty).
    pub screens: Vec<usize>,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Match {
    /// WM_CLASS class (case-insensitive).
    pub class: Option<String>,
    /// WM_CLASS instance (case-insensitive).
    pub instance: Option<String>,
    /// Substring of the title.
    pub title: Option<String>,
    /// Window type: dialog, utility, splash, toolbar, menu, notification…
    #[serde(rename = "type")]
    pub wtype: Option<String>,
}

impl Match {
    pub fn matches(&self, class: &str, instance: &str, title: &str, wtype: &str) -> bool {
        let eq = |a: &Option<String>, b: &str| a.as_ref().is_none_or(|a| a.eq_ignore_ascii_case(b));
        let any = self.class.is_some() || self.instance.is_some() || self.title.is_some() || self.wtype.is_some();
        any && eq(&self.class, class)
            && eq(&self.instance, instance)
            && eq(&self.wtype, wtype)
            && self.title.as_ref().is_none_or(|t| title.contains(t.as_str()))
    }
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct RuleCfg {
    #[serde(flatten)]
    pub matcher: Match,
    pub floating: Option<bool>,
    pub fullscreen: Option<bool>,
    pub group: Option<String>,
    pub center: Option<bool>,
    /// Floating size [w, h].
    pub size: Option<[u32; 2]>,
    /// Same as `general.keep_rendered`, matched by this rule.
    pub keep_rendered: Option<bool>,
    /// Pinned on every group (floating), like `toggle_sticky`.
    pub sticky: Option<bool>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ScratchCfg {
    pub name: String,
    pub command: String,
    /// WM_CLASS (class or instance) of the window started by `command`.
    pub class: String,
    /// Size and position as fractions of the screen.
    #[serde(default = "d_frac")]
    pub width: f32,
    #[serde(default = "d_frac")]
    pub height: f32,
    pub x: Option<f32>,
    pub y: Option<f32>,
}

fn d_frac() -> f32 {
    0.6
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MenuCfg {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    pub entries: Vec<MenuEntry>,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MenuEntry {
    pub label: String,
    #[serde(default)]
    pub command: String,
}

impl Config {
    /// Parses a TOML document.
    pub fn from_toml(s: &str) -> Result<Config, String> {
        let mut c: Config = toml::from_str(s).map_err(|e| e.to_string())?;
        c.fill_defaults();
        c.validate()?;
        Ok(c)
    }

    /// The built-in default configuration.
    pub fn default_config() -> Config {
        Config::from_toml(DEFAULT_CONFIG).expect("built-in config is valid")
    }

    pub fn path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("spider").join("config.toml")
    }

    /// Loads `path` (or the default location). Falls back to the built-in
    /// config and returns the error message alongside so it can be shown.
    pub fn load(path: Option<&std::path::Path>) -> (Config, Option<String>) {
        let p = path.map(PathBuf::from).unwrap_or_else(Config::path);
        match std::fs::read_to_string(&p) {
            Ok(s) => match Config::from_toml(&s) {
                Ok(c) => (c, None),
                Err(e) => (Config::default_config(), Some(format!("{}: {e}", p.display()))),
            },
            Err(_) => (Config::default_config(), None),
        }
    }

    fn fill_defaults(&mut self) {
        if self.layouts.is_empty() {
            for n in ["monadtall", "max", "bsp", "floating"] {
                self.layouts.push(LayoutSpec { name: n.into(), ..Default::default() });
            }
        }
        if self.groups.is_empty() {
            for i in 1..=9 {
                self.groups.push(GroupCfg { name: i.to_string(), ..Default::default() });
            }
        }
        if self.general.group_keys {
            let groups: Vec<String> = self.groups.iter().map(|g| g.name.clone()).collect();
            for (i, name) in groups.iter().enumerate().take(10) {
                let key = if i == 9 { "0".to_string() } else { (i + 1).to_string() };
                self.keys.push(KeyCfg { keys: format!("mod+{key}"), command: format!("to_group {name}"), desc: None });
                self.keys.push(KeyCfg { keys: format!("mod+shift+{key}"), command: format!("move_to_group {name}"), desc: None });
            }
        }
    }

    fn validate(&self) -> Result<(), String> {
        for l in &self.layouts {
            if crate::layout::from_spec(l, 0).is_none() {
                return Err(format!("unknown layout `{}` (available: {})", l.name, crate::layout::LAYOUTS.join(", ")));
            }
        }
        let mods = crate::keys::modmask(&self.general.modkey).ok_or("invalid general.modkey")?;
        for k in self.keys.iter().chain(self.modes.values().flatten()) {
            crate::keys::parse_binding(&k.keys, mods).map_err(|e| format!("key `{}`: {e}", k.keys))?;
            crate::command::Cmd::parse(&k.command).map_err(|e| format!("key `{}`: {e}", k.keys))?;
        }
        for m in &self.mouse {
            crate::keys::parse_button(&m.button, mods).map_err(|e| format!("mouse `{}`: {e}", m.button))?;
        }
        if let Some(b) = &self.bar {
            for w in &b.widgets {
                w.build().map_err(|e| format!("bar widget: {e}"))?;
            }
        }
        Ok(())
    }

    // ---- Rust API ---------------------------------------------------------

    /// Uses Rust-built widgets for the bar. The closure receives the screen
    /// index and is called once per bar.
    pub fn widgets(mut self, f: impl Fn(usize) -> Vec<Box<dyn Widget>> + 'static) -> Self {
        self.widget_factory = Some(Rc::new(f));
        if self.bar.is_none() {
            self.bar = Some(BarCfg::default());
        }
        self
    }

    /// Adds a key binding.
    pub fn key(mut self, keys: &str, command: &str) -> Self {
        self.keys.push(KeyCfg { keys: keys.into(), command: command.into(), desc: None });
        self
    }

    /// Builds the bar widgets for `screen`.
    pub fn build_widgets(&self, screen: usize) -> Vec<Box<dyn Widget>> {
        if let Some(f) = &self.widget_factory {
            return f(screen);
        }
        self.bar
            .as_ref()
            .map(|b| b.widgets.iter().filter_map(|w| w.build().map_err(|e| eprintln!("spider: {e}")).ok()).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_parses() {
        let c = Config::default_config();
        assert!(c.keys.len() > 20);
        assert_eq!(c.groups.len(), 9);
        assert!(c.bar.is_some());
        assert!(!c.build_widgets(0).is_empty());
    }

    #[test]
    fn errors_are_reported() {
        assert!(Config::from_toml("[[layouts]]\nname = \"nope\"").is_err());
        assert!(Config::from_toml("[[keys]]\nkeys = \"mod+Foo\"\ncommand = \"kill\"").is_err());
        assert!(Config::from_toml("[[keys]]\nkeys = \"mod+a\"\ncommand = \"fly\"").is_err());
        assert!(Config::from_toml("[general]\nbogus = 1").is_err());
    }

    #[test]
    fn matching() {
        let m = Match { class: Some("firefox".into()), ..Default::default() };
        assert!(m.matches("Firefox", "Navigator", "x", "normal"));
        assert!(!m.matches("Chromium", "", "", "normal"));
        assert!(!Match::default().matches("a", "b", "c", "d"));
    }

    #[test]
    fn keep_rendered() {
        let c = Config::from_toml(
            "[general]\nkeep_rendered = [\"robloxstudiobeta.exe\"]\n[[rules]]\nclass = \"steam_app_1\"\nkeep_rendered = true",
        )
        .unwrap();
        assert_eq!(c.general.keep_rendered, ["robloxstudiobeta.exe"]);
        assert_eq!(c.rules[0].keep_rendered, Some(true));
    }
}
