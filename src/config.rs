//! Configuration file parsing for ufm/unframed ini format.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::viewport::{ScalingMode, UpscalingMethod};

#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundMode {
    Solid(u32), // packed straight sRGB ARGB color (optics_gfx_color, 0xAARRGGBB)
    Checks,
}

/// Transparency grid and presentation mode for transparent image regions (GIF, WebP, PNG, SVG).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransparencyGrid {
    /// Classic Photoshop light checkerboard (#FFFFFF and #CCCCCC).
    ChecksLight,
    /// Modern dark theme checkerboard (#202020 and #383838).
    ChecksDark,
    /// Solid pure white backing within image bounds (#FFFFFFFF).
    SolidWhite,
    /// Solid pure black backing within image bounds (#FF000000).
    SolidBlack,
    /// Pass-through to window canvas (no backing behind image).
    Off,
}

impl TransparencyGrid {
    pub fn next(&self) -> Self {
        match self {
            Self::ChecksLight => Self::ChecksDark,
            Self::ChecksDark => Self::SolidWhite,
            Self::SolidWhite => Self::SolidBlack,
            Self::SolidBlack => Self::Off,
            Self::Off => Self::ChecksLight,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::ChecksLight => "checks-light",
            Self::ChecksDark => "checks-dark",
            Self::SolidWhite => "solid-white",
            Self::SolidBlack => "solid-black",
            Self::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let lower = s.to_ascii_lowercase();
        match lower.as_str() {
            "checks" | "checks-light" | "light" | "checkerboard" | "ps" => Some(Self::ChecksLight),
            "checks-dark" | "dark" => Some(Self::ChecksDark),
            "white" | "solid-white" => Some(Self::SolidWhite),
            "black" | "solid-black" => Some(Self::SolidBlack),
            "off" | "none" | "window" => Some(Self::Off),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub background: BackgroundMode,
    pub transparency_grid: TransparencyGrid,
    pub fullscreen: bool,
    pub start_target: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub initial_pan_x: f64,
    pub initial_pan_y: f64,
    pub list_files_at_exit: bool,
    pub loop_input: bool,
    pub overlay_enabled: bool,
    pub overlay_text: String,
    pub overlay_text_color: u32,
    pub overlay_bg_color: u32,
    pub overlay_position_bottom: bool,
    pub recursive_load: bool,
    pub scaling_mode: ScalingMode,
    pub slideshow_duration: f64,
    pub suppress_default_binds: bool,
    pub title_text: String,
    pub upscaling_method: UpscalingMethod,

    pub aliases: HashMap<String, String>,
    pub binds: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            background: BackgroundMode::Solid(0xFF000000), // black
            transparency_grid: TransparencyGrid::ChecksLight,
            fullscreen: false,
            start_target: None,
            width: None,
            height: None,
            initial_pan_x: 0.5,
            initial_pan_y: 0.5,
            list_files_at_exit: false,
            loop_input: true,
            overlay_enabled: false,
            overlay_text: "${ufm_current_index}/${ufm_file_count}   ·   ${ufm_width}×${ufm_height}   ·   ${ufm_scale}%  $ufm_scaling_mode   ·   $ufm_current_file".to_string(),
            overlay_text_color: 0xFFFFFFFF, // white
            overlay_bg_color: 0xC3000000,   // semi-transparent black
            overlay_position_bottom: false,
            recursive_load: false,
            scaling_mode: ScalingMode::Full,
            slideshow_duration: 0.0,
            suppress_default_binds: false,
            title_text: "ufm - [${ufm_current_index}/${ufm_file_count}] [${ufm_width}x${ufm_height}] [${ufm_scale}%] $ufm_current_file [$ufm_scaling_mode]".to_string(),
            upscaling_method: UpscalingMethod::Linear,

            aliases: HashMap::new(),
            binds: Vec::new(),
        }
    }
}

pub fn parse_hex_color(hex: &str, default_alpha: u8) -> Option<u32> {
    let clean = hex.trim().trim_start_matches('#');
    if !clean.is_ascii() {
        return None;
    }
    match clean.len() {
        6 => {
            let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
            let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
            let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
            Some(pack_color(r, g, b, default_alpha))
        }
        8 => {
            let a = u8::from_str_radix(&clean[0..2], 16).ok()?;
            let r = u8::from_str_radix(&clean[2..4], 16).ok()?;
            let g = u8::from_str_radix(&clean[4..6], 16).ok()?;
            let b = u8::from_str_radix(&clean[6..8], 16).ok()?;
            Some(pack_color(r, g, b, a))
        }
        _ => None,
    }
}

/// Pack straight sRGB `(r, g, b, a)` channels into an `optics_gfx_color` (`0xAARRGGBB`).
pub fn pack_color(r: u8, g: u8, b: u8, a: u8) -> u32 {
    optics_app::ui::Color::rgba(r, g, b, a).raw()
}

pub fn find_config_file() -> Option<PathBuf> {
    if let Ok(path) = env::var("ufm_config").or_else(|_| env::var("unframed_config")) {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }

    let mut candidates = Vec::new();

    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        candidates.push(PathBuf::from(xdg.clone()).join("ufm/config"));
        candidates.push(PathBuf::from(xdg).join("unframed/config"));
    }

    if let Ok(home) = env::var("HOME") {
        let home_p = PathBuf::from(home);
        candidates.push(home_p.join(".config/ufm/config"));
        candidates.push(home_p.join(".config/unframed/config"));
        candidates.push(home_p.join(".ufm_config"));
        candidates.push(home_p.join(".unframed_config"));
    }

    candidates.push(PathBuf::from("/etc/ufm/config"));
    candidates.push(PathBuf::from("/usr/local/etc/ufm/config"));

    candidates.into_iter().find(|p| p.is_file())
}

impl Config {
    /// Requested logical size before the compositor sends its first configure.
    pub fn initial_size(&self, image: Option<(u32, u32)>) -> (i32, i32) {
        const FALLBACK: (i32, i32) = (1280, 720);
        let Some((w, h)) = image.filter(|&(w, h)| w > 0 && h > 0) else {
            return (
                self.width.unwrap_or(FALLBACK.0),
                self.height.unwrap_or(FALLBACK.1),
            );
        };
        let (w, h) = (f64::from(w), f64::from(h));
        let scale = match (self.width, self.height) {
            (Some(width), Some(height)) => return (width, height),
            (Some(width), None) => f64::from(width) / w,
            (None, Some(height)) => f64::from(height) / h,
            (None, None) => (f64::from(FALLBACK.0) / w)
                .min(f64::from(FALLBACK.1) / h)
                .min(1.0),
        };
        (
            (w * scale).round().max(1.0) as i32,
            (h * scale).round().max(1.0) as i32,
        )
    }

    pub fn load_from_file(&mut self, path: &Path) -> Result<(), String> {
        let content = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read config file {}: {e}", path.display()))?;
        self.parse_ini(&content);
        Ok(())
    }

    pub fn parse_ini(&mut self, content: &str) {
        let mut section = "";

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }

            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim();
                continue;
            }

            let Some((key, val)) = line.split_once('=') else {
                continue;
            };

            // In the bundled bindings, the first '=' in '= = zoom 1' is the key.
            let (key, val) = if section == "binds" && key.is_empty() {
                let Some(command) = val.trim_start().strip_prefix('=') else {
                    continue;
                };
                ("=", command.trim())
            } else {
                (key.trim(), val.trim())
            };

            match section {
                "options" => self.parse_option(key, val),
                "aliases" => {
                    self.aliases.insert(key.to_string(), val.to_string());
                }
                "binds" => {
                    self.binds.push((key.to_string(), val.to_string()));
                }
                _ => {}
            }
        }
    }

    fn parse_option(&mut self, key: &str, val: &str) {
        match key {
            "background" => {
                if val.eq_ignore_ascii_case("checks") {
                    self.background = BackgroundMode::Checks;
                } else if let Some(color) = parse_hex_color(val, 255) {
                    self.background = BackgroundMode::Solid(color);
                }
            }
            "transparency_grid" | "transparency" => {
                if let Some(mode) = TransparencyGrid::parse(val) {
                    self.transparency_grid = mode;
                }
            }
            "fullscreen" => {
                self.fullscreen = parse_bool(val).unwrap_or(self.fullscreen);
            }
            "width" => {
                if let Ok(w) = val.parse::<i32>() {
                    if w > 0 {
                        self.width = Some(w);
                    }
                }
            }
            "height" => {
                if let Ok(h) = val.parse::<i32>() {
                    if h > 0 {
                        self.height = Some(h);
                    }
                }
            }
            "initial_pan" => {
                let parts: Vec<&str> = val.split_whitespace().collect();
                if parts.len() == 2 {
                    if let (Ok(x), Ok(y)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                        self.initial_pan_x = x / 100.0;
                        self.initial_pan_y = y / 100.0;
                    }
                }
            }
            "list_files_at_exit" => {
                self.list_files_at_exit = parse_bool(val).unwrap_or(self.list_files_at_exit);
            }
            "loop_input" => {
                self.loop_input = parse_bool(val).unwrap_or(self.loop_input);
            }
            "overlay" => {
                self.overlay_enabled = parse_bool(val).unwrap_or(self.overlay_enabled);
            }
            "overlay_text" => {
                self.overlay_text = val.to_string();
            }
            "overlay_text_color" => {
                if let Some(c) = parse_hex_color(val, 255) {
                    self.overlay_text_color = c;
                }
            }
            "overlay_background_color" | "overlay_bg_color" => {
                if let Some(c) = parse_hex_color(val, 200) {
                    self.overlay_bg_color = c;
                }
            }
            "overlay_position_bottom" => {
                self.overlay_position_bottom =
                    parse_bool(val).unwrap_or(self.overlay_position_bottom);
            }
            "recursively" | "recursive_load" => {
                self.recursive_load = parse_bool(val).unwrap_or(self.recursive_load);
            }
            "scaling_mode" => {
                if let Some(mode) = ScalingMode::parse(val) {
                    self.scaling_mode = mode;
                }
            }
            "slideshow_duration" => {
                if let Ok(d) = val.parse::<f64>() {
                    if d.is_finite() && d >= 0.0 {
                        self.slideshow_duration = d;
                    }
                }
            }
            "suppress_default_binds" => {
                self.suppress_default_binds =
                    parse_bool(val).unwrap_or(self.suppress_default_binds);
            }
            "title_text" => {
                self.title_text = val.to_string();
            }
            "upscaling_method" => {
                if let Some(method) = UpscalingMethod::parse(val) {
                    self.upscaling_method = method;
                }
            }
            _ => {}
        }
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "on" => Some(true),
        "false" | "no" | "0" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ini_basic() {
        let ini = r#"
        # Comment line
        [options]
        background = checks
        scaling_mode = crop
        slideshow_duration = 3.5
        overlay = true

        [aliases]
        x = close
        n = next

        [binds]
        q = quit
        <Left> = prev
        "#;
        let mut cfg = Config::default();
        cfg.parse_ini(ini);

        assert_eq!(cfg.background, BackgroundMode::Checks);
        assert_eq!(cfg.scaling_mode, ScalingMode::Crop);
        assert_eq!(cfg.slideshow_duration, 3.5);
        assert!(cfg.overlay_enabled);
        assert_eq!(cfg.aliases.get("x").map(|s| s.as_str()), Some("close"));
        assert_eq!(cfg.binds.len(), 2);
    }

    #[test]
    fn test_transparency_grid_parse_and_cycle() {
        assert_eq!(
            TransparencyGrid::parse("checks-light"),
            Some(TransparencyGrid::ChecksLight)
        );
        assert_eq!(
            TransparencyGrid::parse("ps"),
            Some(TransparencyGrid::ChecksLight)
        );
        assert_eq!(
            TransparencyGrid::parse("checks-dark"),
            Some(TransparencyGrid::ChecksDark)
        );
        assert_eq!(
            TransparencyGrid::parse("white"),
            Some(TransparencyGrid::SolidWhite)
        );
        assert_eq!(
            TransparencyGrid::parse("black"),
            Some(TransparencyGrid::SolidBlack)
        );
        assert_eq!(TransparencyGrid::parse("off"), Some(TransparencyGrid::Off));
        assert_eq!(TransparencyGrid::parse("invalid"), None);

        let mut mode = TransparencyGrid::ChecksLight;
        mode = mode.next();
        assert_eq!(mode, TransparencyGrid::ChecksDark);
        mode = mode.next();
        assert_eq!(mode, TransparencyGrid::SolidWhite);
        mode = mode.next();
        assert_eq!(mode, TransparencyGrid::SolidBlack);
        mode = mode.next();
        assert_eq!(mode, TransparencyGrid::Off);
        mode = mode.next();
        assert_eq!(mode, TransparencyGrid::ChecksLight);

        let ini = r#"
        [options]
        transparency_grid = checks-dark
        "#;
        let mut cfg = Config::default();
        cfg.parse_ini(ini);
        assert_eq!(cfg.transparency_grid, TransparencyGrid::ChecksDark);
    }

    #[test]
    fn test_parse_hex_color_multibyte_utf8_no_panic() {
        // 6 UTF-8 bytes ("你好") must return None without slicing panic
        assert_eq!(parse_hex_color("你好", 255), None);
        assert_eq!(parse_hex_color("#你好", 255), None);
        assert_eq!(parse_hex_color("zzzzzz", 255), None);
    }

    #[test]
    fn automatic_window_size_and_overrides() {
        let mut cfg = Config::default();
        cfg.parse_ini(include_str!("../files/config"));
        assert_eq!(cfg.initial_size(None), (1280, 720));
        assert_eq!(cfg.initial_size(Some((640, 480))), (640, 480));
        assert_eq!(cfg.initial_size(Some((4000, 2000))), (1280, 640));
        assert_eq!(cfg.initial_size(Some((2000, 4000))), (360, 720));
        assert_eq!(cfg.initial_size(Some((1, 4000))), (1, 720));
        cfg.parse_ini("[options]\nwidth = 800");
        assert_eq!(cfg.initial_size(Some((640, 480))), (800, 600));
        cfg.parse_ini("[options]\nheight = 720");
        assert_eq!(cfg.initial_size(Some((640, 480))), (800, 720));
        cfg.width = None;
        assert_eq!(cfg.initial_size(Some((640, 480))), (960, 720));
    }

    #[test]
    fn test_config_rejects_non_positive_dimensions() {
        let mut cfg = Config::default();
        cfg.parse_ini("[options]\nwidth = 0\nheight = -100\nslideshow_duration = -5\n");
        assert_eq!(cfg.width, None);
        assert_eq!(cfg.height, None);
        assert_eq!(cfg.slideshow_duration, 0.0);
    }

    #[test]
    fn test_parse_hex_color_8_digit_and_option_aliases() {
        assert_eq!(
            parse_hex_color("80112233", 255),
            Some(pack_color(0x11, 0x22, 0x33, 0x80))
        );
        assert_eq!(
            parse_hex_color("#C3000000", 255),
            Some(pack_color(0, 0, 0, 0xC3))
        );

        let mut cfg = Config::default();
        cfg.parse_ini("[options]\noverlay_bg_color = 80102030\nrecursive_load = true\n");
        assert_eq!(cfg.overlay_bg_color, pack_color(0x10, 0x20, 0x30, 0x80));
        assert!(cfg.recursive_load);
    }
}
