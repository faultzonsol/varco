//! An account of an agent's subscription in plain words, the same on the
//! desktop's Settings › Agents, the web and the phone (#2610, owner,
//! 16-12-2026: «non si capisce una sega come funziona»): which accounts
//! there are, which one new runs use, how much is left and when it comes
//! back, and what to do when none can work. Orca's account cards are the
//! model: a name, one tag (In use, Limit reached, Signed out), one line of
//! what is left or when it is back, the provider's own words only when they
//! explain a limit.

use chrono::{Local, Utc};

use crate::{HarnessLogin, Timestamp, UsageWindow};

/// What one account can do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountTone {
    /// Signed in and with room.
    Ok,
    /// Near its limit (80% used or more).
    Low,
    /// It cannot take a run: at a limit, or signed out.
    Stopped,
}

/// "18:48" today, "tomorrow 09:00", "Sun 20 Dec 18:48" further out: when
/// something comes back, in the person's own time.
pub fn when_label(at: Timestamp) -> String {
    let local = at.with_timezone(&Local);
    let days = (local.date_naive() - Utc::now().with_timezone(&Local).date_naive()).num_days();
    match days {
        ..=0 => local.format("%H:%M").to_string(),
        1 => local.format("tomorrow %H:%M").to_string(),
        2..=6 => local.format("%a %-d %b %H:%M").to_string(),
        _ => local.format("%-d %b").to_string(),
    }
}

/// "week" → "Week".
pub fn capitalized(s: &str) -> String {
    let mut c = s.trim().chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The window that decides what is left: the most used of those that stop
/// every model (not "week (Opus)").
fn tightest(windows: &[UsageWindow]) -> Option<&UsageWindow> {
    windows
        .iter()
        .filter(|w| w.used_percent.is_some() && !w.name.contains('('))
        .max_by(|a, b| a.used_percent.partial_cmp(&b.used_percent).unwrap_or(std::cmp::Ordering::Equal))
}

/// "the week", "the 5 hours", "the month".
fn window_words(name: &str) -> String {
    match name.trim() {
        "5 hours" | "5h" | "session" => "the 5 hours".into(),
        "" => "its plan".into(),
        n => format!("the {n}"),
    }
}

/// A plan's name as people say it (Orca's `formatPlanLabel`): "max 20x" →
/// "Max 20x", "plus" → "Plus"; `None` for no name or "unknown".
pub fn plan_label(plan: Option<&str>) -> Option<String> {
    let p = plan?.trim();
    if p.is_empty() || p.eq_ignore_ascii_case("unknown") {
        return None;
    }
    Some(
        p.split(['_', ' ', '-'])
            .filter(|w| !w.is_empty())
            .map(|w| if w.eq_ignore_ascii_case("chatgpt") { "ChatGPT".to_owned() } else { capitalized(w) })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A plan that gives an agent little or nothing (#2610: a Grok account on
/// the Free plan, signed in by mistake, refused every run).
pub fn is_free_plan(plan: Option<&str>) -> bool {
    plan.map(|p| p.trim().to_ascii_lowercase())
        .is_some_and(|p| matches!(p.as_str(), "free" | "no plan" | "guest") || p.starts_with("free "))
}

impl HarnessLogin {
    /// Its plan's name, for the pill next to its name.
    pub fn plan_name(&self) -> Option<String> {
        plan_label(self.plan.as_deref()).filter(|_| self.signed_in)
    }

    /// On a free plan: called out next to its name, so a wrong account is
    /// seen at a glance (owner, 16-12-2026).
    pub fn free_plan(&self) -> bool {
        self.signed_in && is_free_plan(self.plan.as_deref())
    }

    /// What a free plan means, under the line.
    pub fn free_note(&self) -> Option<&'static str> {
        self.free_plan().then_some(
            "A free plan gives agents little or no use. If this is not the account you meant, sign in again with the right one.",
        )
    }

    /// Whether it cannot take a run now: signed out, or at a limit (the
    /// runner's word, else its reading).
    pub fn stopped(&self) -> bool {
        !self.signed_in || self.blocked.is_some() || self.limited
    }

    /// The one tag after its name: "In use", "Limit reached", "Signed out";
    /// none for an account that waits its turn.
    pub fn tag(&self) -> Option<&'static str> {
        if !self.signed_in {
            Some("Signed out")
        } else if self.blocked.is_some() || self.limited {
            Some("Limit reached")
        } else if self.current {
            Some("In use")
        } else {
            None
        }
    }

    pub fn tone(&self) -> AccountTone {
        if self.stopped() {
            AccountTone::Stopped
        } else if self.left.is_some_and(|l| l <= 20.0) {
            AccountTone::Low
        } else {
            AccountTone::Ok
        }
    }

    /// Share used (0-100) of its tightest window, 100 when it cannot take
    /// a run for a limit; `None` when unknown or signed out.
    pub fn used(&self) -> Option<f64> {
        if !self.signed_in {
            return None;
        }
        if self.blocked.is_some() || self.limited {
            return Some(100.0);
        }
        tightest(&self.windows)
            .and_then(|w| w.used_percent)
            .or(self.left.map(|l| 100.0 - l))
            .map(|u| u.clamp(0.0, 100.0))
    }

    /// The line under its name (its plan is a pill of its own): what is
    /// left and when it resets, or when it is back. "Limit reached · back
    /// Sun 20 Dec 18:48", "44% left of the month · resets 12 Jan".
    pub fn line(&self) -> String {
        let what = if !self.signed_in {
            "not signed in".to_owned()
        } else if self.blocked.is_some() || self.limited {
            match (self.back_at, self.retry_at) {
                (Some(at), _) => format!("limit reached · back {}", when_label(at)),
                (None, Some(at)) => format!(
                    "limit reached · tried again {}",
                    when_label(at)
                ),
                (None, None) => "limit reached".to_owned(),
            }
        } else {
            match tightest(&self.windows) {
                Some(w) => {
                    let left = (100.0 - w.used_percent.unwrap_or(0.0)).clamp(0.0, 100.0);
                    let reset = w
                        .resets_at
                        .map(|t| format!(" · resets {}", when_label(t)))
                        .unwrap_or_default();
                    format!("{left:.0}% left of {}{reset}", window_words(&w.name))
                }
                None => match self.left {
                    Some(l) => format!("{l:.0}% left"),
                    None => "usage not reported".to_owned(),
                },
            }
        };
        capitalized(&what)
    }

    /// The provider's own words, when they explain why it stopped: shown
    /// whole, under the line (the line says the rest).
    pub fn said(&self) -> Option<&str> {
        self.problem
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty() && self.stopped())
    }
}

/// The subscription in one sentence, from its accounts in the order runs use
/// them: which one new runs use and how many can work, or that none can,
/// when the first is back and what to do meanwhile. `label`: "Grok".
pub fn accounts_summary(label: &str, logins: &[HarnessLogin]) -> String {
    let free: Vec<&HarnessLogin> = logins.iter().filter(|l| !l.stopped()).collect();
    if let Some(first) = free.iter().find(|l| l.current).or(free.first()) {
        if logins.len() == 1 {
            return "It can take runs now.".into();
        }
        return format!(
            "New runs use {}. {} of {} accounts can work now; when one reaches its limit, the run goes on with the next.",
            first.name,
            free.len(),
            logins.len()
        );
    }
    if logins.is_empty() {
        return String::new();
    }
    if logins.iter().all(|l| !l.signed_in) {
        return format!("No {label} account is signed in: sign one in to use {label}.");
    }
    // Who comes back first, by the provider's reset; and who is tried again
    // sooner, its provider having said no time.
    let several = logins.len() > 1;
    let who = |l: &HarnessLogin| if several { l.name.clone() } else { "It".to_owned() };
    let known = logins.iter().filter(|l| l.back_at.is_some()).min_by_key(|l| l.back_at);
    let retry = logins.iter().filter(|l| l.retry_at.is_some()).min_by_key(|l| l.retry_at);
    let mut back = String::new();
    if let Some(l) = known {
        back.push_str(&format!(" {} is back {}.", who(l), when_label(l.back_at.unwrap())));
    }
    if let Some(l) = retry.filter(|r| known.is_none_or(|k| r.retry_at < k.back_at)) {
        back.push_str(&format!(" {} is tried again {}.", who(l), when_label(l.retry_at.unwrap())));
    }
    format!(
        "No {label} account can work now.{back} Until then, pick another agent in the chat, or add an account."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn login(id: &str) -> HarnessLogin {
        HarnessLogin {
            id: id.into(),
            name: id.into(),
            signed_in: true,
            ..Default::default()
        }
    }

    /// boy-ful, 16-12-2026: raze on Grok's Free plan, refused though its
    /// reading said 56% used; main at its weekly limit.
    #[test]
    fn no_grok_account_can_work_and_the_words_say_so() {
        let back = Utc::now() + Duration::days(4);
        let retry = Utc::now() + Duration::hours(6);
        let raze = HarnessLogin {
            plan: Some("Free".into()),
            limited: true,
            blocked: Some("hit a limit: You've hit your usage limit".into()),
            problem: Some("You've hit your usage limit: Premium gives you more Agent usage, plus Grok Bot, Grok, and X.".into()),
            retry_at: Some(retry),
            windows: vec![UsageWindow { name: "month".into(), used_percent: Some(56.0), resets_at: None }],
            ..login("raze")
        };
        let main = HarnessLogin {
            plan: Some("Premium".into()),
            limited: true,
            blocked: Some("at its limit".into()),
            back_at: Some(back),
            ..login("main")
        };
        assert_eq!(raze.tag(), Some("Limit reached"));
        assert_eq!(raze.used(), Some(100.0));
        assert!(raze.line().starts_with("Limit reached · tried again"));
        assert_eq!(raze.plan_name().as_deref(), Some("Free"));
        assert!(raze.free_plan() && raze.free_note().is_some());
        assert!(!main.free_plan());
        assert!(raze.said().unwrap().ends_with("Grok, and X."));
        assert_eq!(main.line(), format!("Limit reached · back {}", when_label(back)));
        let s = accounts_summary("Grok", &[raze, main]);
        assert_eq!(
            s,
            format!(
                "No Grok account can work now. main is back {}. raze is tried again {}. Until then, pick another agent in the chat, or add an account.",
                when_label(back),
                when_label(retry)
            )
        );
    }

    #[test]
    fn an_account_with_room_says_what_is_left_and_new_runs_use_it() {
        let a = HarnessLogin {
            plan: Some("max 20x".into()),
            current: true,
            windows: vec![
                UsageWindow { name: "5 hours".into(), used_percent: Some(10.0), resets_at: None },
                UsageWindow { name: "week".into(), used_percent: Some(62.0), resets_at: None },
            ],
            ..login("work")
        };
        assert_eq!(a.tag(), Some("In use"));
        assert_eq!(a.line(), "38% left of the week");
        assert_eq!(a.plan_name().as_deref(), Some("Max 20x"));
        assert_eq!(plan_label(Some("chatgpt_plus")).as_deref(), Some("ChatGPT Plus"));
        assert_eq!(plan_label(Some("unknown")), None);
        assert_eq!(a.used(), Some(62.0));
        let out = HarnessLogin { signed_in: false, ..login("main") };
        assert_eq!(out.tag(), Some("Signed out"));
        assert_eq!(out.line(), "Not signed in");
        assert_eq!(
            accounts_summary("Claude", &[a, out]),
            "New runs use work. 1 of 2 accounts can work now; when one reaches its limit, the run goes on with the next."
        );
    }
}
