/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use app_units::Au;
use atomic_refcell::AtomicRefCell;
use layout_api::LayoutNode;
use malloc_size_of_derive::MallocSizeOf;
use script::layout_dom::{ServoDangerousStyleElement, ServoLayoutNode};
use servo_arc::Arc;
use style::context::SharedStyleContext;
use style::logical_geometry::LogicalAxis;
use style::properties::ComputedValues;
use style::Zero;
use style::selector_parser::PseudoElement;
use style::values::specified::box_::Contain;

use crate::containing_block::{
    ConstraintSpace, ContainingBlock, ContainingBlockSize, IndefiniteContainingBlock,
};
use crate::context::LayoutContext;
use crate::dom::{LayoutBox, NodeExt, WeakLayoutBox};
use crate::dom_traversal::{Contents, NodeAndStyleInfo, NonReplacedContents};
use crate::flexbox::FlexContainer;
use crate::flow::inline::InlineFormattingContext;
use crate::flow::multicol::BreakableContents;
use crate::flow::{BlockFormattingContext, ContentAlignment};
use crate::foreign_object::ForeignObjects;
use crate::fragment_tree::{BaseFragmentInfo, CollapsedBlockMargins, FragmentFlags};
use crate::geom::LogicalVec2;
use crate::layout_box_base::{IndependentFormattingContextLayoutResult, LayoutBoxBase};
use crate::positioned::{LayoutRootLayoutInputs, PositioningContext};
use crate::replaced::{ReplacedContentKind, ReplacedContents};
use crate::sizing::{
    self, ComputeInlineContentSizes, ContentSizes, InlineContentSizesResult, LazySize,
    Size, SizeConstraint,
};
use crate::style_ext::{AspectRatio, Clamp, ComputedValuesExt, Display, DisplayInside, LayoutStyle};
use crate::table::Table;
use crate::taffy::TaffyContainer;
use crate::{ArcRefCell, PropagatedBoxTreeData};

/// <https://drafts.csswg.org/css-display/#independent-formatting-context>
#[derive(Debug, MallocSizeOf)]
pub(crate) struct IndependentFormattingContext {
    pub base: LayoutBoxBase,
    // Private so that code outside of this module cannot match variants; it should go
    // through methods instead. This reduces accidental layout-mode-specific behavior,
    // and avoids the risk of accidentally calling `layout()` on the inner contents,
    // which would bypass caching and be bad for performance.
    contents: IndependentFormattingContextContents,
    /// Data that was originally propagated down to this [`IndependentFormattingContext`]
    /// during creation. This is used during incremental layout.
    pub propagated_data: PropagatedBoxTreeData,
    /// If this [`IndependentFormattingContext`] was a layout root, this stores the data
    /// necessary to lay it out again.
    pub layout_root_layout_inputs: AtomicRefCell<Option<Box<LayoutRootLayoutInputs>>>,
}

#[derive(Debug, MallocSizeOf)]
pub(crate) enum IndependentFormattingContextContents {
    // Additionally to the replaced contents, replaced boxes may have an inner widget.
    Replaced(
        ReplacedContents,
        Option<ArcRefCell<IndependentFormattingContext>>,
    ),
    Flow(BlockFormattingContext),
    Flex(FlexContainer),
    Grid(TaffyContainer),
    Table(Table),
    // Other layout modes go here
}

impl IndependentFormattingContextContents {
    fn subtree_size(&self) -> usize {
        match self {
            IndependentFormattingContextContents::Replaced(replaced, widget) => {
                replaced.foreign_objects.subtree_size() +
                    widget
                        .as_ref()
                        .map_or(0, |widget| widget.borrow().subtree_size())
            },
            IndependentFormattingContextContents::Flow(block_formatting_context) => {
                block_formatting_context.contents.subtree_size()
            },
            IndependentFormattingContextContents::Flex(flex_container) => {
                flex_container.subtree_size()
            },
            IndependentFormattingContextContents::Grid(taffy_container) => {
                taffy_container.subtree_size()
            },
            IndependentFormattingContextContents::Table(table) => table.subtree_size(),
        }
    }
}

/// The baselines of a layout or a [`crate::fragment_tree::BoxFragment`]. Some layout
/// uses the first and some layout uses the last.
#[derive(Clone, Copy, Default, MallocSizeOf)]
pub(crate) struct Baselines {
    pub first: Option<Au>,
    pub last: Option<Au>,
}

impl std::fmt::Debug for Baselines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let as_string =
            |value: Option<Au>| value.map_or_else(|| "-".into(), |value| format!("{value:?}"));
        let first = as_string(self.first);
        let last = as_string(self.last);
        write!(f, "{first}/{last}")
    }
}

impl Baselines {
    pub(crate) fn offset(&self, block_offset: Au) -> Baselines {
        Self {
            first: self.first.map(|first| first + block_offset),
            last: self.last.map(|last| last + block_offset),
        }
    }
}

impl IndependentFormattingContext {
    pub(crate) fn new(
        base: LayoutBoxBase,
        contents: IndependentFormattingContextContents,
        propagated_data: PropagatedBoxTreeData,
    ) -> Self {
        base.set_subtree_size(contents.subtree_size() + 1);
        Self {
            base,
            contents,
            propagated_data,
            layout_root_layout_inputs: None.into(),
        }
    }

    pub(crate) fn rebuild(
        &mut self,
        layout_context: &LayoutContext,
        node_and_style_info: &NodeAndStyleInfo,
    ) {
        let contents = Contents::for_element(node_and_style_info.node, layout_context);
        let display = match Display::from(node_and_style_info.style.get_box().display) {
            Display::None | Display::Contents => {
                unreachable!("Should never try to rebuild IndependentFormattingContext with no box")
            },
            Display::GeneratingBox(display) => {
                display.used_value_for_contents(&contents, node_and_style_info)
            },
        };

        // This ensures that the `FragmentFlags` of this `BaseFragmentInfo` reflect the
        // current layout and not the set that was calculated during previous layouts.
        self.base.base_fragment_info = node_and_style_info.into();

        // local patch: a table cell stays one when only its contents are rebuilt. Without this
        // it lost its `vertical-align` as soon as a script changed what was inside it.
        let was_table_cell = matches!(
            &self.contents,
            IndependentFormattingContextContents::Flow(bfc) if bfc.is_table_cell
        );

        self.contents = Self::construct_contents(
            layout_context,
            node_and_style_info,
            &mut self.base.base_fragment_info,
            display.display_inside(),
            contents,
            self.propagated_data,
        );

        if was_table_cell &&
            let IndependentFormattingContextContents::Flow(bfc) = &mut self.contents
        {
            bfc.is_table_cell = true;
        }

        self.base.clear_fragments_and_dirty_fragment_cache();
        *self.base.cached_inline_content_size.borrow_mut() = None;
        self.base.repair_style(&node_and_style_info.style);
    }

    pub(crate) fn construct(
        context: &LayoutContext,
        node_and_style_info: &NodeAndStyleInfo,
        display_inside: DisplayInside,
        contents: Contents,
        propagated_data: PropagatedBoxTreeData,
    ) -> Self {
        let mut base_fragment_info: BaseFragmentInfo = node_and_style_info.into();
        let contents = Self::construct_contents(
            context,
            node_and_style_info,
            &mut base_fragment_info,
            display_inside,
            contents,
            propagated_data,
        );

        let base = LayoutBoxBase::new(base_fragment_info, node_and_style_info.style.clone());
        base.set_subtree_size(contents.subtree_size() + 1);

        Self {
            base,
            contents,
            propagated_data,
            layout_root_layout_inputs: None.into(),
        }
    }

    fn construct_contents(
        context: &LayoutContext,
        node_and_style_info: &NodeAndStyleInfo,
        base_fragment_info: &mut BaseFragmentInfo,
        display_inside: DisplayInside,
        contents: Contents,
        propagated_data: PropagatedBoxTreeData,
    ) -> IndependentFormattingContextContents {
        let non_replaced_contents = match contents {
            Contents::Replaced(mut contents) => {
                base_fragment_info.flags.insert(FragmentFlags::IS_REPLACED);

                // Some replaced elements can have inner widgets, e.g. `<video controls>`.
                let node = node_and_style_info.node;
                let should_make_widget = node.pseudo_element_chain().is_empty() &&
                    node.is_root_of_user_agent_widget() &&
                    !contents.is_content_replacement;
                let widget = should_make_widget.then(|| {
                    Self::construct_for_widget(context, node_and_style_info, propagated_data)
                });

                // local patch
                if matches!(contents.kind, ReplacedContentKind::SVGElement { .. }) {
                    contents.foreign_objects =
                        ForeignObjects::construct(context, node_and_style_info, propagated_data);
                }

                return IndependentFormattingContextContents::Replaced(contents, widget);
            },
            Contents::Widget(non_replaced_contents) => {
                base_fragment_info.flags.insert(FragmentFlags::IS_WIDGET);
                non_replaced_contents
            },
            Contents::NonReplaced(non_replaced_contents) => non_replaced_contents,
        };

        match display_inside {
            DisplayInside::Flow { is_list_item } | DisplayInside::FlowRoot { is_list_item } => {
                IndependentFormattingContextContents::Flow(BlockFormattingContext::construct(
                    context,
                    node_and_style_info,
                    non_replaced_contents,
                    propagated_data,
                    is_list_item,
                    false, /* is_table_cell */
                ))
            },
            DisplayInside::Grid => {
                IndependentFormattingContextContents::Grid(TaffyContainer::construct(
                    context,
                    node_and_style_info,
                    non_replaced_contents,
                    propagated_data,
                    base_fragment_info.flags,
                ))
            },
            DisplayInside::Flex => {
                IndependentFormattingContextContents::Flex(FlexContainer::construct(
                    context,
                    node_and_style_info,
                    non_replaced_contents,
                    propagated_data,
                ))
            },
            DisplayInside::Table => {
                let table_grid_style = context
                    .style_context
                    .stylist
                    .style_for_anonymous::<ServoDangerousStyleElement>(
                        &context.style_context.guards,
                        &PseudoElement::ServoTableGrid,
                        &node_and_style_info.style,
                    );
                base_fragment_info.flags.insert(FragmentFlags::DO_NOT_PAINT);
                IndependentFormattingContextContents::Table(Table::construct(
                    context,
                    node_and_style_info,
                    table_grid_style,
                    non_replaced_contents,
                    propagated_data,
                ))
            },
        }
    }

    fn construct_for_widget(
        context: &LayoutContext,
        node_and_style_info: &NodeAndStyleInfo,
        propagated_data: PropagatedBoxTreeData,
    ) -> ArcRefCell<IndependentFormattingContext> {
        let widget_info = node_and_style_info
            .with_pseudo_element(context, PseudoElement::ServoAnonymousBox)
            .expect("Should always be able to construct info for anonymous boxes.");
        // Use a block formatting context for the widget, since the display inside is always flow.
        let widget_contents =
            IndependentFormattingContextContents::Flow(BlockFormattingContext::construct(
                context,
                &widget_info,
                NonReplacedContents::OfElement,
                propagated_data,
                false, /* is_list_item */
                false, /* is_table_cell */
            ));

        let box_slot = widget_info.node.box_slot();
        let widget_base = LayoutBoxBase::new((&widget_info).into(), widget_info.style);
        let widget = ArcRefCell::new(Self::new(widget_base, widget_contents, propagated_data));
        box_slot.set(LayoutBox::Widget(widget.clone()));
        widget
    }

    #[inline]
    pub fn style(&self) -> &Arc<ComputedValues> {
        &self.base.style
    }

    #[inline]
    pub fn base_fragment_info(&self) -> BaseFragmentInfo {
        self.base.base_fragment_info
    }

    /// The intrinsic sizes in the inline axis of `container`, the containing block, whose
    /// block axis is also that of the `constraint_space`.
    pub(crate) fn inline_content_sizes(
        &self,
        layout_context: &LayoutContext,
        constraint_space: &ConstraintSpace,
        container: &IndefiniteContainingBlock,
    ) -> InlineContentSizesResult {
        // local patch: that axis is the block one of a box in an orthogonal flow,
        // so its contents are laid out to know their size.
        if self.is_orthogonal_to(container.style) {
            let own_inline_size = self.inline_size_in_orthogonal_flow(
                layout_context,
                constraint_space.maybe_quirky_block_size,
                constraint_space.has_quirky_block_size.0,
                SizeConstraint::default(),
                container,
            );
            let own_containing_block = ContainingBlock {
                size: ContainingBlockSize::new(own_inline_size, SizeConstraint::default()),
                style: self.style(),
            };
            let layout = self.layout(
                layout_context,
                &mut PositioningContext::default(),
                &own_containing_block,
                &own_containing_block,
                None, /* preferred_aspect_ratio */
                &LazySize::intrinsic(),
            );
            return InlineContentSizesResult {
                sizes: layout.content_block_size.into(),
                depends_on_block_constraints: true,
            };
        }
        self.base
            .inline_content_sizes(layout_context, constraint_space, &self.contents)
    }

    /// local patch: whether the inline axis of this box is the block axis of the
    /// box with that style. What has a natural size has no lines to turn.
    /// <https://drafts.csswg.org/css-writing-modes-4/#orthogonal-flows>
    pub(crate) fn is_orthogonal_to(&self, container_style: &ComputedValues) -> bool {
        self.style().writing_mode.is_horizontal() != container_style.writing_mode.is_horizontal() &&
            !self.is_replaced()
    }

    /// local patch: the size of this box in its own inline axis, which is the block
    /// axis of `container`. `size` is what its sizing properties say in that axis, and
    /// `own_block_size` what they say in the other one.
    /// <https://drafts.csswg.org/css-writing-modes-4/#orthogonal-auto>
    fn inline_size_in_orthogonal_flow(
        &self,
        layout_context: &LayoutContext,
        size: SizeConstraint,
        is_quirky: bool,
        own_block_size: SizeConstraint,
        container: &IndefiniteContainingBlock,
    ) -> Au {
        let (min_size, max_size) = match size {
            _ if is_quirky => (Au::zero(), None),
            SizeConstraint::Definite(size) => return size,
            SizeConstraint::MinMax(min_size, max_size) => (min_size, max_size),
        };
        let pbm = self
            .layout_style()
            .content_box_sizes_and_padding_border_margin(container)
            .pbm;
        let pbm_sum =
            pbm.padding_border_sums.block + pbm.margin.map(|v| v.auto_is(Au::zero)).block_sum();
        // Where the containing block has no size of its own in this axis, the lines are as
        // long as the viewport at most.
        let available_size = container.block_stretch_size(pbm_sum).unwrap_or_else(|| {
            let viewport_size = layout_context
                .style_context
                .stylist
                .device()
                .au_viewport_size();
            let viewport_size = if self.style().writing_mode.is_horizontal() {
                viewport_size.width
            } else {
                viewport_size.height
            };
            Au::zero().max(viewport_size - pbm_sum)
        });
        self.base
            .inline_content_sizes(
                layout_context,
                &ConstraintSpace::new(own_block_size, self.style(), None),
                &self.contents,
            )
            .sizes
            .shrink_to_fit(max_size.map_or(available_size, |max| available_size.min(max)))
            .clamp_between_extremums(min_size, max_size)
    }

    /// Computes the tentative intrinsic block sizes that may be needed while computing
    /// the intrinsic inline sizes. Therefore, this ignores the values of the sizing
    /// properties in both axes.
    /// A return value of `None` indicates that there is no suitable tentative intrinsic
    /// block size, so intrinsic keywords in the block sizing properties will be ignored,
    /// possibly resulting in an indefinite [`SizeConstraint`] for computing the intrinsic
    /// inline sizes and laying out the contents.
    /// A return value of `Some` indicates that intrinsic keywords in the block sizing
    /// properties will be resolved as the contained value, guaranteeing a definite amount
    /// for computing the intrinsic inline sizes and laying out the contents.
    pub(crate) fn tentative_block_content_size(
        &self,
        preferred_aspect_ratio: Option<AspectRatio>,
        inline_stretch_size: Option<Au>,
    ) -> Option<ContentSizes> {
        let result = self.tentative_block_content_size_with_dependency(
            preferred_aspect_ratio,
            inline_stretch_size,
        );
        Some(result?.0)
    }

    /// Same as [`Self::tentative_block_content_size()`], but if there is a tentative intrinsic
    /// block size, it also includes a bool which will be true if the former depends on
    /// the provided `inline_stretch_size`.
    pub(crate) fn tentative_block_content_size_with_dependency(
        &self,
        preferred_aspect_ratio: Option<AspectRatio>,
        inline_stretch_size: Option<Au>,
    ) -> Option<(ContentSizes, bool)> {
        // See <https://github.com/w3c/csswg-drafts/issues/12333> regarding the difference
        // in behavior for the replaced and non-replaced cases.
        match &self.contents {
            IndependentFormattingContextContents::Replaced(contents, _) => {
                // For replaced elements with no ratio, the returned value doesn't matter.
                let ratio = preferred_aspect_ratio?;
                let writing_mode = self.style().writing_mode;
                let natural_sizes = contents.logical_natural_sizes(writing_mode);
                let (block_size, depends_on_inline_stretch_size) =
                    match (natural_sizes.block, natural_sizes.inline) {
                        (Some(block_size), None) => (block_size, false),
                        (_, Some(inline_size)) => (
                            ratio.compute_dependent_size(LogicalAxis::Block, inline_size),
                            false,
                        ),
                        (None, None) => (
                            ratio.compute_dependent_size(
                                LogicalAxis::Block,
                                inline_stretch_size.unwrap_or_default(),
                            ),
                            true,
                        ),
                    };
                Some((block_size.into(), depends_on_inline_stretch_size))
            },
            _ => None,
        }
    }

    /// local patch: an `<svg>` with a ratio and no size of its own is as wide as an object
    /// is by default when its `width` is a percentage of what depends on it. With `auto` it
    /// has no width at all then.
    /// <https://drafts.csswg.org/css-images-3/#default-object-size>
    pub(crate) fn inline_size_without_a_natural_one(&self) -> Option<Au> {
        let IndependentFormattingContextContents::Replaced(contents, _) = &self.contents else {
            return None;
        };
        let writing_mode = self.style().writing_mode;
        match self.style().box_size(writing_mode).inline {
            Size::Numeric(width) if width.has_percentage() => {
                Some(contents.fallback_inline_size(writing_mode))
            },
            _ => None,
        }
    }

    pub(crate) fn outer_inline_content_sizes(
        &self,
        layout_context: &LayoutContext,
        containing_block: &IndefiniteContainingBlock,
        auto_minimum: &LogicalVec2<Au>,
        auto_block_size_stretches_to_containing_block: bool,
        skippable_for_block_percentage_quirk: bool,
    ) -> InlineContentSizesResult {
        sizing::outer_inline(
            &self.base,
            &self.layout_style(),
            containing_block,
            auto_minimum,
            auto_block_size_stretches_to_containing_block,
            self.is_replaced(),
            !self.is_replaced() &&
                self.base.base_fragment_info.flags.is_compressible_replaced(),
            true, /* establishes_containing_block */
            skippable_for_block_percentage_quirk,
            |padding_border_sums| self.preferred_aspect_ratio(padding_border_sums),
            |constraint_space| {
                self.inline_content_sizes(layout_context, constraint_space, containing_block)
            },
            |preferred_aspect_ratio| {
                self.tentative_block_content_size(
                    preferred_aspect_ratio,
                    self.inline_size_without_a_natural_one(),
                )
            },
        )
    }

    pub(crate) fn repair_style(
        &mut self,
        context: &SharedStyleContext,
        node: &ServoLayoutNode,
        new_style: &Arc<ComputedValues>,
    ) {
        self.base.repair_style(new_style);
        match &mut self.contents {
            IndependentFormattingContextContents::Replaced(replaced, ..) => {
                *replaced.selected_style.borrow_mut() = node.selected_style(context);
            },
            IndependentFormattingContextContents::Flow(block_formatting_context) => {
                block_formatting_context.repair_style(context, node, new_style);
            },
            IndependentFormattingContextContents::Flex(flex_container) => {
                flex_container.repair_style(new_style)
            },
            IndependentFormattingContextContents::Grid(taffy_container) => {
                taffy_container.repair_style(new_style)
            },
            IndependentFormattingContextContents::Table(table) => {
                table.repair_style(context, new_style, &self.base)
            },
        }
    }

    #[inline]
    pub(crate) fn is_block_container(&self) -> bool {
        matches!(self.contents, IndependentFormattingContextContents::Flow(_))
    }

    #[inline]
    pub(crate) fn is_replaced(&self) -> bool {
        matches!(
            self.contents,
            IndependentFormattingContextContents::Replaced(_, _)
        )
    }

    #[inline]
    pub(crate) fn is_table(&self) -> bool {
        matches!(
            &self.contents,
            IndependentFormattingContextContents::Table(_)
        )
    }

    #[inline]
    /// local patch: the grid it is, if it is one.
    pub(crate) fn grid(&self) -> Option<&TaffyContainer> {
        match &self.contents {
            IndependentFormattingContextContents::Grid(grid) => Some(grid),
            _ => None,
        }
    }

    pub(crate) fn is_grid(&self) -> bool {
        matches!(
            &self.contents,
            IndependentFormattingContextContents::Grid(_)
        )
    }

    #[servo_tracing::instrument(
        name = "IndependentFormattingContext::layout_without_caching",
        skip_all
    )]
    fn layout_without_caching(
        &self,
        layout_context: &LayoutContext,
        positioning_context: &mut PositioningContext,
        containing_block_for_children: &ContainingBlock,
        containing_block: &ContainingBlock,
        preferred_aspect_ratio: Option<AspectRatio>,
        lazy_block_size: &LazySize,
    ) -> IndependentFormattingContextLayoutResult {
        match &self.contents {
            IndependentFormattingContextContents::Replaced(replaced, widget) => {
                let mut replaced_layout = replaced.layout(
                    layout_context,
                    containing_block_for_children,
                    preferred_aspect_ratio,
                    &self.base,
                    lazy_block_size,
                );
                // Widget should know the size of the replaced contents.
                let resolved_block_size =
                    lazy_block_size.resolve(|| replaced_layout.content_block_size);
                let widget_containing_block = ContainingBlock {
                    size: ContainingBlockSize::new(
                        containing_block_for_children.inline_size(),
                        SizeConstraint::Definite(resolved_block_size),
                    ),
                    style: &self.base.style,
                };
                if let Some(widget) = widget {
                    let widget_layout = widget.borrow().layout(
                        layout_context,
                        positioning_context,
                        &widget_containing_block,
                        &widget_containing_block,
                        None,
                        &LazySize::intrinsic(),
                    );

                    replaced_layout.fragments.append(widget_layout.fragments);
                }
                // local patch
                let writing_mode = self.base.style.writing_mode;
                let size = LogicalVec2 {
                    inline: containing_block_for_children.inline_size(),
                    block: resolved_block_size,
                }
                .to_physical_size(writing_mode);
                let foreign_objects =
                    replaced
                        .foreign_objects
                        .layout(layout_context, &self.base.style, size);
                replaced_layout.fragments.append(foreign_objects);
                replaced_layout
            },
            IndependentFormattingContextContents::Flow(bfc) => bfc.layout(
                layout_context,
                positioning_context,
                containing_block_for_children,
                lazy_block_size,
                Some(&self.base),
            ),
            IndependentFormattingContextContents::Flex(fc) => fc.layout(
                layout_context,
                positioning_context,
                containing_block_for_children,
                lazy_block_size,
            ),
            IndependentFormattingContextContents::Grid(fc) => fc.layout(
                layout_context,
                positioning_context,
                containing_block_for_children,
                containing_block,
            ),
            IndependentFormattingContextContents::Table(table) => table.layout(
                layout_context,
                positioning_context,
                containing_block_for_children,
                containing_block,
            ),
        }
    }

    pub(crate) fn layout_and_is_cached(
        &self,
        layout_context: &LayoutContext,
        positioning_context: &mut PositioningContext,
        containing_block_for_children: &ContainingBlock,
        containing_block: &ContainingBlock,
        preferred_aspect_ratio: Option<AspectRatio>,
        lazy_block_size: &LazySize,
    ) -> (IndependentFormattingContextLayoutResult, bool) {
        if self.is_orthogonal_to(containing_block.style) {
            return self.layout_in_orthogonal_flow(
                layout_context,
                positioning_context,
                containing_block_for_children,
                containing_block,
                lazy_block_size,
            );
        }
        let content_block_size_under_default_constraint = match self
            .base
            .cached_independent_formatting_context_layout_if_applicable(
                positioning_context,
                containing_block_for_children,
                lazy_block_size,
            ) {
            Ok(cached_layout_result) => return (cached_layout_result, true),
            Err(v) => v,
        };

        #[cfg(feature = "tracing")]
        tracing::debug!(
            name: "IndependentFormattingContext::layout cache miss",
            required = ?containing_block_for_children.size,
        );
        let mut child_positioning_context = PositioningContext::default();
        let mut result = self.layout_without_caching(
            layout_context,
            &mut child_positioning_context,
            containing_block_for_children,
            containing_block,
            preferred_aspect_ratio,
            lazy_block_size,
        );
        // local patch: <https://drafts.csswg.org/css-contain/#containment-size>
        // The intrinsic block size is that of the box with nothing in it.
        if self
            .style()
            .containment(self.base.base_fragment_info.flags)
            .intersects(Contain::BLOCK_SIZE)
        {
            result.content_block_size = Au::zero();
        }
        self.base.cache_independent_formatting_context_layout(
            containing_block_for_children,
            &child_positioning_context,
            content_block_size_under_default_constraint,
            &result,
            lazy_block_size,
        );
        positioning_context.append(child_positioning_context);
        (result, false)
    }

    pub(crate) fn layout(
        &self,
        layout_context: &LayoutContext,
        positioning_context: &mut PositioningContext,
        containing_block_for_children: &ContainingBlock,
        containing_block: &ContainingBlock,
        preferred_aspect_ratio: Option<AspectRatio>,
        lazy_block_size: &LazySize,
    ) -> IndependentFormattingContextLayoutResult {
        self.layout_and_is_cached(
            layout_context,
            positioning_context,
            containing_block_for_children,
            containing_block,
            preferred_aspect_ratio,
            lazy_block_size,
        )
        .0
    }

    /// local patch: lays out a box whose lines go along the block axis of its
    /// containing block. The sizes it is given are in the axes of the containing block, and
    /// so are those of the result; the layout itself is done in its own axes.
    /// <https://drafts.csswg.org/css-writing-modes-4/#orthogonal-flows>
    fn layout_in_orthogonal_flow(
        &self,
        layout_context: &LayoutContext,
        positioning_context: &mut PositioningContext,
        containing_block_for_children: &ContainingBlock,
        containing_block: &ContainingBlock,
        lazy_block_size: &LazySize,
    ) -> (IndependentFormattingContextLayoutResult, bool) {
        let own_block_size = containing_block_for_children.inline_size();
        let own_inline_size = lazy_block_size.given().unwrap_or_else(|| {
            self.inline_size_in_orthogonal_flow(
                layout_context,
                containing_block_for_children.size.maybe_quirky_block_size,
                containing_block_for_children.size.has_quirky_block_size.0,
                SizeConstraint::Definite(own_block_size),
                &containing_block.into(),
            )
        });
        let own_style = self.style();
        let own_containing_block = ContainingBlock {
            size: ContainingBlockSize::new(
                containing_block.block_size().unwrap_or(own_inline_size),
                SizeConstraint::Definite(containing_block.inline_size()),
            ),
            style: own_style,
        };
        let own_containing_block_for_children = ContainingBlock {
            size: ContainingBlockSize::new(
                own_inline_size,
                SizeConstraint::Definite(own_block_size),
            ),
            style: own_style,
        };
        let (mut result, is_cached) = self.layout_and_is_cached(
            layout_context,
            positioning_context,
            &own_containing_block_for_children,
            &own_containing_block,
            None, /* preferred_aspect_ratio */
            &own_block_size.into(),
        );
        let content_inline_size = result.content_inline_size_for_table.take();
        if content_inline_size.is_some() {
            result.content_inline_size_for_table =
                Some(own_block_size.max(result.content_block_size));
        }
        result.content_block_size = content_inline_size.unwrap_or(own_inline_size);
        // The baselines of its lines go along the other axis.
        result.baselines = Default::default();
        result.collapsible_margins_in_children = CollapsedBlockMargins::zero();
        (result, is_cached)
    }

    pub(crate) fn content_block_size_under_default_constraint(
        &self,
        layout_context: &LayoutContext,
        positioning_context: &mut PositioningContext,
        inline_size: Au,
        containing_block: &ContainingBlock,
        preferred_aspect_ratio: Option<AspectRatio>,
        lazy_block_size: &LazySize,
    ) -> Au {
        // What an orthogonal flow keeps is in its own axes.
        if !self.is_orthogonal_to(containing_block.style) &&
            let Some(content_block_size) = self
                .base
                .cached_content_block_size_under_default_constraint_if_applicable(inline_size)
        {
            return content_block_size;
        }
        self.layout(
            layout_context,
            positioning_context,
            &ContainingBlock {
                size: ContainingBlockSize::new(
                    inline_size,
                    SizeConstraint::default(), /* block_size */
                ),
                style: self.style(),
            },
            containing_block,
            preferred_aspect_ratio,
            lazy_block_size,
        )
        .content_block_size
    }

    #[inline]
    pub(crate) fn layout_style(&self) -> LayoutStyle<'_> {
        match &self.contents {
            IndependentFormattingContextContents::Replaced(replaced, _) => {
                replaced.layout_style(&self.base)
            },
            IndependentFormattingContextContents::Flow(fc) => fc.layout_style(&self.base),
            IndependentFormattingContextContents::Flex(fc) => fc.layout_style(),
            IndependentFormattingContextContents::Grid(fc) => fc.layout_style(),
            IndependentFormattingContextContents::Table(fc) => fc.layout_style(None),
        }
    }

    #[inline]
    /// local patch: what is inside this box, when it can go on in the next column.
    /// Tables are not cut, as in Firefox, nor is what scrolls or clips.
    pub(crate) fn breakable_contents(&self) -> Option<BreakableContents<'_>> {
        let style = self.style();
        if style.establishes_scroll_container(self.base.base_fragment_info.flags) ||
            style.get_column().is_multicol()
        {
            return None;
        }
        match &self.contents {
            IndependentFormattingContextContents::Flow(bfc) if bfc.textarea_size.is_none() => {
                Some(BreakableContents::Block(&bfc.contents))
            },
            IndependentFormattingContextContents::Flex(container) => {
                Some(BreakableContents::Flex(container.children()))
            },
            IndependentFormattingContextContents::Grid(container) => {
                Some(BreakableContents::Grid(container.children()))
            },
            _ => None,
        }
    }

    pub(crate) fn preferred_aspect_ratio(
        &self,
        padding_border_sums: &LogicalVec2<Au>,
    ) -> Option<AspectRatio> {
        match &self.contents {
            IndependentFormattingContextContents::Replaced(replaced, _) => {
                replaced.preferred_aspect_ratio(self.style(), padding_border_sums)
            },
            // `aspect-ratio` doesn't apply to internal table boxes.
            // Note: Widgets ignore `display`, so check whether this actually is a
            // table cell in layout instead of checking the computed `display`.
            IndependentFormattingContextContents::Flow(bfc) if bfc.is_table_cell => None,
            // Aspect ratio on tables is underspecified.
            // https://github.com/w3c/csswg-drafts/issues/11419
            IndependentFormattingContextContents::Table(_) => None,
            IndependentFormattingContextContents::Flow(_) |
            IndependentFormattingContextContents::Flex(_) |
            IndependentFormattingContextContents::Grid(_) => self
                .style()
                .preferred_aspect_ratio_for_non_replaced(padding_border_sums),
        }
    }

    pub(crate) fn attached_to_tree(&self, layout_box: WeakLayoutBox) {
        match &self.contents {
            IndependentFormattingContextContents::Replaced(replaced, widget) => {
                for context in replaced.foreign_objects.contexts() {
                    context.borrow_mut().base.parent_box.replace(layout_box.clone());
                }
                if let Some(widget) = widget {
                    widget.borrow_mut().base.parent_box.replace(layout_box);
                }
            },
            IndependentFormattingContextContents::Flow(contents) => {
                contents.attached_to_tree(layout_box)
            },
            IndependentFormattingContextContents::Flex(contents) => {
                contents.attached_to_tree(layout_box)
            },
            IndependentFormattingContextContents::Grid(contents) => {
                contents.attached_to_tree(layout_box)
            },
            IndependentFormattingContextContents::Table(contents) => {
                contents.attached_to_tree(layout_box)
            },
        }
    }

    pub(crate) fn subtree_size(&self) -> usize {
        self.base.subtree_size()
    }

    /// Set whether this [`IndependentFormattingContext`] is selected. Returns `true` if
    /// anything changed.
    pub(crate) fn set_selection(&self, selected: bool) -> bool {
        match &self.contents {
            IndependentFormattingContextContents::Replaced(replaced_contents, ..) => {
                replaced_contents.set_selection(selected)
            },
            _ => false,
        }
    }

    pub(crate) fn inline_formatting_context(&self) -> Option<&InlineFormattingContext> {
        match &self.contents {
            IndependentFormattingContextContents::Flow(block_formatting_context) => {
                block_formatting_context.inline_formatting_context()
            },
            _ => None,
        }
    }

    pub(crate) fn content_alignment_for_block_formatting_context(&self) -> ContentAlignment {
        match &self.contents {
            IndependentFormattingContextContents::Flow(block_formatting_context) => {
                block_formatting_context.content_alignment(&self.base)
            },
            _ => panic!("Not a block formattign context"),
        }
    }
}

impl ComputeInlineContentSizes for IndependentFormattingContextContents {
    fn compute_inline_content_sizes(
        &self,
        layout_context: &LayoutContext,
        constraint_space: &ConstraintSpace,
    ) -> InlineContentSizesResult {
        match self {
            Self::Replaced(inner, _) => {
                inner.compute_inline_content_sizes(layout_context, constraint_space)
            },
            Self::Flow(inner) => {
                inner.compute_inline_content_sizes(layout_context, constraint_space)
            },
            Self::Flex(inner) => {
                inner.compute_inline_content_sizes(layout_context, constraint_space)
            },
            Self::Grid(inner) => {
                inner.compute_inline_content_sizes(layout_context, constraint_space)
            },
            Self::Table(inner) => {
                inner.compute_inline_content_sizes(layout_context, constraint_space)
            },
        }
    }
}
