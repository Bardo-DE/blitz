use blitz_dom::node::TextInputData;
use blitz_dom::{BaseDocument, DocumentConfig, NodeId};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::{Harness, HarnessOptions};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

fn editor(doc: &BaseDocument, node: NodeId) -> &TextInputData {
    doc.get_node(node)
        .unwrap()
        .element_data()
        .unwrap()
        .text_input_data()
        .unwrap()
}

#[test]
fn textarea_metrics_exclude_hanging_spaces() {
    let harness = Harness::from_html_with(
        r#"<textarea id="field" style="width:100px; border:0; padding:0; font:20px monospace; white-space:pre-wrap">aaaa                    bbbb</textarea>"#,
        HarnessOptions {
            scale: 2.0,
            ..Default::default()
        },
    );
    let doc = harness.base();
    let field = editor(&doc, harness.node("#field"));
    let layout = field.editor.try_layout().unwrap();
    assert_eq!(layout.len(), 2);
    assert!(layout.full_width() / layout.scale() > 100.0);
    assert!(field.metrics().unwrap().width <= 100.0);
}

#[test]
fn input_metrics_include_trailing_spaces() {
    let harness = Harness::from_html(
        r#"<input id="plain" value="aaaaaa" style="font:20px monospace">
           <input id="spaces" value="aaaaaa     " style="font:20px monospace">"#,
    );
    let doc = harness.base();
    let plain = editor(&doc, harness.node("#plain")).metrics().unwrap();
    let spaces = editor(&doc, harness.node("#spaces")).metrics().unwrap();
    assert!(spaces.width > plain.width);
}

/// A textarea shows the value it is given, whenever that is: before it was first laid out, or
/// after, with nothing else on the page changed.
#[test]
fn a_textarea_draws_a_value_given_before_or_after_its_first_layout() {
    for (when, before) in [("before", true), ("after", false)] {
        let mut doc = HtmlDocument::from_html(
            r#"<html><body><textarea id="field" style="width:200px"></textarea></body></html>"#,
            DocumentConfig {
                viewport: Some(Viewport::new(400, 200, 1.0, ColorScheme::Light)),
                html_parser_provider: Some(Arc::new(HtmlProvider) as _),
                ..Default::default()
            },
        );
        if !before {
            doc.resolve_at_frame_time();
        }
        let id = doc.query_selector("#field").unwrap().unwrap();
        doc.mutate()
            .set_attribute(id, blitz_dom::qual_name!("value"), "I am away.\nBack soon.");
        doc.resolve_at_frame_time();
        let node = doc.get_node(id).unwrap();
        let input = node.element_data().unwrap().text_input_data().unwrap();
        assert_eq!(input.editor.raw_text(), "I am away.\nBack soon.", "{when}");
        let layout = input
            .editor
            .try_layout()
            .unwrap_or_else(|| panic!("no layout, {when}"));
        assert_eq!(layout.lines().count(), 2, "{when}");
    }
}
