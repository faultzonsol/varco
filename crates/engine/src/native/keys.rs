//! Keyboard scrolling uses layout coordinates, just like history and wheel input.
use super::{Incoming, Page, TabId};

impl Page {
    pub(super) fn scroll_key(&mut self, tab: TabId, key: &str, shift: bool, out: &impl Fn(Incoming)) {
        let Some(layout) = &self.layout else { return };
        let height = self.size.1 as f32 / self.factor();
        let scroll = &mut self.history[self.at].scroll;
        let next = position(key, shift, *scroll, height, layout.height);
        if next != *scroll {
            *scroll = next;
            self.reset_pointer(tab, out);
            self.dirty = true;
        }
    }
}

fn position(key: &str, shift: bool, current: f32, viewport: f32, document: f32) -> f32 {
    let end = (document - viewport).max(0.);
    // Leave some text from the previous screen visible to keep one's place.
    let page = (viewport - 40.).max(viewport * 0.8);
    match key {
        "Home" => 0.,
        "End" => end,
        "ArrowUp" => current - 40.,
        "ArrowDown" => current + 40.,
        "PageUp" => current - page,
        "PageDown" => current + page,
        " " if shift => current - page,
        " " => current + page,
        _ => return current,
    }.clamp(0., end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_scroll_keeps_context_and_stops_at_page_edges() {
        let scroll = |key, y| position(key, false, y, 600., 1800.);
        assert_eq!(scroll("PageDown", 0.), 560.);
        assert_eq!(scroll(" ", 0.), 560.);
        assert_eq!(position(" ", true, 600., 600., 1800.), 40.);
        assert_eq!(scroll("PageUp", 10.), 0.);
        assert_eq!(scroll("End", 0.), 1200.);
        assert_eq!(scroll("Home", 1200.), 0.);
        assert_eq!(scroll("ArrowDown", 1190.), 1200.);
        assert_eq!(scroll("ArrowUp", 900.), 860.);
        assert_eq!(position("PageDown", false, 0., 100., 500.), 80.);
        assert_eq!(position("End", false, 0., 600., 500.), 0.);
    }
}
