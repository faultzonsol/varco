/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use style::counter_style::CounterStyle;
use style::selector_parser::PseudoElement;
use style::values::computed::Image;
use style::values::generics::counters::Content;

use crate::context::LayoutContext;
use crate::counter_styles::represent;
use crate::counters::list_item_value;
use crate::dom_traversal::{
    NodeAndStyleInfo, PseudoElementContentItem, generate_pseudo_element_content,
};
use crate::replaced::ReplacedContents;

/// <https://drafts.csswg.org/css-lists/#content-property>
pub(crate) fn make_marker<'dom>(
    context: &LayoutContext,
    info: &NodeAndStyleInfo<'dom>,
) -> Option<(NodeAndStyleInfo<'dom>, Vec<PseudoElementContentItem>)> {
    let marker_info =
        info.with_pseudo_element(context, PseudoElement::Marker)?;
    let style = &marker_info.style;
    let list_style = style.get_list();

    // https://drafts.csswg.org/css-lists/#marker-image
    let marker_image = || match &list_style.list_style_image {
        Image::Url(url) => Some(vec![
            PseudoElementContentItem::Replaced(ReplacedContents::from_image_url(
                marker_info.node,
                context,
                url,
            )?),
            PseudoElementContentItem::Text(" ".into()),
        ]),
        // XXX: Non-None image types unimplemented.
        Image::ImageSet(..) |
        Image::Gradient(..) |
        Image::Image(..) |
        Image::CrossFade(..) |
        Image::PaintWorklet(..) |
        Image::None => None,
        Image::LightDark(..) => unreachable!("light-dark() should be disabled"),
    };

    let content = match &marker_info.style.get_counters().content {
        Content::Items(_) => generate_pseudo_element_content(&marker_info, context),
        Content::None => return None,
        Content::Normal => marker_image().or_else(|| {
            // local patch: with its number, which was always 0.
            let list_style_type = &list_style.list_style_type.0;
            if matches!(list_style_type, CounterStyle::None) {
                return None;
            }
            if let CounterStyle::Name(name) = list_style_type {
                let bullet = match &*name.0 {
                    "circle" => Some(PseudoElement::ServoBulletCircle),
                    "disc" => Some(PseudoElement::ServoBulletDisc),
                    "square" => Some(PseudoElement::ServoBulletSquare),
                    _ => None,
                };
                if let Some(bullet) = bullet {
                    return Some(vec![PseudoElementContentItem::Bullet(bullet)]);
                }
            }
            let value = list_item_value(marker_info.node);
            Some(vec![PseudoElementContentItem::Text(
                represent(context, list_style_type, value).marker(),
            )])
        })?,
    };

    Some((marker_info, content))
}
