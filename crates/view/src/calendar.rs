//! The calendar of a page's date field: the field is the page's, the calendar is the view's.
//! One day of the month shown is always the one the arrows move and Enter chooses.

use chrono::{Datelike as _, Days, Local, Months, NaiveDate};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_api::{Command, SelectOption};

use crate::menu::{card, floating};
use crate::view::PageView;

pub(crate) struct Calendar {
    /// The field's own date.
    value: Option<NaiveDate>,
    /// The dates the page takes.
    min: Option<NaiveDate>,
    max: Option<NaiveDate>,
    day: NaiveDate,
    /// Under the field, in window coordinates.
    pub at: Point<Pixels>,
}

/// The date of "2026-12-25" and of "2026-12-25T18:30".
fn date(text: &str) -> Option<NaiveDate> {
    text.split('T').next()?.parse().ok()
}

impl Calendar {
    pub fn new(value: &str, min: &str, max: &str, at: Point<Pixels>) -> Self {
        let (value, min, max) = (date(value), date(min), date(max));
        let mut calendar = Calendar { value, min, max, day: NaiveDate::default(), at };
        calendar.go(value.unwrap_or_else(|| Local::now().date_naive()));
        calendar
    }

    /// To `day`, or to the nearest one the page takes.
    fn go(&mut self, day: NaiveDate) {
        let day = self.max.map_or(day, |max| day.min(max));
        self.day = self.min.map_or(day, |min| day.max(min));
    }

    fn months(&mut self, by: i32) {
        let months = Months::new(by.unsigned_abs());
        let day = if by < 0 { self.day.checked_sub_months(months) } else { self.day.checked_add_months(months) };
        self.go(day.unwrap_or(self.day));
    }

    fn days(&mut self, by: i64) {
        let days = Days::new(by.unsigned_abs());
        let day = if by < 0 { self.day.checked_sub_days(days) } else { self.day.checked_add_days(days) };
        self.go(day.unwrap_or(self.day));
    }

    fn takes(&self, day: NaiveDate) -> bool {
        self.min.is_none_or(|min| day >= min) && self.max.is_none_or(|max| day <= max)
    }

    /// The six weeks around the month shown, from a Monday.
    fn weeks(&self) -> Vec<NaiveDate> {
        let first = self.day.with_day(1).unwrap_or(self.day);
        let monday = first - Days::new(first.weekday().num_days_from_monday().into());
        monday.iter_days().take(42).collect()
    }
}

impl PageView {
    /// `value` is what the field takes: a date, a time, "" for none; `None` leaves it as it is.
    pub(crate) fn date_done(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        self.calendar = None;
        self.send(Command::DateDone { tab: self.tab, value }, cx);
        cx.notify();
    }

    /// The keys while the calendar is open.
    pub(crate) fn calendar_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(calendar) = &mut self.calendar else { return };
        match key {
            "escape" | "tab" => return self.date_done(None, cx),
            "enter" | "space" => {
                let day = calendar.day.to_string();
                return self.date_done(Some(day), cx);
            }
            "left" => calendar.days(-1),
            "right" => calendar.days(1),
            "up" => calendar.days(-7),
            "down" => calendar.days(7),
            "pageup" => calendar.months(-1),
            "pagedown" => calendar.months(1),
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn render_calendar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const CELL: Pixels = px(32.0);
        let calendar = self.calendar.as_ref()?;
        let theme = cx.theme().clone();
        let hover = theme.accent;
        let turn = |id: &'static str, sign: &'static str, by: i32| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(CELL)
                .rounded(px(6.0))
                .text_size(px(18.0))
                .text_color(theme.muted_foreground)
                .hover(move |s| s.bg(hover))
                .child(sign)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(calendar) = &mut this.calendar {
                        calendar.months(by);
                        cx.notify();
                    }
                }))
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(turn("calendar-back", "‹", -1))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(calendar.day.format("%B %Y").to_string()))
            .child(turn("calendar-on", "›", 1));
        let cell = || div().flex().items_center().justify_center().size(CELL).text_size(px(13.0));
        let names = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
            .map(|name| cell().h(px(22.0)).text_size(px(12.0)).text_color(theme.muted_foreground).child(name));
        let mut grid = div().flex().flex_col().child(div().flex().children(names));
        let today = Local::now().date_naive();
        for (week, days) in calendar.weeks().chunks(7).enumerate() {
            let row = days.iter().enumerate().map(|(weekday, day)| {
                let day = *day;
                let chosen = calendar.value == Some(day);
                let cell = cell()
                    .id(("calendar-day", week * 7 + weekday))
                    .rounded(px(6.0))
                    .child(day.day().to_string())
                    .when(chosen, |el| el.bg(theme.primary).text_color(theme.primary_foreground))
                    .when(!chosen && day.month() != calendar.day.month(), |el| el.text_color(theme.muted_foreground.opacity(0.6)))
                    .when(!chosen && day == today, |el| el.text_color(theme.link).font_weight(FontWeight::SEMIBOLD))
                    .when(!chosen && day == calendar.day, |el| el.bg(theme.accent));
                if !calendar.takes(day) {
                    return cell.opacity(0.35);
                }
                cell.when(!chosen, |el| el.hover(move |s| s.bg(hover))).on_click(cx.listener(move |this, _, _, cx| {
                    this.date_done(Some(day.to_string()), cx);
                }))
            });
            grid = grid.child(div().flex().children(row));
        }
        let link = |id: &'static str, label: &'static str, value: String| {
            div()
                .id(id)
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .hover(move |s| s.bg(hover))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.date_done(Some(value.clone()), cx)))
        };
        let footer = div()
            .flex()
            .justify_between()
            .pt(px(4.0))
            .child(link("calendar-clear", "Clear", String::new()))
            .when(calendar.takes(today), |el| el.child(link("calendar-today", "Today", today.to_string())));
        let at = calendar.at;
        let card = card(&theme)
            .p(px(10.0))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.date_done(None, cx)))
            .child(header)
            .child(grid)
            .child(footer);
        Some(floating(at, card))
    }
}

/// The times of a day, half an hour apart, for the menu of a time field: only those the page
/// takes.
pub(crate) fn times(value: &str, min: &str, max: &str) -> (Vec<SelectOption>, Option<usize>) {
    let all = (0..48).map(|half| format!("{:02}:{:02}", half / 2, half % 2 * 30));
    let taken: Vec<String> = all.filter(|t| (min.is_empty() || &**t >= min) && (max.is_empty() || &**t <= max)).collect();
    let selected = taken.iter().rposition(|t| !value.is_empty() && &**t <= value);
    let options = taken.into_iter().enumerate();
    (options.map(|(id, label)| SelectOption { id, label, disabled: false, group: None }).collect(), selected)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_calendar_stays_in_what_the_page_takes() {
        let day = |text: &str| text.parse::<NaiveDate>().unwrap();
        let mut calendar = Calendar::new("2026-01-31T18:30", "2026-01-10", "2026-03-05", Point::default());
        assert_eq!((calendar.value, calendar.day), (Some(day("2026-01-31")), day("2026-01-31")));
        // January 2026 begins on a Thursday.
        assert_eq!((calendar.weeks()[0], calendar.weeks()[41]), (day("2025-12-29"), day("2026-02-08")));
        calendar.months(1);
        assert_eq!(calendar.day, day("2026-02-28"));
        calendar.months(1);
        assert_eq!(calendar.day, day("2026-03-05"));
        calendar.months(-3);
        assert_eq!(calendar.day, day("2026-01-10"));
        calendar.days(7);
        assert_eq!(calendar.day, day("2026-01-17"));
        assert!(calendar.takes(day("2026-03-05")) && !calendar.takes(day("2026-03-06")));
    }

    #[test]
    fn the_times_of_a_field() {
        let (options, selected) = times("09:40", "08:00", "10:00");
        let labels: Vec<_> = options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["08:00", "08:30", "09:00", "09:30", "10:00"]);
        assert_eq!(selected, Some(3));
        assert_eq!((times("", "", "").0.len(), times("", "", "").1), (48, None));
    }
}
