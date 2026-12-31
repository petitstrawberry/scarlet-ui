//! The keyboard focus of several controls as one value.

use crate::state::{
    AnyCallback, Binding, Listenable, State, StateId, SubscriptionId, generate_state_id,
};
use core::any::Any;

/// Which of several controls has the keyboard focus, as one value that can be
/// read and set.
///
/// `None` means that none of the controls marked with this value has the focus.
/// Another control of the window may have it. Mark each control with
/// [`focused`](crate::ViewExt::focused) and [`on`](Self::on):
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// #[derive(Clone, Copy, PartialEq)]
/// enum Field {
///     Name,
///     Password,
/// }
///
/// let (name, password) = (State::<String>::default(), State::<String>::default());
/// let focus = FocusState::new();
/// let next = focus.clone();
/// let form = VStack::new((
///     TextField::new(name)
///         .on_submit(move || next.set(Field::Password))
///         .focused(focus.on(Field::Name)),
///     TextField::new(password).focused(focus.on(Field::Password)),
/// ));
///
/// focus.set(Field::Name);
/// assert!(focus.is(&Field::Name));
/// ```
///
/// Keep it in a component inside the window, one for each window, and use each
/// value for one control at a time. A single control needs only a `State<bool>`.
///
/// A component made with `#[derive(View)]` is described again when the value
/// changes. Write `#[view(untracked)]` on the field if its body does not read the
/// value; the controls are up to date all the same.
pub struct FocusState<T>(State<Option<T>>);

impl<T: Clone + PartialEq + Send + Sync + 'static> FocusState<T> {
    /// Nothing is focused, or will be at first.
    pub fn new() -> Self {
        Self(State::with_id(generate_state_id(), None))
    }

    /// `field` gets the focus as soon as its control appears.
    pub fn starting_at(field: T) -> Self {
        Self(State::with_id(generate_state_id(), Some(field)))
    }

    /// The field that has the focus, or the one that was asked for and is not
    /// available yet.
    pub fn get(&self) -> Option<T> {
        self.0.get()
    }

    /// Whether [`get`](Self::get) is `field`.
    pub fn is(&self, field: &T) -> bool {
        self.0.with(|now| now.as_ref() == Some(field))
    }

    /// Ask for the focus to go to `field`. `None` takes it from the marked
    /// control that has it. It moves before the next frame is painted, and
    /// before the next key is handled. Setting the current value again does
    /// nothing.
    pub fn set(&self, field: impl Into<Option<T>>) {
        let field = field.into();
        if self.0.with(|now| *now != field) {
            self.0.set(field);
        }
    }

    /// The part of this value that concerns `field`, for
    /// [`focused`](crate::ViewExt::focused): true while `field` has the focus.
    pub fn on(&self, field: T) -> Binding<bool> {
        let read = field.clone();
        self.0.bind_map(
            move |now| now.as_ref() == Some(&read),
            move |now, focused| {
                if focused {
                    *now = Some(field.clone());
                } else if now.as_ref() == Some(&field) {
                    // A loss must not wipe a field that was chosen meanwhile.
                    *now = None;
                }
            },
        )
    }

    /// The value as a binding, for a view that takes one.
    pub fn binding(&self) -> Binding<Option<T>> {
        Binding::from(self.0.clone())
    }
}

impl<T> FocusState<T> {
    /// Identifies the value among states.
    pub fn id(&self) -> StateId {
        self.0.id()
    }
}

/// Another handle to the same value.
impl<T> Clone for FocusState<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone_handle())
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Default for FocusState<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Two are equal if they share one value, as clones do.
impl<T> PartialEq for FocusState<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> core::fmt::Debug for FocusState<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("FocusState").field(&self.0.id()).finish()
    }
}

impl<T: Any> Listenable for FocusState<T> {
    fn subscribe_any(&self, callback: AnyCallback) -> SubscriptionId {
        self.0.subscribe_any_impl(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.0.unsubscribe(id)
    }

    fn is_same_source(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }
}
