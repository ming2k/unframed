//! Run with cargo test --test svg_gpu -- --ignored on a Vulkan 1.3 host.

use std::cell::RefCell;

use optics_app::ui::key;
use optics_app::{Config as HostConfig, HeadlessApp, HeadlessConfig};
use unframed::app::App;
use unframed::config::{Config, TransparencyGrid};

#[test]
#[ignore = "requires a Vulkan 1.3 device"]
fn svg_subpixel_detail_survives_upload_zoom_pan_and_rotation() {
    // The white line is only 1/8 of an intrinsic pixel. Upsampling the
    // original 8x8 raster could never produce an opaque white line.
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8">
        <rect x="4" width="0.125" height="8" fill="white"/>
    </svg>"#;
    let config = Config {
        width: Some(128),
        height: Some(128),
        transparency_grid: TransparencyGrid::Off,
        ..Default::default()
    };
    let app = RefCell::new(App::new(
        config,
        vec!["-".into()],
        Some(svg.to_vec()),
        vec![],
        vec![],
    ));
    let host = HostConfig::new("ufm SVG rendering").unwrap().size(128, 128);
    let mut window = HeadlessApp::builder(host, HeadlessConfig::gpu())
        .on_start(|host| app.borrow_mut().on_start(&host))
        .on_stop(|host| app.borrow_mut().on_stop(&host))
        .on_record(|mut host| app.borrow_mut().on_record(&mut host))
        .start(|frame, input| app.borrow_mut().on_build(frame, input))
        .unwrap();

    let line = |window: &HeadlessApp, vertical: bool| {
        let pixels = window.read_pixels().unwrap();
        (0..128)
            .filter(|&i| {
                let (x, y) = if vertical { (i, 32) } else { (32, i) };
                pixels[(y * 128 + x) * 4] > 240
            })
            .collect::<Vec<usize>>()
    };
    assert_eq!(line(&window, true), [64, 65]);
    assert!(!app.borrow().gpu_needs_upload);
    window.type_text(":zoom zone 48 48 80 80").unwrap();
    window.press_key(key::RETURN, 0).unwrap();
    assert_eq!(line(&window, true), (64..72).collect::<Vec<_>>());
    window.press_key(key::char('l'), 0).unwrap();
    assert_eq!(line(&window, true), (14..22).collect::<Vec<_>>());
    window.press_key(key::char('r'), 0).unwrap();
    window
        .press_key(key::char('r'), optics_app::ui::mods::CTRL)
        .unwrap();
    assert_eq!(line(&window, false), [64, 65]);
    assert_eq!(
        app.borrow().format_overlay_text("$ufm_width x $ufm_height"),
        "8 x 8"
    );
    window.press_key(key::char('q'), 0).unwrap();
    assert!(window.is_closed());
}
