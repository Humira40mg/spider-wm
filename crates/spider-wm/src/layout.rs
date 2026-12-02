//! Tiling layouts. A layout is a pure function from "n windows in an area"
//! to rectangles, plus a few tunable parameters changed by commands.

use crate::config::LayoutSpec;
use spider_extra::Rect;

/// Result of a layout pass.
#[derive(Debug, Default, Clone)]
pub struct Arrangement {
    /// One rect per tiled window (outer geometry, borders included).
    pub rects: Vec<Rect>,
    /// Only the focused window is meaningful (Max): raise it.
    pub only_focused: bool,
    /// Windows keep their own geometry (Floating layout).
    pub floating: bool,
}

pub trait Layout {
    fn name(&self) -> &'static str;
    /// `focus` is the index of the focused tiled window (0 if none).
    fn arrange(&self, n: usize, area: Rect, focus: usize) -> Arrangement;
    /// Layout specific command (`grow`, `shrink`, `normalize`, `flip`,
    /// `inc_master`, `dec_master`, `inc_columns`, `dec_columns`).
    /// Returns true when the layout changed.
    fn command(&mut self, _cmd: &str, _focus: usize, _n: usize) -> bool {
        false
    }
    fn margin(&self) -> i32;
    fn clone_box(&self) -> Box<dyn Layout>;
}

/// All layout names, for documentation and `spiderctl layouts`.
pub const LAYOUTS: &[&str] = &[
    "monadtall", "monadwide", "tile", "max", "floating", "columns", "matrix", "ratiotile", "verticaltile",
    "bsp", "spiral", "centermaster",
];

/// Instantiates a layout from its configuration.
pub fn from_spec(spec: &LayoutSpec, default_margin: i32) -> Option<Box<dyn Layout>> {
    let m = spec.margin.unwrap_or(default_margin);
    let ratio = spec.ratio;
    Some(match spec.name.as_str() {
        "monadtall" | "tile" | "tall" => Box::new(MasterStack::new("monadtall", false, m, ratio, spec.nmaster)),
        "monadwide" | "wide" => Box::new(MasterStack::new("monadwide", true, m, ratio, spec.nmaster)),
        "max" | "monocle" => Box::new(Max { margin: m }),
        "floating" => Box::new(Floating),
        "columns" => Box::new(Columns { margin: m, columns: spec.columns.unwrap_or(2).max(1) }),
        "matrix" | "grid" => Box::new(Matrix { margin: m }),
        "ratiotile" => Box::new(RatioTile { margin: m, ratio: ratio.unwrap_or(1.618) }),
        "verticaltile" => Box::new(VerticalTile { margin: m, ratio: ratio.unwrap_or(0.0) }),
        "bsp" | "dwindle" => Box::new(Bsp { margin: m, ratio: ratio.unwrap_or(0.5), spiral: false }),
        "spiral" | "fibonacci" => Box::new(Bsp { margin: m, ratio: ratio.unwrap_or(0.5), spiral: true }),
        "centermaster" | "centered" => Box::new(CenterMaster { margin: m, ratio: ratio.unwrap_or(0.5) }),
        _ => return None,
    })
}

fn gap(r: Rect, m: i32) -> Rect {
    if m == 0 { r } else { r.shrink(m) }
}

/// Splits `len` into chunks proportional to `weights`, returning (offset, size).
fn split(len: u32, weights: &[f32]) -> Vec<(i32, u32)> {
    let total: f32 = weights.iter().sum::<f32>().max(0.0001);
    let mut out = Vec::with_capacity(weights.len());
    let mut acc = 0.0f32;
    let mut prev = 0i32;
    for (i, w) in weights.iter().enumerate() {
        acc += w;
        let end = if i + 1 == weights.len() { len as i32 } else { (len as f32 * acc / total).round() as i32 };
        out.push((prev, (end - prev).max(1) as u32));
        prev = end;
    }
    out
}

fn even(n: usize) -> Vec<f32> {
    vec![1.0; n]
}

// ---------------------------------------------------------------------------

/// MonadTall / MonadWide / Tile: master area + stack, resizable per window.
#[derive(Clone)]
pub struct MasterStack {
    name: &'static str,
    wide: bool,
    margin: i32,
    ratio: f32,
    default_ratio: f32,
    nmaster: usize,
    flip: bool,
    weights: Vec<f32>,
}

impl MasterStack {
    pub fn new(name: &'static str, wide: bool, margin: i32, ratio: Option<f32>, nmaster: Option<usize>) -> Self {
        let r = ratio.unwrap_or(0.55).clamp(0.1, 0.9);
        MasterStack { name, wide, margin, ratio: r, default_ratio: r, nmaster: nmaster.unwrap_or(1), flip: false, weights: Vec::new() }
    }

    fn weight(&self, i: usize) -> f32 {
        self.weights.get(i).copied().unwrap_or(1.0)
    }

    /// Builds a rect from (main-axis offset/size, cross-axis offset/size).
    fn mk(&self, area: Rect, a: (i32, u32), b: (i32, u32)) -> Rect {
        if self.wide {
            Rect::new(area.x + b.0, area.y + a.0, b.1, a.1)
        } else {
            Rect::new(area.x + a.0, area.y + b.0, a.1, b.1)
        }
    }
}

impl Layout for MasterStack {
    fn name(&self) -> &'static str {
        self.name
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }

    fn arrange(&self, n: usize, area: Rect, _focus: usize) -> Arrangement {
        if n == 0 {
            return Arrangement::default();
        }
        let (main_len, cross_len) = if self.wide { (area.h, area.w) } else { (area.w, area.h) };
        let nm = self.nmaster.min(n);
        let ns = n - nm;
        let mut rects = Vec::with_capacity(n);
        let master_len = if nm == 0 || ns == 0 { main_len } else { (main_len as f32 * self.ratio).round() as u32 };
        let (m_off, s_off) = if self.flip { (main_len - master_len, 0) } else { (0, master_len) };
        if nm > 0 {
            let w: Vec<f32> = (0..nm).map(|i| self.weight(i)).collect();
            for (o, s) in split(cross_len, &w) {
                rects.push(self.mk(area, (m_off as i32, master_len), (o, s)));
            }
        }
        if ns > 0 {
            let stack_len = if nm == 0 { main_len } else { main_len - master_len };
            let w: Vec<f32> = (nm..n).map(|i| self.weight(i)).collect();
            for (o, s) in split(cross_len, &w) {
                rects.push(self.mk(area, (if nm == 0 { 0 } else { s_off as i32 }, stack_len), (o, s)));
            }
        }
        Arrangement { rects: rects.into_iter().map(|r| gap(r, self.margin)).collect(), ..Default::default() }
    }

    fn command(&mut self, cmd: &str, focus: usize, n: usize) -> bool {
        let is_master = focus < self.nmaster;
        if self.weights.len() < n {
            self.weights.resize(n, 1.0);
        }
        match cmd {
            "grow" | "grow_main" if is_master || cmd == "grow_main" => {
                self.ratio = (self.ratio + if self.flip { -0.05 } else { 0.05 }).clamp(0.1, 0.9)
            }
            "shrink" | "shrink_main" if is_master || cmd == "shrink_main" => {
                self.ratio = (self.ratio - if self.flip { -0.05 } else { 0.05 }).clamp(0.1, 0.9)
            }
            "grow" => self.weights[focus] = (self.weights[focus] * 1.25).min(8.0),
            "shrink" => self.weights[focus] = (self.weights[focus] / 1.25).max(0.15),
            "normalize" | "reset" => {
                self.weights.clear();
                self.ratio = self.default_ratio;
            }
            "flip" => self.flip = !self.flip,
            "inc_master" => self.nmaster = (self.nmaster + 1).min(n.max(1)),
            "dec_master" => self.nmaster = self.nmaster.saturating_sub(1),
            "maximize" => self.ratio = 0.9,
            _ => return false,
        }
        true
    }
}

// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Max {
    margin: i32,
}

impl Layout for Max {
    fn name(&self) -> &'static str {
        "max"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, _: usize) -> Arrangement {
        Arrangement { rects: vec![gap(area, self.margin); n], only_focused: true, floating: false }
    }
}

#[derive(Clone)]
pub struct Floating;

impl Layout for Floating {
    fn name(&self) -> &'static str {
        "floating"
    }
    fn margin(&self) -> i32 {
        0
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(Floating)
    }
    fn arrange(&self, _: usize, _: Rect, _: usize) -> Arrangement {
        Arrangement { floating: true, ..Default::default() }
    }
}

/// Windows distributed over N equal columns (filled round-robin).
#[derive(Clone)]
pub struct Columns {
    margin: i32,
    columns: usize,
}

impl Layout for Columns {
    fn name(&self) -> &'static str {
        "columns"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, _: usize) -> Arrangement {
        if n == 0 {
            return Arrangement::default();
        }
        let cols = self.columns.min(n);
        let per: Vec<usize> = (0..cols).map(|c| n / cols + usize::from(c < n % cols)).collect();
        let mut rects = Vec::new();
        for (c, (x, w)) in split(area.w, &even(cols)).into_iter().enumerate() {
            for (y, h) in split(area.h, &even(per[c])) {
                rects.push(gap(Rect::new(area.x + x, area.y + y, w, h), self.margin));
            }
        }
        Arrangement { rects, ..Default::default() }
    }
    fn command(&mut self, cmd: &str, _: usize, _: usize) -> bool {
        match cmd {
            "inc_columns" | "grow" | "inc_master" => self.columns += 1,
            "dec_columns" | "shrink" | "dec_master" => self.columns = (self.columns - 1).max(1),
            _ => return false,
        }
        true
    }
}

fn grid(n: usize, cols: usize, area: Rect, margin: i32) -> Vec<Rect> {
    let rows = n.div_ceil(cols);
    let mut rects = Vec::new();
    for (r, (y, h)) in split(area.h, &even(rows)).into_iter().enumerate() {
        let in_row = if r + 1 == rows { n - cols * (rows - 1) } else { cols };
        for (x, w) in split(area.w, &even(in_row)) {
            rects.push(gap(Rect::new(area.x + x, area.y + y, w, h), margin));
        }
    }
    rects
}

/// Square-ish grid.
#[derive(Clone)]
pub struct Matrix {
    margin: i32,
}

impl Layout for Matrix {
    fn name(&self) -> &'static str {
        "matrix"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, _: usize) -> Arrangement {
        if n == 0 {
            return Arrangement::default();
        }
        let cols = (n as f32).sqrt().ceil() as usize;
        Arrangement { rects: grid(n, cols, area, self.margin), ..Default::default() }
    }
}

/// Grid whose cells approach a target aspect ratio (golden ratio by default).
#[derive(Clone)]
pub struct RatioTile {
    margin: i32,
    ratio: f32,
}

impl Layout for RatioTile {
    fn name(&self) -> &'static str {
        "ratiotile"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, _: usize) -> Arrangement {
        if n == 0 {
            return Arrangement::default();
        }
        let best = (1..=n)
            .min_by(|&a, &b| {
                let score = |c: usize| {
                    let rows = n.div_ceil(c);
                    let r = (area.w as f32 / c as f32) / (area.h as f32 / rows as f32);
                    (r - self.ratio).abs()
                };
                score(a).partial_cmp(&score(b)).unwrap()
            })
            .unwrap_or(1);
        Arrangement { rects: grid(n, best, area, self.margin), ..Default::default() }
    }
    fn command(&mut self, cmd: &str, _: usize, _: usize) -> bool {
        match cmd {
            "grow" => self.ratio += 0.1,
            "shrink" => self.ratio = (self.ratio - 0.1).max(0.2),
            "normalize" => self.ratio = 1.618,
            _ => return false,
        }
        true
    }
}

/// All windows stacked vertically; the focused one can get a bigger share.
#[derive(Clone)]
pub struct VerticalTile {
    margin: i32,
    /// Extra share of the focused window (0 = all equal).
    ratio: f32,
}

impl Layout for VerticalTile {
    fn name(&self) -> &'static str {
        "verticaltile"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, focus: usize) -> Arrangement {
        let w: Vec<f32> = (0..n).map(|i| if i == focus { 1.0 + self.ratio * n as f32 } else { 1.0 }).collect();
        let rects = split(area.h, &w).into_iter().map(|(y, h)| gap(Rect::new(area.x, area.y + y, area.w, h), self.margin)).collect();
        Arrangement { rects, ..Default::default() }
    }
    fn command(&mut self, cmd: &str, _: usize, _: usize) -> bool {
        match cmd {
            "grow" => self.ratio = (self.ratio + 0.25).min(4.0),
            "shrink" => self.ratio = (self.ratio - 0.25).max(0.0),
            "normalize" | "maximize" => self.ratio = if cmd == "maximize" { 4.0 } else { 0.0 },
            _ => return false,
        }
        true
    }
}

/// Binary space partitioning (dwindle) and its spiral variant.
#[derive(Clone)]
pub struct Bsp {
    margin: i32,
    ratio: f32,
    spiral: bool,
}

impl Layout for Bsp {
    fn name(&self) -> &'static str {
        if self.spiral { "spiral" } else { "bsp" }
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, _: usize) -> Arrangement {
        let mut rects = Vec::with_capacity(n);
        let mut rest = area;
        for i in 0..n {
            if i + 1 == n {
                rects.push(rest);
                break;
            }
            let vertical_split = if self.spiral { i % 2 == 0 } else { rest.w >= rest.h };
            // Spiral: the remaining area goes right, down, left, up…
            let take_first = !self.spiral || i % 4 < 2;
            if vertical_split {
                let w1 = ((rest.w as f32) * self.ratio).round() as u32;
                let (a, b) = (Rect::new(rest.x, rest.y, w1, rest.h), Rect::new(rest.x + w1 as i32, rest.y, rest.w - w1, rest.h));
                if take_first { rects.push(a); rest = b } else { rects.push(b); rest = a }
            } else {
                let h1 = ((rest.h as f32) * self.ratio).round() as u32;
                let (a, b) = (Rect::new(rest.x, rest.y, rest.w, h1), Rect::new(rest.x, rest.y + h1 as i32, rest.w, rest.h - h1));
                if take_first { rects.push(a); rest = b } else { rects.push(b); rest = a }
            }
        }
        Arrangement { rects: rects.into_iter().map(|r| gap(r, self.margin)).collect(), ..Default::default() }
    }
    fn command(&mut self, cmd: &str, _: usize, _: usize) -> bool {
        match cmd {
            "grow" => self.ratio = (self.ratio + 0.05).min(0.85),
            "shrink" => self.ratio = (self.ratio - 0.05).max(0.15),
            "normalize" => self.ratio = 0.5,
            _ => return false,
        }
        true
    }
}

/// Master in the centre, the other windows alternate left and right.
#[derive(Clone)]
pub struct CenterMaster {
    margin: i32,
    ratio: f32,
}

impl Layout for CenterMaster {
    fn name(&self) -> &'static str {
        "centermaster"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
    fn arrange(&self, n: usize, area: Rect, _: usize) -> Arrangement {
        if n == 0 {
            return Arrangement::default();
        }
        if n == 1 {
            return Arrangement { rects: vec![gap(area, self.margin)], ..Default::default() };
        }
        let mw = (area.w as f32 * self.ratio).round() as u32;
        let (left_n, right_n) = ((n - 1) / 2, n - 1 - (n - 1) / 2);
        let side = if left_n == 0 { area.w - mw } else { (area.w - mw) / 2 };
        let mx = if left_n == 0 { area.x } else { area.x + side as i32 };
        let mut rects = vec![Rect::new(mx, area.y, mw, area.h)];
        let rx = mx + mw as i32;
        let right_w = (area.right() - rx) as u32;
        let rs = split(area.h, &even(right_n));
        let ls = split(area.h, &even(left_n.max(1)));
        // Alternate: right, left, right, left…
        let (mut ri, mut li) = (0, 0);
        for i in 0..n - 1 {
            if i % 2 == 0 && ri < right_n || li >= left_n {
                let (y, h) = rs[ri];
                rects.push(Rect::new(rx, area.y + y, right_w, h));
                ri += 1;
            } else {
                let (y, h) = ls[li];
                rects.push(Rect::new(area.x, area.y + y, side, h));
                li += 1;
            }
        }
        Arrangement { rects: rects.into_iter().map(|r| gap(r, self.margin)).collect(), ..Default::default() }
    }
    fn command(&mut self, cmd: &str, _: usize, _: usize) -> bool {
        match cmd {
            "grow" => self.ratio = (self.ratio + 0.05).min(0.9),
            "shrink" => self.ratio = (self.ratio - 0.05).max(0.2),
            "normalize" => self.ratio = 0.5,
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 1000, 600);

    fn spec(name: &str) -> LayoutSpec {
        LayoutSpec { name: name.into(), ..Default::default() }
    }

    fn covers(rects: &[Rect]) -> u64 {
        rects.iter().map(|r| r.w as u64 * r.h as u64).sum()
    }

    #[test]
    fn every_layout_tiles_the_area() {
        for name in LAYOUTS {
            let l = from_spec(&spec(name), 0).unwrap();
            for n in 1..8 {
                let a = l.arrange(n, AREA, 0);
                if a.floating {
                    continue;
                }
                assert_eq!(a.rects.len(), n, "{name} n={n}");
                for r in &a.rects {
                    assert!(r.x >= 0 && r.y >= 0 && r.right() <= 1000 && r.bottom() <= 600, "{name} {r:?}");
                }
                if !a.only_focused {
                    // No overlap: total area equals the screen area.
                    assert_eq!(covers(&a.rects), 600_000, "{name} n={n} {:?}", a.rects);
                }
            }
        }
    }

    #[test]
    fn monadtall_ratio() {
        let mut l = from_spec(&spec("monadtall"), 0).unwrap();
        let a = l.arrange(3, AREA, 0);
        assert_eq!(a.rects[0], Rect::new(0, 0, 550, 600));
        assert_eq!(a.rects[1], Rect::new(550, 0, 450, 300));
        assert!(l.command("grow", 0, 3));
        assert_eq!(l.arrange(3, AREA, 0).rects[0].w, 600);
        l.command("flip", 0, 3);
        assert_eq!(l.arrange(3, AREA, 0).rects[0].x, 400);
        l.command("shrink", 2, 3);
        let r = l.arrange(3, AREA, 2).rects;
        assert!(r[2].h < r[1].h);
    }

    #[test]
    fn margins_apply() {
        let l = from_spec(&spec("max"), 10).unwrap();
        assert_eq!(l.arrange(1, AREA, 0).rects[0], Rect::new(10, 10, 980, 580));
    }
}
