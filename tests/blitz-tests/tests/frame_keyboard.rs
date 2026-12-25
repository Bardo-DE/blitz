//! The keyboard in a frame: its links are Tab stops that are ringed, scrolled into view and
//! followed with Enter, while their keys still reach the host document.

use std::sync::{Arc, Mutex};

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocGuard, DocumentConfig};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, key_event};
use blitz_traits::events::{KeyState, UiEvent, UiEventData};
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use keyboard_types::{Key, Modifiers, NamedKey};

#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl NavigationProvider for Recorder {
    fn navigate_to(&self, options: NavigationOptions) {
        self.0.lock().unwrap().push(options.url.to_string());
    }
}

const LINKS: &str = r#"<body style="margin:0">
    <a id="one" target="_blank" href="https://example.com/one" style="display:block;height:20px">one</a>
    <a id="two" target="_blank" href="https://example.com/two" style="display:block;height:20px">two</a>
</body>"#;

fn frame(contents: &str, height: u32) -> String {
    let srcdoc = contents.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        r#"<iframe srcdoc="{srcdoc}" style="display:block;border:0;width:200px;height:{height}px"></iframe>"#
    )
}

fn page(body: &str) -> (Harness, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::default());
    let doc = HtmlDocument::from_html(
        &format!(r#"<body style="margin:0">{body}</body>"#),
        DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            navigation_provider: Some(recorder.clone()),
            ..Default::default()
        },
    );
    let mut harness = Harness::wrap(doc);
    harness.pump();
    (harness, recorder)
}

fn child(doc: &BaseDocument) -> DocGuard<'_> {
    let host = doc.query_selector("iframe").unwrap().unwrap();
    doc.subdoc(host).unwrap().inner()
}

fn framed_matches(harness: &Harness, id: &str, selector: &str) -> bool {
    let base = harness.base();
    let inner = child(&base);
    let node = inner.query_selector(id).unwrap().unwrap();
    inner.matches_selector(node, selector).unwrap()
}

fn tab(harness: &mut Harness) {
    harness.press(Key::Named(NamedKey::Tab));
}

#[test]
fn enter_follows_the_link_focused_in_a_frame() {
    let (mut harness, recorder) = page(&frame(LINKS, 100));
    tab(&mut harness);
    harness.press(Key::Named(NamedKey::Enter));
    tab(&mut harness);
    harness.press(Key::Named(NamedKey::Enter));
    assert_eq!(
        *recorder.0.lock().unwrap(),
        ["https://example.com/one", "https://example.com/two"]
    );
}

#[test]
fn the_focused_link_is_ringed_and_its_frame_is_not() {
    let (mut harness, _) = page(&frame(LINKS, 100));
    tab(&mut harness);
    assert!(framed_matches(&harness, "#one", "a:focus-visible"));
    let host = harness.node("iframe");
    assert!(!harness.base().matches_selector(host, ":focus").unwrap());
    assert!(
        !harness
            .base()
            .matches_selector(host, ":focus-visible")
            .unwrap()
    );
}

#[test]
fn a_clicked_link_is_focused_without_a_ring() {
    let (mut harness, _) = page(&frame(LINKS, 100));
    harness.click_at(5.0, 30.0);
    assert!(framed_matches(&harness, "#two", "a:focus"));
    assert!(!framed_matches(&harness, "#two", "a:focus-visible"));
}

#[test]
fn tab_scrolls_the_host_scroller_to_a_link_in_a_frame() {
    let (mut harness, _) = page(&format!(
        r#"<div id="scroller" style="height:100px;overflow:auto">
            <div style="height:300px"></div>{}
        </div>"#,
        frame(LINKS, 40)
    ));
    tab(&mut harness);
    let scroller = harness.node("#scroller");
    let offset = harness.base().get_node(scroller).unwrap().scroll_offset().y;
    // The first link's bottom, 320px down the content, at the bottom of the 100px scroller
    assert!((offset - 220.0).abs() < 1.0, "{offset}");
}

#[test]
fn tab_scrolls_a_frame_to_its_link() {
    let (mut harness, _) = page(&frame(
        r#"<body style="margin:0"><div style="height:300px"></div>
            <a href="https://example.com/" style="display:block;height:20px">below</a></body>"#,
        100,
    ));
    tab(&mut harness);
    let offset = child(&harness.base()).viewport_scroll().y;
    assert!((offset - 220.0).abs() < 1.0, "{offset}");
}

#[test]
fn a_key_in_a_frame_reaches_the_host() {
    let (mut harness, _) = page(&frame(LINKS, 100));
    tab(&mut harness);
    let host = harness.node("iframe");
    let recorded =
        harness.dispatch_recorded_chains([UiEvent::untimed(UiEventData::KeyDown(key_event(
            Key::Named(NamedKey::Escape),
            KeyState::Pressed,
            Modifiers::default(),
        )))]);
    assert!(
        recorded
            .iter()
            .any(|(name, chain)| name == "keydown" && chain.contains(&host)),
        "{recorded:?}"
    );
}

#[test]
fn the_outline_of_an_inline_link_is_painted() {
    const W: u32 = 200;
    const H: u32 = 100;
    let (mut harness, _) = page(
        r#"<style>a:focus-visible { outline: 2px solid #f00 }</style>
        <p style="margin:30px;font:16px monospace"><a id="link" href="https://example.com/">link</a></p>"#,
    );
    tab(&mut harness);
    let link = harness.node("#link");
    let rect = harness.base().node_client_rects(link)[0];
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, W, H, 0, 0),
        W,
        H,
    );
    let x = (rect.x - 1.0) as usize;
    let y = (rect.y + rect.height / 2.0) as usize;
    let i = (y * W as usize + x) * 4;
    assert_eq!([buffer[i], buffer[i + 1], buffer[i + 2]], [255, 0, 0]);
}
