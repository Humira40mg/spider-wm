//! Font discovery (fontdb) and glyph rasterisation (ttf-parser outlines
//! filled by tiny-skia), with a glyph cache.
//!
//! A [`FontSet`] is the requested family followed by a chain of fallback fonts,
//! so icons from a Nerd Font or symbols still render when the main font lacks
//! them.
//!
//! Memory: font files are memory-mapped once and shared by every set that
//! uses them; nothing is decoded ahead of time, glyphs are rasterised the
//! first time they are drawn. (A whole CJK font costs a few pages of its
//! `cmap` instead of hundreds of MB of pre-parsed outlines.)

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

/// Families tried after the requested one, in order.
const FALLBACKS: &[&str] = &[
    "Symbols Nerd Font",
    "Symbols Nerd Font Mono",
    "JetBrainsMono Nerd Font",
    "Hack Nerd Font",
    "Noto Sans",
    "DejaVu Sans",
    "Liberation Sans",
    "Noto Sans Symbols",
    "Noto Sans Symbols 2",
];

/// Placement of a rasterised glyph, in pixels. `ymin` is the offset of the
/// bitmap's bottom edge from the baseline (positive = above).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub xmin: i32,
    pub ymin: i32,
    pub width: usize,
    pub height: usize,
    pub advance_width: f32,
}

pub struct Glyph {
    pub metrics: Metrics,
    /// `width * height` coverage values, top row first.
    pub coverage: Vec<u8>,
}

/// One face of a font file, mapped from disk and shared.
struct FontData {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    index: u32,
    units_per_em: f32,
    ascender: f32,
    descender: f32,
}

impl FontData {
    fn face(&self) -> Option<Face<'_>> {
        Face::parse((*self.data).as_ref(), self.index).ok()
    }
}

pub struct FontSet {
    fonts: Vec<Arc<FontData>>,
    glyphs: Mutex<HashMap<(char, u32), Arc<Glyph>>>,
}

struct Store {
    db: fontdb::Database,
    /// Loaded faces, shared by all sets (`None`: unusable file).
    faces: HashMap<fontdb::ID, Option<Arc<FontData>>>,
    sets: HashMap<String, Arc<FontSet>>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        if let Some(home) = std::env::var_os("HOME") {
            let p = std::path::Path::new(&home).join(".local/share/fonts");
            if p.is_dir() {
                db.load_fonts_dir(p);
            }
        }
        Mutex::new(Store { db, faces: HashMap::new(), sets: HashMap::new() })
    })
}

fn load(st: &mut Store, family: fontdb::Family<'_>, bold: bool) -> Option<(fontdb::ID, Arc<FontData>)> {
    let q = fontdb::Query {
        families: &[family],
        weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
        ..Default::default()
    };
    let id = st.db.query(&q)?;
    if let Some(f) = st.faces.get(&id) {
        return f.clone().map(|f| (id, f));
    }
    // SAFETY: the file is mapped read-only. It would only be corrupted by
    // rewriting the font file in place; package managers and font installers
    // replace files (new inode), which leaves this mapping intact.
    let fd = unsafe { st.db.make_shared_face_data(id) }.and_then(|(data, index)| {
        let (units_per_em, ascender, descender) = {
            let face = Face::parse((*data).as_ref(), index).ok()?;
            (face.units_per_em() as f32, face.ascender() as f32, face.descender() as f32)
        };
        Some(Arc::new(FontData { data, index, units_per_em, ascender, descender }))
    });
    st.faces.insert(id, fd.clone());
    fd.map(|f| (id, f))
}

/// Returns (and caches) the font set for `family`. Append `:bold` for bold.
pub fn font_set(family: &str) -> Arc<FontSet> {
    let mut st = store().lock().unwrap();
    if let Some(s) = st.sets.get(family) {
        return s.clone();
    }
    let (name, bold) = match family.strip_suffix(":bold") {
        Some(n) => (n, true),
        None => (family, false),
    };
    let mut chain: Vec<(fontdb::ID, Arc<FontData>)> = Vec::new();
    fn push(chain: &mut Vec<(fontdb::ID, Arc<FontData>)>, r: Option<(fontdb::ID, Arc<FontData>)>) {
        if let Some((id, f)) = r {
            if !chain.iter().any(|(i, _)| *i == id) {
                chain.push((id, f));
            }
        }
    }
    if !name.is_empty() {
        push(&mut chain, load(&mut st, fontdb::Family::Name(name), bold));
    }
    if chain.is_empty() {
        push(&mut chain, load(&mut st, fontdb::Family::SansSerif, bold));
    }
    for fb in FALLBACKS {
        push(&mut chain, load(&mut st, fontdb::Family::Name(fb), false));
    }
    let fonts = chain.into_iter().map(|(_, f)| f).collect();
    let set = Arc::new(FontSet { fonts, glyphs: Mutex::new(HashMap::new()) });
    st.sets.insert(family.to_string(), set.clone());
    set
}

/// ttf-parser outline → tiny-skia path.
struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn rasterize(font: &FontData, gid: GlyphId, px: f32) -> Option<Glyph> {
    let face = font.face()?;
    let scale = px / font.units_per_em;
    let advance_width = face.glyph_hor_advance(gid).unwrap_or(0) as f32 * scale;
    let mut outline = Outline(PathBuilder::new());
    let bbox = face.outline_glyph(gid, &mut outline);
    let (Some(bb), Some(path)) = (bbox, outline.0.finish()) else {
        // Space, or a glyph without outline (bitmap/colour fonts).
        return Some(Glyph { metrics: Metrics { advance_width, ..Default::default() }, coverage: Vec::new() });
    };
    let x0 = (bb.x_min as f32 * scale).floor();
    let x1 = (bb.x_max as f32 * scale).ceil();
    let y0 = (bb.y_min as f32 * scale).floor();
    let y1 = (bb.y_max as f32 * scale).ceil();
    let (w, h) = ((x1 - x0).max(1.0) as u32, (y1 - y0).max(1.0) as u32);
    let mut mask = Mask::new(w, h)?;
    // Font units (y up) → bitmap pixels (y down), origin at the bbox corner.
    mask.fill_path(&path, FillRule::Winding, true, Transform::from_row(scale, 0.0, 0.0, -scale, -x0, y1));
    Some(Glyph {
        metrics: Metrics { xmin: x0 as i32, ymin: y0 as i32, width: w as usize, height: h as usize, advance_width },
        coverage: mask.data().to_vec(),
    })
}

impl FontSet {
    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }

    /// First font of the chain that has `c` (else the primary font's
    /// "missing glyph").
    fn font_for(&self, c: char) -> Option<(&FontData, GlyphId)> {
        self.fonts
            .iter()
            .find_map(|f| f.face()?.glyph_index(c).filter(|g| g.0 != 0).map(|g| (&**f, g)))
            .or_else(|| self.fonts.first().map(|f| (&**f, GlyphId(0))))
    }

    /// Rasterised glyph (cached by char and pixel size).
    pub fn glyph(&self, c: char, px: f32) -> Option<Arc<Glyph>> {
        let key = (c, (px * 4.0) as u32);
        if let Some(g) = self.glyphs.lock().unwrap().get(&key) {
            return Some(g.clone());
        }
        let (font, gid) = self.font_for(c)?;
        let g = Arc::new(rasterize(font, gid, px)?);
        self.glyphs.lock().unwrap().insert(key, g.clone());
        Some(g)
    }

    pub fn advance(&self, c: char, px: f32) -> f32 {
        self.glyph(c, px).map(|g| g.metrics.advance_width).unwrap_or(0.0)
    }

    /// (ascent, descent) of the primary font; descent is negative.
    pub fn line_metrics(&self, px: f32) -> (f32, f32) {
        self.fonts
            .first()
            .map(|f| (f.ascender * px / f.units_per_em, f.descender * px / f.units_per_em))
            .unwrap_or((px * 0.8, -px * 0.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_faces_and_glyphs() {
        let a = font_set("");
        let b = font_set(":bold");
        if a.is_empty() {
            return; // no fonts installed (minimal CI image)
        }
        // Fallback fonts are the same mapped faces in every set.
        let shared = a.fonts.iter().filter(|f| b.fonts.iter().any(|g| Arc::ptr_eq(f, g))).count();
        assert!(shared >= a.fonts.len().saturating_sub(2));
        let g = a.glyph('H', 20.0).unwrap();
        assert!(g.metrics.width > 0 && g.metrics.height > 8 && g.metrics.advance_width > 5.0);
        assert_eq!(g.coverage.len(), g.metrics.width * g.metrics.height);
        assert!(g.coverage.contains(&255), "solid stems");
        let space = a.glyph(' ', 20.0).unwrap();
        assert!(space.coverage.is_empty() && space.metrics.advance_width > 0.0);
        let (asc, desc) = a.line_metrics(20.0);
        assert!(asc > 10.0 && desc < 0.0);
    }
}
