//! The characters that mark the inline boxes standing for something other than an atomic
//! inline: the edges of an inline element (its margin, border and padding) and the advance of
//! a preserved tab.
//!
//! Parley allows a line to break on both sides of every inline box, and takes no per-box
//! break condition. Each such box therefore follows a mark in the layout text, which
//! [`box_line_breaks`] recognises. The marks are invisible format characters: they have no
//! advance and pick no font.

use parley::LineBreakContext;

use super::INLINE_BOX_CHAR;

/// Precedes the box holding the start edge of an inline element.
pub const START_EDGE_MARK: char = '\u{2063}';
/// Precedes the box holding the end edge of an inline element.
pub const END_EDGE_MARK: char = '\u{2064}';
/// Like [`END_EDGE_MARK`], where the content before the edge allows a line break after it.
pub const END_EDGE_BREAK_MARK: char = '\u{2061}';
/// Precedes the box that advances a preserved tab to its tab stop.
pub const TAB_MARK: char = '\u{2062}';

/// Whether `c` marks the inline box after it.
pub fn is_box_mark(c: char) -> bool {
    matches!(
        c,
        START_EDGE_MARK | END_EDGE_MARK | END_EDGE_BREAK_MARK | TAB_MARK
    )
}

/// Keeps the boxes of edges and tabs from adding or removing line break opportunities.
pub(crate) fn box_line_breaks(context: LineBreakContext) -> Option<bool> {
    let LineBreakContext {
        before_before,
        before,
        after,
        ..
    } = context;
    match (before, after) {
        // An edge or tab stays with what precedes it...
        (_, END_EDGE_MARK | END_EDGE_BREAK_MARK | TAB_MARK) => Some(false),
        // ...and a mark stays with its box.
        (_, INLINE_BOX_CHAR) if is_box_mark(before) => Some(false),
        (INLINE_BOX_CHAR, _) => match before_before {
            Some(START_EDGE_MARK) => Some(false),
            Some(END_EDGE_MARK) => Some(after == INLINE_BOX_CHAR || is_ideograph(after)),
            Some(END_EDGE_BREAK_MARK | TAB_MARK) => Some(after != ' '),
            // An atomic inline: only its boundary with a start edge is decided here.
            _ => (after == START_EDGE_MARK).then_some(true),
        },
        // A start edge stays with what follows it, so the break it allows is the one that
        // the text before it would have allowed.
        (_, START_EDGE_MARK) => Some(
            matches!(before, ' ' | '\t' | '-' | '\u{200B}' | '\u{3000}') || is_ideograph(before),
        ),
        _ => None,
    }
}

/// Whether a line may break on either side of `c` without any space.
fn is_ideograph(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x3FFFF
    )
}
