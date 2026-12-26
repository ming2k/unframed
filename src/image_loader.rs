//! Multi-format image loader supporting PNG, JPEG, GIF, WebP, BMP, TIFF, SVG, PPM, Farbfeld, QOI, etc.

use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::time::SystemTime;

use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::AnimationDecoder;

use crate::ppm;
use crate::svg;

/// Maximum single-axis dimension accepted by custom decoders (PNM / SVG).
pub const MAX_IMAGE_DIMENSION: u32 = 32_768;

/// Maximum total pixel count accepted by custom decoders (64 MP ≈ 256 MiB RGBA).
pub const MAX_IMAGE_PIXELS: usize = 64 * 1024 * 1024;

/// Validate image dimensions and return the exact RGBA byte buffer size, or `None`
/// if dimensions are zero, exceed safety caps, or overflow `usize`.
pub fn checked_rgba_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return None;
    }
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels > MAX_IMAGE_PIXELS {
        return None;
    }
    pixels.checked_mul(4)
}

#[derive(Clone)]
pub struct FrameData {
    pub rgba: Vec<u8>,
    pub duration_ms: u32,
}

/// Normalize frame delays conforming to browser standards (HTML5/Chromium/Firefox specs):
/// Zero delay or durations <= 10ms are clamped to 100ms (10 FPS) to prevent CPU burn and strobe.
pub fn normalize_frame_delay(num: u32, denom: u32) -> u32 {
    if denom == 0 || num == 0 {
        100
    } else {
        let ms = num / denom;
        if ms <= 10 {
            100
        } else {
            ms
        }
    }
}

pub struct LoadedImage {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<FrameData>,
    pub current_frame: usize,
    pub frame_timer_ms: f64,
    pub format_name: String,
    pub path: Option<String>,
    pub file_size: u64,
    pub modified: Option<SystemTime>,
    svg: Option<Box<svg::SvgDocument>>,
}

impl LoadedImage {
    pub fn is_svg(&self) -> bool {
        self.svg.is_some()
    }

    /// Refresh the visible SVG region in zoomed image-local coordinates.
    /// Returns true only when a new texture upload is required.
    pub fn prepare_svg(
        &mut self,
        zoom: f64,
        device_scale: f32,
        local_aabb: (f32, f32, f32, f32),
    ) -> bool {
        self.svg
            .as_mut()
            .is_some_and(|doc| doc.prepare(zoom, device_scale, local_aabb))
    }

    /// Resolution and premultiplied pixels of the current texture.
    pub fn raster(&self) -> (u32, u32, &[u8]) {
        self.svg
            .as_ref()
            .and_then(|doc| doc.raster())
            .unwrap_or_else(|| (self.width, self.height, &self.current_frame_data().rgba))
    }

    /// Destination of the current texture in zoomed image-local coordinates.
    pub fn raster_rect(&self, zoom: f64) -> (f32, f32, f32, f32) {
        let w = (f64::from(self.width) * zoom) as f32;
        let h = (f64::from(self.height) * zoom) as f32;
        self.svg
            .as_ref()
            .and_then(|doc| doc.raster_rect(w, h))
            .unwrap_or((0.0, 0.0, w, h))
    }

    pub fn current_frame_data(&self) -> &FrameData {
        &self.frames[self.current_frame % self.frames.len()]
    }

    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }

    pub fn next_frame(&mut self) {
        if self.frames.len() > 1 {
            self.current_frame = (self.current_frame + 1) % self.frames.len();
            self.frame_timer_ms = 0.0;
        }
    }

    /// Advance animation timer by `dt_ms`. Returns true if the frame changed.
    pub fn tick_animation(&mut self, dt_ms: f64) -> bool {
        if self.frames.len() <= 1 || !dt_ms.is_finite() || dt_ms <= 0.0 {
            return false;
        }

        let start = self.current_frame;
        self.frame_timer_ms += dt_ms;
        let mut cycle_ms = 0.0;
        loop {
            let duration = self.current_frame_data().duration_ms.max(10) as f64;
            if self.frame_timer_ms < duration {
                break;
            }
            self.frame_timer_ms -= duration;
            self.current_frame = (self.current_frame + 1) % self.frames.len();
            cycle_ms += duration;
            if self.current_frame == start {
                // After a long suspension, skip whole loops without replaying them.
                self.frame_timer_ms %= cycle_ms;
            }
        }
        self.current_frame != start
    }
}

/// Convert straight RGBA8 to premultiplied RGBA8 in place for correct GPU compositing.
pub fn premultiply_rgba(rgba: &mut [u8]) {
    for chunk in rgba.chunks_exact_mut(4) {
        let a = chunk[3] as u32;
        if a == 255 {
            continue;
        } else if a == 0 {
            chunk[0] = 0;
            chunk[1] = 0;
            chunk[2] = 0;
        } else {
            chunk[0] = ((chunk[0] as u32 * a + 127) / 255) as u8;
            chunk[1] = ((chunk[1] as u32 * a + 127) / 255) as u8;
            chunk[2] = ((chunk[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

pub fn load_image_from_path(path_str: &str) -> Result<LoadedImage, String> {
    let path = Path::new(path_str);
    let metadata =
        fs::metadata(path).map_err(|e| format!("Failed to read metadata for {path_str}: {e}"))?;
    let modified = metadata.modified().ok();
    let file_size = metadata.len();

    let data = fs::read(path).map_err(|e| format!("Failed to read file {path_str}: {e}"))?;
    let mut image = load_image_from_bytes(&data, Some(path_str))?;
    image.path = Some(path_str.to_string());
    image.file_size = file_size;
    image.modified = modified;
    Ok(image)
}

pub fn load_image_from_bytes(data: &[u8], hint_path: Option<&str>) -> Result<LoadedImage, String> {
    if data.is_empty() {
        return Err("Empty image data".to_string());
    }

    let is_svg_path = hint_path
        .and_then(|p| Path::new(p).extension())
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"));
    if is_svg_path || svg::is_svg(data) {
        if let Some((doc, svg_img)) =
            svg::SvgDocument::parse(data).and_then(|doc| doc.render(None).map(|img| (doc, img)))
        {
            return Ok(LoadedImage {
                width: svg_img.width,
                height: svg_img.height,
                frames: vec![FrameData {
                    rgba: svg_img.rgba,
                    duration_ms: 0,
                }],
                current_frame: 0,
                frame_timer_ms: 0.0,
                format_name: "SVG".to_string(),
                path: hint_path.map(|s| s.to_string()),
                file_size: data.len() as u64,
                modified: None,
                svg: Some(Box::new(doc)),
            });
        }
    }

    // Check PPM / PGM / PBM / PAM
    if data.len() >= 2 && data[0] == b'P' && (b'1'..=b'7').contains(&data[1]) {
        if let Some(mut ppm_img) = ppm::parse_pnm(data) {
            if data[1] == b'7' {
                premultiply_rgba(&mut ppm_img.rgba);
            }
            return Ok(LoadedImage {
                width: ppm_img.width,
                height: ppm_img.height,
                frames: vec![FrameData {
                    rgba: ppm_img.rgba,
                    duration_ms: 0,
                }],
                current_frame: 0,
                frame_timer_ms: 0.0,
                format_name: match data[1] {
                    b'1' | b'4' => "PBM",
                    b'2' | b'5' => "PGM",
                    b'3' | b'6' => "PPM",
                    b'7' => "PAM",
                    _ => "PNM",
                }
                .to_string(),
                path: hint_path.map(|s| s.to_string()),
                file_size: data.len() as u64,
                modified: None,
                svg: None,
            });
        }
    }

    // Check GIF for animations
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        if let Ok(decoder) = GifDecoder::new(Cursor::new(data)) {
            if let Ok(raw_frames) = decoder.into_frames().collect_frames() {
                if !raw_frames.is_empty() {
                    let first = &raw_frames[0];
                    let (width, height) = (first.buffer().width(), first.buffer().height());
                    let mut frames = Vec::with_capacity(raw_frames.len());

                    for f in raw_frames {
                        let (num, denom) = f.delay().numer_denom_ms();
                        let delay_ms = normalize_frame_delay(num, denom);
                        let mut rgba = f.into_buffer().into_raw();
                        premultiply_rgba(&mut rgba);
                        frames.push(FrameData {
                            rgba,
                            duration_ms: delay_ms,
                        });
                    }

                    return Ok(LoadedImage {
                        width,
                        height,
                        frames,
                        current_frame: 0,
                        frame_timer_ms: 0.0,
                        format_name: "GIF".to_string(),
                        path: hint_path.map(|s| s.to_string()),
                        file_size: data.len() as u64,
                        modified: None,
                        svg: None,
                    });
                }
            }
        }
    }

    // Check WebP for animations
    if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        if let Ok(decoder) = WebPDecoder::new(Cursor::new(data)) {
            if decoder.has_animation() {
                if let Ok(raw_frames) = decoder.into_frames().collect_frames() {
                    if !raw_frames.is_empty() {
                        let first = &raw_frames[0];
                        let (width, height) = (first.buffer().width(), first.buffer().height());
                        let mut frames = Vec::with_capacity(raw_frames.len());

                        for f in raw_frames {
                            let (num, denom) = f.delay().numer_denom_ms();
                            let delay_ms = normalize_frame_delay(num, denom);
                            let mut rgba = f.into_buffer().into_raw();
                            premultiply_rgba(&mut rgba);
                            frames.push(FrameData {
                                rgba,
                                duration_ms: delay_ms,
                            });
                        }

                        return Ok(LoadedImage {
                            width,
                            height,
                            frames,
                            current_frame: 0,
                            frame_timer_ms: 0.0,
                            format_name: "WebP (animated)".to_string(),
                            path: hint_path.map(|s| s.to_string()),
                            file_size: data.len() as u64,
                            modified: None,
                            svg: None,
                        });
                    }
                }
            }
        }
    }

    // Standard static decoder via `image` crate (handles PNG, JPEG, BMP, TIFF, WebP static, QOI, Farbfeld, etc.)
    let dynamic_img =
        image::load_from_memory(data).map_err(|e| format!("Image decode error: {e}"))?;

    let format_name = image::guess_format(data)
        .map(|f| format!("{f:?}"))
        .unwrap_or_else(|_| "Unknown".to_string());

    let (width, height) = (dynamic_img.width(), dynamic_img.height());
    let has_alpha = dynamic_img.color().has_alpha();
    let mut rgba = dynamic_img.into_rgba8().into_raw();
    if has_alpha {
        premultiply_rgba(&mut rgba);
    }

    Ok(LoadedImage {
        width,
        height,
        frames: vec![FrameData {
            rgba,
            duration_ms: 0,
        }],
        current_frame: 0,
        frame_timer_ms: 0.0,
        format_name,
        path: hint_path.map(|s| s.to_string()),
        file_size: data.len() as u64,
        modified: None,
        svg: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_png_bytes() {
        // Minimal 1x1 red PNG
        let png_bytes = [
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d,
            0xb0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let img = load_image_from_bytes(&png_bytes, None).expect("load png");
        assert_eq!(img.width, 1);
        assert_eq!(img.height, 1);
        assert_eq!(img.frames.len(), 1);
        assert_eq!(&img.frames[0].rgba[0..3], &[255, 0, 0]);
    }

    #[test]
    fn test_load_svg_bytes() {
        let svg_data = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20">
            <rect width="10" height="20" fill="blue"/>
        </svg>"#;
        let img = load_image_from_bytes(svg_data, Some("test.svg")).expect("load svg");
        assert_eq!(img.width, 10);
        assert_eq!(img.height, 20);
        assert_eq!(img.format_name, "SVG");
    }

    #[test]
    fn svg_hidpi_preserves_intrinsic_size_and_resolves_subpixel_detail() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1">
            <rect x="0.25" width="0.25" height="1" fill="red" opacity="0.5"/>
        </svg>"#;
        let mut img = load_image_from_bytes(svg, None).unwrap();
        let bounds = (0.0, 0.0, 8.0, 4.0);
        assert!(img.is_svg());
        assert!(img.prepare_svg(4.0, 1.0, bounds));
        assert_eq!(img.raster().0, 8);
        assert!(img.prepare_svg(4.0, 2.0, bounds));
        assert_eq!(img.raster_rect(4.0), bounds);
        let (w, h, rgba) = img.raster();
        assert_eq!((w, h), (16, 8));
        // The narrow stripe covers exactly two device pixels. The alpha
        // is already premultiplied and the adjacent pixels remain clear.
        assert_eq!(&rgba[..8], &[0; 8]);
        assert_eq!(&rgba[8..16], &[128, 0, 0, 128, 128, 0, 0, 128]);
        assert_eq!(&rgba[16..20], &[0; 4]);
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.current_frame_data().rgba.len(), 8);
        assert!(img.prepare_svg(1.0, 1.0, bounds));
        assert!(!img.prepare_svg(1.0, 1.0, bounds));
        assert_eq!(img.raster().2, img.current_frame_data().rgba);
    }

    #[test]
    fn svg_deep_zoom_clips_and_reuses_visible_detail() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
            <rect x="256" y="256" width="1" height="1" fill="blue"/>
        </svg>"#;
        let mut img = load_image_from_bytes(svg, None).unwrap();
        let bounds = (32768.0, 32768.0, 32896.0, 32896.0);
        // The virtual 131072-square image would exceed both decoder limits.
        assert!(img.prepare_svg(128.0, 2.0, bounds));
        let (x, y, w, h) = img.raster_rect(128.0);
        assert!(x < bounds.0 && y < bounds.1);
        assert!(x + w >= bounds.2 && y + h >= bounds.3);
        let (width, height, rgba) = img.raster();
        assert!(width <= 512 && height <= 512);
        let offset =
            (((bounds.1 - y) * 2.0) as u32 * width + ((bounds.0 - x) * 2.0) as u32) as usize * 4;
        assert_eq!(&rgba[offset - 4..offset + 4], &[0, 0, 0, 0, 0, 0, 255, 255]);
        assert!(!img.prepare_svg(128.0, 2.0, bounds));
        assert!(!img.prepare_svg(128.0, 2.0, (32800.0, 32768.0, 32928.0, 32896.0)));
        assert!(img.prepare_svg(128.0, 2.0, (0.0, 0.0, 128.0, 128.0)));
        assert!(img.raster().2.iter().all(|&v| v == 0));
    }

    #[test]
    fn svg_fractional_zoom_reuses_resolution_but_updates_draw_size() {
        let mut img = load_image_from_bytes(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="20"/>"#,
            None,
        )
        .unwrap();
        let bounds = (-30.0, -30.0, 200.0, 200.0);
        assert!(img.prepare_svg(1.01, 1.0, bounds));
        assert!(!img.prepare_svg(1.1, 1.0, bounds));
        assert!(img.raster().0 >= 36);
        assert_eq!(img.raster_rect(1.1), (0.0, 0.0, 35.2, 22.0));
        assert!(!img.prepare_svg(f64::NAN, 1.0, bounds));
        assert!(!img.prepare_svg(2.0, 1.0, (-20.0, -20.0, -10.0, -10.0)));
    }

    #[test]
    fn test_load_ppm_bytes() {
        let ppm_data = b"P6\n1 1\n255\n\x00\xFF\x00";
        let mut img = load_image_from_bytes(ppm_data, None).expect("load ppm");
        assert_eq!(img.width, 1);
        assert_eq!(img.height, 1);
        assert_eq!(&img.frames[0].rgba[0..4], &[0, 255, 0, 255]);
        assert!(!img.prepare_svg(3.0, 2.0, (0.0, 0.0, 3.0, 3.0)));
        assert_eq!(img.raster(), (1, 1, img.frames[0].rgba.as_slice()));
        assert_eq!(img.raster_rect(3.0), (0.0, 0.0, 3.0, 3.0));
    }

    #[test]
    fn test_load_pam_premultiplies_alpha() {
        let pam_data =
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n\xFF\x00\x00\x80";
        let img = load_image_from_bytes(pam_data, Some("alpha.pam")).expect("load pam");
        assert_eq!(img.format_name, "PAM");
        // Straight (255, 0, 0, 128) -> premultiplied (128, 0, 0, 128)
        assert_eq!(&img.frames[0].rgba[0..4], &[128, 0, 0, 128]);
    }

    #[test]
    fn test_sample_image_decoding() {
        // 1x1 24-bit RGB BMP image
        let bmp_data = [
            0x42, 0x4d, 0x3a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00, 0x00,
            0x28, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00,
            0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x13, 0x0b, 0x00, 0x00,
            0x13, 0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xff, 0x00,
        ];
        let img = load_image_from_bytes(&bmp_data, Some("test.bmp")).expect("load bmp");
        assert_eq!(img.width, 1);
        assert_eq!(img.height, 1);
        assert_eq!(&img.frames[0].rgba[0..3], &[255, 0, 0]);
    }

    #[test]
    fn test_normalize_frame_delay() {
        // Zero delay fallback to 100ms
        assert_eq!(normalize_frame_delay(0, 1), 100);
        assert_eq!(normalize_frame_delay(10, 0), 100);
        // <= 10ms clamped to 100ms
        assert_eq!(normalize_frame_delay(5, 1), 100);
        assert_eq!(normalize_frame_delay(10, 1), 100);
        // > 10ms preserved exactly
        assert_eq!(normalize_frame_delay(11, 1), 11);
        assert_eq!(normalize_frame_delay(50, 1), 50);
        assert_eq!(normalize_frame_delay(200, 2), 100);
    }
}
