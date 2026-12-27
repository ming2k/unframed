//! Core application state, event dispatching, and rendering coordination.

use std::collections::HashMap;
use std::fmt::Write;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use optics_app::gfx::{
    sys as gfx_sys, AddressMode, Device, Encoder, Error as GfxError, Filter, Format, Image,
    Sampler, SamplerDesc,
};
use optics_app::ui::{key, mods, Color, TextSpan};
use optics_app::window::{self, dnd::DndAction};
use optics_app::{Application, Frame, Input, RecordHost, StartHost, StopHost};

use crate::binds::{key_to_string, split_semicolon_commands, BindAction, Binds};
use crate::commands::{default_aliases, split_words};
use crate::config::{BackgroundMode, Config, TransparencyGrid};
use crate::console::Console;
use crate::image_loader::{load_image_from_bytes, load_image_from_path, LoadedImage};
use crate::ipc::IpcServer;
use crate::navigator::Navigator;
use crate::pointer::Pointer;
use crate::viewport::{ScalingMode, UpscalingMethod, Viewport, ZoomSource};

/// Device-backed GPU resources managed strictly within the Optics
/// `on_start` .. `on_stop` lifecycle.
pub struct GpuResources {
    device: Device,
    linear_sampler: Sampler,
    nearest_sampler: Sampler,
    image: Option<Image>,
}

impl GpuResources {
    fn new(device: Device) -> Result<Self, GfxError> {
        let linear = SamplerDesc {
            address_u: AddressMode::ClampToEdge,
            address_v: AddressMode::ClampToEdge,
            address_w: AddressMode::ClampToEdge,
            ..Default::default()
        };
        let linear_sampler = Sampler::new(&device, linear)?;
        let nearest_sampler = Sampler::new(
            &device,
            SamplerDesc {
                min_filter: Filter::Nearest,
                mag_filter: Filter::Nearest,
                mipmap_mode: Filter::Nearest,
                ..linear
            },
        )?;
        Ok(Self {
            device,
            linear_sampler,
            nearest_sampler,
            image: None,
        })
    }

    fn upload_image(&mut self, img: &LoadedImage) {
        let (width, height, pixels) = img.raster();
        if let Some(gpu_img) = &self.image {
            if gpu_img.size() == (width, height)
                && gpu_img.update_region(0, 0, width, height, pixels).is_ok()
            {
                return;
            }
        }

        match Image::from_bytes(&self.device, width, height, Format::Rgba8Unorm, pixels) {
            Ok(gpu_img) => {
                self.image = Some(gpu_img);
            }
            Err(e) => {
                self.image = None;
                eprintln!("Failed to create GPU image: {e}");
            }
        }
    }
}

/// Record a sampled image quad into an Optics display-list [`Encoder`].
///
/// `optics_gfx_encoder_draw_geometry` takes an immutable COW snapshot of `image`
/// and retains `sampler`, making the resulting display list safe for cross-thread
/// presentation.
fn encode_draw_image(
    enc: &mut Encoder,
    image: &Image,
    sampler: Option<&Sampler>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let geom = gfx_sys::optics_gfx_geometry {
        kind: gfx_sys::optics_gfx_geom_kind::OPTICS_GFX_GEOM_RECT,
        _pad: [0; 3],
        stroke: gfx_sys::optics_gfx_stroke_style {
            width: 0.0,
            ..Default::default()
        },
        __bindgen_anon_1: gfx_sys::optics_gfx_geometry__bindgen_ty_1 {
            rect: gfx_sys::optics_gfx_geom_rect_data {
                rect: gfx_sys::optics_gfx_rect { x, y, w, h },
            },
        },
    };
    let brush = gfx_sys::optics_gfx_brush {
        kind: gfx_sys::optics_gfx_brush_kind::OPTICS_GFX_BRUSH_IMAGE_PATTERN,
        blend: gfx_sys::optics_gfx_blend_mode::OPTICS_GFX_BLEND_SRC_OVER,
        opacity: 1.0,
        __bindgen_anon_1: gfx_sys::optics_gfx_brush__bindgen_ty_1 {
            image: gfx_sys::optics_gfx_brush_image_data {
                image: image.as_raw(),
                sampler: sampler.map_or(std::ptr::null_mut(), |s| s.as_raw()),
                src_rect: gfx_sys::optics_gfx_rect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                opaque_only: false,
                tint: 0xFFFF_FFFF,
                clip_rect: gfx_sys::optics_gfx_rect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                clip_radii: Default::default(),
                clip_curvature: 0.0,
            },
        },
    };
    let opts = gfx_sys::optics_gfx_encoder_draw_geometry_opts {
        geom: &geom,
        brush: &brush,
        slot: 0,
        use_slot: false,
    };
    // SAFETY: `enc` is a live mutable Encoder; `image` and `sampler` are live GPU handles
    // retained/snapshotted by optics_gfx_encoder_draw_geometry for the display list lifetime.
    unsafe { gfx_sys::optics_gfx_encoder_draw_geometry(enc.as_raw(), &opts) };
}

fn draw_checkerboard(
    enc: &mut Encoder,
    w: f32,
    h: f32,
    tile_size: f32,
    c1: u32,
    c2: u32,
    visible_bounds: Option<(f32, f32, f32, f32)>,
) {
    let (min_x, min_y, max_x, max_y) = match visible_bounds {
        Some((x0, y0, x1, y1)) => {
            let start_x = x0.max(0.0);
            let start_y = y0.max(0.0);
            let end_x = x1.min(w);
            let end_y = y1.min(h);
            if start_x >= end_x || start_y >= end_y {
                return;
            }
            (start_x, start_y, end_x, end_y)
        }
        None => (0.0, 0.0, w, h),
    };

    // 1. Fill base tone across visible sub-rectangle
    enc.fill_rect(min_x, min_y, max_x - min_x, max_y - min_y, c1);

    // 2. Compute tile row/col indices anchored to image origin (0, 0)
    let row_start = (min_y / tile_size).floor() as i32;
    let row_end = (max_y / tile_size).ceil() as i32;
    let col_start = (min_x / tile_size).floor() as i32;
    let col_end = (max_x / tile_size).ceil() as i32;

    for r in row_start..row_end {
        let box_y = (r as f32) * tile_size;
        let draw_y = box_y.max(min_y);
        let draw_h = ((box_y + tile_size).min(max_y) - draw_y).max(0.0);
        if draw_h <= 0.0 {
            continue;
        }

        for c in col_start..col_end {
            if (r + c).rem_euclid(2) == 1 {
                let box_x = (c as f32) * tile_size;
                let draw_x = box_x.max(min_x);
                let draw_w = ((box_x + tile_size).min(max_x) - draw_x).max(0.0);
                if draw_w > 0.0 {
                    enc.fill_rect(draw_x, draw_y, draw_w, draw_h, c2);
                }
            }
        }
    }
}

struct ImagePlacement {
    size: (f32, f32),
    center: (f32, f32),
    visible: (f32, f32, f32, f32),
}

impl ImagePlacement {
    fn new(vp: &Viewport, img: &LoadedImage) -> Self {
        let w = img.width as f64 * vp.scale;
        let h = img.height as f64 * vp.scale;
        let size = (w as f32, h as f32);
        let center = ((vp.x + w * 0.5) as f32, (vp.y + h * 0.5) as f32);
        let visible = compute_local_viewport_aabb(
            (vp.buffer_width as f32, vp.buffer_height as f32),
            center,
            size,
            vp.rotation,
            vp.mirrored,
        );
        Self {
            size,
            center,
            visible,
        }
    }
}

/// Compute the visible Axis-Aligned Bounding Box (AABB) of the screen viewport
/// in the image's local coordinate system after inverse transformation.
fn compute_local_viewport_aabb(
    win_size: (f32, f32),
    center: (f32, f32),
    scaled_size: (f32, f32),
    rotation_deg: f64,
    mirrored: bool,
) -> (f32, f32, f32, f32) {
    let (win_w, win_h) = win_size;
    let (cx, cy) = center;
    let (scaled_w, scaled_h) = scaled_size;
    let mirror_factor = if mirrored { -1.0f32 } else { 1.0f32 };
    let rad = (rotation_deg * std::f64::consts::PI / 180.0) as f32;
    let cos_t = rad.cos();
    let sin_t = rad.sin();

    // Map screen point (sx, sy) -> local image point (lx, ly)
    let screen_to_local = |sx: f32, sy: f32| -> (f32, f32) {
        let u0_x = sx - cx;
        let u0_y = sy - cy;
        // Inverse mirroring
        let u1_x = u0_x * mirror_factor;
        let u1_y = u0_y;
        // Inverse rotation (by -rad):
        let u2_x = u1_x * cos_t + u1_y * sin_t;
        let u2_y = -u1_x * sin_t + u1_y * cos_t;
        (u2_x + scaled_w * 0.5, u2_y + scaled_h * 0.5)
    };

    let p1 = screen_to_local(0.0, 0.0);
    let p2 = screen_to_local(win_w, 0.0);
    let p3 = screen_to_local(win_w, win_h);
    let p4 = screen_to_local(0.0, win_h);

    let min_x = p1.0.min(p2.0).min(p3.0).min(p4.0);
    let max_x = p1.0.max(p2.0).max(p3.0).max(p4.0);
    let min_y = p1.1.min(p2.1).min(p3.1).min(p4.1);
    let max_y = p1.1.max(p2.1).max(p3.1).max(p4.1);

    (min_x, min_y, max_x, max_y)
}

// Keep the caret in view without changing the editable buffer or IME offsets.
fn visible_suffix(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> &str {
    if measure(text) <= width {
        return text;
    }
    let mut low = 0;
    let mut high = text.len();
    while low < high {
        let mut mid = (low + high) / 2;
        while !text.is_char_boundary(mid) {
            mid -= 1;
        }
        if measure(&text[mid..]) <= width {
            high = mid;
        } else {
            low = mid + text[mid..].chars().next().unwrap().len_utf8();
        }
    }
    &text[low..]
}

pub struct App {
    pub config: Config,
    pub navigator: Navigator,
    pub viewport: Viewport,
    pub binds: Binds,
    pub aliases: HashMap<String, String>,
    pub console: Console,

    pub current_image: Option<LoadedImage>,
    pub gpu: Option<GpuResources>,
    pub gpu_needs_upload: bool,
    pub needs_redraw: bool,
    last_window_title: String,

    pub ipc_rx: Receiver<String>,
    pub _ipc_server: Option<IpcServer>,

    pub fullscreen: bool,
    pub overlay_enabled: bool,
    pub slideshow_elapsed_s: f64,
    pub last_frame_time: Instant,
    pub last_file_poll: Instant,

    pointer: Pointer,
    device_scale: f32,
    pub should_quit: bool,
    pub stdin_data: Option<Vec<u8>>,
    pub initial_command_run: bool,
    pub startup_commands: Vec<String>,
    pub on_image_change_commands: Vec<String>,
}

impl App {
    pub fn new(
        config: Config,
        paths: Vec<String>,
        stdin_data: Option<Vec<u8>>,
        startup_commands: Vec<String>,
        on_image_change_commands: Vec<String>,
    ) -> Self {
        let (tx, rx): (Sender<String>, Receiver<String>) = channel();
        let ipc_server = IpcServer::start(tx);

        let mut navigator = Navigator::new();
        navigator.loop_input = config.loop_input;
        for p in &paths {
            navigator.add(p, config.recursive_load);
        }

        if let Some(target) = config.start_target.as_deref() {
            if let Ok(index) = target.parse() {
                navigator.select_abs(index);
            } else if let Some(pos) = navigator.find_path(target) {
                navigator.select_abs((pos + 1) as isize);
            }
        }

        let image = Self::decode_selection(&mut navigator, stdin_data.as_deref());
        let (width, height) =
            config.initial_size(image.as_ref().map(|img| (img.width, img.height)));
        let mut viewport = Viewport::new(width.into(), height.into());
        viewport.scaling_mode = config.scaling_mode;
        viewport.upscaling_method = config.upscaling_method;
        viewport.pan_factor_x = config.initial_pan_x;
        viewport.pan_factor_y = config.initial_pan_y;

        let mut binds = Binds::new();
        if !config.suppress_default_binds {
            binds.load_defaults();
        }
        for (k, cmd) in &config.binds {
            binds.add(k, cmd);
        }

        let mut aliases = default_aliases();
        for (alias, cmd) in &config.aliases {
            aliases.insert(alias.clone(), cmd.clone());
        }

        let fullscreen = config.fullscreen;
        let overlay_enabled = config.overlay_enabled;

        let mut app = Self {
            config,
            navigator,
            viewport,
            binds,
            aliases,
            console: Console::new(),

            current_image: None,
            gpu: None,
            gpu_needs_upload: false,
            needs_redraw: true,
            last_window_title: String::new(),

            ipc_rx: rx,
            _ipc_server: ipc_server,

            fullscreen,
            overlay_enabled,
            slideshow_elapsed_s: 0.0,
            last_frame_time: Instant::now(),
            last_file_poll: Instant::now(),

            pointer: Pointer::default(),
            device_scale: 1.0,
            should_quit: false,
            stdin_data,
            initial_command_run: false,
            startup_commands,
            on_image_change_commands,
        };

        app.set_image(image);
        app
    }

    fn decode_selection(
        navigator: &mut Navigator,
        stdin_data: Option<&[u8]>,
    ) -> Option<LoadedImage> {
        while let Some(path) = navigator.selection() {
            let result = if path == "-" {
                stdin_data
                    .ok_or_else(|| "Missing stdin data".to_string())
                    .and_then(|bytes| load_image_from_bytes(bytes, Some("stdin")))
            } else {
                load_image_from_path(path)
            };
            match result {
                Ok(img) => return Some(img),
                Err(e) => {
                    eprintln!("Error loading {path}: {e}");
                    navigator.remove_current();
                }
            }
        }
        None
    }

    pub fn reload_current_image(&mut self) {
        let image = Self::decode_selection(&mut self.navigator, self.stdin_data.as_deref());
        self.set_image(image);
    }

    fn set_image(&mut self, image: Option<LoadedImage>) {
        self.pointer.cancel();
        self.current_image = image;
        self.gpu_needs_upload = self.current_image.is_some();
        self.needs_redraw = true;
        if let Some(img) = &self.current_image {
            self.viewport.reset(img.width, img.height);
            self.run_on_image_change_commands();
        } else if let Some(gpu) = &mut self.gpu {
            gpu.image = None;
        }
    }

    fn run_on_image_change_commands(&mut self) {
        let cmds = self.on_image_change_commands.clone();
        for cmd in cmds {
            self.execute_command(&cmd);
        }
    }

    pub fn execute_command(&mut self, command_str: &str) {
        for subcmd in split_semicolon_commands(command_str) {
            self.execute_single_command(&subcmd, 0);
        }
    }

    fn execute_single_command(&mut self, command_str: &str, alias_depth: usize) {
        const MAX_ALIAS_DEPTH: usize = 8;

        let trimmed = command_str.trim();
        if trimmed.is_empty() {
            return;
        }

        let words = split_words(trimmed);
        if words.is_empty() {
            return;
        }

        let first = &words[0];
        if alias_depth < MAX_ALIAS_DEPTH {
            if let Some(target) = self.aliases.get(first).cloned() {
                let mut new_cmd = target;
                for w in &words[1..] {
                    new_cmd.push(' ');
                    new_cmd.push_str(w);
                }
                for subcmd in split_semicolon_commands(&new_cmd) {
                    self.execute_single_command(&subcmd, alias_depth + 1);
                }
                return;
            }
        }

        self.needs_redraw = true;

        let args = &words[1..];
        if self.pointer.selection().is_some()
            && matches!(
                first.as_str(),
                "zoom" | "pan" | "rotate" | "flip" | "center" | "reset" | "scaling"
            )
        {
            self.pointer.cancel();
        }
        match first.as_str() {
            "quit" => self.quit(),
            "close" => {
                if args.is_empty() {
                    self.close_image(None);
                } else if args[0].eq_ignore_ascii_case("all") {
                    self.close_all_images();
                } else if let Ok(idx) = args[0].parse::<isize>() {
                    self.close_image(Some(idx));
                }
            }
            "next" => {
                let offset = args
                    .first()
                    .and_then(|s| s.parse::<isize>().ok())
                    .unwrap_or(1);
                self.next_image(offset);
            }
            "prev" => {
                let offset = args
                    .first()
                    .and_then(|s| s.parse::<isize>().ok())
                    .unwrap_or(1);
                self.prev_image(offset);
            }
            "goto" => {
                if let Some(idx) = args.first().and_then(|s| s.parse::<isize>().ok()) {
                    self.goto_image(idx);
                }
            }
            "zoom" => match args {
                [mode, x0, y0, x1, y1] if mode.eq_ignore_ascii_case("zone") => {
                    if let (Some(img), Ok(x0), Ok(y0), Ok(x1), Ok(y1)) = (
                        &self.current_image,
                        x0.parse(),
                        y0.parse(),
                        x1.parse(),
                        y1.parse(),
                    ) {
                        self.viewport
                            .zoom_to_rect((x0, y0), (x1, y1), img.width, img.height);
                    }
                }
                [arg] if arg.eq_ignore_ascii_case("actual") => self.zoom_actual(),
                [arg] => {
                    if let Ok(amount) = arg.parse::<f64>() {
                        self.zoom(amount);
                    }
                }
                _ => {}
            },
            "pan" => {
                if args.len() >= 2 {
                    if let (Ok(dx), Ok(dy)) = (args[0].parse::<f64>(), args[1].parse::<f64>()) {
                        self.pan(dx, dy);
                    }
                }
            }
            "rotate" => {
                if args.len() >= 2 {
                    let to = args[0].eq_ignore_ascii_case("to");
                    if let Ok(angle) = args[1].parse::<f64>() {
                        self.rotate(to, angle);
                    }
                }
            }
            "flip" => {
                if let Some(dir) = args.first() {
                    let vert = dir.eq_ignore_ascii_case("vertical");
                    self.flip(vert);
                }
            }
            "open" => {
                let mut recursive = false;
                let mut paths = Vec::new();
                for a in args {
                    if a == "-r" {
                        recursive = true;
                    } else {
                        paths.push(a.clone());
                    }
                }
                if !paths.is_empty() {
                    self.open_paths(&paths, recursive);
                }
            }
            "fullscreen" => self.toggle_fullscreen(),
            "overlay" => self.toggle_overlay(),
            "center" => self.center(),
            "reset" => self.reset_view(),
            "next_frame" => self.next_frame(),
            "toggle_playing" => self.toggle_playing(),
            "scaling" => {
                if let Some(arg) = args.first() {
                    if arg.eq_ignore_ascii_case("next") {
                        self.set_scaling_mode(None);
                    } else if let Some(mode) = ScalingMode::parse(arg) {
                        self.set_scaling_mode(Some(mode));
                    }
                } else {
                    self.set_scaling_mode(None);
                }
            }
            "upscaling" => {
                if let Some(arg) = args.first() {
                    if arg.eq_ignore_ascii_case("next") {
                        self.set_upscaling_method(None);
                    } else if let Some(m) = UpscalingMethod::parse(arg) {
                        self.set_upscaling_method(Some(m));
                    }
                } else {
                    self.set_upscaling_method(None);
                }
            }
            "slideshow" => {
                if let Some(arg) = args.first() {
                    if let Some(val_str) = arg.strip_prefix('+') {
                        if let Ok(val) = val_str.parse::<f64>() {
                            self.set_slideshow(Some(val), None);
                        }
                    } else if let Some(val_str) = arg.strip_prefix('-') {
                        if let Ok(val) = val_str.parse::<f64>() {
                            self.set_slideshow(Some(-val), None);
                        }
                    } else if let Ok(val) = arg.parse::<f64>() {
                        self.set_slideshow(None, Some(val));
                    }
                }
            }
            "background" => {
                if let Some(arg) = args.first() {
                    if arg.eq_ignore_ascii_case("checks") {
                        self.config.background = BackgroundMode::Checks;
                    } else if let Some(c) = crate::config::parse_hex_color(arg, 255) {
                        self.config.background = BackgroundMode::Solid(c);
                    }
                }
            }
            "transparency" => {
                if let Some(arg) = args.first() {
                    if arg.eq_ignore_ascii_case("next") {
                        self.cycle_transparency();
                    } else if let Some(mode) = TransparencyGrid::parse(arg) {
                        self.set_transparency(mode);
                    }
                } else {
                    self.cycle_transparency();
                }
            }
            "bind" => {
                if args.len() >= 2 {
                    let keys = &args[0];
                    let cmd = args[1..].join(" ");
                    self.binds.add(keys, &cmd);
                }
            }
            "alias" => {
                if args.len() >= 2 {
                    let alias = &args[0];
                    let cmd = args[1..].join(" ");
                    self.aliases.insert(alias.clone(), cmd);
                }
            }
            "exec" => {
                let cmd_str = args.join(" ");
                let envs = self.get_env_vars();
                std::thread::spawn(move || {
                    let mut cmd = Command::new("sh");
                    cmd.arg("-c").arg(&cmd_str);
                    for (k, v) in envs {
                        cmd.env(k, v);
                    }
                    let _ = cmd.status();
                });
            }
            _ => {}
        }
    }

    pub fn on_start(&mut self, host: &StartHost) -> bool {
        let Some(device) = host.try_optics_gfx_device() else {
            return true;
        };
        match GpuResources::new(device) {
            Ok(gpu) => {
                // Defer the first upload until the actual surface size and scale are known.
                self.gpu_needs_upload = self.current_image.is_some();
                self.gpu = Some(gpu);
                true
            }
            Err(e) => {
                eprintln!("Failed to initialize Optics GPU resources: {e}");
                false
            }
        }
    }

    pub fn on_stop(&mut self, _host: &StopHost) {
        // Deterministically release all device-backed GPU resources before
        // Optics tears down the Vulkan device.
        self.gpu = None;
    }

    /// Observe the pointer edges that would otherwise merge into a single frame.
    ///
    /// # Safety
    /// Pass a live Optics window event whose payload matches its type tag.
    pub unsafe fn on_event(&mut self, event: &window::sys::optics_window_event) -> bool {
        // SAFETY: the caller guarantees the event has the matching payload.
        unsafe { self.pointer.observe(event) };
        true
    }

    pub fn on_build(&mut self, frame: &mut Frame<'_>, input: &Input) {
        if self.should_quit {
            Application::quit();
            return;
        }

        let (win_w_f, win_h_f) = input.display_size();
        let win_w = win_w_f as f64;
        let win_h = win_h_f as f64;
        if win_w > 0.0 && win_h > 0.0 {
            let size_changed = (win_w - self.viewport.buffer_width).abs() > 1e-3
                || (win_h - self.viewport.buffer_height).abs() > 1e-3;
            if size_changed {
                let (img_w, img_h) = self
                    .current_image
                    .as_ref()
                    .map(|img| (img.width, img.height))
                    .unwrap_or((0, 0));
                self.pointer.cancel();
                self.viewport.set_window_size(win_w, win_h, img_w, img_h);
                self.needs_redraw = true;
            }
        }

        if self.device_scale != frame.scale() {
            self.device_scale = frame.scale();
            self.needs_redraw = true;
        }

        if !self.initial_command_run {
            self.initial_command_run = true;
            if self.fullscreen {
                window::window_fullscreen();
            }
            let cmds = self.startup_commands.clone();
            for c in cmds {
                self.execute_command(&c);
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(self.last_frame_time).as_secs_f64();
        self.last_frame_time = now;

        let was_playing = self.viewport.playing;
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            self.execute_command(&cmd);
        }

        let committed_text = input.text();
        let mods_mask = input.mods();
        let mut block_pointer = self.console.active;
        // Process keyboard inputs
        let mut console_just_activated = false;
        for k in input.pressed_keys() {
            if self.console.active {
                match k.key {
                    key::ESCAPE => {
                        self.console.deactivate();
                        self.needs_redraw = true;
                    }
                    key::RETURN => {
                        self.needs_redraw = true;
                        if let Some(cmd) = self.console.submit() {
                            self.execute_command(&cmd);
                        }
                    }
                    key::BACKSPACE => {
                        self.console.backspace();
                        self.needs_redraw = true;
                    }
                    key::DELETE => {
                        self.console.delete();
                        self.needs_redraw = true;
                    }
                    key::LEFT => {
                        self.console.move_left();
                        self.needs_redraw = true;
                    }
                    key::RIGHT => {
                        self.console.move_right();
                        self.needs_redraw = true;
                    }
                    key::HOME => {
                        self.console.move_home();
                        self.needs_redraw = true;
                    }
                    key::END => {
                        self.console.move_end();
                        self.needs_redraw = true;
                    }
                    key::UP => {
                        self.console.history_prev();
                        self.needs_redraw = true;
                    }
                    key::DOWN => {
                        self.console.history_next();
                        self.needs_redraw = true;
                    }
                    key::TAB => {
                        self.console.complete();
                        self.needs_redraw = true;
                    }
                    c if (32..=126).contains(&c)
                        && committed_text.is_empty()
                        && (mods_mask & (mods::CTRL | mods::ALT | mods::SUPER)) == 0 =>
                    {
                        let ch = (c as u8) as char;
                        let shifted = (mods_mask & mods::SHIFT) != 0;
                        let ch = if shifted { ch.to_ascii_uppercase() } else { ch };
                        self.console.insert_char(ch);
                        self.needs_redraw = true;
                    }
                    _ => {}
                }
            } else {
                if k.key == key::ESCAPE {
                    block_pointer = true;
                    if self.pointer.cancel() {
                        self.needs_redraw = true;
                        continue;
                    }
                }

                // Check if triggering console with ':'
                let is_colon = committed_text.starts_with(':')
                    || k.key == key::char(':')
                    || (k.key == key::char(';') && (mods_mask & mods::SHIFT) != 0);

                if is_colon {
                    self.console.activate();
                    console_just_activated = true;
                    self.needs_redraw = true;
                    continue;
                }

                // Normal bind handling
                if let Some(key_str) = key_to_string(k.key, mods_mask) {
                    match self.binds.handle_key(&key_str) {
                        BindAction::Execute(cmds) => {
                            for cmd in cmds {
                                self.execute_command(&cmd);
                            }
                        }
                        BindAction::Pending => {}
                        BindAction::None => {}
                    }
                }
            }
        }

        if !self.console.active
            && committed_text.starts_with(':')
            && input.pressed_keys().next().is_none()
        {
            self.console.activate();
            console_just_activated = true;
            self.needs_redraw = true;
        }

        if block_pointer || self.console.active || console_just_activated {
            self.binds.cancel_pending();
            self.needs_redraw |= self.pointer.cancel();
        } else if let Some(img) = &self.current_image {
            self.needs_redraw |=
                self.pointer
                    .update(input, &mut self.viewport, (img.width, img.height));
            if let Some(hint) = self.pointer.cursor_hint() {
                frame.set_cursor_hint(hint);
            }
        } else {
            self.pointer.cancel();
        }

        // A single IME commit may include both the opening colon and the command.
        if self.console.active {
            let text = if console_just_activated {
                committed_text.strip_prefix(':').unwrap_or(committed_text)
            } else {
                committed_text
            };
            if !text.is_empty() {
                self.console.insert_text(text);
                self.needs_redraw = true;
            }
        }

        // Report surrounding text context to Wayland text-input-v3 IME when console is active
        if self.console.active {
            frame.set_text_context(
                &self.console.buffer,
                self.console.cursor_byte_offset() as u32,
                false,
            );
        }

        // Handle Drag & Drop from Wayland file managers
        if let Some(drop_info) = frame.dnd_drop_target("main_window", DndAction::COPY.0) {
            if drop_info.is_dropped {
                if let Some(payload) = drop_info.payload {
                    for line in payload.lines() {
                        let trimmed = line.trim();
                        let path = if trimmed.starts_with("file://") {
                            match window::file_uri_to_path(trimmed) {
                                Some(p) => p,
                                None => continue,
                            }
                        } else {
                            trimmed.to_string()
                        };
                        if !path.is_empty() {
                            self.open_paths(&[path], self.config.recursive_load);
                        }
                    }
                }
            }
        }

        // Check external file modification
        if now.duration_since(self.last_file_poll).as_secs_f64() > 0.5 {
            self.last_file_poll = now;
            if let Some(img) = &self.current_image {
                if let Some(path) = &img.path {
                    if path != "-" {
                        if let Ok(meta) = std::fs::metadata(path) {
                            if let Ok(mod_time) = meta.modified() {
                                if Some(mod_time) != img.modified {
                                    self.reload_current_image();
                                }
                            }
                        }
                    }
                }
            }
        }

        // Animation playback tick & precision deadline computation
        let mut next_wake_ms: Option<u32> = None;
        if self.viewport.playing {
            if let Some(img) = &mut self.current_image {
                if img.is_animated() {
                    // Time spent paused or viewing another image does not belong to this frame.
                    if was_playing && !self.gpu_needs_upload && img.tick_animation(dt * 1000.0) {
                        self.gpu_needs_upload = true;
                        self.needs_redraw = true;
                    }
                    let cur_duration = img.current_frame_data().duration_ms.max(10) as f64;
                    let remaining_ms = (cur_duration - img.frame_timer_ms)
                        .ceil()
                        .clamp(1.0, 60_000.0) as u32;
                    next_wake_ms = Some(next_wake_ms.map_or(remaining_ms, |m| m.min(remaining_ms)));
                }
            }
        }

        // Slideshow tick & precision deadline computation
        if self.config.slideshow_duration > 0.0 && self.navigator.len() > 1 {
            self.slideshow_elapsed_s += dt;
            if self.slideshow_elapsed_s >= self.config.slideshow_duration {
                self.slideshow_elapsed_s = 0.0;
                self.next_image(1);
            }
            let remaining_ms = ((self.config.slideshow_duration - self.slideshow_elapsed_s)
                * 1000.0)
                .ceil()
                .clamp(1.0, 60_000.0) as u32;
            next_wake_ms = Some(next_wake_ms.map_or(remaining_ms, |m| m.min(remaining_ms)));
        }

        // A build may be coalesced while a Wayland frame callback is pending.
        // Only on_record acknowledges that the latest view reached the encoder.
        if self.needs_redraw || (self.gpu.is_some() && self.gpu_needs_upload) {
            Application::request_frame();
        } else {
            window::record_mark_static();
        }
        if let Some(ms) = next_wake_ms {
            window::schedule_wake_ms(ms);
        }

        self.sync_window_title();
        self.draw_chrome(frame, win_w_f, win_h_f);
    }

    fn sync_window_title(&mut self) {
        let title = self.format_overlay_text(&self.config.title_text);
        if title != self.last_window_title {
            window::set_title(&title);
            self.last_window_title = title;
        }
    }

    fn draw_chrome(&self, frame: &mut Frame<'_>, width: f32, height: f32) {
        let empty = self.current_image.is_none();
        if !empty && !self.overlay_enabled && !self.console.active {
            return;
        }
        let panel = Color::rgba(19, 24, 33, 238);
        let foreground = Color::rgba(244, 247, 252, 255);
        let muted = Color::rgba(184, 197, 216, 255);
        let accent = Color::rgba(113, 224, 202, 255);
        let overlay = |f: &mut Frame<'_>| {
            if !empty && self.overlay_enabled {
                let text = self.format_overlay_text(&self.config.overlay_text);
                let panel_width = (f.measure_text(&text, 14.0).width.ceil() + 26.0)
                    .min(width - 20.0)
                    .max(1.0);
                f.row()
                    .width(panel_width)
                    .bg(Color::from_raw(self.config.overlay_bg_color))
                    .padding_xy(12.0, 7.0)
                    .corner_radii(6.0)
                    .show_flat(|f| {
                        f.text(&text)
                            .size(14.0)
                            .color(Color::from_raw(self.config.overlay_text_color))
                            .flex(1.0)
                            .ellipsis()
                            .show();
                    });
            }
        };
        let mut column = frame.column().height(height);
        if empty && !self.console.active {
            column = column.items_center();
        }
        column.padding(10.0).gap(6.0).show_flat(|f| {
            if !self.config.overlay_position_bottom {
                overlay(f);
            }
            f.row().flex(1.0).show_flat(|_| {});
            if empty && !self.console.active {
                f.column()
                    .width((width - 20.0).clamp(1.0, 280.0))
                    .bg(panel)
                    .padding(16.0)
                    .gap(6.0)
                    .corner_radii(8.0)
                    .show_flat(|f| {
                        f.text("Drop images here")
                            .wrap(true)
                            .size(18.0)
                            .color(foreground)
                            .show();
                        f.text("Press : and type open <path>")
                            .color(muted)
                            .wrap(true)
                            .show();
                    });
                f.row().flex(1.0).show_flat(|_| {});
            }
            if self.config.overlay_position_bottom {
                overlay(f);
            }
            if self.console.active {
                let (left, right) = self
                    .console
                    .buffer
                    .split_at(self.console.cursor_byte_offset());
                let left = visible_suffix(left, (width - 80.0).max(0.0), |s| {
                    f.measure_text(s, 15.0).width
                });
                f.row()
                    .bg(panel)
                    .padding_xy(12.0, 9.0)
                    .corner_radii(6.0)
                    .show_flat(|f| {
                        f.rich_text(&[
                            TextSpan::new(": ").color(accent).bold(),
                            TextSpan::new(left),
                            TextSpan::new("|").color(accent).bold(),
                            TextSpan::new(right),
                        ])
                        .size(15.0)
                        .color(foreground)
                        .flex(1.0)
                        .ellipsis()
                        .show();
                        if self.console.buffer.is_empty() && width >= 420.0 {
                            f.text("Tab  Complete    Enter  Run    Esc  Cancel")
                                .size(13.0)
                                .color(muted)
                                .show();
                        }
                    });
            }
        });
    }

    pub fn on_record(&mut self, host: &mut RecordHost) {
        let scale_factor = host.scale();
        if let Some(img) = self.current_image.as_mut().filter(|img| img.is_svg()) {
            let bounds = ImagePlacement::new(&self.viewport, img).visible;
            self.gpu_needs_upload |= img.prepare_svg(self.viewport.scale, scale_factor, bounds);
        }
        if self.gpu_needs_upload {
            if let (Some(gpu), Some(img)) = (&mut self.gpu, &self.current_image) {
                gpu.upload_image(img);
            }
            // Failed allocations leave a blank canvas until the next image change.
            // Never keep requesting frames to retry an unsupported texture size.
            self.gpu_needs_upload = false;
        }

        let mut enc = host.encoder();
        let (gpu_img, sampler) = match &self.gpu {
            Some(gpu) => {
                let s = if self.viewport.upscaling_method == UpscalingMethod::NearestNeighbour
                    && !self.current_image.as_ref().is_some_and(LoadedImage::is_svg)
                {
                    &gpu.nearest_sampler
                } else {
                    &gpu.linear_sampler
                };
                (gpu.image.as_ref(), Some(s))
            }
            None => (None, None),
        };

        self.record_scene(&mut enc, scale_factor, gpu_img, sampler);
        self.needs_redraw = false;
    }

    /// Record the full scene (window background, image-bound transparency grid,
    /// and sampled image quad) into any Optics [`Encoder`].
    ///
    /// Decoupled from [`RecordHost`] so both live GPU presentation and headless
    /// CPU-canvas verification share the exact same command recording path.
    pub fn record_scene(
        &self,
        enc: &mut Encoder,
        scale_factor: f32,
        gpu_image: Option<&Image>,
        sampler: Option<&Sampler>,
    ) {
        let win_w = self.viewport.buffer_width as f32;
        let win_h = self.viewport.buffer_height as f32;

        enc.save();
        enc.scale(scale_factor, scale_factor);

        match self.config.background {
            BackgroundMode::Solid(col) => {
                enc.fill_rect(0.0, 0.0, win_w, win_h, col);
            }
            BackgroundMode::Checks => {
                draw_checkerboard(enc, win_w, win_h, 24.0, 0xFF20_2020, 0xFF36_3636, None);
            }
        }

        if let Some(img) = &self.current_image {
            let ImagePlacement {
                size: (scaled_w, scaled_h),
                center: (cx, cy),
                visible: local_aabb,
            } = ImagePlacement::new(&self.viewport, img);
            enc.save();
            enc.translate(cx, cy);

            if self.viewport.mirrored {
                enc.scale(-1.0, 1.0);
            }
            if self.viewport.rotation != 0.0 {
                let rad = (self.viewport.rotation * std::f64::consts::PI / 180.0) as f32;
                enc.rotate(rad);
            }

            enc.translate(-scaled_w * 0.5, -scaled_h * 0.5);

            // Draw image-bound transparency grid if enabled
            match self.config.transparency_grid {
                TransparencyGrid::ChecksLight => {
                    // Classic Photoshop light checkerboard (#FFFFFF and #CCCCCC)
                    draw_checkerboard(
                        enc,
                        scaled_w,
                        scaled_h,
                        16.0,
                        0xFFFF_FFFF,
                        0xFFCC_CCCC,
                        Some(local_aabb),
                    );
                }
                TransparencyGrid::ChecksDark => {
                    // Modern dark mode checkerboard (#202020 and #383838)
                    draw_checkerboard(
                        enc,
                        scaled_w,
                        scaled_h,
                        16.0,
                        0xFF20_2020,
                        0xFF38_3838,
                        Some(local_aabb),
                    );
                }
                TransparencyGrid::SolidWhite => {
                    let (x0, y0, x1, y1) = (
                        local_aabb.0.max(0.0),
                        local_aabb.1.max(0.0),
                        local_aabb.2.min(scaled_w),
                        local_aabb.3.min(scaled_h),
                    );
                    if x0 < x1 && y0 < y1 {
                        enc.fill_rect(x0, y0, x1 - x0, y1 - y0, 0xFFFF_FFFF);
                    }
                }
                TransparencyGrid::SolidBlack => {
                    let (x0, y0, x1, y1) = (
                        local_aabb.0.max(0.0),
                        local_aabb.1.max(0.0),
                        local_aabb.2.min(scaled_w),
                        local_aabb.3.min(scaled_h),
                    );
                    if x0 < x1 && y0 < y1 {
                        enc.fill_rect(x0, y0, x1 - x0, y1 - y0, 0xFF00_0000);
                    }
                }
                TransparencyGrid::Off => {}
            }

            if let Some(gpu_img) = gpu_image {
                let (x, y, w, h) = img.raster_rect(self.viewport.scale);
                encode_draw_image(enc, gpu_img, sampler, x, y, w, h);
            }

            enc.restore();
        }

        // Draw the selection in screen space, independent of image transforms.
        if let Some(((x0, y0), (x1, y1))) = self.pointer.selection() {
            let (x, y) = (x0.min(x1) as f32, y0.min(y1) as f32);
            let (w, h) = ((x1 - x0).abs() as f32, (y1 - y0).abs() as f32);
            if w >= 1.0 && h >= 1.0 {
                enc.fill_rect(x, y, w, h, 0x3071_E0CA);
                enc.stroke_rect(x, y, w, h, 0xFF13_1821, 3.0);
                enc.stroke_rect(x, y, w, h, 0xFF71_E0CA, 1.0);
            }
        }
        enc.restore();
    }

    pub fn format_overlay_text(&self, mut template: &str) -> String {
        // Only expand the original template. A filename may itself contain '$'.
        let mut result = String::with_capacity(template.len());
        while let Some((literal, rest)) = template.split_once('$') {
            result.push_str(literal);
            template = rest;
            if let Some((name, tail)) = rest.strip_prefix('{').and_then(|s| s.split_once('}')) {
                if self.write_variable(name, &mut result) {
                    template = tail;
                    continue;
                }
            } else if let Some(name) = Self::VARIABLES.iter().find(|&&name| rest.starts_with(name))
            {
                self.write_variable(name, &mut result);
                template = &rest[name.len()..];
                continue;
            }
            result.push('$');
        }
        result.push_str(template);
        result
    }

    pub fn quit(&mut self) {
        if self.config.list_files_at_exit {
            for p in self.navigator.all_paths() {
                println!("{p}");
            }
        }
        self.should_quit = true;
        Application::quit();
    }

    pub fn toggle_fullscreen(&mut self) {
        if self.fullscreen {
            window::window_windowed();
            self.fullscreen = false;
        } else {
            window::window_fullscreen();
            self.fullscreen = true;
        }
    }

    pub fn toggle_overlay(&mut self) {
        self.overlay_enabled = !self.overlay_enabled;
    }

    pub fn next_image(&mut self, offset: isize) {
        let previous = self.navigator.index();
        self.navigator.select_rel(offset);
        if self.navigator.index() != previous || self.current_image.is_none() {
            self.reload_current_image();
        }
    }

    pub fn prev_image(&mut self, offset: isize) {
        self.next_image(offset.saturating_neg());
    }

    pub fn goto_image(&mut self, index: isize) {
        let previous = self.navigator.index();
        self.navigator.select_abs(index);
        if self.navigator.index() != previous || self.current_image.is_none() {
            self.reload_current_image();
        }
    }

    pub fn close_image(&mut self, index: Option<isize>) {
        let current = self.navigator.index();
        let target = match index {
            None => current,
            Some(0) => return,
            Some(i) if i > 0 => (i - 1) as usize,
            Some(i) => (self.navigator.len() as isize + i) as usize,
        };
        if target < self.navigator.len() {
            self.navigator.remove_at(target);
            self.needs_redraw = true;
            if target == current {
                self.reload_current_image();
            }
        }
    }

    pub fn close_all_images(&mut self) {
        self.navigator.remove_all();
        self.reload_current_image();
    }

    pub fn open_paths(&mut self, paths: &[String], recursive: bool) {
        let previous_len = self.navigator.len();
        for p in paths {
            self.navigator.add(p, recursive);
        }
        self.needs_redraw |= previous_len != self.navigator.len();
        if self.current_image.is_none() {
            self.reload_current_image();
        }
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        let (w, h) = self
            .current_image
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((0, 0));
        self.viewport.move_by(dx, dy, w, h);
    }

    pub fn zoom(&mut self, amount: f64) {
        let (w, h) = self
            .current_image
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((0, 0));
        let mx = self.viewport.buffer_width * 0.5;
        let my = self.viewport.buffer_height * 0.5;
        self.viewport
            .zoom(amount, ZoomSource::Keyboard, mx, my, w, h);
    }

    pub fn zoom_actual(&mut self) {
        let (w, h) = self
            .current_image
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((0, 0));
        self.viewport.scale_to_actual(w, h);
    }

    pub fn rotate(&mut self, to: bool, angle: f64) {
        if to {
            self.viewport.rotate_to(angle);
        } else {
            self.viewport.rotate_by(angle);
        }
        if let Some(img) = &self.current_image {
            self.viewport.reframe(img.width, img.height);
        }
    }

    pub fn flip(&mut self, vertical: bool) {
        if vertical {
            self.viewport.flip_v();
        } else {
            self.viewport.flip_h();
        }
        if let Some(img) = &self.current_image {
            self.viewport.reframe(img.width, img.height);
        }
    }

    pub fn center(&mut self) {
        let (w, h) = self
            .current_image
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((0, 0));
        self.viewport.center(w, h);
    }

    pub fn reset_view(&mut self) {
        let (w, h) = self
            .current_image
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((0, 0));
        self.viewport.reset(w, h);
    }

    pub fn next_frame(&mut self) {
        if let Some(img) = &mut self.current_image {
            img.next_frame();
            self.gpu_needs_upload = true;
        }
    }

    pub fn toggle_playing(&mut self) {
        self.viewport.playing = !self.viewport.playing;
    }

    pub fn set_scaling_mode(&mut self, mode: Option<ScalingMode>) {
        let next = mode.unwrap_or_else(|| self.viewport.scaling_mode.next());
        self.viewport.scaling_mode = next;
        let (w, h) = self
            .current_image
            .as_ref()
            .map(|i| (i.width, i.height))
            .unwrap_or((0, 0));
        self.viewport.rescale(w, h);
    }

    pub fn set_upscaling_method(&mut self, method: Option<UpscalingMethod>) {
        let next = method.unwrap_or_else(|| self.viewport.upscaling_method.next());
        self.viewport.upscaling_method = next;
    }

    pub fn set_slideshow(&mut self, delta: Option<f64>, set_val: Option<f64>) {
        if let Some(d) = delta {
            self.config.slideshow_duration = (self.config.slideshow_duration + d).max(0.0);
        } else if let Some(val) = set_val {
            self.config.slideshow_duration = val.max(0.0);
        }
    }

    pub fn cycle_transparency(&mut self) {
        self.config.transparency_grid = self.config.transparency_grid.next();
        self.needs_redraw = true;
    }

    pub fn set_transparency(&mut self, mode: TransparencyGrid) {
        self.config.transparency_grid = mode;
        self.needs_redraw = true;
    }

    const VARIABLES: &'static [&'static str] = &[
        "ufm_pid",
        "unframed_pid",
        "ufm_current_file",
        "ufm_format",
        "ufm_scaling_mode",
        "ufm_upscaling_method",
        "ufm_transparency",
        "ufm_loading",
        "ufm_current_index",
        "ufm_file_count",
        "ufm_width",
        "ufm_height",
        "ufm_scale",
        "ufm_slideshow_duration",
        "ufm_slideshow_elapsed",
    ];

    fn write_variable(&self, name: &str, out: &mut String) -> bool {
        let img = self.current_image.as_ref();
        match name {
            "ufm_pid" | "unframed_pid" => write!(out, "{}", std::process::id()).unwrap(),
            "ufm_current_file" => out.push_str(self.navigator.selection().unwrap_or("")),
            "ufm_format" => out.push_str(img.map_or("", |i| i.format_name.as_str())),
            "ufm_scaling_mode" => out.push_str(self.viewport.scaling_mode.as_str()),
            "ufm_upscaling_method" => out.push_str(self.viewport.upscaling_method.as_str()),
            "ufm_transparency" => out.push_str(self.config.transparency_grid.name()),
            "ufm_loading" => out.push(if img.is_some() { '0' } else { '1' }),
            "ufm_current_index" => {
                let index = if self.navigator.is_empty() {
                    0
                } else {
                    self.navigator.index() + 1
                };
                write!(out, "{index}").unwrap();
            }
            "ufm_file_count" => write!(out, "{}", self.navigator.len()).unwrap(),
            "ufm_width" => write!(out, "{}", img.map_or(0, |i| i.width)).unwrap(),
            "ufm_height" => write!(out, "{}", img.map_or(0, |i| i.height)).unwrap(),
            "ufm_scale" => write!(out, "{:.0}", self.viewport.scale * 100.0).unwrap(),
            "ufm_slideshow_duration" => write!(out, "{}", self.config.slideshow_duration).unwrap(),
            "ufm_slideshow_elapsed" => write!(out, "{:.1}", self.slideshow_elapsed_s).unwrap(),
            _ => return false,
        }
        true
    }

    pub fn get_env_vars(&self) -> Vec<(&'static str, String)> {
        Self::VARIABLES
            .iter()
            .map(|&name| {
                let mut value = String::new();
                self.write_variable(name, &mut value);
                (name, value)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_command_execution() {
        let config = Config::default();
        let mut app = App::new(config, vec![], None, vec![], vec![]);

        app.execute_command("overlay");
        assert!(app.overlay_enabled);
        app.execute_command("overlay");
        assert!(!app.overlay_enabled);

        app.execute_command("scaling next");
        assert_eq!(app.viewport.scaling_mode, ScalingMode::Crop);

        app.execute_command("upscaling nearest");
        assert_eq!(
            app.viewport.upscaling_method,
            UpscalingMethod::NearestNeighbour
        );

        app.execute_command("slideshow +5");
        assert_eq!(app.config.slideshow_duration, 5.0);

        app.execute_command("rotate by 90");
        assert_eq!(app.viewport.rotation, 90.0);

        app.execute_command("flip horizontal");
        assert!(app.viewport.mirrored);

        app.execute_command("background checks");
        assert_eq!(app.config.background, BackgroundMode::Checks);

        app.execute_command("transparency next");
        assert_eq!(app.config.transparency_grid, TransparencyGrid::ChecksDark);
        app.execute_command("transparency white");
        assert_eq!(app.config.transparency_grid, TransparencyGrid::SolidWhite);
        app.execute_command("transparency off");
        assert_eq!(app.config.transparency_grid, TransparencyGrid::Off);
        app.execute_command("transparency checks-light");
        assert_eq!(app.config.transparency_grid, TransparencyGrid::ChecksLight);

        // Compound semicolon chaining in execute_command
        app.execute_command("rotate to 0; flip horizontal; transparency off");
        assert_eq!(app.viewport.rotation, 0.0);
        assert!(!app.viewport.mirrored);
        assert_eq!(app.config.transparency_grid, TransparencyGrid::Off);

        // Cyclic alias must terminate safely without stack overflow
        app.execute_command("alias loop_a loop_b");
        app.execute_command("alias loop_b loop_a");
        app.execute_command("loop_a");
    }

    #[test]
    fn unchanged_selection_preserves_view() {
        let mut app = App::new(
            Config::default(),
            vec!["samples".into()],
            None,
            vec![],
            vec![],
        );
        app.goto_image(2);
        app.viewport.scale = 3.0;
        app.gpu_needs_upload = false;
        app.close_image(Some(1));
        app.goto_image(1);
        app.navigator.loop_input = false;
        app.prev_image(1);
        assert!(!app.gpu_needs_upload);
        assert_eq!(app.viewport.scale, 3.0);
        assert_eq!(
            app.navigator.selection(),
            app.current_image.as_ref().unwrap().path.as_deref()
        );
    }

    #[test]
    fn console_keeps_utf8_caret_visible() {
        let measure = |s: &str| s.chars().count() as f32;
        assert_eq!(visible_suffix("open 图片.png", 5.0, measure), "片.png");
        assert_eq!(visible_suffix("中文", 0.0, measure), "");
    }

    #[test]
    fn test_app_overlay_formatting() {
        let config = Config::default();
        let app = App::new(config, vec![], None, vec![], vec![]);
        let text =
            app.format_overlay_text("[$ufm_current_index/$ufm_file_count] $ufm_scaling_mode");
        assert_eq!(text, "[0/0] full");
        let mut app = app;
        app.navigator.add("图$ufm_width.png", false);
        assert_eq!(
            app.format_overlay_text("${ufm_current_file} $unknown ${ufm_width}"),
            "图$ufm_width.png $unknown 0"
        );
        for (key, value) in app.get_env_vars() {
            assert_eq!(app.format_overlay_text(&format!("${key}")), value);
        }
    }

    #[test]
    fn test_compute_local_viewport_aabb() {
        // Simple case: centered image 200x200 in 1000x1000 window, no rotation
        // cx = 500, cy = 500
        let aabb = compute_local_viewport_aabb(
            (1000.0, 1000.0),
            (500.0, 500.0),
            (200.0, 200.0),
            0.0,
            false,
        );
        // screen 0,0 maps to: u0 = -500, + 100 = -400
        // screen 1000,1000 maps to: u0 = 500, + 100 = 600
        assert_eq!(aabb, (-400.0, -400.0, 600.0, 600.0));

        // When zoomed in 10x: image 2000x2000 in 1000x1000 window, center at 500, 500
        let aabb_zoomed = compute_local_viewport_aabb(
            (1000.0, 1000.0),
            (500.0, 500.0),
            (2000.0, 2000.0),
            0.0,
            false,
        );
        // screen 0,0 maps to: -500 + 1000 = 500
        // screen 1000,1000 maps to: 500 + 1000 = 1500
        assert_eq!(aabb_zoomed, (500.0, 500.0, 1500.0, 1500.0));
    }
}
