//! Ready-made text widgets. Each returns a [`TextBox`] you can further tweak
//! with the builder methods (`.fg()`, `.format()`, `.on_left()`…).

use super::sys::{self, AsyncCommand, CpuStat, NetStat};
use super::{TextBox, WidgetAction};
use crate::color::Color;
use crate::draw::Align;
use crate::popup::Popup;
use std::time::Duration;

const SEC: Option<Duration> = Some(Duration::from_secs(1));

/// Clock using a `chrono` format string (default `%a %d %b  %H:%M`).
/// Left click opens a calendar popup.
pub fn clock(format: &str) -> TextBox {
    let fmt = if format.is_empty() { "%a %d %b  %H:%M".to_string() } else { format.to_string() };
    TextBox::new("clock")
        .source(SEC, move |_| chrono::Local::now().format(&fmt).to_string())
        .on_click_with(1, |_| Some(WidgetAction::Popup(Box::new(calendar_popup()))))
}

/// A month calendar popup (the classic Qtile-extras click-on-clock popup).
pub fn calendar_popup() -> Popup {
    use chrono::{Datelike, Local, NaiveDate};
    let today = Local::now().date_naive();
    let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
    let offset = first.weekday().num_days_from_monday() as usize;
    let days = {
        let (y, m) = if today.month() == 12 { (today.year() + 1, 1) } else { (today.year(), today.month() + 1) };
        NaiveDate::from_ymd_opt(y, m, 1).unwrap().pred_opt().unwrap().day() as usize
    };
    let day = today.day() as usize;
    let p = Popup::new("calendar").width(280).timeout(Duration::from_secs(15)).title(&today.format("%B %Y").to_string());
    let theme = p.theme.clone();
    let rows = (offset + days).div_ceil(7) + 1;
    p.custom(rows as f32 * 30.0, move |cv, x, y, w, _h| {
        let cell = w / 7.0;
        let dim = theme.text_color(theme.dim);
        for (i, hd) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
            cv.draw_text_in(hd, x + i as f32 * cell, cell, y + 15.0, &dim, Align::Center);
        }
        for d in 1..=days {
            let idx = offset + d - 1;
            let cx = x + (idx % 7) as f32 * cell;
            let cy = y + ((idx / 7) + 1) as f32 * 30.0 + 15.0;
            let style = if d == day {
                cv.fill_circle(cx + cell / 2.0, cy, 13.0, theme.accent);
                theme.text_color(theme.bg)
            } else {
                theme.text()
            };
            cv.draw_text_in(&d.to_string(), cx, cell, cy, &style, Align::Center);
        }
    })
}

/// CPU usage in percent.
pub fn cpu() -> TextBox {
    let mut st = CpuStat::default();
    TextBox::new("cpu")
        .source(SEC, move |_| format!("CPU {:>2.0}%", st.usage()))
        .min_width(70.0)
}

/// Used memory.
pub fn memory() -> TextBox {
    TextBox::new("memory").source(Some(Duration::from_secs(2)), |_| {
        let (u, t) = sys::memory();
        format!("RAM {:.1}/{:.0}G", u as f64 / 1048576.0, t as f64 / 1048576.0)
    })
}

/// Battery level with charging indicator; turns red under 15%.
pub fn battery() -> TextBox {
    TextBox::new("battery")
        .source(Some(Duration::from_secs(10)), |_| match sys::battery(None) {
            Some(b) => {
                let icon = match b.status.as_str() {
                    "Charging" => "⚡",
                    "Full" => "🔌",
                    _ => "",
                };
                format!("BAT {}%{icon}", b.percent)
            }
            None => String::new(),
        })
        .color_by(|t| {
            let p: u32 = t.trim_start_matches("BAT ").trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?;
            (p < 15).then_some(Color::rgb(0xf3, 0x8b, 0xa8))
        })
}

/// Volume via `wpctl` (PipeWire), falling back to `pamixer`, then `amixer`.
/// Scroll to change volume, click to mute, right click opens a slider popup.
pub fn volume() -> TextBox {
    let job = AsyncCommand::new();
    let get = "wpctl get-volume @DEFAULT_AUDIO_SINK@ 2>/dev/null || pamixer --get-volume-human 2>/dev/null || amixer get Master | tail -n1";
    TextBox::new("volume")
        .source(Some(Duration::from_millis(1500)), move |_| {
            job.trigger(get);
            match sys::parse_volume(&job.latest()) {
                Some((_, true)) => "VOL muted".into(),
                Some((v, false)) => format!("VOL {v}%"),
                None => String::new(),
            }
        })
        .on_click(1, WidgetAction::Spawn("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle || pamixer -t || amixer set Master toggle".into()))
        .on_click(4, WidgetAction::Spawn("wpctl set-volume -l 1.5 @DEFAULT_AUDIO_SINK@ 5%+ || pamixer -i 5 || amixer set Master 5%+".into()))
        .on_click(5, WidgetAction::Spawn("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%- || pamixer -d 5 || amixer set Master 5%-".into()))
        .on_click_with(3, |_| {
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg("wpctl get-volume @DEFAULT_AUDIO_SINK@ 2>/dev/null || pamixer --get-volume-human")
                .output()
                .ok()?;
            let (v, _) = sys::parse_volume(&String::from_utf8_lossy(&out.stdout)).unwrap_or((50, false));
            Some(WidgetAction::Popup(Box::new(
                Popup::new("volume")
                    .width(280)
                    .close_on_click(false)
                    .commands(true)
                    .timeout(Duration::from_secs(6))
                    .title("Volume")
                    .slider("spawn wpctl set-volume @DEFAULT_AUDIO_SINK@ {}%", v as f32 / 100.0)
                    .buttons(&[("spawn wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle", "Mute"), ("spawn pavucontrol", "Mixer…")]),
            )))
        })
}

/// Download / upload rates.
pub fn net(iface: Option<String>) -> TextBox {
    let mut st = NetStat::default();
    TextBox::new("net")
        .source(SEC, move |_| {
            let (d, u) = st.rates(iface.as_deref());
            format!("↓{} ↑{}", sys::human_bytes(d), sys::human_bytes(u))
        })
        .min_width(120.0)
}

/// Output (first line) of a shell command, refreshed every `interval`.
/// The command runs in a background thread.
pub fn script(cmd: &str, interval: Duration) -> TextBox {
    let job = AsyncCommand::new();
    let cmd = cmd.to_string();
    TextBox::new("script").source(Some(interval), move |_| {
        job.trigger(&cmd);
        job.latest()
    })
}

/// 1/5/15 minute load average.
pub fn load() -> TextBox {
    TextBox::new("load").source(Some(Duration::from_secs(5)), |_| {
        let s = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        format!("LOAD {}", s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
    })
}

/// CPU temperature.
pub fn thermal(zone: Option<String>) -> TextBox {
    let zone = zone.unwrap_or_else(|| "thermal_zone0".into());
    TextBox::new("thermal").source(Some(Duration::from_secs(3)), move |_| {
        sys::thermal(&zone).map(|t| format!("{t:.0}°C")).unwrap_or_default()
    })
}

/// Backlight brightness, scroll to change (uses `brightnessctl`).
pub fn backlight() -> TextBox {
    TextBox::new("backlight")
        .source(Some(Duration::from_secs(2)), |_| sys::backlight().map(|b| format!("☀ {b}%")).unwrap_or_default())
        .on_click(4, WidgetAction::Spawn("brightnessctl set +5%".into()))
        .on_click(5, WidgetAction::Spawn("brightnessctl set 5%-".into()))
}

/// Disk usage of a mount point.
pub fn disk(path: Option<String>) -> TextBox {
    let path = path.unwrap_or_else(|| "/".into());
    TextBox::new("disk").source(Some(Duration::from_secs(30)), move |_| {
        sys::disk_usage(&path)
            .map(|(u, t)| format!("{path} {:.0}%", 100.0 * u / t.max(1.0)))
            .unwrap_or_default()
    })
}

/// Name of the current layout; click cycles layouts.
pub fn current_layout() -> TextBox {
    TextBox::new("current_layout")
        .source(None, |s| s.layout.clone())
        .on_left("next_layout")
        .on_click(3, WidgetAction::Command("prev_layout".into()))
}

/// Title of the focused window. Stretches to fill the bar.
pub fn window_name() -> TextBox {
    TextBox::new("window_name").source(None, |s| s.focused_title.clone()).stretch(true).align(Align::Left)
}

/// Number of windows in the current group.
pub fn window_count() -> TextBox {
    TextBox::new("window_count").source(None, |s| {
        let n = s.windows.len();
        if n == 0 { String::new() } else { format!("[{n}]") }
    })
}

/// Shows the active key chord / mode.
pub fn chord() -> TextBox {
    TextBox::new("chord")
        .source(None, |s| s.chord.clone().unwrap_or_default())
        .fg(Color::rgb(0xf9, 0xe2, 0xaf))
}

/// Text set over IPC with `spiderctl set_var <name> <text>` (hidden when
/// empty). The MCP server uses the `status` variable.
pub fn var(name: &str) -> TextBox {
    let name = name.to_string();
    TextBox::new("var").source(None, move |s| s.vars.get(&name).cloned().unwrap_or_default())
}

/// Static text.
pub fn text(t: &str) -> TextBox {
    TextBox::new("text").text(t)
}

/// Clickable launcher button (`label` runs `cmd`).
pub fn launcher(label: &str, cmd: &str) -> TextBox {
    TextBox::new("launcher").text(label).on_click(1, WidgetAction::Spawn(cmd.to_string()))
}

/// Button that opens a configured menu (e.g. `menu power`).
pub fn quick_exit() -> TextBox {
    TextBox::new("quick_exit").text("⏻").on_left("menu power")
}
