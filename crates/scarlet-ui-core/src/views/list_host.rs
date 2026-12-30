//! Lists and trees in a window, and what people do with them.

use crate::accessibility::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityNode, AccessibilityRole,
};
use crate::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, TouchChange, TouchFrame,
    TouchPhase,
};
use crate::geometry::Size;
use crate::pipeline::RenderingPipeline;
use crate::state::{State, generate_state_id};
use crate::view::View;
use crate::views::Window;
use alloc::vec;
use alloc::vec::Vec;

pub fn state<T>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

pub const PLAIN: KeyModifiers = KeyModifiers {
    shift: false,
    control: false,
    alt: false,
    super_key: false,
};
pub const SHIFT: KeyModifiers = KeyModifiers {
    shift: true,
    ..PLAIN
};
pub const CONTROL: KeyModifiers = KeyModifiers {
    control: true,
    ..PLAIN
};

/// A window of 300 by 300 points.
pub struct Host {
    pub pipeline: RenderingPipeline,
    time: u64,
}

impl Host {
    pub fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("List", content)
                .decorated(false)
                .size(Size::new(300.0, 300.0))
                .create_element(),
        );
        pipeline.layout_initial();
        let mut host = Self { pipeline, time: 1 };
        host.frame();
        host
    }

    pub fn frame(&mut self) {
        for _ in 0..3 {
            self.pipeline.render_for_present().unwrap();
        }
    }

    pub fn mouse(&mut self, button: MouseButton, down: bool, at: (i32, i32), clicks: u8) {
        let (x, y) = at;
        let event = if down {
            MouseEvent::ButtonPressed {
                button,
                x: x as f32,
                y: y as f32,
                click_count: clicks,
            }
        } else {
            MouseEvent::ButtonReleased {
                button,
                x: x as f32,
                y: y as f32,
                click_count: clicks,
            }
        };
        self.pipeline.handle_event(&Event::Mouse(event));
        self.frame();
    }

    pub fn click(&mut self, at: (i32, i32), modifiers: KeyModifiers) {
        self.pipeline
            .handle_event(&Event::ModifiersChanged(modifiers));
        self.mouse(MouseButton::Left, true, at, 1);
        self.mouse(MouseButton::Left, false, at, 1);
        self.pipeline.handle_event(&Event::ModifiersChanged(PLAIN));
    }

    pub fn tap(&mut self, at: (i32, i32)) {
        self.touch(TouchPhase::Down, at);
        self.touch(TouchPhase::Up, at);
    }

    /// Put a finger down, move or lift it, 20 ms after the last time.
    pub fn touch(&mut self, phase: TouchPhase, (x, y): (i32, i32)) {
        self.time += 20_000_000;
        let change = TouchChange {
            seat_id: 0,
            serial: 0,
            time_ns: self.time,
            id: 1,
            phase,
            x: x as f32,
            y: y as f32,
            pressure: None,
            touch_major: None,
        };
        self.pipeline.handle_event(&Event::TouchFrame(TouchFrame {
            seat_id: 0,
            serial: 0,
            time_ns: self.time,
            changes: vec![change],
        }));
        self.frame();
    }

    pub fn key(&mut self, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
        let handled = (self.pipeline)
            .handle_event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.frame();
        handled
    }

    pub fn nodes(&self, role: AccessibilityRole) -> Vec<AccessibilityNode> {
        let mut nodes = self.pipeline.accessibility_tree().nodes;
        nodes.retain(|node| node.properties.role == role);
        nodes
    }

    pub fn items(&self) -> Vec<AccessibilityNode> {
        self.nodes(AccessibilityRole::ListItem)
    }

    pub fn act(&mut self, node: &AccessibilityNode, action: AccessibilityAction) -> bool {
        let target = node.id;
        let request = AccessibilityActionRequest { target, action };
        let handled = self.pipeline.perform_accessibility_action(&request);
        self.frame();
        handled
    }

    pub fn marked(&self) -> Vec<usize> {
        self.items()
            .iter()
            .filter(|item| item.properties.selected == Some(true))
            .map(|item| item.properties.position.unwrap().0)
            .collect()
    }
}
