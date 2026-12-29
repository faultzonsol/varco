//! Built-in Volume Booster. Only site preferences go to disk. A live level and
//! permission to go above 600% belong to a single tab on a single site.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const STANDARD: u16 = 600;
pub const EXTREME: u16 = 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub sites: BTreeMap<String, Saved>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: true, sites: BTreeMap::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub percent: u16,
    pub automatic: bool,
}

#[derive(Debug)]
pub struct Boost {
    site: String,
    percent: u16,
    extreme: bool,
}

impl Default for Boost {
    fn default() -> Self {
        Self { site: String::new(), percent: 100, extreme: false }
    }
}

impl Boost {
    pub fn percent(&self) -> u16 {
        self.percent
    }

    pub fn extreme(&self) -> bool {
        self.extreme
    }

    pub fn limit(&self) -> u16 {
        if self.extreme { EXTREME } else { STANDARD }
    }

    pub fn set(&mut self, percent: u16) {
        self.percent = percent.min(self.limit());
    }

    pub fn reset(&mut self) {
        self.percent = 100;
        self.extreme = false;
    }

    pub fn toggle_extreme(&mut self) {
        self.extreme = !self.extreme;
        self.set(self.percent);
    }

    /// The browser supplies a serialized HTTP(S) origin. An empty origin
    /// allows manual adjustments without grouping unrelated local pages.
    pub fn site(&self) -> Option<&str> {
        (!self.site.is_empty()).then_some(&self.site)
    }

    pub fn same_site(&self, other: &Self) -> bool {
        self.site().is_some() && self.site == other.site
    }

    pub fn sync_from(&mut self, source: &Self) -> bool {
        if !self.same_site(source) {
            return false;
        }
        let before = self.percent;
        self.set(source.percent);
        self.percent != before
    }

    pub fn saved(&self, settings: &Settings, private: bool) -> Option<Saved> {
        if private || !settings.enabled {
            return None;
        }
        settings.sites.get(self.site()?).copied()
    }

    pub fn remember(&self, settings: &mut Settings, private: bool, automatic: bool) {
        if let Some(site) = self.site() && settings.enabled && !private {
            settings.sites.insert(site.into(), Saved { percent: self.percent, automatic });
        }
    }

    pub fn visit(&mut self, site: String, settings: &Settings, private: bool) {
        if !site.is_empty() && site == self.site {
            return;
        }
        *self = Self { site, ..Self::default() };
        if let Some(saved) = self.saved(settings, private) && saved.automatic {
            self.set(saved.percent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "https://example.test";

    #[test]
    fn memory_is_passive_and_tabs_are_independent() {
        let mut settings = Settings::default();
        let mut first = Boost::default();
        first.visit(SITE.into(), &settings, false);
        first.set(222);
        first.remember(&mut settings, false, false);
        first.visit(SITE.into(), &settings, false);
        let mut second = Boost::default();
        second.visit(SITE.into(), &settings, false);
        assert!(first.same_site(&second));
        assert_eq!((first.percent(), second.percent()), (222, 100));
        assert_eq!(second.saved(&settings, false).unwrap().percent, 222);
        first.visit("http://example.test".into(), &settings, false);
        assert!(!first.same_site(&second));
        assert_eq!(first.percent(), 100);
    }

    #[test]
    fn sync_respects_the_receiving_tabs_site_and_limit() {
        let settings = Settings::default();
        let mut source = Boost::default();
        let mut other = Boost::default();
        source.visit(SITE.into(), &settings, false);
        source.toggle_extreme();
        source.set(950);
        other.visit("https://example.test:444".into(), &settings, false);
        assert!(!other.sync_from(&source));
        assert_eq!(other.percent(), 100);
        other.visit(SITE.into(), &settings, false);
        assert!(other.sync_from(&source));
        assert_eq!(other.percent(), STANDARD);
        other.toggle_extreme();
        assert!(other.sync_from(&source));
        assert_eq!(other.percent(), 950);
        other.reset();
        assert_eq!(other.percent(), 100);
        assert!(!other.extreme());
        assert_eq!(other.site(), Some(SITE));
    }

    #[test]
    fn extreme_never_follows_navigation_or_auto_apply() {
        let mut settings = Settings::default();
        let mut tab = Boost::default();
        tab.visit(SITE.into(), &settings, false);
        tab.set(800);
        assert_eq!(tab.percent(), 600);
        tab.toggle_extreme();
        tab.set(u16::MAX);
        assert_eq!(tab.percent(), 1000);
        tab.remember(&mut settings, false, true);
        tab.toggle_extreme();
        assert_eq!(tab.percent(), 600);
        tab.toggle_extreme();
        tab.visit(String::new(), &settings, false);
        assert_eq!(tab.percent(), 100);
        tab.visit(SITE.into(), &settings, false);
        assert!(!tab.extreme());
        assert_eq!(tab.percent(), 600);
    }

    #[test]
    fn private_disabled_and_local_tabs_do_not_access_site_memory() {
        let mut settings = Settings::default();
        settings.sites.insert(SITE.into(), Saved { percent: 250, automatic: true });
        for (site, private, enabled) in [(SITE, true, true), (SITE, false, false), ("", false, true)] {
            settings.enabled = enabled;
            let mut tab = Boost::default();
            tab.visit(site.into(), &settings, private);
            assert_eq!(tab.percent(), 100);
            assert_eq!(tab.saved(&settings, private), None);
            tab.set(0);
            tab.remember(&mut settings, private, false);
            assert_eq!(settings.sites.len(), 1);
            assert_eq!(settings.sites[SITE].percent, 250);
        }
    }
}
