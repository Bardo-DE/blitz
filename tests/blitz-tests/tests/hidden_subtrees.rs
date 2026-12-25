//! A `display: none` subtree holds no boxes, whatever changes inside it, and once shown is
//! laid out as a document that was so from the start.

use blitz_dom::{BoundingRect, NodeId, local_name, qual_name};
use blitz_test_harness::Harness;

const CONTENT: &str = "<div id=block><div id=p>one <span id=span>two <em id=em>deep</em></span> \
    <span id=ib style='display:inline-block'><b id=b>x</b></span></div></div>\
    <div id=list><div id=li>item</div></div><div id=q class=q>text</div>";

/// [`CONTENT`] after [`edit`].
const EDITED: &str = "<div id=block class=q><div id=p>one <span id=span>two </span> \
    <span id=ib style='display:inline-block'></span></div></div>\
    <div id=list><div id=new>new <span id=ns>n</span></div></div><div id=q class=''>text</div>";

/// [`CONTENT`] after [`replace`].
const REPLACED: &str = "<div id=block><div id=p2>three <em id=em2>four</em></div></div>\
    <div id=list></div>";

/// What the pane is in, and the `display` it is shown with: a block container, a flex
/// container, and among inline content.
const SETTINGS: [(&str, &str, &str); 3] = [
    ("display:block", "", "block"),
    ("display:flex", "", "block"),
    ("display:block", "text ", "inline-block"),
];

fn page(setting: (&str, &str, &str), content: &str) -> Harness {
    let (wrap, before, display) = setting;
    Harness::from_html(&format!(
        "<html><head><style>.q::before {{ content: 'before ' }} \
         .q::after {{ content: 'after'; display: block }}</style></head>\
         <body><div style='{wrap}'>{before}<span id=pane style='display:{display}'>{content}</span>\
         </div></body></html>"
    ))
}

fn set_display(harness: &mut Harness, display: &str) {
    let pane = harness.node("#pane");
    harness.base_mut().mutate().set_attribute(
        pane,
        qual_name!("style"),
        &format!("display:{display}"),
    );
}

/// Removes block, inline and atomic inline children, fills a list anew and moves the
/// pseudo-elements from one element to another.
fn edit(harness: &mut Harness) {
    let [em, b, li, list, q, block] =
        ["#em", "#b", "#li", "#list", "#q", "#block"].map(|id| harness.node(id));
    let mut doc = harness.base_mut();
    let mut mutator = doc.mutate();
    for node in [em, b, li] {
        mutator.remove_and_drop_node(node);
    }
    mutator.set_inner_html(list, "<div id=new>new <span id=ns>n</span></div>");
    mutator.set_attribute(q, qual_name!("class"), "");
    mutator.set_attribute(block, qual_name!("class"), "q");
}

/// Replaces a subtree, empties an element and drops one with pseudo-elements.
fn replace(harness: &mut Harness) {
    let [block, list, q] = ["#block", "#list", "#q"].map(|id| harness.node(id));
    let mut doc = harness.base_mut();
    let mut mutator = doc.mutate();
    mutator.set_inner_html(block, "<div id=p2>three <em id=em2>four</em></div>");
    mutator.set_inner_html(list, "");
    mutator.remove_and_drop_node(q);
}

/// The rects of the pane's elements, by id.
fn shape(harness: &Harness) -> Vec<(String, Vec<BoundingRect>)> {
    let nodes = harness.query_all("#pane, #pane *");
    let base = harness.base();
    nodes
        .into_iter()
        .map(|node| {
            let id = base.get_node(node).unwrap().attr(local_name!("id"));
            (
                // The pane's few unnamed elements compare by their rects alone
                id.unwrap_or_default().to_owned(),
                base.node_client_rects(node),
            )
        })
        .collect()
}

fn holds_no_boxes(harness: &Harness, node: NodeId) -> bool {
    let base = harness.base();
    let node = base.get_node(node).unwrap();
    let empty = node
        .layout_children
        .borrow()
        .as_ref()
        .is_none_or(|children| children.is_empty());
    empty && node.anonymous_blocks.is_empty()
}

#[derive(Clone, Copy, Debug)]
enum When {
    Hidden,
    BeforeHidingInTheSameStep,
    AfterHidingInTheSameStep,
    BeforeShowingInTheSameStep,
    AfterShowingInTheSameStep,
}

#[test]
fn changes_to_a_hidden_subtree_are_there_once_it_is_shown() {
    use When::*;

    for setting in SETTINGS {
        for (change, result) in [(edit as fn(&mut Harness), EDITED), (replace, REPLACED)] {
            let expected = shape(&page(setting, result));
            for when in [
                Hidden,
                BeforeHidingInTheSameStep,
                AfterHidingInTheSameStep,
                BeforeShowingInTheSameStep,
                AfterShowingInTheSameStep,
            ] {
                let mut harness = page(setting, CONTENT);
                if matches!(when, BeforeHidingInTheSameStep) {
                    change(&mut harness);
                }
                set_display(&mut harness, "none");
                if matches!(when, AfterHidingInTheSameStep) {
                    change(&mut harness);
                }
                harness.pump();
                if matches!(when, Hidden) {
                    change(&mut harness);
                    harness.pump();
                }
                if matches!(when, BeforeShowingInTheSameStep) {
                    change(&mut harness);
                }
                set_display(&mut harness, setting.2);
                if matches!(when, AfterShowingInTheSameStep) {
                    change(&mut harness);
                }
                harness.pump();
                assert_eq!(shape(&harness), expected, "{setting:?} {when:?}");
            }
        }
    }
}

#[test]
fn a_hidden_subtree_holds_no_boxes() {
    for setting in SETTINGS {
        let mut harness = page(setting, CONTENT);
        set_display(&mut harness, "none");
        harness.pump();
        for node in harness.query_all("#pane, #pane *") {
            assert!(holds_no_boxes(&harness, node), "{setting:?}");
        }
    }
}

#[test]
fn a_subtree_moved_into_a_hidden_one_can_change_and_be_shown() {
    const MOVED: &str = "<div id=m><div id=m1>a <span id=ms style='display:inline-block'>\
        <i id=mi>b</i></span></div><div id=m2>c</div></div>";
    for setting in SETTINGS {
        let expected = shape(&page(
            setting,
            "<div id=m><div id=m1>a <span id=ms style='display:inline-block'></span></div></div>",
        ));
        // Moved while in the document, and taken out of it first.
        for detach in [false, true] {
            let (wrap, before, display) = setting;
            let mut harness = Harness::from_html(&format!(
                "<html><body><div style='{wrap}'>{before}\
                 <span id=pane style='display:{display}'></span></div>{MOVED}</body></html>"
            ));
            set_display(&mut harness, "none");
            harness.pump();

            let [pane, moved] = ["#pane", "#m"].map(|id| harness.node(id));
            if detach {
                harness.base_mut().mutate().remove_node(moved);
                harness.pump();
            }
            harness.base_mut().mutate().append_children(pane, &[moved]);
            harness.pump();
            let [mi, m2] = ["#mi", "#m2"].map(|id| harness.node(id));
            {
                let mut doc = harness.base_mut();
                let mut mutator = doc.mutate();
                mutator.remove_and_drop_node(mi);
                mutator.remove_and_drop_node(m2);
            }
            harness.pump();

            set_display(&mut harness, setting.2);
            harness.pump();
            assert_eq!(shape(&harness), expected, "{setting:?} detach={detach}");
        }
    }
}
