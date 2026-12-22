//! Plate frames: icon packs that draw every icon on one shared tile (Cozytile's Frost packs) say so in their
//! `index.theme` with `X-Cozytile-Plate` (the plate's edge as a share of the icon) and `X-Cozytile-Frame` (a folder
//! holding `under.png`, `mask.png` and `over.png`). Image thumbnails are then put on the very same plate, so a
//! folder of pictures lines up with the icons around it.

use gtk::{gdk_pixbuf, glib};
use std::{cell::RefCell, path::PathBuf, sync::Arc};

/// The three frame layers, RGBA with no row padding, `side`×`side`.
pub struct Frame {
    plate: f64,
    side: i32,
    under: Vec<u8>,
    mask: Vec<u8>,
    over: Vec<u8>,
}

thread_local! {
    static CURRENT: RefCell<Option<(String, Option<Arc<Frame>>)>> = const { RefCell::new(None) };
}

/// The frame of the active icon pack, if it has one. Main thread only.
pub fn current() -> Option<Arc<Frame>> {
    if crate::application::icons::builtin_only() {
        return None;
    }
    let name = gtk::Settings::default()?.gtk_icon_theme_name()?.to_string();
    CURRENT.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_none_or(|(n, _)| *n != name) {
            *c = Some((name.clone(), load(&name).map(Arc::new)));
        }
        c.as_ref().and_then(|(_, f)| f.clone())
    })
}

fn load(name: &str) -> Option<Frame> {
    let mut dirs: Vec<PathBuf> = vec![glib::home_dir().join(".icons"), glib::user_data_dir().join("icons")];
    dirs.extend(glib::system_data_dirs().into_iter().map(|d| d.join("icons")));
    let root = dirs.into_iter().map(|d| d.join(name)).find(|d| d.join("index.theme").is_file())?;
    let index = std::fs::read_to_string(root.join("index.theme")).ok()?;
    let key = |k: &str| index.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=').map(str::trim));
    let plate: f64 = key("X-Cozytile-Plate")?.parse().ok().filter(|p| (0.1..=1.0).contains(p))?;
    let dir = root.join(key("X-Cozytile-Frame")?);
    let layer = |n: &str| -> Option<(i32, Vec<u8>)> {
        let pb = gdk_pixbuf::Pixbuf::from_file(dir.join(n)).ok()?;
        (pb.width() == pb.height()).then(|| (pb.width(), rgba(&pb)))
    };
    let (side, under) = layer("under.png")?;
    let (s2, mask) = layer("mask.png")?;
    let (s3, over) = layer("over.png")?;
    (s2 == side && s3 == side).then_some(Frame { plate, side, under, mask, over })
}

/// Tightly packed RGBA bytes of any pixbuf.
fn rgba(pb: &gdk_pixbuf::Pixbuf) -> Vec<u8> {
    let (w, h, stride, ch) =
        (pb.width() as usize, pb.height() as usize, pb.rowstride() as usize, pb.n_channels() as usize);
    let src = pb.read_pixel_bytes();
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &src[y * stride..];
        for x in 0..w {
            let px = &row[x * ch..x * ch + ch];
            out.extend_from_slice(&[px[0], px[1], px[2], if ch == 4 { px[3] } else { 255 }]);
        }
    }
    out
}

/// `src` over `dst`, both straight-alpha RGBA; `cover` scales the source alpha (0..=1).
fn blend(dst: &mut [u8], src: [u8; 4], cover: f32) {
    let sa = src[3] as f32 / 255.0 * cover;
    if sa <= 0.0 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    for i in 0..3 {
        let c = (src[i] as f32 * sa + dst[i] as f32 * da * (1.0 - sa)) / oa;
        dst[i] = c.round() as u8;
    }
    dst[3] = (oa * 255.0).round() as u8;
}

impl Frame {
    /// Edge of the plate, in pixels, for an icon of `size`.
    pub fn plate_px(&self, size: i32) -> i32 {
        ((size as f64 * self.plate).round() as i32).max(1)
    }

    fn scaled(&self, bytes: &[u8], size: i32) -> Vec<u8> {
        let pb = gdk_pixbuf::Pixbuf::from_bytes(
            &glib::Bytes::from(bytes),
            gdk_pixbuf::Colorspace::Rgb,
            true,
            8,
            self.side,
            self.side,
            self.side * 4,
        );
        match pb.scale_simple(size, size, gdk_pixbuf::InterpType::Hyper) {
            Some(s) => rgba(&s),
            None => rgba(&pb),
        }
    }

    /// Put `pic` on the plate of an icon of `size`: cropped to fill the plate (centre kept), clipped to its shape,
    /// between the frame's under and over layers. Returns tightly packed RGBA, `size`×`size`.
    pub fn compose(&self, pic: &gdk_pixbuf::Pixbuf, size: i32) -> Vec<u8> {
        let p = self.plate_px(size);
        let (w, h) = (pic.width(), pic.height());
        let k = p as f64 / w.min(h).max(1) as f64;
        let (sw, sh) = (((w as f64 * k).ceil() as i32).max(p), ((h as f64 * k).ceil() as i32).max(p));
        let pic = pic.scale_simple(sw, sh, gdk_pixbuf::InterpType::Bilinear).unwrap_or_else(|| pic.clone());
        let pic = rgba(&pic.new_subpixbuf((sw - p) / 2, (sh - p) / 2, p, p));

        let mut out = self.scaled(&self.under, size);
        let mask = self.scaled(&self.mask, size);
        let over = self.scaled(&self.over, size);
        let (n, o) = (size as usize, ((size - p) / 2) as usize);
        for y in 0..p as usize {
            for x in 0..p as usize {
                let (d, s) = (((y + o) * n + x + o) * 4, (y * p as usize + x) * 4);
                let cover = mask[d + 3] as f32 / 255.0;
                blend(&mut out[d..d + 4], [pic[s], pic[s + 1], pic[s + 2], pic[s + 3]], cover);
            }
        }
        for i in (0..out.len()).step_by(4) {
            blend(&mut out[i..i + 4], [over[i], over[i + 1], over[i + 2], over[i + 3]], 1.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_over_transparent_keeps_the_source() {
        let mut d = [0, 0, 0, 0];
        blend(&mut d, [200, 100, 50, 255], 1.0);
        assert_eq!(d, [200, 100, 50, 255]);
    }

    #[test]
    fn half_cover_over_opaque_mixes_evenly() {
        let mut d = [0, 0, 0, 255];
        blend(&mut d, [200, 200, 200, 255], 0.5);
        assert_eq!(d, [100, 100, 100, 255]);
    }
}
