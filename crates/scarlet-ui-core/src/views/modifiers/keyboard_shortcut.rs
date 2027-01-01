//! Keyboard shortcuts for views.

use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{KeyCode, KeyModifiers, Registration, Shortcut};
use crate::geometry::{Point, Size};
use crate::view::View;
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::any::Any;

/// A view with a keyboard shortcut. See
/// [`ViewExt::keyboard_shortcut`](crate::ViewExt::keyboard_shortcut).
#[derive(Clone)]
pub struct KeyboardShortcut<V: View> {
    inner: V,
    shortcut: Shortcut,
    action: Option<Rc<dyn Fn()>>,
}

impl<V: View> KeyboardShortcut<V> {
    pub(crate) fn new(inner: V, shortcut: Shortcut, action: Option<Rc<dyn Fn()>>) -> Self {
        Self {
            inner,
            shortcut,
            action,
        }
    }
}

impl<V: View + Clone> View for KeyboardShortcut<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| KeyboardShortcutRenderObject {
                registration: Registration::new(view.shortcut),
                action: view.action.clone(),
                enabled: IsEnabled::current(),
                size: Size::ZERO,
            },
            |object, view| {
                if object.registration.shortcut() != view.shortcut {
                    object.registration = Registration::new(view.shortcut);
                }
                object.action = view.action.clone();
                object.enabled = IsEnabled::current();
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

pub(crate) struct KeyboardShortcutRenderObject {
    registration: Registration,
    action: Option<Rc<dyn Fn()>>,
    /// Whether no surrounding view is disabled.
    enabled: bool,
    size: Size,
}

impl KeyboardShortcutRenderObject {
    fn shortcut(&self) -> Shortcut {
        self.registration.shortcut()
    }

    /// What to do instead of using the control inside.
    pub fn action(&self) -> Option<&Rc<dyn Fn()>> {
        self.action.as_ref()
    }
}

impl RenderObject for KeyboardShortcutRenderObject {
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

    fn hit_test(&self, _point: Point) -> bool {
        // The content has the hit region.
        false
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Call `found` for each enabled view in `element` that has a shortcut for this
/// key press and is not covered by a modal. `editing` text or not.
pub(crate) fn for_each_shortcut(
    element: &dyn Element,
    keycode: KeyCode,
    modifiers: KeyModifiers,
    editing: bool,
    found: &mut dyn FnMut(&dyn Element, &KeyboardShortcutRenderObject),
) {
    if element.is_leaving() || !element.occupies_layout() {
        return;
    }
    if let Some(object) = element.render_object().and_then(|object| {
        object
            .as_any()
            .downcast_ref::<KeyboardShortcutRenderObject>()
    }) && object.enabled
        && object.shortcut().matches(keycode, modifiers)
        && !(editing && object.shortcut().edits_text())
    {
        found(element, object);
    }
    for child in &element.children()[element.modal_start()..] {
        for_each_shortcut(child.as_ref(), keycode, modifiers, editing, found);
    }
}
