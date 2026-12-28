//! Only propose bounded, same-origin subresources. The parent decides whether
//! to fetch them and checks each response's actual media type.
use super::{Block, MAX_IMAGES, MAX_LABEL, MAX_LINKS, MAX_STYLE_BYTES, MAX_STYLESHEETS, MAX_URL, Reader, Tag, Url, append, attr};
use crate::reader::checked;

fn same_origin(base: &Url, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') || raw.len() > MAX_URL {
        return None;
    }
    let mut url = checked(base.join(raw).ok()?).ok()?;
    url.set_fragment(None);
    (url.origin() == base.origin()).then(|| url.into())
}

fn screen(tag: &Tag) -> bool {
    attr(tag, "disabled").is_none()
        && attr(tag, "type").is_none_or(|s| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("text/css"))
        && attr(tag, "media").is_none_or(|s| s.split(',').any(|m| {
            let m = m.trim();
            m.is_empty() || m.eq_ignore_ascii_case("screen") || m.eq_ignore_ascii_case("all")
        }))
}

fn dimension(tag: &Tag, axis: &str) -> Option<u32> {
    let value = attr(tag, axis)?.trim().to_ascii_lowercase();
    let number = value.strip_suffix("px").unwrap_or(&value).parse::<f32>().ok()?;
    number.is_finite().then_some(number as u32)
}

fn tiny(tag: &Tag) -> bool {
    attr(tag, "style").is_some_and(|css| css.split(';').any(|rule| {
        let Some((key, raw)) = rule.split_once(':') else { return false };
        let raw = raw.split('!').next().unwrap_or("").trim().to_ascii_lowercase();
        let size = raw.strip_suffix("px").unwrap_or(&raw).parse::<f32>().ok();
        match key.trim().to_ascii_lowercase().as_str() {
            "width" | "height" | "max-width" | "max-height" => size.is_some_and(|n| n <= 1.),
            "opacity" => size == Some(0.),
            _ => false,
        }
    }))
}

fn image_source(base: &Url, tag: &Tag) -> Option<String> {
    let src = same_origin(base, attr(tag, "src")?)?;
    let path = src.split('?').next()?.rsplit('/').next()?;
    if let Some((_, ext)) = path.rsplit_once('.')
        && !matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp")
    {
        return None;
    }
    Some(src)
}

impl Reader<'_> {
    pub(super) fn stylesheet(&mut self, tag: &Tag) {
        let Some(rel) = attr(tag, "rel") else { return };
        let has = |token| rel.split_ascii_whitespace().any(|s| s.eq_ignore_ascii_case(token));
        if self.sheets >= MAX_STYLESHEETS || !has("stylesheet") || has("alternate") || !screen(tag) {
            return;
        }
        let Some(url) = attr(tag, "href").and_then(|href| same_origin(self.base, href)) else { return };
        if !self.blocks.iter().any(|block| matches!(block, Block::Stylesheet(old) if old == &url)) {
            self.push(Block::Stylesheet(url));
            self.sheets += 1;
        }
    }

    pub(super) fn start_style(&mut self, tag: &Tag) {
        if screen(tag) && self.style_bytes < MAX_STYLE_BYTES {
            self.css = Some(String::new());
        }
    }

    pub(super) fn finish_style(&mut self) {
        if let Some(css) = self.css.take() && !css.trim().is_empty() {
            self.push(Block::Style(css));
        }
    }

    pub(super) fn image(&mut self, tag: &Tag) {
        let mut alt = String::new();
        append(&mut alt, attr(tag, "alt").unwrap_or(""), MAX_LABEL);
        alt.truncate(alt.trim_end().len());
        let width = dimension(tag, "width");
        let height = dimension(tag, "height");
        if width.is_some_and(|n| n <= 1) || height.is_some_and(|n| n <= 1) || tiny(tag) {
            return;
        }
        if self.images < MAX_IMAGES && let Some(url) = image_source(self.base, tag) {
            let link = self.anchor.as_ref().filter(|_| self.link_count < MAX_LINKS).map(|a| a.url.clone());
            if alt.is_empty() && let Some(anchor) = &self.anchor {
                alt = anchor.fallback.trim_end().to_owned();
            }
            let image = Block::Image {
                url, alt: alt.clone(), link,
                width: width.filter(|&n| n <= 4096), height: height.filter(|&n| n <= 4096),
            };
            let duplicate = self.blocks.contains(&image);
            if !duplicate {
                self.flush();
            }
            if duplicate || self.accepts(1, image.bytes()) {
                if let Some(a) = &mut self.anchor && self.link_count < MAX_LINKS {
                    a.image_alt = Some(alt);
                    if !duplicate { self.link_count += 1 }
                }
                if !duplicate {
                    self.push(image);
                    self.images += 1;
                }
                return;
            }
        }
        if let Some(link) = &mut self.anchor {
            if link.fallback.is_empty() {
                link.fallback = alt;
            }
        } else if !alt.is_empty() {
            let limit = self.text_limit();
            append(&mut self.text, " ", limit);
            append(&mut self.text, &alt, limit);
            append(&mut self.text, " ", limit);
            self.outside_link = true;
        }
    }
}
