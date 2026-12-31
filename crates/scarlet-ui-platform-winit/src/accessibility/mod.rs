//! The bridge to the operating system's assistive technology.
//!
//! AccessKit speaks AT-SPI on Linux and the BSDs, UI Automation on Windows and
//! NSAccessibility on macOS. It asks for a tree when something starts to read
//! the window; until then the core collects nothing.

mod convert;
mod platform;
mod text;

use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, NodeId, TreeId, TreeInfo,
    TreeUpdate,
};
use scarlet_ui_core::accessibility::{
    AccessibilityActionRequest, AccessibilityId, AccessibilityNode, AccessibilityTree,
};
use scarlet_ui_core::wake_application;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use text::TextRuns;
use winit::event::WindowEvent;
use winit::window::Window;

/// Whether [`WindowAccessibility::new`] must come before the window is shown.
pub(crate) const NEEDS_HIDDEN_WINDOW: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// Requests, which may arrive on any thread.
#[derive(Default)]
struct Requests {
    active: AtomicBool,
    /// The next update must have every node.
    full: AtomicBool,
    actions: Mutex<VecDeque<ActionRequest>>,
}

#[derive(Clone)]
struct Handler(Arc<Requests>);

impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.full.store(true, Ordering::Release);
        self.0.active.store(true, Ordering::Release);
        wake_application();
        None
    }
}

impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        self.0
            .actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(request);
        wake_application();
    }
}

impl DeactivationHandler for Handler {
    fn deactivate_accessibility(&mut self) {
        self.0.active.store(false, Ordering::Release);
        wake_application();
    }
}

/// What assistive technology was last told.
#[derive(Default)]
struct Published {
    nodes: BTreeMap<AccessibilityId, AccessibilityNode>,
    texts: BTreeMap<AccessibilityId, TextRuns>,
    focus: Option<AccessibilityId>,
    scale: f64,
}

impl Published {
    /// Take over a tree and return what is new in it, or everything.
    fn update(&mut self, tree: AccessibilityTree, scale: f64, full: bool) -> TreeUpdate {
        let mut old = core::mem::take(&mut self.nodes);
        let mut old_texts = core::mem::take(&mut self.texts);
        if full {
            old.clear();
            old_texts.clear();
        }
        let rescaled = core::mem::replace(&mut self.scale, scale) != scale;
        let mut nodes = vec![];
        for node in tree.nodes {
            let previous = old.remove(&node.id);
            let old_text = old_texts.remove(&node.id);
            let unchanged = previous.is_some_and(|previous| previous == node)
                && !(rescaled && node.id == AccessibilityId::WINDOW);
            if let Some(text) = &node.properties.text {
                let runs = match old_text {
                    Some(runs) if unchanged || runs.is_for(text) => runs,
                    old_text => {
                        let runs = TextRuns::new(node.id, &text.document);
                        runs.nodes(old_text.as_ref(), &mut nodes);
                        runs
                    }
                };
                self.texts.insert(node.id, runs);
            }
            if !unchanged {
                nodes.push((
                    NodeId(node.id.get()),
                    convert::node(&node, self.texts.get(&node.id), scale),
                ));
            }
            self.nodes.insert(node.id, node);
        }
        self.focus = Some(tree.focus);
        TreeUpdate {
            nodes,
            tree: full.then(|| {
                let mut info = TreeInfo::new(NodeId(AccessibilityId::WINDOW.get()));
                info.toolkit_name = Some("ScarletUI".into());
                info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
                info
            }),
            tree_id: TreeId::ROOT,
            focus: NodeId(tree.focus.get()),
        }
    }

    /// The tree again, to publish it in full.
    fn take_tree(&mut self) -> Option<AccessibilityTree> {
        let focus = self.focus.take()?;
        self.texts.clear();
        Some(AccessibilityTree {
            nodes: core::mem::take(&mut self.nodes).into_values().collect(),
            focus,
        })
    }
}

/// The accessibility of one window.
pub(crate) struct WindowAccessibility {
    adapter: platform::Adapter,
    requests: Arc<Requests>,
    published: Published,
    /// A tree that could not be delivered yet.
    waiting: Option<(AccessibilityTree, f64)>,
}

impl WindowAccessibility {
    /// Prepare a window, as [`NEEDS_HIDDEN_WINDOW`] says.
    pub fn new(window: &Window) -> Option<Self> {
        let requests = Arc::new(Requests::default());
        let handler = Handler(requests.clone());
        Some(Self {
            adapter: platform::Adapter::new(window, handler)?,
            requests,
            published: Published::default(),
            waiting: None,
        })
    }

    pub fn process_event(&mut self, window: &Window, event: &WindowEvent) {
        self.adapter.process_event(window, event);
    }

    pub fn is_active(&mut self) -> bool {
        if !self.requests.active.load(Ordering::Acquire) {
            if self.published.focus.is_some() || self.waiting.is_some() {
                self.published = Published::default();
                self.waiting = None;
            }
            return false;
        }
        if self.waiting.is_none() && self.requests.full.load(Ordering::Acquire) {
            // Reading stopped and started again between two calls.
            let scale = self.published.scale;
            self.waiting = self.published.take_tree().map(|tree| (tree, scale));
        }
        self.publish();
        true
    }

    pub fn sync(&mut self, tree: AccessibilityTree, scale: f64) {
        self.waiting = Some((tree, scale));
        self.publish();
    }

    fn publish(&mut self) {
        if self.waiting.is_none() {
            return;
        }
        let Self {
            adapter,
            requests,
            published,
            waiting,
        } = self;
        // The adapter calls this only while something reads the window.
        adapter.update_if_active(|| {
            let full = requests.full.swap(false, Ordering::AcqRel);
            let (tree, scale) = waiting.take().expect("checked above");
            published.update(tree, scale, full)
        });
    }

    /// Whether a tree has to be offered again. The adapter only takes it once it
    /// has handled the request for it, and does not tell when.
    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn poll_action(&mut self) -> Option<AccessibilityActionRequest> {
        loop {
            let request = self
                .requests
                .actions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()?;
            let texts = &self.published.texts;
            if let Some(action) = convert::action(request, |id| texts.get(&id)) {
                return Some(action);
            }
        }
    }
}

#[cfg(test)]
mod tests;
