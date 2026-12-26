/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A struct to encapsulate all the style fixups and flags propagations
//! a computed style needs in order for it to adhere to the CSS spec.

use crate::computed_value_flags::ComputedValueFlags;
use crate::dom::TElement;
use crate::logical_geometry::PhysicalSide;
#[cfg(feature = "gecko")]
use crate::properties::LonghandId;
use crate::properties::longhands::display::computed_value::T as Display;
use crate::properties::longhands::float::computed_value::T as Float;
use crate::properties::longhands::position::computed_value::T as Position;
#[cfg(feature = "gecko")]
use crate::properties::longhands::{
    contain::computed_value::T as Contain, container_type::computed_value::T as ContainerType,
    content_visibility::computed_value::T as ContentVisibility,
};
use crate::properties::{ComputedValues, LonghandIdSet, StyleBuilder};
use crate::values::computed::position::{
    PositionTryFallbacksTryTactic, PositionTryFallbacksTryTacticKeyword, TryTacticAdjustment,
};
use crate::values::specified::align::AlignFlags;

/// A struct that implements all the adjustment methods.
///
/// NOTE(emilio): If new adjustments are introduced that depend on reset
/// properties of the parent, you may need tweaking the
/// `ChildCascadeRequirement` code in `matching.rs`.
///
/// NOTE(emilio): Also, if new adjustments are introduced that break the
/// following invariant:
///
///   Given same tag name, namespace, rules and parent style, two elements would
///   end up with exactly the same style.
///
/// Then you need to adjust the lookup_by_rules conditions in the sharing cache.
pub struct StyleAdjuster<'a, 'b: 'a> {
    style: &'a mut StyleBuilder<'b>,
}

fn is_topmost_svg_svg_element<E>(e: E) -> bool
where
    E: TElement,
{
    debug_assert!(e.is_svg_element());
    if e.local_name() != &*atom!("svg") {
        return false;
    }

    let parent = match e.traversal_parent() {
        Some(n) => n,
        None => return true,
    };

    if !parent.is_svg_element() {
        return true;
    }

    parent.local_name() == &*atom!("foreignObject")
}

// https://drafts.csswg.org/css-display/#unbox
fn is_effective_display_none_for_display_contents<E>(element: E) -> bool
where
    E: TElement,
{
    use crate::Atom;

    const SPECIAL_HTML_ELEMENTS: [Atom; 16] = [
        atom!("br"),
        atom!("wbr"),
        atom!("meter"),
        atom!("progress"),
        atom!("canvas"),
        atom!("embed"),
        atom!("object"),
        atom!("audio"),
        atom!("iframe"),
        atom!("img"),
        atom!("video"),
        atom!("frame"),
        atom!("frameset"),
        atom!("input"),
        atom!("textarea"),
        atom!("select"),
    ];

    // https://drafts.csswg.org/css-display/#unbox-svg
    //
    // There's a note about "Unknown elements", but there's not a good way to
    // know what that means, or to get that information from here, and no other
    // UA implements this either.
    const SPECIAL_SVG_ELEMENTS: [Atom; 6] = [
        atom!("svg"),
        atom!("a"),
        atom!("g"),
        atom!("use"),
        atom!("tspan"),
        atom!("textPath"),
    ];

    // https://drafts.csswg.org/css-display/#unbox-html
    if element.is_html_element() {
        let local_name = element.local_name();
        return SPECIAL_HTML_ELEMENTS
            .iter()
            .any(|name| &**name == local_name);
    }

    // https://drafts.csswg.org/css-display/#unbox-svg
    if element.is_svg_element() {
        if is_topmost_svg_svg_element(element) {
            return true;
        }
        let local_name = element.local_name();
        return !SPECIAL_SVG_ELEMENTS
            .iter()
            .any(|name| &**name == local_name);
    }

    // https://drafts.csswg.org/css-display/#unbox-mathml
    if element.is_mathml_element() {
        return true;
    }

    false
}

impl<'a, 'b: 'a> StyleAdjuster<'a, 'b> {
    /// Trivially constructs a new StyleAdjuster.
    #[inline]
    pub fn new(style: &'a mut StyleBuilder<'b>) -> Self {
        StyleAdjuster { style }
    }

    /// <https://fullscreen.spec.whatwg.org/#new-stacking-layer>
    ///
    ///    Any position value other than 'absolute' and 'fixed' are
    ///    computed to 'absolute' if the element is in a top layer.
    ///
    fn adjust_for_top_layer(&mut self) {
        if !self.style.in_top_layer() {
            return;
        }
        if !self.style.is_absolutely_positioned() {
            self.style.mutate_box().set_position(Position::Absolute);
        }
        if self.style.get_box().get_display().is_contents() {
            self.style.mutate_box().set_display(Display::Block);
        }
    }

    /// -webkit-box with line-clamp and vertical orientation gets turned into
    /// flow-root at computed-value time.
    ///
    /// This makes the element not be a flex container, with all that it
    /// implies, but it should be safe. It matches blink, see
    /// https://bugzilla.mozilla.org/show_bug.cgi?id=1786147#c10
    #[cfg(feature = "gecko")]
    fn adjust_for_webkit_line_clamp(&mut self) {
        use crate::properties::longhands::_moz_box_orient::computed_value::T as BoxOrient;
        use crate::values::specified::box_::{DisplayInside, DisplayOutside};
        let box_style = self.style.get_box();
        let line_clamp = box_style.get_line_clamp();
        if line_clamp.is_none() {
            return;
        }

        let disp = *box_style.get_display();
        if disp.inside() != DisplayInside::WebkitBox
            || *self.style.get_xul().get__moz_box_orient() != BoxOrient::Vertical
        {
            return;
        }
        let new_display = if disp.outside() == DisplayOutside::Block {
            Display::FlowRoot
        } else {
            debug_assert_eq!(disp.outside(), DisplayOutside::Inline);
            Display::InlineBlock
        };
        self.style
            .mutate_box()
            .set_adjusted_display(new_display, false);
    }

    /// local patch: the same for Servo, which has neither the old
    /// flexbox nor `-webkit-box-orient`: every `-webkit-box` is a flow-root,
    /// its one use on today's pages, and `-webkit-line-clamp` counts only on one.
    #[cfg(feature = "servo")]
    fn adjust_for_webkit_line_clamp(&mut self) {
        use crate::values::specified::box_::{DisplayInside, DisplayOutside};
        let disp = *self.style.get_box().get_display();
        if disp.inside() != DisplayInside::WebkitBox {
            if self.style.get_box().get_line_clamp().webkit_legacy {
                let none = crate::values::computed::LineClamp::none();
                self.style.mutate_box().set_line_clamp(none);
            }
            return;
        }
        let new_display = if disp.outside() == DisplayOutside::Inline {
            Display::InlineBlock
        } else {
            Display::FlowRoot
        };
        self.style
            .mutate_box()
            .set_adjusted_display(new_display, false);
    }

    /// CSS 2.1 section 9.7:
    ///
    ///    If 'position' has the value 'absolute' or 'fixed', [...] the computed
    ///    value of 'float' is 'none'.
    ///
    fn adjust_for_position(&mut self) {
        if self.style.is_absolutely_positioned() && self.style.is_floating() {
            self.style.mutate_box().set_float(Float::None);
        }
    }

    /// Whether we should skip any item-based display property blockification on
    /// this element.
    fn skip_item_display_fixup<E>(&self, element: Option<E>) -> bool
    where
        E: TElement,
    {
        if let Some(pseudo) = self.style.pseudo {
            return pseudo.skip_item_display_fixup();
        }

        element.is_some_and(|e| e.skip_item_display_fixup())
    }

    /// Apply the blockification rules based on the table in CSS 2.2 section 9.7.
    /// <https://drafts.csswg.org/css2/visuren.html#dis-pos-flo>
    /// A ::marker pseudo-element with 'list-style-position:outside' needs to
    /// have its 'display' blockified, unless the ::marker is for an inline
    /// list-item (for which 'list-style-position:outside' behaves as 'inside').
    /// https://drafts.csswg.org/css-lists-3/#list-style-position-property
    fn blockify_if_necessary<E>(&mut self, layout_parent_style: &ComputedValues, element: Option<E>)
    where
        E: TElement,
    {
        let mut blockify = false;
        macro_rules! blockify_if {
            ($if_what:expr) => {
                if !blockify {
                    blockify = $if_what;
                }
            };
        }

        blockify_if!(self.style.is_root_element);
        if !self.skip_item_display_fixup(element) {
            let parent_display = *layout_parent_style.get_box().get_display();
            blockify_if!(parent_display.is_item_container());
        }

        let is_item_or_root = blockify;

        blockify_if!(self.style.is_floating());
        blockify_if!(self.style.is_absolutely_positioned());

        if !blockify {
            return;
        }

        let display = *self.style.get_box().get_display();
        let blockified_display = display.equivalent_block_display(self.style.is_root_element);
        if display != blockified_display {
            self.style
                .mutate_box()
                .set_adjusted_display(blockified_display, is_item_or_root);
        }
    }

    /// Compute a few common flags for both text and element's style.
    fn set_bits(&mut self) {
        let box_style = self.style.get_box();
        let display = *box_style.get_display();

        if !display.is_contents() {
            if !self.style.get_text().get_text_decoration_line().is_empty() {
                self.style
                    .add_flags(ComputedValueFlags::HAS_TEXT_DECORATION_LINES);
            }

            if *self.style.get_effects().get_opacity() == 0. {
                self.style
                    .add_flags(ComputedValueFlags::IS_IN_OPACITY_ZERO_SUBTREE);
            }
        } else if self
            .style
            .get_parent_box()
            .get_display()
            .is_item_container()
            || self
                .style
                .get_parent_flags()
                .contains(ComputedValueFlags::DISPLAY_CONTENTS_IN_ITEM_CONTAINER)
        {
            self.style
                .add_flags(ComputedValueFlags::DISPLAY_CONTENTS_IN_ITEM_CONTAINER);
        }

        if self.style.pseudo.is_some_and(|p| p.is_first_line()) {
            self.style
                .add_flags(ComputedValueFlags::IS_IN_FIRST_LINE_SUBTREE);
        }

        if self.style.is_root_element {
            self.style
                .add_flags(ComputedValueFlags::IS_ROOT_ELEMENT_STYLE);
        }

        #[cfg(feature = "gecko")]
        if box_style
            .get_effective_containment()
            .contains(Contain::STYLE)
        {
            self.style
                .add_flags(ComputedValueFlags::SELF_OR_ANCESTOR_HAS_CONTAIN_STYLE);
        }

        if box_style.get_container_type().is_size_container_type() {
            self.style
                .add_flags(ComputedValueFlags::SELF_OR_ANCESTOR_HAS_SIZE_CONTAINER_TYPE);
        }
    }

    /// Adjust the style for text style.
    ///
    /// The adjustments here are a subset of the adjustments generally, because
    /// text only inherits properties.
    ///
    /// Note that this, for Gecko, comes through Servo_ComputedValues_Inherit.
    #[cfg(feature = "gecko")]
    pub fn adjust_for_text(&mut self) {
        debug_assert!(!self.style.is_root_element);
        self.adjust_for_text_combine_upright();
        self.adjust_for_text_in_ruby();
        self.set_bits();
    }

    /// Change writing mode of the text frame for text-combine-upright.
    ///
    /// It is safe to look at our own style because we are looking at inherited
    /// properties, and text is just plain inheritance.
    ///
    /// TODO(emilio): we should (Gecko too) revise these adjustments in presence
    /// of display: contents.
    ///
    /// FIXME(emilio): How does this play with logical properties? Doesn't
    /// mutating writing-mode change the potential physical sides chosen?
    #[cfg(feature = "gecko")]
    fn adjust_for_text_combine_upright(&mut self) {
        use crate::computed_values::text_combine_upright::T as TextCombineUpright;
        use crate::computed_values::writing_mode::T as WritingMode;
        use crate::logical_geometry;

        let writing_mode = *self.style.get_inherited_box().get_writing_mode();
        let text_combine_upright = *self.style.get_inherited_text().get_text_combine_upright();

        if matches!(
            writing_mode,
            WritingMode::VerticalRl | WritingMode::VerticalLr
        ) && text_combine_upright == TextCombineUpright::All
        {
            self.style.add_flags(ComputedValueFlags::IS_TEXT_COMBINED);
            self.style
                .mutate_inherited_box()
                .set_writing_mode(WritingMode::HorizontalTb);
            self.style.writing_mode =
                logical_geometry::WritingMode::new(self.style.get_inherited_box());
        }
    }

    /// Unconditionally propagates the line break suppression flag to text, and
    /// additionally it applies it if it is in any ruby box.
    ///
    /// This is necessary because its parent may not itself have the flag set
    /// (e.g. ruby or ruby containers), thus we may not inherit the flag from
    /// them.
    #[cfg(feature = "gecko")]
    fn adjust_for_text_in_ruby(&mut self) {
        let parent_display = *self.style.get_parent_box().get_display();
        if parent_display.is_ruby_type()
            || self
                .style
                .get_parent_flags()
                .contains(ComputedValueFlags::SHOULD_SUPPRESS_LINEBREAK)
        {
            self.style
                .add_flags(ComputedValueFlags::SHOULD_SUPPRESS_LINEBREAK);
        }
    }

    /// <https://drafts.csswg.org/css-writing-modes-3/#block-flow:>
    ///
    ///    If a box has a different writing-mode value than its containing
    ///    block:
    ///
    ///        - If the box has a specified display of inline, its display
    ///          computes to inline-block. [CSS21]
    ///
    /// This matches the adjustment that Gecko does, not exactly following
    /// the spec. See also:
    ///
    /// <https://lists.w3.org/Archives/Public/www-style/2017Mar/0045.html>
    /// <https://github.com/servo/servo/issues/15754>
    fn adjust_for_writing_mode(&mut self, layout_parent_style: &ComputedValues) {
        let our_writing_mode = *self.style.get_inherited_box().get_writing_mode();
        let parent_writing_mode = *layout_parent_style.get_inherited_box().get_writing_mode();

        if our_writing_mode != parent_writing_mode
            && *self.style.get_box().get_display() == Display::Inline
        {
            // TODO(emilio): Figure out if we can just set the adjusted display
            // on Gecko too and unify this code path.
            if cfg!(feature = "servo") {
                self.style
                    .mutate_box()
                    .set_adjusted_display(Display::InlineBlock, false);
            } else {
                self.style.mutate_box().set_display(Display::InlineBlock);
            }
        }
    }

    /// CSS overflow-x and overflow-y require some fixup as well in some cases.
    /// https://drafts.csswg.org/css-overflow-3/#overflow-properties
    /// "Computed value: as specified, except with `visible`/`clip` computing to
    /// `auto`/`hidden` (respectively) if one of `overflow-x` or `overflow-y` is
    /// neither `visible` nor `clip`."
    fn adjust_for_overflow(&mut self) {
        let overflow_x = *self.style.get_box().get_overflow_x();
        let overflow_y = *self.style.get_box().get_overflow_y();
        if overflow_x == overflow_y {
            return; // optimization for the common case
        }

        if overflow_x.is_scrollable() != overflow_y.is_scrollable() {
            let box_style = self.style.mutate_box();
            box_style.set_overflow_x(overflow_x.to_scrollable());
            box_style.set_overflow_y(overflow_y.to_scrollable());
        }
    }

    #[cfg(feature = "gecko")]
    fn adjust_for_contain(&mut self) {
        let box_style = self.style.get_box();
        let container_type = *box_style.get_container_type();
        let content_visibility = *box_style.get_content_visibility();
        if !container_type.is_size_container_type()
            && content_visibility == ContentVisibility::Visible
        {
            debug_assert_eq!(
                box_style.get_contain(),
                box_style.get_effective_containment()
            );
            return;
        }
        let old_contain = *box_style.get_contain();
        let mut new_contain = old_contain;
        match content_visibility {
            ContentVisibility::Visible => {},
            // `content-visibility:auto` also applies size containment when content
            // is not relevant (and therefore skipped). This is checked in
            // nsIFrame::GetContainSizeAxes.
            ContentVisibility::Auto => {
                new_contain.insert(Contain::LAYOUT | Contain::PAINT | Contain::STYLE)
            },
            ContentVisibility::Hidden => new_contain
                .insert(Contain::LAYOUT | Contain::PAINT | Contain::SIZE | Contain::STYLE),
        }
        if container_type.intersects(ContainerType::INLINE_SIZE) {
            // https://drafts.csswg.org/css-contain-3/#valdef-container-type-inline-size:
            //     Applies layout containment, style containment, and inline-size
            //     containment to the principal box.
            new_contain.insert(Contain::STYLE | Contain::INLINE_SIZE);
        } else if container_type.intersects(ContainerType::SIZE) {
            // https://drafts.csswg.org/css-contain-3/#valdef-container-type-size:
            //     Applies layout containment, style containment, and size
            //     containment to the principal box.
            new_contain.insert(Contain::STYLE | Contain::SIZE);
        }
        if new_contain == old_contain {
            debug_assert_eq!(
                box_style.get_contain(),
                box_style.get_effective_containment()
            );
            return;
        }
        self.style
            .mutate_box()
            .set_effective_containment(new_contain);
    }

    /// content-visibility: auto should force contain-intrinsic-size to gain
    /// an auto value
    ///
    /// <https://github.com/w3c/csswg-drafts/issues/8407>
    #[cfg(feature = "gecko")]
    fn adjust_for_contain_intrinsic_size(&mut self) {
        let content_visibility = *self.style.get_box().get_content_visibility();
        if content_visibility != ContentVisibility::Auto {
            return;
        }

        let pos = self.style.get_position();
        let new_width = pos.get_contain_intrinsic_width().add_auto_if_needed();
        let new_height = pos.get_contain_intrinsic_height().add_auto_if_needed();
        if new_width.is_none() && new_height.is_none() {
            return;
        }

        let pos = self.style.mutate_position();
        if let Some(width) = new_width {
            pos.set_contain_intrinsic_width(width);
        }
        if let Some(height) = new_height {
            pos.set_contain_intrinsic_height(height);
        }
    }

    /// Handles the relevant sections in:
    ///
    /// https://drafts.csswg.org/css-display/#unbox-html
    ///
    /// And forbidding display: contents in pseudo-elements, at least for now.
    fn adjust_for_prohibited_display_contents<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        if *self.style.get_box().get_display() != Display::Contents {
            return;
        }

        // FIXME(emilio): ::before and ::after should support display: contents, see bug 1418138.
        #[cfg(feature = "gecko")]
        if self.style.pseudo.is_some_and(|p| !p.is_element_backed()) {
            self.style.mutate_box().set_display(Display::Inline);
            return;
        }

        let element = match element {
            Some(e) => e,
            None => return,
        };

        if is_effective_display_none_for_display_contents(element) {
            self.style.mutate_box().set_display(Display::None);
        }
    }

    /// <textarea>'s editor root needs to inherit the overflow value from its
    /// parent, but we need to make sure it's still scrollable.
    #[cfg(feature = "gecko")]
    fn adjust_for_text_control_editing_root(&mut self) {
        use crate::properties::longhands::white_space_collapse::computed_value::T as WhiteSpaceCollapse;
        use crate::selector_parser::PseudoElement;

        if self.style.pseudo != Some(&PseudoElement::MozTextControlEditingRoot) {
            return;
        }

        let old_collapse = *self.style.get_inherited_text().get_white_space_collapse();
        let new_collapse = match old_collapse {
            WhiteSpaceCollapse::Preserve | WhiteSpaceCollapse::BreakSpaces => old_collapse,
            WhiteSpaceCollapse::Collapse
            | WhiteSpaceCollapse::PreserveSpaces
            | WhiteSpaceCollapse::PreserveBreaks => WhiteSpaceCollapse::Preserve,
        };
        if new_collapse != old_collapse {
            self.style
                .mutate_inherited_text()
                .set_white_space_collapse(new_collapse);
        }
    }

    /// If a <fieldset> has grid/flex display type, we need to inherit
    /// this type into its ::-moz-fieldset-content anonymous box.
    #[cfg(feature = "gecko")]
    fn adjust_for_fieldset_content(&mut self) {
        use crate::selector_parser::PseudoElement;
        if self.style.pseudo != Some(&PseudoElement::MozFieldsetContent) {
            return;
        }
        let parent_display = *self.style.get_parent_box().get_display();
        debug_assert!(
            !parent_display.is_contents(),
            "How did we create a fieldset-content box with display: contents?"
        );
        let new_display = match parent_display {
            Display::Flex | Display::InlineFlex => Some(Display::Flex),
            Display::Grid | Display::InlineGrid => Some(Display::Grid),
            _ => None,
        };
        if let Some(new_display) = new_display {
            self.style.mutate_box().set_display(new_display);
        }
    }

    /// -moz-center, -moz-left and -moz-right are used for HTML's alignment.
    ///
    /// This is covering the <div align="right"><table>...</table></div> case.
    ///
    /// In this case, we don't want to inherit the text alignment into the
    /// table.
    fn adjust_for_table_text_align(&mut self) {
        use crate::properties::longhands::text_align::computed_value::T as TextAlign;
        if *self.style.get_box().get_display() != Display::Table {
            return;
        }

        match *self.style.get_inherited_text().get_text_align() {
            TextAlign::MozLeft | TextAlign::MozCenter | TextAlign::MozRight => {},
            _ => return,
        }

        self.style
            .mutate_inherited_text()
            .set_text_align(TextAlign::Start)
    }

    #[cfg(feature = "gecko")]
    fn should_suppress_linebreak<E>(&self, element: Option<E>) -> bool
    where
        E: TElement,
    {
        let self_box = self.style.get_box();
        // Line break suppression should only be propagated to in-flow children.
        if !self_box.get_display().is_contents()
            && (self_box.get_float().is_floating()
                || self_box.get_position().is_absolutely_positioned())
        {
            return false;
        }
        let parent_display = *self.style.get_parent_box().get_display();
        if self
            .style
            .get_parent_flags()
            .contains(ComputedValueFlags::SHOULD_SUPPRESS_LINEBREAK)
        {
            // Line break suppression is propagated to any children of
            // line participants, and across display: contents boundaries.
            if parent_display.is_line_participant() || parent_display.is_contents() {
                return true;
            }
        }
        match *self_box.get_display() {
            // Ruby base and text are always non-breakable.
            Display::RubyBase | Display::RubyText => true,
            // Ruby base container and text container are breakable.
            // Non-HTML elements may not form ruby base / text container because
            // they may not respect ruby-internal display values, so we can't
            // make them escaped from line break suppression.
            // Note that, when certain HTML tags, e.g. form controls, have ruby
            // level container display type, they could also escape from the
            // line break suppression flag while they shouldn't. However, it is
            // generally fine as far as they can't break the line inside them.
            Display::RubyBaseContainer | Display::RubyTextContainer
                if element.is_none_or(|e| e.is_html_element()) =>
            {
                false
            },
            // Anything else is non-breakable if and only if its layout parent
            // has a ruby display type, because any of the ruby boxes can be
            // anonymous.
            _ => parent_display.is_ruby_type(),
        }
    }

    /// Do ruby-related style adjustments, which include:
    /// * propagate the line break suppression flag,
    /// * inlinify block descendants,
    /// * suppress border and padding for ruby level containers,
    /// * correct unicode-bidi.
    #[cfg(feature = "gecko")]
    fn adjust_for_ruby<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        use crate::properties::longhands::unicode_bidi::computed_value::T as UnicodeBidi;

        let self_display = *self.style.get_box().get_display();
        // Check whether line break should be suppressed for this element.
        if self.should_suppress_linebreak(element) {
            self.style
                .add_flags(ComputedValueFlags::SHOULD_SUPPRESS_LINEBREAK);
            // Inlinify the display type if allowed.
            if !self.skip_item_display_fixup(element) {
                let inline_display = self_display.inlinify();
                if self_display != inline_display {
                    self.style
                        .mutate_box()
                        .set_adjusted_display(inline_display, false);
                }
            }
        }
        // Suppress border and padding for ruby level containers.
        // This is actually not part of the spec. It is currently unspecified
        // how border and padding should be handled for ruby level container,
        // and suppressing them here make it easier for layout to handle.
        if self_display.is_ruby_level_container() {
            self.style.reset_border_struct();
            self.style.reset_padding_struct();
        }

        // Force bidi isolation on all internal ruby boxes and ruby container
        // per spec https://drafts.csswg.org/css-ruby-1/#bidi
        if self_display.is_ruby_type() {
            let new_value = match *self.style.get_text().get_unicode_bidi() {
                UnicodeBidi::Normal | UnicodeBidi::Embed => Some(UnicodeBidi::Isolate),
                UnicodeBidi::BidiOverride => Some(UnicodeBidi::IsolateOverride),
                _ => None,
            };
            if let Some(new_value) = new_value {
                self.style.mutate_text().set_unicode_bidi(new_value);
            }
        }
    }

    fn enforce_link_underline(&mut self) {
        use crate::values::computed::{Color, TextDecorationLine, TextDecorationStyle};

        let text_style = self.style.get_text();
        let old_line = *text_style.get_text_decoration_line();
        let needs_adjustment = !old_line.intersects(TextDecorationLine::UNDERLINE)
            || text_style.get_text_decoration_style() != &TextDecorationStyle::Solid
            || text_style.get_text_decoration_color() != &Color::CurrentColor;
        if !needs_adjustment {
            return;
        }

        let text_style = self.style.mutate_text();
        // Preserve any existing flags that could be mixed with underline.
        let new_line = (old_line & TextDecorationLine::MIXED_FLAGS) | TextDecorationLine::UNDERLINE;
        text_style.set_text_decoration_line(new_line);
        text_style.set_text_decoration_color(Color::CurrentColor);
        text_style.set_text_decoration_style(TextDecorationStyle::Solid);
    }

    /// Sets or unset the RELEVANT_LINK_VISITED flag if we're a link (note that it's otherwise
    /// propagated via flag inheritance), and enforces underlines if configured to do so.
    fn adjust_for_links<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        if !self.style.has_visited_style() {
            // Not inside a link.
            return;
        }

        let is_link_element = self.style.pseudo.is_none() && element.is_some_and(|e| e.is_link());
        if !is_link_element {
            return;
        }

        if crate::pref!("layout.css.always_underline_links") {
            self.enforce_link_underline();
        }

        if element.unwrap().is_visited_link() {
            self.style
                .add_flags(ComputedValueFlags::IS_RELEVANT_LINK_VISITED);
        } else {
            // Need to remove to handle unvisited link inside visited.
            self.style
                .remove_flags(ComputedValueFlags::IS_RELEVANT_LINK_VISITED);
        }
    }

    /// Resolves "justify-items: legacy" based on the inherited style if needed
    /// to comply with:
    ///
    /// <https://drafts.csswg.org/css-align/#valdef-justify-items-legacy>
    fn adjust_for_justify_items(&mut self) {
        use crate::values::specified::align;
        let justify_items = *self.style.get_position().get_justify_items();
        if justify_items.specified != align::JustifyItems::legacy() {
            return;
        }

        let parent_justify_items = *self.style.get_parent_position().get_justify_items();

        if !parent_justify_items.computed.contains(AlignFlags::LEGACY) {
            return;
        }

        if parent_justify_items.computed == justify_items.computed {
            return;
        }

        self.style
            .mutate_position()
            .set_computed_justify_items(parent_justify_items.computed);
    }

    /// If '-webkit-appearance' is 'menulist' on a <select> element then
    /// the computed value of 'line-height' is 'normal'.
    ///
    /// https://github.com/w3c/csswg-drafts/issues/3257
    fn adjust_for_appearance<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        use crate::properties::longhands::appearance::computed_value::T as Appearance;
        use crate::properties::longhands::line_height::computed_value::T as LineHeight;

        let box_ = self.style.get_box();
        let appearance = match *box_.get_appearance() {
            Appearance::Auto => *box_.get__moz_default_appearance(),
            a => a,
        };

        if appearance == Appearance::Menulist {
            if *self.style.get_font().get_line_height() == LineHeight::normal() {
                return;
            }
            if self.style.pseudo.is_some() {
                return;
            }
            let is_html_select_element =
                element.is_some_and(|e| e.is_html_element() && e.local_name() == &*atom!("select"));
            if !is_html_select_element {
                return;
            }
            self.style
                .mutate_font()
                .set_line_height(LineHeight::normal());
        }
    }

    /// local patch: a menu that the page draws itself (`appearance: none`) has no
    /// arrow of ours, nor room for it. The arrow inherits the menu's `appearance` (servo.css).
    /// The same for the arrows of a number field, also with `appearance: textfield`.
    #[cfg(feature = "servo")]
    fn adjust_for_control_arrows(&mut self) {
        use crate::selector_parser::PseudoElement;
        use crate::values::computed::Appearance;

        let appearance = self.style.get_box().appearance;
        let is_away = match self.style.pseudo {
            Some(PseudoElement::ServoSelectArrow) => appearance == Appearance::None,
            Some(PseudoElement::ServoNumberArrows) => {
                matches!(appearance, Appearance::None | Appearance::Textfield)
            },
            _ => false,
        };
        if is_away {
            self.style.mutate_box().set_display(Display::None);
        }
    }

    /// local patch: the page's `accent-color` as Firefox uses it on the controls that
    /// the engine draws: the color itself, the one of the thin edge around it, and the one of
    /// the mark over it. `None` where the page leaves the browser's own.
    #[cfg(feature = "servo")]
    fn accent_colors(&self) -> Option<[crate::color::AbsoluteColor; 3]> {
        use crate::color::AbsoluteColor;
        use crate::values::generics::color::ColorOrAuto;

        /// What this makes of the color's luminance is done to its channels, as in Firefox's
        /// `RelativeLuminanceUtils`.
        fn with_contrast(linear: [f32; 3], factor: f32) -> AbsoluteColor {
            let [red, green, blue] = linear.map(|channel| {
                let channel = ((channel + 0.05) * factor - 0.05).clamp(0.0, 1.0);
                let channel = if channel <= 0.0031308 {
                    channel * 12.92
                } else {
                    1.055 * channel.powf(1.0 / 2.4) - 0.055
                };
                (channel * 255.0).round() as u8
            });
            AbsoluteColor::srgb_legacy(red, green, blue, 1.0)
        }

        let ColorOrAuto::Color(color) = &self.style.get_inherited_ui().accent_color else {
            return None;
        };
        let color = color
            .resolve_to_absolute(&self.style.get_inherited_text().color)
            .into_srgb_legacy();
        // Firefox puts one that lets something through over white, on a dark page too.
        let [red, green, blue, alpha] = *color.raw_components();
        let channels = [red, green, blue].map(|channel| channel * alpha + 1.0 - alpha);
        let linear = channels.map(|channel| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        let luminance = 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];

        let [red, green, blue] = channels.map(|channel| (channel * 255.0).round() as u8);
        let edge = if luminance < 0.18 { luminance / 0.68 } else { luminance * 0.68 };
        let mark = if 1.05 / (luminance + 0.05) >= 2.4 {
            AbsoluteColor::WHITE
        } else {
            with_contrast(linear, 1.0 / 6.0)
        };
        Some([
            AbsoluteColor::srgb_legacy(red, green, blue, 1.0),
            with_contrast(linear, (edge + 0.05) / (luminance + 0.05)),
            mark,
        ])
    }

    /// local patch: the `accent-color` of a checkbox or radio button: what servo.css
    /// paints in its blue takes the page's color, and the white of the mark follows it.
    #[cfg(feature = "servo")]
    fn adjust_for_accent_color<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        use crate::color::AbsoluteColor;
        use crate::selector_parser::PseudoElement;
        use crate::values::computed::Color;
        use dom::ElementState;

        if !matches!(
            self.style.pseudo,
            Some(&PseudoElement::Before) | Some(&PseudoElement::After)
        ) || self
            .style
            .flags()
            .contains(ComputedValueFlags::HAS_AUTHOR_OR_USER_SPECIFIED_BORDER_BACKGROUND)
            || !element.is_some_and(|element| {
                element.is_html_element() &&
                    element.local_name() == &*web_atoms::local_name!("input") &&
                    !element.state().contains(ElementState::DISABLED)
            })
        {
            return;
        }
        let Some([accent, _, mark]) = self.accent_colors() else {
            return;
        };

        let blue = Color::Absolute(AbsoluteColor::srgb_legacy(0, 97, 224, 1.0));
        if matches!(self.style.pseudo, Some(&PseudoElement::Before)) {
            if self.style.get_border().border_top_color != blue {
                // Not checked.
                return;
            }
            let border = self.style.mutate_border();
            border.set_border_top_color(Color::Absolute(accent));
            border.set_border_right_color(Color::Absolute(accent));
            border.set_border_bottom_color(Color::Absolute(accent));
            border.set_border_left_color(Color::Absolute(accent));
        }
        let background = &self.style.get_background().background_color;
        let color = if *background == blue {
            accent
        } else if *background == Color::Absolute(AbsoluteColor::srgb_legacy(255, 255, 255, 1.0)) {
            mark
        } else {
            return;
        };
        self.style
            .mutate_background()
            .set_background_color(Color::Absolute(color));
    }

    /// local patch: the parts of a slider, drawn as in Firefox while the page says
    /// nothing about their border or background; servo.css has what they are otherwise. They
    /// inherit `appearance` from the slider, which a page that styles them sets to `none`.
    #[cfg(feature = "servo")]
    fn adjust_for_slider_parts(&mut self) {
        use crate::color::AbsoluteColor;
        use crate::selector_parser::PseudoElement;
        use crate::values::computed::effects::{BoxShadow, SimpleShadow};
        use crate::values::computed::{
            Appearance, BorderCornerRadius, BorderSideWidth, BorderStyle, BoxSizing, Color, Length,
            LengthPercentage, Margin, NonNegativeLength, Percentage, Size,
        };
        use crate::values::generics::NonNegative;
        use app_units::Au;

        let (is_thumb, is_fill) = match self.style.pseudo {
            Some(&PseudoElement::SliderThumb) => (true, false),
            Some(&PseudoElement::SliderFill) => (false, true),
            Some(&PseudoElement::SliderTrack) => (false, false),
            _ => return,
        };
        if self.style.get_box().appearance == Appearance::None
            || self
                .style
                .flags()
                .contains(ComputedValueFlags::HAS_AUTHOR_OR_USER_SPECIFIED_BORDER_BACKGROUND)
        {
            return;
        }

        let rgb = |r, g, b| Color::Absolute(AbsoluteColor::srgb_legacy(r, g, b, 1.0));
        let (size, width, color, background) = if is_thumb {
            (16., 2, rgb(255, 255, 255), rgb(103, 103, 116))
        } else if is_fill {
            match self.accent_colors() {
                Some([accent, edge, _]) => (4., 1, Color::Absolute(edge), Color::Absolute(accent)),
                None => (4., 1, rgb(0, 80, 184), rgb(0, 97, 224)),
            }
        } else {
            (6., 1, rgb(143, 143, 157), rgb(233, 233, 237))
        };

        let size = || {
            Size::LengthPercentage(NonNegative(LengthPercentage::new_length(Length::new(size))))
        };
        let position = self.style.mutate_position();
        position.set_height(size());
        if is_thumb {
            position.set_width(size());
        } else if is_fill {
            // It is in the track, and covers its border.
            let over = || Margin::LengthPercentage(LengthPercentage::new_length(Length::new(-1.)));
            let margin = self.style.mutate_margin();
            margin.set_margin_top(over());
            margin.set_margin_right(over());
            margin.set_margin_bottom(over());
            margin.set_margin_left(over());
        } else {
            position.set_box_sizing(BoxSizing::BorderBox);
        }

        let border = self.style.mutate_border();
        let width = BorderSideWidth(Au::from_px(width));
        border.set_border_top_width(width.clone());
        border.set_border_right_width(width.clone());
        border.set_border_bottom_width(width.clone());
        border.set_border_left_width(width);
        border.set_border_top_style(BorderStyle::Solid);
        border.set_border_right_style(BorderStyle::Solid);
        border.set_border_bottom_style(BorderStyle::Solid);
        border.set_border_left_style(BorderStyle::Solid);
        border.set_border_top_color(color.clone());
        border.set_border_right_color(color.clone());
        border.set_border_bottom_color(color.clone());
        border.set_border_left_color(color);
        let radius = || {
            let radius = if is_thumb {
                LengthPercentage::new_percent(Percentage(0.5))
            } else {
                LengthPercentage::new_length(Length::new(5.))
            };
            BorderCornerRadius::new(NonNegative(radius.clone()), NonNegative(radius))
        };
        border.set_border_top_left_radius(radius());
        border.set_border_top_right_radius(radius());
        border.set_border_bottom_left_radius(radius());
        border.set_border_bottom_right_radius(radius());

        self.style.mutate_background().set_background_color(background);
        // Drawn as said here, without the border of the other controls (`is_native_control()` in
        // servo-layout).
        self.style.mutate_box().set_appearance(Appearance::None);
        if is_thumb {
            self.style.mutate_effects().set_box_shadow(
                crate::properties::longhands::box_shadow::computed_value::List(
                    vec![BoxShadow {
                        base: SimpleShadow {
                            color: Color::Absolute(AbsoluteColor::srgb_legacy(0, 0, 0, 0.3)),
                            horizontal: Length::new(0.),
                            vertical: Length::new(2.),
                            blur: NonNegativeLength::new(4.),
                        },
                        spread: Length::new(0.),
                        inset: false,
                    }]
                    .into(),
                ),
            );
        }
    }

    /// local patch: a `<progress>` or `<meter>` is drawn as in Firefox, a thin round
    /// track with its bar in the middle of the box, while the page says nothing about its
    /// border and background. servo.css has the track, and what the rest is otherwise.
    #[cfg(feature = "servo")]
    fn adjust_for_meters<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        use crate::color::AbsoluteColor;
        use crate::selector_parser::PseudoElement;
        use crate::values::computed::{Appearance, BorderSideWidth, BorderStyle, Color};
        use app_units::Au;

        let is_native = self.style.get_box().appearance != Appearance::None;
        let is_styled = self
            .style
            .flags()
            .contains(ComputedValueFlags::HAS_AUTHOR_OR_USER_SPECIFIED_BORDER_BACKGROUND);
        let darker = match self.style.pseudo {
            None => {
                let is_meter = element.is_some_and(|e| {
                    e.is_html_element() &&
                        (e.local_name() == &*atom!("progress") ||
                            e.local_name() == &*atom!("meter"))
                });
                if !is_meter || !is_native {
                    return;
                }
                if is_styled {
                    // Its parts inherit it.
                    self.style.mutate_box().set_appearance(Appearance::None);
                    return;
                }
                let border = self.style.mutate_border();
                border.set_border_top_color(Color::TRANSPARENT_BLACK);
                border.set_border_right_color(Color::TRANSPARENT_BLACK);
                border.set_border_bottom_color(Color::TRANSPARENT_BLACK);
                border.set_border_left_color(Color::TRANSPARENT_BLACK);
                self.style.set_background_image(crate::properties::longhands::background_image::get_initial_value());
                self.style.set_background_color(Color::TRANSPARENT_BLACK);
                return;
            },
            Some(&PseudoElement::ServoMeterTrack) => {
                if !is_native {
                    self.style.mutate_box().set_display(Display::Contents);
                }
                return;
            },
            Some(&PseudoElement::MozProgressBar) => 0.82,
            Some(&PseudoElement::MozMeterBar) => 0.57,
            _ => return,
        };
        if !is_native || is_styled {
            return;
        }

        // The track has the color of the bar.
        let mut color = self.style.get_inherited_text().slow_clone_color().into_srgb_legacy();
        let [red, green, blue, alpha] = *color.raw_components();
        let edge = |channel: f32| (channel * darker * 255.0).round() as u8;
        let mut edge = AbsoluteColor::srgb_legacy(edge(red), edge(green), edge(blue), alpha);
        if matches!(self.style.pseudo, Some(&PseudoElement::MozProgressBar)) {
            if let Some([page_color, page_edge, _]) = self.accent_colors() {
                color = page_color;
                edge = page_edge;
            }
        }
        let edge = Color::Absolute(edge);
        self.style.set_background_image(crate::properties::longhands::background_image::get_initial_value());
        self.style.mutate_background().set_background_color(Color::Absolute(color));
        let border = self.style.mutate_border();
        border.set_border_top_width(BorderSideWidth(Au::from_px(1)));
        border.set_border_bottom_width(BorderSideWidth(Au::from_px(1)));
        border.set_border_top_style(BorderStyle::Solid);
        border.set_border_bottom_style(BorderStyle::Solid);
        border.set_border_top_color(edge.clone());
        border.set_border_bottom_color(edge);
        // As for the parts of a slider.
        self.style.mutate_box().set_appearance(Appearance::None);
    }

    /// local patch: a checkbox or radio button that the engine draws is 14px
    /// wide and high where the page says nothing; with `appearance: none` it is as big
    /// as what the page puts in it, as in other browsers.
    #[cfg(feature = "servo")]
    fn adjust_for_checkbox_size<E>(&mut self, element: Option<E>)
    where
        E: TElement,
    {
        use crate::values::computed::{Appearance, Length, LengthPercentage, Size};
        use crate::values::generics::NonNegative;
        use selectors::attr::{
            AttrSelectorOperation, AttrSelectorOperator, CaseSensitivity, NamespaceConstraint,
        };

        if self.style.pseudo.is_some() {
            return;
        }
        let is_native = self.style.get_box().appearance != Appearance::None;
        let is_input_of_type = |kinds: &[&str]| {
            element.is_some_and(|element| {
                element.is_html_element() &&
                    element.local_name() == &*web_atoms::local_name!("input") &&
                    kinds.iter().any(|kind| {
                        element.attr_matches(
                            &NamespaceConstraint::Specific(&crate::Namespace::default()),
                            &crate::LocalName::from("type"),
                            &AttrSelectorOperation::WithValue {
                                operator: AttrSelectorOperator::Equal,
                                case_sensitivity: CaseSensitivity::AsciiCaseInsensitive,
                                value: &crate::values::AtomString::from(*kind),
                            },
                        )
                    })
            })
        };
        let size = |pixels| {
            Size::LengthPercentage(NonNegative(LengthPercentage::new_length(Length::new(pixels))))
        };
        // local patch: a slider is as high as the thumb that the engine draws.
        if self.style.get_position().height.is_auto() && is_input_of_type(&["range"]) {
            let height = if is_native {
                20.
            } else {
                self.style.get_font().font_size.computed_size().px() * 1.3
            };
            self.style.mutate_position().set_height(size(height));
            return;
        }
        if !is_native || !is_input_of_type(&["checkbox", "radio"]) {
            return;
        }
        // local patch: and it has no border, padding or background of the page, as in
        // Firefox: a class for text fields put on it too drew a second box around it.
        self.style.reset_border_struct();
        self.style.reset_padding_struct();
        self.style
            .set_background_image(crate::properties::longhands::background_image::get_initial_value());
        self.style.set_background_color(crate::values::computed::Color::TRANSPARENT_BLACK);
        if self.style.get_position().width.is_auto() {
            self.style.mutate_position().set_width(size(14.));
        }
        if self.style.get_position().height.is_auto() {
            self.style.mutate_position().set_height(size(14.));
        }
    }

    /// A legacy ::marker (i.e. no 'content') without an author-specified 'font-family'
    /// and 'list-style-type:disc|circle|square|disclosure-closed|disclosure-open'
    /// is assigned 'font-family:-moz-bullet-font'. (This is for <ul><li> etc.)
    /// We don't want synthesized italic/bold for this font, so turn that off too.
    /// Likewise for 'letter/word-spacing' -- unless the author specified it then reset
    /// them to their initial value because traditionally we never added such spacing
    /// between a legacy bullet and the list item's content, so we keep that behavior
    /// for web-compat reasons.
    /// We intentionally don't check 'list-style-image' below since we want it to use
    /// the same font as its fallback ('list-style-type') in case it fails to load.
    #[cfg(feature = "gecko")]
    fn adjust_for_marker_pseudo(&mut self, author_or_user_specified_properties: &LonghandIdSet) {
        use crate::values::computed::counters::Content;
        use crate::values::computed::font::{FontFamily, FontSynthesis, FontSynthesisStyle};
        use crate::values::computed::text::{LetterSpacing, WordSpacing};

        let is_legacy_marker = self.style.pseudo.is_some_and(|p| p.is_marker())
            && self.style.get_list().get_list_style_type().is_bullet()
            && matches!(self.style.get_counters().get_content(), Content::Normal);
        if !is_legacy_marker {
            return;
        }
        if !author_or_user_specified_properties.contains(LonghandId::FontFamily) {
            self.style
                .mutate_font()
                .set_font_family(FontFamily::moz_bullet().clone());

            // FIXME(mats): We can remove this if support for font-synthesis is added to @font-face rules.
            // Then we can add it to the @font-face rule in html.css instead.
            // https://github.com/w3c/csswg-drafts/issues/6081
            if !author_or_user_specified_properties.contains(LonghandId::FontSynthesisWeight) {
                self.style
                    .mutate_font()
                    .set_font_synthesis_weight(FontSynthesis::None);
            }
            if !author_or_user_specified_properties.contains(LonghandId::FontSynthesisStyle) {
                self.style
                    .mutate_font()
                    .set_font_synthesis_style(FontSynthesisStyle::None);
            }
        }
        if !author_or_user_specified_properties.contains(LonghandId::LetterSpacing) {
            self.style
                .mutate_inherited_text()
                .set_letter_spacing(LetterSpacing::normal());
        }
        if !author_or_user_specified_properties.contains(LonghandId::WordSpacing) {
            self.style
                .mutate_inherited_text()
                .set_word_spacing(WordSpacing::normal());
        }
    }

    /// Performs adjustments for position-try-fallbacks. The properties that need adjustments here
    /// are luckily not affected by previous adjustments nor by other computed-value-time effects,
    /// so we can just perform them here.
    ///
    /// NOTE(emilio): If we ever perform the interleaving dance, this could / should probably move
    /// around to the specific properties' to_computed_value implementations, but that seems
    /// overkill for now.
    fn adjust_for_try_tactic(&mut self, tactic: &PositionTryFallbacksTryTactic) {
        debug_assert!(!tactic.is_empty());
        // TODO: This is supposed to use the containing block's WM (bug 1995256).
        let wm = self.style.writing_mode;
        // TODO: Flip inset / margin / sizes percentages and anchor lookup sides as necessary.
        for tactic in tactic.iter() {
            use PositionTryFallbacksTryTacticKeyword::*;
            match tactic {
                FlipBlock => {
                    self.flip_self_alignment(/* block = */ true);
                    self.flip_insets_and_margins(/* horizontal = */ wm.is_vertical());
                },
                FlipInline => {
                    self.flip_self_alignment(/* block = */ false);
                    self.flip_insets_and_margins(/* horizontal = */ wm.is_horizontal());
                },
                FlipX => {
                    self.flip_self_alignment(/* block = */ wm.is_vertical());
                    self.flip_insets_and_margins(/* horizontal = */ true);
                },
                FlipY => {
                    self.flip_self_alignment(/* block = */ wm.is_horizontal());
                    self.flip_insets_and_margins(/* horizontal = */ false);
                },
                FlipStart => {
                    self.flip_start();
                },
            }
            self.apply_position_area_tactic(*tactic);
        }
    }

    fn apply_position_area_tactic(&mut self, tactic: PositionTryFallbacksTryTacticKeyword) {
        let pos = self.style.get_position();
        let old = *pos.get_position_area();
        let wm = self.style.writing_mode;
        let new = old.with_tactic(wm, tactic);
        if new == old {
            return;
        }
        let pos = self.style.mutate_position();
        pos.set_position_area(new);
    }

    // TODO: Could avoid some clones here and below.
    fn swap_insets(&mut self, a_side: PhysicalSide, b_side: PhysicalSide) {
        debug_assert_ne!(a_side, b_side);
        let pos = self.style.mutate_position();
        let mut a = pos.get_inset(a_side).clone();
        a.try_tactic_adjustment(a_side, b_side);
        let mut b = pos.get_inset(b_side).clone();
        b.try_tactic_adjustment(b_side, a_side);
        pos.set_inset(a_side, b);
        pos.set_inset(b_side, a);
    }

    fn swap_margins(&mut self, a_side: PhysicalSide, b_side: PhysicalSide) {
        debug_assert_ne!(a_side, b_side);
        let margin = self.style.get_margin();
        let mut a = margin.get_margin(a_side).clone();
        a.try_tactic_adjustment(a_side, b_side);
        let mut b = margin.get_margin(b_side).clone();
        b.try_tactic_adjustment(b_side, a_side);
        let margin = self.style.mutate_margin();
        margin.set_margin(a_side, b);
        margin.set_margin(b_side, a);
    }

    fn swap_sizes(&mut self, block_start: PhysicalSide, inline_start: PhysicalSide) {
        let pos = self.style.mutate_position();
        let mut min_width = pos.slow_clone_min_width();
        min_width.try_tactic_adjustment(inline_start, block_start);
        let mut max_width = pos.slow_clone_max_width();
        max_width.try_tactic_adjustment(inline_start, block_start);
        let mut width = pos.slow_clone_width();
        width.try_tactic_adjustment(inline_start, block_start);

        let mut min_height = pos.slow_clone_min_height();
        min_height.try_tactic_adjustment(block_start, inline_start);
        let mut max_height = pos.slow_clone_max_height();
        max_height.try_tactic_adjustment(block_start, inline_start);
        let mut height = pos.slow_clone_height();
        height.try_tactic_adjustment(block_start, inline_start);

        let pos = self.style.mutate_position();
        pos.set_width(height);
        pos.set_height(width);
        pos.set_max_width(max_height);
        pos.set_max_height(max_width);
        pos.set_min_width(min_height);
        pos.set_min_height(min_width);
    }

    fn flip_start(&mut self) {
        let wm = self.style.writing_mode;
        let bs = wm.block_start_physical_side();
        let is = wm.inline_start_physical_side();
        let be = wm.block_end_physical_side();
        let ie = wm.inline_end_physical_side();
        self.swap_sizes(bs, is);
        self.swap_insets(bs, is);
        self.swap_insets(ie, be);
        self.swap_margins(bs, is);
        self.swap_margins(ie, be);
        self.flip_alignment_start();
    }

    fn flip_insets_and_margins(&mut self, horizontal: bool) {
        if horizontal {
            self.swap_insets(PhysicalSide::Left, PhysicalSide::Right);
            self.swap_margins(PhysicalSide::Left, PhysicalSide::Right);
        } else {
            self.swap_insets(PhysicalSide::Top, PhysicalSide::Bottom);
            self.swap_margins(PhysicalSide::Top, PhysicalSide::Bottom);
        }
    }

    fn flip_alignment_start(&mut self) {
        let pos = self.style.get_position();
        let align = *pos.get_align_self();
        let mut justify = *pos.get_justify_self();
        if align == justify {
            return;
        }

        // Fix-up potential justify-self: {left, right} values which might end up as alignment
        // values.
        if matches!(justify.value(), AlignFlags::LEFT | AlignFlags::RIGHT) {
            let left = justify.value() == AlignFlags::LEFT;
            let ltr = self.style.writing_mode.is_bidi_ltr();
            justify = justify.with_value(if left == ltr {
                AlignFlags::SELF_START
            } else {
                AlignFlags::SELF_END
            });
        }

        let pos = self.style.mutate_position();
        pos.set_align_self(justify);
        pos.set_justify_self(align);
    }

    fn flip_self_alignment(&mut self, block: bool) {
        let pos = self.style.get_position();
        let cur = if block {
            *pos.get_align_self()
        } else {
            *pos.get_justify_self()
        };
        let flipped = cur.flip_position();
        if flipped == cur {
            return;
        }
        let pos = self.style.mutate_position();
        if block {
            pos.set_align_self(flipped);
        } else {
            pos.set_justify_self(flipped);
        }
    }

    /// Adjusts the style to account for various fixups that don't fit naturally into the cascade.
    #[allow(unused_variables)]
    pub fn adjust<E>(
        &mut self,
        layout_parent_style: &ComputedValues,
        element: Option<E>,
        try_tactic: &PositionTryFallbacksTryTactic,
        author_or_user_specified_properties: &LonghandIdSet,
    ) where
        E: TElement,
    {
        if cfg!(debug_assertions)
            && let Some(e) = element
            && let Some(p) = e.implemented_pseudo_element()
        {
            // It'd be nice to assert `self.style.pseudo == Some(&pseudo)`,
            // but we do resolve ::-moz-list pseudos on ::before / ::after
            // content, sigh.
            debug_assert!(
                self.style.pseudo.is_some(),
                "Someone really messed up (no pseudo style for {e:?}, {p:?})"
            );
        }
        // FIXME(emilio): The apply_declarations callsite in Servo's
        // animation, and the font stuff for Gecko
        // (Stylist::compute_for_declarations) should pass an element to
        // cascade(), then we can make this assertion hold everywhere.
        // debug_assert!(
        //     element.is_some() || self.style.pseudo.is_some(),
        //     "Should always have an element around for non-pseudo styles"
        // );

        self.adjust_for_links(element);
        self.adjust_for_prohibited_display_contents(element);
        #[cfg(feature = "gecko")]
        {
            self.adjust_for_fieldset_content();
            self.adjust_for_text_control_editing_root();
        }
        self.adjust_for_top_layer();
        self.blockify_if_necessary(layout_parent_style, element);
        self.adjust_for_webkit_line_clamp();
        self.adjust_for_position();
        self.adjust_for_overflow();
        #[cfg(feature = "gecko")]
        {
            self.adjust_for_contain();
            self.adjust_for_contain_intrinsic_size();
        }
        self.adjust_for_justify_items();
        self.adjust_for_table_text_align();
        self.adjust_for_writing_mode(layout_parent_style);
        #[cfg(feature = "gecko")]
        self.adjust_for_ruby(element);
        self.adjust_for_appearance(element);
        #[cfg(feature = "servo")]
        self.adjust_for_checkbox_size(element);
        #[cfg(feature = "servo")]
        self.adjust_for_accent_color(element);
        #[cfg(feature = "servo")]
        self.adjust_for_control_arrows();
        #[cfg(feature = "servo")]
        self.adjust_for_slider_parts();
        #[cfg(feature = "servo")]
        self.adjust_for_meters(element);
        #[cfg(feature = "gecko")]
        self.adjust_for_marker_pseudo(author_or_user_specified_properties);
        if !try_tactic.is_empty() {
            self.adjust_for_try_tactic(try_tactic);
        }
        self.set_bits();
    }
}
