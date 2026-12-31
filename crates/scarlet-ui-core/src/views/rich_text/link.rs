//! The part of a rich text that reacts to a link: input, focus, the
//! description for assistive technology, and the feedback for all of it. The
//! text itself is drawn by the rich text.

use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityInfo, AccessibilityProperties,
    AccessibilityRole,
};
use crate::color::ColorPalette;
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled};
use crate::event::{Event, KeyCode, KeyEvent, MouseButton, MouseEvent, Phase, TouchPhase};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::press::PressSources;
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

pub(super) type LinkAction = Rc<dyn Fn(&str)>;

#[derive(Clone)]
pub(super) struct LinkArea {
    pub address: String,
    pub label: String,
    pub action: Option<LinkAction>,
}

impl View for LinkArea {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| LinkRenderObject {
                link: view.clone(),
                enabled: IsEnabled::current(),
                lines: Vec::new(),
                size: Size::ZERO,
                hovered: false,
                pressed: PressSources::default(),
                focused: false,
            },
            |object, view| {
                object.link = view.clone();
                let enabled = IsEnabled::current();
                if object.enabled == enabled {
                    // Nothing else shows before the text around it changes.
                    return UpdateResult::NoChange;
                }
                object.enabled = enabled;
                object.pressed = PressSources::default();
                UpdateResult::Updated
            },
            |_| Vec::new(),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct LinkRenderObject {
    link: LinkArea,
    enabled: bool,
    /// The part of each line that belongs to the link.
    lines: Vec<Rect>,
    size: Size,
    hovered: bool,
    pressed: PressSources,
    focused: bool,
}

/// How far feedback reaches around the letters.
const OUTSET: f32 = 2.0;

impl LinkRenderObject {
    pub(super) fn set_lines(&mut self, lines: Vec<Rect>) {
        self.lines = lines;
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn is_focused(&self) -> bool {
        self.focused && self.enabled
    }

    pub(crate) fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    pub(crate) fn activate(&self) {
        if !self.enabled {
            return;
        }
        match &self.link.action {
            Some(action) => action(&self.link.address),
            None => {
                crate::command::open_url(&self.link.address);
            }
        }
    }

    /// The press of a finger has become something else than a tap.
    pub(crate) fn drop_touch(&mut self, id: u64) {
        self.pressed.set_touch(id, false);
    }

    /// Whether the key belongs to the link. Enter follows it.
    pub(crate) fn handle_keyboard(&self, event: KeyEvent) -> bool {
        match event {
            KeyEvent::Pressed {
                keycode: KeyCode::Enter,
                modifiers,
            } if !modifiers.control && !modifiers.alt && !modifiers.super_key => {
                self.activate();
                true
            }
            KeyEvent::Released {
                keycode: KeyCode::Enter,
                ..
            } => true,
            KeyEvent::Char { c: '\r' | '\n' } => true,
            _ => false,
        }
    }
}

impl ElementRenderObject for LinkRenderObject {
    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(constraints.max_width, constraints.max_height);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        self.lines.iter().any(|line| line.contains(point))
    }

    fn render(&mut self) {}

    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let pressed = self.pressed.is_pressed();
        if !self.enabled || !(self.hovered || pressed || self.focused) {
            return true;
        }
        let palette = ColorPalette::current();
        for line in &self.lines {
            let rect = Rect::from_xywh(
                origin.x + line.origin.x - OUTSET,
                origin.y + line.origin.y,
                line.size.width + 2.0 * OUTSET,
                line.size.height,
            );
            if self.hovered || pressed {
                let strength = if pressed { 0.22 } else { 0.10 };
                let tint = super::link_color(&palette).with_opacity(strength);
                ctx.fill_rounded_rect(rect, 3.0, tint);
            }
            if self.focused {
                let color = super::link_color(&palette).with_opacity(0.7);
                ctx.stroke_rounded_rect(rect, 3.0, 1.5, color);
            }
        }
        true
    }

    fn paint_outsets(&self) -> EdgeInsets {
        EdgeInsets::new(OUTSET, 0.0, OUTSET, 0.0)
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if phase != Phase::Target || !self.enabled {
            return false;
        }
        let event = match event {
            Event::Mouse(event) => event,
            Event::Touch(change) => {
                let is_down = change.phase == TouchPhase::Down;
                if change.phase != TouchPhase::Move {
                    self.pressed.set_touch(change.id, is_down);
                }
                return change.phase != TouchPhase::Move;
            }
            _ => return false,
        };
        match event {
            MouseEvent::Entered { .. } => self.hovered = true,
            MouseEvent::Exited { .. } => {
                self.hovered = false;
                self.pressed.set_mouse(false);
            }
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                ..
            } => self.pressed.set_mouse(true),
            MouseEvent::ButtonCancelled {
                button: MouseButton::Left,
                ..
            } => self.pressed.set_mouse(false),
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            } => {
                let pressed = self.pressed.is_mouse_pressed();
                self.pressed.set_mouse(false);
                if pressed && self.hit_test(Point::new(*x, *y)) {
                    self.activate();
                }
            }
            _ => return false,
        }
        true
    }

    fn accessibility(&self) -> Option<AccessibilityInfo> {
        Some(
            AccessibilityProperties::new(AccessibilityRole::Link)
                .label(self.link.label.as_str())
                .disabled(!self.enabled)
                .actions(AccessibilityActions::ACTIVATE.union(AccessibilityActions::FOCUS))
                .into(),
        )
    }

    fn perform_accessibility_action(&mut self, _part: u32, action: &AccessibilityAction) -> bool {
        if !self.enabled || *action != AccessibilityAction::Activate {
            return false;
        }
        self.activate();
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
