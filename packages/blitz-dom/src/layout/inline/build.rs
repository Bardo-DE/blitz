use blitz_traits::node_id::NodeId;
use markup5ever::local_name;
use parley::{FloatedBox, FontContext, InlineBox, LayoutContext, WhiteSpaceCollapse};
use style::{
    computed_values::position::T as PositionProperty,
    properties::ComputedValues,
    values::{
        computed::{Display, Float},
        generics::length::LengthOrNumber,
        specified::box_::{DisplayInside, DisplayOutside},
    },
};
use stylo_taffy::CopyStyleGetters;

use crate::{
    NodeData,
    layout::inline::{bounded, inline_edges},
    layout::list::BULLET_FONT_FAMILY,
    layout::replaced::is_inline_box_element,
    node::{
        InlineLayoutBox, InlineLayoutBoxKind, ListItemLayout, ListItemLayoutPosition, Marker,
        TextBrush, TextLayout,
    },
    text::parley::{InlineBoxRole, InlineTab, TAB_ID, stylo_to_parley},
};
use parley_web::{CaseTransform, InlineBuilder, InlineBuilderScratch};

type Builder<'a> = InlineBuilder<'a, TextBrush>;

pub(crate) fn build_inline_layout_into(
    nodes: &crate::NodeTree,
    layout_ctx: &mut LayoutContext<TextBrush>,
    font_ctx: &mut FontContext,
    inline_scratch: &mut InlineBuilderScratch,
    text_layout: &mut TextLayout,
    scale: f32,
    inline_context_root_node_id: NodeId,
) {
    // Get the inline context's root node's text styles
    let root_node = &nodes[inline_context_root_node_id];
    let root_node_style = root_node.primary_styles().or_else(|| {
        root_node
            .parent
            .and_then(|parent_id| nodes[parent_id].primary_styles())
    });

    let parley_style = root_node_style
        .as_ref()
        .map(|s| stylo_to_parley::style(inline_context_root_node_id, s))
        .unwrap_or_else(|| parley::TextStyle {
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            ..Default::default()
        });

    let text_transform = root_node_style
        .as_deref()
        .map(|s| stylo_to_parley::case_transform(s))
        .unwrap_or(CaseTransform::NONE);

    let runs = layout_ctx.style_run_builder(font_ctx, scale, true);
    let mut builder = InlineBuilder::new(
        runs,
        inline_scratch,
        parley_style,
        text_transform,
        std::mem::take(&mut text_layout.text),
    );
    if let Some(style) = root_node_style.as_deref() {
        builder.set_base_direction(stylo_to_parley::base_direction(
            style.clone_direction(),
            style.clone_unicode_bidi(),
        ));
    }

    // Render position-inside list items
    if let Some(ListItemLayout {
        marker,
        position: ListItemLayoutPosition::Inside,
        ..
    }) = root_node
        .element_data()
        .and_then(|el| el.list_item_data.as_deref())
    {
        let marker_id = inline_context_root_node_id.as_u64();
        match marker {
            // Bullet glyphs live in the bundled bullet font. The position-outside
            // path already asks for it; without the same span here a marker like
            // disclosure-closed (U+25B8) falls back to the element's own font and
            // renders as a missing glyph.
            Marker::Char(char) => {
                builder.push_modified_span(
                    [parley::StyleProperty::FontFamily(BULLET_FONT_FAMILY.into())],
                    CaseTransform::NONE,
                );
                builder.push_generated_text(marker_id, &format!("{char} "));
                builder.pop_span();
            }
            Marker::String(str) => builder.push_generated_text(marker_id, str),
        }
    };
    // The marker is a separate box, so words in the content don't continue from it.
    builder.push_word_boundary();
    let boxes = &mut text_layout.boxes;
    boxes.clear();
    text_layout.fragments.invalidate();

    builder.set_tab_box_ids(TAB_ID);
    build_inline_children(&mut builder, boxes, nodes, root_node);
    let tab_boxes = builder.take_tab_boxes();

    let (text, offset_map) = builder.build_into(&mut text_layout.layout);
    text_layout.text = text;
    text_layout.offset_map = offset_map;

    // Every tab of a text node has the same stops.
    text_layout.tabs.clear();
    let mut last_interval: Option<(u64, f32)> = None;
    for (node, text_index) in tab_boxes {
        let interval = match last_interval {
            Some((last, interval)) if last == node => interval,
            _ => {
                let node_id = NodeId::from_u64(node);
                let styled = nodes[node_id]
                    .primary_styles()
                    .map(|styles| (node_id, styles))
                    .or_else(|| {
                        let parent = nodes[node_id].parent?;
                        Some((parent, nodes[parent].primary_styles()?))
                    });
                styled.map_or(0.0, |(id, styles)| {
                    tab_interval(layout_ctx, font_ctx, scale, id, &styles)
                })
            }
        };
        last_interval = Some((node, interval));
        text_layout.tabs.push(InlineTab {
            node_id: NodeId::from_u64(node),
            text_index,
            interval: bounded(interval).max(0.0),
        });
    }
    return;

    /// The distance between the tab stops of text styled `styles`, in layout pixels.
    fn tab_interval(
        layout_ctx: &mut LayoutContext<TextBrush>,
        font_ctx: &mut FontContext,
        scale: f32,
        span_id: NodeId,
        styles: &ComputedValues,
    ) -> f32 {
        match styles.get_inherited_text().tab_size {
            LengthOrNumber::Length(length) => length.0.px() * scale,
            LengthOrNumber::Number(number) => {
                // A number counts spaces, with their letter and word spacing.
                let mut style = stylo_to_parley::style(span_id, styles);
                style.white_space_collapse = WhiteSpaceCollapse::Preserve;
                let mut builder = layout_ctx.tree_builder(font_ctx, scale, true, &style);
                builder.push_text(" ");
                let mut space = parley::Layout::<TextBrush>::new();
                builder.build_into(&mut space);
                space.break_all_lines(None);
                number.0 * space.full_width()
            }
        }
    }

    fn build_inline_children(
        builder: &mut Builder,
        boxes: &mut Vec<InlineLayoutBox>,
        nodes: &crate::NodeTree,
        node: &crate::Node,
    ) {
        if let Some(before_id) = node.before() {
            build_inline_layout_recursive(builder, boxes, nodes, before_id);
        }
        for &child_id in node.children.iter() {
            build_inline_layout_recursive(builder, boxes, nodes, child_id);
        }
        if let Some(after_id) = node.after() {
            build_inline_layout_recursive(builder, boxes, nodes, after_id);
        }
    }

    fn build_inline_layout_recursive(
        builder: &mut Builder,
        boxes: &mut Vec<InlineLayoutBox>,
        nodes: &crate::NodeTree,
        node_id: NodeId,
    ) {
        let node = &nodes[node_id];

        let style = node.primary_styles();
        let style = style.as_ref();

        let text_transform = style
            .map(|s| stylo_to_parley::case_transform(s))
            .unwrap_or(CaseTransform::NONE);

        match &node.data {
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                // if the input type is hidden, hide it
                if *element_data.name.local == *"input" {
                    if let Some("hidden") = element_data.attr(local_name!("type")) {
                        return;
                    }
                }

                let display = node.display_style().unwrap_or(Display::inline());
                let tag_name = &element_data.name.local;
                match (display.outside(), display.inside()) {
                    (DisplayOutside::None, DisplayInside::None) => {}
                    (DisplayOutside::None, DisplayInside::Contents) => {
                        let properties = style.map(|s| {
                            [
                                parley::StyleProperty::WhiteSpaceCollapse(
                                    stylo_to_parley::white_space_collapse(
                                        s.clone_white_space_collapse(),
                                    ),
                                ),
                                parley::StyleProperty::TextWrapMode(
                                    stylo_to_parley::text_wrap_mode(s.clone_text_wrap_mode()),
                                ),
                                parley::StyleProperty::CollapsedSpace(
                                    stylo_to_parley::collapsed_space(s.clone_text_transform()),
                                ),
                            ]
                        });
                        builder
                            .push_modified_span(properties.into_iter().flatten(), text_transform);
                        build_inline_children(builder, boxes, nodes, node);
                        builder.pop_span();
                    }
                    (DisplayOutside::Inline, DisplayInside::Flow)
                        if !is_inline_box_element(tag_name) =>
                    {
                        if *tag_name == local_name!("br") {
                            // TODO: update span id for br spans
                            builder.push_line_break(node_id.as_u64());
                        } else {
                            let edges = style.map(|s| inline_edges(s)).unwrap_or_default();
                            let has_content = node.before().is_some()
                                || !node.children.is_empty()
                                || node.after().is_some();
                            // An empty element takes up a line only if it takes up width.
                            if !has_content && !edges.horizontal {
                                return;
                            }
                            let style = style
                                .map(|s| stylo_to_parley::style(node.id, s))
                                .unwrap_or_else(|| parley::TextStyle {
                                    white_space_collapse: WhiteSpaceCollapse::Collapse,
                                    ..Default::default()
                                });
                            builder.push_span(style, text_transform);
                            if edges.boxed {
                                let text_index =
                                    builder.push_start_edge_box(edge_box(node_id, true));
                                boxes.push(InlineLayoutBox {
                                    node_id,
                                    text_index,
                                    kind: InlineLayoutBoxKind::Edge { start: true },
                                });
                            }
                            build_inline_children(builder, boxes, nodes, node);
                            if edges.boxed {
                                let text_index =
                                    builder.push_end_edge_box(edge_box(node_id, false));
                                boxes.push(InlineLayoutBox {
                                    node_id,
                                    text_index,
                                    kind: InlineLayoutBoxKind::Edge { start: false },
                                });
                            }
                            builder.pop_span();
                        }
                    }
                    (_, _) => {
                        let id = node_id.as_u64();
                        let position = style
                            .map(|s| s.clone_position())
                            .unwrap_or(PositionProperty::Static);
                        let float = style.map(|s| s.clone_float()).unwrap_or(Float::None);
                        let (kind, text_index) = if position.is_absolutely_positioned() {
                            (
                                InlineLayoutBoxKind::Absolute,
                                builder.push_out_of_flow_box(id),
                            )
                        } else if cfg!(feature = "floats") && float.is_floating() {
                            let floated_box = FloatedBox { id, index: 0 };
                            (
                                InlineLayoutBoxKind::Floated,
                                builder.push_floated_box(id, floated_box),
                            )
                        } else {
                            let inline_box = InlineBox {
                                id,
                                index: 0,
                                width: 0.0,
                                height: 0.0,
                                baseline: None,
                                vertical_align: style
                                    .map(|s| stylo_to_parley::vertical_align(s))
                                    .unwrap_or_default(),
                            };
                            (
                                InlineLayoutBoxKind::Inline,
                                builder.push_inline_box(id, inline_box),
                            )
                        };
                        boxes.push(InlineLayoutBox {
                            node_id,
                            text_index,
                            kind,
                        });
                    }
                };
            }
            NodeData::Text(data) => builder.push_text(node_id.as_u64(), &data.content),
            NodeData::Comment { .. } => {
                // node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            }
            NodeData::Document(_) => unreachable!(),
        }
    }

    /// The box of an inline element's start or end edge, whose width layout sets.
    fn edge_box(node_id: NodeId, start: bool) -> InlineBox {
        InlineBox {
            id: InlineBoxRole::edge_id(node_id, start),
            index: 0,
            width: 0.0,
            height: 0.0,
            baseline: None,
            vertical_align: Default::default(),
        }
    }
}
