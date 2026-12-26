/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::collections::HashMap;
use std::sync::Arc;

use app_units::Au;
use fonts::{
    FallbackFontSelectionOptions, FontContext, FontDataAndIndex, FontDescriptor,
    FontFamilyDescriptor, FontSearchScope, FontTemplateRefMethods, fallback_font_families,
};
use icu_locale_core::subtags::Language;
use net_traits::image_cache::FontResolver;
use parking_lot::Mutex;
use resvg::usvg::{Font, FontFamily, FontStretch, FontStyle, fontdb};
use style::computed_values::font_optical_sizing::T as FontOpticalSizing;
use style::properties::longhands::font_variant_caps::computed_value::T as FontVariantCaps;
use style::values::computed::font::{
    FamilyName, FontFamilyNameSyntax, GenericFontFamily, SingleFontFamily,
};
use style::values::computed::{
    FontStyle as ServoFontStyle, FontSynthesis, FontWeight, FontWidth as ServoFontWidth,
};
use webrender_api::FontVariation;

/// Used to dynamically query fonts used in SVGs and insert them into the fontDB used when rasterizing.
#[derive(MallocSizeOf)]
pub struct SvgFontResolver {
    #[conditional_malloc_size_of]
    context: Arc<FontContext>,

    /// local patch: what was asked for when each font was given, by the address of
    /// its data and its index there: the other faces of the same families, that have other
    /// characters (`unicode-range`), come before the system's fonts.
    #[ignore_malloc_size_of = "small"]
    requests: Mutex<HashMap<(usize, u32), Vec<FontRequest>>>,
}

type FontRequest = (FontDescriptor, Vec<SingleFontFamily>);

impl SvgFontResolver {
    pub(crate) fn new(context: Arc<FontContext>) -> Self {
        Self {
            context,
            requests: Default::default(),
        }
    }

    /// Insert the font into the database.
    fn insert_into_database(
        &self,
        font: &Font,
        database: &mut Arc<fontdb::Database>,
    ) -> Option<fontdb::ID> {
        let font_descriptor = font_to_fontdescriptor(font);

        // local patch: the page's default font when it has none of
        // these, as in a browser; usvg would leave the text out.
        for family in font.families().iter().chain([&FontFamily::Serif]) {
            let family_descriptor = FontFamilyDescriptor::new(
                fontfamily_to_singlefontfamily(family),
                FontSearchScope::Any,
            );

            // local patch: of the faces of a family, the one with the space, as for
            // the "first available font" of CSS.
            let font_templates = self
                .context
                .matching_templates(&font_descriptor, &family_descriptor);
            let Some(font_template) = font_templates
                .iter()
                .find(|template| template.char_in_unicode_range(' '))
                .or(font_templates.first())
                .cloned()
            else {
                log::debug!(
                    "Cannot find matching font_template from font {font:?}, font-descriptor {font_descriptor:?}, family_descriptor: {family_descriptor:?} for this family {family:?}"
                );
                continue;
            };

            let Some(font_ref) = self.context.font(font_template, &font_descriptor) else {
                // local patch: it may be a font still to fetch.
                self.context.load_needed_web_fonts();
                continue;
            };

            let Ok(data_and_index) = font_ref.font_data_and_index() else {
                continue;
            };
            if let Some(id) = id_in_database(data_and_index, database) {
                let families = font.families().iter().map(fontfamily_to_singlefontfamily);
                let request = (font_descriptor, families.collect());
                let mut requests = self.requests.lock();
                let requests = requests.entry(data_address(data_and_index)).or_default();
                if !requests.contains(&request) {
                    requests.push(request);
                }
                return Some(id);
            }
        }

        None
    }

    /// local patch: a font with this character among the families that were asked
    /// for when the first of these fonts was given. Upstream had only the first face of a
    /// family: icons in its other files were missing.
    fn font_of_the_same_request(
        &self,
        character: char,
        excluded: &[fontdb::ID],
        database: &mut Arc<fontdb::Database>,
    ) -> Option<fontdb::ID> {
        let face = database.face(*excluded.first()?)?;
        let fontdb::Source::Binary(data) = &face.source else {
            return None;
        };
        let address = ((**data).as_ref().as_ptr() as usize, face.index);
        let requests = self.requests.lock().get(&address)?.clone();
        for (descriptor, families) in requests {
            for family in families {
                let family = FontFamilyDescriptor::new(family, FontSearchScope::Any);
                for template in self.context.matching_templates(&descriptor, &family) {
                    if !template.char_in_unicode_range(character) {
                        continue;
                    }
                    let Some(font) = self.context.font(template, &descriptor) else {
                        self.context.load_needed_web_fonts();
                        continue;
                    };
                    if !font.has_glyph_for(character) {
                        continue;
                    }
                    let Ok(data_and_index) = font.font_data_and_index() else {
                        continue;
                    };
                    match id_in_database(data_and_index, database) {
                        Some(id) if !excluded.contains(&id) => return Some(id),
                        _ => continue,
                    }
                }
            }
        }
        None
    }
}

fn data_address(font: &FontDataAndIndex) -> (usize, u32) {
    let data: &[u8] = font.data.as_ref();
    (data.as_ptr() as usize, font.index)
}

/// local patch: the ID of a font in this database, where it is put if
/// it was not there. Every SVG has a database of its own; upstream IDs were
/// kept from one to the next, and only the first SVG with a font had its text.
fn id_in_database(
    font: &FontDataAndIndex,
    database: &mut Arc<fontdb::Database>,
) -> Option<fontdb::ID> {
    let data: &[u8] = font.data.as_ref();
    let known = database.faces().find(|face| {
        face.index == font.index &&
            matches!(&face.source, fontdb::Source::Binary(source)
                if std::ptr::eq((**source).as_ref(), data))
    });
    if let Some(face) = known {
        return Some(face.id);
    }
    Arc::make_mut(database)
        .load_font_source(fontdb::Source::Binary(Arc::new(font.data.clone())))
        .get(font.index as usize)
        .copied()
}

fn font_to_fontdescriptor(font: &Font) -> FontDescriptor {
    let style = match font.style() {
        FontStyle::Normal => ServoFontStyle::normal(),
        FontStyle::Italic => ServoFontStyle::ITALIC,
        FontStyle::Oblique => ServoFontStyle::OBLIQUE,
    };

    let width = match font.stretch() {
        FontStretch::UltraCondensed => ServoFontWidth::ULTRA_CONDENSED,
        FontStretch::ExtraCondensed => ServoFontWidth::EXTRA_CONDENSED,
        FontStretch::Condensed => ServoFontWidth::CONDENSED,
        FontStretch::SemiCondensed => ServoFontWidth::SEMI_CONDENSED,
        FontStretch::Normal => ServoFontWidth::NORMAL,
        FontStretch::SemiExpanded => ServoFontWidth::SEMI_EXPANDED,
        FontStretch::Expanded => ServoFontWidth::EXPANDED,
        FontStretch::ExtraExpanded => ServoFontWidth::EXTRA_EXPANDED,
        FontStretch::UltraExpanded => ServoFontWidth::ULTRA_EXPANDED,
    };

    let variation_settings = font
        .variations()
        .iter()
        .map(|variation| FontVariation {
            tag: u32::from_be_bytes(variation.tag),
            value: variation.value,
        })
        .collect();

    FontDescriptor {
        weight: FontWeight::from_float(font.weight() as f32),
        width,
        style,
        variant: FontVariantCaps::Normal,
        pt_size: Au::from_px(16),
        variation_settings,
        synthesis_weight: FontSynthesis::Auto,
        optical_sizing: FontOpticalSizing::Auto,
    }
}

fn fallback_descriptor() -> FontDescriptor {
    FontDescriptor {
        weight: FontWeight::normal(),
        width: ServoFontWidth::hundred(),
        style: ServoFontStyle::normal(),
        variant: FontVariantCaps::Normal,
        pt_size: Au::from_px(16),
        variation_settings: vec![],
        synthesis_weight: FontSynthesis::Auto,
        optical_sizing: FontOpticalSizing::Auto,
    }
}

fn fontfamily_to_singlefontfamily(family: &FontFamily) -> SingleFontFamily {
    match family {
        FontFamily::Serif => SingleFontFamily::Generic(GenericFontFamily::Serif),
        FontFamily::SansSerif => SingleFontFamily::Generic(GenericFontFamily::SansSerif),
        FontFamily::Cursive => SingleFontFamily::Generic(GenericFontFamily::Cursive),
        FontFamily::Fantasy => SingleFontFamily::Generic(GenericFontFamily::Fantasy),
        FontFamily::Monospace => SingleFontFamily::Generic(GenericFontFamily::Monospace),
        FontFamily::Named(name) => SingleFontFamily::FamilyName(FamilyName {
            name: name.as_str().into(),
            syntax: FontFamilyNameSyntax::Quoted,
        }),
    }
}

impl FontResolver for SvgFontResolver {
    fn resolve(&self, font: &Font, database: &mut Arc<fontdb::Database>) -> Option<fontdb::ID> {
        self.insert_into_database(font, database)
    }

    fn resolve_fallback(
        &self,
        character: char,
        excluded: &[fontdb::ID],
        database: &mut Arc<fontdb::Database>,
    ) -> Option<fontdb::ID> {
        if let Some(id) = self.font_of_the_same_request(character, excluded, database) {
            return Some(id);
        }

        let fallback_options =
            FallbackFontSelectionOptions::new(character, None, Language::UNKNOWN);

        for family in fallback_font_families(fallback_options) {
            let family = FontFamilyDescriptor::new(
                SingleFontFamily::FamilyName(FamilyName {
                    name: family.into(),
                    syntax: FontFamilyNameSyntax::Quoted,
                }),
                FontSearchScope::Any,
            );
            let fallback_descriptor = fallback_descriptor();

            let font_templates = self
                .context
                .matching_templates(&fallback_descriptor, &family);

            for font_template in font_templates {
                let Some(font_ref) = self.context.font(font_template, &fallback_descriptor) else {
                    continue;
                };
                if !font_ref.has_glyph_for(character) {
                    continue;
                }

                let Ok(data_and_index) = font_ref.font_data_and_index() else {
                    continue;
                };

                match id_in_database(data_and_index, database) {
                    Some(id) if !excluded.contains(&id) => return Some(id),
                    _ => continue,
                }
            }
        }
        None
    }
}
