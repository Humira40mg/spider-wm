use serde::Serialize;

/// Snapshot of the window manager state handed to widgets on every update.
/// The window manager fills one per bar (i.e. per screen).
#[derive(Clone, Debug, Default, Serialize)]
pub struct WmState {
    pub groups: Vec<GroupInfo>,
    /// Index (into `groups`) of the group shown on this bar's screen.
    pub current_group: usize,
    pub screen: usize,
    pub screen_count: usize,
    /// Name of the current layout on this screen.
    pub layout: String,
    /// Title of the focused window on this screen (empty when none).
    pub focused_title: String,
    /// Windows of the current group, in layout order.
    pub windows: Vec<WindowInfo>,
    /// Active key chord / mode, if any.
    pub chord: Option<String>,
    /// Number of system tray icons (for the `systray` widget).
    pub tray_icons: usize,
    pub tray_icon_size: u32,
    pub tray_padding: u32,
    /// Free-form texts set over IPC (`spiderctl set_var <name> <text>`),
    /// shown by `var` widgets — e.g. what an AI agent is doing.
    pub vars: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct GroupInfo {
    pub name: String,
    pub label: String,
    pub windows: usize,
    pub urgent: bool,
    /// Screen this group is displayed on.
    pub screen: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub class: String,
    pub focused: bool,
    pub floating: bool,
    pub urgent: bool,
}
