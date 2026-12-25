//! The value, text and selection of a native text input.

use accesskit::{Node as AccessKitNode, NodeId, TextSelection};

use super::text_runs::TextRuns;
use crate::{BaseDocument, Node, Point, local_name};

/// Where the text of the input `node` is laid out from, in physical pixels of the window.
fn text_origin(doc: &BaseDocument, node: &Node, origin: Point<f64>) -> Option<Point<f64>> {
    let input = node.element_data()?.text_input_data()?;
    let rect = doc.get_client_bounding_rect(node.id)?;
    let layout = node.unrounded_layout();
    let scale = doc.viewport().scale_f64();
    let scroll = f64::from(input.scroll_offset);
    let (scroll_x, scroll_y) = if input.is_multiline {
        (0.0, scroll)
    } else {
        (scroll, 0.0)
    };
    let x = origin.x + rect.x + f64::from(layout.border.left + layout.padding.left) - scroll_x;
    let y = origin.y + rect.y + f64::from(layout.border.top + layout.padding.top) - scroll_y
        + node.text_input_v_centering_offset();
    Some(Point {
        x: x * scale,
        y: y * scale,
    })
}

/// Set the value of `built`, and give it its text runs and selection. `run` is told of the
/// nth run (from 1), with its node when it is to be added to the tree, and returns its id.
///
/// A password has bullets for a value and no runs.
pub(super) fn set(
    built: &mut AccessKitNode,
    doc: &BaseDocument,
    node: &Node,
    origin: Point<f64>,
    mut run: impl FnMut(u32, Option<AccessKitNode>) -> NodeId,
) {
    let Some(input) = node.element_data().and_then(|el| el.text_input_data()) else {
        return;
    };
    let editor = &input.editor;
    if editor.is_masked() || node.attr(local_name!("type")) == Some("password") {
        built.set_value(editor.displayed_text());
        return;
    }
    built.set_value(editor.raw_text());

    // An editor whose layout is out of date has no runs until the next frame.
    let (Some(layout), Some(at)) = (editor.try_layout(), text_origin(doc, node, origin)) else {
        return;
    };
    let runs = TextRuns::new(editor.raw_text(), layout, at);
    let ids: Vec<NodeId> = (1..=runs.len())
        .map(|index| run(index as u32, None))
        .collect();
    let selection = runs
        .position(editor.selection_anchor(), layout)
        .zip(runs.position(editor.selection_focus(), layout))
        .map(
            |((anchor, anchor_character), (focus, focus_character))| TextSelection {
                anchor: accesskit::TextPosition {
                    node: ids[anchor],
                    character_index: anchor_character,
                },
                focus: accesskit::TextPosition {
                    node: ids[focus],
                    character_index: focus_character,
                },
            },
        );
    for (index, node) in runs.into_nodes(&ids).enumerate() {
        built.push_child(run(index as u32 + 1, Some(node)));
    }
    if let Some(selection) = selection {
        built.set_text_selection(selection);
    }
}
