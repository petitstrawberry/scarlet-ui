//! Buttons that the application draws.
//!
//! A button without a style is a [`ButtonRenderObject`] as ever. With one, a
//! host takes the input and shows what the style makes of its state.

use crate::accessibility::{
    AccessibilityAction, AccessibilityActions, AccessibilityProperties, AccessibilityRole,
};
use crate::animation::{Animated, current_transaction};
use crate::color::{AdaptiveColor, Color, SystemColor};
use crate::element::{
    ChildViews, ComponentElement, Element, ElementRenderObject, LayoutConstraints, RenderElement,
    UpdateResult,
};
use crate::environment::{EnvironmentKey, IsEnabled, Values};
use crate::geometry::{EdgeInsets, Point, Size};
use crate::graphics::{TextMeasure, font_metrics_sized};
use crate::icon::Icon;
use crate::renderer::PaintContext;
use crate::view::View;
use crate::views::button::{Button, ButtonRenderObject};
use crate::views::controls::host::{Behaviour, HostRenderObject, HostState};
use crate::views::{TextSelectionEnabled, style, text_fit};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use core::any::{Any, TypeId};
use core::marker::PhantomData;
use core::time::Duration;

/// How the buttons in a part of a window look. What they do stays the same.
///
/// [`ViewExt::button_style`](crate::ViewExt::button_style) sets it, for one
/// button or for all in a view.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
/// use std::time::Duration;
///
/// #[derive(Clone, PartialEq)]
/// struct Pill;
///
/// impl ButtonStyle for Pill {
///     fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
///         let fill = match (button.pressed, button.hovered) {
///             (true, _) => 0.30,
///             (_, true) => 0.20,
///             _ => 0.12,
///         };
///         let ring = if button.focus_ring { 2.0 } else { 0.0 };
///         Box::new(
///             button
///                 .label
///                 .color(SystemColor::Primary)
///                 .padding_insets(EdgeInsets::new(14.0, 6.0, 14.0, 6.0))
///                 .background(ColorPalette::current().primary().with_opacity(fill))
///                 .clip_radius(14.0)
///                 .border_rounded(SystemColor::Primary, ring, 14.0)
///                 .opacity(if button.enabled { 1.0 } else { 0.4 })
///                 .animation(
///                     Animation::ease_out(Duration::from_millis(120)),
///                     (button.pressed, button.hovered),
///                 ),
///         )
///     }
/// }
///
/// let view = HStack::new((Button::new("Play"), Button::new("Stop"))).button_style(Pill);
/// # view.create_element();
/// ```
pub trait ButtonStyle: 'static {
    /// The view of one button. It is described anew when one of the fields
    /// changes.
    ///
    /// Return views of the same types in every state, and only with other
    /// values: then an [`animation`](crate::ViewExt::animation) moves from one
    /// state to the next. Put no controls into it, they would take the press from
    /// the button. A state that is read here does not describe it anew.
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View>;
}

/// What a [`ButtonStyle`] knows about the button that it draws.
#[derive(Clone)]
#[non_exhaustive]
pub struct ButtonStyleConfig {
    /// The icon and the title, a view to be placed.
    pub label: ButtonLabel,
    /// Held down by the pointer, a finger or a key.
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

impl ButtonStyleConfig {
    fn new(button: Rc<Button>, state: &HostState) -> Self {
        Self {
            label: ButtonLabel {
                button,
                color: None,
                font_size: None,
            },
            pressed: state.pressed,
            hovered: state.hovered,
            focused: state.focused,
            focus_ring: state.focus_ring,
            enabled: state.enabled,
        }
    }

    /// The standard look of this button in this state, to add something to it.
    ///
    /// ```rust
    /// use scarlet_ui_core::prelude::*;
    ///
    /// #[derive(Clone, PartialEq)]
    /// struct Tilted;
    ///
    /// impl ButtonStyle for Tilted {
    ///     fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
    ///         let angle = if button.pressed { 2.0 } else { 0.0 };
    ///         Box::new(button.automatic().rotation_effect(angle))
    ///     }
    /// }
    /// # Button::new("Play").button_style(Tilted).create_element();
    /// ```
    pub fn automatic(&self) -> StandardButton {
        StandardButton {
            button: self.label.button.clone(),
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

/// The standard look of a button. Set it to have that inside of a view with
/// another style.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutomaticButtonStyle;

impl ButtonStyle for AutomaticButtonStyle {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        Box::new(button.automatic())
    }
}

/// A style in the environment, with what is needed to compare it.
pub(super) struct StyleRef<S: ?Sized> {
    pub style: Rc<S>,
    concrete: Rc<dyn Any>,
    same: fn(&dyn Any, &dyn Any) -> bool,
}

impl<S: ?Sized> StyleRef<S> {
    /// Both are the same style.
    pub fn new<T: PartialEq + 'static>(style: Rc<S>, concrete: Rc<T>) -> Self {
        Self {
            style,
            concrete,
            same: |a, b| (a.downcast_ref::<T>()).is_some_and(|a| b.downcast_ref::<T>() == Some(a)),
        }
    }
}

impl<S: ?Sized> Clone for StyleRef<S> {
    fn clone(&self) -> Self {
        Self {
            style: self.style.clone(),
            concrete: self.concrete.clone(),
            same: self.same,
        }
    }
}

impl<S: ?Sized> PartialEq for StyleRef<S> {
    fn eq(&self, other: &Self) -> bool {
        (self.same)(self.concrete.as_ref(), other.concrete.as_ref())
    }
}

/// The style of the buttons here, if it is not the standard one.
pub(super) struct ButtonStyleKey;

impl EnvironmentKey for ButtonStyleKey {
    type Value = Option<StyleRef<dyn ButtonStyle>>;

    fn default_value() -> Self::Value {
        None
    }
}

/// The style that draws the control around this. The content of the control has
/// none, so a button in a style does not lead to the style again.
pub(super) struct DrawnBy<S: ?Sized>(PhantomData<S>);

impl<S: ?Sized + 'static> EnvironmentKey for DrawnBy<S> {
    type Value = Option<StyleRef<S>>;

    fn default_value() -> Self::Value {
        None
    }
}

/// The surroundings of the content of a control with a style. `K` is the key of
/// such styles.
pub(super) fn inside<S, K>(outer: Values, style: Option<StyleRef<S>>) -> Values
where
    S: ?Sized + 'static,
    K: EnvironmentKey<Value = Option<StyleRef<S>>>,
{
    let selects_text = {
        let _scope = outer.enter();
        TextSelectionEnabled::current()
    };
    let inside = outer
        .with_comparable::<DrawnBy<S>>(style)
        .with_comparable::<K>(None);
    if selects_text {
        // A press on the title is for the control.
        inside.with_comparable::<TextSelectionEnabled>(false)
    } else {
        inside
    }
}

/// What [`ViewExt::button_style`](crate::ViewExt::button_style) does to the
/// environment.
pub(crate) fn provide<S: ButtonStyle + PartialEq>(style: S) -> impl Fn(Values) -> Values {
    let is_standard = TypeId::of::<S>() == TypeId::of::<AutomaticButtonStyle>();
    let style = (!is_standard).then(|| {
        let style = Rc::new(style);
        StyleRef::<dyn ButtonStyle>::new(style.clone(), style)
    });
    move |outer| outer.with_comparable::<ButtonStyleKey>(style.clone())
}

/// The component keeps the view a [`Button`], so that updates find it.
pub(super) fn create_element(button: &Button) -> Box<dyn Element> {
    Box::new(ComponentElement::providing_environment(
        button.clone(),
        |button| Box::new(StyledButton(Rc::new(button.clone()))),
        |button, outer| {
            let scope = outer.enter();
            let style = button.style();
            drop(scope);
            inside::<_, ButtonStyleKey>(outer, style)
        },
    ))
}

#[derive(Clone)]
struct StyledButton(Rc<Button>);

impl StyledButton {
    fn is_enabled(&self) -> bool {
        self.0.is_enabled() && IsEnabled::current()
    }
}

impl View for StyledButton {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_child_views(
            self.clone(),
            |view| HostRenderObject::new(ButtonBehaviour(view.0.clone()), view.is_enabled()),
            Some(|object: &mut HostRenderObject<ButtonBehaviour>, view| {
                object.behaviour.0 = view.0.clone();
                if object.set_enabled(view.is_enabled()) {
                    UpdateResult::Updated
                } else {
                    UpdateResult::NoChange
                }
            }),
            ChildViews::Interactive(|view, object| {
                let button = ButtonStyleConfig::new(view.0.clone(), object.state());
                match DrawnBy::<dyn ButtonStyle>::current() {
                    Some(style) => style.style.body(button),
                    // The style is gone. The button stays, as it may be held.
                    None => AutomaticButtonStyle.body(button),
                }
            }),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(super) struct ButtonBehaviour(Rc<Button>);

impl Behaviour for ButtonBehaviour {
    fn activates(&self) -> bool {
        true
    }

    fn activate(&mut self) -> bool {
        self.0.invoke_on_click();
        // Without a callback, the click is for a view around the button.
        self.0.has_click_callback()
    }

    fn accessibility(&self) -> AccessibilityProperties {
        AccessibilityProperties::new(AccessibilityRole::Button)
            .label(self.0.label())
            .actions(AccessibilityActions::ACTIVATE)
    }

    fn act(&mut self, action: &AccessibilityAction) -> bool {
        let activates = *action == AccessibilityAction::Activate;
        if activates {
            self.0.invoke_on_click();
        }
        activates
    }

    fn press_repeat(&self) -> Option<(Duration, Duration)> {
        self.0.press_repeat_timing()
    }

    fn repeat(&self) -> bool {
        let repeats = self.press_repeat().is_some();
        if repeats {
            self.0.invoke_on_click();
        }
        repeats
    }
}

/// The standard look of a button in one state, without any input of its own.
/// See [`ButtonStyleConfig::automatic`].
#[derive(Clone)]
pub struct StandardButton {
    button: Rc<Button>,
    state: HostState,
}

impl View for StandardButton {
    fn create_element(&self) -> Box<dyn Element> {
        let mut face = ButtonFace(self.button.build_render_object());
        face.show(self);
        Box::new(RenderElement::new(self.clone(), face))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Draws like a button, but nothing takes it for one.
pub(super) struct ButtonFace(ButtonRenderObject);

impl ButtonFace {
    fn show(&mut self, view: &StandardButton) -> UpdateResult {
        let result = self.0.follow(&view.button, view.state.enabled);
        if self.0.show(&view.state) {
            UpdateResult::Updated
        } else {
            result
        }
    }
}

impl ElementRenderObject for ButtonFace {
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
        match new_view.as_any().downcast_ref::<StandardButton>() {
            Some(view) => self.show(view),
            None => UpdateResult::Replaced,
        }
    }

    fn update_needs_layout(&self) -> bool {
        self.0.update_needs_layout()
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

/// The icon and the title of a button, a view that a [`ButtonStyle`] places.
///
/// In more room than it needs it is in the middle, and a title that is too long
/// ends with an ellipsis. Its color follows an
/// [`animation`](crate::ViewExt::animation) around it.
#[derive(Clone)]
pub struct ButtonLabel {
    button: Rc<Button>,
    color: Option<AdaptiveColor>,
    font_size: Option<f32>,
}

impl ButtonLabel {
    /// Set the color. One that is set for the button itself counts more.
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    /// Set the size of the title. One that is set for the button itself counts
    /// more.
    pub fn font_size(mut self, size: f32) -> Self {
        self.font_size = Some(size);
        self
    }

    /// The title. Empty if there is only an icon.
    pub fn title(&self) -> &str {
        self.button.label()
    }

    /// The icon, if there is one.
    pub fn icon(&self) -> Option<Icon> {
        self.button.icon
    }

    fn font_size_in_use(&self) -> f32 {
        (self.button.font_size.or(self.font_size)).unwrap_or(style::CONTROL_FONT_SIZE)
    }

    /// The colors of the title and of the icon.
    fn colors(&self) -> (Color, Color) {
        let color = self.button.text_color.or(self.color);
        let color = color.unwrap_or(SystemColor::Text.into()).current();
        let icon = self.button.icon_color.map(AdaptiveColor::current);
        (color, icon.unwrap_or(color))
    }

    fn icon_side(&self) -> f32 {
        let size = self.button.get_icon_size();
        size.map_or(16.0, |size| size.logical_pixels() as f32)
    }

    fn has_layout_of(&self, other: &Self) -> bool {
        self.title() == other.title()
            && self.icon() == other.icon()
            && self.icon_side() == other.icon_side()
            && self.font_size_in_use() == other.font_size_in_use()
    }
}

impl View for ButtonLabel {
    fn create_element(&self) -> Box<dyn Element> {
        let (color, icon_color) = self.colors();
        let object = LabelRenderObject {
            label: self.clone(),
            color: Animated::new(color),
            icon_color: Animated::new(icon_color),
            title: String::new(),
            width: 0.0,
            size: Size::ZERO,
            needs_layout: true,
        };
        Box::new(RenderElement::new(self.clone(), object))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct LabelRenderObject {
    label: ButtonLabel,
    color: Animated<Color>,
    icon_color: Animated<Color>,
    /// As much of the title as there is room for.
    title: String,
    /// The width of icon and title.
    width: f32,
    size: Size,
    needs_layout: bool,
}

impl ElementRenderObject for LabelRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.needs_layout = false;
        let font_size = self.label.font_size_in_use();
        let title = self.label.title();
        let mut height = font_metrics_sized(font_size).height();
        self.width = 0.0;
        if self.label.icon().is_some() {
            let side = self.label.icon_side();
            height = height.max(side);
            self.width = side;
            if !title.is_empty() {
                self.width += style::CONTROL_GAP;
            }
        }
        let measure = TextMeasure::new(title, font_size);
        // A little more, as widths that were added up may not come out even.
        let room = (constraints.max_width - self.width).max(0.0) + 0.01;
        self.title = text_fit::shorten(title, &measure, room, Default::default());
        self.width += measure.size(&self.title).0 as f32;
        self.size = constraints.constrain(Size::new(self.width, height));
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        let mut x = origin.x + ((self.size.width - self.width) / 2.0).max(0.0);
        if let Some(icon) = self.label.icon() {
            let side = self.label.icon_side();
            super::icon::paint_icon(
                ctx,
                Point::new(x, origin.y + (self.size.height - side) / 2.0),
                side,
                icon,
                self.label.button.icon_style,
                self.icon_color.value(),
            );
            x += side + style::CONTROL_GAP;
        }
        if !self.title.is_empty() {
            let font_size = self.label.font_size_in_use();
            let y = origin.y + style::control_text_y(self.size.height, font_size);
            ctx.draw_text(
                Point::new(x, y),
                self.title.clone(),
                self.color.value(),
                font_size,
            );
        }
        true
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some(label) = new_view.as_any().downcast_ref::<ButtonLabel>() else {
            return UpdateResult::Replaced;
        };
        let (color, icon_color) = label.colors();
        let animation = current_transaction().effective_animation();
        let mut changed = self.color.retarget(color, animation);
        changed |= self.icon_color.retarget(icon_color, animation);
        changed |= self.label.button.icon_style != label.button.icon_style;
        let moved = !self.label.has_layout_of(label);
        self.needs_layout |= moved;
        self.label = label.clone();
        if changed || moved {
            UpdateResult::Updated
        } else {
            UpdateResult::NoChange
        }
    }

    fn update_needs_layout(&self) -> bool {
        self.needs_layout
    }

    fn has_visual_animation(&self) -> bool {
        self.color.is_active() || self.icon_color.is_active()
    }

    fn advance_visual_animation(&mut self, elapsed: Duration) -> bool {
        let changed = self.color.advance(elapsed);
        self.icon_color.advance(elapsed) || changed
    }

    fn finish_visual_animation(&mut self) -> bool {
        let changed = self.color.finish();
        self.icon_color.finish() || changed
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
