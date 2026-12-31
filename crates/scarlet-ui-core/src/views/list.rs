//! State-backed scrollable list primitives.
//!
//! `ListView` deliberately knows nothing about files or application models. A
//! caller supplies the item state and a row builder, so the same component can
//! power a file manager, settings list, contact list, or search results.

use crate::accessibility::AccessibilityActions;
use crate::element::{ComponentElement, Element};
use crate::state::{Binding, Listenable, State};
use crate::view::View;
use crate::views::reorder::{Known, Reorder};
use crate::views::section_headers::{FindHeaders, HeadersOfList, headers_by_key};
use crate::views::selection_keys::{Layout, SelectionKeys};
use crate::views::several::{At, SelectableItem, SelectionArea, Several};
use crate::views::{LazyVStack, ScrollView, ScrollbarVisibility};
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::Any;

type RowBuilder<T> = Rc<dyn Fn(usize, T, Option<usize>) -> Box<dyn View>>;

/// A state-backed, vertically scrollable list with caller-defined rows.
///
/// Rows are virtualized through [`LazyVStack`]. The selected index is optional
/// so callers can use the component as either a selectable list or a plain
/// collection. The row builder receives the item index, a cloned item, and the
/// current selected index.
#[derive(Clone)]
pub struct ListView<T: Clone + 'static> {
    items: State<Vec<T>>,
    selected: State<Option<usize>>,
    row_height: f32,
    row_builder: RowBuilder<T>,
    content_bottom_inset: f32,
    item_key: Option<Rc<dyn Fn(&T) -> crate::view::ViewKey>>,
    reach_end: Option<super::list_end::ReachEnd>,
    footer: Option<super::list_end::Footer>,
    keyboard_selection: bool,
    activate: Option<Rc<dyn Fn(usize)>>,
    reorderable: bool,
    on_reorder: Option<Rc<dyn Fn(usize, usize)>>,
    several: Option<Rc<dyn Several>>,
    refresh: Option<super::refresh::Refresh>,
    sections: Option<FindHeaders<T>>,
    sticky_headers: bool,
}

impl<T: Clone + 'static> ListView<T> {
    /// Create a list view.
    ///
    /// # Arguments
    ///
    /// * `items` - Reactive collection displayed by the list.
    /// * `selected` - Reactive optional selected row index.
    /// * `row_height` - Fixed logical height allocated to each row.
    /// * `row_builder` - Closure producing a row view.
    ///
    /// # Returns
    ///
    /// A virtualized list view.
    pub fn new<V>(
        items: impl Into<Binding<Vec<T>>>,
        selected: impl Into<Binding<Option<usize>>>,
        row_height: f32,
        row_builder: impl Fn(usize, T, Option<usize>) -> V + 'static,
    ) -> Self
    where
        V: View + 'static,
    {
        Self {
            items: items.into().into_state(),
            selected: selected.into().into_state(),
            row_height: row_height.max(1.0),
            row_builder: Rc::new(move |index, item, selected| {
                Box::new(row_builder(index, item, selected))
            }),
            content_bottom_inset: 0.0,
            item_key: None,
            reach_end: None,
            footer: None,
            keyboard_selection: false,
            activate: None,
            reorderable: false,
            on_reorder: None,
            several: None,
            refresh: None,
            sections: None,
            sticky_headers: false,
        }
    }

    /// Preserve a visible model item through insertions/removals above it.
    pub fn item_key(mut self, key: impl Fn(&T) -> crate::view::ViewKey + 'static) -> Self {
        self.item_key = Some(Rc::new(key));
        self
    }

    /// Call `load` when the end comes near, to add more items to the collection.
    ///
    /// Near means that less than one more viewport is left to scroll.
    /// It is called once for the items that are there, and again when others
    /// have been added and the end is still near, or when it comes near anew.
    /// An empty collection counts as well, so this also loads the first items.
    ///
    /// `load` runs on the UI thread and must not block. It can be called while
    /// it is still loading, so remember that:
    ///
    /// ```no_run
    /// # use scarlet_ui_core::{State, ListView, run_on_ui_thread};
    /// # fn fetch(from: usize) -> Vec<String> { Vec::new() }
    /// # fn example(list: ListView<String>, items: State<Vec<String>>, loading: State<bool>) {
    /// list.on_reach_end(move || {
    ///     if loading.get() {
    ///         return;
    ///     }
    ///     loading.set(true);
    ///     let (items, loading) = (items.clone(), loading.clone());
    ///     std::thread::spawn(move || {
    ///         let more = fetch(items.get().len());
    ///         run_on_ui_thread(move || {
    ///             items.update(|items| items.extend(more));
    ///             loading.set(false);
    ///         });
    ///     });
    /// });
    /// # }
    /// ```
    pub fn on_reach_end(mut self, load: impl Fn() + Send + Sync + 'static) -> Self {
        self.reach_end = Some(alloc::sync::Arc::new(load));
        self
    }

    /// Show a view below the last item, such as for loading more. It scrolls
    /// with the items and is as wide as they are. An `Option` that is `None`
    /// takes no room.
    pub fn footer(mut self, footer: impl View) -> Self {
        self.footer = Some(Rc::new(Box::new(footer)));
        self
    }

    /// Put a header above each section: above each run of items for which
    /// `section` returns the same. `header` builds it from that value.
    ///
    /// All headers are `height` high. They are not items: they cannot be
    /// selected and do not count in an index. If the list is
    /// [`reorderable`](Self::reorderable), items stay in their section.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// # let id = scarlet_ui_core::generate_state_id;
    /// let names = State::new(id(), vec!["Ada", "Alan", "Barbara", "Grace"]);
    /// let list = ListView::new(names, State::new(id(), None), 44.0, |_, name, _| Text::new(name))
    ///     .section_headers(
    ///         28.0,
    ///         |name| name.chars().next(),
    ///         |letter| Text::new(letter.map_or(String::new(), String::from)),
    ///     );
    /// ```
    pub fn section_headers<S: PartialEq + 'static, V: View>(
        mut self,
        height: f32,
        section: impl Fn(&T) -> S + 'static,
        header: impl Fn(&S) -> V + 'static,
    ) -> Self {
        self.sections = Some(headers_by_key(height, section, header));
        self
    }

    /// Keep each of the [`Self::section_headers`] in view while items of its
    /// section are, until the next one pushes it out.
    ///
    /// The items pass below the headers, so give these a background or
    /// [`glass`](crate::ViewExt::glass).
    pub fn sticky_headers(mut self, sticky: bool) -> Self {
        self.sticky_headers = sticky;
        self
    }

    /// Let people move the selection with the keyboard: with the arrow keys,
    /// Home, End, Page Up and Page Down. The list becomes one stop for Tab, takes
    /// the focus on a click as well, and shows it with a ring.
    ///
    /// The selection stays in view, and the application sees it change as after
    /// a click.
    pub fn keyboard_selection(mut self, enabled: bool) -> Self {
        self.keyboard_selection = enabled;
        self
    }

    /// Let people refresh the items by pulling the list down from its top, as with
    /// [`ScrollView::refreshable`](super::ScrollView::refreshable).
    pub fn refreshable(
        mut self,
        refreshing: impl Into<Binding<bool>>,
        action: impl Fn() + 'static,
    ) -> Self {
        self.refresh = Some(super::refresh::Refresh::new(refreshing, action));
        self
    }

    /// Let people select any number of items, whose keys the state holds. `key`
    /// tells the items apart and must be different for each.
    ///
    /// A click selects an item, one with Ctrl or Command adds it or removes it,
    /// and one with Shift selects everything from the last one on. The keys of
    /// [`Self::keyboard_selection`] work as well, with Shift to select more,
    /// Ctrl or Command and A for everything and Escape for nothing. For fingers
    /// there is [`Self::selecting`].
    ///
    /// The row builder is given the index of its item while that is
    /// selected. The items must not handle clicks themselves. The state that
    /// [`Self::new`] takes then holds the item that was used last, which is kept
    /// in view.
    pub fn multiple_selection<K: Ord + Clone + Send + 'static>(
        mut self,
        selected: impl Into<Binding<BTreeSet<K>>>,
        key: impl Fn(&T) -> K + 'static,
    ) -> Self {
        let selected = selected.into().into_state();
        let items = self.items.clone();
        let several = crate::views::several::several(items, selected, None, Rc::new(key));
        self.several = Some(several);
        self
    }

    /// While the state is true, a click or a tap adds an item to those selected
    /// with [`Self::multiple_selection`], which comes first, or removes it. A
    /// finger has no other way to select several.
    pub fn selecting(mut self, selecting: impl Into<Binding<bool>>) -> Self {
        let selecting = selecting.into().into_state();
        self.several = (self.several).map(|several| several.selecting(selecting));
        self
    }

    /// Call `activate` with the index of the selected item on Enter. This needs
    /// [`Self::keyboard_selection`] or [`Self::multiple_selection`]. With the
    /// latter, a double click does the same.
    pub fn on_activate(mut self, activate: impl Fn(usize) + 'static) -> Self {
        self.activate = Some(Rc::new(activate));
        self
    }

    /// Let people move the items: by dragging a row, and with Alt and the up and
    /// down arrow keys if there is [`Self::keyboard_selection`].
    ///
    /// The collection changes while a row is dragged, so that the others make
    /// room. A drag that is cancelled puts the item back. The selection stays
    /// with its item.
    pub fn reorderable(mut self, enabled: bool) -> Self {
        self.reorderable = enabled;
        self
    }

    /// Call `moved` with the old and the new index of an item after people moved
    /// it, for example to save the order.
    pub fn on_reorder(mut self, moved: impl Fn(usize, usize) + 'static) -> Self {
        self.on_reorder = Some(Rc::new(moved));
        self
    }

    fn reorder(&self, headers: &Option<HeadersOfList>) -> Option<Reorder<T>> {
        self.reorderable.then(|| Reorder {
            items: self.items.clone(),
            selected: self.selected.clone(),
            on_reorder: self.on_reorder.clone(),
            headers: headers.clone(),
            known: Known::new(self.items.id()),
        })
    }

    /// Add scrollable space below the final item for floating controls.
    /// Unlike outer padding, this keeps the viewport behind the overlay.
    pub fn content_bottom_inset(mut self, inset: f32) -> Self {
        self.content_bottom_inset = if inset.is_finite() {
            inset.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Return the item state used by this list.
    pub fn items(&self) -> &State<Vec<T>> {
        &self.items
    }

    /// Return the optional selected-row state.
    pub fn selected(&self) -> &State<Option<usize>> {
        &self.selected
    }

    /// Return the fixed row height.
    pub fn row_height(&self) -> f32 {
        self.row_height
    }
}

/// Type-erased cloneable view used for dynamically built list rows.
#[derive(Clone)]
pub(crate) struct AnyView {
    view: Rc<Box<dyn View>>,
}

impl AnyView {
    pub(crate) fn new(view: Box<dyn View>) -> Self {
        Self {
            view: Rc::new(view),
        }
    }
}

impl View for AnyView {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            build_any_view,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.view.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn build_any_view(view: &AnyView) -> Box<dyn View> {
    view.view.as_ref().as_ref().clone_view()
}

#[derive(Clone)]
struct ListContentView<T: Clone + 'static> {
    items: State<Vec<T>>,
    selected: State<Option<usize>>,
    row_height: f32,
    row_builder: RowBuilder<T>,
    item_key: Option<Rc<dyn Fn(&T) -> crate::view::ViewKey>>,
    reach_end: Option<super::list_end::ReachEnd>,
    reorder: Option<Reorder<T>>,
    several: Option<Rc<dyn Several>>,
    sections: Option<FindHeaders<T>>,
    /// The headers for the current items, for what is around them.
    headers: Option<HeadersOfList>,
    /// The same as long as the list is not described again.
    description: Rc<()>,
}

fn build_list_content<T: Clone + 'static>(view: &ListContentView<T>) -> Box<dyn View> {
    // Snapshot once per collection/selection change. State::get clones the
    // entire Vec, so doing it in the row builder made every newly visible row
    // copy the whole library during scrolling.
    let items = Rc::new(view.items.get());
    let selected = view.selected.clone();
    let row_builder = view.row_builder.clone();
    let row_height = view.row_height;
    let item_count = items.len();
    let reorder = view.reorder.clone();
    let several = view.several.clone();

    let headers = view.sections.as_ref().map(|find| {
        let headers = find(&items);
        match &view.reorder {
            Some(reorder) => {
                let reorder = reorder.clone();
                Rc::new(headers.wrapped(move |header| reorder.header(header)))
            }
            None => headers,
        }
    });
    if let Some(found) = &view.headers {
        found.replace(headers.clone());
    }

    let key_items = items.clone();
    let mut rows = LazyVStack::new(item_count, row_height, move |index| {
        let item = items
            .get(index)
            .cloned()
            .expect("ListView row index must be within item count");
        if let Some(several) = &several {
            let (row_builder, reorder) = (row_builder.clone(), reorder.clone());
            return AnyView::new(Box::new(SelectableItem::new(
                several,
                index,
                move |selected| {
                    let row = (row_builder)(index, item.clone(), selected.then_some(index));
                    match &reorder {
                        Some(reorder) => reorder.row(index, AnyView::new(row)),
                        None => row,
                    }
                },
            )));
        }
        let row = AnyView::new((row_builder)(index, item, selected.get()));
        match &reorder {
            Some(reorder) => AnyView::new(reorder.row(index, row)),
            None => row,
        }
    })
    .headers(headers)
    .reach_end(view.reach_end.clone());
    rows = match view.several.clone() {
        Some(several) => (rows.selected_items(move |index| several.contains(index)))
            .item_actions(AccessibilityActions::ACTIVATE),
        None => rows.selection(view.selected.clone()),
    };
    if let Some(key) = view.item_key.clone() {
        rows = rows.item_key(move |index| key(&key_items[index]));
    }
    Box::new(rows)
}

impl<T: Clone + 'static> View for ListContentView<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            build_list_content::<T>,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        if self.several.is_some() {
            // Each row hears by itself whether it is selected.
            return alloc::vec![&self.items];
        }
        alloc::vec![&self.items, &self.selected]
    }

    /// Scrolling to an item or having the focus does not concern the rows.
    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>())
            .is_some_and(|previous| Rc::ptr_eq(&self.description, &previous.description))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn build_list_child<T: Clone + 'static>(view: &ListView<T>) -> Box<dyn View> {
    let row_height = view.row_height;
    let headers = view.sections.as_ref().map(|_| HeadersOfList::default());
    let content = ListContentView {
        items: view.items.clone(),
        selected: view.selected.clone(),
        row_height,
        row_builder: view.row_builder.clone(),
        item_key: view.item_key.clone(),
        reach_end: view.reach_end.clone(),
        reorder: view.reorder(&headers),
        several: view.several.clone(),
        sections: view.sections.clone(),
        headers: headers.clone(),
        description: Rc::new(()),
    };
    let content = super::list_end::WithFooter {
        items: content,
        footer: view.footer.clone(),
    };
    match &view.several {
        None => build_list_scroll(view, content, headers),
        Some(several) => build_list_scroll(
            view,
            SelectionArea {
                content,
                several: several.clone(),
                last: view.selected.clone(),
                item_at: Rc::new({
                    let headers = headers.clone();
                    move |point, _| {
                        if point.y < 0.0 {
                            return At::Nothing;
                        }
                        let headers = headers.as_ref().and_then(|it| it.borrow().clone());
                        match headers.map(|headers| headers.item_at(point.y, row_height)) {
                            Some((_, true)) => At::Header,
                            Some((index, false)) => At::Item(index),
                            None => At::Item((point.y / row_height) as usize),
                        }
                    }
                }),
                activate: view.activate.clone(),
            },
            headers,
        ),
    }
}

fn build_list_scroll<T: Clone + 'static>(
    view: &ListView<T>,
    content: impl View + Clone,
    headers: Option<HeadersOfList>,
) -> Box<dyn View> {
    super::refresh::around(view.refresh.as_ref(), |scrolled| {
        build_list_viewport(view, content, headers, scrolled)
    })
}

fn build_list_viewport<T: Clone + 'static>(
    view: &ListView<T>,
    content: impl View + Clone,
    headers: Option<HeadersOfList>,
    scrolled: Option<super::refresh::Scrolled>,
) -> Box<dyn View> {
    let row_height = view.row_height;
    let reorder = view.reorder(&headers);
    let sticky = view.sticky_headers && headers.is_some();
    let scroll = ScrollView::new(content)
        .sticky_headers(sticky)
        .headers_of_list(headers.clone())
        .report_scrolled(scrolled)
        .movable_items(reorder.as_ref().map(|_| view.items.id()))
        .content_bottom_inset(view.content_bottom_inset)
        .scroll_to_index_state(view.selected.clone(), row_height)
        .scrollbar_visibility(ScrollbarVisibility::Automatic);
    if !view.keyboard_selection && view.several.is_none() {
        return match &reorder {
            Some(reorder) => Box::new(reorder.around(scroll)),
            None => Box::new(scroll),
        };
    }
    let items = view.items.clone();
    let keys = SelectionKeys::new(
        scroll,
        view.selected.clone(),
        view.activate.clone(),
        move |viewport| Layout {
            count: items.len(),
            columns: 1,
            page: {
                let headers = headers.as_ref().filter(|_| sticky);
                let covered = headers.and_then(|it| Some(it.borrow().as_ref()?.height()));
                ((viewport.height - covered.unwrap_or(0.0)) / row_height) as usize
            },
        },
    )
    .several(view.several.clone());
    match reorder {
        Some(reorder) => {
            let step = reorder.clone();
            let keys = keys.on_move(move |index, up| step.step(index, up));
            Box::new(reorder.around(keys))
        }
        None => Box::new(keys),
    }
}

impl<T: Clone + 'static> View for ListView<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(
            self.clone(),
            build_list_child::<T>,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        // The nested content view and ScrollView subscribe to these states.
        // Keeping the outer component unsubscribed preserves the scroll
        // render object while rows and selection are rebuilt underneath it.
        Vec::new()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::element::{Element, ElementId};
    use crate::event::{Event, MouseEvent, Phase, ScrollSource, WheelPhase};
    use crate::geometry::Size;
    use crate::pipeline::RenderingPipeline;
    use crate::state::{State, StateId};
    use crate::view::ViewExt;
    use crate::views::list_end::WithFooter;
    use crate::views::{TabItem, TabView, Text, Window};

    fn scroll_geometry<T: Clone + 'static>(
        pipeline: &RenderingPipeline,
    ) -> (Size, Size, (f32, f32)) {
        let id = find_scroll_id(pipeline.element_tree().root().unwrap()).unwrap();
        let object = pipeline
            .element_tree()
            .find_element(id)
            .unwrap()
            .render_object()
            .unwrap()
            .as_any()
            .downcast_ref::<crate::views::ScrollViewRenderObject<WithFooter<ListContentView<T>>>>()
            .unwrap();
        (
            object.viewport_size(),
            object.content_size(),
            object.offset(),
        )
    }

    #[test]
    fn shrinking_items_clamps_scroll_extent_and_offset_to_the_new_content() {
        let items = State::new(
            crate::state::generate_state_id(),
            (0usize..100).collect::<Vec<_>>(),
        );
        let list = ListView::new(
            items.clone(),
            State::new(crate::state::generate_state_id(), None),
            20.,
            |_, item, _| {
                crate::views::Rectangle::new()
                    .fill(crate::color::Color::rgb(item as u8, 20, 50))
                    .frame(f32::INFINITY, 20.)
            },
        );
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("List", list.frame(200., 100.))
                .decorated(false)
                .size(Size::new(200., 100.))
                .create_element(),
        );
        pipeline.layout_initial();
        pipeline.render_with_damage();
        assert_eq!(scroll_geometry::<usize>(&pipeline).1.height, 2000.);
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -100_000.0,
            x: 20.0,
            y: 20.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        let last_pixel = pipeline.render_with_damage().unwrap().0.get_pixel(20, 90);
        assert_eq!(scroll_geometry::<usize>(&pipeline).2.1, 1900.);
        assert_eq!(
            last_pixel,
            Some(crate::color::Color::rgb(99, 20, 50).to_bgra()),
            "Last list row must be painted, not just materialized"
        );
        items.set((0..3).collect());
        for _ in 0..4 {
            pipeline.render_with_damage();
        }
        let (viewport, content, offset) = scroll_geometry::<usize>(&pipeline);
        assert_eq!(
            content.height, viewport.height,
            "Short lists must not retain the old extent"
        );
        assert_eq!(offset.1, 0., "Short lists must not scroll into blank space");
        items.set((0..150).collect());
        for _ in 0..4 {
            pipeline.render_with_damage();
        }
        assert_eq!(scroll_geometry::<usize>(&pipeline).1.height, 3000.);
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -100_000.0,
            x: 20.0,
            y: 20.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        pipeline.render_with_damage();
        assert_eq!(scroll_geometry::<usize>(&pipeline).2.1, 2900.);
    }

    #[test]
    fn floating_overlay_clearance_reveals_final_row_and_clamps_after_shrink() {
        let items = State::new(
            crate::state::generate_state_id(),
            (0usize..100).collect::<Vec<_>>(),
        );
        let selected = State::new(crate::state::generate_state_id(), None);
        let list = ListView::new(items.clone(), selected.clone(), 20., |_, item, _| {
            crate::views::Rectangle::new()
                .fill(Color::rgb(item as u8, 20, 50))
                .frame(f32::INFINITY, 20.)
        })
        .content_bottom_inset(40.);
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Inset", list.frame(200., 100.))
                .decorated(false)
                .size(Size::new(200., 100.))
                .create_element(),
        );
        pipeline.layout_initial();
        pipeline.render_with_damage();
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -100_000.0,
            x: 20.0,
            y: 20.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        let last_pixel = pipeline.render_with_damage().unwrap().0.get_pixel(20, 50);
        for _ in 0..4 {
            pipeline.render_with_damage();
        }
        let (viewport, content, offset) = scroll_geometry::<usize>(&pipeline);
        assert_eq!(viewport.height, 100.);
        assert_eq!(content.height, 2040.);
        assert_eq!(offset.1, 1940.);
        // Row 99 ends exactly above the 40px overlay, rather than underneath it.
        assert_eq!(last_pixel, Some(Color::rgb(99, 20, 50).to_bgra()));
        selected.set(None);
        items.set((0..3).collect());
        for _ in 0..4 {
            pipeline.render_with_damage();
        }
        assert_eq!(scroll_geometry::<usize>(&pipeline).1.height, 100.);
        assert_eq!(scroll_geometry::<usize>(&pipeline).2.1, 0.);
        pipeline.teardown();
    }

    #[test]
    fn scrolling_clones_visible_rows_instead_of_the_entire_collection() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct Item {
            index: usize,
            clones: Arc<AtomicUsize>,
        }
        impl Clone for Item {
            fn clone(&self) -> Self {
                self.clones.fetch_add(1, Ordering::Relaxed);
                Self {
                    index: self.index,
                    clones: self.clones.clone(),
                }
            }
        }
        let clones = Arc::new(AtomicUsize::new(0));
        let items = State::new(
            crate::state::generate_state_id(),
            (0..1000)
                .map(|index| Item {
                    index,
                    clones: clones.clone(),
                })
                .collect::<Vec<_>>(),
        );
        let list = ListView::new(
            items,
            State::new(crate::state::generate_state_id(), None),
            20.,
            |_, item, _| Text::new(format!("Row {}", item.index)),
        );
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("List", list.frame(200., 100.))
                .decorated(false)
                .size(Size::new(200., 100.))
                .create_element(),
        );
        pipeline.layout_initial();
        for _ in 0..4 {
            pipeline.render_with_damage();
        }
        clones.store(0, Ordering::Relaxed);
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -600.0,
            x: 20.0,
            y: 20.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        for _ in 0..4 {
            pipeline.render_with_damage();
        }
        assert!(scroll_geometry::<Item>(&pipeline).2.1 > 0.);
        assert!(
            clones.load(Ordering::Relaxed) < 100,
            "Scrolling a few rows copied the entire 1000-item collection"
        );
    }

    fn find_scroll_id(element: &dyn Element) -> Option<ElementId> {
        if element.type_name_debug().contains("ScrollViewRenderObject") {
            return Some(element.id());
        }
        element
            .children()
            .iter()
            .find_map(|child| find_scroll_id(child.as_ref()))
    }

    #[test]
    fn selected_state_repaints_visible_row_inside_scroll_view() {
        let items = State::new(crate::state::generate_state_id(), vec![0usize]);
        let selected = State::new(crate::state::generate_state_id(), None);
        let off = Color::rgb(180, 40, 40);
        let on = Color::rgb(40, 180, 80);
        let list = ListView::new(items, selected.clone(), 80.0, move |_, _, selected| {
            crate::views::Rectangle::new()
                .fill(if selected == Some(0) { on } else { off })
                .frame(f32::INFINITY, 80.0)
        });

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(list.create_element());
        pipeline.layout_initial();
        let before = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(20, 20));
        assert_eq!(before, Some(off.to_bgra()));

        selected.set(Some(0));
        let after = pipeline
            .render_with_damage()
            .and_then(|(buffer, _)| buffer.get_pixel(20, 20));
        assert_eq!(after, Some(on.to_bgra()));
    }

    #[test]
    fn stack_relayout_and_selection_preserve_visible_file_position() {
        let items = State::new(crate::generate_state_id(), (0usize..40).collect::<Vec<_>>());
        let selected = State::new(crate::generate_state_id(), None);
        let window = || {
            Window::new(
                "Files",
                crate::views::VStack::new((
                    Text::new("Explorer").frame(240., 100.),
                    ListView::new(items.clone(), selected.clone(), 27., |_, item, _| {
                        Text::new(format!("File {item}")).frame(240., 27.)
                    })
                    .item_key(|item| (*item).into())
                    .frame(f32::INFINITY, f32::INFINITY),
                ))
                .frame(f32::INFINITY, f32::INFINITY),
            )
            .decorated(false)
            .size(Size::new(240., 750.))
        };
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window().create_element());
        pipeline.layout_initial();
        pipeline.render();
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -400.0,
            x: 100.0,
            y: 400.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        pipeline.render();
        let id = find_scroll_id(pipeline.element_tree().root().unwrap()).unwrap();
        let offset = |p: &RenderingPipeline| {
            p.element_tree().find_element(id).unwrap().children()[0]
                .position()
                .y
        };
        let before = offset(&pipeline);
        assert_eq!(before, -400.);
        for row in [None, Some(33), Some(34)] {
            selected.set(row);
            pipeline
                .element_tree_mut()
                .root_mut()
                .unwrap()
                .update(&window());
            pipeline.render();
            assert_eq!(offset(&pipeline), before, "relayout moved a visible file");
        }
        pipeline.teardown();
    }

    #[test]
    fn horizontal_stack_relayout_preserves_scroll_and_real_resize_clamps() {
        use crate::views::{HStack, Rectangle};
        let window = || {
            Window::new(
                "Horizontal",
                HStack::new((
                    Rectangle::new().frame(100., 100.),
                    ScrollView::new(Rectangle::new().frame(1080., 100.))
                        .horizontal()
                        .content_size(1080., 100.)
                        .frame(f32::INFINITY, 100.),
                )),
            )
            .decorated(false)
            .size(Size::new(750., 100.))
        };
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window().create_element());
        pipeline.layout_initial();
        pipeline.render();
        let id = find_scroll_id(pipeline.element_tree().root().unwrap()).unwrap();
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            delta_x: -400.0,
            delta_y: 0.0,
            x: 400.0,
            y: 50.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        pipeline.render();
        let offset = |p: &RenderingPipeline| {
            p.element_tree().find_element(id).unwrap().children()[0]
                .position()
                .x
        };
        assert_eq!(offset(&pipeline), -400.);
        pipeline
            .element_tree_mut()
            .root_mut()
            .unwrap()
            .update(&window());
        pipeline.render();
        assert_eq!(offset(&pipeline), -400.);
        pipeline.resize(Size::new(850., 100.));
        pipeline.render();
        assert_eq!(
            offset(&pipeline),
            -330.,
            "real viewport expansion must still clamp"
        );
        pipeline.teardown();
    }

    #[test]
    fn state_rebuild_preserves_nested_scroll_element_and_offset() {
        let items = State::new(StateId::new(31_001), (0usize..100).collect::<Vec<_>>());
        let selected = State::new(StateId::new(31_002), None);
        let selected_tab = State::new(StateId::new(31_003), 0usize);
        let tab_items = items.clone();
        let tab_selected = selected.clone();
        let tabs = TabView::with_selected_index(
            alloc::vec![TabItem::new("Processes", move || {
                ListView::new(
                    tab_items.clone(),
                    tab_selected.clone(),
                    24.0,
                    |_, item, _| Text::new(format!("Process {item}")),
                )
            })],
            selected_tab,
        );
        let window = Window::new("Task Manager", tabs).size(Size::new(320.0, 220.0));

        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();

        let scroll_id = find_scroll_id(
            pipeline
                .element_tree()
                .root()
                .expect("window should have an element root"),
        )
        .expect("list should contain a ScrollView element");
        let wheel = Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.0,
            delta_y: -400.0,
            x: 10.0,
            y: 10.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        });
        assert!(
            pipeline
                .element_tree_mut()
                .find_element_mut(scroll_id)
                .expect("scroll element should exist")
                .handle_event(&wheel, Phase::Target)
        );
        let offset_before = -pipeline
            .element_tree()
            .find_element(scroll_id)
            .expect("scroll element should exist")
            .children()[0]
            .position()
            .y;
        assert!(offset_before > 0.0);

        items.set((100usize..200).collect());
        let _ = pipeline.render();

        let root = pipeline
            .element_tree()
            .root()
            .expect("window should remain mounted");
        assert_eq!(find_scroll_id(root), Some(scroll_id));
        let offset_after = -pipeline
            .element_tree()
            .find_element(scroll_id)
            .expect("same scroll element should remain mounted")
            .children()[0]
            .position()
            .y;
        assert!((offset_after - offset_before).abs() < 0.01);
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::*;
    use crate::{
        event::{Event, MouseEvent, ScrollSource, WheelPhase},
        geometry::Size,
        pipeline::RenderingPipeline,
        prelude::*,
    };
    #[test]
    fn stable_keys_preserve_visible_item_through_prepend_and_removal() {
        let items = State::new(
            crate::generate_state_id(),
            (0..100usize).collect::<Vec<_>>(),
        );
        let list = ListView::new(
            items.clone(),
            State::new(crate::generate_state_id(), None),
            20.,
            |_, id, _| {
                Rectangle::new()
                    .fill(Color::rgb(id as u8, 20, 50))
                    .frame(200., 20.)
            },
        )
        .item_key(|id| (*id).into());
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Anchor", list.frame(200., 100.))
                .decorated(false)
                .size(Size::new(200., 100.))
                .create_element(),
        );
        pipeline.resize(Size::new(200., 100.));
        pipeline.layout_initial();
        pipeline.render_with_damage();
        pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            x: 20.0,
            y: 20.0,
            delta_x: 0.0,
            delta_y: -400.0,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        }));
        let before = pipeline.render_with_damage().unwrap().0.get_pixel(20, 1);
        items.set((200..210).chain(0..100).collect());
        let after = pipeline.render_with_damage().unwrap().0.get_pixel(20, 1);
        assert_eq!(
            before, after,
            "Insertion above the viewport should preserve its visible item"
        );
        items.set((0..100).collect());
        assert_eq!(
            before,
            pipeline.render_with_damage().unwrap().0.get_pixel(20, 1)
        );
    }
}
