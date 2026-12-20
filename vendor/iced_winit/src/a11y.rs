use crate::Control;
use crate::futures::futures::channel::mpsc;
use iced_accessibility::{
    A11yId, A11yNode,
    accesskit::{Action, Rect},
};
use iced_runtime::core::{
    Rectangle,
    widget::{Id, Operation, operation::Focusable},
};

use iced_accessibility::accesskit::{
    ActivationHandler, Node, NodeId, Role, Tree, TreeId, TreeUpdate,
};

pub struct WinitActivationHandler {
    pub proxy: mpsc::UnboundedSender<Control>,
    pub title: String,
    pub node_id: u64,
}

impl ActivationHandler for WinitActivationHandler {
    fn request_initial_tree(
        &mut self,
    ) -> Option<iced_accessibility::accesskit::TreeUpdate> {
        let node_id = self.node_id;
        let _ = self
            .proxy
            .unbounded_send(Control::AccessibilityEnabled(true));
        let mut node = Node::new(Role::Window);
        node.set_label(self.title.clone());
        let root = NodeId(node_id);
        Some(TreeUpdate {
            tree_id: TreeId::ROOT,
            nodes: vec![(root, node)],
            tree: Some(Tree::new(root)),
            focus: root,
        })
    }
}

pub struct WinitActionHandler {
    pub id: iced_runtime::core::window::Id,
    pub proxy: mpsc::UnboundedSender<Control>,
}

impl iced_accessibility::accesskit::ActionHandler for WinitActionHandler {
    fn do_action(
        &mut self,
        request: iced_accessibility::accesskit::ActionRequest,
    ) {
        let _ = self
            .proxy
            .unbounded_send(Control::Accessibility(self.id, request));
    }
}

pub struct WinitDeactivationHandler {
    pub proxy: mpsc::UnboundedSender<Control>,
}

impl iced_accessibility::accesskit::DeactivationHandler
    for WinitDeactivationHandler
{
    fn deactivate_accessibility(&mut self) {
        let _ = self
            .proxy
            .unbounded_send(Control::AccessibilityEnabled(false));
    }
}

/// The initial root must keep its ID when the widget hierarchy arrives.
/// Only expose a proper tree. Some custom widgets can repeat a child ID.
pub(crate) fn update(
    root: u64,
    title: String,
    scale: f64,
    widgets: iced_accessibility::A11yTree,
    focus: Option<NodeId>,
) -> TreeUpdate {
    use iced_accessibility::accesskit::Affine;
    use std::collections::{HashMap, HashSet};
    let root = NodeId(root);
    let mut window = Node::new(Role::Window);
    window.set_label(title);
    window.set_transform(Affine::scale(scale));
    let children = widgets
        .root()
        .iter()
        .map(|child| NodeId::from(child.id().clone()))
        .collect::<Vec<_>>();
    let items: Vec<_> = widgets.into();
    let mut items = items.into_iter().collect::<HashMap<_, _>>();
    let mut visited = HashSet::from([root]);
    let mut queue = vec![(root, window, children)];
    let mut nodes = Vec::with_capacity(items.len() + 1);
    while let Some((id, mut node, children)) = queue.pop() {
        let mut unique = Vec::new();
        for child in children {
            if visited.insert(child) {
                let Some(next) = items.remove(&child) else {
                    continue;
                };
                unique.push(child);
                let descendants = next.children().to_vec();
                queue.push((child, next, descendants));
            }
        }
        node.set_children(unique);
        nodes.push((id, node));
    }
    // libcosmic currently broadcasts Click to unrelated buttons. Until
    // dispatch honors the target, present focus and keyboard activation.
    for (_, node) in &mut nodes {
        node.remove_action(Action::Click);
    }
    TreeUpdate {
        tree_id: TreeId::ROOT,
        nodes,
        tree: Some(Tree::new(root)),
        focus: focus.filter(|id| visited.contains(id)).unwrap_or(root),
    }
}

// Toaster, Responsive, Lazy and Sensor pass operations through even
// where they omit a11y_nodes. Collect only explicitly labeled controls
// and displayed document text. Never read editable field contents.
#[derive(Default)]
pub(crate) struct Document {
    pub focus: Option<NodeId>,
    pub nodes: Vec<A11yNode>,
    inside: bool,
    enter: bool,
    sequence: u64,
    row: Option<String>,
    next_row: bool,
}
fn rect(bounds: Rectangle) -> Rect {
    Rect::new(
        bounds.x.into(),
        bounds.y.into(),
        (bounds.x + bounds.width).into(),
        (bounds.y + bounds.height).into(),
    )
}
impl Operation for Document {
    fn container(&mut self, id: Option<&Id>, _: Rectangle) {
        // The reader stays mounted under overlays to preserve its position.
        // Replace supplemental nodes with the currently visible content.
        if let Some(iced_runtime::core::id::Internal::Custom(_, name)) =
            id.map(|id| &id.0)
            && matches!(name.as_ref(), "photo-viewer" | "keyboard-guide")
        {
            self.nodes.clear();
            self.focus = None;
            self.enter = name == "keyboard-guide";
        }
        self.next_row=id.is_some_and(|id|matches!(&id.0,iced_runtime::core::id::Internal::Custom(_,s) if s.starts_with("story-")));
    }
    fn pre_operation(&mut self, id: Option<&Id>) {
        self.enter=id.is_some_and(|id|matches!(&id.0,iced_runtime::core::id::Internal::Custom(_,s) if s=="article"));
    }
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        let was = self.inside;
        self.inside |= std::mem::take(&mut self.enter);
        let row = std::mem::take(&mut self.next_row);
        if row {
            self.row = Some(String::new());
        }
        visit(self);
        if row {
            self.row = None;
        }
        self.inside = was;
    }
    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
        if let Some(label) = &mut self.row {
            if label.len() < 640 && !text.trim().is_empty() {
                if !label.is_empty() {
                    label.push_str(" · ");
                }
                label.extend(text.chars().take(256));
            }
            return;
        }
        if !self.inside || text.trim().is_empty() {
            return;
        }
        let mut node = Node::new(Role::Paragraph);
        node.set_label(text.to_owned());
        node.set_bounds(rect(bounds));
        self.sequence += 1;
        self.nodes
            .push(A11yNode::new(node, u64::MAX - self.sequence));
    }
    fn focusable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        state: &mut dyn Focusable,
    ) {
        use iced_runtime::core::id::Internal;
        let Some(id) = id else { return };
        if matches!(id.0, Internal::Set(_)) {
            return;
        }
        if state.is_focused() {
            self.focus = Some(A11yId::from(id.clone()).into());
        }
        let control = match &id.0 {
            Internal::Custom(_, s) => s.strip_prefix("photo-control:"),
            _ => None,
        };
        let Some(label) = control.or(self.row.as_deref()).filter(|s| !s.is_empty())
        else {
            return;
        };
        let mut node = Node::new(Role::Button);
        node.set_label(label.to_owned());
        node.set_bounds(rect(bounds));
        node.add_action(Action::Focus);
        self.nodes.push(A11yNode::new(node, id.clone()));
    }
}
