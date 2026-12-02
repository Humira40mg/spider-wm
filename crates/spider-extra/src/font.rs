//! Font discovery (fontdb) and glyph rasterisation cache (fontdue).
//!
//! A [`FontSet`] is the requested family followed by a chain of fallback fonts,
//! so icons from a Nerd Font or symbols still render when the main font lacks
//! them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use fontdue::{Font, FontSettings, Metrics};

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

pub struct Glyph {
    pub metrics: Metrics,
    pub coverage: Vec<u8>,
}

pub struct FontSet {
    fonts: Vec<Font>,
    glyphs: Mutex<HashMap<(char, u32), Arc<Glyph>>>,
}

struct Store {
    db: fontdb::Database,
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
        Mutex::new(Store { db, sets: HashMap::new() })
    })
}

fn load(db: &fontdb::Database, family: fontdb::Family<'_>, bold: bool) -> Option<(fontdb::ID, Font)> {
    let q = fontdb::Query {
        families: &[family],
        weight: if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
        ..Default::default()
    };
    let id = db.query(&q)?;
    let font = db.with_face_data(id, |data, index| {
        Font::from_bytes(
            data,
            FontSettings { collection_index: index, scale: 40.0, ..Default::default() },
        )
        .ok()
    })??;
    Some((id, font))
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
    let mut ids: Vec<fontdb::ID> = Vec::new();
    let mut fonts: Vec<Font> = Vec::new();
    fn push(ids: &mut Vec<fontdb::ID>, fonts: &mut Vec<Font>, r: Option<(fontdb::ID, Font)>) {
        if let Some((id, f)) = r {
            if !ids.contains(&id) {
                ids.push(id);
                fonts.push(f);
            }
        }
    }
    if !name.is_empty() {
        push(&mut ids, &mut fonts, load(&st.db, fontdb::Family::Name(name), bold));
    }
    if fonts.is_empty() {
        push(&mut ids, &mut fonts, load(&st.db, fontdb::Family::SansSerif, bold));
    }
    for fb in FALLBACKS {
        push(&mut ids, &mut fonts, load(&st.db, fontdb::Family::Name(fb), false));
    }
    let set = Arc::new(FontSet { fonts, glyphs: Mutex::new(HashMap::new()) });
    st.sets.insert(family.to_string(), set.clone());
    set
}

impl FontSet {
    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }

    fn font_for(&self, c: char) -> Option<&Font> {
        self.fonts
            .iter()
            .find(|f| f.lookup_glyph_index(c) != 0)
            .or_else(|| self.fonts.first())
    }

    /// Rasterised glyph (cached by char and pixel size).
    pub fn glyph(&self, c: char, px: f32) -> Option<Arc<Glyph>> {
        let key = (c, (px * 4.0) as u32);
        if let Some(g) = self.glyphs.lock().unwrap().get(&key) {
            return Some(g.clone());
        }
        let f = self.font_for(c)?;
        let (metrics, coverage) = f.rasterize(c, px);
        let g = Arc::new(Glyph { metrics, coverage });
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
            .and_then(|f| f.horizontal_line_metrics(px))
            .map(|m| (m.ascent, m.descent))
            .unwrap_or((px * 0.8, -px * 0.2))
    }
}
