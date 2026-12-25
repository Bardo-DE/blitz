//! What a box clips away is not hit: content scrolled past the end of a scroll container is not
//! drawn over what stands after it, and takes no press meant for it.

use blitz_test_harness::{Harness, HarnessOptions};

#[test]
fn content_clipped_by_a_scroll_container_is_not_hit_outside_it() {
    let harness = Harness::from_html_with(
        r##"<html><body style="margin:0">
            <div style="position:relative; width:100px; height:50px">
                <div id="scroller" style="height:50px; overflow-y:auto">
                    <div id="row" style="height:30px"></div>
                    <div style="height:500px"></div>
                </div>
            </div>
            <button id="under" style="display:block; width:100px; height:50px">Under</button>
        </body></html>"##,
        HarnessOptions {
            width: 200,
            height: 200,
            ..Default::default()
        },
    );
    let at = |y: f32| harness.doc.hit(50.0, y).map(|hit| hit.node_id);
    assert_eq!(at(10.0), Some(harness.node("#row")));
    let (_, y) = harness.center_of("#under");
    let hit = at(y).expect("something is there");
    let button = harness.node("#under");
    let mut chain = std::iter::successors(Some(hit), |&id| harness.doc.get_node(id)?.parent);
    assert!(chain.any(|id| id == button), "{hit:?}");
}
