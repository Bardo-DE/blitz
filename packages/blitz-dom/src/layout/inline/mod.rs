mod build;
mod decoration;
mod layout;

pub(crate) use build::build_inline_layout_into;
pub(crate) use decoration::{FragmentCache, bounded};
pub use decoration::{FragmentWork, InlineBoxFragment, InlineFragments};
pub(crate) use decoration::{edge_is_left, inline_edges, place_tab_stops};
