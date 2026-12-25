//! Releasing a button other than the main one dispatches `auxclick` instead of `click`.

use blitz_dom::{Document, DocumentConfig, EventDriver, EventHandler, NodeId};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::pointer_event;
use blitz_traits::events::{
    BlitzPointerId, DomEvent, EventState, MouseEventButton, MouseEventButtons, UiEvent, UiEventData,
};
use blitz_traits::shell::{ColorScheme, Viewport};
use keyboard_types::Modifiers;

use std::sync::Arc;

#[derive(Default)]
struct Recorder(Vec<(String, String)>);

impl EventHandler for &mut Recorder {
    fn handle_event(
        &mut self,
        chain: &[NodeId],
        event: &mut DomEvent,
        doc: &mut dyn Document,
        _event_state: &mut EventState,
    ) {
        let doc = doc.inner();
        let on = chain
            .first()
            .and_then(|node| doc.get_node(*node)?.attr(blitz_dom::local_name!("id")));
        self.0
            .push((event.name().to_string(), on.unwrap_or_default().to_string()));
    }
}

/// The click events dispatched by pressing and releasing `button` in one place.
fn click_events(button: MouseEventButton, held: MouseEventButtons) -> Vec<String> {
    events_between(button, held, 25.0, 25.0)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// The click events dispatched by pressing `button` at one height and releasing it at another,
/// each with the id of what it went to.
fn events_between(
    button: MouseEventButton,
    held: MouseEventButtons,
    down: f32,
    up: f32,
) -> Vec<(String, String)> {
    let mut doc = HtmlDocument::from_html(
        r#"<html><body style="margin:0"><div id="both"><div id="top" style="height:50px"></div><div id="bottom" style="height:50px"></div></div></body></html>"#,
        DocumentConfig {
            viewport: Some(Viewport::new(100, 100, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();

    let mut recorder = Recorder::default();
    let mut driver = EventDriver::new(&mut doc, &mut recorder);
    let event = |y, buttons| {
        pointer_event(
            BlitzPointerId::MOUSE,
            50.0,
            y,
            button,
            buttons,
            Modifiers::default(),
        )
    };
    driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerDown(event(
        down, held,
    ))));
    driver.handle_ui_event(UiEvent::untimed(UiEventData::PointerUp(event(
        up,
        MouseEventButtons::None,
    ))));

    recorder
        .0
        .retain(|(name, _)| matches!(name.as_str(), "click" | "auxclick" | "contextmenu"));
    recorder.0
}

#[test]
fn main_button_clicks() {
    let events = click_events(MouseEventButton::Main, MouseEventButtons::Primary);
    assert_eq!(events, ["click"]);
}

#[test]
fn middle_button_auxclicks() {
    let events = click_events(MouseEventButton::Auxiliary, MouseEventButtons::Auxiliary);
    assert_eq!(events, ["auxclick"]);
}

#[test]
fn secondary_button_auxclicks_and_opens_context_menu() {
    let events = click_events(MouseEventButton::Secondary, MouseEventButtons::Secondary);
    assert_eq!(events, ["auxclick", "contextmenu"]);
}

/// The menu is about what is under the pointer, also when what was pressed closed over it.
#[test]
fn a_context_menu_opens_on_what_the_button_is_released_over() {
    let events = events_between(
        MouseEventButton::Secondary,
        MouseEventButtons::Secondary,
        25.0,
        75.0,
    );
    let events: Vec<_> = events
        .iter()
        .map(|(name, on)| (name.as_str(), on.as_str()))
        .collect();
    assert_eq!(events, [("auxclick", "both"), ("contextmenu", "bottom")]);
}
