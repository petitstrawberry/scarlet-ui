//! NavigationView implementation

use crate::element::{ComponentElement, Element, RenderElement};
use crate::geometry::SafeAreaEdges;
use crate::state::Listenable;
use crate::view::View;
use crate::views::AnyView;
use crate::views::modifiers::SafeArea;
use crate::views::navigation::render::{NavigationSidebar, NavigationViewRenderObject};
use crate::views::navigation::tuple::NavigationLinkTuple;
use crate::views::navigation::view::NavigationView;
use alloc::boxed::Box;
use alloc::string::ToString;
use alloc::vec::Vec;
use core::any::Any;

// Internal View that actually creates the RenderElement
struct NavigationContent<T>
where
    T: NavigationLinkTuple + Clone,
{
    nav: NavigationView<T>,
}

impl<T> Clone for NavigationContent<T>
where
    T: NavigationLinkTuple + Clone,
{
    fn clone(&self) -> Self {
        Self {
            nav: self.nav.clone(),
        }
    }
}

impl<T> View for NavigationContent<T>
where
    T: NavigationLinkTuple + Clone + 'static,
{
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            navigation_render_object::<T>,
            update_navigation_render_object::<T>,
            navigation_child_views::<T>,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        let mut v = Vec::new();
        v.push(self.nav.selected_index_state() as &dyn Listenable);
        v
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn update_navigation_render_object<T>(
    render_object: &mut NavigationViewRenderObject,
    content: &NavigationContent<T>,
) -> crate::element::UpdateResult
where
    T: NavigationLinkTuple + Clone + 'static,
{
    let mut changed = render_object.update_configuration(
        content.nav.get_sidebar_width(),
        content.nav.get_header_height(),
        content.nav.get_presentation(),
        content.nav.get_minimum_content_size(),
    );
    changed |= render_object.set_header_layout(content.nav.get_automatic_header_height());
    changed |= render_object
        .set_floating_bar_bottom_overlap(content.nav.get_floating_bar_bottom_overlap());
    if changed {
        crate::element::UpdateResult::Updated
    } else {
        crate::element::UpdateResult::NoChange
    }
}

fn navigation_render_object<T>(content: &NavigationContent<T>) -> NavigationViewRenderObject
where
    T: NavigationLinkTuple + Clone + 'static,
{
    let mut render = NavigationViewRenderObject::new_with_presentation_and_content_size(
        content.nav.get_sidebar_width(),
        content.nav.get_header_height(),
        content.nav.get_presentation(),
        content.nav.get_minimum_content_size(),
    );
    render.set_header_layout(content.nav.get_automatic_header_height());
    render.set_floating_bar_bottom_overlap(content.nav.get_floating_bar_bottom_overlap());
    render
}

fn navigation_sidebar<T>(content: &NavigationContent<T>) -> NavigationSidebar
where
    T: NavigationLinkTuple + Clone + 'static,
{
    let mut labels = Vec::new();
    let mut icons = Vec::new();
    let mut badges = Vec::new();
    let mut selection_callbacks = Vec::new();
    for index in 0..content.nav.links().count() {
        labels.push(content.nav.links().get_label(index).to_string());
        icons.push(content.nav.links().get_icon(index));
        badges.push(content.nav.links().get_badge(index));
        selection_callbacks.push(content.nav.links().get_on_select(index));
    }

    NavigationSidebar::new(
        labels,
        icons,
        selection_callbacks,
        content.nav.selected_index_state().clone(),
        content.nav.get_shows_icons(),
        content.nav.get_icon_style(),
        content.nav.get_icon_color(),
        content.nav.get_presentation(),
    )
    .sidebar_style(content.nav.get_sidebar_style())
    .badges(badges)
}

fn navigation_child_views<T>(content: &NavigationContent<T>) -> Vec<Box<dyn View>>
where
    T: NavigationLinkTuple + Clone + 'static,
{
    let selected = content.nav.selected_index_state().get();
    let mut children: Vec<Box<dyn View>> = Vec::new();
    let page = content.nav.links().build_content(selected);
    let edges = content.nav.links().get_content_safe_area_edges(selected);
    let page: Box<dyn View> = if page.content_consumes_safe_area() || edges == SafeAreaEdges::NONE {
        page
    } else {
        Box::new(SafeArea::new(AnyView::from(page)).edges(edges))
    };
    children.push(crate::views::keyed::page(selected, page));
    if let Some(header_builder) = content.nav.header_builder() {
        children.push(header_builder());
    }
    // Chrome paints after the content it samples, and receives hits first.
    children.push(Box::new(navigation_sidebar(content)));
    children
}

fn build_navigation_content<T>(view: &NavigationView<T>) -> Box<dyn View>
where
    T: NavigationLinkTuple + Clone + 'static,
{
    Box::new(NavigationContent { nav: view.clone() })
}

// View implementation for NavigationView
impl<T> View for NavigationView<T>
where
    T: NavigationLinkTuple + Clone + 'static,
{
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            build_navigation_content::<T>,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        let mut v = Vec::new();
        v.push(self.selected_index_state() as &dyn Listenable);
        v
    }

    fn content_consumes_safe_area(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
