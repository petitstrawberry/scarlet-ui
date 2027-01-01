//! Values that views give to the views around them, such as where they are.
//!
//! What reads such values is brought up to date in a phase after the layout, as
//! scrolling and animations move views without a layout.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::any::{Any, TypeId};
use core::ops::Range;

use crate::after_update::after_update;
use crate::element::{
    Element, ElementId, LayoutConstraints, LayoutState, RenderElement, ScrollAnchor, Space,
    UpdateResult, update_child,
};
use crate::environment::Values;
use crate::geometry::{EdgeInsets, GeometryProxy, Point, Rect, Size};
use crate::pipeline::MountContext;
use crate::state::Listenable;
use crate::view::View;
use crate::views::{AnyView, text_places};
use crate::views::modifiers::{Observer, Observes};
use crate::views::selection_mark::MarkRenderObject;

#[cfg(test)]
#[path = "preference_tests.rs"]
mod tests;

/// Names a value that views give to the views around them.
///
/// ```
/// use scarlet_ui_core::prelude::*;
///
/// /// The rows of a list, with where they are.
/// struct Rows;
///
/// impl PreferenceKey for Rows {
///     type Value = Vec<(u64, Rect)>;
///
///     fn default_value() -> Self::Value {
///         Vec::new()
///     }
///
///     fn reduce(all: &mut Self::Value, next: Self::Value) {
///         all.extend(next);
///     }
/// }
/// ```
///
/// Both functions, and the closures that make values, can run in every frame in
/// which something moves. They must have no effects.
pub trait PreferenceKey: 'static {
    type Value: Clone + PartialEq + 'static;

    /// The value where no view gives one.
    fn default_value() -> Self::Value;

    /// Add the value of the next view, in the order in which views are written.
    /// The first value is taken as it is, without the default.
    fn reduce(value: &mut Self::Value, next: Self::Value);
}

/// A rectangle that belongs to a view, for
/// [`ViewExt::anchor_preference`](crate::ViewExt::anchor_preference).
///
/// Nothing is given where there is none, such as the caret of a field without
/// the focus.
#[derive(Clone)]
pub struct Anchor(Source);

#[derive(Clone)]
enum Source {
    Bounds,
    Rect(Rc<dyn Fn(Size) -> Rect>),
    Caret,
    Text(Range<usize>),
}

impl Anchor {
    /// The bounds of the view.
    pub const fn bounds() -> Self {
        Self(Source::Bounds)
    }

    /// A rectangle in the coordinates of the view, made from its size.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// // The lower edge, two pixels high.
    /// let edge = Anchor::rect(|size| {
    ///     Rect::from_xywh(0.0, size.height - 2.0, size.width, 2.0)
    /// });
    /// ```
    pub fn rect(rect: impl Fn(Size) -> Rect + 'static) -> Self {
        Self(Source::Rect(Rc::new(rect)))
    }

    /// The caret of the text input that has the focus: the view itself, or one
    /// inside it.
    ///
    /// It can be outside of the view if the text is scrolled.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// /// Where the caret is, for a list of suggestions below it.
    /// struct Caret;
    ///
    /// impl PreferenceKey for Caret {
    ///     type Value = Option<Rect>;
    ///
    ///     fn default_value() -> Option<Rect> {
    ///         None
    ///     }
    ///
    ///     fn reduce(caret: &mut Option<Rect>, next: Option<Rect>) {
    ///         *caret = caret.or(next);
    ///     }
    /// }
    ///
    /// let editor = TextField::new(State::new(String::new()))
    ///     .anchor_preference::<Caret>(Anchor::caret(), Some)
    ///     .overlay_preference::<Caret, _>(|caret, _| {
    ///         caret.map(|caret| Text::new("ScarletUI").offset(caret.left(), caret.bottom()))
    ///     });
    /// ```
    pub const fn caret() -> Self {
        Self(Source::Caret)
    }

    /// Some bytes of a text: of the view itself, or of the first `Text`,
    /// `RichText`, `TextField` or `TextView` inside it.
    ///
    /// If they are on several lines, this is the rectangle around all of them.
    /// An empty range gives a place without width. What is behind the end of
    /// the text counts as the end. The rectangle can be outside of the view if
    /// the text is scrolled.
    ///
    /// ```
    /// use scarlet_ui_core::prelude::*;
    ///
    /// let text = "Read the manual first";
    /// let start = text.find("manual").unwrap();
    /// let word = Anchor::text(start..start + "manual".len());
    /// ```
    pub const fn text(bytes: Range<usize>) -> Self {
        Self(Source::Text(bytes))
    }

    /// Where this is for the reader, if there is such a place in `element`.
    fn of(&self, element: &dyn Element, space: Space) -> Option<Rect> {
        let size = element.bounds().size;
        let rect = match &self.0 {
            Source::Bounds => Rect::new(Point::ZERO, size),
            Source::Rect(rect) => rect(size),
            Source::Caret => return text_places::caret(element, space),
            Source::Text(bytes) => return text_places::text(element, space, bytes),
        };
        Some(space.rect_to_window(rect))
    }
}

/// A view that gives a value to the views around it. Made by
/// [`ViewExt::preference`](crate::ViewExt::preference).
pub struct Preference<V: View, K: PreferenceKey> {
    inner: V,
    value: K::Value,
}

impl<V: View, K: PreferenceKey> Preference<V, K> {
    pub(crate) fn new(inner: V, value: K::Value) -> Self {
        Self { inner, value }
    }
}

impl<V: View + Clone, K: PreferenceKey> Clone for Preference<V, K> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            value: self.value.clone(),
        }
    }
}

impl<V: View + Clone, K: PreferenceKey> View for Preference<V, K> {
    fn create_element(&self) -> Box<dyn Element> {
        fn given<V: View, K: PreferenceKey>(view: &Preference<V, K>) -> Given {
            let value = view.value.clone();
            Given {
                key: TypeId::of::<K>(),
                replaces: true,
                add: Rc::new(move |all, _, _| add::<K>(all, value.clone())),
            }
        }
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| Observer::new(given(view)),
            |object, view| {
                // The phase after the layout compares the values.
                object.observes = given(view);
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        previous
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|previous| {
                self.value == previous.value && self.inner.is_unchanged_from(&previous.inner)
            })
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A view that tells the views around it where it is. Made by
/// [`ViewExt::anchor_preference`](crate::ViewExt::anchor_preference).
pub struct AnchorPreference<V: View, K: PreferenceKey> {
    inner: V,
    anchor: Anchor,
    value: Rc<dyn Fn(Rect) -> K::Value>,
}

impl<V: View, K: PreferenceKey> AnchorPreference<V, K> {
    pub(crate) fn new(
        inner: V,
        anchor: Anchor,
        value: impl Fn(Rect) -> K::Value + 'static,
    ) -> Self {
        Self {
            inner,
            anchor,
            value: Rc::new(value),
        }
    }
}

impl<V: View + Clone, K: PreferenceKey> Clone for AnchorPreference<V, K> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            anchor: self.anchor.clone(),
            value: self.value.clone(),
        }
    }
}

impl<V: View + Clone, K: PreferenceKey> View for AnchorPreference<V, K> {
    fn create_element(&self) -> Box<dyn Element> {
        fn given<V: View, K: PreferenceKey>(view: &AnchorPreference<V, K>) -> Given {
            let (anchor, value) = (view.anchor.clone(), view.value.clone());
            Given {
                key: TypeId::of::<K>(),
                replaces: false,
                add: Rc::new(move |all, element, space| {
                    if let Some(rect) = anchor.of(element, space) {
                        add::<K>(all, value(rect));
                    }
                }),
            }
        }
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| Observer::new(given(view)),
            |object, view| {
                object.observes = given(view);
                UpdateResult::NoChange
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// What a view gives. One type for all keys, so that it is found without
/// knowing the view.
pub(crate) struct Given {
    key: TypeId,
    /// Whether values from inside the view do not count.
    replaces: bool,
    /// Adds to an `Option<K::Value>`, for the element of this view. The
    /// space is its own, with the reader as the window.
    #[allow(clippy::type_complexity)]
    add: Rc<dyn Fn(&mut dyn Any, &dyn Element, Space)>,
}

impl Observes for Given {}

fn add<K: PreferenceKey>(all: &mut dyn Any, next: K::Value) {
    if let Some(all) = all.downcast_mut::<Option<K::Value>>() {
        match all {
            Some(all) => K::reduce(all, next),
            None => *all = Some(next),
        }
    }
}

/// Whether this render object is that of a view that gives values.
pub(crate) fn gives_preference(object: &dyn Any) -> bool {
    object.is::<Observer<Given>>()
}

fn given_by(element: &dyn Element) -> Option<&Given> {
    let object = element.render_object()?.as_any();
    Some(&object.downcast_ref::<Observer<Given>>()?.observes)
}

fn collect(element: &dyn Element, around: Space, key: TypeId, all: &mut dyn Any) {
    if !element.holds_preference_writers() || element.is_leaving() || !element.occupies_layout() {
        return;
    }
    count_visit();
    let space = around.enter(element);
    if let Some(given) = given_by(element).filter(|given| given.key == key) {
        let _environment = element.environment().map(|environment| environment.enter());
        (given.add)(all, element, space);
        if given.replaces {
            return;
        }
    }
    let around = space.children_of(element);
    for child in element.children() {
        collect(child.as_ref(), around, key, all);
    }
}

/// Counts the elements that the phase after the layout looks at, for tests.
#[inline]
pub(crate) fn count_visit() {
    #[cfg(test)]
    tests::VISITS.with(|visits| visits.set(visits.get() + 1));
}

/// What the phase after the layout did.
#[doc(hidden)]
#[derive(Default)]
pub struct ResolvePreferences {
    /// What was laid out, and whether the same elements are still in it.
    pub(crate) laid_out: Vec<(ElementId, bool)>,
}

/// A view that reads what the views in it give. Made by
/// [`ViewExt::overlay_preference`](crate::ViewExt::overlay_preference) and the
/// methods like it.
#[derive(Clone)]
pub struct PreferenceReader<V: View> {
    inner: V,
    reading: Reading,
}

#[derive(Clone)]
struct Reading {
    key: TypeId,
    /// Puts the value of the content in place of the last one. Returns whether
    /// it is another one.
    read: fn(&dyn Element, &mut Option<Box<dyn Any>>) -> bool,
    then: Then,
}

type Describe = Rc<dyn Fn(&dyn Any, GeometryProxy) -> Option<Shown>>;

/// What is shown with the content of a reader. It can be anywhere, so all of it
/// is painted again where it changes, and not only its bounds.
#[derive(Clone)]
struct Shown(AnyView);

struct Everywhere;

impl Observes for Everywhere {
    fn reaches_outside(&self) -> bool {
        true
    }
}

impl View for Shown {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |_| Observer::new(Everywhere),
            |_, _| UpdateResult::NoChange,
            |view| &view.0,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.0.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
enum Then {
    ShowAbove(Describe),
    ShowBelow(Describe),
    Tell(Rc<dyn Fn(&dyn Any)>),
    /// Give it to the selection mark that the content is.
    Place,
}

impl Reading {
    fn new<K: PreferenceKey>(then: Then) -> Self {
        Self {
            key: TypeId::of::<K>(),
            read: |content, last| {
                let mut value: Option<K::Value> = None;
                collect(content, Space::WINDOW, TypeId::of::<K>(), &mut value);
                let value = value.unwrap_or_else(K::default_value);
                match last.as_mut().and_then(|last| last.downcast_mut()) {
                    Some(last) if *last == value => return false,
                    Some(last) => *last = value,
                    None => *last = Some(Box::new(value)),
                }
                true
            },
            then,
        }
    }

    /// Whether a reader of `other` can go on with this.
    fn continues(&self, other: &Self) -> bool {
        self.key == other.key
            && core::mem::discriminant(&self.then) == core::mem::discriminant(&other.then)
    }
}

impl<V: View> PreferenceReader<V> {
    pub(crate) fn showing<K: PreferenceKey, W: View>(
        inner: V,
        content: impl Fn(&K::Value, GeometryProxy) -> W + 'static,
        is_below: bool,
    ) -> Self {
        let describe: Describe = Rc::new(move |value, geometry| {
            let view = content(value.downcast_ref()?, geometry);
            Some(Shown(AnyView::new(view)))
        });
        let then = match is_below {
            true => Then::ShowBelow(describe),
            false => Then::ShowAbove(describe),
        };
        Self {
            inner,
            reading: Reading::new::<K>(then),
        }
    }

    /// For a selection mark, which draws itself where the items in it are.
    pub(crate) fn placing<K: PreferenceKey>(inner: V) -> Self {
        Self {
            inner,
            reading: Reading::new::<K>(Then::Place),
        }
    }

    pub(crate) fn telling<K: PreferenceKey>(
        inner: V,
        action: impl Fn(&K::Value) + 'static,
    ) -> Self {
        let action = Rc::new(action);
        let tell = move |value: &dyn Any| {
            if let Some(value) = value.downcast_ref::<K::Value>().cloned() {
                let action = action.clone();
                after_update(Box::new(move || action(&value)));
            }
        };
        Self {
            inner,
            reading: Reading::new::<K>(Then::Tell(Rc::new(tell))),
        }
    }
}

impl<V: View + Clone> View for PreferenceReader<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(PreferenceReaderElement {
            id: ElementId::generate(),
            parts: |view| {
                let view = view.as_any().downcast_ref::<Self>()?;
                Some((&view.inner, &view.reading))
            },
            reading: self.reading.clone(),
            children: alloc::vec![self.inner.create_element()],
            content: 0,
            value: None,
            shown_in: None,
            placed: false,
            layout_state: LayoutState::new(),
            environment: crate::environment::current(),
            safe_area_insets: EdgeInsets::ZERO,
            position: Point::ZERO,
            size: Size::ZERO,
            mount_context: None,
        })
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }

    fn content_consumes_safe_area(&self) -> bool {
        self.inner.content_consumes_safe_area()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The view that an element with something above or below it is about. It alone
/// takes part in the layout around, so what is shown with it must not count.
pub(crate) fn content_of(element: &dyn Element) -> Option<&dyn Element> {
    let reader = element.as_any().downcast_ref::<PreferenceReaderElement>()?;
    Some(reader.content())
}

type Parts = fn(&dyn View) -> Option<(&dyn View, &Reading)>;

struct PreferenceReaderElement {
    id: ElementId,
    /// The content and the closure of a view of the type that this shows.
    parts: Parts,
    reading: Reading,
    /// The content, and what is shown with it in the order of drawing.
    children: Vec<Box<dyn Element>>,
    /// Which of the children is the content.
    content: usize,
    /// What the content gave last.
    value: Option<Box<dyn Any>>,
    /// The geometry that the shown view was made for, unless it is out of date.
    shown_in: Option<GeometryProxy>,
    placed: bool,
    layout_state: LayoutState,
    /// What surrounds the shown view, which is described after the layout.
    environment: Values,
    safe_area_insets: EdgeInsets,
    position: Point,
    size: Size,
    mount_context: Option<MountContext>,
}

impl PreferenceReaderElement {
    fn content(&self) -> &dyn Element {
        self.children[self.content].as_ref()
    }

    fn content_mut(&mut self) -> &mut dyn Element {
        self.children[self.content].as_mut()
    }

    fn shown_mut(&mut self) -> Option<&mut Box<dyn Element>> {
        let content = self.content;
        let mut children = self.children.iter_mut().enumerate();
        children.find_map(|(index, child)| (index != content).then_some(child))
    }

    /// Tell the selection mark where its items are, for this frame.
    fn place_mark(&mut self) {
        let Some(value) = self.value.as_deref() else {
            return;
        };
        let content = self.children[self.content].as_mut();
        let id = content.id();
        let object = content.render_object_mut();
        let object = object.map(|object| object.as_any_mut());
        if let Some(mark) = object.and_then(|object| object.downcast_mut::<MarkRenderObject>()) {
            mark.place(value);
            if let Some(context) = self.mount_context {
                crate::pipeline::mark_element_needs_self_paint(context.pipeline_id(), id);
            }
        }
    }

    fn lay_out_shown(&mut self, reuse: bool) {
        let (insets, size) = (self.safe_area_insets, self.size);
        if let Some(shown) = self.shown_mut() {
            shown.set_safe_area_insets(insets);
            shown.set_layout_reuse(reuse);
            shown.begin_layout();
            shown.layout(LayoutConstraints::loose(size.width, size.height));
            shown.set_position(Point::ZERO);
        }
    }

    /// Describe the shown view for the present value, and lay out what that
    /// changed. Returns whether there was anything to lay out.
    fn show(&mut self, geometry: GeometryProxy, result: &mut ResolvePreferences) -> bool {
        let is_below = matches!(self.reading.then, Then::ShowBelow(_));
        let (Then::ShowAbove(describe) | Then::ShowBelow(describe)) = &self.reading.then else {
            return false;
        };
        let describe = describe.clone();
        let scope = self.environment.enter();
        let view = (self.value.as_deref()).and_then(|value| describe(value, geometry));
        let Some(view) = view else {
            return false;
        };
        self.shown_in = Some(geometry);
        let index = if is_below { 0 } else { 1 };
        let mut shown = (self.children.len() > 1).then(|| self.children.remove(index));
        let before = shown.as_ref().map(|shown| shown.id());
        let updated = update_child(&mut shown, Some(&view), self.mount_context);
        drop(scope);
        let Some(mut shown) = shown else {
            return false;
        };
        let is_same = before == Some(shown.id());
        // Mounted elements that changed say so in the queue only.
        let changed = match self.mount_context {
            Some(context) => {
                let owner = context.pipeline_id();
                crate::pipeline::take_layout_requests(owner, shown.as_mut()) || !is_same
            }
            None => matches!(updated, UpdateResult::Updated),
        };
        let id = shown.id();
        self.children.insert(index, shown);
        self.content = usize::from(is_below);
        if changed {
            self.lay_out_shown(self.mount_context.is_some());
            result
                .laid_out
                .push((if is_same { id } else { self.id }, is_same));
        }
        if let Some(context) = self.mount_context {
            // An animation scope in what is shown can have asked for one.
            crate::animation::clear_layout_animation(context.pipeline_id());
        }
        changed
    }
}

impl crate::element::Sealed for PreferenceReaderElement {}

impl Element for PreferenceReaderElement {
    fn id(&self) -> ElementId {
        self.id
    }

    fn type_name(&self) -> &str {
        "PreferenceReader"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn children(&self) -> &[Box<dyn Element>] {
        &self.children
    }

    fn children_mut(&mut self) -> &mut [Box<dyn Element>] {
        &mut self.children
    }

    fn resolve_preferences(&mut self, result: &mut ResolvePreferences) -> bool {
        count_visit();
        if self.is_leaving() {
            return false;
        }
        // Readers in the content come first, so that what this one collects is
        // final. It does not collect from what it shows itself.
        let mut changed = self.content_mut().resolve_preferences(result);
        let read = self.reading.read;
        let content = self.children[self.content].as_ref();
        let is_new = read(content, &mut self.value);
        let geometry = GeometryProxy::with_safe_area(self.size, self.safe_area_insets);
        if let Then::Tell(tell) = &self.reading.then {
            if let Some(value) = self.value.as_deref().filter(|_| is_new) {
                tell(value);
            }
        } else if matches!(self.reading.then, Then::Place) {
            // A new description can have put another mark in its place.
            if is_new || self.shown_in != Some(geometry) {
                self.shown_in = Some(geometry);
                self.place_mark();
            }
        } else if is_new || self.shown_in != Some(geometry) {
            changed |= self.show(geometry, result);
        }
        // Those in what is shown come last, as they need its new content.
        if let Some(shown) = self.shown_mut() {
            changed |= shown.resolve_preferences(result);
        }
        if changed {
            self.invalidate_layout();
        }
        changed
    }

    fn holds_preference_readers(&self) -> bool {
        true
    }

    fn holds_preference_writers(&self) -> bool {
        (self.children.iter()).any(|child| child.holds_preference_writers())
    }

    fn occupies_layout(&self) -> bool {
        self.content().occupies_layout()
    }

    fn has_layout_position(&self) -> bool {
        self.placed
    }

    fn is_leaving(&self) -> bool {
        self.content().is_leaving()
    }

    fn removal_finished(&self) -> bool {
        self.content().removal_finished()
    }

    fn begin_insertion(&mut self) {
        self.content_mut().begin_insertion();
    }

    fn begin_removal(&mut self) -> bool {
        self.content_mut().begin_removal()
    }

    fn cancel_removal(&mut self) {
        self.content_mut().cancel_removal();
    }

    fn follows(&self, view: &dyn View) -> bool {
        (self.parts)(view).is_some_and(|(content, _)| self.content().follows(content))
    }

    fn update(&mut self, new_view: &dyn View) -> UpdateResult {
        let Some((view, reading)) = (self.parts)(new_view) else {
            return UpdateResult::Replaced;
        };
        if !reading.continues(&self.reading) {
            return UpdateResult::Replaced;
        }
        self.reading = reading.clone();
        self.environment = crate::environment::current();
        // The new closure can show something else for the same value. The phase
        // after the layout calls it.
        self.shown_in = None;
        let mut content = Some(self.children.remove(self.content));
        let result = update_child(&mut content, Some(view), self.mount_context);
        self.children
            .splice(self.content..self.content, content.into_iter());
        if matches!(result, UpdateResult::Updated) {
            self.invalidate_layout();
        }
        result
    }

    fn rebuild(&mut self) -> UpdateResult {
        UpdateResult::NoChange
    }

    fn mount(&mut self, ctx: &MountContext) {
        if self.mount_context.replace(*ctx).is_none() {
            crate::pipeline::add_preference_reader(ctx.pipeline_id());
        }
        for child in &mut self.children {
            child.mount(ctx);
        }
    }

    fn unmount(&mut self) {
        for child in &mut self.children {
            child.unmount();
        }
        if let Some(context) = self.mount_context.take() {
            crate::pipeline::remove_preference_reader(context.pipeline_id());
        }
    }

    fn set_safe_area_insets(&mut self, insets: EdgeInsets) {
        if self.safe_area_insets != insets {
            self.layout_state.invalidate();
        }
        self.safe_area_insets = insets;
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.placed = true;
        self.layout_state.offer(constraints);
        if self.keeps_layout(constraints) {
            return self.size;
        }
        self.layout_state.start(constraints);
        let insets = self.safe_area_insets;
        let reuse = self.layout_state.reports_changes();
        let content = self.content_mut();
        content.set_safe_area_insets(insets);
        content.set_layout_reuse(reuse);
        content.begin_layout();
        let size = content.layout(constraints);
        content.set_position(Point::ZERO);
        self.size = size;
        self.lay_out_shown(reuse);
        if self.children.iter().all(|c| c.layout_pass().is_some()) {
            let is_plain = self.children.iter().all(|c| c.has_plain_layout());
            self.layout_state.finish(is_plain);
        }
        self.size
    }

    fn begin_layout(&mut self) {
        self.layout_state.begin();
    }

    fn set_layout_reuse(&mut self, reuse: bool) {
        self.layout_state
            .set_reports_changes(reuse && self.mount_context.is_some());
    }

    fn invalidate_layout(&mut self) {
        self.layout_state.invalidate();
    }

    fn keeps_layout(&mut self, constraints: LayoutConstraints) -> bool {
        let Some(last) = self.layout_state.reusable() else {
            return false;
        };
        let same = last == constraints || self.content_mut().keeps_layout(constraints);
        if same {
            self.layout_state.keep(constraints);
        }
        same
    }

    fn layout_pass(&self) -> Option<u32> {
        self.layout_state.valid_pass()
    }

    fn has_plain_layout(&self) -> bool {
        self.layout_state.is_plain()
    }

    fn keeps_hits_inside(&self) -> bool {
        self.layout_state
            .keeps_hits_inside(self.size, &self.children)
    }

    fn reported_pass(&self) -> Option<u32> {
        self.layout_state.reported_pass()
    }

    fn was_offered_repeatedly(&self) -> bool {
        self.layout_state.was_offered_repeatedly()
    }

    fn relayout_child(&mut self, index: usize) -> Option<bool> {
        if index != self.content {
            // Nothing depends on the size of what is shown.
            self.lay_out_shown(true);
            return Some(true);
        }
        let constraints = self.layout_state.constraints?;
        Some(self.content_mut().layout(constraints) == self.size)
    }

    fn last_layout_constraints(&self) -> Option<LayoutConstraints> {
        self.layout_state.constraints
    }

    fn set_last_layout_constraints(&mut self, constraints: LayoutConstraints) {
        self.layout_state.constraints = Some(constraints);
    }

    fn position(&self) -> Point {
        self.position
    }

    fn set_position(&mut self, position: Point) {
        self.position = position;
    }

    fn has_scroll_dependencies(&self) -> bool {
        (self.children.iter()).any(|child| child.has_scroll_dependencies())
    }

    fn holds_select(&self) -> bool {
        self.children.iter().any(|child| child.holds_select())
    }

    fn takes_viewport_hint(&self) -> bool {
        (self.children.iter()).any(|child| child.takes_viewport_hint())
    }

    fn set_viewport_hint(&mut self, viewport: Rect) -> bool {
        // All children are at the origin.
        (self.children.iter_mut()).fold(false, |changed, child| {
            child.set_viewport_hint(viewport) || changed
        })
    }

    // Scrolling stays with the content. What is shown moves only after it.
    fn scroll_anchor(&self, viewport: Rect) -> Option<ScrollAnchor> {
        self.content().scroll_anchor(viewport)
    }

    fn scroll_anchor_within(&self, viewport: Rect) -> Option<(ElementId, ScrollAnchor)> {
        let Some(key) = self.content().view_key().cloned() else {
            return self.content().scroll_anchor_within(viewport);
        };
        let position = Point::ZERO;
        Some((self.id, ScrollAnchor { key, position }))
    }

    fn bounds(&self) -> Rect {
        Rect::new(self.position, self.size)
    }

    // Only the children take input.
    fn hit_test(&self, _point: Point) -> bool {
        false
    }

    fn flex_factor(&self) -> u32 {
        self.content().flex_factor()
    }

    fn hugs_content(&self) -> (bool, bool) {
        self.content().hugs_content()
    }

    fn fill_width(&self) -> bool {
        self.content().fill_width()
    }

    fn fill_height(&self) -> bool {
        self.content().fill_height()
    }
}
