//! A click is a press and a release on one element. With the two on different elements it goes to
//! the innermost that holds both, so what a drag is let go over is not pressed.

use blitz_test_harness::{Harness, HarnessOptions};

fn harness() -> Harness {
    Harness::from_html_with(
        r##"<html><body style="margin:0">
            <div id="list">
                <details id="one"><summary id="first" style="height:20px"><span id="start">One</span> <b id="end">more</b></summary></details>
                <details id="two"><summary id="second" style="height:20px">Two</summary></details>
            </div>
        </body></html>"##,
        HarnessOptions {
            width: 200,
            height: 200,
            ..Default::default()
        },
    )
}

fn open(harness: &Harness, details: &str) -> bool {
    harness.attr(details, "open").is_some()
}

#[test]
fn a_release_on_another_element_does_not_click_it() {
    let mut harness = harness();
    let (x, y) = harness.center_of("#first");
    harness.mouse_down_at(x, y);
    let (x, y) = harness.center_of("#second");
    harness.mouse_up_at(x, y);
    assert!(!open(&harness, "#one"));
    assert!(!open(&harness, "#two"));
}

#[test]
fn a_press_and_a_release_on_two_parts_of_a_button_click_the_button() {
    let mut harness = harness();
    let (x, y) = harness.center_of("#start");
    harness.mouse_down_at(x, y);
    let (x, y) = harness.center_of("#end");
    harness.mouse_up_at(x, y);
    assert!(open(&harness, "#one"));
}

#[test]
fn a_press_whose_element_left_the_document_still_clicks_what_held_it() {
    let mut harness = harness();
    let (x, y) = harness.center_of("#start");
    harness.mouse_down_at(x, y);
    let start = harness.node("#start");
    harness.doc.mutate().remove_and_drop_node(start);
    harness.pump();
    let (x, y) = harness.center_of("#end");
    harness.mouse_up_at(x, y);
    assert!(open(&harness, "#one"));
}
