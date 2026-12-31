//! The notifications that came, and the month.

use chrono::{Datelike, Days, Months, NaiveDate};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::{icon, plain, reachable, rule, small, tool, tool_on};
use varco_ui::theme::{Palette, size};

use crate::{bus::Note, desk::{self, desk}, popup};

pub struct Center { month: NaiveDate, _follow: Subscription }

/// The first Monday on or before the first day, and how many weeks reach the last.
fn weeks(month: NaiveDate) -> (NaiveDate, u64) {
    let first = month.with_day(1).unwrap_or(month);
    let start = first - Days::new(first.weekday().num_days_from_monday().into());
    let after = first + Months::new(1);
    (start, ((after - start).num_days() as u64).div_ceil(7))
}

/// One notification, in the list and on the screen.
pub fn card(note: &Note, when: String, app: AnyElement, p: &Palette) -> Stateful<Div> {
    let (id, hover) = (note.id, p.hover);
    let answers: Vec<_> = note.actions.iter().filter(|(key, _)| key != "default").take(3).cloned().collect();
    let (whole, some) = (note.clone(), note.clone());
    reachable(div().id(("note", id as usize)).role(Role::Button).aria_label(note.title.clone()), p).group("note").relative().flex().flex_none().gap(px(12.)).px(px(12.)).py(px(10.)).rounded(px(size::RADIUS))
        .hover(move |s| s.bg(hover))
        .child(div().flex_none().pt(px(1.)).child(app))
        .child(div().flex_1().min_w_0().flex().flex_col().line_height(px(18.))
            .child(div().flex().items_center().gap(px(8.))
                .when(note.urgent, |el| el.child(icon("circle-alert", 14., p.danger)))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(note.title.clone()))
                // The cross takes its place under the pointer.
                .child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).group_hover("note", |s| s.opacity(0.)).child(when)))
            .when(!note.body.is_empty(), |el| el.child(div().text_color(p.muted).line_clamp(3).child(note.body.clone())))
            .when(!answers.is_empty(), |el| el.child(div().flex().flex_wrap().h(px(ANSWERS)).overflow_hidden().pt(px(4.)).ml(px(-8.)).children(answers.into_iter().enumerate().map(|(i, (key, label))| {
                let note = some.clone();
                plain(("answer", i), label, p).h(px(24.)).px(px(8.)).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    desk::answer(&note, &key, cx);
                })
            })))))
        .child(div().absolute().top(px(7.)).right(px(8.)).opacity(0.).group_hover("note", |s| s.opacity(1.)).child(small("dismiss", "x", "Dismiss  Delete", p).tab_stop(false).on_click(move |_, _, cx| {
            cx.stop_propagation();
            desk::dismiss(id, 2, cx);
        })))
        .on_key_down(move |event, _, cx| if event.keystroke.key == "delete" { cx.stop_propagation(); desk::dismiss(id, 2, cx); })
        .on_click(move |_, _, cx| desk::answer(&whole, "default", cx))
}

/// The line of the buttons in a card.
pub const ANSWERS: f32 = 28.;

impl Center {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let desk = desk(cx);
        let month = desk.read(cx).now.date_naive();
        Self { month, _follow: cx.observe(&desk, |_, _, cx| cx.notify()) }
    }

    fn turn(&mut self, forward: bool, cx: &mut Context<Self>) {
        let one = Months::new(1);
        self.month = if forward { self.month.checked_add_months(one) } else { self.month.checked_sub_months(one) }.unwrap_or(self.month);
        cx.notify();
    }

    fn calendar(&self, today: NaiveDate, p: &Palette, cx: &Context<Self>) -> Div {
        let (start, count) = weeks(self.month);
        let cell = || div().flex_1().flex().items_center().justify_center();
        div().flex().flex_col().flex_none()
            .child(div().flex().items_center().h(px(36.)).pl(px(12.)).pr(px(4.))
                .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(self.month.format("%B %Y").to_string()))
                .when((self.month.year(), self.month.month()) != (today.year(), today.month()), |el| el.child(
                    plain("today", "Today", p).text_color(p.muted).on_click(cx.listener(move |this, _, _, cx| { this.month = today; cx.notify(); }))))
                .child(tool("before", "chevron-left", "Month before", true, p).on_click(cx.listener(|this, _, _, cx| this.turn(false, cx))))
                .child(tool("after", "chevron-right", "Next month", true, p).on_click(cx.listener(|this, _, _, cx| this.turn(true, cx)))))
            .child(div().px(px(6.)).pt(px(4.)).pb(px(6.))
                .child(div().flex().h(px(20.)).text_size(px(size::SMALL)).text_color(p.muted).children(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(|day| cell().child(day))))
                .children((0..count).map(|week| div().flex().h(px(30.)).children((0..7).map(|day| {
                    let date = start + Days::new(week * 7 + day);
                    let ink = if date.month() == self.month.month() { p.text } else { p.muted };
                    cell().child(div().size(px(28.)).flex().items_center().justify_center().rounded(px(size::RADIUS)).text_color(ink)
                        .when(date == today, |el| el.bg(p.fill).text_color(p.on_fill).font_weight(FontWeight::SEMIBOLD)).child(date.day().to_string()))
                })))))
    }
}

impl Render for Center {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let p = desk.palette();
        let quiet = desk.prefs.quiet;
        let none = desk.notes.is_empty();
        let cards: Vec<_> = desk.notes.iter().map(|note| card(note, desk.time(note.at), crate::float::picture(note, desk), &p)).collect();
        let bell = if quiet { tool_on("quiet", "bell-off", "Do not disturb is on", true, &p) } else { tool("quiet", "bell-off", "Do not disturb", true, &p) };
        div().flex().flex_col().min_h_0().flex_shrink_1().p(px(6.))
            .child(div().flex().flex_none().items_center().h(px(36.)).pl(px(12.)).pr(px(4.))
                .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Notifications"))
                .child(bell.on_click(move |_, _, cx| desk::change(cx, move |prefs| prefs.quiet = !quiet)))
                .when(!none, |el| el.child(plain("clear", "Clear all", &p).text_color(p.muted).on_click(|_, _, cx| {
                    let all: Vec<_> = desk::desk(cx).read(cx).notes.iter().map(|note| note.id).collect();
                    for id in all { desk::dismiss(id, 2, cx); }
                }))))
            .child(div().id("notes").flex().flex_col().flex_shrink_1().min_h_0().overflow_y_scroll().children(cards)
                .when(none, |el| el.child(div().px(px(12.)).pt(px(4.)).pb(px(12.)).line_height(px(18.)).text_color(p.muted)
                    .child(if quiet { "What arrives now waits here, without a card." } else { "Nothing new. What your apps tell you waits here." }))))
            .child(rule(&p))
            .child(self.calendar(desk.now.date_naive(), &p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{NaiveDate, weeks};

    #[test]
    fn a_month_is_whole_weeks_from_monday() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(weeks(day(2026, 12, 30)), (day(2026, 11, 30), 5));
        // February 2027 begins on a Monday and has four weeks.
        assert_eq!(weeks(day(2027, 2, 14)), (day(2027, 2, 1), 4));
        assert_eq!(weeks(day(2027, 8, 31)), (day(2027, 7, 26), 6));
    }
}
