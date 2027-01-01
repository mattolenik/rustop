//! Maps sctk pointer events to egui input events.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchPhase, Vec2};
use smithay_client_toolkit::reexports::client::protocol::wl_pointer::AxisSource;
use smithay_client_toolkit::seat::pointer::{
    BTN_BACK, BTN_EXTRA, BTN_FORWARD, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE, PointerEvent, PointerEventKind,
};

/// With `on`, every press and release on one widget is a click. egui alone gives up on one that
/// moves 6 px or lasts 0.8 s, taking it for a drag: a click made while the pointer is still
/// gliding did nothing. A widget that is both clicked and dragged (a text field) needs egui's
/// limits to tell the two apart: turn this off while the pointer is on one. See [`released_on`].
pub fn any_press_is_a_click(ctx: &egui::Context, on: bool) {
    let usual = egui::Options::default().input_options;
    ctx.options_mut(|o| {
        o.input_options.max_click_dist = if on { f32::INFINITY } else { usual.max_click_dist };
        o.input_options.max_click_duration = if on { f64::INFINITY } else { usual.max_click_duration };
    });
}

/// With [`any_press_is_a_click`] egui gives the click to the widget pressed wherever the button
/// is let go: through this only on it, so a press can still be taken back by sliding off, and a
/// list never runs another row than the one under the pointer. For everything that is clicked.
pub fn released_on(mut r: egui::Response) -> egui::Response {
    if !r.contains_pointer() && !r.ctx.rect_contains_pointer(r.layer_id, r.interact_rect) {
        r.flags.remove(egui::response::Flags::CLICKED);
    }
    r
}

pub fn pointer_to_egui(ev: &PointerEvent) -> Vec<Event> {
    map(&ev.kind, ev.position)
}

fn map(kind: &PointerEventKind, (x, y): (f64, f64)) -> Vec<Event> {
    let pos = Pos2::new(x as f32, y as f32);
    match kind {
        PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
            vec![Event::PointerMoved(pos)]
        }
        PointerEventKind::Leave { .. } => vec![Event::PointerGone],
        PointerEventKind::Press { button, .. } | PointerEventKind::Release { button, .. } => {
            let button = match *button {
                BTN_LEFT => PointerButton::Primary,
                BTN_RIGHT => PointerButton::Secondary,
                BTN_MIDDLE => PointerButton::Middle,
                BTN_SIDE | BTN_BACK => PointerButton::Extra1,
                BTN_EXTRA | BTN_FORWARD => PointerButton::Extra2,
                _ => return Vec::new(),
            };
            let pressed = matches!(kind, PointerEventKind::Press { .. });
            vec![Event::PointerButton { pos, button, pressed, modifiers: Modifiers::default() }]
        }
        PointerEventKind::Axis { horizontal: h, vertical: v, source, .. } => {
            // Wayland's positive axis is wheel-down/right; egui's delta moves content, so negate.
            let lines = -Vec2::new(h.value120 as f32, v.value120 as f32) / 120.0;
            let points = -Vec2::new(h.absolute as f32, v.absolute as f32);
            let (unit, delta) = if lines != Vec2::ZERO {
                (MouseWheelUnit::Line, lines)
            } else if points != Vec2::ZERO {
                (MouseWheelUnit::Point, points)
            } else {
                return Vec::new();
            };
            let source = match source {
                Some(AxisSource::Wheel | AxisSource::WheelTilt) => MouseWheelSource::Wheel,
                Some(AxisSource::Finger) => MouseWheelSource::Trackpad,
                _ => MouseWheelSource::Unknown,
            };
            vec![Event::MouseWheel {
                unit,
                delta,
                phase: TouchPhase::Move,
                source,
                modifiers: Modifiers::default(),
            }]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay_client_toolkit::seat::pointer::AxisScroll;

    fn press(button: u32) -> Vec<Event> {
        map(&PointerEventKind::Press { time: 0, button, serial: 0 }, (5.0, 6.0))
    }

    fn axis(horizontal: AxisScroll, vertical: AxisScroll) -> Vec<Event> {
        map(&PointerEventKind::Axis { time: 0, horizontal, vertical, source: None }, (0.0, 0.0))
    }

    fn wheel(ev: &[Event]) -> (MouseWheelUnit, Vec2) {
        match ev {
            [Event::MouseWheel { unit, delta, .. }] => (*unit, *delta),
            other => panic!("{other:?}"),
        }
    }

    /// A button pressed at `from` and let go at `to`, in two passes: was it clicked?
    fn clicked(lifted: bool, from: Pos2, to: Pos2) -> bool {
        let ctx = egui::Context::default();
        any_press_is_a_click(&ctx, lifted);
        let button = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 30.0));
        let btn = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
        let mut clicked = false;
        for events in [vec![], vec![Event::PointerMoved(from), btn(from, true)], vec![Event::PointerMoved(to), btn(to, false)]] {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0))), events, ..Default::default() };
            let mut out = ctx.run_pass(raw, |ctx| {
                clicked = ctx.root_ui(|ui| released_on(ui.interact(button, egui::Id::unique("b"), egui::Sense::click())).clicked());
            });
            out.textures_delta.clear();
        }
        clicked
    }

    #[test]
    fn a_press_let_go_on_its_widget_is_a_click_however_far_it_moved() {
        let (a, b, off) = (Pos2::new(10.0, 10.0), Pos2::new(90.0, 20.0), Pos2::new(150.0, 150.0));
        assert!(clicked(true, a, a));
        assert!(clicked(true, a, b));
        assert!(!clicked(true, a, off), "let go off it");
        // egui's own limits, which a text field keeps.
        assert!(clicked(false, a, a) && !clicked(false, a, b));
    }

    #[test]
    fn motion_maps_to_pointer_moved() {
        let ev = map(&PointerEventKind::Motion { time: 0 }, (1.5, 2.0));
        assert_eq!(ev, vec![Event::PointerMoved(Pos2::new(1.5, 2.0))]);
    }

    #[test]
    fn button_272_is_primary() {
        let ev = press(272);
        assert_eq!(
            ev,
            vec![Event::PointerButton {
                pos: Pos2::new(5.0, 6.0),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::default(),
            }]
        );
    }

    #[test]
    fn button_273_is_secondary() {
        assert!(matches!(
            press(273)[..],
            [Event::PointerButton { button: PointerButton::Secondary, pressed: true, .. }]
        ));
    }

    #[test]
    fn leave_is_pointer_gone() {
        assert_eq!(map(&PointerEventKind::Leave { serial: 0 }, (0.0, 0.0)), vec![Event::PointerGone]);
    }

    #[test]
    fn axis_value120_to_mouse_wheel_lines() {
        let v = AxisScroll { value120: 120, absolute: 15.0, ..Default::default() };
        assert_eq!(wheel(&axis(AxisScroll::default(), v)), (MouseWheelUnit::Line, Vec2::new(0.0, -1.0)));
    }

    #[test]
    fn continuous_axis_to_points() {
        let v = AxisScroll { absolute: 7.5, ..Default::default() };
        assert_eq!(wheel(&axis(AxisScroll::default(), v)), (MouseWheelUnit::Point, Vec2::new(0.0, -7.5)));
    }
}
