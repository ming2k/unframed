//! SVG rendering support via resvg and usvg.

use std::sync::{Arc, LazyLock};

use resvg::tiny_skia::{IntRect, Pixmap, Transform};
use resvg::usvg::{self, fontdb};

use crate::image_loader::checked_rgba_len;

pub struct SvgImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Retain the parsed paths and laid-out text alongside one display-resolution tile.
pub(crate) struct SvgDocument {
    tree: usvg::Tree,
    tile: Option<Tile>,
}

struct Tile {
    /// Full image and visible portion, both in pixels at the cached resolution.
    full: IntRect,
    rect: IntRect,
    rgba: Vec<u8>,
}

// Bound the display tile to 64 MiB. The virtual document can be much larger.
fn fits_tile(rect: IntRect) -> bool {
    rect.width().max(rect.height()) <= 8192
        && u64::from(rect.width()) * u64::from(rect.height()) <= 16 * 1024 * 1024
}

/// Match the ASCII tag even if the prefix ends midway through a UTF-8 character.
pub fn is_svg(data: &[u8]) -> bool {
    data[..data.len().min(1024)]
        .windows(4)
        .any(|tag| tag.eq_ignore_ascii_case(b"<svg"))
}

// Fontconfig aliases can refer to uninstalled families. usvg uses serif as
// the last resort, so make sure it resolves even on minimal Linux desktops.
static SYSTEM_FONTS: LazyLock<Arc<fontdb::Database>> = LazyLock::new(|| {
    use fontdb::{Database, Family, Query};
    let mut db = Database::new();
    db.load_system_fonts();
    let family_name = |families: &[Family]| {
        db.query(&Query {
            families,
            ..Default::default()
        })
        .and_then(|id| db.face(id))
        .map(|face| face.families[0].0.clone())
    };
    let sans = family_name(&[
        Family::SansSerif,
        Family::Name("DejaVu Sans"),
        Family::Name("Liberation Sans"),
        Family::Name("Noto Sans"),
    ]);
    let mono = family_name(&[
        Family::Monospace,
        Family::Name("DejaVu Sans Mono"),
        Family::Name("Liberation Mono"),
    ]);
    let serif = family_name(&[
        Family::Serif,
        Family::Name("DejaVu Serif"),
        Family::Name("Liberation Serif"),
        Family::Name("Noto Serif"),
    ])
    .or_else(|| sans.clone())
    .or_else(|| db.faces().next().map(|face| face.families[0].0.clone()));
    if let Some(family) = serif {
        db.set_serif_family(family);
    }
    if let Some(family) = sans {
        db.set_sans_serif_family(family);
    }
    if let Some(family) = mono {
        db.set_monospace_family(family);
    }
    Arc::new(db)
});

impl SvgDocument {
    pub(crate) fn parse(data: &[u8]) -> Option<Self> {
        let mut options = usvg::Options::default();
        // Scanning the font directories is only necessary on the first text node.
        let select = usvg::FontResolver::default_font_selector();
        options.font_resolver.select_font = Box::new(move |font, db| {
            if db.is_empty() {
                *db = Arc::clone(&SYSTEM_FONTS);
            }
            select(font, db)
        });
        let tree = usvg::Tree::from_data(data, &options).ok()?;
        Some(Self { tree, tile: None })
    }

    pub(crate) fn render(&self, target: Option<(u32, u32)>) -> Option<SvgImage> {
        let (width, height) = target
            .filter(|&(w, h)| w > 0 && h > 0)
            .unwrap_or_else(|| self.tree.size().to_int_size().dimensions());
        let full = IntRect::from_xywh(0, 0, width, height)?;
        let rgba = self.render_region(full, full)?;
        Some(SvgImage {
            width,
            height,
            rgba,
        })
    }

    fn render_region(&self, full: IntRect, rect: IntRect) -> Option<Vec<u8>> {
        let size = self.tree.size();
        let transform = Transform::from_scale(
            full.width() as f32 / size.width(),
            full.height() as f32 / size.height(),
        )
        .post_translate(-(rect.x() as f32), -(rect.y() as f32));

        // resvg allocates repeated patterns at the transform scale even for
        // a clipped output. Avoid unbounded pattern textures at deep zoom.
        for pattern in self.tree.patterns() {
            let (sx, sy) = transform.pre_concat(pattern.transform()).get_scale();
            checked_rgba_len(
                (pattern.rect().width() * sx).ceil() as u32,
                (pattern.rect().height() * sy).ceil() as u32,
            )?;
        }
        checked_rgba_len(rect.width(), rect.height())?;
        let mut pixmap = Pixmap::new(rect.width(), rect.height())?;
        resvg::render(&self.tree, transform, &mut pixmap.as_mut());
        // tiny-skia already stores premultiplied RGBA.
        Some(pixmap.take())
    }

    pub(crate) fn prepare(
        &mut self,
        zoom: f64,
        device_scale: f32,
        (left, top, right, bottom): (f32, f32, f32, f32),
    ) -> bool {
        let density = zoom * f64::from(device_scale);
        if !density.is_finite()
            || density <= 0.0
            || zoom <= 0.0
            || ![left, top, right, bottom].iter().all(|n| n.is_finite())
            || left >= right
            || top >= bottom
        {
            return false;
        }

        let size = self.tree.size().to_int_size();
        let w = f64::from(size.width());
        let h = f64::from(size.height());
        // Round up to quarter octaves. Small consecutive wheel or touchpad
        // deltas reuse a raster with at least one texel per screen pixel.
        let mut level = 2.0_f64.powf((density.log2() * 4.0).ceil() / 4.0);
        let (full, rect) = loop {
            let width = (w * level).ceil().max(1.0) as u32;
            let height = (h * level).ceil().max(1.0) as u32;
            let Some(full) = IntRect::from_xywh(0, 0, width, height) else {
                return self.tile.take().is_some();
            };
            let sx = f64::from(width) / (w * zoom);
            let sy = f64::from(height) / (h * zoom);
            let Some(visible) = IntRect::from_ltrb(
                (f64::from(left) * sx).floor().max(0.0) as i32,
                (f64::from(top) * sy).floor().max(0.0) as i32,
                (f64::from(right) * sx).ceil().min(f64::from(width)) as i32,
                (f64::from(bottom) * sy).ceil().min(f64::from(height)) as i32,
            ) else {
                return false;
            };

            if self
                .tile
                .as_ref()
                .is_some_and(|t| t.full == full && t.rect.contains(&visible))
            {
                return false;
            }
            // A little overscan allows panning without rerasterizing. Drop
            // this margin before reducing resolution on very large displays.
            if fits_tile(visible) {
                let rect = visible
                    .make_outset(96, 96)
                    .and_then(|r| r.intersect(&full))
                    .filter(|r| fits_tile(*r))
                    .unwrap_or(visible);
                break (full, rect);
            }
            level *= 2.0_f64.powf(-0.25);
        };

        // The intrinsic frame is retained, so returning to 1:1 is free.
        if full.size() == size && fits_tile(full) {
            return self.tile.take().is_some();
        }
        let Some(rgba) = self.render_region(full, rect) else {
            return self.tile.take().is_some();
        };
        self.tile = Some(Tile { full, rect, rgba });
        true
    }

    pub(crate) fn raster(&self) -> Option<(u32, u32, &[u8])> {
        let t = self.tile.as_ref()?;
        Some((t.rect.width(), t.rect.height(), &t.rgba))
    }

    pub(crate) fn raster_rect(&self, w: f32, h: f32) -> Option<(f32, f32, f32, f32)> {
        let t = self.tile.as_ref()?;
        let sx = w / t.full.width() as f32;
        let sy = h / t.full.height() as f32;
        Some((
            t.rect.x() as f32 * sx,
            t.rect.y() as f32 * sy,
            t.rect.width() as f32 * sx,
            t.rect.height() as f32 * sy,
        ))
    }
}

/// Parse and render an entire SVG at the target size or at its intrinsic dimensions.
pub fn render_svg(data: &[u8], target_size: Option<(u32, u32)>) -> Option<SvgImage> {
    SvgDocument::parse(data)?.render(target_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_svg() {
        assert!(is_svg(
            b"<?xml version=\"1.0\"?><svg viewBox=\"0 0 10 10\"></svg>"
        ));
        assert!(is_svg(
            b"  \n<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"
        ));
        assert!(!is_svg(b"\x89PNG\r\n\x1a\n\x00\x00\x00"));
        let multibyte = format!("<svg>{}图</svg>", " ".repeat(1018));
        assert!(is_svg(multibyte.as_bytes()));
    }

    #[test]
    fn test_render_svg_basic() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32">
            <rect width="64" height="32" fill="#ff0000"/>
        </svg>"##;
        let img = render_svg(svg, None).expect("render svg");
        assert_eq!(img.width, 64);
        assert_eq!(img.height, 32);
        assert_eq!(img.rgba.len(), 64 * 32 * 4);
        // Red color in RGBA
        assert_eq!(&img.rgba[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn test_render_svg_scaled() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50">
            <circle cx="25" cy="25" r="25" fill="#00ff00"/>
        </svg>"##;
        let img = render_svg(svg, Some((100, 100))).expect("render scaled svg");
        assert_eq!(img.width, 100);
        assert_eq!(img.height, 100);
        assert_eq!(img.rgba.len(), 100 * 100 * 4);
    }

    #[test]
    fn fractional_intrinsic_size_fills_target_without_rounding() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1.5" height="1.5">
            <rect width="1.5" height="1.5" fill="red"/>
        </svg>"#;
        let img = render_svg(svg, Some((30, 30))).unwrap();
        assert!(img.rgba.chunks_exact(4).all(|px| px == [255, 0, 0, 255]));
    }

    #[test]
    fn text_uses_available_system_fonts() {
        if SYSTEM_FONTS.is_empty() {
            return;
        }
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40">
            <text x="4" y="30" font-family="sans-serif" font-size="24">SVG</text>
        </svg>"#;
        let img = render_svg(svg, None).unwrap();
        assert!(img.rgba.chunks_exact(4).any(|px| px[3] > 0));
    }

    #[test]
    fn wide_svg_uses_small_visible_texture_even_at_actual_size() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="1"/>"#;
        let mut doc = SvgDocument::parse(svg).unwrap();
        assert!(doc.prepare(1.0, 1.0, (19200.0, 0.0, 20100.0, 10.0)));
        let (width, height, _) = doc.raster().unwrap();
        assert!((800..1000).contains(&width));
        assert_eq!(height, 1);
        // A surface wider than the texture budget must still see the whole image.
        assert!(doc.prepare(1.0, 1.0, (0.0, 0.0, 20000.0, 1.0)));
        assert!(doc.raster().unwrap().0 <= 8192);
        let (x, _, width, _) = doc.raster_rect(20000.0, 1.0).unwrap();
        assert_eq!(x, 0.0);
        assert!((width - 20000.0).abs() < 0.01);
    }

    #[test]
    fn test_render_svg_rejects_oversized_dimensions() {
        let svg =
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="100000"></svg>"##;
        assert!(render_svg(svg, None).is_none());
    }
}
