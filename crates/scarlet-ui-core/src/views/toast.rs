//! Short messages at the bottom of a window that go away by themselves.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use core::time::Duration;

use super::controls::{Control, ControlView, Interaction, draw_label, fitting, label_width};
use super::modifiers::AccessibilityChildren;
use super::{ElevationRole, HStack, Surface, SurfaceRole, Text, VStack, style};
use crate::accessibility::{
    AccessibilityActions, AccessibilityInfo, AccessibilityLive, AccessibilityProperties,
    AccessibilityRole,
};
use crate::animation::{Animation, Transition};
use crate::color::{Color, ColorPalette};
use crate::element::{Element, LayoutConstraints};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::os::Mutex;
use crate::pipeline::PipelineId;
use crate::renderer::PaintContext;
use crate::schedule::TimerHandle;
use crate::state::State;
use crate::view::{View, ViewExt};

const SHOWN: Duration = Duration::from_secs(4);
const SHOWN_WITH_ACTION: Duration = Duration::from_secs(8);
/// How long a toast stays after the pointer has left it.
const AFTER_HOVER: Duration = Duration::from_secs(2);
const TEXT_WIDTH: f32 = 340.0;
const FONT_SIZE: f32 = 14.0;
const MARK: f32 = 18.0;
const APPEAR: Animation = Animation::ease_out(Duration::from_millis(200));

/// What a [`Toast`] means, which its mark shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToastTone {
    /// No mark.
    #[default]
    Neutral,
    Success,
    Warning,
    /// Announced at once by assistive technology.
    Error,
}

/// A short message that needs no answer. Put it into the list given to
/// [`ViewExt::toasts`] to show it. Once it has left the list, a clone that was
/// kept can be shown again.
#[derive(Clone)]
pub struct Toast {
    text: String,
    tone: ToastTone,
    action: Option<(String, Rc<dyn Fn()>)>,
    duration: Option<Duration>,
    run: Arc<Run>,
}

/// One showing of a toast, which its clones share.
struct Run {
    id: u64,
    timer: Mutex<Option<TimerHandle>>,
    /// Whether its time is over.
    is_over: AtomicBool,
    is_hovered: AtomicBool,
}

impl Run {
    /// Let the time run, unless it does already.
    fn start(self: &Arc<Self>, duration: Duration, owner: PipelineId) {
        let mut timer = self.timer.lock();
        if timer.is_some() || self.is_over.load(Ordering::Relaxed) {
            return;
        }
        let run = Arc::downgrade(self);
        *timer = Some(crate::schedule::after(duration, move || {
            let Some(run) = run.upgrade() else {
                return;
            };
            run.is_over.store(true, Ordering::Relaxed);
            if !run.is_hovered.load(Ordering::Relaxed) {
                crate::pipeline::mark_presentations_changed(owner);
            }
        }));
    }

    fn set_hovered(self: &Arc<Self>, hovered: bool, owner: Option<PipelineId>) {
        self.is_hovered.store(hovered, Ordering::Relaxed);
        if !hovered
            && let Some(owner) = owner
            && self.is_over.swap(false, Ordering::Relaxed)
        {
            *self.timer.lock() = None;
            self.start(AFTER_HOVER, owner);
        }
    }

    /// Have the next showing start anew, as a toast can be kept for another one.
    fn reset(&self) {
        *self.timer.lock() = None;
        self.is_over.store(false, Ordering::Relaxed);
        self.is_hovered.store(false, Ordering::Relaxed);
    }

    fn is_done(&self) -> bool {
        self.is_over.load(Ordering::Relaxed) && !self.is_hovered.load(Ordering::Relaxed)
    }
}

impl Toast {
    pub fn new(text: impl Into<String>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            text: text.into(),
            tone: ToastTone::Neutral,
            action: None,
            duration: None,
            run: Arc::new(Run {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                timer: Mutex::new(None),
                is_over: AtomicBool::new(false),
                is_hovered: AtomicBool::new(false),
            }),
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self::new(text).tone(ToastTone::Success)
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self::new(text).tone(ToastTone::Warning)
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::new(text).tone(ToastTone::Error)
    }

    pub fn tone(mut self, tone: ToastTone) -> Self {
        self.tone = tone;
        self
    }

    /// Offer something to do, such as "Undo", which also closes the toast. It
    /// should be possible elsewhere, too, as the toast goes away.
    pub fn action(mut self, label: impl Into<String>, action: impl Fn() + 'static) -> Self {
        self.action = Some((label.into(), Rc::new(action)));
        self
    }

    /// How long to show it, instead of 4 seconds, or 8 with an action. With
    /// [`Duration::MAX`] it stays until it is closed.
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn shown_for(&self) -> Duration {
        self.duration.unwrap_or(if self.action.is_some() {
            SHOWN_WITH_ACTION
        } else {
            SHOWN
        })
    }

    fn view(
        &self,
        toasts: &State<Vec<Toast>>,
        owner: Option<PipelineId>,
    ) -> impl View + Clone + use<> {
        let id = self.run.id;
        let close: Rc<dyn Fn()> = {
            let toasts = toasts.clone();
            Rc::new(move || close(&toasts, |toast| toast.run.id == id))
        };
        let mut parts: Vec<Box<dyn View>> = Vec::new();
        if self.tone != ToastTone::Neutral {
            parts.push(Box::new(Part {
                kind: PartKind::Mark(self.tone),
                action: None,
            }));
        }
        parts.push(Box::new(
            Text::new(self.text.clone())
                .font_size(FONT_SIZE)
                .line_limit(None)
                .size_constraints(0.0, 0.0, TEXT_WIDTH, f32::INFINITY)
                .padding_insets(EdgeInsets::new(0.0, 6.0, 0.0, 6.0))
                // The whole toast has it as its label.
                .accessibility_hidden(true),
        ));
        if let Some((label, action)) = &self.action {
            let (action, close) = (action.clone(), close.clone());
            parts.push(Box::new(Part {
                kind: PartKind::Action(label.clone()),
                action: Some(Rc::new(move || {
                    close();
                    action();
                })),
            }));
        }
        if self.action.is_some() || self.shown_for() == Duration::MAX {
            parts.push(Box::new(Part {
                kind: PartKind::Close,
                action: Some(close),
            }));
        }
        let live = if self.tone == ToastTone::Error {
            AccessibilityLive::Assertive
        } else {
            AccessibilityLive::Polite
        };
        let (enter, exit) = (self.run.clone(), self.run.clone());
        Surface::panel(
            HStack::new(parts)
                .spacing(8.0)
                .padding_insets(EdgeInsets::new(14.0, 4.0, 14.0, 4.0)),
            SurfaceRole::Floating,
            ElevationRole::Floating,
        )
        .corner_radius(10.0)
        .on_hover(move || enter.set_hovered(true, owner))
        .on_exit(move || exit.set_hovered(false, owner))
        .accessibility_element(AccessibilityChildren::Contain)
        .accessibility_role(AccessibilityRole::Group)
        .accessibility_label(self.text.clone())
        .accessibility_live(live)
        .transition(
            Transition::opacity()
                .combined(Transition::offset(0.0, 10.0))
                .animation(APPEAR),
        )
        .key(id)
    }
}

/// Take toasts away, without a change if there are none of these.
fn close(toasts: &State<Vec<Toast>>, is_closed: impl Fn(&Toast) -> bool) {
    let mut closed = toasts.get();
    closed.retain(&is_closed);
    if !closed.is_empty() {
        toasts.update(|toasts| toasts.retain(|toast| !is_closed(toast)));
        closed.iter().for_each(|toast| toast.run.reset());
    }
}

/// Start the time of new toasts. Returns what removes those whose time is over.
/// `before` has the toasts of the last time.
pub(super) fn advance(
    toasts: &State<Vec<Toast>>,
    before: &mut Vec<Toast>,
    owner: PipelineId,
) -> Option<Rc<dyn Fn()>> {
    let shown = toasts.get();
    // The application can take them away, too.
    before.retain(|toast| shown.iter().all(|shown| shown.run.id != toast.run.id));
    before.iter().for_each(|toast| toast.run.reset());
    before.clone_from(&shown);
    for toast in &shown {
        let duration = toast.shown_for();
        if duration < Duration::MAX {
            toast.run.start(duration, owner);
        }
    }
    let toasts = toasts.clone();
    (shown.iter().any(|toast| toast.run.is_done()))
        .then(|| Rc::new(move || close(&toasts, |toast| toast.run.is_done())) as Rc<dyn Fn()>)
}

/// The toasts in the order in which they came, or nothing without any. The
/// pipeline is known once they are on their way to the window.
pub(super) fn stack(
    toasts: &State<Vec<Toast>>,
    owner: Option<PipelineId>,
) -> Option<Box<dyn View>> {
    let shown: Vec<Box<dyn View>> = (toasts.get().iter())
        .filter(|toast| !toast.run.is_done())
        .map(|toast| Box::new(toast.view(toasts, owner)) as Box<dyn View>)
        .collect();
    (!shown.is_empty()).then(|| Box::new(VStack::new(shown).spacing(8.0)) as Box<dyn View>)
}

#[derive(Clone, Debug, PartialEq)]
enum PartKind {
    Mark(ToastTone),
    Action(String),
    Close,
}

/// Something in a toast besides its text.
#[derive(Clone)]
struct Part {
    kind: PartKind,
    action: Option<Rc<dyn Fn()>>,
}

impl View for Part {
    fn create_element(&self) -> Box<dyn Element> {
        self.control_element()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ControlView for Part {
    type Control = PartControl;

    fn control(&self) -> PartControl {
        PartControl(self.clone())
    }

    fn enabled(&self) -> bool {
        self.action.is_some()
    }
}

struct PartControl(Part);

impl Control for PartControl {
    fn measure(&mut self, constraints: LayoutConstraints) -> Size {
        let width = match &self.0.kind {
            PartKind::Mark(_) => MARK,
            PartKind::Action(label) => label_width(label) + 16.0,
            PartKind::Close => 24.0,
        };
        Size::new(width.min(constraints.max_width), 28.0)
    }

    fn paint(&self, ctx: &mut PaintContext, bounds: Rect, state: &Interaction) {
        let palette = ColorPalette::current();
        let center = bounds.center();
        let at = |x: f32, y: f32| Point::new(center.x + x, center.y + y);
        if !matches!(self.0.kind, PartKind::Mark(_)) {
            if state.hovered.is_some() || state.pressed.is_some() {
                ctx.fill_rounded_rect(bounds, 6.0, state.face(&palette, bounds));
            }
            if state.focus_ring {
                style::keyboard_focus(ctx, bounds, 6.0, None);
            }
        }
        match &self.0.kind {
            PartKind::Mark(tone) => {
                let color = match tone {
                    ToastTone::Success => palette.success(),
                    ToastTone::Warning => palette.warning(),
                    _ => palette.error(),
                };
                ctx.fill_circle(center, MARK / 2.0, color);
                if *tone == ToastTone::Success {
                    let check = alloc::vec![at(-3.8, 0.2), at(-1.0, 3.0), at(4.0, -2.8)];
                    ctx.stroke_line(check, 1.8, Color::WHITE);
                } else {
                    ctx.draw_line(at(0.0, -4.6), at(0.0, 1.0), 2.0, Color::WHITE);
                    ctx.fill_circle(at(0.0, 3.8), 1.2, Color::WHITE);
                }
            }
            PartKind::Action(label) => {
                let label = fitting(label, bounds.size.width - 16.0);
                let (x, height) = (bounds.left() + 8.0, bounds.size.height);
                draw_label(ctx, x, bounds.top(), height, &label, palette.primary());
            }
            PartKind::Close => {
                let color = palette.text_secondary();
                ctx.draw_line(at(-4.0, -4.0), at(4.0, 4.0), 1.5, color);
                ctx.draw_line(at(4.0, -4.0), at(-4.0, 4.0), 1.5, color);
            }
        }
    }

    fn activate(&mut self, _at: Option<Point>) {
        if let Some(action) = self.0.action.clone() {
            action();
        }
    }

    fn accessibility(&self) -> AccessibilityInfo {
        let label = match &self.0.kind {
            // The text says it.
            PartKind::Mark(_) => return AccessibilityInfo::default(),
            PartKind::Action(label) => label.as_str(),
            PartKind::Close => "Close",
        };
        (AccessibilityProperties::new(AccessibilityRole::Button).label(label))
            .actions(AccessibilityActions::ACTIVATE)
            .into()
    }

    fn replace(&mut self, new: Self) -> bool {
        let changed = self.0.kind != new.0.kind;
        self.0 = new.0;
        changed
    }
}
