use serde::{Deserialize, Serialize};

/// Integer rectangle in X11 screen coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w as i32
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h as i32
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.right() && py < self.bottom()
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w as i32 / 2, self.y + self.h as i32 / 2)
    }

    /// Shrinks the rectangle by `m` pixels on every side (never below 1x1).
    pub fn shrink(&self, m: i32) -> Rect {
        self.shrink_sides(m, m, m, m)
    }

    /// Shrinks by (top, right, bottom, left), CSS order.
    pub fn shrink_sides(&self, t: i32, r: i32, b: i32, l: i32) -> Rect {
        Rect {
            x: self.x + l,
            y: self.y + t,
            w: (self.w as i32 - l - r).max(1) as u32,
            h: (self.h as i32 - t - b).max(1) as u32,
        }
    }

    /// Returns a rect of size `w`x`h` centred inside `self`.
    pub fn centered(&self, w: u32, h: u32) -> Rect {
        Rect {
            x: self.x + (self.w as i32 - w as i32) / 2,
            y: self.y + (self.h as i32 - h as i32) / 2,
            w,
            h,
        }
    }

    /// Clamps the position so the rect stays inside `area` (when it fits).
    pub fn clamp_into(&self, area: &Rect) -> Rect {
        let w = self.w.min(area.w);
        let h = self.h.min(area.h);
        let x = self.x.clamp(area.x, area.right() - w as i32);
        let y = self.y.clamp(area.y, area.bottom() - h as i32);
        Rect { x, y, w, h }
    }

    pub fn intersection_area(&self, o: &Rect) -> u64 {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        if x1 <= x0 || y1 <= y0 {
            0
        } else {
            (x1 - x0) as u64 * (y1 - y0) as u64
        }
    }
}
