//! What a view means to assistive technology.

use crate::accessibility::{AccessibilityAction, AccessibilityLive, AccessibilityRole};
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use core::any::Any;

/// How a view's descendants appear to assistive technology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccessibilityChildren {
    /// One node stands for itself, and several get a container when a modifier
    /// describes them together.
    #[default]
    Automatic,
    /// Merge everything into one node. A single control inside keeps its role
    /// and actions and takes the text around it as its label.
    Combine,
    /// Keep the descendants inside a container node.
    Contain,
    /// Leave the descendants out. The view needs a label of its own.
    Ignore,
}

/// Descriptions and actions that a view adds to its content.
#[derive(Clone, Default)]
pub(crate) struct AccessibilityAttributes {
    pub hidden: bool,
    pub children: AccessibilityChildren,
    pub label: Option<String>,
    pub value: Option<String>,
    pub hint: Option<String>,
    pub role: Option<AccessibilityRole>,
    pub heading_level: Option<u8>,
    pub selected: Option<bool>,
    pub live: Option<AccessibilityLive>,
    pub activate: Option<Rc<dyn Fn()>>,
    pub adjust: Option<Rc<dyn Fn(bool)>>,
}

/// A view with accessibility modifiers. It does not change layout or drawing.
#[derive(Clone)]
pub struct AccessibilityView<V: View> {
    inner: V,
    attributes: AccessibilityAttributes,
}

/// Chained modifiers share one wrapper. [`crate::ViewExt`] documents them.
#[allow(missing_docs)]
impl<V: View> AccessibilityView<V> {
    pub fn new(inner: V) -> Self {
        Self {
            inner,
            attributes: AccessibilityAttributes::default(),
        }
    }

    pub fn accessibility_label(mut self, label: impl Into<String>) -> Self {
        self.attributes.label = Some(label.into());
        self
    }

    pub fn accessibility_value(mut self, value: impl Into<String>) -> Self {
        self.attributes.value = Some(value.into());
        self
    }

    pub fn accessibility_hint(mut self, hint: impl Into<String>) -> Self {
        self.attributes.hint = Some(hint.into());
        self
    }

    pub fn accessibility_hidden(mut self, hidden: bool) -> Self {
        self.attributes.hidden = hidden;
        self
    }

    pub fn accessibility_role(mut self, role: AccessibilityRole) -> Self {
        self.attributes.role = Some(role);
        self
    }

    pub fn accessibility_heading(mut self, level: u8) -> Self {
        self.attributes.heading_level = Some(level);
        self
    }

    pub fn accessibility_selected(mut self, selected: bool) -> Self {
        self.attributes.selected = Some(selected);
        self
    }

    pub fn accessibility_live(mut self, live: AccessibilityLive) -> Self {
        self.attributes.live = Some(live);
        self
    }

    pub fn accessibility_element(mut self, children: AccessibilityChildren) -> Self {
        self.attributes.children = children;
        self
    }

    pub fn accessibility_action(mut self, action: impl Fn() + 'static) -> Self {
        self.attributes.activate = Some(Rc::new(action));
        self
    }

    pub fn accessibility_adjustable(mut self, action: impl Fn(bool) + 'static) -> Self {
        self.attributes.adjust = Some(Rc::new(action));
        self
    }
}

impl<V: View + Clone> View for AccessibilityView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| AccessibilityRenderObject {
                attributes: view.attributes.clone(),
                size: Size::ZERO,
            },
            |render, view| {
                render.attributes = view.attributes.clone();
                // Nothing here is visible.
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct AccessibilityRenderObject {
    attributes: AccessibilityAttributes,
    size: Size,
}

impl AccessibilityRenderObject {
    pub(crate) fn attributes(&self) -> &AccessibilityAttributes {
        &self.attributes
    }
}

impl RenderObject for AccessibilityRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn perform_accessibility_action(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        match (action, &self.attributes.activate, &self.attributes.adjust) {
            (AccessibilityAction::Activate, Some(activate), _) => activate(),
            (AccessibilityAction::Increment, _, Some(adjust)) => adjust(true),
            (AccessibilityAction::Decrement, _, Some(adjust)) => adjust(false),
            _ => return false,
        }
        true
    }

    fn hit_test(&self, _point: Point) -> bool {
        // The content has the hit region.
        false
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let Some(child) = children.first_mut() else {
            return self.layout(constraints);
        };
        self.size = child.layout(constraints);
        child.set_position(Point::ZERO);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
