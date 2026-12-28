//! A month grid to pick a day in. Dates are (year, month 1-12, day).

use crate::cur;
use egui::{Align2, FontId, Key, Rect, Sense, Stroke, pos2, vec2};

const CELL: egui::Vec2 = vec2(36.0, 28.0);
/// The row with the days' names.
const NAMES: f32 = 20.0;
const RADIUS: f32 = 12.0;
const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    }
}

/// 0 = Sunday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // Years counted from March, so that a leap day is a year's last.
    let (y, m) = (i64::from(year) - i64::from(month <= 2), i64::from(month));
    let day_of_year = (153 * ((m + 9) % 12) + 2) / 5 + i64::from(day);
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + day_of_year;
    (days + 2).rem_euclid(7) as u32
}

/// Whether the three make a real date (month 1-12, day within the month).
pub fn valid(year: i32, month: u32, day: u32) -> bool {
    (1..=days_in_month(year, month)).contains(&day)
}

/// "December 28, 2026".
pub fn long(date: (i32, u32, u32)) -> String {
    format!("{} {}, {}", month_name(date.1), date.2, date.0)
}

fn month_name(month: u32) -> &'static str {
    (month as usize).checked_sub(1).and_then(|m| MONTHS.get(m)).copied().unwrap_or_default()
}

/// The same day `by` months later, or that month's last. It stays within the years 1 to 9999.
fn add_months((year, month, day): (i32, u32, u32), by: i64) -> (i32, u32, u32) {
    let months = i64::from(year) * 12 + i64::from(month) - 1 + by;
    let (y, m) = (months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
    if !(1..=9999).contains(&y) {
        return (year, month, day);
    }
    (y as i32, m, day.min(days_in_month(y as i32, m)))
}

/// `by` days later; at most a week, either way.
fn add_days(date: (i32, u32, u32), by: i64) -> (i32, u32, u32) {
    let (year, month, day) = date;
    let day = i64::from(day) + by;
    let length = i64::from(days_in_month(year, month));
    if (1..=length).contains(&day) {
        return (year, month, day as u32);
    }
    let (y, m, _) = add_months((year, month, 1), if day < 1 { -1 } else { 1 });
    if (y, m) == (year, month) {
        return date; // the last month there is
    }
    let day = if day < 1 { day + i64::from(days_in_month(y, m)) } else { day - length };
    (y, m, day as u32)
}

/// A month grid, weeks starting on Sunday, with previous/next month buttons. `date` is (year, month, day).
/// True when a day was double-clicked, or Enter pressed while the grid has the focus. It takes
/// the focus whenever no widget has it; then the arrow keys move by a day or a week, Page Up and
/// Page Down by a month.
pub fn show(ui: &mut egui::Ui, date: &mut (i32, u32, u32), today: (i32, u32, u32)) -> bool {
    if !valid(date.0, date.1, date.2) {
        *date = today;
    }
    let width = 7.0 * CELL.x;
    ui.allocate_ui(vec2(width, 0.0), |ui| ui.vertical(|ui| grid(ui, date, today, width)).inner).inner
}

fn grid(ui: &mut egui::Ui, date: &mut (i32, u32, u32), today: (i32, u32, u32), width: f32) -> bool {
    let t = cur();
    ui.set_width(width);
    let id = ui.scope_id().with("days");
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        let presses = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key)) as i64;
        let days = presses(Key::ArrowRight) - presses(Key::ArrowLeft);
        let weeks = presses(Key::ArrowDown) - presses(Key::ArrowUp);
        let months = presses(Key::PageDown) - presses(Key::PageUp);
        for (count, step) in [(days, 1), (weeks, 7)] {
            for _ in 0..count.abs() {
                *date = add_days(*date, step * count.signum());
            }
        }
        *date = add_months(*date, months);
    }

    ui.horizontal(|ui| {
        ui.set_width(width);
        let mut turn = |ui: &mut egui::Ui, sign, name, by| {
            let button = ui.add(egui::Button::new(egui::RichText::new(sign).size(17.5)).min_size(vec2(28.0, 28.0)));
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            if button.clicked() {
                *date = add_months(*date, by);
            }
        };
        turn(ui, "‹", "Previous month", -1);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| turn(ui, "›", "Next month", 1));
        let title = format!("{} {}", month_name(date.1), date.0);
        let middle = pos2(ui.min_rect().left() + width / 2.0, ui.min_rect().center().y);
        ui.painter().text(middle, Align2::CENTER_CENTER, title, FontId::proportional(15.0), t.text);
    });

    let (area, _) = ui.allocate_exact_size(vec2(width, NAMES + 6.0 * CELL.y), Sense::hover());
    let keys = ui.interact(area, id, Sense::focusable_noninteractive());
    keys.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, long(*date)));
    for (i, name) in ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].iter().enumerate() {
        let at = pos2(area.left() + CELL.x * (i as f32 + 0.5), area.top() + NAMES / 2.0);
        ui.painter().text(at, Align2::CENTER_CENTER, name, FontId::proportional(12.0), t.dim);
    }
    let (year, month, _) = *date;
    let first = weekday(year, month, 1);
    let mut accepted = false;
    for day in 1..=days_in_month(year, month) {
        let place = first + day - 1;
        let corner = area.min + vec2((place % 7) as f32 * CELL.x, NAMES + (place / 7) as f32 * CELL.y);
        let cell = Rect::from_min_size(corner, CELL);
        // Not focusable: the arrow keys go through the days.
        let response = ui.interact(cell, id.with(day), Sense::CLICK);
        if response.clicked() {
            *date = (year, month, day);
        }
        accepted |= response.double_clicked();
        let chosen = *date == (year, month, day);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, chosen, long((year, month, day))));

        let p = ui.painter();
        let mut color = t.text;
        if chosen {
            // Paler while another widget has the keys.
            let fill = if focused { t.accent } else { t.raised };
            p.circle_filled(cell.center(), RADIUS, fill);
            color = if focused { t.bg } else { t.on(fill, t.text) };
        } else if response.hovered() {
            p.circle_filled(cell.center(), RADIUS, t.surface);
            color = t.on(t.surface, t.text);
        }
        if (year, month, day) == today {
            p.circle_stroke(cell.center(), RADIUS, Stroke::new(1.5, t.red));
        }
        p.text(cell.center(), Align2::CENTER_CENTER, day.to_string(), FontId::proportional(14.0), color);
    }

    if ui.memory(|m| m.focused().is_none()) {
        keys.request_focus();
        ui.ctx().request_repaint(); // it gets the keys from its next frame on
    }
    // Else egui moves the focus with the arrow keys.
    let filter = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
    accepted || (focused && ui.input(|i| i.key_pressed(Key::Enter)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_lengths_and_weekdays() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(weekday(2026, 12, 28), 1);     // a Monday
        assert_eq!(weekday(2000, 1, 1), 6);       // a Saturday
        assert!(valid(2024, 2, 29) && !valid(2026, 2, 29) && !valid(2026, 13, 1) && !valid(2026, 1, 0));
        // Nothing to panic on.
        weekday(i32::MIN, u32::MAX, u32::MAX);
        assert_eq!(long((2026, 99, 1)), " 1, 2026");
    }

    #[test]
    fn steps_cross_months_and_stop_at_the_ends() {
        assert_eq!(add_days((2026, 12, 28), 7), (2027, 1, 4));
        assert_eq!(add_days((2024, 3, 2), -7), (2024, 2, 24));
        assert_eq!(add_months((2024, 1, 31), 1), (2024, 2, 29));
        assert_eq!(add_months((2026, 1, 5), -1), (2025, 12, 5));
        assert_eq!(add_days((9999, 12, 31), 1), (9999, 12, 31));
        assert_eq!(add_days((1, 1, 3), -7), (1, 1, 3));
        assert_eq!(add_months((i32::MAX, 1, 1), 1), (i32::MAX, 1, 1));
        // The days' names follow the steps.
        let mut date = (2023, 1, 1);
        for n in 0..1000 {
            assert_eq!(weekday(date.0, date.1, date.2), n % 7, "{date:?}");
            date = add_days(date, 1);
        }
    }

    #[test]
    fn arrows_move_the_day_and_enter_takes_it() {
        let ctx = egui::Context::default();
        let mut date = (2026, 12, 28);
        let mut frame = |key: Option<Key>| {
            let event = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
            let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 300.0));
            let input = egui::RawInput { screen_rect: Some(screen), events: key.map(event).into_iter().collect(), ..Default::default() };
            let mut taken = false;
            let mut output = ctx.run_ui(input, |ui| {
                taken = show(ui, &mut date, (2026, 12, 1));
                let _ = ui.button("Cancel");
            });
            output.textures_delta.clear(); // epaint insists they are handled
            (date, taken, ctx.memory(|m| m.focused()))
        };
        frame(None);
        let (_, _, grid) = frame(None);
        assert!(grid.is_some());
        for (key, want) in [
            (Key::ArrowDown, (2027, 1, 4)),
            (Key::ArrowLeft, (2027, 1, 3)),
            (Key::ArrowUp, (2026, 12, 27)),
            (Key::ArrowRight, (2026, 12, 28)),
            (Key::PageUp, (2026, 11, 28)),
        ] {
            assert_eq!(frame(Some(key)), (want, false, grid));
        }
        assert!(frame(Some(Key::Enter)).1);
    }

    #[test]
    fn a_click_picks_and_a_double_click_takes() {
        let ctx = egui::Context::default();
        let mut date = (2026, 12, 28);
        let mut time = 0.0;
        let mut frame = |pressed: Option<bool>| {
            time += 0.05;
            // The 24th: the fourth week, a Thursday, below the row with the buttons.
            let at = pos2(8.0 + 4.5 * CELL.x, 8.0 + 28.0 + 3.0 + NAMES + 3.5 * CELL.y);
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let events = std::iter::once(egui::Event::PointerMoved(at)).chain(pressed.map(button)).collect();
            let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 300.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() };
            let mut taken = false;
            let mut output = ctx.run_ui(input, |ui| {
                egui::Frame::NONE.inner_margin(8.0).show(ui, |ui| taken = show(ui, &mut date, (2026, 12, 1)));
            });
            output.textures_delta.clear();
            (date, taken)
        };
        frame(None);
        frame(Some(true));
        assert_eq!(frame(Some(false)), ((2026, 12, 24), false));
        frame(Some(true));
        assert_eq!(frame(Some(false)), ((2026, 12, 24), true));
    }
}
