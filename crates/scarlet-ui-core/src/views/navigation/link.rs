//! NavigationLink - Data structure for navigation items
//!
//! NavigationLink represents a single navigation item in a NavigationView.
//! It is NOT a View - it stores a label, optional typed icon, and a closure
//! that builds the selected content view.

use super::NavigationHeader;
use crate::geometry::SafeAreaEdges;
use crate::icon::Icon;
use crate::view::View;
use crate::views::Badge;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;

/// Navigation link data structure (NOT a View)
///
/// NavigationLink holds the information needed for a single navigation item:
/// - A display label
/// - An optional icon
/// - A closure (wrapped in Rc) that builds the content view when this link is selected
///
/// The closure is wrapped in Rc to allow NavigationLink (and thus NavigationView) to be Clone-able.
/// This is necessary to work with ScarletUI's RenderElement architecture.
///
/// # Content View
///
/// * `V` - View type inferred by [`NavigationLink::new`] from the closure's return value
///
/// # Examples
///
/// ```rust
/// use scarlet_ui_core::{Icon, NavigationLink, Text};
///
/// let link = NavigationLink::new("Home", || Text::new("Welcome to Home"))
///     .icon(Icon::Home);
/// ```
pub struct NavigationLink {
    label: String,
    icon: Option<Icon>,
    pub(crate) badge: Option<Badge>,
    /// The closure that builds the content view, wrapped in Rc for Clone-ability
    pub(crate) content_builder: Rc<dyn Fn() -> Box<dyn View>>,
    /// Optional callback invoked when the link becomes selected.
    on_select: Option<Rc<dyn Fn()>>,
    pub(crate) header: Option<NavigationHeader>,
    pub(crate) content_safe_area_edges: SafeAreaEdges,
}

impl Clone for NavigationLink {
    fn clone(&self) -> Self {
        Self {
            label: self.label.clone(),
            icon: self.icon,
            badge: self.badge.clone(),
            content_builder: Rc::clone(&self.content_builder),
            on_select: self.on_select.clone(),
            header: self.header.clone(),
            content_safe_area_edges: self.content_safe_area_edges,
        }
    }
}

impl NavigationLink {
    /// Create a new NavigationLink
    ///
    /// # Arguments
    ///
    /// * `label` - Display text for the navigation item
    /// * `content_builder` - Closure that builds the content view when selected (boxed internally)
    ///
    /// # Returns
    ///
    /// A text-only navigation link. Call [`Self::icon`] to associate an icon.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use scarlet_ui_core::{Icon, NavigationLink, Text};
    /// # struct SettingsView;
    /// # impl SettingsView { fn new() -> Text { Text::new("Settings") } }
    ///
    /// NavigationLink::new("Settings", || SettingsView::new()).icon(Icon::Settings);
    /// ```
    pub fn new<V>(label: impl Into<String>, content_builder: impl Fn() -> V + 'static) -> Self
    where
        V: View + 'static,
    {
        let builder = move || -> Box<dyn View> { Box::new(content_builder()) };
        Self {
            label: label.into(),
            icon: None,
            badge: None,
            content_builder: Rc::new(builder),
            on_select: None,
            header: None,
            content_safe_area_edges: SafeAreaEdges::ALL,
        }
    }

    /// Add an icon to this navigation link.
    ///
    /// Navigation links are text-only unless an icon is explicitly supplied
    /// and their containing NavigationView enables icon display.
    ///
    /// # Arguments
    ///
    /// * `icon` - Typed icon associated with this link.
    ///
    /// # Returns
    ///
    /// The updated navigation link.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Show a count or a dot at the end of the link, or on its icon in a bar.
    /// See [`Badge`].
    pub fn badge(mut self, badge: impl Into<Badge>) -> Self {
        self.badge = Some(badge.into()).filter(Badge::is_shown);
        self
    }

    /// Register a callback invoked when this link is selected.
    ///
    /// The callback lets a navigation target update application state without
    /// coupling that state change to page construction.
    pub fn on_select(mut self, callback: impl Fn() + 'static) -> Self {
        self.on_select = Some(Rc::new(callback));
        self
    }

    /// Replace the shared navigation header for this destination.
    /// The header switches with the selected content and keeps its own state.
    pub fn header<V: View + 'static>(mut self, builder: impl Fn() -> V + 'static) -> Self {
        self.header = Some(NavigationHeader::new(builder));
        self
    }

    /// Install a configured custom header, or `NavigationHeader::hidden()` to
    /// suppress the shared header. Unconfigured links inherit the shared slot.
    pub fn custom_header(mut self, header: NavigationHeader) -> Self {
        self.header = Some(header);
        self
    }

    /// Choose which safe-area edges `NavigationView` reserves for this
    /// destination. The default is [`SafeAreaEdges::ALL`], so fixed and mixed
    /// page content stays clear of system edges and floating navigation chrome.
    ///
    /// Use [`SafeAreaEdges::NONE`] when the destination is full-bleed artwork
    /// such as a map or an edge-to-edge image. A page whose root view is a
    /// `ScrollView`, `ListView`, `GridView`, `TreeView`, a `Refreshable`
    /// around one, or `ContentShell` — including through a transparent view
    /// wrapper such as `key`, `on_geometry_change`, `tint`, or `Either` —
    /// handles its own safe area and keeps its full-bleed viewport; those
    /// pages are not wrapped again. Application-defined components are treated
    /// as fixed content even when their body returns a scroll view; opt them
    /// out with [`SafeAreaEdges::NONE`] to keep a full-bleed viewport while
    /// their inner scroll view still receives the safe-area insets.
    ///
    /// A page that handles its own safe area ignores the edges chosen here;
    /// configure the scroll view with `ScrollView::content_safe_area` instead.
    pub fn content_safe_area(mut self, edges: SafeAreaEdges) -> Self {
        self.content_safe_area_edges = edges;
        self
    }

    pub(crate) fn content_safe_area_edges(&self) -> SafeAreaEdges {
        self.content_safe_area_edges
    }

    /// Get the label text
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Get the optional icon.
    ///
    /// # Returns
    ///
    /// The explicitly configured icon, if any.
    pub fn get_icon(&self) -> Option<Icon> {
        self.icon
    }

    /// Build the content view
    ///
    /// This invokes the stored closure to create the content view.
    pub fn build_content(&self) -> Box<dyn View> {
        // Call the Fn through Rc
        (self.content_builder)()
    }

    /// Clone the optional selection callback for navigation dispatch.
    pub(crate) fn selection_callback(&self) -> Option<Rc<dyn Fn()>> {
        self.on_select.clone()
    }
}
