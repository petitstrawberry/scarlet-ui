//! Moving the selection of a list or grid with the keyboard.

use super::ScrollView;
use super::selection::Notify;
use super::several::Several;
use super::style;
use crate::color::ColorPalette;
use crate::element::{
    Element, RenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::event::{KeyCode, KeyEvent, KeyModifiers};
use crate::geometry::{Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{InvalidationKind, Listenable, State};
use crate::view::{View, ViewExt};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::Cell;

/// How the items are arranged.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub count: usize,
    pub columns: usize,
    /// Whole rows that are visible at once.
    pub page: usize,
}

impl Layout {
    /// The item that a key goes to from `current`, or nothing if the key has no
    /// meaning here.
    pub fn step(self, current: Option<usize>, key: KeyCode) -> Option<usize> {
        let last = self.count.checked_sub(1)?;
        let forward = matches!(key, KeyCode::Down | KeyCode::Right | KeyCode::PageDown);
        let rows = match key {
            KeyCode::Home => return Some(0),
            KeyCode::End => return Some(last),
            KeyCode::Up | KeyCode::Down => 1,
            KeyCode::PageUp | KeyCode::PageDown => self.page.max(1),
            KeyCode::Left | KeyCode::Right if self.columns > 1 => 0,
            _ => return None,
        };
        let Some(current) = current.filter(|index| *index <= last) else {
            return Some(if forward { 0 } else { last });
        };
        if rows == 0 {
            return Some(if forward {
                (current + 1).min(last)
            } else {
                current.saturating_sub(1)
            });
        }
        let (row, column) = (current / self.columns, current % self.columns);
        let row = if forward {
            (row + rows).min(last / self.columns)
        } else {
            row.saturating_sub(rows)
        };
        // The last row may be shorter.
        Some((row * self.columns + column).min(last))
    }
}

/// The scrolling region of a list or grid that takes the keyboard focus.
#[derive(Clone)]
pub(super) struct SelectionKeys<V: View + Clone + 'static> {
    scroll: ScrollView<V>,
    selected: State<Option<usize>>,
    activate: Option<Rc<dyn Fn(usize)>>,
    layout: Rc<dyn Fn(Size) -> Layout>,
    /// Moves an item itself, up or down.
    move_item: Option<Rc<dyn Fn(usize, bool) -> bool>>,
    several: Option<Rc<dyn Several>>,
    focused: Notify<bool>,
    viewport: Rc<Cell<Size>>,
}

impl<V: View + Clone + 'static> SelectionKeys<V> {
    pub fn new(
        scroll: ScrollView<V>,
        selected: State<Option<usize>>,
        activate: Option<Rc<dyn Fn(usize)>>,
        layout: impl Fn(Size) -> Layout + 'static,
    ) -> Self {
        let focused = State::new(false);
        Self {
            scroll,
            selected,
            activate,
            layout: Rc::new(layout),
            move_item: None,
            several: None,
            focused: Notify(focused, InvalidationKind::Paint),
            viewport: Rc::default(),
        }
    }

    pub fn on_move(mut self, move_item: impl Fn(usize, bool) -> bool + 'static) -> Self {
        self.move_item = Some(Rc::new(move_item));
        self
    }

    /// Select more than one item, all of which are in `several`.
    pub fn several(mut self, several: Option<Rc<dyn Several>>) -> Self {
        self.several = several;
        self
    }

    fn handle(&self, event: KeyEvent) -> bool {
        let KeyEvent::Pressed { keycode, modifiers } = event else {
            return false;
        };
        // Keys come here as well when nothing has the focus.
        if !self.focused.0.get() {
            return false;
        }
        let alt = KeyModifiers {
            alt: true,
            ..KeyModifiers::empty()
        };
        if modifiers == alt
            && matches!(keycode, KeyCode::Up | KeyCode::Down)
            && let Some(move_item) = &self.move_item
        {
            if let Some(index) = self.selected.get() {
                move_item(index, keycode == KeyCode::Up);
            }
            return true;
        }
        if let Some(several) = &self.several
            && several.key(keycode, modifiers)
        {
            return true;
        }
        let shift = KeyModifiers {
            shift: true,
            ..KeyModifiers::empty()
        };
        let extends = modifiers == shift && self.several.is_some();
        if modifiers != KeyModifiers::empty() && !extends {
            return false;
        }
        let layout = (self.layout)(self.viewport.get());
        let current = match &self.several {
            Some(several) => several.current(),
            None => self.selected.get(),
        }
        .filter(|index| *index < layout.count);
        if keycode == KeyCode::Enter {
            let (Some(activate), Some(index)) = (&self.activate, current) else {
                return false;
            };
            activate(index);
            return true;
        }
        let Some(next) = layout.step(current, keycode) else {
            return false;
        };
        if let Some(several) = &self.several {
            several.go_to(next, extends);
        }
        if self.selected.get() != Some(next) {
            self.selected.set(Some(next));
        }
        true
    }
}

impl<V: View + Clone + 'static> View for SelectionKeys<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| SelectionKeysRenderObject {
                focused: view.focused.0.clone(),
                viewport: view.viewport.clone(),
            },
            |object, view| {
                // Go on where the previous description of the list was.
                view.focused.0.set(object.focused.get());
                view.viewport.set(object.viewport.get());
                object.focused = view.focused.0.clone();
                object.viewport = view.viewport.clone();
                UpdateResult::NoChange
            },
            |view| {
                let keys = view.clone();
                vec![Box::new(
                    view.scroll
                        .clone()
                        // Before the scroll view, which has a use for some.
                        .on_key(move |event| keys.handle(event))
                        .focusable(view.focused.0.clone()),
                )]
            },
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.focused]
    }


    fn content_consumes_safe_area(&self) -> bool {
        self.scroll.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct SelectionKeysRenderObject {
    focused: State<bool>,
    viewport: Rc<Cell<Size>>,
}

impl RenderObject for SelectionKeysRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.viewport.set(constraints.constrain(Size::ZERO));
        self.viewport.get()
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let Some(child) = children.first_mut() else {
            return self.layout(constraints);
        };
        self.viewport.set(child.layout(constraints));
        child.set_position(Point::ZERO);
        self.viewport.get()
    }

    fn size(&self) -> Size {
        self.viewport.get()
    }

    fn hit_test(&self, _point: Point) -> bool {
        // The content has the hit region.
        false
    }

    fn owns_view_state(&self) -> bool {
        true
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let focused = self.focused.get();
        if focused {
            let bounds = Rect::new(origin, self.viewport.get());
            style::control_focus(ctx, bounds, &ColorPalette::current());
        }
        focused
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
#[path = "selection_keys_tests.rs"]
mod tests;
