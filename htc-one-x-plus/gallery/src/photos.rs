//! JPEG → screen-sized image: decode (zune-jpeg), rotate, box-filter down to fit 720×1280.
//! Decoding an 8 MP photo takes on the order of a second on the Tegra 3, so a loader thread
//! prepares the next slide while the current one is shown.

use crate::gfx::{Rgb, H, W};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::JpegDecoder;

/// An image that fits the screen (w ≤ W, h ≤ H), drawn centred.
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Rgb>,
}

pub fn load(path: &PathBuf, rot: u16) -> Result<Image, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    decode(&data, rot).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn decode(data: &[u8], rot: u16) -> Result<Image, String> {
    let mut dec = JpegDecoder::new(ZCursor::new(data));
    let rgb = dec.decode().map_err(|e| format!("{e:?}"))?;
    let (sw, sh) = dec.dimensions().ok_or("no dimensions")?;
    let size = sw.checked_mul(sh).filter(|&n| n > 0).ok_or("invalid dimensions")?;
    let comps = rgb.len() / size;
    if comps == 1 {
        let rgb: Vec<u8> = rgb.into_iter().flat_map(|v| [v; 3]).collect();
        return Ok(fit(&rgb, sw, sh, 3, rot));
    }
    if comps < 3 {
        return Err(format!("{comps} components"));
    }
    Ok(fit(&rgb, sw, sh, comps, rot))
}

/// Rotate by `rot` (clockwise) and scale down (never up) to fit the screen, averaging boxes.
pub fn fit(src: &[u8], sw: usize, sh: usize, comps: usize, rot: u16) -> Image {
    let rot = rot % 360;
    let (rw, rh) = if rot == 90 || rot == 270 { (sh, sw) } else { (sw, sh) };
    let scale = (W as f64 / rw as f64).min(H as f64 / rh as f64).min(1.0);
    let (dw, dh) = (((rw as f64 * scale).round() as usize).max(1), ((rh as f64 * scale).round() as usize).max(1));
    let mut px = vec![Rgb(0, 0, 0); dw * dh];
    // source pixel for rotated coordinates (rx, ry)
    let at = |rx: usize, ry: usize| -> usize {
        let (x, y) = match rot {
            90 => (ry, sh - 1 - rx),
            180 => (sw - 1 - rx, sh - 1 - ry),
            270 => (sw - 1 - ry, rx),
            _ => (rx, ry),
        };
        (y * sw + x) * comps
    };
    for dy in 0..dh {
        let (y0, y1) = (dy * rh / dh, ((dy + 1) * rh / dh).max(dy * rh / dh + 1));
        for dx in 0..dw {
            let (x0, x1) = (dx * rw / dw, ((dx + 1) * rw / dw).max(dx * rw / dw + 1));
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            // sample at most 4×4 points per box: plenty for a photo shrunk ~4.5×
            let (stx, sty) = (((x1 - x0) / 4).max(1), ((y1 - y0) / 4).max(1));
            let mut n = 0u32;
            for y in (y0..y1).step_by(sty) {
                for x in (x0..x1).step_by(stx) {
                    let i = at(x, y);
                    r += src[i] as u32;
                    g += src[i + 1] as u32;
                    b += src[i + 2] as u32;
                    n += 1;
                }
            }
            px[dy * dw + dx] = Rgb((r / n) as u8, (g / n) as u8, (b / n) as u8);
        }
    }
    Image { w: dw as i32, h: dh as i32, px }
}

/// Background decoder: `request(id, path, rot)`, then `poll()` for finished images.
pub struct Loader {
    tx: Sender<(u32, PathBuf, u16)>,
    rx: Receiver<(u32, Result<Image, String>)>,
}

impl Loader {
    pub fn spawn() -> Loader {
        let (tx, jobs) = channel::<(u32, PathBuf, u16)>();
        let (done, rx) = channel();
        std::thread::spawn(move || {
            for (id, path, rot) in jobs {
                let t = std::time::Instant::now();
                let r = load(&path, rot);
                crate::log(&format!("decoded {id:06} in {} ms", t.elapsed().as_millis()));
                if done.send((id, r)).is_err() {
                    return;
                }
            }
        });
        Loader { tx, rx }
    }

    pub fn request(&self, id: u32, path: PathBuf, rot: u16) {
        let _ = self.tx.send((id, path, rot));
    }

    pub fn poll(&self) -> Option<(u32, Result<Image, String>)> {
        self.rx.try_recv().ok()
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4×2 image: left half red, right half blue.
    fn sample() -> Vec<u8> {
        let mut v = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                v.extend_from_slice(if x < 2 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        v
    }

    #[test]
    fn rotation() {
        let im = fit(&sample(), 4, 2, 3, 90);
        assert_eq!((im.w, im.h), (2, 4));
        // rotated clockwise: the left (red) half ends up on top
        assert_eq!(im.px[0], Rgb(255, 0, 0));
        assert_eq!(im.px[7], Rgb(0, 0, 255));
        let im = fit(&sample(), 4, 2, 3, 270);
        assert_eq!(im.px[0], Rgb(0, 0, 255));
    }

    #[test]
    fn downscale_fits_screen() {
        let (w, h) = (3264, 2448);
        let src = vec![128u8; w * h * 3];
        let im = fit(&src, w, h, 3, 90);
        assert_eq!((im.w, im.h), (720, 960));
        assert_eq!(im.px[1000], Rgb(128, 128, 128));
    }
}
