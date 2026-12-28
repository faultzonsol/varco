//! Whether there is a newer version. Nobody is asked before the person says yes; then GitHub is,
//! once a day, where its page of the latest version is: the address ends with the number. Nothing
//! is downloaded.

use std::time::Duration;

use gpui_kit::{App, AsyncApp};
use serde::{Deserialize, Serialize};

use crate::brand;
use crate::store::{now, store};

const A_DAY: i64 = 86_400;

/// What was found the last time.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Looked {
    /// Seconds since 1970; 0 if never.
    pub at: i64,
    pub latest: String,
    /// The version whose page the person has opened from here.
    pub seen: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Looking {
    #[default]
    No,
    Now,
    Failed,
}

impl Looked {
    /// The latest version, if it is after this one.
    pub fn newer(&self) -> Option<&str> {
        (number(&self.latest)? > number(brand::VERSION)?).then_some(self.latest.as_str())
    }
}

fn number(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let number = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(number)
}

pub fn page(version: &str) -> String {
    format!("{}/releases/tag/v{version}", brand::SOURCE)
}

/// Looks once a day, as long as the person wants it.
pub fn start(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let due = cx.update(|cx| {
                let store = store(cx).read(cx);
                store.settings.updates == Some(true) && (now() - store.looked.at).abs() >= A_DAY
            });
            if due {
                look(cx).await;
            }
            cx.background_executor().timer(Duration::from_secs(3600)).await;
        }
    })
    .detach();
}

pub fn look_now(cx: &mut App) {
    cx.spawn(async move |cx| look(cx).await).detach();
}

async fn look(cx: &mut AsyncApp) {
    let busy = cx.update(|cx| {
        store(cx).update(cx, |store, cx| {
            cx.notify();
            std::mem::replace(&mut store.looking, Looking::Now) == Looking::Now
        })
    });
    if busy {
        return;
    }
    let found = cx.background_executor().spawn(async { latest() }).await;
    cx.update(|cx| {
        store(cx).update(cx, |store, cx| {
            store.looking = if found.is_some() { Looking::No } else { Looking::Failed };
            if let Some(latest) = found {
                store.looked.at = now();
                store.looked.latest = latest;
                store.save_looked();
            }
            cx.notify();
        })
    });
}

#[cfg(feature = "engine")]
fn latest() -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(brand::NAME)
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into();
    let answer = agent.head(format!("{}/releases/latest", brand::SOURCE)).call().map_err(|why| eprintln!("the latest version is not known: {why}")).ok()?;
    of_page(answer.headers().get("location")?.to_str().ok()?)
}

#[cfg(not(feature = "engine"))]
fn latest() -> Option<String> {
    of_page(&std::env::var("VARCO_LATEST").ok()?)
}

/// Only a number: what the answer says is shown, and is part of an address.
fn of_page(address: &str) -> Option<String> {
    let version = address.rsplit_once("/releases/tag/v")?.1;
    number(version).map(|(a, b, c)| format!("{a}.{b}.{c}"))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_newer_version_is_told_from_the_others() {
        let looked = |latest: &str| Looked { latest: latest.into(), ..Default::default() };
        assert_eq!(looked("9.0.10").newer(), Some("9.0.10"));
        for not in [brand::VERSION, "0.0.9", "", "9.0", "9.0.0.1", "9.0.0-beta"] {
            assert_eq!(looked(not).newer(), None, "{not}");
        }
        assert!(number("0.10.0") > number("0.9.9"));
        assert_eq!(of_page("https://github.com/faultzonsol/varco/releases/tag/v0.2.0").as_deref(), Some("0.2.0"));
        assert_eq!(of_page("https://github.com/faultzonsol/varco/releases/tag/v0.2.0/../x"), None);
        assert_eq!(of_page("https://github.com/faultzonsol/varco/releases"), None);
    }
}
