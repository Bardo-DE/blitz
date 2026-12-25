//! What assistive technology is told of a page, and what it can ask of it.

use accesskit::{Action, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeUpdate};
use blitz_dom::perform_accessibility_action;
use blitz_test_harness::Harness;

const PAGE: &str = r##"<html><body style="margin:0">
    <h1>The <em>signed</em> contract</h1>
    <button>Save</button>
    <label>Subject <input id="subject" type="text" style="width:200px"></label>
    <div id="list" role="listbox" tabindex="0" aria-activedescendant="second">
        <div role="option" aria-posinset="1" aria-setsize="2">First</div>
        <div id="second" role="option" aria-selected="true" aria-posinset="2" aria-setsize="2">Second</div>
    </div>
    <iframe title="Message" style="width:300px;height:100px;border:0"
        srcdoc="<body style='margin:0'><p>Framed words</p><input type=checkbox></body>"></iframe>
</body></html>"##;

fn tree(harness: &Harness) -> TreeUpdate {
    harness.base().build_accessibility_tree()
}

#[track_caller]
fn find(tree: &TreeUpdate, matches: impl Fn(&Node) -> bool) -> (NodeId, &Node) {
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| matches(node))
        .expect("no node matches");
    (*id, node)
}

fn request(harness: &mut Harness, action: Action, target_node: NodeId) -> bool {
    let done = perform_accessibility_action(
        &mut harness.doc,
        &ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data: None,
        },
    );
    harness.pump();
    done
}

#[test]
fn what_is_named_by_its_content_has_a_name_and_no_text_of_its_own() {
    let harness = Harness::from_html(PAGE);
    let tree = tree(&harness);
    let (_, heading) = find(&tree, |node| node.role() == Role::Heading);
    assert_eq!(heading.label(), Some("The signed contract"));
    let (_, button) = find(&tree, |node| node.role() == Role::Button);
    assert_eq!(button.label(), Some("Save"));
    assert!(
        tree.nodes
            .iter()
            .all(|(_, node)| node.value() != Some("Save"))
    );
    let (_, field) = find(&tree, |node| node.role() == Role::TextInput);
    assert_eq!(field.label(), Some("Subject"));
}

#[test]
fn an_option_says_where_it_stands_and_the_focus_follows_the_active_one() {
    let mut harness = Harness::from_html(PAGE);
    let list = harness.node("#list");
    harness.base_mut().set_focus_to(list);
    harness.pump();
    let tree = tree(&harness);
    let (id, second) = find(&tree, |node| node.label() == Some("Second"));
    assert_eq!(second.position_in_set(), Some(1));
    assert_eq!(second.size_of_set(), Some(2));
    assert_eq!(second.is_selected(), Some(true));
    assert_eq!(tree.focus, id);
}

#[test]
fn a_frame_is_part_of_the_tree_and_can_be_clicked_in() {
    let mut harness = Harness::from_html(PAGE);
    let before = tree(&harness);
    let (_, frame) = find(&before, |node| node.role() == Role::Iframe);
    assert_eq!(frame.label(), Some("Message"));
    let (document, _) = find(&before, |node| node.role() == Role::Document);
    assert_eq!(frame.children(), [document]);
    let (_, words) = find(&before, |node| node.value() == Some("Framed words"));
    let frame_box = frame.bounds().expect("the frame has a box");
    let words_box = words.bounds().expect("the words have a box");
    assert!(words_box.y0 >= frame_box.y0 && words_box.y1 <= frame_box.y1);

    let (checkbox, node) = find(&before, |node| node.role() == Role::CheckBox);
    assert_eq!(node.toggled(), Some(Toggled::False));
    assert!(request(&mut harness, Action::Click, checkbox));
    let after = tree(&harness);
    let (same, node) = find(&after, |node| node.role() == Role::CheckBox);
    assert_eq!(same, checkbox, "a framed node keeps its id");
    assert_eq!(node.toggled(), Some(Toggled::True));
}

#[test]
fn a_text_field_says_its_value_and_where_the_caret_is() {
    let mut harness = Harness::from_html(PAGE);
    harness.click("#subject");
    harness.type_text("noon today");
    let tree = tree(&harness);
    let (_, field) = find(&tree, |node| node.role() == Role::TextInput);
    assert_eq!(field.value(), Some("noon today"));
    let (run_id, run) = find(&tree, |node| node.role() == Role::TextRun);
    assert_eq!(field.children(), [run_id]);
    assert_eq!(run.value(), Some("noon today"));
    assert_eq!(run.character_lengths(), [1; 10]);
    assert_eq!(run.word_starts(), [0, 5]);
    let selection = field.text_selection().expect("there is a caret");
    assert_eq!(selection.focus.node, run_id);
    assert_eq!(selection.focus.character_index, 10);
    assert_eq!(selection.anchor, selection.focus);
}
