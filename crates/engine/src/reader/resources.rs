//! Optional, page-local resources. The browser does not share requests,
//! cookies or decoded buffers across navigations.
use std::time::{Duration, Instant};
use url::Url;

use super::{checked, media, redirect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind { Image, Stylesheet }

pub(super) fn same_origin(page: &Url, address: &str) -> Option<Url> {
    let mut url = checked(Url::parse(address).ok()?).ok()?;
    url.set_fragment(None);
    (url.origin() == page.origin()).then_some(url)
}

pub(super) fn image_type(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

pub(super) struct Network<'a> {
    agent: &'a ureq::Agent,
    until: Instant,
    remaining: usize,
}

impl<'a> Network<'a> {
    pub fn new(agent: &'a ureq::Agent, deadline: Instant) -> Self {
        Self {
            agent, until: deadline.min(Instant::now() + Duration::from_secs(8)),
            remaining: 8 * 1024 * 1024,
        }
    }

    pub fn fetch(&mut self, url: &Url, kind: Kind) -> Option<Vec<u8>> {
        let (accept, limit) = match kind {
            Kind::Image => ("image/png, image/jpeg, image/webp", media::MAX_INPUT),
            Kind::Stylesheet => ("text/css", 256 * 1024),
        };
        let limit = limit.min(self.remaining);
        if limit == 0 { return None }
        let mut current = url.clone();
        let until = self.until.min(Instant::now() + Duration::from_secs(3));
        for _ in 0..=2 {
            let time = until.checked_duration_since(Instant::now())?;
            let mut response = self.agent.get(current.as_str()).header("Accept", accept)
                .config().timeout_global(Some(time)).build().call().ok()?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                let location = response.headers().get("location")?.to_str().ok()?;
                let next = redirect(&current, location).ok()?;
                current = same_origin(url, next.as_str())?;
                continue;
            }
            if !response.status().is_success() { return None }
            let mime = response.body().mime_type()?.to_ascii_lowercase();
            if !match kind {
                Kind::Image => image_type(&mime),
                Kind::Stylesheet => mime == "text/css",
            } { return None }
            // Charge the full reserved amount on a truncated or oversized body.
            self.remaining -= limit;
            let body = response.body_mut().with_config().limit(limit as u64).read_to_vec().ok()?;
            self.remaining += limit - body.len();
            return Some(body);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recheck_redirects_before_sending_a_resource_request() {
        let page = Url::parse("https://example.org/site/").unwrap();
        let url = redirect(&page, "../assets/banner.png#fragment").unwrap();
        assert_eq!(same_origin(&page, url.as_str()).unwrap().as_str(), "https://example.org/assets/banner.png");
        for bad in ["https://example.org:8080/a", "https://cdn.example.org/a", "https://user@example.org/a",
            "https://example.org.invalid/a", "http://example.org/a", "file:///tmp/icon", "data:image/png,"] {
            assert!(same_origin(&page, bad).is_none());
        }
    }
}
