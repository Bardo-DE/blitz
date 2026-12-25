use blitz_traits::node_id::NodeId;
use parley::ContentWidths;
use parley_web::{START_EDGE_MARK, is_box_mark};

use super::TextBrush;
use crate::layout::inline::{FragmentCache, FragmentWork};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineLayoutBoxKind {
    Inline,
    Floated,
    Absolute,
    /// The margin, border and padding at the start or end edge of a non-atomic inline
    /// element, which `node_id` is. It is an in-flow box to Parley, but no node's layout box.
    Edge {
        start: bool,
    },
}

/// The box after a preserved tab, which advances it to its tab stop.
#[derive(Clone, Copy)]
pub(crate) struct InlineTab {
    /// The text node the tab is in.
    pub node_id: NodeId,
    /// The byte index in the layout text of the box's U+FFFC.
    pub text_index: usize,
    /// The distance between tab stops, in layout pixels.
    pub interval: f32,
}

// Parley's box ids are node ids for atomic boxes. These bits, far above any node id's
// version, mark the other boxes.
const START_EDGE_ID: u64 = 1 << 63;
const END_EDGE_ID: u64 = 1 << 62;
pub(crate) const TAB_ID: u64 = START_EDGE_ID | END_EDGE_ID;

/// What a Parley inline box stands for.
#[derive(Clone, Copy)]
pub(crate) enum InlineBoxRole {
    /// The atomic inline with this node id.
    Atomic(NodeId),
    /// The start or end edge of the inline element `node_id`.
    Edge { node_id: NodeId, start: bool },
    /// The advance of the tab at this index of [`TextLayout::tabs`].
    Tab(usize),
}

impl InlineBoxRole {
    pub(crate) fn of(id: u64) -> Self {
        let node_id = NodeId::from_u64(id & !TAB_ID);
        match id & TAB_ID {
            0 => Self::Atomic(node_id),
            START_EDGE_ID => Self::Edge {
                node_id,
                start: true,
            },
            END_EDGE_ID => Self::Edge {
                node_id,
                start: false,
            },
            _ => Self::Tab((id & !TAB_ID) as usize),
        }
    }

    pub(crate) fn edge_id(node_id: NodeId, start: bool) -> u64 {
        node_id.as_u64() | if start { START_EDGE_ID } else { END_EDGE_ID }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct InlineLayoutBox {
    pub node_id: NodeId,
    pub text_index: usize,
    pub kind: InlineLayoutBoxKind,
}

#[derive(Clone, Default)]
pub struct TextLayout {
    pub text: String,
    pub content_widths: Option<ContentWidths>,
    pub layout: parley::layout::Layout<TextBrush>,
    pub(crate) boxes: Vec<InlineLayoutBox>,
    /// The preserved tabs, in text order.
    pub(crate) tabs: Vec<InlineTab>,
    /// Where the inline elements of `layout` are.
    pub(crate) fragments: FragmentCache,
    /// Block-axis offset (in CSS px) of the line boxes from the top of the container's content
    /// box, as applied by `align-content`.
    pub block_offset: f32,
    /// The out-of-flow positions for which some inline span with an inline box below it is a
    /// containing block (as `SPAN_*_CB` flags). The inline root claims those boxes in its place.
    /// Set by each `RunMode::PerformLayout` run of inline layout.
    pub span_cb_flags: stylo_taffy::StyleFlags,
    /// Offset (in physical CSS px) of the unrounded content box origin from the rounded one in
    /// `final_layout`. Paint draws text from the unrounded origin so that it keeps its sub-pixel
    /// position while box edges stay snapped. Set by the layout rounding pass.
    pub content_box_subpixel_offset: taffy::Point<f32>,
    /// Maps DOM offsets in the formatting context to byte offsets in `text`.
    pub offset_map: TextOffsetMap,
    /// The `text-overflow` marker for lines that overflow the content box, set by inline
    /// layout when the inline root clips its content and asks for a marker.
    pub text_overflow: Option<TextOverflowMarker>,
}

/// A `text-overflow` marker (e.g. `…`) and where it cuts each line.
///
/// Truncation is a rendering effect: the layout keeps the full text (for hit testing,
/// selection and scrollable overflow), and paint draws only the glyphs before the cut,
/// followed by the marker.
#[derive(Clone, Default)]
pub struct TextOverflowMarker {
    /// The marker laid out on a single line in the block container's style. Its brush is
    /// the block container, whose colour paint uses.
    pub layout: parley::layout::Layout<TextBrush>,
    /// One entry per line of the inline layout: `None` when the line fits.
    pub lines: Vec<Option<TextOverflowCut>>,
}

/// Where a line that overflows its content box is cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOverflowCut {
    /// How many glyphs of the line (in visual order, across its glyph runs) are kept.
    /// The cut always falls between clusters.
    pub glyphs_kept: usize,
    /// The x at which the marker starts (the end of the kept content), in the same
    /// coordinates as the line's glyphs.
    pub marker_x: f32,
}

impl TextLayout {
    pub fn new() -> Self {
        Default::default()
    }

    /// How much work finding this layout's inline fragments has taken.
    pub fn fragment_work(&self) -> FragmentWork {
        self.fragments.work()
    }

    pub fn content_widths(&mut self) -> ContentWidths {
        *self
            .content_widths
            .get_or_insert_with(|| self.layout.calculate_content_widths())
    }

    /// Whether the character at `byte_index` of `text` stands for a box rather than being part
    /// of the document's text: the U+FFFC of an in-flow box (an atomic inline, the edge of an
    /// inline element, or the advance of a tab), or the mark before the last two.
    pub fn is_inline_box_char(&self, byte_index: usize) -> bool {
        let Some(c) = self
            .text
            .get(byte_index..)
            .and_then(|rest| rest.chars().next())
        else {
            return false;
        };
        let box_index = match c {
            INLINE_BOX_CHAR => byte_index,
            c if is_box_mark(c) => byte_index + c.len_utf8(),
            _ => return false,
        };
        self.tabs
            .binary_search_by_key(&box_index, |tab| tab.text_index)
            .is_ok()
            || self.boxes.iter().any(|b| {
                b.text_index == box_index
                    && matches!(
                        b.kind,
                        InlineLayoutBoxKind::Inline | InlineLayoutBoxKind::Edge { .. }
                    )
            })
    }

    /// Whether the character at `byte_index` of `text` is the U+FFFC or the mark of the box
    /// for an inline element's edge.
    pub(crate) fn is_edge_box_char(&self, byte_index: usize) -> bool {
        self.boxes.iter().any(|b| {
            matches!(b.kind, InlineLayoutBoxKind::Edge { .. })
                && (b.text_index == byte_index
                    || (byte_index < b.text_index
                        && b.text_index - byte_index == START_EDGE_MARK.len_utf8()))
        })
    }

    /// Whether any inline element has edge boxes in this layout.
    pub(crate) fn has_inline_edges(&self) -> bool {
        self.boxes
            .iter()
            .any(|b| matches!(b.kind, InlineLayoutBoxKind::Edge { .. }))
    }

    /// The text node of the tab whose box has the Parley id `id`, if it is a tab's box.
    pub fn tab_node(&self, id: u64) -> Option<NodeId> {
        match InlineBoxRole::of(id) {
            InlineBoxRole::Tab(index) => self.tabs.get(index).map(|tab| tab.node_id),
            _ => None,
        }
    }

    /// The byte index in `text` of the U+FFFC character that stands in for `node_id`, if it is
    /// an in-flow inline box of this layout.
    pub fn inline_box_char_index(&self, node_id: NodeId) -> Option<usize> {
        self.boxes
            .iter()
            .find(|b| b.node_id == node_id && b.kind == InlineLayoutBoxKind::Inline)
            .map(|b| b.text_index)
    }

    /// The byte index and node id of each box that is a node's own (atomic, floated or
    /// absolutely positioned), in document order.
    pub fn boxes_in_document_order(&self) -> impl Iterator<Item = (usize, NodeId)> + '_ {
        self.boxes
            .iter()
            .filter(|b| !matches!(b.kind, InlineLayoutBoxKind::Edge { .. }))
            .map(|b| (b.text_index, b.node_id))
    }
}

pub use parley_web::{INLINE_BOX_CHAR, TextOffsetMap};

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextLayout")
    }
}
