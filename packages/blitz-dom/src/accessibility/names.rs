//! Accessible names and descriptions (<https://www.w3.org/TR/accname-1.2/>).

use std::collections::HashMap;

use accesskit::{Node as AccessKitNode, Role};
use markup5ever::LocalName;
use style::properties::longhands::visibility;
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use stylo_taffy::CopyStyleGetters;

use super::roles;
use crate::{BaseDocument, ElementData, Node, NodeData, NodeId, local_name};

/// The names of one document's elements.
pub(super) struct Names<'a> {
    doc: &'a BaseDocument,
    /// The `<label>`s of each control that has any.
    labels: HashMap<NodeId, Vec<NodeId>>,
}

impl<'a> Names<'a> {
    pub(super) fn new(doc: &'a BaseDocument) -> Self {
        let mut labels: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        doc.visit(|label_id, node| {
            if !node.data.is_element_with_tag_name(&local_name!("label")) {
                return;
            }
            let control = match node.attr(local_name!("for")) {
                Some(dom_id) => doc.get_element_by_id(dom_id),
                None => first_control(node),
            };
            if let Some(control) = control {
                labels.entry(control).or_default().push(label_id);
            }
        });
        Self { doc, labels }
    }

    /// The elements which a list of ids refers to.
    pub(super) fn referenced<'r>(&'r self, refs: &'r str) -> impl Iterator<Item = NodeId> + 'r {
        refs.split_ascii_whitespace()
            .filter_map(|dom_id| self.doc.get_element_by_id(dom_id))
    }

    /// Set the name and description of `built`. Returns whether the name stands for the text
    /// under the element, so that the text is not also read by itself.
    pub(super) fn set(
        &self,
        built: &mut AccessKitNode,
        node: &Node,
        element: &ElementData,
        role: Role,
    ) -> bool {
        let title = non_blank(element.attr(local_name!("title")));
        let mut from_content = false;
        let mut name = element
            .attr(local_name!("aria-labelledby"))
            .and_then(|refs| self.text_of_all(self.referenced(refs), None))
            .or_else(|| non_blank(element.attr(local_name!("aria-label"))).map(str::to_owned))
            .or_else(|| self.host_language_name(node, element));
        if roles::names_from_content(role) {
            from_content = true;
            if name.is_none() {
                let mut text = FlatText::default();
                // A control wrapped by a <label> is not part of the text of the label.
                let skip = (role == Role::Label).then(|| first_control(node)).flatten();
                self.write(node, &mut text, skip, false);
                name = text.finish();
            }
        }
        let mut title_is_name = false;
        if name.is_none() {
            title_is_name = title.is_some();
            name = title.map(str::to_owned).or_else(|| {
                element
                    .text_input_data()
                    .and_then(|_| non_blank(element.attr(local_name!("placeholder"))))
                    .map(str::to_owned)
            });
        }

        let description = non_blank(element.attr(local_name!("aria-description")))
            .map(str::to_owned)
            .or_else(|| {
                let refs = element.attr(local_name!("aria-describedby"))?;
                self.text_of_all(self.referenced(refs), None)
            })
            .or_else(|| {
                title
                    .filter(|_| !title_is_name)
                    .filter(|title| name.as_deref() != Some(*title))
                    .map(str::to_owned)
            });
        if let Some(description) = description {
            built.set_description(description);
        }

        let Some(name) = name else {
            return false;
        };
        // AccessKit reads the name of a label from its value.
        if role == Role::Label {
            built.set_value(name);
        } else {
            built.set_label(name);
        }
        from_content
    }

    /// The text of a text box the page draws itself, one line for each block in it.
    pub(super) fn lines_of(&self, node: &Node) -> String {
        let mut lines = Vec::new();
        let mut line = FlatText::default();
        for &child_id in &node.children {
            let child = node.with(child_id);
            let block = child.is_element() && child.is_block_or_atomic_inline();
            if block {
                lines.extend(std::mem::take(&mut line).finish());
            }
            self.write(child, &mut line, None, false);
            if block {
                lines.extend(std::mem::take(&mut line).finish());
            }
        }
        lines.extend(line.finish());
        lines.join("\n")
    }

    /// The name the element has from HTML itself.
    fn host_language_name(&self, node: &Node, element: &ElementData) -> Option<String> {
        if let Some(labels) = self.labels.get(&node.id) {
            // A label does not contribute the content of the control it labels.
            return self.text_of_all(labels.iter().copied(), Some(node.id));
        }
        let child_text = |tag: LocalName| {
            let child = node
                .children
                .iter()
                .copied()
                .find(|&id| node.with(id).data.is_element_with_tag_name(&tag))?;
            self.text_of_all([child], None)
        };
        let attr = |name: LocalName| non_blank(element.attr(name)).map(str::to_owned);
        match &*element.name.local {
            "img" | "area" => attr(local_name!("alt")),
            "input" => match element.attr(local_name!("type")) {
                Some("image") => attr(local_name!("alt")),
                Some("button") => attr(local_name!("value")),
                Some("submit") => attr(local_name!("value")).or_else(|| Some("Submit".into())),
                Some("reset") => attr(local_name!("value")).or_else(|| Some("Reset".into())),
                _ => None,
            },
            "fieldset" => child_text(local_name!("legend")),
            "table" => child_text(local_name!("caption")),
            "figure" => child_text(local_name!("figcaption")),
            "svg" => child_text(local_name!("title")),
            _ => None,
        }
    }

    /// The text of the elements an element is named or described by, which counts whether or
    /// not they are hidden themselves.
    fn text_of_all(
        &self,
        ids: impl IntoIterator<Item = NodeId>,
        skip: Option<NodeId>,
    ) -> Option<String> {
        let mut text = FlatText::default();
        for id in ids {
            if let Some(node) = self.doc.get_node(id) {
                self.write(node, &mut text, skip, is_in_hidden_subtree(node));
                text.break_word();
            }
        }
        text.finish()
    }

    /// Write the text alternative of a subtree, leaving out the node `skip`.
    fn write(&self, node: &Node, out: &mut FlatText, skip: Option<NodeId>, include_hidden: bool) {
        if skip == Some(node.id) {
            return;
        }
        let element = match &node.data {
            NodeData::Text(data) => {
                out.push(&data.content);
                return;
            }
            NodeData::Element(element) | NodeData::AnonymousBlock(element) => element,
            _ => return,
        };
        if !include_hidden && node.is_hidden_for_naming() {
            return;
        }
        if let Some(input) = element.text_input_data() {
            // A password is not part of any name.
            if element.attr(local_name!("type")) != Some("password") {
                out.push(&input.editor.text());
            }
            return;
        }
        if let Some(label) = non_blank(element.attr(local_name!("aria-label"))) {
            out.push(label);
            return;
        }
        match &*element.name.local {
            "br" => return out.break_word(),
            "img" => {
                if let Some(alt) = non_blank(element.attr(local_name!("alt"))) {
                    out.push(alt);
                }
                return;
            }
            _ => {}
        }
        let children = node
            .before()
            .into_iter()
            .chain(node.children.iter().copied())
            .chain(node.after());
        for child_id in children {
            let child = node.with(child_id);
            let apart = child.is_block_or_atomic_inline();
            if apart {
                out.break_word();
            }
            self.write(child, out, skip, include_hidden);
            if apart {
                out.break_word();
            }
        }
    }
}

/// The first control inside a `<label>` with no `for`.
fn first_control(node: &Node) -> Option<NodeId> {
    node.children.iter().copied().find_map(|child_id| {
        let child = node.with(child_id);
        let element = child.element_data()?;
        match &*element.name.local {
            "button" | "input" | "meter" | "output" | "progress" | "select" | "textarea" => {
                Some(child_id)
            }
            _ => first_control(child),
        }
    })
}

fn is_in_hidden_subtree(node: &Node) -> bool {
    std::iter::successors(Some(node), |node| {
        node.parent.map(|parent| node.with(parent))
    })
    .any(Node::is_hidden_for_naming)
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim_ascii().is_empty())
}

impl Node {
    // https://www.w3.org/TR/wai-aria-1.2/#tree_exclusion
    pub(super) fn is_hidden_from_accessibility_tree(&self) -> bool {
        self.try_stylo_element_data()
            .as_ref()
            .and_then(|s| s.get())
            .and_then(|s| {
                let style = s.styles.get_primary()?;
                Some(
                    style.get_box().get_display().is_none()
                        || style.clone_visibility() != visibility::computed_value::T::Visible,
                )
            })
            .unwrap_or(false)
    }

    // https://www.w3.org/TR/accname-1.2/#comp_hidden_not_referenced
    fn is_hidden_for_naming(&self) -> bool {
        self.is_hidden_from_accessibility_tree()
            || self.attr(local_name!("aria-hidden")) == Some("true")
            || self.attr(local_name!("inert")).is_some()
    }

    fn is_block_or_atomic_inline(&self) -> bool {
        self.display_style()
            .is_some_and(|display| match display.outside() {
                DisplayOutside::Inline => display.inside() != DisplayInside::Flow,
                DisplayOutside::None => false,
                _ => true,
            })
    }
}

/// Text with its white space collapsed.
#[derive(Default)]
pub(super) struct FlatText {
    text: String,
    pending_space: bool,
}

impl FlatText {
    pub(super) fn push(&mut self, text: &str) {
        for (i, word) in text.split(|c: char| c.is_ascii_whitespace()).enumerate() {
            self.pending_space |= i > 0;
            if word.is_empty() {
                continue;
            }
            if self.pending_space && !self.text.is_empty() {
                self.text.push(' ');
            }
            self.pending_space = false;
            self.text.push_str(word);
        }
    }

    fn break_word(&mut self) {
        self.pending_space = true;
    }

    /// The text, if there is any.
    pub(super) fn finish(self) -> Option<String> {
        Some(self.text).filter(|text| !text.is_empty())
    }
}
