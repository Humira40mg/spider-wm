# 🕷 Spider Window Manager

A **tiling window manager for X11, written entirely in Rust**, inspired by [Qtile](https://github.com/qtile/qtile) and [qtile-extras](https://github.com/elParaguayo/qtile-extras).

The repository contains two crates:

| Crate | Role | Qtile equivalent |
|---|---|---|
| [`spider-wm`](crates/spider-wm) | the window manager, its config and `spiderctl` | `libqtile` |
| [`spider-extra`](crates/spider-extra) | the drawing, **widget**, **bar** and **popup** library | `qtile-extras` + `libqtile.widget` |

![Popups, menu and notifications](docs/screenshots/popups.png)

## Features

**Window management**
- 12 layouts: `columns` (Qtile's actual `Columns`: resizable columns, `shuffle_left/right` that creates a new column at the edge, `toggle_split`), `monadtall`, `monadwide`, `max`, `bsp`, `spiral`, `matrix`, `ratiotile`, `verticaltile`, `centermaster`, `floating` (plus the `tile` alias). All resizable (`grow_left/right/up/down`, `normalize`, `flip`, `inc_master`…)
- **Directional** focus and movement like `lazy.layout.left()`: `left`/`right`/`up`/`down`, `shuffle_left`…, based on the actual window positions (every layout, floating windows included)
- Groups (workspaces) with automatic assignment rules, spawn-on-first-show commands, and swapping between screens like Qtile
- Multi-monitor (RandR, with Xinerama fallback), one bar per screen
- Floating windows: move and resize with the mouse (`mod+left click` / `mod+right click`; resizing grabs the corner or edge nearest the pointer), centering, keyboard movement, drag across screens
- Tiled windows: drag the gap between two windows with the left button to move their border (`columns`, `monadtall`, `monadwide`, `tile`); the cursor turns into ↔/↕ over a draggable gap
- **Sticky windows**: `toggle_sticky` (`mod+shift+` the key left of `1`) pins a window on every group; it floats and follows its screen from group to group (EWMH `_NET_WM_STATE_STICKY`, rule option `sticky = true`)
- Fullscreen, maximize, minimize, urgency (border and widget)
- **Scratchpads** (Qtile's `DropDown`) that follow the current group
- **Key chords** / modes (`chord resize`, then `h`/`l`…, `Escape` to leave)
- Every X11 key name (`eacute`, `ampersand`, `XF86AudioMute`…) or the character itself (`mod+é`). The `mod+1`…`mod+9` bindings also work on **AZERTY** keyboards (where the "1" key produces "&"). `code:49` binds a physical key whatever the layout (49 = left of `1`)
- **System tray** (XEMBED): a `systray` widget in the bar, or a popup with the `toggle_systray` command
- `rules`: floating, group, size and centering by window class, title or type
- `keep_rendered`: windows that must keep drawing while their group is hidden (Wine apps, games, 3D viewports captured by tools) stay mapped off-screen at their size instead of being unmapped/Iconic
- `focus_on_window_activation` (`smart` by default, as in Qtile): apps asking for focus and new windows opening on another screen do not drag you away; they are marked urgent instead
- EWMH/ICCCM: `_NET_ACTIVE_WINDOW`, `_NET_WM_STATE_FULLSCREEN`, `_NET_CURRENT_DESKTOP`, struts of external docks (polybar…), `WM_DELETE_WINDOW`, `WM_TAKE_FOCUS`, dialogs and transient windows floating
- Live config reload (`mod+ctrl+r`); errors are shown as a notification instead of crashing
- In-place `restart` that keeps windows and groups, even after the binary was updated
- IPC over a Unix socket and the `spiderctl` CLI (the equivalent of `qtile cmd-obj`)
- **MCP server** (`spider-mcp`) so AI agents like Claude Code can see and drive the desktop, with a policy you control

**Bar and widgets (`spider-extra`)**
- Floating or docked bar, rounded, with a gradient or border, at the top or bottom
- Widgets: `groupbox`, `systray`, `animated_image` (animated GIF, optionally paused on battery), `window_name`, `tasklist`, `current_layout`, `window_count`, `chord`, `clock` (calendar on click), `cpu`, `memory`, `battery`, `volume` (scroll wheel, mute, popup with a slider), `net`, `load`, `thermal`, `backlight`, `disk`, `graph` (CPU/RAM/network), `analogue_clock`, `image` (PNG, JPEG, WebP, SVG), `launcher`, `script` (any shell command, run in the background), `text`, `spacer`, `sep`, `quick_exit`
- qtile-extras style **decorations** on any widget: rounded rectangle, gradient, border, underline, *powerline* (arrows, rounded, slashes)
- **Custom widgets**: in TOML (the `script` widget) without recompiling, or in Rust through the `Widget` trait (`next_poll()` for animations)
- Partial redraw: only the widget that changed is redrawn and sent to the X server (clock, GIF…), not the whole bar

**Popups (`spider-extra::popup`)**
- Declarative toolkit: title, text (with word wrap), buttons, button rows, progress bar, **horizontal or vertical** sliders, images (PNG, JPEG, WebP, SVG), separator, free-form drawing area
- Stacked placement, or **relative** placement like `PopupRelativeLayout` (`Popup::place(x, y, w, h, item)` in fractions)
- **Rust callbacks** (`on_click`, `on_change`) and named items that can be changed while the popup is open (`set_text`, `set_value`… like `update_controls`), periodic refresh (`refresh_every`)
- `hide_on_mouse_leave`: closes when the pointer leaves the popup
- Truly rounded corners (SHAPE extension, no compositor needed)
- Keyboard (arrows, Tab, Enter, Escape) and mouse (hover, click, drag) navigation
- `Menu` (power menus, app menus…), stacked `Notification`s, popups anchored under the clicked widget, timeouts
- Usable **from the WM**, **from a widget**, **from a script** (`spiderctl popup-json`) or **from any Rust program**, even under another WM (`run_standalone`)

## Installation

Requires Rust ≥ 1.88. No system library is needed: the `x11rb` crate speaks the X11 protocol directly, and rendering is pure Rust with `tiny-skia` and `fontdue`.

```bash
git clone https://github.com/Humira40mg/spider-wm
cd spider-wm
cargo build --release
sudo install -Dm755 target/release/spider-wm target/release/spiderctl target/release/spider-mcp -t /usr/local/bin
sudo install -Dm644 spider.desktop /usr/share/xsessions/spider.desktop   # for GDM/SDDM/LightDM/Ly
```

Without a display manager, add `exec spider-wm` to `~/.xinitrc`.

To try it without leaving your current session:

```bash
Xephyr :5 -screen 1280x800 &
DISPLAY=:5 target/release/spider-wm
```

## Configuration

```bash
mkdir -p ~/.config/spider
spiderctl default-config > ~/.config/spider/config.toml
spider-wm --check            # validates the file without starting the WM
```

The default config ([`crates/spider-wm/config/default.toml`](crates/spider-wm/config/default.toml)) is commented and follows Qtile's default key bindings. Excerpts:

```toml
[general]
modkey = "mod4"          # Super
margin = 4               # gap between windows

[[keys]]
keys = "mod+Return"
command = "spawn alacritty"

[[groups]]
name = "9"
matches = [{ class = "discord" }]

[[scratchpads]]
name = "term"
command = "alacritty --class spider-scratch"
class = "spider-scratch"

[[bar.widgets]]
type = "script"                       # custom widget, no recompilation
command = "curl -s 'wttr.in/Paris?format=%t'"
interval = 600
on_click = "spawn firefox https://wttr.in/Paris"
decorations = [{ type = "powerline", color = "#313244", shape = "arrow_right" }]
```

All commands (`spiderctl commands`): `spawn`, `kill`, `focus_next`, `shuffle_next`, `swap_master`, `next_layout`, `set_layout`, `grow`, `shrink`, `normalize`, `flip`, `toggle_floating`, `toggle_fullscreen`, `toggle_maximize`, `to_group`, `move_to_group`, `move_and_follow`, `next_group`, `last_group`, `to_screen`, `move_to_screen`, `toggle_scratchpad`, `menu`, `chord`, `toggle_bar`, `notify`, `popup`, `reload`, `restart`, `quit`… Chain several commands with ` ; `.

## Writing your own widgets in Rust

Just like Qtile's Python config, your config can be a Rust program (see [`examples/custom_config.rs`](crates/spider-wm/examples/custom_config.rs), which implements a hand-drawn Pomodoro timer):

```rust
use spider_extra::widget::{builtin, GroupBox, TextBox, Decorated};
use spider_extra::Color;
use std::time::Duration;

fn main() {
    let cfg = spider_wm::Config::default_config().widgets(|_screen| vec![
        Box::new(GroupBox::default()),
        Box::new(builtin::window_name()),
        // Any closure becomes a widget:
        Box::new(TextBox::new("uptime").source(Some(Duration::from_secs(60)), |_state| {
            let up = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
            format!("up {}s", up.split('.').next().unwrap_or("?"))
        })),
        Box::new(Decorated::new(builtin::clock("%H:%M")).rect(Color::hex("#89b4fa").unwrap(), 8.0)),
    ]);
    spider_wm::run(cfg).unwrap();
}
```

For full control (drawing, mouse, popups), implement the trait:

```rust
pub trait Widget {
    fn name(&self) -> &str;
    fn length(&mut self, ctx: &DrawCtx) -> Length;            // Fixed(px) or Stretch
    fn poll(&mut self, state: &WmState) -> bool;              // true = needs redraw
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx);
    fn click(&mut self, button: u8, x: f32, ctx: &DrawCtx) -> Option<WidgetAction>;
}
```

![Custom widget](docs/screenshots/custom-widget.png)

## Popups

```rust
use spider_extra::popup::{Popup, run_standalone};

let p = Popup::new("backup")
    .width(340)
    .title("Backup")
    .text("Copying to the NAS…")
    .progress(0.65)
    .slider("spawn wpctl set-volume @DEFAULT_AUDIO_SINK@ {}%", 0.4)
    .buttons(&[("ok", "OK"), ("cancel", "Cancel")]);
let events = run_standalone(p)?;   // works even under another WM
```

From a widget, return `WidgetAction::Popup(Box::new(popup))`: it opens under the widget. From a shell script:

```bash
spiderctl notify "Build finished" "cargo build in 12 s"
spiderctl popup-json '{"title":"Backup","progress":0.6,"position":"bottom_right",
  "buttons":[{"label":"Open","command":"spawn thunar ~/backup"}]}'
```

![Calendar](docs/screenshots/calendar.png)

## AI agents (MCP)

`spider-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server: it lets an agent such as Claude Code look at your desktop and act on it, through Spider's IPC socket.

```bash
claude mcp add spiderWM -- spider-mcp
```

| Tool | What it does |
|---|---|
| `get_state`, `list_windows` | screens, groups, layout, every window (class, group, visibility, geometry…) |
| `run_command` | any Spider command: `focus_window <id>`, `to_group 3`, `set_layout max`… |
| `ask` | a question in a popup on your desktop; returns the button you click |
| `notify` | a notification |
| `set_status` | a text in your bar (`var` widget) saying what the agent is doing, gone after 10 s by default |
| `screenshot` | a screen or one window, even on a hidden group (with picom and `keep_rendered`) |
| `wait_for_window` | waits for a window to appear, e.g. after `spawn` |

What the agent may do is up to you, in the config:

```toml
[mcp]
allow_commands = true          # never quit/restart/reload
allow_spawn = false            # spawn = any shell command, off by default
allow_screenshots = true
screenshot_exclude = ["discord", "signal"]   # refused, and blacked out on screen captures
allow_ask = true
```

`ask` and `set_var` work from shell scripts too:

```bash
[ "$(spiderctl ask '{"question":"Deploy to prod?","buttons":["Yes","No"]}')" = Yes ] && ./deploy.sh
spiderctl set_var status "backup 42%"           # until changed
spiderctl set_var_for 10 status "backup done"  # gone after 10 s
```

## Architecture

```
crates/
├── spider-extra/         reusable library
│   ├── draw.rs           canvas (tiny-skia) + text (fontdue, fallback fonts)
│   ├── bar.rs            bar layout and rendering
│   ├── images.rs         image loading (PNG/JPEG/WebP/GIF/SVG), cached
│   ├── widget/           Widget trait, built-in widgets, decorations, TOML spec
│   ├── popup.rs          popup toolkit, menus, notifications, PopupManager
│   └── x.rs              sending a canvas to X11, SHAPE masks
└── spider-wm/
    ├── wm.rs             core: X11 events, groups, screens, focus, EWMH
    ├── layout.rs         layouts (pure functions, tested)
    ├── tray.rs           XEMBED system tray
    ├── config.rs         TOML config + Rust API
    ├── command.rs        commands (the equivalent of lazy.*)
    ├── keys.rs           key binding parsing, keysyms
    ├── ipc.rs            Unix socket, JSON popups
    ├── mcp.rs            MCP server: tools, policy, screenshots
    └── bin/              spiderctl, spider-mcp
```

The core follows a simple principle: every command changes the model (clients, groups, screens), then `refresh()` pushes that model to the X server, sending only what changed. The main loop `poll()`s the X socket and the IPC socket, and otherwise wakes up twice per second for widgets, or sooner when one asks for it (`next_poll`, e.g. the next GIF frame).

## Current limitations

What Qtile has that Spider doesn't yet:
- **Wayland**: Spider only runs on X11.
- **StatusNotifierItem** (D-Bus tray icons of newer apps): only the XEMBED tray is supported.
- **D-Bus notification daemon**: notifications go through `spiderctl notify` or the Rust API. Spider doesn't replace dunst yet.
- `Plasma`, `TreeTab`, `Stack`, `Slice`, `Zoomy` layouts: not implemented (the `Layout::arrange_windows` interface now allows layouts that track individual windows).
- No compositing: opacity and shadows need an external compositor (picom).

## Tests

```bash
cargo test     # layouts, config/key/command parsing, popups, widgets
cargo clippy --all-targets
```

`examples/testwin.rs` is a minimal X client for testing the WM in Xvfb or Xephyr without real applications.

## License

MIT
