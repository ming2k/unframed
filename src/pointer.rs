//! Canvas gestures use logical window coordinates, including on HiDPI outputs.

use optics_app::ui::{mods, MouseButton};
use optics_app::window::{self, sys, Cursor};
use optics_app::Input;

use crate::viewport::{Viewport, ZoomSource};

type Point = (f64, f64);
const PIXELS_PER_NOTCH: f64 = 40.0; // Optics ADR-0036
const ZOOM_STEPS_PER_NOTCH: f64 = 3.0;

#[derive(Clone, Copy)]
enum Action {
    Button(MouseButton, bool),
    Scroll(f64),
    Cancel,
}

#[derive(Clone, Copy)]
struct Drag {
    button: MouseButton,
    start: Point,
    last: Point,
    selecting: bool,
}

#[derive(Default)]
pub(crate) struct Pointer {
    drag: Option<Drag>,
    cursor: Point,
    receives_events: bool,
    // A frame snapshot only retains the last cursor position. Keep the position
    // at each button edge and scroll, coalescing intervening motion.
    actions: Vec<(Point, Action)>,
}

impl Pointer {
    /// # Safety
    /// The active union member must match the event type supplied by Optics.
    pub(crate) unsafe fn observe(&mut self, event: &sys::optics_window_event) {
        use sys::optics_window_button::*;
        use sys::optics_window_event_type::*;
        self.receives_events = true;
        // SAFETY: each payload is accessed only under its corresponding tag.
        let action = match event.type_ {
            OPTICS_WINDOW_EVENT_POINTER_MOVE | OPTICS_WINDOW_EVENT_POINTER_ENTER => {
                let p = unsafe { event.__bindgen_anon_1.pointer };
                self.cursor = (p.x.into(), p.y.into());
                return;
            }
            OPTICS_WINDOW_EVENT_POINTER_BUTTON => {
                let b = unsafe { event.__bindgen_anon_1.button };
                self.cursor = (b.x.into(), b.y.into());
                let button = match b.button {
                    i if i == OPTICS_WINDOW_BUTTON_LEFT as i32 => MouseButton::Left,
                    i if i == OPTICS_WINDOW_BUTTON_RIGHT as i32 => MouseButton::Right,
                    _ => return,
                };
                Action::Button(button, b.pressed)
            }
            OPTICS_WINDOW_EVENT_SCROLL => {
                let s = unsafe { event.__bindgen_anon_1.scroll };
                Action::Scroll(if s.continuous {
                    s.dy as f64 / PIXELS_PER_NOTCH
                } else {
                    s.dy as f64
                })
            }
            OPTICS_WINDOW_EVENT_POINTER_LEAVE => {
                self.cursor = (-1.0, -1.0);
                Action::Cancel
            }
            OPTICS_WINDOW_EVENT_FOCUS if !unsafe { event.__bindgen_anon_1.focus.focused } => {
                Action::Cancel
            }
            _ => return,
        };
        self.actions.push((self.cursor, action));
    }

    pub(crate) fn selection(&self) -> Option<(Point, Point)> {
        self.drag.filter(|d| d.selecting).map(|d| (d.start, d.last))
    }

    pub(crate) fn cancel(&mut self) -> bool {
        self.actions.clear();
        let changed = self.selection().is_some();
        if self.drag.take().is_some() {
            window::set_cursor(Cursor::Default);
        }
        changed
    }

    pub(crate) fn update(&mut self, input: &Input, vp: &mut Viewport, size: (u32, u32)) -> bool {
        let (x, y) = input.cursor();
        let point = (x as f64, y as f64);
        if !x.is_finite() || !y.is_finite() {
            return self.cancel();
        }
        // Also support hosts that deliver just a folded Input (e.g. Ui::frame).
        if !self.receives_events {
            for b in [MouseButton::Left, MouseButton::Right] {
                if input.mouse_pressed(b) {
                    self.actions.push((point, Action::Button(b, true)));
                }
                if input.mouse_released(b) {
                    self.actions.push((point, Action::Button(b, false)));
                }
            }
            let steps = input.scroll().1 as f64 + input.scroll_pixels().1 as f64 / PIXELS_PER_NOTCH;
            if steps != 0.0 {
                self.actions.push((point, Action::Scroll(steps)));
            }
        }

        let (w, h) = size;
        let mut changed = false;
        for (pos, action) in self.actions.drain(..) {
            let inside =
                (0.0..vp.buffer_width).contains(&pos.0) && (0.0..vp.buffer_height).contains(&pos.1);
            match action {
                Action::Cancel => {
                    changed |= self.drag.take().is_some_and(|d| d.selecting);
                }
                Action::Button(button, true) if inside && self.drag.is_none() => {
                    self.drag = Some(Drag {
                        button,
                        start: pos,
                        last: pos,
                        selecting: button == MouseButton::Right || input.mods() & mods::SHIFT != 0,
                    });
                }
                Action::Button(button, false) => {
                    if let Some(mut drag) = self.drag.filter(|d| d.button == button) {
                        self.drag = None;
                        if drag.selecting {
                            vp.zoom_to_rect(drag.start, pos, w, h);
                            changed = true;
                        } else {
                            changed |= drag.motion(pos, vp, size);
                        }
                    }
                }
                Action::Scroll(steps) if inside && steps.is_finite() && steps != 0.0 => {
                    if let Some(drag) = &mut self.drag {
                        if drag.selecting {
                            continue;
                        }
                        changed |= drag.motion(pos, vp, size);
                    }
                    let before = vp.scale;
                    vp.zoom(
                        steps * ZOOM_STEPS_PER_NOTCH,
                        ZoomSource::Mouse,
                        pos.0,
                        pos.1,
                        w,
                        h,
                    );
                    changed |= vp.scale != before;
                }
                _ => {}
            }
        }

        if let Some(drag) = &mut self.drag {
            if input.mouse_down(drag.button) {
                changed |= drag.motion(point, vp, size);
            } else {
                changed |= drag.selecting;
                self.drag = None;
            }
        }
        window::set_cursor(match self.drag {
            Some(drag) if drag.selecting => Cursor::Crosshair,
            Some(_) => Cursor::Grabbing,
            None => Cursor::Default,
        });
        changed
    }
}

impl Drag {
    fn motion(&mut self, point: Point, vp: &mut Viewport, (w, h): (u32, u32)) -> bool {
        if self.last == point {
            return false;
        }
        if self.selecting {
            self.last = (
                point.0.clamp(0.0, vp.buffer_width),
                point.1.clamp(0.0, vp.buffer_height),
            );
        } else {
            vp.move_by(point.0 - self.last.0, point.1 - self.last.1, w, h);
            self.last = point;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_drag_and_wheel_keep_their_own_positions_in_one_frame() {
        let mut pointer = Pointer::default();
        let mut vp = Viewport::new(400.0, 300.0);
        let mut frame = Input::new((400.0, 300.0), 0.016);
        frame
            .set_cursor(350.0, 210.0)
            .set_scroll(0.0, 1.0)
            .set_mouse_pressed(MouseButton::Left, true)
            .set_mouse_released(MouseButton::Left, true);
        pointer.receives_events = true;
        pointer.actions.extend([
            ((50.0, 50.0), Action::Button(MouseButton::Left, true)),
            ((100.0, 60.0), Action::Button(MouseButton::Left, false)),
            ((150.0, 90.0), Action::Scroll(1.0)),
        ]);
        assert!(pointer.update(&frame, &mut vp, (400, 300)));
        assert!((vp.scale - 1.04_f64.powi(3)).abs() < 1e-10);
        assert!(((150.0 - vp.x) / vp.scale - 100.0).abs() < 1e-10);
        assert!(((90.0 - vp.y) / vp.scale - 80.0).abs() < 1e-10);
        assert!(pointer.drag.is_none());
    }

    #[test]
    fn leave_during_selection_never_applies_a_sentinel_as_motion() {
        let mut pointer = Pointer::default();
        let mut vp = Viewport::new(400.0, 300.0);
        let mut frame = Input::new((400.0, 300.0), 0.016);
        frame
            .set_cursor(-100000.0, -100000.0)
            .set_mouse_down(MouseButton::Right, true);
        pointer.actions.extend([
            ((140.0, 110.0), Action::Button(MouseButton::Right, true)),
            ((-1.0, -1.0), Action::Cancel),
            ((-1.0, -1.0), Action::Scroll(2.0)),
        ]);
        pointer.update(&frame, &mut vp, (400, 300));
        assert!(pointer.selection().is_none());
        assert!(!vp.locked);
    }
}
