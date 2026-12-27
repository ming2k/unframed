//! Exercise input folding, frame scheduling, and presentation on the Optics CPU host.

use std::cell::{Cell, RefCell};

use optics_app::ui::{key, Rect};
use optics_app::window::sys::{self, optics_window_event_type::*};
use optics_app::{Config as HostConfig, HeadlessApp, HeadlessConfig};
use unframed::app::App;
use unframed::config::{BackgroundMode, Config, TransparencyGrid};
use unframed::viewport::ScalingMode;

enum Pointer {
    Wheel(f32),
    RightDown(f32, f32),
    Move(f32, f32),
    RightUp(f32, f32),
}

impl Pointer {
    fn write(self, event: &mut sys::optics_window_event) {
        match self {
            Self::Wheel(dy) => {
                event.type_ = OPTICS_WINDOW_EVENT_SCROLL;
                event.__bindgen_anon_1.scroll = sys::optics_window_event_scroll {
                    dx: 0.0,
                    dy,
                    continuous: false,
                };
            }
            Self::Move(x, y) => {
                event.type_ = OPTICS_WINDOW_EVENT_POINTER_MOVE;
                event.__bindgen_anon_1.pointer = sys::optics_window_event_pointer { x, y };
            }
            Self::RightDown(x, y) | Self::RightUp(x, y) => {
                event.type_ = OPTICS_WINDOW_EVENT_POINTER_BUTTON;
                event.__bindgen_anon_1.button = sys::optics_window_event_button {
                    x,
                    y,
                    button: sys::optics_window_button::OPTICS_WINDOW_BUTTON_RIGHT as i32,
                    pressed: matches!(self, Self::RightDown(..)),
                };
            }
        }
    }
}

#[test]
fn wheel_and_box_zoom_through_headless_window() {
    // A transparent image exposes the checkerboard, whose edges track the image bounds.
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="72"/>"#;
    let config = Config {
        width: Some(160),
        height: Some(120),
        scaling_mode: ScalingMode::None,
        background: BackgroundMode::Solid(0xff00_0000),
        transparency_grid: TransparencyGrid::ChecksLight,
        ..Default::default()
    };
    let app = RefCell::new(App::new(
        config,
        vec!["-".into()],
        Some(svg.to_vec()),
        vec![],
        vec![],
    ));
    let pending = Cell::new(None::<Pointer>);
    let host = HostConfig::new("ufm pointer test").unwrap().size(160, 120);
    let mut window = HeadlessApp::builder(host, HeadlessConfig::cpu())
        .on_start(|host| app.borrow_mut().on_start(&host))
        .on_stop(|host| app.borrow_mut().on_stop(&host))
        .on_record(|mut host| app.borrow_mut().on_record(&mut host))
        .on_event(|event| {
            if let Some(pointer) = pending.take() {
                assert_eq!(event.type_, OPTICS_WINDOW_EVENT_TEXT_COMMIT);
                pointer.write(event);
            }
            // SAFETY: Optics supplies a live event, and each rewrite sets the matching payload.
            unsafe { app.borrow_mut().on_event(event) }
        })
        .start(|frame, input| app.borrow_mut().on_build(frame, input))
        .unwrap();

    // HeadlessApp exposes clicks but lacks single pointer edges. Replace one empty
    // commit at a time before the native input fold, then let the host step once.
    let send = |window: &mut HeadlessApp, pointer| {
        pending.set(Some(pointer));
        window.type_text("").unwrap();
        assert!(pending.take().is_none());
    };
    let view = || {
        let vp = &app.borrow().viewport;
        (vp.scale, vp.x, vp.y)
    };
    assert_eq!(window.pixel_size(), (160, 120));
    assert_eq!(view(), (1.0, 32.0, 24.0));
    let initial = window.read_pixels().unwrap();

    window.click_at(56.0, 42.0).unwrap();
    send(&mut window, Pointer::Wheel(1.0));
    let (scale, x, y) = view();
    assert!((scale - 1.04_f64.powi(3)).abs() < 1e-6);
    assert!(((56.0 - x) / scale - 24.0).abs() < 1e-6);
    assert!(((42.0 - y) / scale - 18.0).abs() < 1e-6);
    let enlarged = window.read_pixels().unwrap();
    let edge = (40 * 160 + 31) * 4; // just outside the original left edge
    assert_ne!(initial[edge..edge + 4], enlarged[edge..edge + 4]);
    window.step(1.0 / 60.0).unwrap();
    assert_eq!(view(), (scale, x, y), "idle frame replayed wheel input");
    assert!(!window.last_presented(), "idle frame repainted the image");

    window.press_key(key::char(':'), 0).unwrap();
    window.type_text("zoom actual").unwrap();
    send(&mut window, Pointer::Wheel(-1.0));
    assert_eq!(view(), (scale, x, y), "console leaked wheel input");
    window.press_key(key::RETURN, 0).unwrap();
    assert!(window.read_pixels().unwrap() == initial);
    send(&mut window, Pointer::RightDown(48.0, 36.0));
    send(&mut window, Pointer::Move(88.0, 66.0));
    assert_eq!(view(), (1.0, 32.0, 24.0));
    let preview = window.read_pixels().unwrap();
    let selection = Rect {
        x: 48.0,
        y: 36.0,
        w: 40.0,
        h: 30.0,
    };
    assert!(HeadlessApp::diff_rect(&initial, &preview, 160, 120, selection, 1.0) > 0);
    window.press_key(key::ESCAPE, 0).unwrap();
    assert!(window.read_pixels().unwrap() == initial);
    send(&mut window, Pointer::RightUp(88.0, 66.0));
    assert_eq!(view(), (1.0, 32.0, 24.0));

    // Drag in reverse, with the last movement delivered only on the release edge.
    send(&mut window, Pointer::RightDown(88.0, 66.0));
    send(&mut window, Pointer::Move(60.0, 45.0));
    send(&mut window, Pointer::RightUp(48.0, 36.0));
    assert_eq!(view(), (4.0, -64.0, -48.0));
    assert_ne!(window.read_pixels().unwrap()[..4], initial[..4]);
    window.press_key(key::char('r'), 0).unwrap();
    assert!(window.read_pixels().unwrap() == initial);
    window.press_key(key::char('q'), 0).unwrap();
    assert!(window.is_closed());
}
