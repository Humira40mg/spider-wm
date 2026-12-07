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

    /// Window-aware arrangement. `wins` are the tiled windows in group order,
    /// the result has one rect per window in the same order. Layouts that keep
    /// per-window state (Columns) override this; others use `arrange`.
    fn arrange_windows(&mut self, wins: &[u32], area: Rect, focus: Option<u32>) -> Arrangement {
        let f = focus.and_then(|f| wins.iter().position(|&w| w == f)).unwrap_or(0);
        self.arrange(wins.len(), area, f)
    }

    /// Moves the border between two adjacent tiled windows, `a` (left or
    /// above) and `b`, to `pos`: an x coordinate for a `vertical` border, a
    /// y coordinate otherwise (mouse drag in the gap). `area` is the one
    /// given to `arrange_windows`. Returns true when the layout changed.
    fn move_border(&mut self, _wins: &[u32], _area: Rect, _a: u32, _b: u32, _vertical: bool, _pos: i32) -> bool {
        false
    }
    /// Whether `move_border` is implemented (the gap shows a resize cursor).
    fn draggable_borders(&self) -> bool {
        false
    }

    /// Window-aware command (see `command`). Returns true when handled.
    fn window_command(&mut self, cmd: &str, focus: Option<u32>, wins: &[u32]) -> bool {
        let f = focus.and_then(|f| wins.iter().position(|&w| w == f)).unwrap_or(0);
        self.command(cmd, f, wins.len())
    }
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
        "columns" => Box::new(Columns::new(m, spec.columns.unwrap_or(2))),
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

/// Smallest size a window gets when its border is dragged.
const MIN_TILE_PX: f32 = 60.0;

/// Moves the border after element `i` of `weights` (laid out by `split` over
/// `len` pixels) to `off` pixels from the start. Only `i` and `i + 1` change,
/// so the other borders stay where they are.
fn set_border(weights: &mut [f32], i: usize, len: u32, off: i32) -> bool {
    if i + 1 >= weights.len() {
        return false;
    }
    let total: f32 = weights.iter().sum::<f32>().max(0.0001);
    let pair = weights[i] + weights[i + 1];
    let start = len as f32 * weights[..i].iter().sum::<f32>() / total;
    let span = len as f32 * pair / total;
    if span < 2.0 * MIN_TILE_PX {
        return false;
    }
    let min = MIN_TILE_PX / span;
    let t = ((off as f32 - start) / span).clamp(min, 1.0 - min);
    weights[i] = pair * t;
    weights[i + 1] = pair * (1.0 - t);
    true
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

    fn draggable_borders(&self) -> bool {
        true
    }
    fn move_border(&mut self, wins: &[u32], area: Rect, a: u32, b: u32, vertical: bool, pos: i32) -> bool {
        let n = wins.len();
        let (Some(ia), Some(ib)) = (wins.iter().position(|&w| w == a), wins.iter().position(|&w| w == b)) else {
            return false;
        };
        let nm = self.nmaster.min(n);
        // The master/stack border runs along the main axis.
        let main = vertical != self.wide;
        let (main_start, main_len, cross_start, cross_len) =
            if self.wide { (area.y, area.h, area.x, area.w) } else { (area.x, area.w, area.y, area.h) };
        if main {
            if (ia < nm) == (ib < nm) || nm == 0 || nm == n {
                return false;
            }
            let frac = (pos - main_start) as f32 / main_len.max(1) as f32;
            self.ratio = (if self.flip { 1.0 - frac } else { frac }).clamp(0.1, 0.9);
            return true;
        }
        if ib != ia + 1 || (ia < nm) != (ib < nm) {
            return false;
        }
        if self.weights.len() < n {
            self.weights.resize(n, 1.0);
        }
        let (start, end) = if ia < nm { (0, nm) } else { (nm, n) };
        set_border(&mut self.weights[start..end], ia - start, cross_len, pos - cross_start)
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
            "grow_left" | "grow_right" | "grow_up" | "grow_down" => {
                let along_split = if self.wide { matches!(cmd, "grow_up" | "grow_down") } else { matches!(cmd, "grow_left" | "grow_right") };
                if along_split {
                    // Moves the master/stack border; the master is left/top unless flipped.
                    let positive = matches!(cmd, "grow_right" | "grow_down");
                    let d = if positive != self.flip { 0.05 } else { -0.05 };
                    self.ratio = (self.ratio + d).clamp(0.1, 0.9);
                } else {
                    // Taller (or wider) window; at the edge of its stack it shrinks (Qtile).
                    let nm = self.nmaster.min(n);
                    let (start, end) = if is_master { (0, nm) } else { (nm, n) };
                    let toward_start = matches!(cmd, "grow_up" | "grow_left");
                    let at_edge = if toward_start { focus == start } else { focus + 1 >= end };
                    let w = &mut self.weights[focus];
                    *w = if at_edge { (*w / 1.25).max(0.15) } else { (*w * 1.25).min(8.0) };
                }
            }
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

/// Qtile's `Columns`: windows live in columns; a new window opens a new
/// column until `num_columns` is reached, then joins the focused column.
/// Columns and windows are resizable, windows move between columns with
/// `shuffle_left/right` (creating a column at the edge), and `toggle_split`
/// stacks a column (only its focused window is visible).
#[derive(Clone)]
pub struct Columns {
    margin: i32,
    num_columns: usize,
    cols: Vec<Col>,
    current: usize,
}

#[derive(Clone)]
struct Col {
    wins: Vec<u32>,
    heights: Vec<f32>,
    width: f32,
    split: bool,
}

impl Col {
    fn new(w: u32) -> Self {
        Col { wins: vec![w], heights: vec![1.0], width: 1.0, split: true }
    }
}

impl Columns {
    pub fn new(margin: i32, num_columns: usize) -> Self {
        Columns { margin, num_columns: num_columns.max(1), cols: Vec::new(), current: 0 }
    }

    fn find(&self, w: u32) -> Option<(usize, usize)> {
        self.cols.iter().enumerate().find_map(|(ci, c)| c.wins.iter().position(|&x| x == w).map(|wi| (ci, wi)))
    }

    /// Brings the columns in line with the current windows.
    fn sync(&mut self, wins: &[u32], focus: Option<u32>) {
        for c in self.cols.iter_mut() {
            let keep: Vec<bool> = c.wins.iter().map(|w| wins.contains(w)).collect();
            let mut i = 0;
            c.wins.retain(|_| {
                i += 1;
                keep[i - 1]
            });
            let mut i = 0;
            c.heights.retain(|_| {
                i += 1;
                keep[i - 1]
            });
        }
        self.cols.retain(|c| !c.wins.is_empty());
        if let Some((ci, _)) = focus.and_then(|f| self.find(f)) {
            self.current = ci;
        }
        self.current = self.current.min(self.cols.len().saturating_sub(1));
        for &w in wins {
            if self.find(w).is_some() {
                continue;
            }
            if self.cols.len() < self.num_columns {
                let at = if self.cols.is_empty() { 0 } else { self.current + 1 };
                self.cols.insert(at, Col::new(w));
                self.current = at;
            } else {
                let c = &mut self.cols[self.current];
                let at = focus.and_then(|f| c.wins.iter().position(|&x| x == f)).map(|p| p + 1).unwrap_or(c.wins.len());
                c.wins.insert(at, w);
                c.heights.insert(at, 1.0);
            }
        }
    }

    fn resize(v: &mut [f32], i: usize, toward_start: bool) {
        // Moves the border between `i` and its neighbour; at the edge the
        // element shrinks instead.
        let j = if toward_start { i.checked_sub(1) } else { (i + 1 < v.len()).then_some(i + 1) };
        let step = 0.1;
        match j {
            Some(j) if v[j] > step + 0.1 => {
                v[i] += step;
                v[j] -= step;
            }
            Some(_) => {}
            None => {
                let k = if toward_start { i + 1 } else { i.wrapping_sub(1) };
                if let Some(n) = v.get_mut(k) {
                    *n += step;
                    v[i] = (v[i] - step).max(0.1);
                }
            }
        }
    }
}

impl Layout for Columns {
    fn name(&self) -> &'static str {
        "columns"
    }
    fn margin(&self) -> i32 {
        self.margin
    }
    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(Columns::new(self.margin, self.num_columns))
    }
    fn arrange(&self, n: usize, area: Rect, focus: usize) -> Arrangement {
        // Stateless use (tests, previews): simulate windows opened one by one.
        let mut tmp = Columns::new(self.margin, self.num_columns);
        let wins: Vec<u32> = (1..=n as u32).collect();
        for k in 1..=wins.len() {
            tmp.sync(&wins[..k], Some(wins[k - 1]));
        }
        tmp.arrange_windows(&wins, area, wins.get(focus).copied())
    }

    fn arrange_windows(&mut self, wins: &[u32], area: Rect, focus: Option<u32>) -> Arrangement {
        self.sync(wins, focus);
        if self.cols.is_empty() {
            return Arrangement::default();
        }
        let widths: Vec<f32> = self.cols.iter().map(|c| c.width).collect();
        let mut by_win = std::collections::HashMap::new();
        for (c, (x, w)) in self.cols.iter().zip(split(area.w, &widths)) {
            if c.split {
                for (&win, (y, h)) in c.wins.iter().zip(split(area.h, &c.heights)) {
                    by_win.insert(win, Rect::new(area.x + x, area.y + y, w, h));
                }
            } else {
                for &win in &c.wins {
                    by_win.insert(win, Rect::new(area.x + x, area.y, w, area.h));
                }
            }
        }
        Arrangement {
            rects: wins.iter().map(|w| gap(by_win[w], self.margin)).collect(),
            only_focused: self.cols.iter().any(|c| !c.split && c.wins.len() > 1),
            floating: false,
        }
    }

    fn draggable_borders(&self) -> bool {
        true
    }
    fn move_border(&mut self, wins: &[u32], area: Rect, a: u32, b: u32, vertical: bool, pos: i32) -> bool {
        self.sync(wins, None);
        let (Some((ca, wa)), Some((cb, wb))) = (self.find(a), self.find(b)) else {
            return false;
        };
        if vertical {
            if cb != ca + 1 {
                return false;
            }
            let mut w: Vec<f32> = self.cols.iter().map(|c| c.width).collect();
            let moved = set_border(&mut w, ca, area.w, pos - area.x);
            self.cols.iter_mut().zip(w).for_each(|(c, w)| c.width = w);
            moved
        } else {
            if ca != cb || wb != wa + 1 || !self.cols[ca].split {
                return false;
            }
            set_border(&mut self.cols[ca].heights, wa, area.h, pos - area.y)
        }
    }

    fn window_command(&mut self, cmd: &str, focus: Option<u32>, wins: &[u32]) -> bool {
        self.sync(wins, focus);
        let Some((ci, wi)) = focus.and_then(|f| self.find(f)) else {
            return matches!(cmd, "normalize");
        };
        match cmd {
            "grow_right" | "grow" => {
                let mut w: Vec<f32> = self.cols.iter().map(|c| c.width).collect();
                Self::resize(&mut w, ci, false);
                self.cols.iter_mut().zip(w).for_each(|(c, w)| c.width = w);
            }
            "grow_left" | "shrink" => {
                let mut w: Vec<f32> = self.cols.iter().map(|c| c.width).collect();
                Self::resize(&mut w, ci, true);
                self.cols.iter_mut().zip(w).for_each(|(c, w)| c.width = w);
            }
            "grow_down" => Self::resize(&mut self.cols[ci].heights, wi, false),
            "grow_up" => Self::resize(&mut self.cols[ci].heights, wi, true),
            "normalize" | "reset" => {
                for c in self.cols.iter_mut() {
                    c.width = 1.0;
                    c.heights.iter_mut().for_each(|h| *h = 1.0);
                }
            }
            "toggle_split" => self.cols[ci].split = !self.cols[ci].split,
            "shuffle_up" | "shuffle_down" => {
                let c = &mut self.cols[ci];
                let j = if cmd == "shuffle_up" { wi.checked_sub(1) } else { (wi + 1 < c.wins.len()).then_some(wi + 1) };
                let Some(j) = j else { return true };
                c.wins.swap(wi, j);
                c.heights.swap(wi, j);
            }
            "shuffle_left" | "shuffle_right" => {
                let left = cmd == "shuffle_left";
                let win = self.cols[ci].wins.remove(wi);
                let h = self.cols[ci].heights.remove(wi);
                let target = if left { ci.checked_sub(1) } else { (ci + 1 < self.cols.len()).then_some(ci + 1) };
                match target {
                    Some(t) => {
                        self.cols[t].wins.push(win);
                        self.cols[t].heights.push(h);
                        self.current = t;
                    }
                    None if !self.cols[ci].wins.is_empty() => {
                        // At the edge: the window gets a column of its own.
                        let at = if left { 0 } else { self.cols.len() };
                        self.cols.insert(at, Col::new(win));
                        self.current = at;
                    }
                    None => {
                        // Alone at the edge: nothing to do.
                        self.cols[ci].wins.insert(wi, win);
                        self.cols[ci].heights.insert(wi, h);
                    }
                }
                self.cols.retain(|c| !c.wins.is_empty());
            }
            "inc_columns" => self.num_columns += 1,
            "dec_columns" => self.num_columns = (self.num_columns - 1).max(1),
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
    fn qtile_columns() {
        let mut l = Columns::new(0, 2);
        let area = AREA;
        // 1 window: full; 2: two columns; 3: joins the focused (right) column.
        assert_eq!(l.arrange_windows(&[1], area, Some(1)).rects, vec![area]);
        let r = l.arrange_windows(&[1, 2], area, Some(1)).rects;
        assert_eq!((r[0].w, r[1].x), (500, 500));
        let r = l.arrange_windows(&[1, 2, 3], area, Some(2)).rects;
        assert_eq!(r[1].x, r[2].x);
        assert_eq!(r[1].h + r[2].h, 600);
        // shuffle_right at the edge creates a third column.
        assert!(l.window_command("shuffle_right", Some(3), &[1, 2, 3]));
        let r = l.arrange_windows(&[1, 2, 3], area, Some(3)).rects;
        assert!(r[2].x > r[1].x && r[0].x < r[1].x);
        // Resizing moves the border between columns.
        l.window_command("grow_right", Some(1), &[1, 2, 3]);
        let r = l.arrange_windows(&[1, 2, 3], area, Some(1)).rects;
        assert!(r[0].w > 333);
        // toggle_split stacks the column.
        l.window_command("normalize", Some(1), &[1, 2, 3]);
        l.window_command("shuffle_left", Some(3), &[1, 2, 3]);
        l.window_command("toggle_split", Some(3), &[1, 2, 3]);
        let a = l.arrange_windows(&[1, 2, 3], area, Some(3));
        assert!(a.only_focused);
        assert_eq!(a.rects[1], a.rects[2]);
    }

    #[test]
    fn drag_borders_columns() {
        let mut l = Columns::new(0, 2);
        let wins = [1, 2, 3];
        l.arrange_windows(&[1], AREA, Some(1));
        l.arrange_windows(&[1, 2], AREA, Some(2));
        l.arrange_windows(&wins, AREA, Some(2));
        // Column border to x = 700.
        assert!(l.move_border(&wins, AREA, 1, 2, true, 700));
        let r = l.arrange_windows(&wins, AREA, Some(1)).rects;
        assert_eq!((r[0].w, r[1].x), (700, 700));
        // Border inside the right column to y = 150; widths unchanged.
        assert!(l.move_border(&wins, AREA, 2, 3, false, 150));
        let r = l.arrange_windows(&wins, AREA, Some(1)).rects;
        assert_eq!((r[1].h, r[2].y, r[2].h, r[0].w), (150, 150, 450, 700));
        // Clamped so no window gets smaller than MIN_TILE_PX.
        assert!(l.move_border(&wins, AREA, 1, 2, true, 5000));
        let r = l.arrange_windows(&wins, AREA, Some(1)).rects;
        assert_eq!(r[1].w, MIN_TILE_PX as u32);
        // Not adjacent / wrong axis: ignored.
        assert!(!l.move_border(&wins, AREA, 1, 3, false, 300));
    }

    #[test]
    fn drag_borders_monadtall() {
        let mut l = from_spec(&spec("monadtall"), 0).unwrap();
        let wins = [1, 2, 3, 4];
        assert!(l.move_border(&wins, AREA, 1, 2, true, 300));
        let r = l.arrange_windows(&wins, AREA, Some(1)).rects;
        assert_eq!((r[0].w, r[1].x), (300, 300));
        // Inside the stack: only 2 and 3 change, 4 stays put.
        let before = r[3];
        assert!(l.move_border(&wins, AREA, 2, 3, false, 100));
        let r = l.arrange_windows(&wins, AREA, Some(1)).rects;
        assert_eq!((r[1].h, r[2].y, r[3]), (100, 100, before));
        // Flipped: the master is on the right, the border still follows the pointer.
        l.command("flip", 0, 4);
        assert!(l.move_border(&wins, AREA, 2, 1, true, 400));
        let r = l.arrange_windows(&wins, AREA, Some(1)).rects;
        assert_eq!(r[0].x, 400);
    }

    #[test]
    fn margins_apply() {
        let l = from_spec(&spec("max"), 10).unwrap();
        assert_eq!(l.arrange(1, AREA, 0).rects[0], Rect::new(10, 10, 980, 580));
    }
}
