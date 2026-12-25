//! The accessibility tree of a document, as AccessKit is told it.
//!
//! The documents in `<iframe>`s are part of the one tree, each under the node of its frame.
//! Nodes of the outermost document are known by their [`BlitzNodeId`]; nodes of framed
//! documents and the text runs of text inputs are given ids of their own, which last as long
//! as the nodes they stand for.

mod actions;
mod names;
mod roles;
mod states;
mod text_input;
mod text_runs;

pub use actions::perform_accessibility_action;

use std::collections::HashMap;

use accesskit::{Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};
use markup5ever::LocalName;

use crate::{BaseDocument, NodeData, NodeId as BlitzNodeId, Point, local_name};
use names::{FlatText, Names};

/// The id of the node standing for the window, which is the root of the tree.
const WINDOW_ID: NodeId = NodeId(u64::MAX);

/// Ids handed out here start above any [`BlitzNodeId`] that a document can reach.
const FIRST_ALLOCATED_ID: u64 = 1 << 63;

/// What an AccessKit node stands for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct NodeKey {
    document: usize,
    node: BlitzNodeId,
    /// 0 for the node itself, n for the nth text run of a text input.
    run: u32,
}

/// The ids of the nodes in the tree last built.
#[derive(Default)]
pub(crate) struct AccessibilityIds {
    allocated: u64,
    ids: HashMap<NodeKey, NodeId>,
    keys: HashMap<NodeId, NodeKey>,
}

/// A tree being built.
struct Builder<'a> {
    /// The id of the outermost document.
    root_document: usize,
    ids: &'a mut AccessibilityIds,
    /// The ids of the last tree, to be carried over. What is left here is gone.
    previous: HashMap<NodeKey, NodeId>,
    nodes: Vec<(NodeId, Node)>,
}

impl Builder<'_> {
    fn id(&mut self, key: NodeKey) -> NodeId {
        let id = if key.document == self.root_document && key.run == 0 {
            NodeId(key.node.as_u64())
        } else if let Some(id) = self.previous.get(&key) {
            *id
        } else if let Some(id) = self.ids.ids.get(&key) {
            *id
        } else {
            self.ids.allocated += 1;
            NodeId(FIRST_ALLOCATED_ID + self.ids.allocated)
        };
        self.ids.ids.insert(key, id);
        self.ids.keys.insert(id, key);
        id
    }
}

/// One document's part of a tree being built.
struct Pass<'a> {
    doc: &'a BaseDocument,
    /// Where the document's viewport is, in the outermost document's client coordinates.
    origin: Point<f64>,
    names: Names<'a>,
    /// Where each node of this document that is in the tree sits in [`Builder::nodes`].
    included: HashMap<BlitzNodeId, usize>,
    /// Elements which name other elements by id, to be filled in once all are built.
    referring: Vec<BlitzNodeId>,
    /// The focused node inside each frame that has one.
    frame_focus: HashMap<BlitzNodeId, NodeId>,
}

impl BaseDocument {
    /// The whole accessibility tree, the documents in frames included.
    pub fn build_accessibility_tree(&self) -> TreeUpdate {
        let mut ids = self
            .accessibility_ids
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = std::mem::take(&mut ids.ids);
        ids.keys.clear();
        let mut builder = Builder {
            root_document: self.id(),
            ids: &mut ids,
            previous,
            nodes: Vec::new(),
        };

        let mut window = Node::new(Role::Window);
        let (width, height) = self.viewport().window_size;
        window.set_bounds(Rect::new(0.0, 0.0, f64::from(width), f64::from(height)));
        let (root, focus) = builder.document(self, Point::ZERO);
        if let Some(root) = root {
            window.push_child(root);
        }
        builder.nodes.push((WINDOW_ID, window));

        TreeUpdate {
            tree_id: TreeId::ROOT,
            nodes: builder.nodes,
            tree: Some(TreeInfo::new(WINDOW_ID)),
            focus: focus.unwrap_or(WINDOW_ID),
        }
    }
}

impl Builder<'_> {
    /// Add a document's nodes. Returns the id of its root and of what has its focus.
    fn document(
        &mut self,
        doc: &BaseDocument,
        origin: Point<f64>,
    ) -> (Option<NodeId>, Option<NodeId>) {
        let mut pass = Pass {
            doc,
            origin,
            names: Names::new(doc),
            included: HashMap::new(),
            referring: Vec::new(),
            frame_focus: HashMap::new(),
        };
        let root = self.node(&mut pass, doc.root_node().id, false);
        self.relate(&pass);
        let focus = self.focus_of(&pass);
        (root, focus)
    }

    /// Add `node_id` and what is under it. `named` says that an ancestor's name already holds
    /// the text here.
    fn node(&mut self, pass: &mut Pass<'_>, node_id: BlitzNodeId, named: bool) -> Option<NodeId> {
        let doc = pass.doc;
        let node = doc.get_node(node_id)?;
        let key = NodeKey {
            document: doc.id(),
            node: node_id,
            run: 0,
        };

        let mut built;
        let mut children_named = named;
        let mut children = true;
        match &node.data {
            NodeData::Document(_) => {
                built = Node::new(if doc.id() == self.root_document {
                    Role::Window
                } else {
                    Role::Document
                });
                let scale = doc.viewport().scale_f64();
                let (width, height) = doc.viewport().window_size;
                let (x, y) = (pass.origin.x * scale, pass.origin.y * scale);
                built.set_bounds(Rect::new(x, y, x + f64::from(width), y + f64::from(height)));
            }
            NodeData::Text(data) => {
                if named {
                    return None;
                }
                let mut text = FlatText::default();
                text.push(&data.content);
                let text = text.finish()?;
                built = Node::new(Role::Label);
                built.set_value(text);
                if let Some(bounds) = node.parent.and_then(|parent| pass.bounds(parent)) {
                    built.set_bounds(bounds);
                }
            }
            NodeData::Element(element) => {
                if node.is_hidden_from_accessibility_tree() {
                    return None;
                }
                let role = roles::role_of(element);
                built = Node::new(role);
                states::set(&mut built, node, element, role);
                let named_from_content = pass.names.set(&mut built, node, element, role);
                if let Some(bounds) = pass.bounds(node_id) {
                    built.set_bounds(bounds);
                }
                children_named |= named_from_content;

                if element.text_input_data().is_some() {
                    children = false;
                    let origin = pass.origin;
                    text_input::set(&mut built, doc, node, origin, |run, run_node| {
                        let id = self.id(NodeKey { run, ..key });
                        if let Some(run_node) = run_node {
                            self.nodes.push((id, run_node));
                        }
                        id
                    });
                } else if roles::is_text_box(role) {
                    // A text box the page draws itself: its text is its value.
                    children_named = true;
                    built.set_value(pass.names.lines_of(node));
                }

                if element.attr(local_name!("aria-labelledby")).is_some()
                    || element.attr(local_name!("aria-describedby")).is_some()
                    || element.attr(local_name!("aria-controls")).is_some()
                    || element.attr(local_name!("aria-activedescendant")).is_some()
                {
                    pass.referring.push(node_id);
                }

                if let Some(framed) = element.sub_doc_data() {
                    children = false;
                    let framed = framed.inner();
                    if let Some(origin) = doc.frame_content_origin(node_id) {
                        let origin = Point {
                            x: pass.origin.x + origin.x,
                            y: pass.origin.y + origin.y,
                        };
                        let (root, focus) = self.document(&framed, origin);
                        if let Some(root) = root {
                            built.push_child(root);
                        }
                        if let Some(focus) = focus {
                            pass.frame_focus.insert(node_id, focus);
                        }
                    }
                }
            }
            NodeData::Comment { .. } | NodeData::AnonymousBlock(_) => return None,
        }

        if children {
            for &child in &node.children {
                if let Some(child) = self.node(pass, child, children_named) {
                    built.push_child(child);
                }
            }
        }

        let id = self.id(key);
        pass.included.insert(node_id, self.nodes.len());
        self.nodes.push((id, built));
        Some(id)
    }

    /// Fill in what elements say about other elements. Only nodes in the tree are referred to.
    fn relate(&mut self, pass: &Pass<'_>) {
        for &node_id in &pass.referring {
            let (Some(node), Some(&index)) =
                (pass.doc.get_node(node_id), pass.included.get(&node_id))
            else {
                continue;
            };
            let targets = |name: LocalName| {
                node.attr(name)
                    .into_iter()
                    .flat_map(|refs| pass.names.referenced(refs))
                    .filter_map(|target| pass.included.get(&target))
                    .map(|&index| self.nodes[index].0)
                    .collect::<Vec<_>>()
            };
            let labelled_by = targets(local_name!("aria-labelledby"));
            let described_by = targets(local_name!("aria-describedby"));
            let controls = targets(local_name!("aria-controls"));
            let active = targets(local_name!("aria-activedescendant"));

            let built = &mut self.nodes[index].1;
            for target in labelled_by {
                built.push_labelled_by(target);
            }
            for target in described_by {
                built.push_described_by(target);
            }
            for target in controls {
                built.push_controlled(target);
            }
            if let Some(&target) = active.first() {
                built.set_active_descendant(target);
            }
        }
    }

    /// What the system is told has the focus: the focused element's active descendant, or else
    /// the element itself, or the nearest of its ancestors that is in the tree.
    fn focus_of(&self, pass: &Pass<'_>) -> Option<NodeId> {
        let mut focused = pass.doc.focus_node_id?;
        if let Some(&framed) = pass.frame_focus.get(&focused) {
            return Some(framed);
        }
        loop {
            if let Some(&index) = pass.included.get(&focused) {
                let (id, node) = &self.nodes[index];
                return Some(node.active_descendant().unwrap_or(*id));
            }
            focused = pass.doc.get_node(focused)?.parent?;
        }
    }
}

impl Pass<'_> {
    /// The node's box in physical pixels of the window.
    fn bounds(&self, node_id: BlitzNodeId) -> Option<Rect> {
        let rect = self.doc.get_client_bounding_rect(node_id)?;
        if rect.width <= 0.0 && rect.height <= 0.0 {
            return None;
        }
        let scale = self.doc.viewport().scale_f64();
        let (x, y) = (self.origin.x + rect.x, self.origin.y + rect.y);
        Some(Rect::new(
            x * scale,
            y * scale,
            (x + rect.width) * scale,
            (y + rect.height) * scale,
        ))
    }
}
