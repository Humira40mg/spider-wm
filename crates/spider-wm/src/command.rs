//! Spider commands — the equivalent of Qtile's `lazy.*` calls. They are used
//! by key bindings, widgets, menus and `spiderctl`.

/// Direction for `focus_left`, `shuffle_up`…
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub fn name(self) -> &'static str {
        match self {
            Dir::Left => "left",
            Dir::Right => "right",
            Dir::Up => "up",
            Dir::Down => "down",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Spawn(String),
    Kill,
    KillWindow(u32),
    FocusNext,
    FocusPrev,
    FocusWindow(u32),
    FocusUrgent,
    /// Focus the nearest window in a direction (lazy.layout.left()…).
    FocusDir(Dir),
    /// Move the window in a direction (lazy.layout.shuffle_left()…).
    ShuffleDir(Dir),
    ShuffleNext,
    ShufflePrev,
    SwapMaster,
    NextLayout,
    PrevLayout,
    SetLayout(String),
    /// Layout specific command: grow, shrink, normalize, flip, inc_master…
    Layout(String),
    ToggleFloating,
    ToggleFullscreen,
    ToggleMaximize,
    /// Pins the focused window on every group (it floats and follows its
    /// screen from group to group).
    ToggleSticky,
    ToggleMinimize,
    UnminimizeAll,
    FloatMove(i32, i32),
    FloatResize(i32, i32),
    FloatCenter,
    BringToFront,
    ToGroup(String),
    MoveToGroup(String),
    MoveAndFollow(String),
    NextGroup,
    PrevGroup,
    LastGroup,
    ToScreen(usize),
    NextScreen,
    PrevScreen,
    MoveToScreen(usize),
    ToggleScratchpad(String),
    Menu(String),
    Chord(String),
    ChordExit,
    ToggleBar,
    /// Shows/hides the system tray icons in a popup.
    ToggleSystray,
    Notify(String, String),
    Popup(String),
    ClosePopups,
    Reload,
    Restart,
    Quit,
    /// Several commands separated by `;`.
    Chain(Vec<Cmd>),
}

/// (name, argument, description) — shown by `spiderctl commands`.
pub const HELP: &[(&str, &str, &str)] = &[
    ("spawn", "<shell command>", "run a program"),
    ("kill", "", "close the focused window"),
    ("kill_window", "<id>", "close a window by id"),
    ("focus_next / focus_prev", "", "cycle focus in the group"),
    ("focus_window", "<id>", "focus a window by id"),
    ("focus_urgent", "", "jump to the urgent window"),
    ("focus_left / focus_right / focus_up / focus_down", "", "focus the nearest window in that direction"),
    ("shuffle_left / shuffle_right / shuffle_up / shuffle_down", "", "move the window in that direction"),
    ("grow_left / grow_right / grow_up / grow_down", "", "resize towards a direction"),
    ("toggle_split", "", "columns: stack/unstack the focused column"),
    ("shuffle_next / shuffle_prev", "", "move the window in the layout order"),
    ("swap_master", "", "swap focused window with the master"),
    ("next_layout / prev_layout", "", "cycle layouts"),
    ("set_layout", "<name>", "use a layout by name"),
    ("grow / shrink / normalize / flip / maximize", "", "layout tuning"),
    ("inc_master / dec_master", "", "number of master windows (columns for `columns`)"),
    ("layout", "<cmd>", "send any layout command"),
    ("toggle_floating / toggle_fullscreen / toggle_maximize", "", "window state"),
    ("toggle_minimize / unminimize_all", "", "hide and restore windows"),
    ("toggle_sticky", "", "pin the window on every group (floating)"),
    ("float_move", "<dx> <dy>", "move a floating window"),
    ("float_resize", "<dw> <dh>", "resize a floating window"),
    ("float_center / bring_to_front", "", "floating helpers"),
    ("to_group", "<name>", "show a group on the current screen"),
    ("move_to_group", "<name>", "send the focused window to a group"),
    ("move_and_follow", "<name>", "send the window and follow it"),
    ("next_group / prev_group / last_group", "", "cycle groups"),
    ("to_screen", "<n>", "focus a screen"),
    ("next_screen / prev_screen", "", "cycle screens"),
    ("move_to_screen", "<n>", "send the focused window to a screen"),
    ("toggle_scratchpad", "<name>", "show/hide a scratchpad (dropdown)"),
    ("menu", "<name>", "open a configured menu"),
    ("chord", "<mode>", "enter a key chord / mode"),
    ("chord_exit", "", "leave the current mode"),
    ("toggle_bar", "", "hide/show the bar on the current screen"),
    ("toggle_systray", "", "show/hide the system tray icons in a popup"),
    ("notify", "<title>[|<body>]", "show a notification"),
    ("popup", "<text>", "show a simple text popup"),
    ("close_popups", "", "close every popup"),
    ("reload", "", "reload the configuration"),
    ("restart", "", "re-exec Spider (keeps windows)"),
    ("quit", "", "exit Spider"),
];

impl Cmd {
    pub fn parse(s: &str) -> Result<Cmd, String> {
        let s = s.trim();
        if s.contains(" ; ") {
            return Ok(Cmd::Chain(s.split(" ; ").map(Cmd::parse).collect::<Result<_, _>>()?));
        }
        let (name, arg) = match s.split_once(char::is_whitespace) {
            Some((n, a)) => (n, a.trim()),
            None => (s, ""),
        };
        let need = |what: &str| -> Result<String, String> {
            if arg.is_empty() { Err(format!("`{name}` needs {what}")) } else { Ok(arg.to_string()) }
        };
        let num = |what: &str| -> Result<u32, String> { need(what)?.parse().map_err(|_| format!("`{name}`: bad {what}")) };
        let pair = || -> Result<(i32, i32), String> {
            let v: Vec<i32> = arg.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 2 { Ok((v[0], v[1])) } else { Err(format!("`{name}` needs two numbers")) }
        };
        Ok(match name {
            "spawn" | "exec" => Cmd::Spawn(need("a command")?),
            "kill" | "close" => Cmd::Kill,
            "kill_window" => Cmd::KillWindow(num("a window id")?),
            "focus_next" => Cmd::FocusNext,
            "focus_prev" => Cmd::FocusPrev,
            "focus_left" | "left" => Cmd::FocusDir(Dir::Left),
            "focus_right" | "right" => Cmd::FocusDir(Dir::Right),
            "focus_up" | "up" => Cmd::FocusDir(Dir::Up),
            "focus_down" | "down" => Cmd::FocusDir(Dir::Down),
            "focus_window" => Cmd::FocusWindow(num("a window id")?),
            "focus_urgent" => Cmd::FocusUrgent,
            "shuffle_next" => Cmd::ShuffleNext,
            "shuffle_prev" => Cmd::ShufflePrev,
            "shuffle_left" => Cmd::ShuffleDir(Dir::Left),
            "shuffle_right" => Cmd::ShuffleDir(Dir::Right),
            "shuffle_up" => Cmd::ShuffleDir(Dir::Up),
            "shuffle_down" => Cmd::ShuffleDir(Dir::Down),
            "swap_master" | "swap_main" => Cmd::SwapMaster,
            "next_layout" => Cmd::NextLayout,
            "prev_layout" => Cmd::PrevLayout,
            "set_layout" => Cmd::SetLayout(need("a layout name")?),
            "grow" | "shrink" | "normalize" | "flip" | "maximize" | "inc_master" | "dec_master" | "grow_main"
            | "shrink_main" | "inc_columns" | "dec_columns" | "reset" | "grow_left" | "grow_right" | "grow_up"
            | "grow_down" | "toggle_split" => Cmd::Layout(name.to_string()),
            "layout" => Cmd::Layout(need("a layout command")?),
            "toggle_floating" => Cmd::ToggleFloating,
            "toggle_fullscreen" => Cmd::ToggleFullscreen,
            "toggle_maximize" => Cmd::ToggleMaximize,
            "toggle_sticky" | "sticky" | "pin" => Cmd::ToggleSticky,
            "toggle_minimize" | "minimize" => Cmd::ToggleMinimize,
            "unminimize_all" => Cmd::UnminimizeAll,
            "float_move" => {
                let (a, b) = pair()?;
                Cmd::FloatMove(a, b)
            }
            "float_resize" => {
                let (a, b) = pair()?;
                Cmd::FloatResize(a, b)
            }
            "float_center" | "center" => Cmd::FloatCenter,
            "bring_to_front" => Cmd::BringToFront,
            "to_group" | "view" | "group" => Cmd::ToGroup(need("a group name")?),
            "move_to_group" | "togroup" => Cmd::MoveToGroup(need("a group name")?),
            "move_and_follow" => Cmd::MoveAndFollow(need("a group name")?),
            "next_group" | "screen_next_group" => Cmd::NextGroup,
            "prev_group" | "screen_prev_group" => Cmd::PrevGroup,
            "last_group" | "toggle_group" => Cmd::LastGroup,
            "to_screen" => Cmd::ToScreen(num("a screen index")? as usize),
            "next_screen" => Cmd::NextScreen,
            "prev_screen" => Cmd::PrevScreen,
            "move_to_screen" => Cmd::MoveToScreen(num("a screen index")? as usize),
            "toggle_scratchpad" | "dropdown" | "scratchpad" => Cmd::ToggleScratchpad(need("a scratchpad name")?),
            "menu" => Cmd::Menu(need("a menu name")?),
            "chord" | "mode" => Cmd::Chord(need("a mode name")?),
            "chord_exit" | "mode_exit" => Cmd::ChordExit,
            "toggle_bar" | "hide_show_bar" => Cmd::ToggleBar,
            "toggle_systray" | "systray" => Cmd::ToggleSystray,
            "notify" => {
                let a = need("a title")?;
                let (t, b) = a.split_once('|').unwrap_or((&a, ""));
                Cmd::Notify(t.trim().to_string(), b.trim().to_string())
            }
            "popup" => Cmd::Popup(need("some text")?),
            "close_popups" => Cmd::ClosePopups,
            "reload" | "reload_config" => Cmd::Reload,
            "restart" => Cmd::Restart,
            "quit" | "shutdown" | "exit" => Cmd::Quit,
            other => return Err(format!("unknown command `{other}` (see `spiderctl commands`)")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parsing() {
        assert_eq!(Cmd::parse("spawn alacritty -e htop"), Ok(Cmd::Spawn("alacritty -e htop".into())));
        assert_eq!(Cmd::parse("to_group 3"), Ok(Cmd::ToGroup("3".into())));
        assert_eq!(Cmd::parse("grow"), Ok(Cmd::Layout("grow".into())));
        assert_eq!(Cmd::parse("left"), Ok(Cmd::FocusDir(Dir::Left)));
        assert_eq!(Cmd::parse("shuffle_down"), Ok(Cmd::ShuffleDir(Dir::Down)));
        assert_eq!(Cmd::parse("grow_up"), Ok(Cmd::Layout("grow_up".into())));
        assert_eq!(Cmd::parse("float_move -10 20"), Ok(Cmd::FloatMove(-10, 20)));
        assert_eq!(Cmd::parse("notify Hi | there"), Ok(Cmd::Notify("Hi".into(), "there".into())));
        assert!(matches!(Cmd::parse("next_layout ; notify x"), Ok(Cmd::Chain(v)) if v.len() == 2));
        assert!(Cmd::parse("to_group").is_err());
        assert!(Cmd::parse("dance").is_err());
    }
}
