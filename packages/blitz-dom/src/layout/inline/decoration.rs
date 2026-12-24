//! The boxes of non-atomic inline elements (their margin, border and padding) and the tab
//! stops of preserved tabs.

use blitz_traits::node_id::NodeId;
use parley::{Alignment, AlignmentOptions, Layout, PositionedLayoutItem};
use style::computed_values::direction::T as Direction;
use style::properties::ComputedValues;
use style::values::computed::CSSPixelLength;
use stylo_taffy::{CopyStyleGetters as _, StyleFlags, TaffyStyloStyle};
use taffy::{CoreStyle as _, ResolveOrZero as _};

use crate::Node;
use crate::layout::resolve_calc_value;
use crate::node::TextBrush;
use crate::text::parley::{InlineBoxRole, InlineTab};

/// Which parts of an inline element's box model are there to lay out and paint.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct InlineEdges {
    /// A horizontal margin, border or padding, which takes up space in the line.
    pub horizontal: bool,
    /// Any horizontal edge, vertical border or padding, or rounded corner. Such an element
    /// is painted as a box, and needs to know which lines its two ends are on.
    pub boxed: bool,
}

pub(crate) fn inline_edges(style: &ComputedValues) -> InlineEdges {
    let taffy_style = TaffyStyloStyle::new(style, StyleFlags::empty());
    // Only whether each length is zero matters, so any basis will do for percentages.
    let basis = Some(1000.0);
    let margin = taffy_style
        .margin()
        .resolve_or_zero(basis, resolve_calc_value);
    let padding = taffy_style
        .padding()
        .resolve_or_zero(basis, resolve_calc_value);
    let border = taffy_style
        .border()
        .resolve_or_zero(basis, resolve_calc_value);

    let horizontal = [
        margin.left,
        margin.right,
        padding.left,
        padding.right,
        border.left,
        border.right,
    ]
    .iter()
    .any(|&width| width != 0.0);

    let radii = style.get_border();
    let rounded = [
        &radii.border_top_left_radius,
        &radii.border_top_right_radius,
        &radii.border_bottom_right_radius,
        &radii.border_bottom_left_radius,
    ]
    .iter()
    .any(|radius| radius.0.width.0.resolve(CSSPixelLength::new(1000.0)).px() != 0.0);

    InlineEdges {
        horizontal,
        boxed: horizontal
            || rounded
            || padding.top != 0.0
            || padding.bottom != 0.0
            || border.top != 0.0
            || border.bottom != 0.0,
    }
}

/// Whether the start (or else end) edge of an inline element styled `style` is its left one.
pub(crate) fn edge_is_left(style: &ComputedValues, start: bool) -> bool {
    (style.clone_direction() == Direction::Ltr) == start
}

/// Sets the width of each tab's box so that what follows it starts at the next tab stop,
/// counted from the start of the line's content. The other boxes must have their widths.
///
/// Stops are those of the unwrapped line: after a soft wrap (`pre-wrap`) they are counted
/// from the start of the paragraph line that was wrapped.
pub(crate) fn place_tab_stops(layout: &mut Layout<TextBrush>, tabs: &[InlineTab]) {
    let box_count = layout.inline_boxes().len();
    for index in 0..box_count {
        layout.edit_inline_box(index, |ibox| {
            if matches!(InlineBoxRole::of(ibox.id), InlineBoxRole::Tab(_)) {
                ibox.width = 0.0;
            }
        });
    }
    // Left alignment keeps positions finite with no width to align in. The caller sets the
    // real alignment before breaking the lines it keeps.
    layout.set_alignment(Alignment::Left, AlignmentOptions::default());
    layout.break_all_lines(None);

    let is_rtl = layout.is_rtl();
    let mut widths = vec![0.0; tabs.len()];
    for line in layout.lines() {
        let metrics = *line.metrics();
        let mut positions: Vec<(usize, f32)> = line
            .items()
            .filter_map(|item| match item {
                PositionedLayoutItem::InlineBox(ibox) => match InlineBoxRole::of(ibox.id) {
                    InlineBoxRole::Tab(tab) => {
                        let from_start = if is_rtl {
                            metrics.inline_min_coord + metrics.offset + metrics.advance - ibox.x
                                + metrics.indent
                        } else {
                            ibox.x - metrics.inline_min_coord
                        };
                        Some((tab, from_start))
                    }
                    _ => None,
                },
                PositionedLayoutItem::GlyphRun(_) => None,
            })
            .collect();
        if is_rtl {
            positions.reverse();
        }

        // Each tab moves those after it on the line.
        let mut shift = 0.0;
        for (tab, from_start) in positions {
            let interval = tabs[tab].interval;
            if interval <= 0.0 {
                continue;
            }
            let position = from_start + shift;
            // A position within rounding of a stop counts as on it.
            let stop = ((position / interval + 1e-3).floor() + 1.0) * interval;
            widths[tab] = stop - position;
            shift += widths[tab];
        }
    }

    for index in 0..box_count {
        layout.edit_inline_box(index, |ibox| {
            if let InlineBoxRole::Tab(tab) = InlineBoxRole::of(ibox.id) {
                ibox.width = widths[tab];
            }
        });
    }
}

/// The part on one line of the box of a non-atomic inline element that has edges.
#[derive(Clone, Copy, Debug)]
pub struct InlineBoxFragment {
    pub node_id: NodeId,
    /// The border box, in layout (device) pixels from the inline root's content box origin,
    /// not counting the layout's `block_offset`.
    pub rect: taffy::Rect<f32>,
    /// Whether the box's left border and corners are on this line: an element wrapped over
    /// lines is sliced (`box-decoration-break: slice`).
    pub has_left_edge: bool,
    pub has_right_edge: bool,
}

/// A fragment while its line is walked.
struct PartialFragment {
    fragment: InlineBoxFragment,
    /// The baseline, ascent and descent of the text giving the box its content area, and
    /// whether that is the element's own text.
    text: Option<(f32, f32, f32, bool)>,
}

impl Node {
    /// The fragments of every inline element with edges laid out by this inline root, line by
    /// line, each element after its ancestors (the order to paint them in).
    pub fn inline_box_fragments(&self) -> Vec<InlineBoxFragment> {
        let mut fragments = Vec::new();
        if !self.flags.is_inline_root() {
            return fragments;
        }
        let Some(inline_layout) = self
            .element_data()
            .and_then(|el| el.inline_layout_data.as_ref())
        else {
            return fragments;
        };
        if !inline_layout.has_inline_edges() {
            return fragments;
        }
        let layout = &inline_layout.layout;
        let scale = layout.scale();
        let percent_basis = Some(self.unrounded_layout().content_box_width());

        let mut line_fragments: Vec<PartialFragment> = Vec::new();
        let mut chain: Vec<&Node> = Vec::new();
        for line in layout.lines() {
            // White space hanging at the end of a line is in no box.
            let metrics = *line.metrics();
            let start = metrics.inline_min_coord + metrics.offset;
            let (visible_left, visible_right) = if layout.is_rtl() {
                (start + metrics.hanging_advance, f32::INFINITY)
            } else {
                (
                    f32::NEG_INFINITY,
                    start + metrics.advance - metrics.hanging_advance,
                )
            };
            for item in line.items() {
                let (owner, x0, x1, text, edge) = match item {
                    PositionedLayoutItem::GlyphRun(run) => {
                        // Marks and tabs take no width and have no text of their own.
                        if run.advance() <= 0.0 {
                            continue;
                        }
                        let metrics = run.run().font_metrics();
                        let text = (run.baseline(), metrics.ascent, metrics.descent);
                        let x0 = run.offset().max(visible_left);
                        let x1 = (run.offset() + run.advance()).min(visible_right);
                        (Some(run.style().brush.id), x0, x1.max(x0), Some(text), None)
                    }
                    PositionedLayoutItem::InlineBox(ibox) => {
                        let (owner, edge) = match InlineBoxRole::of(ibox.id) {
                            // An atomic inline is a box of its own inside its parents'.
                            InlineBoxRole::Atomic(id) => {
                                (self.tree().get(id).and_then(|node| node.parent), None)
                            }
                            InlineBoxRole::Edge { node_id, start } => {
                                (Some(node_id), Some((node_id, start)))
                            }
                            InlineBoxRole::Tab(tab) => {
                                (inline_layout.tabs.get(tab).map(|tab| tab.node_id), None)
                            }
                        };
                        (owner, ibox.x, ibox.x + ibox.width, None, edge)
                    }
                };

                chain.clear();
                let mut current = owner;
                while let Some(node) = current.and_then(|id| self.tree().get(id)) {
                    if node.id == self.id || node.flags.is_inline_root() {
                        break;
                    }
                    if node.is_boxed_inline() {
                        chain.push(node);
                    }
                    current = node.parent;
                }

                // Outermost first, so that a parent is listed before its children.
                for node in chain.iter().rev() {
                    let index = line_fragments
                        .iter()
                        .position(|partial| partial.fragment.node_id == node.id)
                        .unwrap_or_else(|| {
                            line_fragments.push(PartialFragment {
                                fragment: InlineBoxFragment {
                                    node_id: node.id,
                                    rect: taffy::Rect {
                                        left: f32::INFINITY,
                                        right: f32::NEG_INFINITY,
                                        top: 0.0,
                                        bottom: 0.0,
                                    },
                                    has_left_edge: false,
                                    has_right_edge: false,
                                },
                                text: None,
                            });
                            line_fragments.len() - 1
                        });
                    let partial = &mut line_fragments[index];
                    let (mut left, mut right) = (x0, x1);
                    // The element's own edge: its margin is outside its border box.
                    if let Some((edge_node, start)) = edge
                        && edge_node == node.id
                        && let Some(primary) = node.primary_styles()
                    {
                        let style: &ComputedValues = &primary;
                        let margin = TaffyStyloStyle::new(style, StyleFlags::empty())
                            .margin()
                            .resolve_or_zero(percent_basis, resolve_calc_value);
                        if edge_is_left(style, start) {
                            left += margin.left * scale;
                            partial.fragment.has_left_edge = true;
                        } else {
                            right -= margin.right * scale;
                            partial.fragment.has_right_edge = true;
                        }
                    }
                    let rect = &mut partial.fragment.rect;
                    rect.left = rect.left.min(left);
                    rect.right = rect.right.max(right);

                    if let Some((baseline, ascent, descent)) = text {
                        let own = owner == Some(node.id);
                        if partial.text.is_none_or(|(.., had_own)| own && !had_own) {
                            partial.text = Some((baseline, ascent, descent, own));
                        }
                    }
                }
            }

            for partial in line_fragments.drain(..) {
                let PartialFragment {
                    mut fragment, text, ..
                } = partial;
                let Some(primary) = self
                    .tree()
                    .get(fragment.node_id)
                    .and_then(|node| node.primary_styles())
                else {
                    continue;
                };
                let style: &ComputedValues = &primary;
                let taffy_style = TaffyStyloStyle::new(style, StyleFlags::empty());
                let padding = taffy_style
                    .padding()
                    .resolve_or_zero(percent_basis, resolve_calc_value);
                let border = taffy_style
                    .border()
                    .resolve_or_zero(percent_basis, resolve_calc_value);
                // Vertical padding and border surround the font's content area, and don't
                // change the line's height.
                let (top, bottom) = match text {
                    Some((baseline, ascent, descent, _)) => (baseline - ascent, baseline + descent),
                    None => (
                        metrics.content_block_min_coord,
                        metrics.content_block_max_coord,
                    ),
                };
                fragment.rect.top = top - (padding.top + border.top) * scale;
                fragment.rect.bottom = bottom + (padding.bottom + border.bottom) * scale;
                fragments.push(fragment);
            }
        }
        fragments
    }
}
