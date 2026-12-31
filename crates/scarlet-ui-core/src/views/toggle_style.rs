//! Toggles that the application draws. See [`super::button_style`].

use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityProperties, AccessibilityRole,
};
use crate::element::{
    ChildViews, ComponentElement, Element, ElementRenderObject, LayoutConstraints, RenderElement,
    UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled, Values};
use crate::geometry::{EdgeInsets, Point, Size};
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::button_style::{DrawnBy, StyleRef, inside};
use crate::views::controls::host::{Behaviour, HostRenderObject, HostState};
use crate::views::toggle::{Toggle, ToggleRenderObject};
use alloc::boxed::Box;
use alloc::rc::Rc;
use core::any::{Any, TypeId};
use core::time::Duration;

/// How the toggles in a part of a window look. What they do stays the same.
///
/// [`ViewExt::toggle_style`](crate::ViewExt::toggle_style) sets it, for one
/// toggle or for all in a view.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
/// use std::time::Duration;
///
/// #[derive(Clone, PartialEq)]
/// struct Block;
///
/// impl ToggleStyle for Block {
///     fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View> {
///         let track = if toggle.is_on { SystemColor::Success } else { SystemColor::Border };
///         let ring = if toggle.focus_ring { 2.0 } else { 0.0 };
///         let thumb = Rectangle::new().fill(Color::WHITE).corner_radius(4.0).frame(18.0, 18.0);
///         Box::new(
///             thumb
///                 .offset(if toggle.is_on { 18.0 } else { 0.0 }, 0.0)
///                 .padding_insets(EdgeInsets::new(3.0, 3.0, 21.0, 3.0))
///                 .background(track)
///                 .clip_radius(6.0)
///                 .border_rounded(SystemColor::Primary, ring, 6.0)
///                 .opacity(if toggle.enabled { 1.0 } else { 0.4 })
///                 .animation(Animation::ease_out(Duration::from_millis(160)), toggle.is_on),
///         )
///     }
/// }
///
/// let lamp = State::new(StateId::new(1), true);
/// let view = Toggle::new(lamp).toggle_style(Block);
/// # view.create_element();
/// ```
pub trait ToggleStyle: 'static {
    /// The view of one toggle. What
    /// [`ButtonStyle::body`](crate::ButtonStyle::body) says holds here too.
    fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View>;
}

/// What a [`ToggleStyle`] knows about the toggle that it draws.
#[derive(Clone)]
#[non_exhaustive]
pub struct ToggleStyleConfig {
    /// Whether it is on.
    pub is_on: bool,
    /// Held down by the pointer or a finger. A key switches it at once.
    pub pressed: bool,
    /// The pointer is over it.
    pub hovered: bool,
    /// The keys go to it.
    pub focused: bool,
    /// The focus came from the keyboard and has to be seen. The style draws it.
    pub focus_ring: bool,
    /// Whether it can be used. The style has to show it if not.
    pub enabled: bool,
}

impl ToggleStyleConfig {
    fn new(is_on: bool, state: &HostState) -> Self {
        Self {
            is_on,
            pressed: state.pressed,
            hovered: state.hovered,
            focused: state.focused,
            focus_ring: state.focus_ring,
            enabled: state.enabled,
        }
    }

    /// The standard look of a toggle in this state, to add something to it.
    pub fn automatic(&self) -> StandardToggle {
        StandardToggle {
            is_on: self.is_on,
            state: HostState {
                hovered: self.hovered,
                pressed: self.pressed,
                focused: self.focused,
                focus_ring: self.focus_ring,
                enabled: self.enabled,
            },
        }
    }
}

/// The standard look of a toggle. Set it to have that inside of a view with
/// another style.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutomaticToggleStyle;

impl ToggleStyle for AutomaticToggleStyle {
    fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View> {
        Box::new(toggle.automatic())
    }
}

/// The style of the toggles here, if it is not the standard one.
pub(super) struct ToggleStyleKey;

impl EnvironmentKey for ToggleStyleKey {
    type Value = Option<StyleRef<dyn ToggleStyle>>;

    fn default_value() -> Self::Value {
        None
    }
}

/// What [`ViewExt::toggle_style`](crate::ViewExt::toggle_style) does to the
/// environment.
pub(crate) fn provide<S: ToggleStyle + PartialEq>(style: S) -> impl Fn(Values) -> Values {
    let is_standard = TypeId::of::<S>() == TypeId::of::<AutomaticToggleStyle>();
    let style = (!is_standard).then(|| {
        let style = Rc::new(style);
        StyleRef::<dyn ToggleStyle>::new(style.clone(), style)
    });
    move |outer| outer.with_comparable::<ToggleStyleKey>(style.clone())
}

/// The component keeps the view a [`Toggle`], so that updates find it, and
/// listens to its state.
pub(super) fn create_element(toggle: &Toggle) -> Box<dyn Element> {
    Box::new(ComponentElement::providing_environment(
        toggle.clone(),
        |toggle| Box::new(StyledToggle(toggle.clone())),
        |_, outer| {
            let scope = outer.enter();
            let style = ToggleStyleKey::current();
            drop(scope);
            inside::<_, ToggleStyleKey>(outer, style)
        },
    ))
}

#[derive(Clone)]
struct StyledToggle(Toggle);

impl StyledToggle {
    fn is_enabled(&self) -> bool {
        self.0.is_enabled() && IsEnabled::current()
    }
}

impl View for StyledToggle {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| HostRenderObject::new(ToggleBehaviour(view.0.clone()), view.is_enabled()),
            Some(|object: &mut HostRenderObject<ToggleBehaviour>, view| {
                object.behaviour.0 = view.0.clone();
                if object.set_enabled(view.is_enabled()) {
                    UpdateResult::Updated
                } else {
                    UpdateResult::NoChange
                }
            }),
            ChildViews::Interactive(|view, object| {
                let toggle = ToggleStyleConfig::new(view.0.get_is_on().get(), object.state());
                match DrawnBy::<dyn ToggleStyle>::current() {
                    Some(style) => style.style.body(toggle),
                    // The style is gone. The toggle stays, as it may be held.
                    None => AutomaticToggleStyle.body(toggle),
                }
            }),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) struct ToggleBehaviour(Toggle);

impl Behaviour for ToggleBehaviour {
    fn activates(&self) -> bool {
        true
    }

    fn activates_on_key_down(&self) -> bool {
        true
    }

    fn activate(&mut self) -> bool {
        self.0.switch();
        true
    }

    fn accessibility(&self) -> AccessibilityProperties {
        let mut properties = AccessibilityProperties::new(AccessibilityRole::Switch)
            .actions(AccessibilityActions::ACTIVATE);
        properties.toggled = Some(self.0.get_is_on().get());
        properties
    }

    fn act(&mut self, action: &AccessibilityAction) -> bool {
        *action == AccessibilityAction::Activate && self.activate()
    }
}

/// The standard look of a toggle in one state, without any input of its own.
/// See [`ToggleStyleConfig::automatic`].
#[derive(Clone)]
pub struct StandardToggle {
    is_on: bool,
    state: HostState,
}

impl View for StandardToggle {
    fn create_element(&self) -> Box<dyn Element> {
        let mut face = ToggleFace(ToggleRenderObject::new(self.is_on));
        face.0.show(self.is_on, &self.state);
        Box::new(RenderElement::new(self.clone(), face))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Draws like a toggle, but nothing takes it for one.
struct ToggleFace(ToggleRenderObject);

impl ElementRenderObject for ToggleFace {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.0.layout(constraints)
    }

    fn size(&self) -> Size {
        self.0.size()
    }

    fn paint_outsets(&self) -> EdgeInsets {
        self.0.paint_outsets()
    }

    fn reads_backdrop(&self) -> bool {
        self.0.reads_backdrop()
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        self.0.paint(ctx, origin)
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        self.0.paint_overlay(ctx, origin)
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        match new_view.as_any().downcast_ref::<StandardToggle>() {
            Some(view) if self.0.show(view.is_on, &view.state) => UpdateResult::Updated,
            Some(_) => UpdateResult::NoChange,
            None => UpdateResult::Replaced,
        }
    }

    fn has_visual_animation(&self) -> bool {
        self.0.has_visual_animation()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        self.0.advance_visual_animation(elapsed)
    }

    fn finish_visual_animation(&mut self) -> bool {
        self.0.finish_visual_animation()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
