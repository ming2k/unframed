use image::codecs::gif::GifEncoder;
use image::{Delay, Frame, RgbaImage};
use optics_app::gfx::{Canvas, CanvasPassOptions, Encoder};
use std::fs::{self, File};
use unframed::app::App;
use unframed::config::{pack_color, BackgroundMode, Config, TransparencyGrid};
use unframed::image_loader::load_image_from_bytes;
use unframed::navigator::Navigator;
use unframed::ppm::parse_pnm;
use unframed::svg::render_svg;
use unframed::viewport::{ScalingMode, UpscalingMethod};

#[test]
fn test_ppm_all_variants() {
    // 1. P1: ASCII PBM
    let p1 = b"P1\n# PBM ASCII\n3 2\n1 0 1\n0 1 0";
    let img1 = parse_pnm(p1).expect("P1");
    assert_eq!(img1.width, 3);
    assert_eq!(img1.height, 2);
    assert_eq!(&img1.rgba[0..4], &[0, 0, 0, 255]); // 1 = black
    assert_eq!(&img1.rgba[4..8], &[255, 255, 255, 255]); // 0 = white

    // 2. P2: ASCII PGM
    let p2 = b"P2\n2 1\n100\n50 100";
    let img2 = parse_pnm(p2).expect("P2");
    assert_eq!(img2.width, 2);
    assert_eq!(img2.height, 1);
    assert_eq!(&img2.rgba[0..4], &[127, 127, 127, 255]);
    assert_eq!(&img2.rgba[4..8], &[255, 255, 255, 255]);

    // 3. P3: ASCII PPM
    let p3 = b"P3\n1 2\n255\n255 0 0\n0 255 0";
    let img3 = parse_pnm(p3).expect("P3");
    assert_eq!(img3.width, 1);
    assert_eq!(img3.height, 2);
    assert_eq!(&img3.rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(&img3.rgba[4..8], &[0, 255, 0, 255]);

    // 4. P4: Binary PBM
    let p4 = b"P4\n4 1\n\xF0"; // first 4 bits are 1111 -> all black
    let img4 = parse_pnm(p4).expect("P4");
    assert_eq!(img4.width, 4);
    assert_eq!(img4.height, 1);
    for x in 0..4 {
        assert_eq!(&img4.rgba[x * 4..(x + 1) * 4], &[0, 0, 0, 255]);
    }

    // 5. P5: Binary PGM
    let p5 = b"P5\n2 1\n255\n\x80\xFF";
    let img5 = parse_pnm(p5).expect("P5");
    assert_eq!(img5.width, 2);
    assert_eq!(img5.height, 1);
    assert_eq!(&img5.rgba[0..4], &[128, 128, 128, 255]);
    assert_eq!(&img5.rgba[4..8], &[255, 255, 255, 255]);

    // 6. P6: Binary PPM
    let p6 = b"P6\n2 1\n255\n\xFF\x00\x00\x00\x00\xFF";
    let img6 = parse_pnm(p6).expect("P6");
    assert_eq!(img6.width, 2);
    assert_eq!(img6.height, 1);
    assert_eq!(&img6.rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(&img6.rgba[4..8], &[0, 0, 255, 255]);

    // 7. P7: Binary PAM
    let p7 = b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n\xFF\x00\x00\x80\x00\xFF\x00\xFF";
    let img7 = parse_pnm(p7).expect("P7 PAM");
    assert_eq!(img7.width, 2);
    assert_eq!(img7.height, 1);
    assert_eq!(&img7.rgba[0..4], &[255, 0, 0, 128]);
    assert_eq!(&img7.rgba[4..8], &[0, 255, 0, 255]);
}

#[test]
fn test_svg_rendering_and_dimensions() {
    let svg = br##"
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="200" height="200">
        <rect width="100" height="100" fill="#0000ff"/>
    </svg>
    "##;

    let img = render_svg(svg, None).expect("SVG render");
    assert_eq!(img.width, 200);
    assert_eq!(img.height, 200);
    assert_eq!(&img.rgba[0..4], &[0, 0, 255, 255]);

    let scaled = render_svg(svg, Some((400, 400))).expect("SVG custom scaled");
    assert_eq!(scaled.width, 400);
    assert_eq!(scaled.height, 400);
}

#[test]
fn test_gif_animation_loading_and_tick() {
    // Generate valid 2-frame animated GIF
    let mut gif_bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut gif_bytes);
        let frame1_buf = RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        let frame2_buf = RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 255]));
        let f1 = Frame::from_parts(frame1_buf, 0, 0, Delay::from_numer_denom_ms(50, 1));
        let f2 = Frame::from_parts(frame2_buf, 0, 0, Delay::from_numer_denom_ms(50, 1));
        encoder.encode_frame(f1).expect("encode frame 1");
        encoder.encode_frame(f2).expect("encode frame 2");
    }

    let mut img = load_image_from_bytes(&gif_bytes, Some("anim.gif")).expect("decode gif");
    assert!(img.is_animated());
    assert_eq!(img.frames.len(), 2);
    assert_eq!(img.current_frame, 0);

    // Frame delay is 50ms
    // Ticking 30ms: frame does not advance yet
    let changed = img.tick_animation(30.0);
    assert!(!changed);
    assert_eq!(img.current_frame, 0);

    // Ticking another 30ms: frame advances to 1
    let changed = img.tick_animation(30.0);
    assert!(changed);
    assert_eq!(img.current_frame, 1);

    // Long stalls skip complete cycles, even with unequal frame delays.
    img.frames[1].duration_ms = 80;
    assert!(!img.tick_animation(130_000_000.0));
    assert_eq!(img.frame_timer_ms, 10.0);
    assert!(img.tick_animation(210.0));
    assert_eq!(img.current_frame, 0);
    assert_eq!(img.frame_timer_ms, 10.0);
    assert!(img.tick_animation(40.0));

    // Manual next frame
    img.next_frame();
    assert_eq!(img.current_frame, 0);
}

#[test]
fn test_navigator_recursive_and_image_detection() {
    let temp_dir = std::env::temp_dir().join("unframed_test_nav");
    let sub_dir = temp_dir.join("subdir");
    let _ = fs::remove_dir_all(&temp_dir);
    fs::create_dir_all(&sub_dir).expect("create temp dirs");

    File::create(temp_dir.join("img1.png")).unwrap();
    File::create(temp_dir.join("not_an_img.txt")).unwrap();
    File::create(sub_dir.join("img2.svg")).unwrap();
    File::create(sub_dir.join("img3.ppm")).unwrap();

    let mut nav = Navigator::new();
    nav.add(temp_dir.to_str().unwrap(), true);

    assert_eq!(nav.len(), 3);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_app_full_command_suite() {
    let temp_dir = std::env::temp_dir().join("unframed_test_cmd_suite");
    let _ = fs::remove_dir_all(&temp_dir);
    fs::create_dir_all(&temp_dir).unwrap();

    let f1 = temp_dir.join("test1.ppm");
    let f2 = temp_dir.join("test2.ppm");
    fs::write(&f1, b"P6\n1 1\n255\n\xFF\x00\x00").unwrap();
    fs::write(&f2, b"P6\n1 1\n255\n\x00\xFF\x00").unwrap();

    let config = Config::default();
    let mut app = App::new(config, vec![], None, vec![], vec![]);

    app.execute_command(&format!("open {} {}", f1.display(), f2.display()));
    assert_eq!(app.navigator.len(), 2);
    assert!(app.current_image.is_some());

    app.execute_command("goto 2");
    assert_eq!(app.navigator.index(), 1);

    app.execute_command("prev");
    assert_eq!(app.navigator.index(), 0);

    app.execute_command("next");
    assert_eq!(app.navigator.index(), 1);

    app.execute_command("zoom actual");
    assert_eq!(app.viewport.scale, 1.0);

    app.execute_command("zoom 2");
    assert!(app.viewport.scale > 1.0);

    let old_x = app.viewport.x;
    let old_y = app.viewport.y;
    app.execute_command("pan 100 -50");
    assert!((app.viewport.x - (old_x + 100.0)).abs() < 1e-4);
    assert!((app.viewport.y - (old_y - 50.0)).abs() < 1e-4);

    app.execute_command("center");
    app.execute_command("reset");
    assert_eq!(app.viewport.rotation, 0.0);
    assert!(!app.viewport.mirrored);

    app.execute_command("rotate to 180");
    assert_eq!(app.viewport.rotation, 180.0);

    app.execute_command("flip vertical");
    assert!(app.viewport.mirrored);

    app.execute_command("scaling shrink");
    assert_eq!(app.viewport.scaling_mode, ScalingMode::Shrink);

    app.execute_command("upscaling linear");
    assert_eq!(app.viewport.upscaling_method, UpscalingMethod::Linear);

    app.execute_command("slideshow 10");
    assert_eq!(app.config.slideshow_duration, 10.0);

    app.execute_command("background 123456");
    assert!(matches!(app.config.background, BackgroundMode::Solid(_)));

    app.execute_command("background checks");
    assert_eq!(app.config.background, BackgroundMode::Checks);

    app.execute_command("transparency next");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::ChecksDark);
    app.execute_command("trans white");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::SolidWhite);
    app.execute_command("trans off");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::Off);
    app.execute_command("trans checks-light");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::ChecksLight);

    app.execute_command("alias mynext next");
    app.execute_command("mynext");
    assert_eq!(app.navigator.index(), 0);

    app.execute_command("close");
    assert_eq!(app.navigator.len(), 1);

    app.execute_command("close all");
    assert_eq!(app.navigator.len(), 0);

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_transparent_gif_and_backing_pipeline() {
    // 1. Generate an animated GIF with transparent pixels (Rgba [0,0,0,0])
    let mut gif_bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut gif_bytes);
        // Frame 1: Top-left transparent, bottom-right opaque red
        let mut f1_img = RgbaImage::new(2, 2);
        f1_img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        f1_img.put_pixel(1, 1, image::Rgba([255, 0, 0, 255]));
        // Frame 2: Top-left transparent, bottom-right opaque blue
        let mut f2_img = RgbaImage::new(2, 2);
        f2_img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        f2_img.put_pixel(1, 1, image::Rgba([0, 0, 255, 255]));

        encoder
            .encode_frame(Frame::from_parts(
                f1_img,
                0,
                0,
                Delay::from_numer_denom_ms(40, 1),
            ))
            .unwrap();
        encoder
            .encode_frame(Frame::from_parts(
                f2_img,
                0,
                0,
                Delay::from_numer_denom_ms(40, 1),
            ))
            .unwrap();
    }

    let loaded =
        load_image_from_bytes(&gif_bytes, Some("test_trans.gif")).expect("decode transparent gif");
    assert_eq!(loaded.frames.len(), 2);
    // Transparent pixel premultiplied check: alpha == 0 => rgba is 0
    assert_eq!(&loaded.frames[0].rgba[0..4], &[0, 0, 0, 0]);

    // 2. Setup App with default config (TransparencyGrid::ChecksLight)
    let config = Config::default();
    assert_eq!(config.transparency_grid, TransparencyGrid::ChecksLight);

    let mut app = App::new(config, vec![], None, vec![], vec![]);
    app.current_image = Some(loaded);

    // Verify overlay variable expansion includes $ufm_transparency
    let overlay = app.format_overlay_text("backing: $ufm_transparency");
    assert_eq!(overlay, "backing: checks-light");

    // Key sequence 'b' dispatches "transparency next"
    if let unframed::binds::BindAction::Execute(cmds) = app.binds.handle_key("b") {
        for cmd in cmds {
            app.execute_command(&cmd);
        }
    }
    assert_eq!(app.config.transparency_grid, TransparencyGrid::ChecksDark);
    assert_eq!(app.format_overlay_text("$ufm_transparency"), "checks-dark");

    // Cycle through all modes
    app.execute_command("trans next");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::SolidWhite);

    app.execute_command("trans next");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::SolidBlack);

    app.execute_command("trans next");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::Off);

    app.execute_command("trans next");
    assert_eq!(app.config.transparency_grid, TransparencyGrid::ChecksLight);
}

#[test]
fn test_headless_cpu_display_list_scene_and_hidpi() {
    // 1. Setup a 128x128 logical viewport with a 64x64 centered image (1:1 actual scale)
    let config = Config {
        width: Some(128),
        height: Some(128),
        background: BackgroundMode::Solid(pack_color(0x10, 0x20, 0x30, 0xFF)),
        transparency_grid: TransparencyGrid::ChecksLight,
        scaling_mode: ScalingMode::None,
        ..Default::default()
    };

    let mut app = App::new(config, vec![], None, vec![], vec![]);
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"></svg>"##;
    let img = load_image_from_bytes(svg, Some("blank.svg")).expect("load blank svg");
    app.viewport.reset(img.width, img.height);
    app.current_image = Some(img);

    // 2. Render at 1x scale onto a headless Optics CPU canvas via Encoder -> DisplayList
    let mut enc = Encoder::new().expect("create encoder");
    app.record_scene(&mut enc, 1.0, None, None);
    let dl = enc.finish().expect("finish display list");
    assert!(dl.command_count() > 0);

    let mut canvas = Canvas::new_cpu(128, 128, 1.0).expect("create cpu canvas");
    {
        let session = canvas
            .begin_session((), CanvasPassOptions::default())
            .expect("begin cpu session");
        session
            .submit_display_list(&dl)
            .expect("submit display list");
        session.end().expect("end cpu session");
    }

    let (w, h, stride, pixels) = canvas.read_pixels().expect("read cpu pixels");
    assert_eq!((w, h), (128, 128));
    let px = |x: u32, y: u32| -> [u8; 4] {
        let off = (y * stride + x * 4) as usize;
        [
            pixels[off],
            pixels[off + 1],
            pixels[off + 2],
            pixels[off + 3],
        ]
    };

    // Corner (4, 4) is outside the centered 64x64 image (which spans 32..96):
    // must be solid window background (0x10, 0x20, 0x30, 0xFF)
    assert_eq!(px(4, 4), [0x10, 0x20, 0x30, 0xFF]);

    // Inside image bounds: tile (0, 0) at logical (36, 36) is light white (#FFFFFF),
    // adjacent tile (1, 0) at logical (52, 36) is light gray (#CCCCCC).
    assert_eq!(px(36, 36), [0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(px(52, 36), [0xCC, 0xCC, 0xCC, 0xFF]);

    // 3. Render at 2x HiDPI scale onto a 256x256 physical CPU canvas (128x128 logical)
    let mut enc2 = Encoder::new().expect("create hidpi encoder");
    app.record_scene(&mut enc2, 2.0, None, None);
    let dl2 = enc2.finish().expect("finish hidpi display list");

    let mut canvas2 = Canvas::new_cpu(256, 256, 1.0).expect("create 2x cpu canvas");
    {
        let session = canvas2
            .begin_session((), CanvasPassOptions::default())
            .expect("begin 2x session");
        session
            .submit_display_list(&dl2)
            .expect("submit 2x display list");
        session.end().expect("end 2x session");
    }

    let (w2, h2, stride2, pixels2) = canvas2.read_pixels().expect("read 2x pixels");
    assert_eq!((w2, h2), (256, 256));
    let px2 = |x: u32, y: u32| -> [u8; 4] {
        let off = (y * stride2 + x * 4) as usize;
        [
            pixels2[off],
            pixels2[off + 1],
            pixels2[off + 2],
            pixels2[off + 3],
        ]
    };

    // Physical (8, 8) corresponds to logical (4, 4) -> solid background
    assert_eq!(px2(8, 8), [0x10, 0x20, 0x30, 0xFF]);
    // Physical (72, 72) corresponds to logical (36, 36) -> checkerboard tile (0, 0)
    assert_eq!(px2(72, 72), [0xFF, 0xFF, 0xFF, 0xFF]);
    // Physical (104, 72) corresponds to logical (52, 36) -> checkerboard tile (1, 0)
    assert_eq!(px2(104, 72), [0xCC, 0xCC, 0xCC, 0xFF]);
}

#[test]
fn test_bundled_sample_images_load_cleanly() {
    let mut nav = Navigator::new();
    nav.add("samples", false);
    assert_eq!(
        nav.len(),
        9,
        "Expected 9 bundled sample images in samples/ (README.md must be ignored)"
    );

    let mut found_animated = false;
    for path in nav.all_paths() {
        let bytes = fs::read(path).unwrap_or_else(|e| panic!("failed to read {path}: {e}"));
        let decoded = load_image_from_bytes(&bytes, Some(path))
            .unwrap_or_else(|e| panic!("failed to decode sample {path}: {e}"));
        assert!(
            decoded.width > 0 && decoded.height > 0,
            "{path} has zero dimensions"
        );
        assert!(
            !decoded.frames.is_empty(),
            "{path} decoded with zero frames"
        );
        for frame in &decoded.frames {
            assert_eq!(
                frame.rgba.len(),
                (decoded.width * decoded.height * 4) as usize,
                "{path} frame buffer size mismatch"
            );
        }
        if path.ends_with("05_animation_spinner.gif") {
            assert_eq!(
                decoded.frames.len(),
                12,
                "animated GIF should have 12 frames"
            );
            found_animated = true;
        }
    }
    assert!(
        found_animated,
        "expected 05_animation_spinner.gif in samples/"
    );
}

// Send ordered edges through the same callback as the Wayland host.
fn scroll(app: &mut App, x: f32, y: f32, dy: f32, continuous: bool) {
    use optics_app::window::sys::{self, optics_window_event_type::*};
    let mut event = sys::optics_window_event {
        type_: OPTICS_WINDOW_EVENT_POINTER_MOVE,
        ..Default::default()
    };
    event.__bindgen_anon_1.pointer = sys::optics_window_event_pointer { x, y };
    // SAFETY: both event tags match the payloads written here.
    unsafe { app.on_event(&event) };
    event.type_ = OPTICS_WINDOW_EVENT_SCROLL;
    event.__bindgen_anon_1.scroll = sys::optics_window_event_scroll {
        dx: 0.0,
        dy,
        continuous,
    };
    unsafe { app.on_event(&event) };
}

fn left_button(app: &mut App, x: f32, y: f32, pressed: bool) {
    use optics_app::window::sys::{self, optics_window_event_type::*};
    let mut event = sys::optics_window_event {
        type_: OPTICS_WINDOW_EVENT_POINTER_BUTTON,
        ..Default::default()
    };
    event.__bindgen_anon_1.button = sys::optics_window_event_button {
        x,
        y,
        pressed,
        button: sys::optics_window_button::OPTICS_WINDOW_BUTTON_LEFT as i32,
    };
    // SAFETY: the pointer button tag matches the initialized button payload.
    unsafe { app.on_event(&event) };
}

#[test]
fn test_headless_ui_on_build_console_touchpad_and_overlay() {
    use optics_app::ui::{key, mods, Input, Ui};

    let config = Config {
        width: Some(800),
        height: Some(600),
        overlay_enabled: true,
        overlay_text_color: pack_color(0xFF, 0xCC, 0x00, 0xFF),
        scaling_mode: ScalingMode::None,
        ..Default::default()
    };

    let mut app = App::new(config, vec![], None, vec![], vec![]);
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"></svg>"##;
    let img = load_image_from_bytes(svg, Some("box.svg")).expect("load svg");
    app.viewport.reset(img.width, img.height);
    app.current_image = Some(img);

    let mut ui = Ui::headless().expect("create headless ui");

    // 1. Continuous touchpad scroll zooms in proportionally
    let scale_before = app.viewport.scale;
    let mut scroll_in = Input::new((800.0, 600.0), 1.0 / 60.0);
    scroll_in.set_cursor(400.0, 300.0);
    scroll(&mut app, 400.0, 300.0, 40.0, true);
    ui.frame(&scroll_in, |frame| app.on_build(frame, &scroll_in));
    assert!(
        app.viewport.scale > scale_before,
        "expected touchpad scroll_pixels to zoom in"
    );

    // 2. Pressing ':' activates console without inserting ':' into the buffer
    let mut colon_in = Input::new((800.0, 600.0), 1.0 / 60.0);
    colon_in.set_mods(mods::SHIFT);
    colon_in.push_key(key::char(';'), true, false);
    colon_in.set_text(":");
    ui.frame(&colon_in, |frame| app.on_build(frame, &colon_in));
    assert!(app.console.active);
    assert!(
        app.console.buffer.is_empty(),
        "opening ':' must not leak into console buffer, got {:?}",
        app.console.buffer
    );

    // 3. Subsequent committed text routes cleanly into the console buffer
    let mut text_in = Input::new((800.0, 600.0), 1.0 / 60.0);
    text_in.set_text("next");
    ui.frame(&text_in, |frame| app.on_build(frame, &text_in));
    assert_eq!(app.console.buffer, "next");
    assert_eq!(app.console.cursor_byte_offset(), 4);

    app.console.deactivate();
    colon_in.set_text(":open 图片.png");
    ui.frame(&colon_in, |frame| app.on_build(frame, &colon_in));
    assert_eq!(app.console.buffer, "open 图片.png");
    assert_eq!(app.console.cursor_byte_offset(), app.console.buffer.len());
}

#[test]
fn test_headless_app_full_lifecycle_scene_and_quit() {
    use optics_app::ui::key;
    use optics_app::{Config as AppConfig, HeadlessApp, HeadlessConfig};
    use std::cell::RefCell;
    use std::rc::Rc;

    let config = Config {
        width: Some(128),
        height: Some(128),
        background: BackgroundMode::Solid(pack_color(0x10, 0x20, 0x30, 0xFF)),
        transparency_grid: TransparencyGrid::ChecksLight,
        scaling_mode: ScalingMode::None,
        ..Default::default()
    };

    let app = Rc::new(RefCell::new(App::new(config, vec![], None, vec![], vec![])));
    {
        let mut a = app.borrow_mut();
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"></svg>"##;
        let img = load_image_from_bytes(svg, Some("blank.svg")).expect("load blank svg");
        a.viewport.reset(img.width, img.height);
        a.current_image = Some(img);
    }

    let app_start = Rc::clone(&app);
    let app_stop = Rc::clone(&app);
    let app_record = Rc::clone(&app);
    let app_build = Rc::clone(&app);

    let app_cfg = AppConfig::new("ufm headless test")
        .expect("valid title")
        .size(128, 128);

    let mut headless = HeadlessApp::builder(app_cfg, HeadlessConfig::cpu())
        .on_start(move |host| app_start.borrow_mut().on_start(&host))
        .on_stop(move |host| app_stop.borrow_mut().on_stop(&host))
        .on_record(move |mut host| app_record.borrow_mut().on_record(&mut host))
        .start(move |frame, input| app_build.borrow_mut().on_build(frame, input))
        .expect("start headless app");

    assert_eq!(headless.pixel_size(), (128, 128));
    let pixels = headless.read_pixels().expect("read headless pixels");
    let px = |x: u32, y: u32| -> [u8; 4] {
        let off = ((y * 128 + x) * 4) as usize;
        [
            pixels[off],
            pixels[off + 1],
            pixels[off + 2],
            pixels[off + 3],
        ]
    };
    assert_eq!(px(4, 4), [0x10, 0x20, 0x30, 0xFF]);
    assert_eq!(px(36, 36), [0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(px(52, 36), [0xCC, 0xCC, 0xCC, 0xFF]);

    // Pressing 'b' cycles transparency backing mode to ChecksDark
    headless
        .press_key(key::char('b'), 0)
        .expect("press 'b' to cycle transparency");
    assert_eq!(
        app.borrow().config.transparency_grid,
        TransparencyGrid::ChecksDark
    );

    // The console is anchored to the bottom and clears on empty submission.
    headless.press_key(key::char(':'), 0).unwrap();
    assert!(app.borrow().console.active);
    let console_pixels = headless.read_pixels().unwrap();
    let offset = (105 * 128 + 90) * 4;
    assert_ne!(&console_pixels[offset..offset + 4], &px(90, 105));
    headless.press_key(key::RETURN, 0).unwrap();
    assert!(!app.borrow().console.active);
    assert_eq!(
        &headless.read_pixels().unwrap()[offset..offset + 4],
        &px(90, 105)
    );

    // Pressing 'q' executes quit -> Application::quit() closes the headless session
    assert!(!headless.is_closed());
    headless
        .press_key(key::char('q'), 0)
        .expect("press 'q' to quit");
    assert!(headless.is_closed());
}

fn interaction_fixture() -> (App, optics_app::Ui) {
    let mut config = Config::default();
    config.parse_ini(include_str!("../files/config"));

    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300"/>"#;
    let app = App::new(config, vec!["-".into()], Some(svg.to_vec()), vec![], vec![]);
    (app, optics_app::Ui::headless().unwrap())
}

#[test]
fn shipped_zoom_shortcuts_and_scroll_keep_their_anchors() {
    use optics_app::ui::{key, mods, Input, MouseButton};

    let (mut app, mut ui) = interaction_fixture();
    let frame = || Input::new((400.0, 300.0), 1.0 / 60.0);
    let mut build = |app: &mut App, input: &Input| {
        ui.frame(input, |f| app.on_build(f, input));
    };
    app.gpu_needs_upload = false;
    app.needs_redraw = false;
    scroll(&mut app, 75.0, 62.0, 10.0, true);
    build(
        &mut app,
        frame().set_cursor(75.0, 62.0).set_scroll_pixels(5.0, 10.0),
    );
    let vp = &app.viewport;
    assert!((vp.scale - 1.04_f64.powf(0.75)).abs() < 1e-10);
    assert!(((75.0 - vp.x) / vp.scale - 75.0).abs() < 1e-10);
    assert!(((62.0 - vp.y) / vp.scale - 62.0).abs() < 1e-10);
    build(&mut app, &frame());
    assert!(
        app.needs_redraw,
        "a skipped record must not lose the dirty flag"
    );
    assert!(
        !app.gpu_needs_upload,
        "input alone should not upload a texture"
    );
    scroll(&mut app, 75.0, 62.0, -0.25, false);
    build(
        &mut app,
        frame().set_cursor(75.0, 62.0).set_scroll(0.0, -0.25),
    );
    assert!((app.viewport.scale - 1.0).abs() < 1e-10);

    let left = MouseButton::Left;
    left_button(&mut app, 30.0, 25.0, true);
    build(
        &mut app,
        frame()
            .set_cursor(30.0, 25.0)
            .set_mouse_pressed(left, true)
            .set_mouse_down(left, true),
    );
    left_button(&mut app, 52.0, 60.0, false);
    build(
        &mut app,
        frame()
            .set_cursor(52.0, 60.0)
            .set_mouse_released(left, true),
    );
    assert!((app.viewport.x - 22.0).abs() < 1e-10);
    assert!((app.viewport.y - 35.0).abs() < 1e-10);
    for (symbol, mask) in [('=', 0), ('=', mods::SHIFT), ('+', 0)] {
        build(
            &mut app,
            frame()
                .set_mods(mask)
                .push_key(key::char(symbol), true, false),
        );
        let vp = &app.viewport;
        assert!((vp.scale - 1.04).abs() < 1e-10);
        assert!(((200.0 - vp.x) / vp.scale - 178.0).abs() < 1e-10);
        assert!(((150.0 - vp.y) / vp.scale - 115.0).abs() < 1e-10);
        build(&mut app, frame().push_key(key::char('-'), true, false));
        assert!((app.viewport.scale - 1.0).abs() < 1e-10);
    }
}

#[test]
fn box_zoom_captures_modifier_and_cancels_on_resize_or_lost_button() {
    use optics_app::ui::{mods, Input, MouseButton};

    let (mut app, mut ui) = interaction_fixture();
    let frame = || Input::new((400.0, 300.0), 1.0 / 60.0);
    let mut build = |app: &mut App, input: &Input| {
        ui.frame(input, |f| app.on_build(f, input));
    };
    let left = MouseButton::Left;
    let mut press = frame();
    press
        .set_mods(mods::SHIFT)
        .set_cursor(100.0, 75.0)
        .set_mouse_pressed(left, true)
        .set_mouse_down(left, true);
    let mut release = frame();
    release
        .set_cursor(200.0, 150.0)
        .set_mouse_released(left, true);
    left_button(&mut app, 100.0, 75.0, true);
    build(&mut app, &press);
    scroll(&mut app, 160.0, 120.0, 1.0, false);
    build(
        &mut app,
        frame()
            .set_cursor(160.0, 120.0)
            .set_mouse_down(left, true)
            .set_scroll(0.0, 1.0),
    );
    left_button(&mut app, 200.0, 150.0, false);
    build(&mut app, &release);
    assert_eq!(
        (app.viewport.scale, app.viewport.x, app.viewport.y),
        (4.0, -400.0, -300.0)
    );
    app.execute_command("reset; zoom zone 100 75 200 150");
    assert_eq!(
        (app.viewport.scale, app.viewport.x, app.viewport.y),
        (4.0, -400.0, -300.0)
    );
    app.execute_command("reset");
    for interrupt in [frame(), Input::new((800.0, 600.0), 1.0 / 60.0)] {
        left_button(&mut app, 100.0, 75.0, true);
        build(&mut app, &press);
        build(&mut app, &interrupt);
        left_button(&mut app, 200.0, 150.0, false);
        build(&mut app, &release);
        assert_eq!(app.viewport.scale, 1.0);
        assert!(!app.viewport.locked);
    }
}

#[test]
fn rotated_svg_uses_physical_resolution_without_changing_intrinsic_metrics() {
    use optics_app::{Config as HostConfig, HeadlessApp, HeadlessConfig};
    use std::cell::RefCell;

    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 8"/>"#;
    let app = RefCell::new(App::new(
        Config::default(),
        vec!["-".into()],
        Some(svg.to_vec()),
        vec!["rotate by 90".into()],
        vec![],
    ));
    let host = HostConfig::new("ufm scale test").unwrap().size(64, 128);
    let mut window = HeadlessApp::builder(host, HeadlessConfig::cpu())
        .on_start(|host| app.borrow_mut().on_start(&host))
        .on_stop(|host| app.borrow_mut().on_stop(&host))
        .on_record(|mut host| app.borrow_mut().on_record(&mut host))
        .start(|frame, input| app.borrow_mut().on_build(frame, input))
        .unwrap();
    for scale in [1.0, 2.0, 1.0] {
        window.set_scale(scale).unwrap();
        window.step(1.0 / 60.0).unwrap();
        let app = app.borrow();
        assert_eq!(app.viewport.scale, 8.0);
        assert_eq!(
            app.format_overlay_text("$ufm_width×$ufm_height $ufm_scale%"),
            "16×8 800%"
        );
        let (w, h, _) = app.current_image.as_ref().unwrap().raster();
        assert_eq!((w, h), (128 * scale as u32, 64 * scale as u32));
        assert!(!app.needs_redraw);
    }
    window.request_close().unwrap();
}

#[test]
fn initial_selection_sizes_the_window_once() {
    let path = std::env::temp_dir().join(format!("ufm-size-{}.svg", std::process::id()));
    fs::write(
        &path,
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="240"/>"#,
    )
    .unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"/>"#;
    let config = Config {
        start_target: Some("2".into()),
        ..Default::default()
    };
    let mut app = App::new(
        config,
        vec!["-".into(), path.display().to_string()],
        Some(svg.to_vec()),
        vec![],
        vec![],
    );
    fs::remove_file(path).unwrap();
    assert_eq!(
        (
            app.viewport.buffer_width,
            app.viewport.buffer_height,
            app.viewport.scale
        ),
        (320., 240., 1.)
    );
    app.prev_image(1);
    assert_eq!(app.current_image.as_ref().unwrap().width, 800);
    assert_eq!(
        (
            app.viewport.buffer_width,
            app.viewport.buffer_height,
            app.viewport.scale
        ),
        (320., 240., 0.4)
    );
    let mut ui = optics_app::Ui::headless().unwrap();
    let input = optics_app::Input::new((640., 480.), 0.016);
    ui.frame(&input, |frame| app.on_build(frame, &input));
    assert_eq!(
        (
            app.viewport.buffer_width,
            app.viewport.buffer_height,
            app.viewport.scale
        ),
        (640., 480., 0.8)
    );
}
