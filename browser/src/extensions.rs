//! Settings are available before the engine starts. Share the latest choice
//! with the first tab, then update the same browser without keeping it alive.
use std::cell::Cell;
use std::rc::Rc;
#[cfg(feature = "engine")]
use std::rc::Weak;

#[derive(Clone, Default)]
pub struct AdStyle {
    enabled: Rc<Cell<bool>>,
    #[cfg(feature = "engine")]
    browser: Rc<std::cell::RefCell<Weak<varco_engine::Browser>>>,
}

impl AdStyle {
    pub fn set(&self, enabled: bool) {
        #[cfg(not(feature = "engine"))]
        self.enabled.set(enabled);
        #[cfg(feature = "engine")]
        if self.enabled.replace(enabled) != enabled
            && let Some(browser) = self.browser.borrow().upgrade()
        {
            browser.set_user_style(enabled.then(|| varco_extensions::network::STYLE.to_owned()));
        }
    }

    #[cfg(feature = "engine")]
    pub fn attach(&self, browser: &Rc<varco_engine::Browser>) {
        self.browser.replace(Rc::downgrade(browser));
        if self.enabled.get() {
            browser.set_user_style(Some(varco_extensions::network::STYLE.to_owned()));
        }
    }
}
