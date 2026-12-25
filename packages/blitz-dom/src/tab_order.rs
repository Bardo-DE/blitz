//! Tab traversal through a document and the sub-documents it hosts.
//!
//! A sub-document host keeps the focus of its own document while a node inside the
//! sub-document holds the focus of that one. Tab walks the sub-document's stops first
//! (without wrapping) and only then returns to the host document's own order.

use std::cmp::Ordering;

use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;
use markup5ever::local_name;
use style::computed_values::visibility::T as Visibility;
use stylo_taffy::CopyStyleGetters as _;

use crate::{BaseDocument, Node};

/// Which way Tab moves through the tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusDirection {
    Forward,
    Backward,
}

impl BaseDocument {
    /// Whether Tab stops at `node`. A sub-document host is a stop only when the
    /// sub-document has a stop of its own (Tab enters it there), or when the host has an
    /// explicit non-negative `tabindex`; an empty sub-document is skipped. What is not drawn
    /// is no stop.
    pub fn is_tab_stop(&self, node: &Node) -> bool {
        self.may_be_tab_stop(node) && self.is_drawn(node)
    }

    /// Whether neither `visibility` nor a `display: none` on the node or around it hides it.
    fn is_drawn(&self, node: &Node) -> bool {
        node.primary_styles()
            .is_none_or(|style| style.clone_visibility() == Visibility::Visible)
            && std::iter::successors(Some(node), |node| Some(&self.nodes[node.parent?])).all(
                |node| {
                    node.primary_styles()
                        .is_none_or(|style| !style.get_box().get_display().is_none())
                },
            )
    }

    fn may_be_tab_stop(&self, node: &Node) -> bool {
        let Some(sub_doc) = node.subdoc() else {
            return node.is_focussable();
        };
        sub_doc.inner().has_tab_stop()
            || node
                .element_data()
                .and_then(|el| el.attr_parsed(local_name!("tabindex")))
                .is_some_and(|index: i32| index >= 0)
    }

    fn has_tab_stop(&self) -> bool {
        self.try_root_element().is_some_and(|root| {
            self.next_node(root, |node| self.is_tab_stop(node))
                .is_some()
        })
    }

    /// The next Tab stop from `start` in `direction`, wrapping at the ends of the document.
    fn tab_stop_from(&self, start: NodeId, direction: FocusDirection) -> Option<NodeId> {
        let start = &self.nodes[start];
        match direction {
            FocusDirection::Forward => self.next_node(start, |node| self.is_tab_stop(node)),
            FocusDirection::Backward => self.prev_node(start, |node| self.is_tab_stop(node)),
        }
    }

    /// Like [`Self::tab_stop_from`], but `None` where it would wrap.
    fn tab_stop_without_wrap(&self, start: NodeId, direction: FocusDirection) -> Option<NodeId> {
        let id = self.tab_stop_from(start, direction)?;
        let beyond = match direction {
            FocusDirection::Forward => Ordering::Less,
            FocusDirection::Backward => Ordering::Greater,
        };
        (self.compare_document_order(start, id) == beyond).then_some(id)
    }

    /// Focus a Tab stop. Leaving a sub-document host drops the focus held inside it, and
    /// arriving at one enters it at its first stop (its last, going backwards).
    fn focus_tab_stop(&mut self, id: NodeId, direction: FocusDirection, timestamp: Timestamp) {
        if let Some(old) = self.focus_node_id.filter(|&old| old != id) {
            if let Some(sub_doc) = self.subdoc_mut(old) {
                sub_doc.inner_mut().clear_focus();
            }
        }
        self.set_focus_to_at(id, timestamp);
        self.select_line_input(id, timestamp);
        if let Some(sub_doc) = self.subdoc_mut(id) {
            let mut sub_doc = sub_doc.inner_mut();
            sub_doc.clear_focus();
            match direction {
                FocusDirection::Forward => sub_doc.focus_next_node(),
                FocusDirection::Backward => sub_doc.focus_prev_node(),
            };
        }
    }

    /// Tab into a one-line text input selects its text, as in browsers; a textarea keeps its
    /// caret where it was.
    fn select_line_input(&mut self, id: NodeId, timestamp: Timestamp) {
        let Some(input) = self
            .nodes
            .get_mut(id)
            .and_then(|node| node.element_data_mut())
            .and_then(|element| element.text_input_data_mut())
            .filter(|input| !input.is_multiline)
        else {
            return;
        };
        let previous = input.selection_endpoints();
        input
            .editor
            .driver(&mut self.font_ctx.lock().unwrap(), &mut self.layout_ctx)
            .select_all();
        if input.selection_endpoints() != previous {
            self.queue_selectionchange(id, timestamp);
        }
    }

    /// Move the focus on inside the focussed sub-document, if it has a stop left that way.
    fn focus_step_inside(&mut self, direction: FocusDirection) -> bool {
        let host = self.focus_node_id;
        host.and_then(|id| self.subdoc_mut(id))
            .is_some_and(|sub_doc| sub_doc.inner_mut().focus_step(direction))
    }

    /// Move the focus to the next Tab stop in `direction` without wrapping; `false` when
    /// there is none left. Used by a sub-document, which hands over to its host then.
    fn focus_step(&mut self, direction: FocusDirection) -> bool {
        if self.focus_step_inside(direction) {
            return true;
        }
        let Some(start) = self.get_focussed_node_id() else {
            return false;
        };
        let Some(id) = self.tab_stop_without_wrap(start, direction) else {
            return false;
        };
        self.focus_tab_stop(id, direction, self.frame_time());
        true
    }

    /// Move the focus to the next Tab stop in `direction`, wrapping at the ends of this
    /// document, and scroll it into view. Returns the node now focussed in this document (the host
    /// when the focus moved on inside its sub-document).
    pub(crate) fn focus_by_tab(
        &mut self,
        direction: FocusDirection,
        timestamp: Timestamp,
    ) -> Option<NodeId> {
        if self.focus_step_inside(direction) {
            // The focus moved on inside the sub-document; the host's stays as it was
            self.reveal_focused_node();
            self.shell_provider.request_redraw();
            return self.focus_node_id;
        }
        let id = self.tab_stop_from(self.get_focussed_node_id()?, direction)?;
        self.focus_tab_stop(id, direction, timestamp);
        self.reveal_focused_node();
        Some(id)
    }
}
