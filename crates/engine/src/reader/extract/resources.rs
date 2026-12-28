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

fn media(tag: &Tag) -> Option<String> {
    if attr(tag, "disabled").is_some() || attr(tag, "type")
        .is_some_and(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("text/css")) {
        return None;
    }
    let query = attr(tag, "media").unwrap_or("").trim();
    if query.is_empty() || query.split(',').map(str::trim).any(|s| {
        s.eq_ignore_ascii_case("screen") || s.eq_ignore_ascii_case("all")
    }) {
        return Some(String::new());
    }
    crate::native::supported_media(query).then(|| query.to_owned())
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
        if self.sheets >= MAX_STYLESHEETS || !has("stylesheet") || has("alternate") {
            return;
        }
        let Some(media) = media(tag) else { return };
        let Some(url) = attr(tag, "href").and_then(|href| same_origin(self.base, href)) else { return };
        let block = Block::Stylesheet { url, media };
        if !self.blocks.contains(&block) {
            self.push(block);
            self.sheets += 1;
        }
    }

    pub(super) fn start_style(&mut self, tag: &Tag) {
        if self.style_bytes < MAX_STYLE_BYTES && let Some(media) = media(tag) {
            self.css = Some((String::new(), media));
        }
    }

    pub(super) fn finish_style(&mut self) {
        if let Some((css, media)) = self.css.take() && !css.trim().is_empty() {
            self.push(Block::Style { css, media });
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
            let mut image = Block::Image {
                url, alt: alt.clone(), link,
                width: width.filter(|&n| n <= 4096), height: height.filter(|&n| n <= 4096),
            };
            let duplicate = self.blocks.contains(&image);
            if !duplicate {
                if let Some(a) = &self.anchor && self.text[a.start..].trim() == alt {
                    self.text.truncate(a.start);
                }
                self.flush();
                if self.link_count == MAX_LINKS && let Block::Image { link, .. } = &mut image {
                    *link = None;
                }
            }
            if duplicate || self.accepts(1, image.bytes()) {
                if let Some(a) = &mut self.anchor {
                    a.image_alt = Some(alt);
                }
                if !duplicate {
                    if matches!(image, Block::Image { link: Some(_), .. }) { self.link_count += 1 }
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
