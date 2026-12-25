use blitz_traits::{
    SmolStr,
    events::{
        BlitzBeforeInputEvent, BlitzCompositionEvent, BlitzImeEvent, BlitzInputEvent,
        BlitzInputType, DomEventData,
    },
    node_id::NodeId,
    time::Timestamp,
};
use smallvec::SmallVec;

use crate::{BaseDocument, node::GeneratedTextInputEvent};

#[derive(PartialEq, Eq)]
enum CompositionState {
    Composing,
    // An empty preedit may precede a commit or cancel the current composition.
    PendingEnd,
}

pub(crate) struct ImeComposition {
    target: NodeId,
    state: CompositionState,
    last_data: SmolStr,
}

impl BaseDocument {
    pub(super) fn is_composing_node(&self, target: NodeId) -> bool {
        self.ime_composition
            .as_ref()
            .is_some_and(|ime| ime.target == target)
    }

    pub(crate) fn reset_ime_composition(&mut self, target: NodeId) -> bool {
        if !self.is_composing_node(target) {
            return false;
        }
        self.ime_composition = None;
        self.with_text_input(target, |mut driver| driver.clear_compose());
        true
    }

    /// End the composition in `target` as it is being left: what was composed stays, as in
    /// browsers, and is reported as input.
    pub(crate) fn finish_ime_composition(&mut self, target: NodeId, timestamp: Timestamp) {
        if !self.is_composing_node(target) {
            return;
        }
        let Some(composition) = self.ime_composition.take() else {
            return;
        };
        let mut kept = None;
        self.with_text_input(target, |mut driver| {
            if driver.editor().is_composing() {
                driver.finish_compose();
                kept = Some(driver.editor().raw_text().to_string());
            }
        });
        let data = if let Some(value) = kept {
            self.has_changes = true;
            self.queue_ua_event(
                target,
                DomEventData::Input(BlitzInputEvent { value }),
                timestamp,
            );
            composition.last_data
        } else {
            SmolStr::default()
        };
        self.queue_composition_end(target, data, timestamp);
    }

    /// Tell the IME where the caret is when it has moved, so that its candidate window
    /// follows the text being typed.
    pub(crate) fn sync_ime_cursor_area(&mut self) {
        let area = self.caret_area();
        if area == self.ime_area {
            return;
        }
        self.ime_area = area;
        if let Some((_, [x, y, width, height])) = area {
            self.shell_provider.set_ime_cursor_area(x, y, width, height);
        }
    }

    /// The focused text input, which may be inside a frame, and the box of its caret in client
    /// coordinates. An input with no caret to show gives the box of its text.
    fn caret_area(&self) -> Option<(NodeId, [f32; 4])> {
        let focused = self.focus_node_id?;
        let node = self.get_node(focused)?;
        let element = node.element_data()?;
        if let Some(framed) = element.sub_doc_data() {
            let (id, [x, y, width, height]) = framed.inner().caret_area()?;
            let origin = self.frame_content_origin(focused)?;
            let (x, y) = (x + origin.x as f32, y + origin.y as f32);
            return Some((id, [x, y, width, height]));
        }
        let input = element.text_input_data()?;
        let rect = self.get_client_bounding_rect(focused)?;
        let layout = node.unrounded_layout();
        let left = rect.x as f32 + layout.border.left + layout.padding.left;
        let top = rect.y as f32 + layout.border.top + layout.padding.top;
        let width = node.final_layout().content_box_width();
        let height = node.final_layout().content_box_height();
        let Some(caret) = input.editor.cursor_geometry(1.5) else {
            return Some((focused, [left, top, width, height]));
        };
        let scale = input.editor.scale();
        let (scroll_x, scroll_y) = if input.is_multiline {
            (0.0, input.scroll_offset)
        } else {
            (input.scroll_offset, 0.0)
        };
        let x = caret.x0 as f32 / scale - scroll_x;
        let y = caret.y0 as f32 / scale - scroll_y + node.text_input_v_centering_offset() as f32;
        Some((
            focused,
            [
                left + x.clamp(0.0, width.max(0.0)),
                top + y,
                (caret.x1 - caret.x0) as f32 / scale,
                (caret.y1 - caret.y0) as f32 / scale,
            ],
        ))
    }

    pub(super) fn finish_pending_composition(&mut self, target: NodeId, timestamp: Timestamp) {
        if self
            .ime_composition
            .as_ref()
            .is_some_and(|ime| ime.target == target && ime.state == CompositionState::PendingEnd)
        {
            self.ime_composition = None;
            self.queue_composition_end(target, SmolStr::default(), timestamp);
        }
    }

    pub(super) fn finish_ime_commit(
        &mut self,
        target: NodeId,
        event: &BlitzBeforeInputEvent,
        timestamp: Timestamp,
    ) {
        if event.input_type == BlitzInputType::InsertCompositionText
            && self.is_composing_node(target)
        {
            self.ime_composition = None;
            self.queue_composition_end(target, event.data.clone().unwrap_or_default(), timestamp);
        }
    }

    fn queue_composition_end(&mut self, target: NodeId, data: SmolStr, timestamp: Timestamp) {
        self.queue_ua_event(
            target,
            DomEventData::CompositionEnd(BlitzCompositionEvent { data }),
            timestamp,
        );
    }

    pub(super) fn handle_ime_event(&mut self, event: BlitzImeEvent, timestamp: Timestamp) {
        let Some(target) = self.focus_node_id else {
            return;
        };
        for event in self.apply_ime_event(target, event) {
            self.apply_generated_text_input_event(target, event, timestamp);
        }
    }

    fn apply_ime_event(
        &mut self,
        target: NodeId,
        event: BlitzImeEvent,
    ) -> SmallVec<[GeneratedTextInputEvent; 4]> {
        let mut events = SmallVec::new();
        let Some(input) = self
            .nodes
            .get_mut(target)
            .and_then(|node| node.element_data_mut())
            .and_then(|element| element.text_input_data_mut())
        else {
            return events;
        };
        if let BlitzImeEvent::DeleteSurrounding {
            before_bytes,
            after_bytes,
        } = event
        {
            // A commit that replaces the cleared pre-edit still ends this composition
            if input.editor.is_composing()
                && let Some(ime) = self
                    .ime_composition
                    .as_mut()
                    .filter(|ime| ime.target == target)
            {
                ime.state = CompositionState::PendingEnd;
            }
            let previous = input.selection_endpoints();
            events.extend(input.delete_surrounding(
                &mut self.font_ctx.lock().unwrap(),
                &mut self.layout_ctx,
                before_bytes,
                after_bytes,
            ));
            if input.selection_endpoints() != previous {
                events.push(GeneratedTextInputEvent::SelectionChange);
            }
            return events;
        }
        let previous = input.selection_endpoints();
        let composition = self
            .ime_composition
            .as_mut()
            .filter(|ime| ime.target == target);
        match event {
            // `DeleteSurrounding` was handled above
            BlitzImeEvent::Enabled | BlitzImeEvent::DeleteSurrounding { .. } => {}
            BlitzImeEvent::Disabled => {
                input
                    .editor
                    .driver(&mut self.font_ctx.lock().unwrap(), &mut self.layout_ctx)
                    .clear_compose();
                if composition.is_some() {
                    self.ime_composition = None;
                    events.push(GeneratedTextInputEvent::CompositionEnd(SmolStr::default()));
                }
                events.push(GeneratedTextInputEvent::PreEditChange);
            }
            BlitzImeEvent::Commit(text) => {
                let data = SmolStr::from(text);
                let is_composing = composition.is_some();
                let input_type = if let Some(ime) = composition {
                    if ime.last_data != data {
                        ime.last_data = data.clone();
                        events.push(GeneratedTextInputEvent::CompositionUpdate(data.clone()));
                    }
                    BlitzInputType::InsertCompositionText
                } else {
                    BlitzInputType::InsertText
                };
                events.push(GeneratedTextInputEvent::BeforeInput(
                    input.before_input_event(input_type, Some(data), is_composing),
                ));
            }
            BlitzImeEvent::Preedit(text, cursor) => {
                let mut font_ctx = self.font_ctx.lock().unwrap();
                let mut driver = input.editor.driver(&mut font_ctx, &mut self.layout_ctx);
                if text.is_empty() {
                    driver.clear_compose();
                    if let Some(ime) = composition {
                        ime.state = CompositionState::PendingEnd;
                    }
                } else {
                    driver.set_compose(&text, cursor);
                    let data = SmolStr::from(text);
                    match composition {
                        Some(ime) if ime.state == CompositionState::Composing => {
                            if ime.last_data != data {
                                ime.last_data = data.clone();
                                events.push(GeneratedTextInputEvent::CompositionUpdate(data));
                            }
                        }
                        previous => {
                            if previous.is_some() {
                                events.push(GeneratedTextInputEvent::CompositionEnd(
                                    SmolStr::default(),
                                ));
                            }
                            self.ime_composition = Some(ImeComposition {
                                target,
                                state: CompositionState::Composing,
                                last_data: data.clone(),
                            });
                            events.push(GeneratedTextInputEvent::CompositionStart);
                            events.push(GeneratedTextInputEvent::CompositionUpdate(data));
                        }
                    }
                }
                events.push(GeneratedTextInputEvent::PreEditChange);
            }
        }
        #[cfg(feature = "tracing")]
        tracing::debug!(node_id = ?target, "Sent ime event");
        if input.selection_endpoints() != previous {
            events.push(GeneratedTextInputEvent::SelectionChange);
        }
        events
    }
}
