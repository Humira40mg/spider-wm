//! Low-level helpers to show a [`Canvas`] in an X11 window.

use crate::draw::Canvas;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    ConnectionExt as _, CreateGCAux, Drawable, ImageFormat, ImageOrder, Window,
};
use x11rb::rust_connection::RustConnection;

/// Copies a canvas to `drawable` at (dx, dy).
pub fn put_canvas(
    conn: &RustConnection,
    drawable: Drawable,
    gc: u32,
    depth: u8,
    canvas: &Canvas,
    dx: i16,
    dy: i16,
) -> Result<(), x11rb::errors::ConnectionError> {
    put_canvas_region(conn, drawable, gc, depth, canvas, (0, 0, canvas.width(), canvas.height()), dx, dy)
}

/// Copies the rectangle `(x, y, w, h)` of a canvas to `drawable`, at
/// (dx + x, dy + y). The upload is split so that each request stays below
/// the server's maximum request size.
#[allow(clippy::too_many_arguments)]
pub fn put_canvas_region(
    conn: &RustConnection,
    drawable: Drawable,
    gc: u32,
    depth: u8,
    canvas: &Canvas,
    (x, y, w, h): (u32, u32, u32, u32),
    dx: i16,
    dy: i16,
) -> Result<(), x11rb::errors::ConnectionError> {
    let w = w.min(canvas.width().saturating_sub(x));
    let h = h.min(canvas.height().saturating_sub(y));
    if w == 0 || h == 0 {
        return Ok(());
    }
    let row_bytes = (w * 4) as usize;
    let max = conn.maximum_request_bytes().saturating_sub(64);
    let rows_per = ((max / row_bytes).max(1) as u32).min(h);
    let mut r = 0;
    while r < h {
        let r1 = (r + rows_per).min(h);
        let data = canvas.to_bgrx_region(x, y + r, w, r1 - r);
        conn.put_image(
            ImageFormat::Z_PIXMAP,
            drawable,
            gc,
            w as u16,
            (r1 - r) as u16,
            dx + x as i16,
            dy + (y + r) as i16,
            0,
            depth,
            &data,
        )?;
        r = r1;
    }
    Ok(())
}

/// Whether the SHAPE extension is available.
pub fn has_shape(conn: &RustConnection) -> bool {
    conn.extension_information(shape::X11_EXTENSION_NAME).ok().flatten().is_some()
}

/// Applies a bounding SHAPE mask built from the canvas alpha channel, giving
/// windows real rounded corners even without a compositor.
pub fn shape_from_alpha(conn: &RustConnection, win: Window, canvas: &Canvas) -> Result<(), Box<dyn std::error::Error>> {
    if !has_shape(conn) {
        return Ok(());
    }
    let (w, h) = (canvas.width(), canvas.height());
    let setup = conn.setup();
    let pad = setup.bitmap_format_scanline_pad as u32;
    let lsb = setup.bitmap_format_bit_order == ImageOrder::LSB_FIRST;
    let stride = (w.div_ceil(pad) * pad / 8) as usize;
    let mut bits = vec![0u8; stride * h as usize];
    let mut opaque_all = true;
    for y in 0..h {
        for x in 0..w {
            if canvas.alpha_at(x, y) >= 128 {
                let byte = y as usize * stride + (x / 8) as usize;
                let bit = if lsb { x % 8 } else { 7 - x % 8 };
                bits[byte] |= 1 << bit;
            } else {
                opaque_all = false;
            }
        }
    }
    if opaque_all {
        // Remove any previous mask.
        conn.shape_mask(shape::SO::SET, shape::SK::BOUNDING, win, 0, 0, x11rb::NONE)?;
        return Ok(());
    }
    let pix = conn.generate_id()?;
    conn.create_pixmap(1, pix, win, w as u16, h as u16)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, pix, &CreateGCAux::new().foreground(1).background(0))?;
    conn.put_image(ImageFormat::XY_BITMAP, pix, gc, w as u16, h as u16, 0, 0, 0, 1, &bits)?;
    conn.shape_mask(shape::SO::SET, shape::SK::BOUNDING, win, 0, 0, pix)?;
    conn.free_gc(gc)?;
    conn.free_pixmap(pix)?;
    Ok(())
}
