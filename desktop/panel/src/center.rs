//! The notifications that came, and the month.

use chrono::{Datelike, Days, Months, NaiveDate};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::controls::{empty, reachable, small, switch};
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

/// Notifications by application, that of the newest first.
fn groups(notes: &[Note]) -> Vec<(&str, Vec<&Note>)> {
    let mut groups: Vec<(&str, Vec<&Note>)> = Vec::new();
    for note in notes {
        match groups.iter_mut().find(|(app, _)| *app == note.app) {
            Some((_, notes)) => notes.push(note),
            None => groups.push((&note.app, vec![note])),
        }
    }
    groups
}

/// One notification, in the list and on the screen.
pub fn card(note: &Note, when: String, app: Option<AnyElement>, p: &Palette) -> Stateful<Div> {
    let (id, hover) = (note.id, p.hover);
    let answers: Vec<_> = note.actions.iter().filter(|(key, _)| key != "default").take(3).cloned().collect();
    let (whole, some) = (note.clone(), note.clone());
    reachable(div().id(("note", id as usize)).role(Role::Button).aria_label(note.title.clone()), p).group("note").relative().flex().flex_none().gap(px(11.)).p(px(12.)).rounded(px(size::CARD))
        .hover(move |s| s.bg(hover))
        .when(note.urgent, |el| el.border_l_2().border_color(p.danger))
        .children(app)
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.))
            .child(div().flex().items_center().gap(px(8.)).pr(px(20.)).line_height(px(20.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(note.title.clone()))
                .child(div().flex_none().text_size(px(11.5)).text_color(p.muted).child(when)))
            .when(!note.body.is_empty(), |el| el.child(div().text_size(px(13.)).line_height(px(18.)).text_color(p.muted).line_clamp(3).child(note.body.clone())))
            .when(!answers.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(6.)).pt(px(5.)).children(answers.into_iter().enumerate().map(|(i, (key, label))| {
                let note = some.clone();
                varco_ui::controls::button(("answer", i), label, false, p).h(px(28.)).px(px(12.)).on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    desk::answer(&note, &key, cx);
                })
            })))))
        .child(div().absolute().top(px(8.)).right(px(6.)).child(small("dismiss", "x", "Dismiss", p).on_click(move |_, _, cx| {
            cx.stop_propagation();
            desk::dismiss(id, 2, cx);
        })))
        .on_click(move |_, _, cx| desk::answer(&whole, "default", cx))
}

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
        let cell = || div().flex_1().h(px(28.)).flex().items_center().justify_center();
        div().flex().flex_col().flex_none().px(px(16.)).py(px(12.)).border_t_1().border_color(p.line).bg(p.bar).rounded_b(px(size::FLOAT - 1.))
            .child(div().flex().items_center().gap(px(2.)).pb(px(6.))
                .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(self.month.format("%B %Y").to_string()))
                .when((self.month.year(), self.month.month()) != (today.year(), today.month()), |el| el.child(
                    reachable(div().id("today").role(Role::Button), p).px(px(8.)).py(px(3.)).rounded(px(6.)).text_size(px(size::SMALL)).text_color(p.accent).hover(|s| s.bg(p.hover)).child("Today")
                        .on_click(cx.listener(move |this, _, _, cx| { this.month = today; cx.notify(); }))))
                .child(small("before", "chevron-left", "Month before", p).on_click(cx.listener(|this, _, _, cx| this.turn(false, cx))))
                .child(small("after", "chevron-right", "Next month", p).on_click(cx.listener(|this, _, _, cx| this.turn(true, cx)))))
            .child(div().flex().text_size(px(11.5)).text_color(p.muted).children(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(|day| cell().h(px(22.)).child(day))))
            .children((0..count).map(|week| div().flex().text_size(px(12.5)).children((0..7).map(|day| {
                let date = start + Days::new(week * 7 + day);
                let ink = if date.month() == self.month.month() { p.text } else { p.faint };
                cell().child(div().size(px(26.)).flex().items_center().justify_center().rounded_full().text_color(ink)
                    .when(date == today, |el| el.bg(p.accent).text_color(p.on_accent).font_weight(FontWeight::SEMIBOLD)).child(date.day().to_string()))
            }))))
    }
}

impl Render for Center {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shared = desk(cx);
        let desk = shared.read(cx);
        let p = desk.palette();
        let quiet = desk.prefs.quiet;
        let none = desk.notes.is_empty();
        let list = groups(&desk.notes).into_iter().map(|(app, notes)| {
            let known = desk.apps.iter().find(|known| known.name == app || known.id == notes[0].entry);
            div().flex().flex_col().gap(px(2.)).pb(px(8.))
                .child(div().flex().items_center().gap(px(8.)).px(px(12.)).py(px(4.)).text_size(px(size::SMALL)).font_weight(FontWeight::MEDIUM).text_color(p.muted)
                    .children(known.map(|known| crate::bar::picture(known, 16.))).child(if app.is_empty() { "Other".to_owned() } else { app.to_owned() }))
                .children(notes.into_iter().map(|note| card(note, desk.time(note.at), None, &p)))
        }).collect::<Vec<_>>();
        div().size_full().flex().flex_col()
            .child(div().flex().flex_none().items_center().gap(px(10.)).h(px(54.)).pl(px(20.)).pr(px(16.))
                .child(div().flex_1().text_size(px(size::TITLE)).font_weight(FontWeight::SEMIBOLD).child("Notifications"))
                .child(div().text_size(px(size::SMALL)).text_color(p.muted).child("Do not disturb"))
                .child(switch("quiet", "Do not disturb", quiet, &p).on_click(move |_, _, cx| desk::change(cx, move |prefs| prefs.quiet = !quiet))))
            .child(div().id("notes").flex_1().min_h_0().overflow_y_scroll().px(px(8.)).children(list)
                .when(none, |el| el.child(empty("bell", "Nothing new", if quiet { "What arrives now waits here without a sound or a card." } else { "Messages from your apps appear here and stay until you read them." }, &p))))
            .when(!none, |el| el.child(div().flex().flex_none().justify_end().px(px(14.)).pb(px(8.)).child(
                varco_ui::controls::button("clear", "Clear all", false, &p).h(px(28.)).on_click(|_, _, cx| {
                    let all: Vec<_> = desk::desk(cx).read(cx).notes.iter().map(|note| note.id).collect();
                    for id in all { desk::dismiss(id, 2, cx); }
                    popup::close(cx);
                }))))
            .child(self.calendar(desk.now.date_naive(), &p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{NaiveDate, Note, groups, weeks};

    #[test]
    fn a_month_is_whole_weeks_from_monday() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(weeks(day(2026, 12, 30)), (day(2026, 11, 30), 5));
        // February 2027 begins on a Monday and has four weeks.
        assert_eq!(weeks(day(2027, 2, 14)), (day(2027, 2, 1), 4));
        assert_eq!(weeks(day(2027, 8, 31)), (day(2027, 7, 26), 6));
    }

    #[test]
    fn the_newest_application_comes_first() {
        let note = |id, app: &str| Note { id, app: app.into(), entry: String::new(), title: String::new(), body: String::new(), actions: vec![], urgent: false, passing: false, timeout: None, at: chrono::Local::now() };
        let notes = [note(5, "Mail"), note(4, "Chat"), note(3, "Mail")];
        let seen: Vec<_> = groups(&notes).into_iter().map(|(app, notes)| (app, notes.len())).collect();
        assert_eq!(seen, [("Mail", 2), ("Chat", 1)]);
    }
}
