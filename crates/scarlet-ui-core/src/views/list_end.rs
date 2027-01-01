//! What happens and what is shown at the end of a list or grid.

use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{Point, Rect, Size};
use crate::state::Listenable;
use crate::view::{View, ViewKey};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, Ordering};

/// Called when the end of a collection comes near.
pub(crate) type ReachEnd = Arc<dyn Fn() + Send + Sync>;

/// Notices when less than one more viewport is left below the visible items.
#[derive(Default)]
pub(crate) struct EndWatch {
    /// The number of items and the last one for which this was reported.
    reported: Option<(usize, Option<ViewKey>)>,
    /// Whether the callback has yet to run. Positions change while a layout is
    /// under way, so the end may turn out to be far away after all.
    pending: Arc<AtomicBool>,
}

impl EndWatch {
    pub(crate) fn check(
        &mut self,
        reach_end: Option<&ReachEnd>,
        viewport: Option<Rect>,
        height: f32,
        count: usize,
        last: impl FnOnce() -> Option<ViewKey>,
    ) {
        let (Some(reach_end), Some(viewport)) = (reach_end, viewport) else {
            return;
        };
        // There is no room for anything before the first layout.
        if viewport.size.height <= 0.0 || viewport.bottom() + viewport.size.height < height {
            self.cancel();
            return;
        }
        let items = (count, last());
        if self.reported.as_ref() == Some(&items) {
            return;
        }
        self.reported = Some(items);
        self.pending.store(true, Ordering::SeqCst);
        // The callback changes states, which has to wait until this layout is
        // complete.
        let (reach_end, pending) = (reach_end.clone(), self.pending.clone());
        crate::schedule::run_on_ui_thread(move || {
            if pending.swap(false, Ordering::SeqCst) {
                reach_end();
            }
        });
    }

    /// The end is far away, or the collection is gone.
    pub(crate) fn cancel(&mut self) {
        self.reported = None;
        self.pending.store(false, Ordering::SeqCst);
    }
}

pub(crate) type Footer = Rc<Box<dyn View>>;

/// Items and what follows the last one. There is always one of these, so that
/// adding a footer keeps the scroll position.
#[derive(Clone)]
pub(crate) struct WithFooter<V> {
    pub(crate) items: V,
    pub(crate) footer: Option<Footer>,
}

impl<V: View + Clone + 'static> View for WithFooter<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |_| WithFooterRenderObject { size: Size::ZERO },
            // The children compare themselves.
            |_, _| UpdateResult::NoChange,
            |view| {
                let footer = view.footer.as_ref().map(|footer| footer.clone_view());
                [Box::new(view.items.clone()) as Box<dyn View>]
                    .into_iter()
                    .chain(footer)
                    .collect()
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.items.listenables()
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.items.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct WithFooterRenderObject {
    size: Size,
}

impl RenderObject for WithFooterRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(constraints.min_width, 0.0);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = Size::ZERO;
        for (index, child) in children.iter_mut().enumerate() {
            let size = if index == 0 {
                child.layout(constraints)
            } else {
                let width = self.size.width;
                child.layout(LayoutConstraints::new(width, width, 0.0, f32::INFINITY))
            };
            child.set_position(Point::new(0.0, self.size.height));
            self.size.width = self.size.width.max(size.width);
            self.size.height += size.height;
        }
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {}
}

#[cfg(test)]
#[path = "list_end_tests.rs"]
mod tests;
