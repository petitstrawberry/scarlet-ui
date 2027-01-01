//! NavigationLinkTuple trait and implementations
//!
//! This module defines the trait for tuples of NavigationLinks and provides
//! implementations for fixed-size arrays and existing tuple callers.

use super::NavigationHeader;
use crate::geometry::SafeAreaEdges;
use crate::view::View;
use crate::views::Badge;
use crate::views::navigation::link::NavigationLink;
use alloc::boxed::Box;
use alloc::rc::Rc;

/// Trait for tuples of NavigationLinks
///
/// This trait allows NavigationView to accept tuples of NavigationLinks
/// with different types, providing static typing while maintaining flexibility.
///
/// # Examples
///
/// ```rust
/// use scarlet_ui_core::{NavigationLink, NavigationView, Text};
///
/// // Tuples of different sizes all implement NavigationLinkTuple
/// let link1 = NavigationLink::new("Home", || Text::new("Home"));
/// let link2 = NavigationLink::new("Settings", || Text::new("Settings"));
///
/// // Works with 2 links
/// let nav2 = NavigationView::new((link1.clone(), link2.clone()));
///
/// // Works with 3 links
/// let link3 = NavigationLink::new("Info", || Text::new("Info"));
/// let nav3 = NavigationView::new((link1, link2, link3));
/// ```
pub trait NavigationLinkTuple {
    /// Get the number of links in this tuple.
    ///
    /// # Returns
    ///
    /// Number of navigation links.
    fn count(&self) -> usize;

    /// Get the label for the link at the given index
    ///
    /// # Arguments
    ///
    /// * `index` - Link index.
    ///
    /// # Returns
    ///
    /// Borrowed display label.
    ///
    /// # Panics
    ///
    /// Panics if index is out of bounds (>= count())
    fn get_label(&self, index: usize) -> &str;

    /// Get the icon for the link at the given index
    ///
    /// # Arguments
    ///
    /// * `index` - Link index.
    ///
    /// # Returns
    ///
    /// The explicitly configured icon, if any.
    ///
    /// # Panics
    ///
    /// Panics if index is out of bounds (>= count())
    fn get_icon(&self, index: usize) -> Option<Icon>;

    /// Build the content view for the link at the given index
    ///
    /// # Arguments
    ///
    /// * `index` - Link index.
    ///
    /// # Returns
    ///
    /// Newly built content view.
    ///
    /// # Panics
    ///
    /// Panics if index is out of bounds (>= count())
    fn build_content(&self, index: usize) -> Box<dyn View>;

    /// Get the optional callback invoked when a link becomes selected.
    ///
    /// # Arguments
    ///
    /// * `index` - Link index.
    ///
    /// # Returns
    ///
    /// Shared selection callback, if configured.
    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>>;

    /// Destination override for the shared header. `None` inherits it.
    fn get_header(&self, _index: usize) -> Option<NavigationHeader> {
        None
    }

    /// The badge of a link, if there is one to show.
    fn get_badge(&self, _index: usize) -> Option<Badge> {
        None
    }

    /// Safe-area edges reserved by NavigationView for this destination.
    fn get_content_safe_area_edges(&self, _index: usize) -> SafeAreaEdges {
        SafeAreaEdges::ALL
    }
}

// Import Icon type for use in trait methods
use crate::icon::Icon;

impl<const N: usize> NavigationLinkTuple for [NavigationLink; N] {
    fn count(&self) -> usize {
        N
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        self[index].content_safe_area_edges()
    }

    fn get_label(&self, index: usize) -> &str {
        self[index].label()
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        self[index].get_icon()
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        self[index].build_content()
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        self[index].selection_callback()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        self[index].header.clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        self[index].badge.clone()
    }
}

// Implement NavigationLinkTuple for unit type (empty tuple)
impl NavigationLinkTuple for () {
    fn count(&self) -> usize {
        0
    }

    fn get_label(&self, _index: usize) -> &str {
        panic!("Cannot access label in empty NavigationLink tuple")
    }

    fn get_icon(&self, _index: usize) -> Option<Icon> {
        panic!("Cannot access icon in empty NavigationLink tuple")
    }

    fn build_content(&self, _index: usize) -> Box<dyn View> {
        panic!("Cannot access content in empty NavigationLink tuple")
    }

    fn get_on_select(&self, _index: usize) -> Option<Rc<dyn Fn()>> {
        panic!("Cannot access selection callback in empty NavigationLink tuple")
    }
}

// Implement NavigationLinkTuple for 1-tuple
impl NavigationLinkTuple for (NavigationLink,) {
    fn count(&self) -> usize {
        1
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [&self.0][index].content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [&self.0][index].header.clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [&self.0][index].badge.clone()
    }

    fn get_label(&self, index: usize) -> &str {
        match index {
            0 => self.0.label(),
            _ => panic!("NavigationLink index {} out of bounds (count: 1)", index),
        }
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        match index {
            0 => self.0.get_icon(),
            _ => panic!("NavigationLink index {} out of bounds (count: 1)", index),
        }
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        match index {
            0 => self.0.build_content(),
            _ => panic!("NavigationLink index {} out of bounds (count: 1)", index),
        }
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        match index {
            0 => self.0.selection_callback(),
            _ => panic!("NavigationLink index {} out of bounds (count: 1)", index),
        }
    }
}

// Implement NavigationLinkTuple for 2-tuple
impl NavigationLinkTuple for (NavigationLink, NavigationLink) {
    fn count(&self) -> usize {
        2
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [&self.0, &self.1][index].content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [&self.0, &self.1][index].header.clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [&self.0, &self.1][index].badge.clone()
    }

    fn get_label(&self, index: usize) -> &str {
        match index {
            0 => self.0.label(),
            1 => self.1.label(),
            _ => panic!("NavigationLink index {} out of bounds (count: 2)", index),
        }
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        match index {
            0 => self.0.get_icon(),
            1 => self.1.get_icon(),
            _ => panic!("NavigationLink index {} out of bounds (count: 2)", index),
        }
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        match index {
            0 => self.0.build_content(),
            1 => self.1.build_content(),
            _ => panic!("NavigationLink index {} out of bounds (count: 2)", index),
        }
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        match index {
            0 => self.0.selection_callback(),
            1 => self.1.selection_callback(),
            _ => panic!("NavigationLink index {} out of bounds (count: 2)", index),
        }
    }
}

// Implement NavigationLinkTuple for 3-tuple
impl NavigationLinkTuple for (NavigationLink, NavigationLink, NavigationLink) {
    fn count(&self) -> usize {
        3
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [&self.0, &self.1, &self.2][index].content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [&self.0, &self.1, &self.2][index].header.clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [&self.0, &self.1, &self.2][index].badge.clone()
    }

    fn get_label(&self, index: usize) -> &str {
        match index {
            0 => self.0.label(),
            1 => self.1.label(),
            2 => self.2.label(),
            _ => panic!("NavigationLink index {} out of bounds (count: 3)", index),
        }
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        match index {
            0 => self.0.get_icon(),
            1 => self.1.get_icon(),
            2 => self.2.get_icon(),
            _ => panic!("NavigationLink index {} out of bounds (count: 3)", index),
        }
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        match index {
            0 => self.0.build_content(),
            1 => self.1.build_content(),
            2 => self.2.build_content(),
            _ => panic!("NavigationLink index {} out of bounds (count: 3)", index),
        }
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        match index {
            0 => self.0.selection_callback(),
            1 => self.1.selection_callback(),
            2 => self.2.selection_callback(),
            _ => panic!("NavigationLink index {} out of bounds (count: 3)", index),
        }
    }
}

// Implement NavigationLinkTuple for 4-tuple
impl NavigationLinkTuple
    for (
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
    )
{
    fn count(&self) -> usize {
        4
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [&self.0, &self.1, &self.2, &self.3][index].content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [&self.0, &self.1, &self.2, &self.3][index].header.clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [&self.0, &self.1, &self.2, &self.3][index].badge.clone()
    }

    fn get_label(&self, index: usize) -> &str {
        match index {
            0 => self.0.label(),
            1 => self.1.label(),
            2 => self.2.label(),
            3 => self.3.label(),
            _ => panic!("NavigationLink index {} out of bounds (count: 4)", index),
        }
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        match index {
            0 => self.0.get_icon(),
            1 => self.1.get_icon(),
            2 => self.2.get_icon(),
            3 => self.3.get_icon(),
            _ => panic!("NavigationLink index {} out of bounds (count: 4)", index),
        }
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        match index {
            0 => self.0.build_content(),
            1 => self.1.build_content(),
            2 => self.2.build_content(),
            3 => self.3.build_content(),
            _ => panic!("NavigationLink index {} out of bounds (count: 4)", index),
        }
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        match index {
            0 => self.0.selection_callback(),
            1 => self.1.selection_callback(),
            2 => self.2.selection_callback(),
            3 => self.3.selection_callback(),
            _ => panic!("NavigationLink index {} out of bounds (count: 4)", index),
        }
    }
}

// Implement NavigationLinkTuple for 6-tuples.
impl NavigationLinkTuple
    for (
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
    )
{
    fn count(&self) -> usize {
        6
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [&self.0, &self.1, &self.2, &self.3, &self.4, &self.5][index].content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [&self.0, &self.1, &self.2, &self.3, &self.4, &self.5][index]
            .header
            .clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [&self.0, &self.1, &self.2, &self.3, &self.4, &self.5][index]
            .badge
            .clone()
    }

    fn get_label(&self, index: usize) -> &str {
        match index {
            0 => self.0.label(),
            1 => self.1.label(),
            2 => self.2.label(),
            3 => self.3.label(),
            4 => self.4.label(),
            5 => self.5.label(),
            _ => panic!("NavigationLink index {} out of bounds (count: 6)", index),
        }
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        match index {
            0 => self.0.get_icon(),
            1 => self.1.get_icon(),
            2 => self.2.get_icon(),
            3 => self.3.get_icon(),
            4 => self.4.get_icon(),
            5 => self.5.get_icon(),
            _ => panic!("NavigationLink index {} out of bounds (count: 6)", index),
        }
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        match index {
            0 => self.0.build_content(),
            1 => self.1.build_content(),
            2 => self.2.build_content(),
            3 => self.3.build_content(),
            4 => self.4.build_content(),
            5 => self.5.build_content(),
            _ => panic!("NavigationLink index {} out of bounds (count: 6)", index),
        }
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        match index {
            0 => self.0.selection_callback(),
            1 => self.1.selection_callback(),
            2 => self.2.selection_callback(),
            3 => self.3.selection_callback(),
            4 => self.4.selection_callback(),
            5 => self.5.selection_callback(),
            _ => panic!("NavigationLink index {} out of bounds (count: 6)", index),
        }
    }
}

// Implement NavigationLinkTuple for 5-tuple
impl NavigationLinkTuple
    for (
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
    )
{
    fn count(&self) -> usize {
        5
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [&self.0, &self.1, &self.2, &self.3, &self.4][index].content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [&self.0, &self.1, &self.2, &self.3, &self.4][index]
            .header
            .clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [&self.0, &self.1, &self.2, &self.3, &self.4][index]
            .badge
            .clone()
    }

    fn get_label(&self, index: usize) -> &str {
        match index {
            0 => self.0.label(),
            1 => self.1.label(),
            2 => self.2.label(),
            3 => self.3.label(),
            4 => self.4.label(),
            _ => panic!("NavigationLink index {} out of bounds (count: 5)", index),
        }
    }

    fn get_icon(&self, index: usize) -> Option<Icon> {
        match index {
            0 => self.0.get_icon(),
            1 => self.1.get_icon(),
            2 => self.2.get_icon(),
            3 => self.3.get_icon(),
            4 => self.4.get_icon(),
            _ => panic!("NavigationLink index {} out of bounds (count: 5)", index),
        }
    }

    fn build_content(&self, index: usize) -> Box<dyn View> {
        match index {
            0 => self.0.build_content(),
            1 => self.1.build_content(),
            2 => self.2.build_content(),
            3 => self.3.build_content(),
            4 => self.4.build_content(),
            _ => panic!("NavigationLink index {} out of bounds (count: 5)", index),
        }
    }

    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        match index {
            0 => self.0.selection_callback(),
            1 => self.1.selection_callback(),
            2 => self.2.selection_callback(),
            3 => self.3.selection_callback(),
            4 => self.4.selection_callback(),
            _ => panic!("NavigationLink index {} out of bounds (count: 5)", index),
        }
    }
}

// Settings includes a seventh section for running-system information.
impl NavigationLinkTuple
    for (
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
        NavigationLink,
    )
{
    fn count(&self) -> usize {
        7
    }

    fn get_content_safe_area_edges(&self, index: usize) -> SafeAreaEdges {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .content_safe_area_edges()
    }

    fn get_header(&self, index: usize) -> Option<NavigationHeader> {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .header
            .clone()
    }

    fn get_badge(&self, index: usize) -> Option<Badge> {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .badge
            .clone()
    }
    fn get_label(&self, index: usize) -> &str {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .label()
    }
    fn get_icon(&self, index: usize) -> Option<Icon> {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .get_icon()
    }
    fn build_content(&self, index: usize) -> Box<dyn View> {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .build_content()
    }
    fn get_on_select(&self, index: usize) -> Option<Rc<dyn Fn()>> {
        [
            &self.0, &self.1, &self.2, &self.3, &self.4, &self.5, &self.6,
        ][index]
            .selection_callback()
    }
}
