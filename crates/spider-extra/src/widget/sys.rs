//! System readers used by the built-in widgets (Linux `/proc` and `/sys`).

use std::sync::{Arc, Mutex};
use std::time::Instant;

/// CPU usage tracker based on `/proc/stat` deltas.
#[derive(Default)]
pub struct CpuStat {
    prev: Option<(u64, u64)>,
}

impl CpuStat {
    /// Usage in percent since the previous call.
    pub fn usage(&mut self) -> f32 {
        let Ok(s) = std::fs::read_to_string("/proc/stat") else { return 0.0 };
        let Some(line) = s.lines().next() else { return 0.0 };
        let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        if v.len() < 4 {
            return 0.0;
        }
        let idle = v[3] + v.get(4).copied().unwrap_or(0);
        let total: u64 = v.iter().sum();
        let r = match self.prev {
            Some((pt, pi)) if total > pt => {
                let dt = (total - pt) as f32;
                let di = idle.saturating_sub(pi) as f32;
                100.0 * (dt - di) / dt
            }
            _ => 0.0,
        };
        self.prev = Some((total, idle));
        r
    }
}

/// (used, total) memory in KiB.
pub fn memory() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let total = get("MemTotal:");
    let avail = get("MemAvailable:");
    (total.saturating_sub(avail), total)
}

pub struct Battery {
    pub percent: u32,
    pub status: String,
}

pub fn battery(name: Option<&str>) -> Option<Battery> {
    let base = std::path::Path::new("/sys/class/power_supply");
    let dir = match name {
        Some(n) => base.join(n),
        None => std::fs::read_dir(base)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("BAT")))?,
    };
    let percent = std::fs::read_to_string(dir.join("capacity")).ok()?.trim().parse().ok()?;
    let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default().trim().to_string();
    Some(Battery { percent, status })
}

/// True when the machine runs on mains power (or has no battery).
pub fn on_ac_power() -> bool {
    let Ok(rd) = std::fs::read_dir("/sys/class/power_supply") else { return true };
    for e in rd.flatten() {
        let t = std::fs::read_to_string(e.path().join("type")).unwrap_or_default();
        if matches!(t.trim(), "Mains" | "USB") {
            if let Ok(o) = std::fs::read_to_string(e.path().join("online")) {
                return o.trim() == "1";
            }
        }
    }
    true
}

/// Network throughput tracker (`/proc/net/dev`).
#[derive(Default)]
pub struct NetStat {
    prev: Option<(u64, u64, Instant)>,
}

impl NetStat {
    /// (download, upload) in bytes/second, summed over `iface` or all
    /// non-loopback interfaces.
    pub fn rates(&mut self, iface: Option<&str>) -> (f64, f64) {
        let s = std::fs::read_to_string("/proc/net/dev").unwrap_or_default();
        let (mut rx, mut tx) = (0u64, 0u64);
        for l in s.lines().skip(2) {
            let Some((name, rest)) = l.split_once(':') else { continue };
            let name = name.trim();
            if name == "lo" || iface.is_some_and(|i| i != name) {
                continue;
            }
            let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() >= 9 {
                rx += v[0];
                tx += v[8];
            }
        }
        let now = Instant::now();
        let r = match self.prev {
            Some((prx, ptx, t)) => {
                let dt = now.duration_since(t).as_secs_f64().max(0.001);
                (rx.saturating_sub(prx) as f64 / dt, tx.saturating_sub(ptx) as f64 / dt)
            }
            None => (0.0, 0.0),
        };
        self.prev = Some((rx, tx, now));
        r
    }
}

pub fn human_bytes(b: f64) -> String {
    const U: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut v = b;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0}{}", U[i])
    } else {
        format!("{v:.1}{}", U[i])
    }
}

/// Temperature in °C from `/sys/class/thermal/<zone>/temp`.
pub fn thermal(zone: &str) -> Option<f32> {
    let s = std::fs::read_to_string(format!("/sys/class/thermal/{zone}/temp")).ok()?;
    Some(s.trim().parse::<f32>().ok()? / 1000.0)
}

/// Backlight percentage of the first device in `/sys/class/backlight`.
pub fn backlight() -> Option<u32> {
    let dir = std::fs::read_dir("/sys/class/backlight").ok()?.filter_map(|e| e.ok()).next()?.path();
    let cur: f64 = std::fs::read_to_string(dir.join("brightness")).ok()?.trim().parse().ok()?;
    let max: f64 = std::fs::read_to_string(dir.join("max_brightness")).ok()?.trim().parse().ok()?;
    Some((100.0 * cur / max.max(1.0)).round() as u32)
}

/// Disk usage percent for a mount point (statvfs).
pub fn disk_usage(path: &str) -> Option<(f64, f64)> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let total = st.f_blocks as f64 * st.f_frsize as f64;
    let free = st.f_bavail as f64 * st.f_frsize as f64;
    Some((total - free, total))
}

/// Runs a shell command in a background thread and keeps its latest output,
/// so slow scripts never block the window manager.
#[derive(Clone, Default)]
pub struct AsyncCommand {
    out: Arc<Mutex<(String, bool)>>,
}

impl AsyncCommand {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts the command unless a previous run is still going.
    pub fn trigger(&self, cmd: &str) {
        {
            let mut g = self.out.lock().unwrap();
            if g.1 {
                return;
            }
            g.1 = true;
        }
        let out = self.out.clone();
        let cmd = cmd.to_string();
        std::thread::spawn(move || {
            let r = std::process::Command::new("sh").arg("-c").arg(&cmd).output();
            let text = r
                .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string())
                .unwrap_or_default();
            *out.lock().unwrap() = (text, false);
        });
    }

    pub fn latest(&self) -> String {
        self.out.lock().unwrap().0.clone()
    }
}

/// Parses the output of `wpctl get-volume`, `pamixer` or `amixer`.
pub fn parse_volume(s: &str) -> Option<(u32, bool)> {
    let muted = s.contains("MUTED") || s.contains("[off]") || s.trim() == "muted";
    if let Some(rest) = s.strip_prefix("Volume: ") {
        let v: f32 = rest.split_whitespace().next()?.parse().ok()?;
        return Some(((v * 100.0).round() as u32, muted));
    }
    if let Some(i) = s.find('%') {
        let start = s[..i].rfind(|c: char| !c.is_ascii_digit()).map(|j| j + 1).unwrap_or(0);
        return Some((s[start..i].parse().ok()?, muted));
    }
    if muted {
        return Some((0, true));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volume_parsing() {
        assert_eq!(parse_volume("Volume: 0.40"), Some((40, false)));
        assert_eq!(parse_volume("Volume: 0.55 [MUTED]"), Some((55, true)));
        assert_eq!(parse_volume("  Front Left: Playback 39321 [60%] [on]"), Some((60, false)));
        assert_eq!(parse_volume("75%"), Some((75, false)));
    }
    #[test]
    fn bytes() {
        assert_eq!(human_bytes(512.0), "512B");
        assert_eq!(human_bytes(2048.0), "2.0K");
    }
}
