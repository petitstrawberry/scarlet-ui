//! Sheets and alerts: content presented above the rest of its window.
//!
//! A presenter is a layout-transparent modifier that stays where it is in the
//! tree and only says what to present. The pipeline collects these after a
//! build, and the window mounts them after its content, so a modal is neither
//! clipped nor moved by the containers around its presenter.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::{vec, vec::Vec};
use core::any::Any;

use crate::accessibility::{AccessibilityInfo, AccessibilityProperties, AccessibilityRole};
use crate::animation::{Animation, Transition};
use crate::color::{Color, ColorPalette};
use crate::element::{
    Element, ElementId, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::event::{Event, KeyCode, KeyEvent, MouseButton, MouseEvent, Phase, TouchGesture};
use crate::geometry::{Alignment, Point, Rect, Size};
use crate::renderer::PaintContext;
use crate::state::{Listenable, State};
use crate::view::{View, ViewExt, ViewKey};

use super::modifiers::TransitionView;
use super::{
    Button, ElevationRole, HStack, Keyed, Surface, SurfaceRole, Text, TextStyle, TextTone, VStack,
};

/// Space always left between a presented panel and the edges of its window.
const MARGIN: f32 = 16.0;
const ALERT_WIDTH: f32 = 300.0;
const ALERT_PADDING: f32 = 20.0;
const ALERT_BUTTON_GAP: f32 = 8.0;
const APPEAR: Animation = Animation::ease_out(core::time::Duration::from_millis(180));

type Action = Rc<dyn Fn()>;

/// Everything the window needs to show one modal.
pub(crate) struct Presentation {
    role: AccessibilityRole,
    label: String,
    content: Box<dyn View>,
    /// For Escape.
    cancel: Option<Action>,
    /// For a click outside the panel.
    click_outside: Option<Action>,
    /// For Enter, when no control in the panel used it.
    confirm: Option<Action>,
}

impl Presentation {
    /// The dimming layer and the panel, as siblings with separate transitions.
    pub(crate) fn views(self, presenter: ElementId) -> [Box<dyn View>; 2] {
        // The parity tells the window which of its children is which.
        let key = u64::from(presenter.get()) * 2;
        let scrim = ModalLayer {
            role: self.role,
            label: String::new(),
            panel: None,
            cancel: None,
            click_outside: None,
            confirm: None,
        };
        let panel = ModalLayer {
            role: self.role,
            label: self.label,
            panel: Some(self.content),
            cancel: self.cancel,
            click_outside: self.click_outside,
            confirm: self.confirm,
        };
        let fade = Transition::opacity().animation(APPEAR);
        [
            Box::new(Keyed::new(
                TransitionView::new(scrim, fade),
                ViewKey::Value(key),
            )),
            Box::new(Keyed::new(
                TransitionView::new(panel, fade.combined(Transition::scale(0.96))),
                ViewKey::Value(key + 1),
            )),
        ]
    }
}

/// Whether this child of a window takes the input of everything below it.
pub(crate) fn is_modal_panel(element: &dyn Element) -> bool {
    matches!(element.view_key(), Some(ViewKey::Value(key)) if key % 2 == 1)
}

/// The state and content behind a presenter.
trait Source {
    fn state(&self) -> &dyn Listenable;
    fn present(&self, options: &Options) -> Option<Presentation>;
}

#[derive(Clone, Default)]
struct Options {
    label: String,
    interactive_dismiss_disabled: bool,
    on_dismiss: Option<Action>,
}

struct SheetSource<T: Clone + 'static, F> {
    state: State<T>,
    content: F,
    absent: fn() -> T,
}

impl<T: Clone + 'static, F: Fn(&State<T>) -> Option<Box<dyn View>>> Source for SheetSource<T, F> {
    fn state(&self) -> &dyn Listenable {
        &self.state
    }

    fn present(&self, options: &Options) -> Option<Presentation> {
        let content = (self.content)(&self.state)?;
        let dismiss =
            (!options.interactive_dismiss_disabled).then(|| dismissal(&self.state, self.absent));
        Some(Presentation {
            role: AccessibilityRole::Dialog,
            label: options.label.clone(),
            content,
            cancel: dismiss.clone(),
            click_outside: dismiss,
            confirm: None,
        })
    }
}

struct AlertSource<T: Clone + 'static, F> {
    state: State<T>,
    alert: F,
    absent: fn() -> T,
}

impl<T: Clone + 'static, F: Fn(&State<T>) -> Option<Alert>> Source for AlertSource<T, F> {
    fn state(&self) -> &dyn Listenable {
        &self.state
    }

    fn present(&self, options: &Options) -> Option<Presentation> {
        let mut presentation =
            (self.alert)(&self.state)?.present(dismissal(&self.state, self.absent));
        if !options.label.is_empty() {
            presentation.label = options.label.clone();
        }
        Some(presentation)
    }
}

/// Opaque, unlike [`Surface::overlay`]: a modal covers arbitrary text, which has
/// to stay out of its own, and needs no backdrop filtered while it moves.
fn panel(content: impl View + Clone) -> Box<dyn View> {
    Box::new(Surface::new(content, SurfaceRole::Overlay).elevation(ElevationRole::Overlay))
}

fn dismissal<T: Clone + 'static>(state: &State<T>, absent: fn() -> T) -> Action {
    let state = state.clone();
    Rc::new(move || state.set(absent()))
}

/// A view that presents a sheet or an alert while its state asks for it.
/// Created with [`ViewExt::sheet`], [`ViewExt::sheet_item`],
/// [`ViewExt::alert`] and [`ViewExt::alert_item`].
#[derive(Clone)]
pub struct PresentationView<V: View> {
    inner: V,
    source: Rc<dyn Source>,
    options: Options,
}

impl<V: View> PresentationView<V> {
    pub(crate) fn sheet<W: View + Clone>(
        inner: V,
        shown: State<bool>,
        content: impl Fn() -> W + 'static,
    ) -> Self {
        Self::with_source(
            inner,
            SheetSource {
                state: shown,
                content: move |shown: &State<bool>| shown.get().then(|| panel(content())),
                absent: || false,
            },
        )
    }

    pub(crate) fn sheet_item<T: Clone + 'static, W: View + Clone>(
        inner: V,
        item: State<Option<T>>,
        content: impl Fn(T) -> W + 'static,
    ) -> Self {
        Self::with_source(
            inner,
            SheetSource {
                state: item,
                content: move |item: &State<Option<T>>| item.get().map(|item| panel(content(item))),
                absent: || None,
            },
        )
    }

    pub(crate) fn alert(inner: V, shown: State<bool>, alert: Alert) -> Self {
        Self::with_source(
            inner,
            AlertSource {
                state: shown,
                alert: move |shown: &State<bool>| shown.get().then(|| alert.clone()),
                absent: || false,
            },
        )
    }

    pub(crate) fn alert_item<T: Clone + 'static>(
        inner: V,
        item: State<Option<T>>,
        alert: impl Fn(T) -> Alert + 'static,
    ) -> Self {
        Self::with_source(
            inner,
            AlertSource {
                state: item,
                alert: move |item: &State<Option<T>>| item.get().map(&alert),
                absent: || None,
            },
        )
    }

    fn with_source(inner: V, source: impl Source + 'static) -> Self {
        Self {
            inner,
            source: Rc::new(source),
            options: Options::default(),
        }
    }

    /// Run `action` after the modal was dismissed, whatever dismissed it. It
    /// does not run when the presenting view itself goes away.
    pub fn on_dismiss(mut self, action: impl Fn() + 'static) -> Self {
        self.options.on_dismiss = Some(Rc::new(action));
        self
    }

    /// Keep a sheet open on Escape and on clicks outside it, so that only its
    /// own controls close it. Alerts are always closed by one of their buttons.
    pub fn interactive_dismiss_disabled(mut self, disabled: bool) -> Self {
        self.options.interactive_dismiss_disabled = disabled;
        self
    }

    /// Name the modal for assistive technology. An alert is named by its title
    /// unless this is set.
    pub fn presentation_label(mut self, label: impl Into<String>) -> Self {
        self.options.label = label.into();
        self
    }
}

impl<V: View + Clone> View for PresentationView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| PresenterRenderObject {
                source: view.source.clone(),
                options: view.options.clone(),
                presented: false,
                size: Size::ZERO,
            },
            |object, view| {
                object.source = view.source.clone();
                object.options = view.options.clone();
                UpdateResult::NoChange
            },
            |view| vec![view.inner.clone_view()],
        ))
    }

    // The wrapped view subscribes for itself; see `owns_view_state`.
    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![self.source.state()]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Holds what to present. Its element reports changes to the pipeline rather
/// than rebuilding the wrapped view.
pub(crate) struct PresenterRenderObject {
    source: Rc<dyn Source>,
    options: Options,
    presented: bool,
    size: Size,
}

impl PresenterRenderObject {
    /// Whether the state asks for a modal, which may not be on screen yet.
    pub(crate) fn wants_presentation(&self) -> bool {
        self.source.present(&self.options).is_some()
    }

    /// Whether a new description of this presenter can change the window.
    pub(crate) fn is_presented(&self) -> bool {
        self.presented
    }

    /// What to show now, and what to run because it just stopped showing.
    pub(crate) fn sync(&mut self) -> (Option<Presentation>, Option<Action>) {
        let presentation = self.source.present(&self.options);
        let was_presented = core::mem::replace(&mut self.presented, presentation.is_some());
        let dismissed = (was_presented && !self.presented)
            .then(|| self.options.on_dismiss.clone())
            .flatten();
        (presentation, dismissed)
    }
}

impl ElementRenderObject for PresenterRenderObject {
    fn forwards_transitions(&self) -> bool {
        true
    }

    fn owns_view_state(&self) -> bool {
        true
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

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// One full-size layer of a modal: the dimming, or the panel centered in it.
#[derive(Clone)]
struct ModalLayer {
    role: AccessibilityRole,
    label: String,
    panel: Option<Box<dyn View>>,
    cancel: Option<Action>,
    click_outside: Option<Action>,
    confirm: Option<Action>,
}

impl ModalLayer {
    fn describe(&self, object: &mut ModalLayerRenderObject) {
        object.properties = self
            .panel
            .is_some()
            .then(|| AccessibilityProperties::new(self.role).label(self.label.clone()));
        object.scrim = self
            .panel
            .is_none()
            .then(|| ColorPalette::default().overlay());
        object.cancel = self.cancel.clone();
        object.click_outside = self.click_outside.clone();
        object.confirm = self.confirm.clone();
    }
}

impl View for ModalLayer {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| {
                let mut object = ModalLayerRenderObject::default();
                view.describe(&mut object);
                object
            },
            |object, view| {
                let scrim = object.scrim;
                view.describe(object);
                if object.scrim == scrim {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |view| view.panel.iter().cloned().collect(),
        ))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Default)]
pub(crate) struct ModalLayerRenderObject {
    properties: Option<AccessibilityProperties>,
    scrim: Option<Color>,
    cancel: Option<Action>,
    click_outside: Option<Action>,
    confirm: Option<Action>,
    pressed_outside: bool,
    panel: Rect,
    size: Size,
}

impl ModalLayerRenderObject {
    /// Keys that nothing inside the panel used.
    pub(crate) fn handle_key(&self, event: &KeyEvent) -> bool {
        let action = match event {
            KeyEvent::Pressed {
                keycode: KeyCode::Escape,
                ..
            } => &self.cancel,
            KeyEvent::Pressed {
                keycode: KeyCode::Enter,
                ..
            } => &self.confirm,
            _ => return false,
        };
        // Escape and Enter never reach what the modal covers.
        if let Some(action) = action.clone() {
            action();
        }
        true
    }

    fn is_outside(&self, x: i32, y: i32) -> bool {
        !self.panel.contains(Point::new(x as f32, y as f32))
    }

    fn clicked_outside(&self) -> bool {
        if let Some(action) = self.click_outside.clone() {
            action();
        }
        self.click_outside.is_some()
    }
}

impl ElementRenderObject for ModalLayerRenderObject {
    fn accessibility(&self) -> Option<AccessibilityInfo> {
        self.properties.clone().map(Into::into)
    }

    // Take the pointer everywhere, so nothing below the modal sees it.
    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn handle_event(&mut self, event: &Event, phase: Phase) -> bool {
        if phase != Phase::Target {
            return false;
        }
        match event {
            Event::Mouse(MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                self.pressed_outside = self.is_outside(*x, *y);
                self.pressed_outside
            }
            Event::Mouse(MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x,
                y,
                ..
            }) => {
                core::mem::take(&mut self.pressed_outside)
                    && self.is_outside(*x, *y)
                    && self.clicked_outside()
            }
            Event::Mouse(MouseEvent::ButtonCancelled { .. }) => {
                self.pressed_outside = false;
                false
            }
            Event::TouchGesture(TouchGesture::Tap { x, y, .. }) => {
                self.is_outside(*x, *y) && self.clicked_outside()
            }
            _ => false,
        }
    }

    // Consuming a press changes nothing that is drawn.
    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(constraints.max_width, constraints.max_height);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        let size = self.layout(constraints);
        if let Some(panel) = children.first_mut() {
            let offered = LayoutConstraints::loose(
                (size.width - 2.0 * MARGIN).max(0.0),
                (size.height - 2.0 * MARGIN).max(0.0),
            );
            let panel_size = panel.layout(offered);
            // Whole pixels keep the text in the panel sharp.
            let origin = Point::new(
                libm::floorf((size.width - panel_size.width) / 2.0).max(0.0),
                libm::floorf((size.height - panel_size.height) / 2.0).max(0.0),
            );
            panel.set_position(origin);
            self.panel = Rect::new(origin, panel_size);
        }
        size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn render(&mut self) {}

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) -> bool {
        if let Some(color) = self.scrim {
            ctx.fill_rect(Rect::new(origin, self.size), color);
        }
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonRole {
    Normal,
    Cancel,
    Destructive,
}

/// One choice in an [`Alert`]. Every button closes the alert, then runs its action.
#[derive(Clone)]
pub struct AlertButton {
    label: String,
    role: ButtonRole,
    is_default: bool,
    action: Option<Action>,
}

impl AlertButton {
    fn with_role(label: String, role: ButtonRole, action: Option<Action>) -> Self {
        Self {
            label,
            role,
            is_default: false,
            action,
        }
    }

    pub fn new(label: impl Into<String>, action: impl Fn() + 'static) -> Self {
        Self::with_role(label.into(), ButtonRole::Normal, Some(Rc::new(action)))
    }

    /// A choice that loses something. It is drawn in the error color, and Enter
    /// does not choose it unless it is the [`default`](Self::default_action).
    pub fn destructive(label: impl Into<String>, action: impl Fn() + 'static) -> Self {
        Self::with_role(label.into(), ButtonRole::Destructive, Some(Rc::new(action)))
    }

    /// The choice that changes nothing. Escape chooses it.
    pub fn cancel(label: impl Into<String>) -> Self {
        Self::with_role(label.into(), ButtonRole::Cancel, None)
    }

    /// Run `action` when chosen, for example to react to a cancellation.
    pub fn on_choose(mut self, action: impl Fn() + 'static) -> Self {
        self.action = Some(Rc::new(action));
        self
    }

    /// Choose this button with Enter.
    pub fn default_action(mut self) -> Self {
        self.is_default = true;
        self
    }

    fn chosen(&self, dismiss: &Action) -> Action {
        let dismiss = dismiss.clone();
        let action = self.action.clone();
        Rc::new(move || {
            dismiss();
            if let Some(action) = &action {
                action();
            }
        })
    }
}

/// A short question or notice that has to be answered before anything else in
/// the window. Without buttons it offers "OK".
#[derive(Clone)]
pub struct Alert {
    title: String,
    message: String,
    buttons: Vec<AlertButton>,
}

impl Alert {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: String::new(),
            buttons: Vec::new(),
        }
    }

    /// Explain the title in a sentence or two.
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Add a choice. Two short ones share a row, with the cancelling one first;
    /// otherwise they are stacked, with it last.
    pub fn button(mut self, button: AlertButton) -> Self {
        self.buttons.push(button);
        self
    }

    /// The button that Enter chooses: the marked one, or the only one that
    /// neither cancels nor destroys, or the only one.
    fn default_index(&self) -> Option<usize> {
        let mut normal =
            (0..self.buttons.len()).filter(|index| self.buttons[*index].role == ButtonRole::Normal);
        self.buttons
            .iter()
            .position(|button| button.is_default)
            .or_else(|| normal.next().filter(|_| normal.next().is_none()))
            .or_else(|| (self.buttons.len() == 1).then_some(0))
    }

    fn cancel_index(&self) -> Option<usize> {
        self.buttons
            .iter()
            .position(|button| button.role == ButtonRole::Cancel)
            .or_else(|| (self.buttons.len() == 1).then_some(0))
    }

    fn present(mut self, dismiss: Action) -> Presentation {
        if self.buttons.is_empty() {
            self.buttons.push(AlertButton::new("OK", || {}));
        }
        let default = self.default_index();
        let choose = |index: Option<usize>| index.map(|index| self.buttons[index].chosen(&dismiss));
        Presentation {
            role: AccessibilityRole::Alert,
            label: self.title.clone(),
            cancel: choose(self.cancel_index()),
            confirm: choose(default),
            click_outside: None,
            content: panel(self.body(default, &dismiss)),
        }
    }

    fn body(&self, default: Option<usize>, dismiss: &Action) -> impl View + Clone + use<> {
        let palette = ColorPalette::default();
        let width = ALERT_WIDTH - 2.0 * ALERT_PADDING;
        let half = (width - ALERT_BUTTON_GAP) / 2.0;
        let mut order: Vec<usize> = (0..self.buttons.len()).collect();
        let is_cancel = |index: &usize| self.buttons[*index].role == ButtonRole::Cancel;

        let button = |index: usize, width: f32| -> Box<dyn View> {
            let choice = &self.buttons[index];
            let chosen = choice.chosen(dismiss);
            let mut button = Button::new(choice.label.clone()).on_click(move || chosen());
            if choice.role == ButtonRole::Destructive {
                button = button
                    .background_color(palette.error())
                    .border_color(palette.error())
                    .text_color(Color::WHITE);
            } else if default == Some(index) {
                button = button
                    .background_color(palette.primary())
                    .border_color(palette.primary())
                    .text_color(Color::WHITE);
            }
            Box::new(button.frame_width(width))
        };
        let fits_half = |choice: &AlertButton| {
            let (text, _) =
                crate::graphics::measure_text_sized(&choice.label, super::style::CONTROL_FONT_SIZE);
            text as f32 + 24.0 <= half
        };
        let buttons: Box<dyn View> =
            if self.buttons.len() == 2 && self.buttons.iter().all(fits_half) {
                order.sort_by_key(|index| !is_cancel(index));
                Box::new(
                    HStack::new(
                        order
                            .into_iter()
                            .map(|index| button(index, half))
                            .collect::<Vec<_>>(),
                    )
                    .spacing(ALERT_BUTTON_GAP),
                )
            } else {
                order.sort_by_key(is_cancel);
                Box::new(
                    VStack::new(
                        order
                            .into_iter()
                            .map(|index| button(index, width))
                            .collect::<Vec<_>>(),
                    )
                    .spacing(ALERT_BUTTON_GAP),
                )
            };

        let mut text: Vec<Box<dyn View>> = vec![Box::new(
            Text::new(self.title.clone()).text_style(TextStyle::Headline),
        )];
        if !self.message.is_empty() {
            text.push(Box::new(
                Text::new(self.message.clone()).tone(TextTone::Secondary),
            ));
        }
        let text = VStack::new(text)
            .spacing(6.0)
            .alignment(Alignment::TopLeading)
            .frame_width(width)
            .content_alignment(Alignment::TopLeading);
        let parts: Vec<Box<dyn View>> = vec![Box::new(text), buttons];
        VStack::new(parts).spacing(18.0).padding(ALERT_PADDING)
    }
}

#[cfg(test)]
#[path = "modal_tests.rs"]
mod tests;
