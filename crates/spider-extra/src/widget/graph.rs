use super::sys::{self, CpuStat, NetStat};
use super::{DrawCtx, Length, Widget};
use crate::color::Color;
use crate::draw::Canvas;
use crate::state::WmState;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What a [`Graph`] plots. Values are normalised to `0..=1`.
pub enum GraphSource {
    Cpu(CpuStat),
    Memory,
    /// Network download, scaled against the highest value seen.
    Net(NetStat, f64),
    Custom(Box<dyn FnMut() -> f32>),
}

/// A small history graph (CPU, memory, network or any closure).
pub struct Graph {
    pub source: GraphSource,
    pub width: f32,
    pub color: Option<Color>,
    pub fill: bool,
    pub interval: Duration,
    samples: VecDeque<f32>,
    last: Option<Instant>,
}

impl Graph {
    pub fn new(source: GraphSource) -> Self {
        Graph { source, width: 60.0, color: None, fill: true, interval: Duration::from_secs(1), samples: VecDeque::new(), last: None }
    }
    pub fn cpu() -> Self {
        Self::new(GraphSource::Cpu(CpuStat::default()))
    }
    pub fn memory() -> Self {
        Self::new(GraphSource::Memory)
    }
    pub fn net() -> Self {
        Self::new(GraphSource::Net(NetStat::default(), 1.0))
    }
    pub fn custom(f: impl FnMut() -> f32 + 'static) -> Self {
        Self::new(GraphSource::Custom(Box::new(f)))
    }

    fn sample(&mut self) -> f32 {
        match &mut self.source {
            GraphSource::Cpu(c) => c.usage() / 100.0,
            GraphSource::Memory => {
                let (u, t) = sys::memory();
                u as f32 / t.max(1) as f32
            }
            GraphSource::Net(n, max) => {
                let (d, _) = n.rates(None);
                *max = max.max(d);
                (d / *max) as f32
            }
            GraphSource::Custom(f) => f(),
        }
    }
}

impl Widget for Graph {
    fn name(&self) -> &str {
        "graph"
    }
    fn length(&mut self, _: &DrawCtx) -> Length {
        Length::Fixed(self.width)
    }
    fn poll(&mut self, _: &WmState) -> bool {
        if self.last.is_some_and(|l| l.elapsed() < self.interval) {
            return false;
        }
        self.last = Some(Instant::now());
        let v = self.sample().clamp(0.0, 1.0);
        self.samples.push_back(v);
        let max = (self.width / 3.0) as usize + 1;
        while self.samples.len() > max {
            self.samples.pop_front();
        }
        true
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        let c = self.color.unwrap_or(ctx.theme.accent);
        let (top, bot) = (4.0, ctx.height - 4.0);
        cv.stroke_rounded_rect(x + 1.0, top - 1.0, w - 2.0, bot - top + 2.0, 3.0, 1.0, ctx.theme.dim.with_alpha(120));
        let n = self.samples.len();
        if n < 2 {
            return;
        }
        let step = (w - 4.0) / ((self.width / 3.0).floor());
        let x0 = x + w - 2.0 - step * (n - 1) as f32;
        let pts: Vec<(f32, f32)> =
            self.samples.iter().enumerate().map(|(i, v)| (x0 + i as f32 * step, bot - v * (bot - top))).collect();
        cv.polyline(&pts, 1.5, c, self.fill.then_some((c.with_alpha(70), bot)));
    }
}
