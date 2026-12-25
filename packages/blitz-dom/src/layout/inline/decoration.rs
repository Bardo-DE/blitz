//! The boxes of non-atomic inline elements (their margin, border and padding) and the tab
//! stops of preserved tabs.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use blitz_traits::node_id::NodeId;
use parley::{Alignment, AlignmentOptions, Layout, PositionedLayoutItem};
use smallvec::SmallVec;
use style::computed_values::direction::T as Direction;
use style::properties::ComputedValues;
use style::values::computed::CSSPixelLength;
use stylo_taffy::{CopyStyleGetters as _, StyleFlags, TaffyStyloStyle};
use taffy::{CoreStyle as _, ResolveOrZero as _};

use crate::Node;
use crate::layout::resolve_calc_value;
use crate::node::{TextBrush, TextLayout};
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
            // A tiny interval counts more stops than a float holds.
            widths[tab] = bounded(stop - position).max(0.0);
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

/// The longest length, in pixels, of an inline edge or a tab: a page can ask for any, and
/// infinities subtract to NaN, on which line breaking makes no progress.
const MAX_INLINE_LENGTH: f32 = (1 << 25) as f32;

/// `length` within [`MAX_INLINE_LENGTH`] of zero, and zero for NaN.
pub(crate) fn bounded(length: f32) -> f32 {
    if length.is_nan() {
        0.0
    } else {
        length.clamp(-MAX_INLINE_LENGTH, MAX_INLINE_LENGTH)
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

/// Where the non-atomic inline elements of one inline layout are.
#[derive(Default)]
pub struct InlineFragments {
    boxes: Vec<InlineBoxFragment>,
    /// Each element's rects, one for each line it is on, placed as
    /// [`InlineBoxFragment::rect`] is.
    rects: HashMap<NodeId, SmallVec<[taffy::Rect<f32>; 1]>>,
    /// The line items and elements visited to find them.
    steps: usize,
}

impl InlineFragments {
    /// The boxes of the elements with edges, line by line, each element after its ancestors
    /// (the order to paint them in).
    pub fn boxes(&self) -> &[InlineBoxFragment] {
        &self.boxes
    }

    /// The rect of `node_id` on each line it is on: its border box if it has edges, else
    /// what its content takes of the line.
    pub fn rects(&self, node_id: NodeId) -> &[taffy::Rect<f32>] {
        self.rects
            .get(&node_id)
            .map(|rects| rects.as_slice())
            .unwrap_or_default()
    }
}

/// The [`InlineFragments`] of a text layout, found when first asked for and kept until the
/// layout changes.
#[derive(Default)]
pub(crate) struct FragmentCache {
    fragments: OnceLock<InlineFragments>,
    builds: AtomicUsize,
}

/// A copy of a layout finds its own.
impl Clone for FragmentCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// How much work finding a text layout's [`InlineFragments`] has taken.
#[derive(Clone, Copy, Debug)]
pub struct FragmentWork {
    /// How often they have been found.
    pub builds: usize,
    /// The line items and elements visited to find those now kept.
    pub steps: usize,
}

impl FragmentCache {
    pub(crate) fn invalidate(&mut self) {
        self.fragments = OnceLock::new();
    }

    pub(crate) fn work(&self) -> FragmentWork {
        FragmentWork {
            builds: self.builds.load(Ordering::Relaxed),
            steps: self.fragments.get().map_or(0, |found| found.steps),
        }
    }
}

/// A horizontal extent.
#[derive(Clone, Copy)]
struct Span {
    left: f32,
    right: f32,
}

fn widen(span: &mut Option<Span>, other: Option<Span>) {
    if let Some(other) = other {
        *span = Some(span.map_or(other, |span| Span {
            left: span.left.min(other.left),
            right: span.right.max(other.right),
        }));
    }
}

fn union(rect: &mut Option<taffy::Rect<f32>>, other: Option<taffy::Rect<f32>>) {
    if let Some(other) = other {
        *rect = Some(rect.map_or(other, |rect| taffy::Rect {
            left: rect.left.min(other.left),
            top: rect.top.min(other.top),
            right: rect.right.max(other.right),
            bottom: rect.bottom.max(other.bottom),
        }));
    }
}

/// The baseline, ascent and descent of a run of text.
type TextMetrics = (f32, f32, f32);

/// The earlier in the line of two texts, each with its item's position.
fn earlier(
    a: Option<(usize, TextMetrics)>,
    b: Option<(usize, TextMetrics)>,
) -> Option<(usize, TextMetrics)> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// What one line holds of an element.
struct LineElement {
    node_id: NodeId,
    /// The index of its parent element among the line's, which comes before it.
    parent: Option<usize>,
    boxed: bool,
    /// The extent of its border box, its own margins left out.
    border_box: Option<Span>,
    /// The same with its margins, which are inside its parent's box.
    margin_box: Option<Span>,
    /// What its content takes of the line, for an element without edges.
    content: Option<taffy::Rect<f32>>,
    /// The first of its own text, else of any text inside it, gives a box its content area.
    own_text: Option<(usize, TextMetrics)>,
    first_text: Option<(usize, TextMetrics)>,
    has_left_edge: bool,
    has_right_edge: bool,
}

impl Node {
    /// Where the non-atomic inline elements that this inline root lays out are. Found once
    /// for each layout of its lines.
    pub fn inline_fragments(&self) -> Option<&InlineFragments> {
        if !self.flags.is_inline_root() {
            return None;
        }
        let inline_layout = self.element_data()?.inline_layout_data.as_deref()?;
        let cache = &inline_layout.fragments;
        Some(cache.fragments.get_or_init(|| {
            cache.builds.fetch_add(1, Ordering::Relaxed);
            self.find_inline_fragments(inline_layout)
        }))
    }

    /// [`InlineFragments::boxes`] of this inline root.
    pub fn inline_box_fragments(&self) -> &[InlineBoxFragment] {
        self.inline_fragments()
            .map(InlineFragments::boxes)
            .unwrap_or_default()
    }

    fn find_inline_fragments(&self, inline_layout: &TextLayout) -> InlineFragments {
        let mut found = InlineFragments::default();
        let layout = &inline_layout.layout;
        let scale = layout.scale();
        let percent_basis = Some(self.unrounded_layout().content_box_width());
        let has_edges = inline_layout.has_inline_edges();

        // The elements on the line being walked, each after its parent.
        let mut elements: Vec<LineElement> = Vec::new();
        let mut index: HashMap<NodeId, usize> = HashMap::new();
        let mut unseen: Vec<&Node> = Vec::new();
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
            let line_block = (metrics.block_min_coord, metrics.block_max_coord);
            elements.clear();
            index.clear();
            for (order, item) in line.items().enumerate() {
                found.steps += 1;
                // `extent` is what the item adds to the boxes around it, and `content` what it
                // takes of the line.
                let (owner, extent, content, text, edge) = match item {
                    PositionedLayoutItem::GlyphRun(run) => {
                        let (x0, x1) = (run.offset(), run.offset() + run.advance());
                        let content = taffy::Rect {
                            left: x0,
                            top: line_block.0,
                            right: x1,
                            bottom: line_block.1,
                        };
                        // Marks and tabs take no width and have no text of their own.
                        let visible = (run.advance() > 0.0).then(|| {
                            let left = x0.max(visible_left);
                            Span {
                                left,
                                right: x1.min(visible_right).max(left),
                            }
                        });
                        let font = run.run().font_metrics();
                        let text =
                            visible.map(|_| (order, (run.baseline(), font.ascent, font.descent)));
                        (Some(run.style().brush.id), visible, content, text, None)
                    }
                    PositionedLayoutItem::InlineBox(ibox) => {
                        let (owner, edge, block) = match InlineBoxRole::of(ibox.id) {
                            // An atomic inline is a box of its own inside its parents'.
                            InlineBoxRole::Atomic(id) => (
                                self.tree().get(id).and_then(|node| node.parent),
                                None,
                                (ibox.y, ibox.y + ibox.height),
                            ),
                            InlineBoxRole::Edge { node_id, start } => {
                                (Some(node_id), Some(start), line_block)
                            }
                            // The tab is its text node's, which is no element.
                            InlineBoxRole::Tab(tab) => (
                                inline_layout
                                    .tabs
                                    .get(tab)
                                    .and_then(|tab| self.tree().get(tab.node_id))
                                    .and_then(|node| node.parent),
                                None,
                                line_block,
                            ),
                        };
                        let extent = Span {
                            left: ibox.x,
                            right: ibox.x + ibox.width,
                        };
                        let content = taffy::Rect {
                            left: extent.left,
                            top: block.0,
                            right: extent.right,
                            bottom: block.1,
                        };
                        (owner, Some(extent), content, None, edge)
                    }
                };

                // Add the owner and those of its ancestors not yet on the line.
                let mut current = owner;
                let mut known = None;
                while let Some(node) = current.and_then(|id| self.tree().get(id)) {
                    if node.id == self.id || node.flags.is_inline_root() {
                        break;
                    }
                    if let Some(&at) = index.get(&node.id) {
                        known = Some(at);
                        break;
                    }
                    unseen.push(node);
                    current = node.parent;
                }
                while let Some(node) = unseen.pop() {
                    found.steps += 1;
                    index.insert(node.id, elements.len());
                    elements.push(LineElement {
                        node_id: node.id,
                        parent: known,
                        boxed: has_edges && node.is_boxed_inline(),
                        border_box: None,
                        margin_box: None,
                        content: None,
                        own_text: None,
                        first_text: None,
                        has_left_edge: false,
                        has_right_edge: false,
                    });
                    known = Some(elements.len() - 1);
                }
                let Some(at) = known else {
                    continue;
                };

                let element = &mut elements[at];
                union(&mut element.content, Some(content));
                element.own_text = earlier(element.own_text, text);
                element.first_text = earlier(element.first_text, text);
                widen(&mut element.margin_box, extent);
                let mut border_box = extent;
                // The element's own edge: its margin is outside its border box.
                if let Some(start) = edge
                    && element.boxed
                    && let Some(border_box) = border_box.as_mut()
                    && let Some(primary) = self
                        .tree()
                        .get(element.node_id)
                        .and_then(|node| node.primary_styles())
                {
                    let style: &ComputedValues = &primary;
                    let margin = TaffyStyloStyle::new(style, StyleFlags::empty())
                        .margin()
                        .resolve_or_zero(percent_basis, resolve_calc_value);
                    if edge_is_left(style, start) {
                        border_box.left += bounded(margin.left * scale);
                        element.has_left_edge = true;
                    } else {
                        border_box.right -= bounded(margin.right * scale);
                        element.has_right_edge = true;
                    }
                }
                widen(&mut element.border_box, border_box);
            }

            // Children come after their parents, so each is complete when it is added to its own.
            for at in (0..elements.len()).rev() {
                found.steps += 1;
                let child = &elements[at];
                let Some(parent) = child.parent else {
                    continue;
                };
                let (margin_box, content, first_text) =
                    (child.margin_box, child.content, child.first_text);
                let parent = &mut elements[parent];
                widen(&mut parent.border_box, margin_box);
                widen(&mut parent.margin_box, margin_box);
                union(&mut parent.content, content);
                parent.first_text = earlier(parent.first_text, first_text);
            }

            for element in &elements {
                let rect = if element.boxed {
                    let Some(span) = element.border_box else {
                        continue;
                    };
                    let Some(primary) = self
                        .tree()
                        .get(element.node_id)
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
                    let (top, bottom) = match element.own_text.or(element.first_text) {
                        Some((_, (baseline, ascent, descent))) => {
                            (baseline - ascent, baseline + descent)
                        }
                        None => (
                            metrics.content_block_min_coord,
                            metrics.content_block_max_coord,
                        ),
                    };
                    let rect = taffy::Rect {
                        left: span.left,
                        top: top - bounded((padding.top + border.top) * scale),
                        right: span.right,
                        bottom: bottom + bounded((padding.bottom + border.bottom) * scale),
                    };
                    found.boxes.push(InlineBoxFragment {
                        node_id: element.node_id,
                        rect,
                        has_left_edge: element.has_left_edge,
                        has_right_edge: element.has_right_edge,
                    });
                    rect
                } else {
                    let Some(rect) = element.content else {
                        continue;
                    };
                    rect
                };
                found.rects.entry(element.node_id).or_default().push(rect);
            }
        }
        found
    }
}
