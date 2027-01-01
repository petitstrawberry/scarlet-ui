//! Menu model definitions for application menu bars.

use crate::os::{Mutex, spawn_detached};
use crate::views::{MenuAction, MenuBar, MenuItem, MenuItemContent};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

/// Menu activation callback.
///
/// Callbacks execute on a detached worker rather than the application event
/// loop. The `Send + Sync` contract permits that execution model and prevents
/// blocking IPC or filesystem work from freezing every window in the process.
pub type MenuCallback = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Clone)]
#[non_exhaustive]
pub enum MenuEntry {
    Item(MenuItemModel),
    Separator,
}

#[derive(Clone)]
pub struct MenuItemModel {
    id: String,
    title: String,
    enabled: bool,
    checked: bool,
    shortcut: Option<String>,
    children: Vec<MenuEntry>,
    on_activate: Option<MenuCallback>,
}

impl MenuItemModel {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            enabled: true,
            checked: false,
            shortcut: None,
            children: Vec::new(),
            on_activate: None,
        }
    }

    /// Create an app-menu item. The taskbar merges its children into the
    /// auto-generated app-name dropdown.
    pub fn app() -> Self {
        Self::new("__app__", "")
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Set the checked state shown by native and in-process menus.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn checked_value(&self) -> bool {
        self.checked
    }

    pub fn children(mut self, children: Vec<MenuEntry>) -> Self {
        self.children = children;
        self
    }

    pub fn on_activate(mut self, callback: MenuCallback) -> Self {
        self.on_activate = Some(callback);
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn enabled_value(&self) -> bool {
        self.enabled
    }

    pub fn shortcut_value(&self) -> Option<&str> {
        self.shortcut.as_deref()
    }

    pub fn children_value(&self) -> &[MenuEntry] {
        &self.children
    }

    /// Build the existing shared menu row, preserving its action and metadata.
    /// Submenu opening is owned by the caller using [`Self::children_value`].
    /// Commands follow the same deferred execution policy as native menu events.
    pub fn to_menu_content(&self) -> MenuItemContent {
        let mut content = MenuItemContent::new(self.title())
            .enabled(self.enabled)
            .checked(self.checked);
        if let Some(shortcut) = &self.shortcut {
            content = content.shortcut(shortcut.clone());
        }
        if !self.children.is_empty() {
            content = content.action(MenuAction::Submenu);
        }
        if self.enabled {
            if let Some(callback) = &self.on_activate {
                let callback = Arc::clone(callback);
                content = content.callback(move || {
                    let callback = Arc::clone(&callback);
                    spawn_menu_callback(move || callback());
                });
            }
        }
        content
    }
}

#[derive(Clone)]
pub struct MenuBarModel {
    items: Vec<MenuItemModel>,
}

impl MenuBarModel {
    pub fn new(items: Vec<MenuItemModel>) -> Self {
        Self { items }
    }

    pub fn items(&self) -> &[MenuItemModel] {
        &self.items
    }

    pub fn menu_titles(&self) -> String {
        let mut out = String::new();
        for (idx, item) in self.items.iter().enumerate() {
            if idx > 0 {
                out.push('|');
            }
            out.push_str(item.title());
        }
        out
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"items\":[");
        for (idx, item) in self.items.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_menu_item_json(&mut out, item);
        }
        out.push_str("]}");
        out
    }

    pub fn to_menu_bar_view(&self) -> MenuBar {
        let items = self
            .items
            .iter()
            .map(|item| {
                let mut view = MenuItem::new(item.title());
                if item.enabled && item.children.is_empty() {
                    if let Some(callback) = &item.on_activate {
                        let callback = Arc::clone(callback);
                        view = view.on_click(move || {
                            let callback = Arc::clone(&callback);
                            spawn_menu_callback(move || callback());
                        });
                    }
                }
                view
            })
            .collect();
        MenuBar::new(items)
    }
}

impl Default for MenuBarModel {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

fn write_menu_item_json(out: &mut String, item: &MenuItemModel) {
    out.push('{');
    out.push_str("\"id\":\"");
    push_json_string(out, item.id());
    out.push_str("\",\"title\":\"");
    push_json_string(out, item.title());
    out.push_str("\",\"enabled\":");
    out.push_str(if item.enabled_value() {
        "true"
    } else {
        "false"
    });
    out.push_str(",\"checked\":");
    out.push_str(if item.checked_value() {
        "true"
    } else {
        "false"
    });
    out.push_str(",\"shortcut\":");
    if let Some(sc) = item.shortcut_value() {
        out.push('"');
        push_json_string(out, sc);
        out.push('"');
    } else {
        out.push_str("null");
    }
    out.push_str(",\"items\":[");
    for (idx, entry) in item.children_value().iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        match entry {
            MenuEntry::Separator => out.push_str("{\"separator\":true}"),
            MenuEntry::Item(child) => write_menu_item_json(out, child),
        }
    }
    out.push_str("]}");
}

fn push_json_string(out: &mut String, value: &str) {
    // JSON strings are UTF-8, so escaping must operate on Unicode scalar
    // values rather than individual bytes. Casting UTF-8 continuation bytes
    // to `char` corrupts titles such as `Open…` and other non-ASCII text.
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => {
                let _ = alloc::fmt::write(out, format_args!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
}

type MenuCallbackKey = (u32, String);

static MENU_CALLBACKS: Mutex<BTreeMap<MenuCallbackKey, MenuCallback>> = Mutex::new(BTreeMap::new());
static MENU_CALLBACKS_IN_FLIGHT: Mutex<BTreeSet<MenuCallbackKey>> = Mutex::new(BTreeSet::new());

/// Run a callback off the UI thread, then have the runner look at whatever
/// plain data it changed. This happens even if the callback panics.
fn spawn_menu_callback(callback: impl FnOnce() + Send + 'static) {
    struct WakeWhenDone;
    impl Drop for WakeWhenDone {
        fn drop(&mut self) {
            crate::activity::wake_application();
        }
    }
    spawn_detached(move || {
        let _wake = WakeWhenDone;
        callback();
    });
}

struct MenuCallbackCompletion {
    key: MenuCallbackKey,
}

impl Drop for MenuCallbackCompletion {
    fn drop(&mut self) {
        MENU_CALLBACKS_IN_FLIGHT.lock().remove(&self.key);
    }
}

pub fn register_menu_callbacks(window_id: u32, menu_bar: &MenuBarModel) {
    let mut registry = MENU_CALLBACKS.lock();
    registry.retain(|(id, _), _| *id != window_id);
    for item in menu_bar.items() {
        collect_callbacks(window_id, item, &mut registry);
    }
}

/// Invoke a menu callback without blocking the application event loop.
///
/// At most one invocation of a given `(window, item)` callback may run at a
/// time. Repeated activation while a slow callback is still performing IPC is
/// treated as handled but does not start duplicate work.
pub fn invoke_menu_callback(window_id: u32, item_id: &str) -> bool {
    let key = (window_id, item_id.to_string());
    let callback = MENU_CALLBACKS.lock().get(&key).cloned();
    let Some(callback) = callback else {
        return false;
    };

    if !MENU_CALLBACKS_IN_FLIGHT.lock().insert(key.clone()) {
        return true;
    }

    spawn_menu_callback(move || {
        let _completion = MenuCallbackCompletion { key };
        callback();
    });
    true
}

pub fn unregister_menu_callbacks(window_id: u32) {
    MENU_CALLBACKS
        .lock()
        .retain(|(registered_window_id, _), _| *registered_window_id != window_id);
}

fn collect_callbacks(
    window_id: u32,
    item: &MenuItemModel,
    registry: &mut BTreeMap<MenuCallbackKey, MenuCallback>,
) {
    if !item.enabled_value() {
        return;
    }
    if let Some(callback) = &item.on_activate {
        registry.insert((window_id, item.id().to_string()), callback.clone());
    }
    for entry in item.children_value() {
        if let MenuEntry::Item(child) = entry {
            collect_callbacks(window_id, child, registry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MENU_CALLBACKS_IN_FLIGHT, MenuBarModel, MenuEntry, MenuItemModel, invoke_menu_callback,
        register_menu_callbacks, unregister_menu_callbacks,
    };
    use alloc::sync::Arc;
    use alloc::vec;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;
    use std::time::Duration;

    #[test]
    fn menu_json_preserves_unicode_text() {
        let json = MenuBarModel::new(vec![MenuItemModel::new("file", "File").children(vec![
            MenuEntry::Item(MenuItemModel::new("open", "Open…").shortcut("Ctrl+O")),
        ])])
        .to_json();

        assert!(json.contains("\"title\":\"Open…\""));
        assert!(json.contains("\"shortcut\":\"Ctrl+O\""));
    }

    #[test]
    fn menu_conversion_preserves_checked_disabled_shortcut_and_submenu_metadata() {
        let item = MenuItemModel::new("toggle", "Visible")
            .checked(true)
            .enabled(false)
            .shortcut("Ctrl+V");
        let row = item.to_menu_content();
        assert!(row.checked_value());
        assert!(!row.enabled_value());
        assert_eq!(row.label(), "Visible");
        assert_eq!(row.shortcut_value(), Some("Ctrl+V"));
        let parent = MenuItemModel::new("view", "View")
            .children(vec![MenuEntry::Item(item), MenuEntry::Separator]);
        assert!(matches!(
            parent.to_menu_content().action_value(),
            crate::views::MenuAction::Submenu
        ));
        let json = MenuBarModel::new(vec![parent]).to_json();
        assert!(json.contains("\"enabled\":false,\"checked\":true,\"shortcut\":\"Ctrl+V\""));
        assert!(json.contains("{\"separator\":true}"));
    }

    #[test]
    fn converted_cloned_command_invokes_original_callback_deferred() {
        let (sent, received) = std::sync::mpsc::channel();
        let item = MenuItemModel::new("run", "Run").on_activate(Arc::new(move || {
            sent.send(()).unwrap();
        }));
        let row = item.to_menu_content().clone();
        row.get_callback().unwrap()();
        received
            .recv_timeout(Duration::from_secs(2))
            .expect("original callback invoked");
    }

    #[test]
    fn disabled_menu_commands_and_descendants_are_not_registered() {
        let window_id = 0xfeee;
        let callback: super::MenuCallback = Arc::new(|| panic!("disabled command ran"));
        let menu = MenuBarModel::new(vec![
            MenuItemModel::new("disabled", "Disabled")
                .enabled(false)
                .on_activate(callback.clone()),
            MenuItemModel::new("parent", "Parent")
                .enabled(false)
                .children(vec![MenuEntry::Item(
                    MenuItemModel::new("child", "Child").on_activate(callback),
                )]),
        ]);
        register_menu_callbacks(window_id, &menu);
        assert!(!invoke_menu_callback(window_id, "disabled"));
        assert!(!invoke_menu_callback(window_id, "child"));
        unregister_menu_callbacks(window_id);
    }

    #[test]
    fn slow_menu_callback_runs_off_thread_and_is_not_reentered() {
        let window_id = 0xfeed;
        let key = (window_id, String::from("open"));
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_callback = Arc::clone(&calls);
        let started = Arc::new(Barrier::new(2));
        let started_for_callback = Arc::clone(&started);
        let release = Arc::new(Barrier::new(2));
        let release_for_callback = Arc::clone(&release);
        let callback = Arc::new(move || {
            calls_for_callback.fetch_add(1, Ordering::AcqRel);
            started_for_callback.wait();
            release_for_callback.wait();
        });
        let menu = MenuBarModel::new(vec![MenuItemModel::new("file", "File").children(vec![
            MenuEntry::Item(MenuItemModel::new("open", "Open").on_activate(callback)),
        ])]);
        register_menu_callbacks(window_id, &menu);

        assert!(invoke_menu_callback(window_id, "open"));
        started.wait();
        assert!(invoke_menu_callback(window_id, "open"));
        assert_eq!(calls.load(Ordering::Acquire), 1);

        release.wait();
        for _ in 0..100 {
            if !MENU_CALLBACKS_IN_FLIGHT.lock().contains(&key) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!MENU_CALLBACKS_IN_FLIGHT.lock().contains(&key));
        unregister_menu_callbacks(window_id);
    }
}
