//! Sheets, alerts, popovers, tooltips and toasts: content presented above its window.
//!
//! A presenter is a layout-transparent modifier that stays where it is in the
//! tree and only says what to present. The pipeline collects these after a
//! build, and the window mounts them after its content, so a modal is neither
//! clipped nor moved by the containers around its presenter.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::{vec, vec::Vec};
use core::any::Any;
use core::cell::Cell;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::accessibility::{AccessibilityInfo, AccessibilityProperties, AccessibilityRole};
use crate::animation::{Animation, Edge, Transition};
use crate::color::{Color, ColorPalette, SystemColor};
use crate::element::{
    Element, ElementId, LayoutConstraints, RenderElement, RenderObject, UpdateResult,
};
use crate::environment::{self, Transplanted, Values};
use crate::event::{Event, KeyCode, KeyEvent, MouseButton, MouseEvent, Phase, TouchGesture};
use crate::geometry::{Alignment, EdgeInsets, Point, Rect, Size};
use crate::pipeline::PipelineId;
use crate::renderer::PaintContext;
use crate::state::{Listenable, State};
use crate::view::{View, ViewExt, ViewKey};

use super::drag_drop::SwollenRenderObject;
use super::modifiers::{AccessibilityView, TransitionView};
use super::reaction::Swell;
use super::toast::{self, Toast};
use super::{
    Button, ElevationRole, HStack, Keyed, Surface, SurfaceRole, Text, TextStyle, TextTone, VStack,
};

/// Space always left between a presented panel and the edges of its window.
const MARGIN: f32 = 16.0;
const ALERT_WIDTH: f32 = 300.0;
const ALERT_PADDING: f32 = 20.0;
const ALERT_BUTTON_GAP: f32 = 8.0;
const APPEAR: Animation = Animation::ease_out(core::time::Duration::from_millis(180));
/// Smaller and closer to the pointer than a sheet, so quicker.
const APPEAR_NEARBY: Animation = Animation::ease_out(core::time::Duration::from_millis(110));
/// Between an anchored panel and the view it belongs to, and the window edges.
const ANCHOR_GAP: f32 = 6.0;
const ANCHOR_MARGIN: f32 = 8.0;
const TOOLTIP_WIDTH: f32 = 280.0;

type Action = Rc<dyn Fn()>;

/// Everything the window needs to show one modal.
pub(crate) struct Presentation {
    kind: LayerKind,
    /// The side of the presenting view to appear on, instead of the center of
    /// the window.
    edge: Option<Edge>,
    role: AccessibilityRole,
    label: String,
    content: Box<dyn View>,
    /// For Escape.
    cancel: Option<Action>,
    /// For a click outside the panel.
    click_outside: Option<Action>,
    /// For Enter, when no control in the panel used it.
    confirm: Option<Action>,
    follow: Option<Follow>,
    /// What dims the window below a sheet or an alert.
    dimming: Color,
}

/// Where the preview of a drag is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Follow {
    /// The pointer, in the window.
    pub at: Point,
    /// The point of the preview to keep there, instead of its center.
    pub grab: Option<Point>,
    /// Where the view is. The preview goes whole pixels away from there, so that
    /// it begins on it and keeps its text as sharp.
    pub home: Point,
}

impl Presentation {
    /// The preview of a drag.
    pub(crate) fn dragged(content: Box<dyn View>, environment: Values, follow: Follow) -> Self {
        Self {
            kind: LayerKind::Dragged,
            edge: None,
            role: AccessibilityRole::Group,
            label: String::new(),
            // The view that is dragged is there for assistive technology.
            content: Box::new(
                Transplanted {
                    content,
                    environment,
                }
                .accessibility_hidden(true),
            ),
            cancel: None,
            click_outside: None,
            confirm: None,
            follow: Some(follow),
            dimming: Color::CLEAR,
        }
    }

    /// Whether this belongs above everything else, whenever it came.
    pub(crate) fn is_on_top(&self) -> bool {
        self.kind == LayerKind::Toasts
    }

    /// Whether the panel follows the presenting view.
    pub(crate) fn is_anchored(&self) -> bool {
        self.edge.is_some()
    }

    /// The panel, and dimming below it for sheets and alerts, as siblings with
    /// separate transitions.
    pub(crate) fn views(self, presenter: ElementId) -> Vec<Box<dyn View>> {
        let keyed = |kind: LayerKind, view: ModalLayer, transition: Transition| -> Box<dyn View> {
            Box::new(Keyed::new(
                TransitionView::new(view, transition),
                ViewKey::Value(u64::from(presenter.get()) * LayerKind::COUNT + kind as u64),
            ))
        };
        let panel = ModalLayer {
            kind: self.kind,
            edge: self.edge,
            role: self.role,
            label: self.label,
            panel: Some(self.content),
            cancel: self.cancel,
            click_outside: self.click_outside,
            confirm: self.confirm,
            follow: self.follow,
            dimming: None,
        };
        let nearby = Transition::opacity().animation(APPEAR_NEARBY);
        let fade = Transition::opacity().animation(APPEAR);
        match self.kind {
            LayerKind::Popover => {
                return vec![keyed(self.kind, panel, nearby)];
            }
            LayerKind::Tooltip => return vec![keyed(self.kind, panel, nearby)],
            LayerKind::Toasts => return vec![keyed(self.kind, panel, fade)],
            // In place of what was grabbed, so at once.
            LayerKind::Dragged => {
                return vec![keyed(
                    self.kind,
                    panel,
                    Transition::asymmetric(Transition::identity(), nearby),
                )];
            }
            LayerKind::Scrim | LayerKind::Panel => {}
        }
        let scrim = ModalLayer {
            kind: LayerKind::Scrim,
            edge: None,
            role: self.role,
            label: String::new(),
            panel: None,
            cancel: None,
            click_outside: None,
            confirm: None,
            follow: None,
            dimming: Some(self.dimming),
        };
        vec![
            keyed(LayerKind::Scrim, scrim, fade),
            keyed(
                LayerKind::Panel,
                panel,
                fade.combined(Transition::scale(0.96)),
            ),
        ]
    }
}

/// What a layer is, which its key tells the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerKind {
    /// The dimming below a sheet or an alert.
    Scrim,
    /// A sheet or an alert.
    Panel,
    Popover,
    Tooltip,
    /// The preview of a drag.
    Dragged,
    Toasts,
}

impl LayerKind {
    const COUNT: u64 = 6;

    /// The kind of a child that a window mounted for a presentation.
    pub(crate) fn of(element: &dyn Element) -> Option<Self> {
        let Some(ViewKey::Value(key)) = element.view_key() else {
            return None;
        };
        Some(match key % Self::COUNT {
            0 => Self::Scrim,
            1 => Self::Panel,
            2 => Self::Popover,
            3 => Self::Tooltip,
            4 => Self::Dragged,
            _ => Self::Toasts,
        })
    }

    /// Whether it takes the input of everything below it.
    pub(crate) fn is_modal(self) -> bool {
        matches!(self, Self::Panel | Self::Popover)
    }
}

/// Whether this child of a window was mounted for that presenter.
pub(crate) fn presented_by(layer: &dyn Element, presenter: ElementId) -> bool {
    matches!(layer.view_key(), Some(ViewKey::Value(key))
        if key / LayerKind::COUNT == u64::from(presenter.get()))
}

/// Put the panel of `layer`, a child of a window, next to the presenting view,
/// whose bounds are given in window coordinates, and its own `size` without the
/// effects around it. The presenter was laid out in the same pass, so this comes
/// after it. Returns the element that changed.
pub(crate) fn place_anchored(
    layer: &mut dyn Element,
    anchor: Rect,
    size: Size,
) -> Option<ElementId> {
    let origin = layer.position();
    let anchor = Rect::new(
        Point::new(anchor.left() - origin.x, anchor.top() - origin.y),
        anchor.size,
    );
    replace_panel(layer, |object| object.follow_anchor(anchor, size)).map(|(layer, _)| layer)
}

/// Put the preview of a drag, a child of a window, where the drag is now, and
/// have it look as held as it is. Returns what of it changed.
pub(crate) fn place_dragged(
    layer: &mut dyn Element,
    follow: Follow,
    swell: &Swell,
) -> [Option<ElementId>; 2] {
    if LayerKind::of(layer) != Some(LayerKind::Dragged) || layer.is_leaving() {
        return [None; 2];
    }
    let moved = replace_panel(layer, |object| object.follow = Some(follow));
    // What looks held reaches farther than the panel, so it has to be painted
    // again in its former place as well.
    [
        moved.map(|(_, panel)| panel),
        show_swell(layer, swell, moved.is_some()),
    ]
}

/// Returns the element that shows it if that looks different now or `moved`.
fn show_swell(element: &mut dyn Element, swell: &Swell, moved: bool) -> Option<ElementId> {
    let id = element.id();
    if let Some(object) = element
        .render_object_mut()
        .and_then(|object| object.as_any_mut().downcast_mut::<SwollenRenderObject>())
    {
        return (object.show(swell) || moved).then_some(id);
    }
    show_swell(element.children_mut().first_mut()?.as_mut(), swell, moved)
}

/// Returns the elements of the layer and of its panel if the panel moved.
fn replace_panel(
    layer: &mut dyn Element,
    change: impl FnOnce(&mut ModalLayerRenderObject),
) -> Option<(ElementId, ElementId)> {
    let mut element = layer;
    while !element
        .render_object()
        .is_some_and(|object| object.as_any().is::<ModalLayerRenderObject>())
    {
        element = element.children_mut().first_mut()?.as_mut();
    }
    let object = element
        .render_object_mut()?
        .as_any_mut()
        .downcast_mut::<ModalLayerRenderObject>()?;
    change(object);
    let place = object.place(object.panel.size);
    if place == object.panel.origin {
        return None;
    }
    object.panel.origin = place;
    let layer = element.id();
    let panel = element.children_mut().first_mut()?;
    panel.set_position(place);
    Some((layer, panel.id()))
}

/// The state and content behind a presenter.
trait Source {
    /// The state that asks for the presentation. A tooltip has none.
    fn state(&self) -> Option<&dyn Listenable>;
    fn present(&self, options: &Options) -> Option<Presentation>;
    /// Prepare to present in this pipeline. Returns what to run afterwards.
    fn advance(&self, _: PipelineId, _: &mut Vec<Toast>) -> Option<Action> {
        None
    }
}

struct ToastSource {
    toasts: State<Vec<Toast>>,
    /// The pipeline that shows them.
    owner: Cell<Option<PipelineId>>,
}

impl Source for ToastSource {
    fn state(&self) -> Option<&dyn Listenable> {
        Some(&self.toasts)
    }

    fn present(&self, _: &Options) -> Option<Presentation> {
        Some(Presentation {
            kind: LayerKind::Toasts,
            edge: None,
            role: AccessibilityRole::Group,
            label: String::new(),
            content: toast::stack(&self.toasts, self.owner.get())?,
            cancel: None,
            click_outside: None,
            confirm: None,
            follow: None,
            dimming: Color::CLEAR,
        })
    }

    fn advance(&self, owner: PipelineId, before: &mut Vec<Toast>) -> Option<Action> {
        self.owner.set(Some(owner));
        toast::advance(&self.toasts, before, owner)
    }
}

#[derive(Clone, Default)]
struct Options {
    label: String,
    edge: Option<Edge>,
    interactive_dismiss_disabled: bool,
    on_dismiss: Option<Action>,
}

struct SheetSource<T: Clone + 'static, F> {
    popover: bool,
    state: State<T>,
    content: F,
    absent: fn() -> T,
}

impl<T: Clone + 'static, F: Fn(&State<T>) -> Option<Box<dyn View>>> Source for SheetSource<T, F> {
    fn state(&self) -> Option<&dyn Listenable> {
        Some(&self.state)
    }

    fn present(&self, options: &Options) -> Option<Presentation> {
        let content = (self.content)(&self.state)?;
        let dismiss =
            (!options.interactive_dismiss_disabled).then(|| dismissal(&self.state, self.absent));
        let (kind, edge) = if self.popover {
            let edge = options.edge.unwrap_or(Edge::Bottom);
            (LayerKind::Popover, Some(edge))
        } else {
            (LayerKind::Panel, None)
        };
        Some(Presentation {
            kind,
            edge,
            role: AccessibilityRole::Dialog,
            label: options.label.clone(),
            content,
            cancel: dismiss.clone(),
            click_outside: dismiss,
            confirm: None,
            follow: None,
            dimming: ColorPalette::current().overlay(),
        })
    }
}

struct AlertSource<T: Clone + 'static, F> {
    state: State<T>,
    alert: F,
    absent: fn() -> T,
}

impl<T: Clone + 'static, F: Fn(&State<T>) -> Option<Alert>> Source for AlertSource<T, F> {
    fn state(&self) -> Option<&dyn Listenable> {
        Some(&self.state)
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

/// What holds the content of a modal.
fn panel(content: impl View + Clone) -> Box<dyn View> {
    Box::new(Surface::panel(
        content,
        SurfaceRole::Overlay,
        ElevationRole::Overlay,
    ))
}

struct HelpSource {
    text: String,
}

impl Source for HelpSource {
    fn state(&self) -> Option<&dyn Listenable> {
        None
    }

    fn present(&self, _: &Options) -> Option<Presentation> {
        if self.text.is_empty() {
            return None;
        }
        let size = TextStyle::Caption.font_size();
        // Ask for a width only where a longer text has to wrap.
        let (width, _) = crate::graphics::measure_text_sized(&self.text, size);
        let text = Text::new(self.text.clone())
            .text_style(TextStyle::Caption)
            .line_limit(None)
            .frame_width((width as f32 + 1.0).min(TOOLTIP_WIDTH))
            .content_alignment(Alignment::Leading)
            .padding_insets(EdgeInsets::new(8.0, 5.0, 8.0, 5.0));
        Some(Presentation {
            kind: LayerKind::Tooltip,
            edge: Some(Edge::Bottom),
            role: AccessibilityRole::Group,
            label: String::new(),
            content: Box::new(
                Surface::panel(text, SurfaceRole::Floating, ElevationRole::Floating)
                    .corner_radius(6.0)
                    // The view it explains has the text as its hint.
                    .accessibility_hidden(true),
            ),
            cancel: None,
            click_outside: None,
            confirm: None,
            follow: None,
            dimming: ColorPalette::current().overlay(),
        })
    }
}

fn dismissal<T: Clone + 'static>(state: &State<T>, absent: fn() -> T) -> Action {
    let state = state.clone();
    Rc::new(move || state.set(absent()))
}

/// A view that presents a sheet, an alert or a popover while its state asks for
/// it. Created with [`ViewExt::sheet`], [`ViewExt::sheet_item`],
/// [`ViewExt::alert`], [`ViewExt::alert_item`] and [`ViewExt::popover`].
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
        popover: bool,
        content: impl Fn() -> W + 'static,
    ) -> Self {
        Self::with_source(
            inner,
            SheetSource {
                popover,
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
                popover: false,
                state: item,
                content: move |item: &State<Option<T>>| item.get().map(|item| panel(content(item))),
                absent: || None,
            },
        )
    }

    pub(crate) fn toasts(inner: V, toasts: State<Vec<Toast>>) -> Self {
        let owner = Cell::new(None);
        Self::with_source(inner, ToastSource { toasts, owner })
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

    /// Prefer this side of the presenting view for a popover, instead of the
    /// one below it. The opposite side is used where that has more room.
    pub fn popover_edge(mut self, edge: Edge) -> Self {
        self.options.edge = Some(edge);
        self
    }

    /// Keep a sheet or popover open on Escape and on clicks outside it, so that only its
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
            |view| PresenterRenderObject::new(view.source.clone(), view.options.clone(), None),
            |object, view| {
                object.environment = environment::current();
                object.source = view.source.clone();
                object.options = view.options.clone();
                UpdateResult::NoChange
            },
            |view| vec![Box::new(view.inner.clone())],
        ))
    }

    // The wrapped view subscribes for itself; see `owns_view_state`.
    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.source.state().into_iter().collect()
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A view that explains itself in a tooltip. Created with [`ViewExt::help`].
#[derive(Clone)]
pub struct HelpView<V: View> {
    inner: AccessibilityView<V>,
    source: Rc<HelpSource>,
}

impl<V: View + Clone> HelpView<V> {
    pub(crate) fn new(inner: V, text: String) -> Self {
        Self {
            inner: inner.accessibility_hint(text.clone()),
            source: Rc::new(HelpSource { text }),
        }
    }
}

impl<V: View + Clone> View for HelpView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |view| {
                PresenterRenderObject::new(
                    view.source.clone(),
                    Options::default(),
                    Some(Arc::default()),
                )
            },
            |object, view| {
                object.environment = environment::current();
                object.source = view.source.clone();
                UpdateResult::NoChange
            },
            |view| vec![Box::new(view.inner.clone())],
        ))
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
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
    /// For a tooltip, whether the pointer asks for it.
    hovered: Option<Arc<AtomicBool>>,
    presented: bool,
    /// The toasts that were shown last.
    toasts: Vec<Toast>,
    /// What surrounds the presenting view, and with that the content.
    environment: Values,
    size: Size,
}

impl PresenterRenderObject {
    fn new(source: Rc<dyn Source>, options: Options, hovered: Option<Arc<AtomicBool>>) -> Self {
        Self {
            source,
            options,
            hovered,
            presented: false,
            toasts: Vec::new(),
            environment: environment::current(),
            size: Size::ZERO,
        }
    }

    /// The switch of a tooltip, for whoever follows the pointer.
    pub(crate) fn tooltip(&self) -> Option<&Arc<AtomicBool>> {
        self.hovered.as_ref()
    }

    fn presentation(&self) -> Option<Presentation> {
        self.hovered
            .as_ref()
            .is_none_or(|hovered| hovered.load(Ordering::Relaxed))
            .then(|| self.present())
            .flatten()
    }

    fn present(&self) -> Option<Presentation> {
        let environment = self.environment.clone().for_presentation();
        let _scope = environment.enter();
        let mut presentation = self.source.present(&self.options)?;
        // Always, so that a change around the presenter keeps what is inside.
        presentation.content = Box::new(Transplanted {
            content: presentation.content,
            environment,
        });
        Some(presentation)
    }

    /// Whether the state asks for a modal, which may not be on screen yet.
    pub(crate) fn wants_presentation(&self) -> bool {
        self.presentation().is_some()
    }

    /// Whether a new description of this presenter can change the window.
    pub(crate) fn is_presented(&self) -> bool {
        self.presented
    }

    /// What to show now, and what to run because it just stopped showing.
    pub(crate) fn sync(
        &mut self,
        owner: PipelineId,
    ) -> (Option<Presentation>, impl Iterator<Item = Action> + use<>) {
        let advanced = self.source.advance(owner, &mut self.toasts);
        let presentation = self.presentation();
        let was_presented = core::mem::replace(&mut self.presented, presentation.is_some());
        let dismissed = (was_presented && !self.presented)
            .then(|| self.options.on_dismiss.clone())
            .flatten();
        (presentation, advanced.into_iter().chain(dismissed))
    }
}

impl RenderObject for PresenterRenderObject {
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

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// One full-size layer: the dimming, or a panel placed in it.
#[derive(Clone)]
struct ModalLayer {
    kind: LayerKind,
    edge: Option<Edge>,
    role: AccessibilityRole,
    label: String,
    panel: Option<Box<dyn View>>,
    cancel: Option<Action>,
    click_outside: Option<Action>,
    confirm: Option<Action>,
    follow: Option<Follow>,
    dimming: Option<Color>,
}

impl ModalLayer {
    fn describe(&self, object: &mut ModalLayerRenderObject) {
        object.passive = matches!(self.kind, LayerKind::Tooltip | LayerKind::Dragged);
        object.follow = self.follow;
        object.edge = self.edge;
        object.at_bottom = self.kind == LayerKind::Toasts;
        object.properties = self
            .kind
            .is_modal()
            .then(|| AccessibilityProperties::new(self.role).label(self.label.clone()));
        object.scrim = self.dimming;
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
    /// Lets the pointer through to what is below, panel included.
    passive: bool,
    edge: Option<Edge>,
    /// Rests on the bottom of the window and takes no input beside its panel.
    at_bottom: bool,
    /// Bounds of the presenting view, once it was laid out.
    anchor: Option<Rect>,
    /// The size of that view without the effects around it.
    anchor_size: Size,
    /// Those to place the panel by, which do not change with the size of the
    /// view.
    held: Rect,
    /// The window has another size, so the view has a new place for good.
    places_anew: bool,
    follow: Option<Follow>,
    panel: Rect,
    size: Size,
}

impl ModalLayerRenderObject {
    /// Take the new bounds of the presenting view. The panel goes where the view
    /// goes, but stays in place while the view gets another size, as a field does
    /// when a value is chosen in the panel.
    fn follow_anchor(&mut self, new: Rect, new_size: Size) {
        let old = self.anchor.replace(new);
        let old_size = core::mem::replace(&mut self.anchor_size, new_size);
        let places_anew = core::mem::take(&mut self.places_anew);
        let Some(old) = old.filter(|_| !places_anew) else {
            self.held = new;
            return;
        };
        let is_beside = matches!(self.edge, Some(Edge::Leading | Edge::Trailing));
        // The start and the length of what to hold in one direction.
        let follow = |held: (f32, f32), old: (f32, f32), new: (f32, f32), same, faces: bool| {
            let is_away = held.0 > new.0 + new.1 || held.0 + held.1 < new.0;
            if held.1 <= 0.0 || old.1 <= 0.0 {
                // An effect had made it vanish.
                new
            } else if same {
                // It was moved, or scaled together with what is around it.
                let scale = new.1 / old.1;
                (new.0 + (held.0 - old.0) * scale, held.1 * scale)
            } else if is_away {
                new
            } else if faces {
                // A larger view must not get below the panel.
                let start = held.0.min(new.0);
                (start, (held.0 + held.1).max(new.0 + new.1) - start)
            } else {
                held
            }
        };
        let across = |rect: Rect| (rect.left(), rect.size.width);
        let down = |rect: Rect| (rect.top(), rect.size.height);
        let same = old_size.width == new_size.width;
        let (left, width) = follow(across(self.held), across(old), across(new), same, is_beside);
        let same = old_size.height == new_size.height;
        let (top, height) = follow(down(self.held), down(old), down(new), same, !is_beside);
        self.held = Rect::from_xywh(left, top, width, height);
    }

    fn place(&self, panel: Size) -> Point {
        // Whole pixels keep the text in the panel sharp.
        let within = |at: f32, extent: f32, panel: f32, margin: f32| {
            libm::roundf(at.min(extent - panel - margin).max(margin))
        };
        if let Some(Follow { at, grab, home }) = self.follow {
            let grab = grab.unwrap_or(Point::new(panel.width / 2.0, panel.height / 2.0));
            // Not kept inside the window: it stays with the pointer.
            return Point::new(
                home.x + libm::roundf(at.x - grab.x - home.x),
                home.y + libm::roundf(at.y - grab.y - home.y),
            );
        }
        if self.at_bottom {
            return Point::new(
                libm::floorf((self.size.width - panel.width) / 2.0).max(0.0),
                libm::floorf(self.size.height - panel.height - MARGIN).max(0.0),
            );
        }
        let (Some(edge), true) = (self.edge, self.anchor.is_some()) else {
            return Point::new(
                libm::floorf((self.size.width - panel.width) / 2.0).max(0.0),
                libm::floorf((self.size.height - panel.height) / 2.0).max(0.0),
            );
        };
        let anchor = self.held;
        // Before the anchor, after it, or on the other side with more room.
        let beside = |after: bool, start: f32, end: f32, extent: f32, panel: f32| {
            let needed = panel + ANCHOR_GAP + ANCHOR_MARGIN;
            let (room_before, room_after) = (start, extent - end);
            let (wanted, other) = if after {
                (room_after, room_before)
            } else {
                (room_before, room_after)
            };
            if after == (wanted >= needed || wanted >= other) {
                end + ANCHOR_GAP
            } else {
                start - ANCHOR_GAP - panel
            }
        };
        let (width, height) = (self.size.width, self.size.height);
        let center = anchor.center();
        let (x, y) = match edge {
            Edge::Top | Edge::Bottom => (
                center.x - panel.width / 2.0,
                beside(
                    edge == Edge::Bottom,
                    anchor.top(),
                    anchor.bottom(),
                    height,
                    panel.height,
                ),
            ),
            Edge::Leading | Edge::Trailing => (
                beside(
                    edge == Edge::Trailing,
                    anchor.left(),
                    anchor.right(),
                    width,
                    panel.width,
                ),
                center.y - panel.height / 2.0,
            ),
        };
        Point::new(
            within(x, width, panel.width, ANCHOR_MARGIN),
            within(y, height, panel.height, ANCHOR_MARGIN),
        )
    }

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

    fn is_outside(&self, x: f32, y: f32) -> bool {
        !self.panel.contains(Point::new(x, y))
    }

    fn clicked_outside(&self) -> bool {
        if let Some(action) = self.click_outside.clone() {
            action();
        }
        self.click_outside.is_some()
    }
}

impl RenderObject for ModalLayerRenderObject {
    fn accessibility(&self) -> Option<AccessibilityInfo> {
        self.properties.clone().map(|properties| AccessibilityInfo {
            visible: Some(self.panel),
            ..properties.into()
        })
    }

    fn allows_hit_testing(&self) -> bool {
        !self.passive
    }

    // Take the pointer everywhere, so nothing below the modal sees it.
    fn hit_test(&self, point: Point) -> bool {
        if self.at_bottom {
            return self.panel.contains(point);
        }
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
        let before = self.size;
        let size = self.layout(constraints);
        self.places_anew |= size != before;
        if let Some(panel) = children.first_mut() {
            let margin = if self.follow.is_some() {
                0.0
            } else if self.edge.is_some() {
                ANCHOR_MARGIN
            } else {
                MARGIN
            };
            let offered = LayoutConstraints::loose(
                (size.width - 2.0 * margin).max(0.0),
                (size.height - 2.0 * margin).max(0.0),
            );
            let panel_size = panel.layout(offered);
            let origin = self.place(panel_size);
            panel.set_position(origin);
            self.panel = Rect::new(origin, panel_size);
        }
        size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
        if let Some(color) = self.scrim {
            ctx.fill_rect(Rect::new(origin, self.size), color);
        }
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
            kind: LayerKind::Panel,
            edge: None,
            role: AccessibilityRole::Alert,
            label: self.title.clone(),
            cancel: choose(self.cancel_index()),
            confirm: choose(default),
            click_outside: None,
            follow: None,
            dimming: ColorPalette::current().overlay(),
            content: panel(self.body(default, &dismiss)),
        }
    }

    fn body(&self, default: Option<usize>, dismiss: &Action) -> impl View + Clone + use<> {
        let width = ALERT_WIDTH - 2.0 * ALERT_PADDING;
        let half = (width - ALERT_BUTTON_GAP) / 2.0;
        let mut order: Vec<usize> = (0..self.buttons.len()).collect();
        let is_cancel = |index: &usize| self.buttons[*index].role == ButtonRole::Cancel;

        let button = |index: usize, width: f32| -> Box<dyn View> {
            let choice = &self.buttons[index];
            let chosen = choice.chosen(dismiss);
            let mut button = Button::new(choice.label.clone())
                .on_click(move || chosen())
                .ignoring_styles();
            if choice.role == ButtonRole::Destructive {
                button = button
                    .background_color(SystemColor::Error)
                    .border_color(SystemColor::Error)
                    .text_color(Color::WHITE);
            } else if default == Some(index) {
                button = button
                    .background_color(SystemColor::Primary)
                    .border_color(SystemColor::Primary)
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
            Text::new(self.title.clone())
                .text_style(TextStyle::Headline)
                .line_limit(None),
        )];
        if !self.message.is_empty() {
            text.push(Box::new(
                Text::new(self.message.clone())
                    .tone(TextTone::Secondary)
                    .line_limit(None),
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
