//! The Parley text backend.

pub(crate) mod document;
pub(crate) mod inline;
pub(crate) mod stylo_to_parley;

use blitz_traits::node_id::NodeId;

pub use inline::{INLINE_BOX_CHAR, TextLayout, TextOffsetMap, TextOverflowCut, TextOverflowMarker};
pub(crate) use inline::{InlineBoxRole, InlineLayoutBox, InlineLayoutBoxKind, InlineTab, TAB_ID};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
/// Parley Brush type for Blitz which contains the Blitz node id
pub struct TextBrush {
    /// The node id for the span
    pub id: NodeId,
}

impl TextBrush {
    pub(crate) fn from_id(id: NodeId) -> Self {
        Self { id }
    }
}
