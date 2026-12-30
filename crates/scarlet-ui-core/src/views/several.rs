//! Selecting several items of a list or grid.

use super::selection::{RowSelection, Rows, Selection, Selector};
use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
    AccessibilityRole,
};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEvent, Phase, TouchGesture};
use crate::geometry::{Point, Rect, Size};
use crate::state::{InvalidationKind, Listenable, State};
use crate::view::View;
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::Ordering;

/// The selection of a list or grid, whatever identifies its items.
pub(super) trait Several: Any {
    fn count(&self) -> usize;
    fn contains(&self, index: usize) -> bool;
    fn current(&self) -> Option<usize>;
    /// Whether a plain click adds an item or removes it.
    fn is_selecting(&self) -> bool;
    fn choose(&self, index: usize);
    fn go_to(&self, index: usize, extend: bool);
    fn press(&self, index: Option<usize>, modifiers: KeyModifiers);
    fn release(&self, cancelled: bool) -> bool;
    fn prepare_menu(&self, index: usize);
    fn key(&self, keycode: KeyCode, modifiers: KeyModifiers) -> bool;
    /// Whether an item is selected, and hearing when that changes.
    fn watch(&self, index: usize) -> Rc<dyn Watch>;
    /// The same with another way to tell whether clicks add and remove.
    fn selecting(&self, selecting: State<bool>) -> Rc<dyn Several>;
    /// Go on where the previous description of the same list was.
    fn adopt(&self, old: &dyn Several);
    fn as_any(&self) -> &dyn Any;
}

pub(super) trait Watch {
    fn is_selected(&self) -> bool;
    fn listenable(&self) -> &dyn Listenable;
}

impl<K: Ord + Clone + Send + 'static> Watch for RowSelection<K> {
    fn is_selected(&self) -> bool {
        self.selected.load(Ordering::Relaxed)
    }

    fn listenable(&self) -> &dyn Listenable {
        self
    }
}

struct Items<T: 'static, K> {
    items: State<Vec<T>>,
    key: Rc<dyn Fn(&T) -> K>,
}

impl<T: 'static, K: PartialEq> Rows<K> for Items<T, K> {
    fn count(&self) -> usize {
        self.items.len()
    }

    fn key(&self, row: usize) -> K {
        self.items.with(|items| (self.key)(&items[row]))
    }

    fn row_of(&self, key: &K) -> Option<usize> {
        (self.items).with(|items| items.iter().position(|item| (self.key)(item) == *key))
    }
}

struct Keyed<T: 'static, K> {
    items: Items<T, K>,
    selector: Selector<K>,
}

pub(super) fn several<T: Clone + 'static, K: Ord + Clone + Send + 'static>(
    items: State<Vec<T>>,
    selected: State<BTreeSet<K>>,
    selecting: Option<State<bool>>,
    key: Rc<dyn Fn(&T) -> K>,
) -> Rc<dyn Several> {
    Rc::new(Keyed {
        items: Items { items, key },
        selector: Selector::new(Selection::Many(selected), selecting),
    })
}

impl<T: Clone + 'static, K: Ord + Clone + Send + 'static> Several for Keyed<T, K> {
    fn count(&self) -> usize {
        self.items.count()
    }

    fn contains(&self, index: usize) -> bool {
        index < self.count() && self.selector.selection.contains(&self.items.key(index))
    }

    fn current(&self) -> Option<usize> {
        self.selector.current(&self.items)
    }

    fn is_selecting(&self) -> bool {
        self.selector.is_selecting()
    }

    fn choose(&self, index: usize) {
        let modifiers = KeyModifiers::empty();
        self.selector.choose(&self.items, index, modifiers);
    }

    fn go_to(&self, index: usize, extend: bool) {
        self.selector.go_to(&self.items, index, extend);
    }

    fn press(&self, index: Option<usize>, modifiers: KeyModifiers) {
        self.selector.press(&self.items, index, modifiers);
    }

    fn release(&self, cancelled: bool) -> bool {
        self.selector.release(&self.items, cancelled)
    }

    fn prepare_menu(&self, index: usize) {
        self.selector.prepare_menu(&self.items, index);
    }

    fn key(&self, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
        self.selector.key(&self.items, keycode, modifiers)
    }

    fn watch(&self, index: usize) -> Rc<dyn Watch> {
        let (selection, key) = (&self.selector.selection, self.items.key(index));
        Rc::new(RowSelection::new(selection, &key, InvalidationKind::Build))
    }

    fn selecting(&self, selecting: State<bool>) -> Rc<dyn Several> {
        Rc::new(Self {
            items: Items {
                items: self.items.items.clone(),
                key: self.items.key.clone(),
            },
            selector: Selector::new(self.selector.selection.clone(), Some(selecting)),
        })
    }

    fn adopt(&self, old: &dyn Several) {
        if let Some(old) = old.as_any().downcast_ref::<Self>() {
            self.selector.adopt(&old.selector);
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One item, which is built again when it is selected or no longer is.
#[derive(Clone)]
pub(super) struct SelectableItem {
    several: Rc<dyn Several>,
    index: usize,
    selected: Rc<dyn Watch>,
    build: Rc<dyn Fn(bool) -> Box<dyn View>>,
    /// Whether nothing around the item names it to assistive technology.
    describes: bool,
}

impl SelectableItem {
    pub fn new(
        several: &Rc<dyn Several>,
        index: usize,
        build: impl Fn(bool) -> Box<dyn View> + 'static,
    ) -> Self {
        Self {
            several: several.clone(),
            index,
            selected: several.watch(index),
            build: Rc::new(build),
            describes: false,
        }
    }

    pub fn describes(mut self) -> Self {
        self.describes = true;
        self
    }
}

impl View for SelectableItem {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| SelectableItemRenderObject {
                several: view.several.clone(),
                index: view.index,
                describes: view.describes,
                enabled: IsEnabled::current(),
                size: Size::ZERO,
            },
            |object, view| {
                object.several = view.several.clone();
                object.index = view.index;
                object.enabled = IsEnabled::current();
                UpdateResult::NoChange
            },
            |view| vec![(view.build)(view.selected.is_selected())],
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![self.selected.listenable()]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct SelectableItemRenderObject {
    several: Rc<dyn Several>,
    index: usize,
    describes: bool,
    enabled: bool,
    size: Size,
}

impl ElementRenderObject for SelectableItemRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let content = (children.first_mut()).map_or(Size::ZERO, |child| child.layout(constraints));
        self.size = constraints.constrain(content);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        if !self.describes {
            return None;
        }
        let mut properties = AccessibilityProperties::new(AccessibilityRole::ListItem)
            .selected(self.several.contains(self.index))
            .disabled(!self.enabled)
            .actions(AccessibilityActions::ACTIVATE);
        properties.position = Some((self.index, self.several.count()));
        Some(properties.into())
    }

    fn perform_accessibility_action(&mut self, _: u32, action: &AccessibilityAction) -> bool {
        let activate = self.enabled && *action == AccessibilityAction::Activate;
        if activate && self.index < self.several.count() {
            self.several.choose(self.index);
        }
        activate
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn render(&mut self) {}
}

/// What is at a point.
pub(super) enum At {
    Item(usize),
    /// Above the items of a section. Nothing is selected there.
    Header,
    Nothing,
}

/// Finds what is at a point of content with a size.
type ItemAt = Rc<dyn Fn(Point, Size) -> At>;

/// The content of a list or grid, whose items are selected by clicks and taps
/// that they have no use for themselves.
#[derive(Clone)]
pub(super) struct SelectionArea<V: View + Clone> {
    pub content: V,
    pub several: Rc<dyn Several>,
    /// The item that was used last.
    pub last: State<Option<usize>>,
    pub item_at: ItemAt,
    pub activate: Option<Rc<dyn Fn(usize)>>,
}

impl<V: View + Clone> View for SelectionArea<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| SelectionAreaRenderObject {
                several: view.several.clone(),
                last: view.last.clone(),
                item_at: view.item_at.clone(),
                activate: view.activate.clone(),
                enabled: IsEnabled::current(),
                modifiers: KeyModifiers::empty(),
                size: Size::ZERO,
            },
            |object, view| {
                if !Rc::ptr_eq(&object.several, &view.several) {
                    view.several.adopt(&*object.several);
                    object.several = view.several.clone();
                }
                object.last = view.last.clone();
                object.item_at = view.item_at.clone();
                object.activate = view.activate.clone();
                object.enabled = IsEnabled::current();
                UpdateResult::NoChange
            },
            |view| vec![Box::new(view.content.clone())],
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct SelectionAreaRenderObject {
    several: Rc<dyn Several>,
    last: State<Option<usize>>,
    item_at: ItemAt,
    activate: Option<Rc<dyn Fn(usize)>>,
    enabled: bool,
    modifiers: KeyModifiers,
    size: Size,
}

impl SelectionAreaRenderObject {
    fn item_at(&self, point: Point) -> Option<usize> {
        match (self.item_at)(point, self.size) {
            At::Item(index) if index < self.several.count() => Some(index),
            _ => None,
        }
    }

    fn press(&self, x: i32, y: i32, modifiers: KeyModifiers, clicks: u8) {
        let point = Point::new(x as f32, y as f32);
        if matches!((self.item_at)(point, self.size), At::Header) {
            return;
        }
        let item = self.item_at(point);
        if let (2, Some(activate), Some(index)) = (clicks, &self.activate, item)
            && !self.several.is_selecting()
        {
            activate(index);
            return;
        }
        self.several.press(item, modifiers);
        if self.last.get() != item {
            self.last.set(item);
        }
    }
}

impl ElementRenderObject for SelectionAreaRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = constraints.constrain(Size::ZERO);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        // At least as large as the visible region, to take clicks below the end.
        self.layout(constraints);
        if let Some(content) = children.first_mut() {
            let size = content.layout(LayoutConstraints {
                min_height: 0.0,
                ..constraints
            });
            content.set_position(Point::ZERO);
            self.size = Size::new(
                self.size.width.max(size.width),
                self.size.height.max(size.height),
            );
        }
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn set_pointer_modifiers(&mut self, modifiers: KeyModifiers) {
        self.modifiers = modifiers;
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if !self.enabled || !matches!(phase, Phase::Target | Phase::Bubble) {
            return false;
        }
        match event {
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                click_count,
            }) => {
                self.press(*x, *y, self.modifiers, *click_count);
                true
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                ..
            }) => self.several.release(false),
            Event::Mouse(MouseEvent::ButtonCancelled { .. }) => self.several.release(true),
            Event::TouchGesture(TouchGesture::Tap { x, y, .. }) => {
                self.press(*x, *y, KeyModifiers::empty(), 1);
                self.several.release(false);
                true
            }
            _ => false,
        }
    }

    fn context_menu_opens(&self, point: Point) {
        if let Some(index) = self.item_at(point).filter(|_| self.enabled) {
            self.several.prepare_menu(index);
        }
    }

    /// The items it changed ask for that themselves.
    fn event_needs_update(&self) -> bool {
        false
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
#[path = "several_tests.rs"]
mod tests;
