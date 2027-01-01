//! A value that a view gives to the layout around it.

use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Size};
use crate::view::View;
use crate::views::containers::LayoutValueKey;
use alloc::boxed::Box;
use core::any::{Any, TypeId};

/// A view with a value for the [`Layout`](crate::views::Layout) that arranges
/// it. Made by [`ViewExt::layout_value`](crate::ViewExt::layout_value).
pub struct LayoutValue<V: View, K: LayoutValueKey> {
    inner: V,
    value: K::Value,
}

impl<V: View, K: LayoutValueKey> LayoutValue<V, K> {
    pub(crate) fn new(inner: V, value: K::Value) -> Self {
        Self { inner, value }
    }
}

impl<V: View + Clone, K: LayoutValueKey> Clone for LayoutValue<V, K> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            value: self.value.clone(),
        }
    }
}

impl<V: View + Clone, K: LayoutValueKey> View for LayoutValue<V, K> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| LayoutValueRenderObject {
                key: TypeId::of::<K>(),
                value: Box::new(view.value.clone()),
                size: Size::ZERO,
            },
            |render, view| {
                if render.get::<K>() == Some(&view.value) {
                    return UpdateResult::NoChange;
                }
                render.value = Box::new(view.value.clone());
                UpdateResult::Updated
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> alloc::vec::Vec<&dyn crate::state::Listenable> {
        self.inner.listenables()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.value == previous.value && self.inner.is_unchanged_from(&previous.inner)
            })
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One type for all keys, so that a layout finds it without knowing the view.
pub(crate) struct LayoutValueRenderObject {
    key: TypeId,
    value: Box<dyn Any>,
    size: Size,
}

impl LayoutValueRenderObject {
    /// The value, if it is one for this key.
    pub(crate) fn get<K: LayoutValueKey>(&self) -> Option<&K::Value> {
        (self.key == TypeId::of::<K>())
            .then(|| self.value.downcast_ref())
            .flatten()
    }
}

impl RenderObject for LayoutValueRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn hit_test(&self, _point: Point) -> bool {
        false
    }

    fn forwards_transitions(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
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
