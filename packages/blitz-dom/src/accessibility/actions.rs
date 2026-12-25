//! Carrying out what an assistive technology asks for, through the events a person's own input
//! makes.

use accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};
use blitz_traits::events::{
    BlitzImeEvent, BlitzPointerEvent, BlitzPointerId, MouseEventButton, MouseEventButtons,
    PointerCoords, UiEvent, UiEventData,
};

use super::text_runs::TextRuns;
use crate::{BaseDocument, Document, NodeId as BlitzNodeId, Point, local_name};

/// A node named by a request: the frames around it, outermost first, and the node in the
/// innermost.
struct Target {
    frames: Vec<BlitzNodeId>,
    node: BlitzNodeId,
}

/// Do what `request` asks of `doc`. Returns whether there was anything to do.
///
/// Events this queues are dispatched when the document is next polled.
pub fn perform_accessibility_action(doc: &mut dyn Document, request: &ActionRequest) -> bool {
    if request.target_tree != TreeId::ROOT {
        return false;
    }
    let Some(target) = doc.inner().accessibility_target(request.target_node) else {
        return false;
    };
    match (request.action, &request.data) {
        (Action::Click, _) => press(doc, &target),
        (Action::Expand, _) => is_expanded(doc, &target) == Some(false) && press(doc, &target),
        (Action::Collapse, _) => is_expanded(doc, &target) == Some(true) && press(doc, &target),
        (Action::Focus, _) => focus(doc, &target.frames, target.node),
        (Action::Blur, _) => with_document(doc, &target.frames, |doc| {
            doc.inner_mut().clear_focus();
        })
        .is_some(),
        (Action::ScrollIntoView, _) => doc
            .inner_mut()
            .reveal_path(&target.frames, target.node)
            .is_some(),
        (Action::SetValue, Some(ActionData::Value(value))) => set_value(doc, &target, value),
        (Action::SetTextSelection, Some(ActionData::SetTextSelection(selection))) => {
            let (anchor, focus) = (selection.anchor, selection.focus);
            let ends = {
                let doc = doc.inner();
                doc.accessibility_run(anchor.node)
                    .zip(doc.accessibility_run(focus.node))
            };
            let Some((anchor_run, focus_run)) = ends else {
                return false;
            };
            with_document(doc, &target.frames, |doc| {
                select(
                    &mut doc.inner_mut(),
                    target.node,
                    (anchor_run, anchor.character_index),
                    (focus_run, focus.character_index),
                )
            })
            .unwrap_or(false) // the frame has gone
        }
        _ => false,
    }
}

/// Run `act` on the document inside `frames`.
fn with_document<T>(
    doc: &mut dyn Document,
    frames: &[BlitzNodeId],
    act: impl FnOnce(&mut dyn Document) -> T,
) -> Option<T> {
    match frames.split_first() {
        None => Some(act(doc)),
        Some((&host, rest)) => {
            let mut inner = doc.inner_mut();
            let framed = inner.subdoc_mut(host)?;
            with_document(framed, rest, act)
        }
    }
}

/// Press and release the main button in the middle of the target, as a person would. What a
/// pointer cannot reach (it is covered, or takes no pointer) is clicked directly.
fn press(doc: &mut dyn Document, target: &Target) -> bool {
    let (point, scroll, time) = {
        let mut inner = doc.inner_mut();
        let Some(rect) = inner.reveal_path(&target.frames, target.node) else {
            return false;
        };
        inner.resolve_at_frame_time();
        let point = (
            (rect.x + rect.width / 2.0) as f32,
            (rect.y + rect.height / 2.0) as f32,
        );
        (point, inner.viewport_scroll(), inner.frame_time())
    };
    if doc.inner().reaches(&target.frames, target.node, point) {
        let coords = PointerCoords {
            screen_x: point.0,
            screen_y: point.1,
            client_x: point.0,
            client_y: point.1,
            page_x: point.0 + scroll.x as f32,
            page_y: point.1 + scroll.y as f32,
        };
        let event = |buttons| BlitzPointerEvent {
            id: BlitzPointerId::MOUSE,
            is_primary: true,
            coords,
            button: MouseEventButton::Main,
            buttons,
            mods: Default::default(),
            details: Default::default(),
            element: Default::default(),
            active_pointers: Default::default(),
        };
        let down = event(MouseEventButtons::from(MouseEventButton::Main));
        doc.handle_ui_event(UiEvent::new(UiEventData::PointerDown(down), time));
        let up = event(MouseEventButtons::None);
        doc.handle_ui_event(UiEvent::new(UiEventData::PointerUp(up), time));
        true
    } else {
        focus(doc, &target.frames, target.node);
        with_document(doc, &target.frames, |doc| {
            doc.handle_ui_event(UiEvent::new(UiEventData::Activate(target.node), time));
        })
        .is_some()
    }
}

/// Focus the node, and each frame around it, if it can be focused.
fn focus(doc: &mut dyn Document, frames: &[BlitzNodeId], node: BlitzNodeId) -> bool {
    match frames.split_first() {
        None => {
            let mut inner = doc.inner_mut();
            let focussable = inner
                .get_node(node)
                .is_some_and(|node| node.is_focussable());
            if focussable {
                inner.set_focus_to(node);
            }
            focussable
        }
        Some((&host, rest)) => {
            let mut inner = doc.inner_mut();
            inner.set_focus_to(host);
            let Some(framed) = inner.subdoc_mut(host) else {
                return false;
            };
            focus(framed, rest, node)
        }
    }
}

fn is_expanded(doc: &mut dyn Document, target: &Target) -> Option<bool> {
    with_document(doc, &target.frames, |doc| {
        let inner = doc.inner();
        let node = inner.get_node(target.node)?;
        if let Some(expanded) = node.attr(local_name!("aria-expanded")) {
            return expanded.parse().ok();
        }
        let details = inner.get_node(node.parent?)?;
        details
            .data
            .is_element_with_tag_name(&local_name!("details"))
            .then(|| details.attr(local_name!("open")).is_some())
    })
    .flatten()
}

/// Replace all of a text input's value, as typing over a selection of all of it does.
fn set_value(doc: &mut dyn Document, target: &Target, value: &str) -> bool {
    let is_input = with_document(doc, &target.frames, |doc| {
        doc.inner()
            .get_node(target.node)
            .and_then(|node| node.element_data())
            .is_some_and(|el| el.text_input_data().is_some())
    });
    if is_input != Some(true) || !focus(doc, &target.frames, target.node) {
        return false;
    }
    with_document(doc, &target.frames, |doc| {
        doc.inner_mut()
            .with_text_input(target.node, |mut driver| driver.select_all());
        let time = doc.inner().frame_time();
        let commit = UiEventData::Ime(BlitzImeEvent::Commit(value.to_string()));
        doc.handle_ui_event(UiEvent::new(commit, time));
    })
    .is_some()
}

/// Select between two characters of a text input's runs.
fn select(
    doc: &mut BaseDocument,
    node: BlitzNodeId,
    anchor: (usize, usize),
    focus: (usize, usize),
) -> bool {
    let bytes = doc
        .get_node(node)
        .and_then(|node| node.element_data())
        .and_then(|el| el.text_input_data())
        .filter(|input| !input.editor.is_masked())
        .and_then(|input| {
            let layout = input.editor.try_layout()?;
            let runs = TextRuns::new(input.editor.raw_text(), layout, Point::ZERO);
            Some((
                runs.byte(anchor.0, anchor.1, layout)?,
                runs.byte(focus.0, focus.1, layout)?,
            ))
        });
    let Some((anchor, focus)) = bytes else {
        return false;
    };
    doc.with_text_input(node, |mut driver| {
        driver.select_byte_range(anchor, focus);
    });
    doc.shell_provider.request_redraw();
    true
}

impl BaseDocument {
    /// What the node with `id` in the last tree built stands for.
    fn accessibility_target(&self, id: NodeId) -> Option<Target> {
        let key = {
            let ids = self
                .accessibility_ids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *ids.keys.get(&id)?
        };
        Some(Target {
            frames: self.frames_to(key.document)?,
            node: key.node,
        })
    }

    /// Which text run, from 0, the node with `id` is.
    fn accessibility_run(&self, id: NodeId) -> Option<usize> {
        let ids = self
            .accessibility_ids
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (ids.keys.get(&id)?.run as usize).checked_sub(1)
    }

    /// The frames to go through to reach the document with this id.
    fn frames_to(&self, document: usize) -> Option<Vec<BlitzNodeId>> {
        if self.id() == document {
            return Some(Vec::new());
        }
        self.sub_document_node_ids().into_iter().find_map(|host| {
            let framed = self.get_node(host)?.element_data()?.sub_doc_data()?;
            let mut frames = framed.inner().frames_to(document)?;
            frames.insert(0, host);
            Some(frames)
        })
    }

    /// Scroll the node inside `frames` just far enough to be seen, in its own document and in
    /// each around it. Returns where it ends up in this document's client coordinates.
    fn reveal_path(
        &mut self,
        frames: &[BlitzNodeId],
        node: BlitzNodeId,
    ) -> Option<crate::BoundingRect> {
        let (here, rect) = match frames.split_first() {
            None => (node, self.get_client_bounding_rect(node)?),
            Some((&host, rest)) => {
                let framed = self.subdoc_mut(host)?.inner_mut().reveal_path(rest, node)?;
                let origin = self.frame_content_origin(host)?;
                let rect = crate::BoundingRect {
                    x: origin.x + framed.x,
                    y: origin.y + framed.y,
                    ..framed
                };
                (host, rect)
            }
        };
        Some(self.reveal_rect(here, rect))
    }

    /// Whether a pointer at `point` is over the node inside `frames`.
    fn reaches(&self, frames: &[BlitzNodeId], node: BlitzNodeId, point: (f32, f32)) -> bool {
        let Some(hit) = self.element_from_point(point.0, point.1) else {
            return false;
        };
        match frames.split_first() {
            None => std::iter::successors(Some(hit), |&id| self.get_node(id)?.parent)
                .any(|id| id == node),
            Some((&host, rest)) => {
                let framed = self
                    .get_node(host)
                    .and_then(|host| host.element_data())
                    .and_then(|el| el.sub_doc_data());
                let (Some(framed), Some(origin)) = (framed, self.frame_content_origin(host)) else {
                    return false;
                };
                let point = (point.0 - origin.x as f32, point.1 - origin.y as f32);
                hit == host && framed.inner().reaches(rest, node, point)
            }
        }
    }
}
