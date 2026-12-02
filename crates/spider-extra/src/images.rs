//! Image loading for widgets and popups: PNG, JPEG, WebP, GIF (all frames)
//! and SVG. Raster images are downscaled with a Lanczos filter (no aliasing)
//! and cached.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{IntSize, Pixmap};

type Key = (PathBuf, u32, u32);

fn cache() -> &'static Mutex<HashMap<Key, Arc<Pixmap>>> {
    static C: OnceLock<Mutex<HashMap<Key, Arc<Pixmap>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn premultiply(data: &mut [u8]) {
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        for c in &mut px[..3] {
            *c = (*c as u32 * a / 255) as u8;
        }
    }
}

/// Non-premultiplied RGBA bytes → tiny-skia pixmap.
pub fn rgba_to_pixmap(w: u32, h: u32, mut data: Vec<u8>) -> Option<Pixmap> {
    premultiply(&mut data);
    Pixmap::from_vec(data, IntSize::from_wh(w, h)?)
}

/// High quality downscale of an RGBA image (premultiplied, Lanczos3).
fn resize_rgba(img: image::RgbaImage, w: u32, h: u32) -> Option<Pixmap> {
    let mut img = img;
    premultiply(&mut img);
    let mut small = if img.width() == w && img.height() == h {
        img
    } else {
        image::imageops::resize(&img, w.max(1), h.max(1), image::imageops::FilterType::Lanczos3)
    };
    for px in small.pixels_mut() {
        // Lanczos can overshoot: premultiplied colour must not exceed alpha.
        for c in 0..3 {
            px[c] = px[c].min(px[3]);
        }
    }
    let (sw, sh) = small.dimensions();
    Pixmap::from_vec(small.into_raw(), IntSize::from_wh(sw, sh)?)
}

/// Size that fits `(w, h)` inside `(max_w, max_h)` keeping the aspect ratio.
pub fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (max_w.max(1), max_h.max(1));
    }
    let s = (max_w as f32 / w as f32).min(max_h as f32 / h as f32);
    (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1))
}

fn render_svg(path: &Path, max_w: u32, max_h: u32) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    let opt = resvg::usvg::Options { resources_dir: path.parent().map(Path::to_path_buf), ..Default::default() };
    let tree = resvg::usvg::Tree::from_data(&data, &opt).ok()?;
    let size = tree.size();
    let (w, h) = fit(size.width().ceil() as u32, size.height().ceil() as u32, max_w, max_h);
    let s = w as f32 / size.width();
    let mut pix = Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(s, s), &mut pix.as_mut());
    Some(pix)
}

/// Loads an image scaled to fit in `max_w`x`max_h` (aspect ratio kept).
/// `0` for both keeps the original size. Results are cached.
pub fn load(path: &Path, max_w: u32, max_h: u32) -> Option<Arc<Pixmap>> {
    let key = (path.to_path_buf(), max_w, max_h);
    if let Some(p) = cache().lock().unwrap().get(&key) {
        return Some(p.clone());
    }
    let is_svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let pix = if is_svg {
        let (w, h) = if max_w == 0 { (64, 64) } else { (max_w, max_h) };
        render_svg(path, w, h)?
    } else {
        let img = image::open(path).ok()?.to_rgba8();
        let (w, h) = if max_w == 0 { img.dimensions() } else { fit(img.width(), img.height(), max_w, max_h) };
        resize_rgba(img, w, h)?
    };
    let pix = Arc::new(pix);
    let mut c = cache().lock().unwrap();
    if c.len() > 128 {
        c.clear();
    }
    c.insert(key, pix.clone());
    Some(pix)
}

/// Frames of an animated GIF (composited), scaled to fit `max_w`x`max_h`,
/// with their delays.
pub fn gif_frames(path: &Path, max_w: u32, max_h: u32) -> Vec<(Pixmap, std::time::Duration)> {
    use image::AnimationDecoder;
    let Ok(file) = std::fs::File::open(path) else { return vec![] };
    let Ok(dec) = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file)) else { return vec![] };
    let Ok(frames) = dec.into_frames().collect_frames() else { return vec![] };
    frames
        .into_iter()
        .filter_map(|f| {
            let delay: std::time::Duration = f.delay().into();
            let buf = f.into_buffer();
            let (w, h) = fit(buf.width(), buf.height(), max_w, max_h);
            Some((resize_rgba(buf, w, h)?, delay))
        })
        .collect()
}

/// Expands a leading `~/`.
pub fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(h)) => PathBuf::from(h).join(rest),
        _ => PathBuf::from(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fitting() {
        assert_eq!(fit(128, 128, 30, 30), (30, 30));
        assert_eq!(fit(200, 100, 50, 50), (50, 25));
    }
    #[test]
    fn svg_and_png() {
        let dir = std::env::temp_dir().join("spider-extra-img-test");
        std::fs::create_dir_all(&dir).unwrap();
        let svg = dir.join("a.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="red"/></svg>"#).unwrap();
        let p = load(&svg, 30, 30).unwrap();
        assert_eq!((p.width(), p.height()), (15, 30));
        let png = dir.join("a.png");
        image::RgbaImage::from_pixel(64, 32, image::Rgba([0, 0, 255, 255])).save(&png).unwrap();
        let p = load(&png, 16, 16).unwrap();
        assert_eq!((p.width(), p.height()), (16, 8));
    }
}
