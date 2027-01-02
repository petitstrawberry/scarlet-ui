//! A layout-transparent context menu provider.
use crate::element::{Element, LayoutConstraints, RenderElement, RenderObject, UpdateResult};
use crate::event::{GestureSpec, LongPressGesture};
use crate::geometry::Size;
use crate::view::View;
use crate::views::Menu;
use alloc::boxed::Box;
use core::any::Any;

/// Wrap a view in a right-click menu. Prefer [`crate::ViewExt::context_menu`].
#[derive(Clone)]
pub struct ContextMenu<V: View> {
    inner: V,
    menu: Menu,
}
impl<V: View> ContextMenu<V> {
    pub fn new(inner: V, menu: Menu) -> Self {
        Self { inner, menu }
    }
}
impl<V: View + Clone> View for ContextMenu<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| ContextMenuRenderObject {
                menu: view.menu.clone(),
                spec: GestureSpec::LongPress(LongPressGesture::new()),
                size: Size::ZERO,
            },
            |object, view| {
                // Read when it opens. Until then nothing looks different.
                object.menu = view.menu.clone();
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
pub(crate) struct ContextMenuRenderObject {
    menu: Menu,
    spec: GestureSpec,
    size: Size,
}
impl RenderObject for ContextMenuRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn context_menu(&self) -> Option<Menu> {
        Some(self.menu.clone())
    }

    /// A long touch press asks for the menu, as a right-click does.
    fn gestures(&self) -> &[GestureSpec] {
        if self.menu.items().is_empty() {
            &[]
        } else {
            core::slice::from_ref(&self.spec)
        }
    }
    fn layout(&mut self, _: LayoutConstraints) -> Size {
        self.size
    }
    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = children
            .first_mut()
            .map_or(Size::ZERO, |child| child.layout(constraints));
        self.size
    }
    fn size(&self) -> Size {
        self.size
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
