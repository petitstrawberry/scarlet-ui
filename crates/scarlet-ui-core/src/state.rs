//! State management for ScarletUI
//!
//! Provides reactive state management with subscription notifications.

use crate::os::Mutex;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::any::Any;
use core::sync::atomic::{AtomicU32, Ordering};
use std::println;

mod binding;
#[cfg(test)]
mod binding_tests;
mod focus;

pub use binding::Binding;
use binding::{Access, Source};
pub use focus::FocusState;

/// Unique identifier for State instances
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct StateId(u32);

impl StateId {
    /// Create a new StateId from a raw value
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Get the raw ID value
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Global counter for generating unique StateIds
static STATE_ID_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Generate a new unique StateId
pub fn generate_state_id() -> StateId {
    let id = STATE_ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    StateId(id)
}

/// Unique identifier for subscriptions
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SubscriptionId(u32);

impl SubscriptionId {
    /// Create a new SubscriptionId from a raw value
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Get the raw ID value
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Global counter for generating unique SubscriptionIds
static SUBSCRIPTION_ID_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Generate a new unique SubscriptionId
pub fn generate_subscription_id() -> SubscriptionId {
    let id = SUBSCRIPTION_ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    SubscriptionId(id)
}

/// Rendering pipeline invalidation requested by a Listenable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InvalidationKind {
    /// The subscribed element must rebuild its View tree.
    Build,
    /// The subscribed element only needs repainting.
    Paint,
    /// Only this render object's pixels changed; use its self-paint bounds.
    SelfPaint,
}

/// Trait for types that can be subscribed to for change notifications
pub trait Listenable: Any {
    /// Subscribe to any changes in this listenable
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId;

    /// Unsubscribe from this listenable using the subscription ID
    fn unsubscribe(&self, id: SubscriptionId) -> bool;

    /// Return the pipeline invalidation needed when this listenable changes.
    fn invalidation_kind(&self) -> InvalidationKind {
        InvalidationKind::Build
    }

    /// Whether `other` is known to have the same value and the same subscribers,
    /// as a clone of a state does.
    #[doc(hidden)]
    fn is_same_source(&self, _other: &dyn Any) -> bool {
        false
    }
}

impl<T: Any> Listenable for State<T> {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.subscribe_any_impl(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.unsubscribe(id)
    }

    fn is_same_source(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }
}

/// Callback type for state change notifications
pub type SubscriberCallback<T> = Box<dyn Fn(&T) + Send + Sync>;

/// Callback type for type-erased notifications
pub type AnyCallback = Arc<dyn Fn() + Send + Sync>;

/// Inner state data shared across State clones
struct StateInner<T> {
    value: Mutex<T>,
    subscribers: Mutex<BTreeMap<SubscriptionId, AnyCallback>>,
}

impl<T> StateInner<T> {
    fn new(value: T) -> Self {
        Self {
            value: Mutex::new(value),
            subscribers: Mutex::new(BTreeMap::new()),
        }
    }

    fn notify(&self) {
        let subscribers = self.subscribers.lock();
        if crate::debug::is_enabled() {
            println!("[State] Notifying {} subscribers", subscribers.len());
        }
        for callback in subscribers.values() {
            callback();
        }
    }

    fn subscribe_any(&self, callback: AnyCallback) -> SubscriptionId {
        let id = generate_subscription_id();
        self.subscribers.lock().insert(id, callback);
        id
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.subscribers.lock().remove(&id).is_some()
    }
}

/// Reactive state container with subscription notifications
///
/// `State<T>` is a reference-counted container that can be cloned and shared.
/// When the value is updated, all subscribers are notified.
///
/// Give a component a [`Binding`] when it should edit a value that is part of a
/// larger state, or whose owner it does not need to know.
#[derive(Clone)]
pub struct State<T> {
    id: StateId,
    inner: Storage<T>,
}

/// Where the value of a state is.
enum Storage<T> {
    Own(Arc<StateInner<T>>),
    /// Reached through another state. Only a [`Binding`] has one of these.
    Derived(Arc<dyn Source<T> + Send + Sync>),
}

/// Two states are equal if they share one value: writing to one changes the
/// other. The values themselves are not compared.
impl<T> PartialEq for State<T> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.inner, &other.inner) {
            (Storage::Own(a), Storage::Own(b)) => Arc::ptr_eq(a, b),
            (Storage::Derived(a), Storage::Derived(b)) => {
                core::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b))
            }
            _ => false,
        }
    }
}

impl<T> Clone for Storage<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Own(inner) => Self::Own(inner.clone()),
            Self::Derived(source) => Self::Derived(source.clone()),
        }
    }
}

// As for a value behind a mutex, which every kind of storage ends in.
impl<T> core::panic::UnwindSafe for State<T> {}
impl<T> core::panic::RefUnwindSafe for State<T> {}

/// A state that does not keep its value alive.
pub(crate) enum WeakState<T> {
    Own(alloc::sync::Weak<StateInner<T>>),
    Derived(Arc<dyn Access<T> + Send + Sync>),
}

impl<T> WeakState<T> {
    pub(crate) fn with<R>(&self, read: impl FnOnce(&T) -> R) -> Option<R> {
        match self {
            Self::Own(inner) => inner.upgrade().map(|inner| read(&inner.value.lock())),
            Self::Derived(source) => access(source.as_ref(), false, |value| read(value)),
        }
    }
}

/// Run a function on the value behind an object-safe source.
fn access<T, R>(
    source: &(impl Access<T> + ?Sized),
    write: bool,
    run: impl FnOnce(&mut T) -> R,
) -> Option<R> {
    let mut run = Some(run);
    let mut result = None;
    source.access(write, &mut |value| {
        if let Some(run) = run.take() {
            result = Some(run(value));
        }
    });
    result
}

impl<T> State<T> {
    /// Create a new State with a specific ID and initial value
    ///
    /// This is the primary constructor for State, allowing explicit
    /// specification of both the ID and the initial value.
    ///
    /// # Example
    /// ```no_run
    /// use scarlet_ui_core::{State, StateId};
    ///
    /// let state = State::new(StateId::new(1), 42);
    /// ```
    pub fn new(id: StateId, value: T) -> Self {
        Self {
            id,
            inner: Storage::Own(Arc::new(StateInner::new(value))),
        }
    }

    /// Create a state with an id of your choice, for tests and tools that look
    /// for it. No two states may have the same id.
    ///
    /// ```
    /// use scarlet_ui_core::{State, StateId};
    ///
    /// let state = State::with_id(StateId::new(1), 42);
    /// assert_eq!(state.id(), StateId::new(1));
    /// ```
    pub fn with_id(id: StateId, value: T) -> Self {
        Self::new(id, value)
    }

    /// Get the State's unique ID
    pub fn id(&self) -> StateId {
        self.id
    }

    /// Get a clone of the current value
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }

    /// Read the value in place. `read` must not use this state otherwise.
    pub(crate) fn with<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        match &self.inner {
            Storage::Own(inner) => read(&inner.value.lock()),
            Storage::Derived(source) => access(source.as_ref(), false, |value| read(value))
                .expect("a derived state always has a value to read"),
        }
    }

    /// Change the value in place, without telling the subscribers. Returns
    /// whether there was something to change.
    fn write(&self, change: impl FnOnce(&mut T)) -> bool {
        match &self.inner {
            Storage::Own(inner) => {
                change(&mut inner.value.lock());
                true
            }
            Storage::Derived(source) => access(source.as_ref(), true, change).is_some(),
        }
    }

    fn notify(&self) {
        match &self.inner {
            Storage::Own(inner) => inner.notify(),
            Storage::Derived(source) => source.notify(),
        }
    }

    /// Whether this is a view into another state, made anew with each view.
    pub(crate) fn is_derived(&self) -> bool {
        matches!(self.inner, Storage::Derived(_))
    }

    /// For subscribers, which the state would otherwise keep alive for good.
    pub(crate) fn downgrade(&self) -> WeakState<T> {
        match &self.inner {
            Storage::Own(inner) => WeakState::Own(Arc::downgrade(inner)),
            Storage::Derived(source) => source.downgrade(),
        }
    }

    /// Set a new value and notify subscribers
    pub fn set(&self, value: T)
    where
        T: Clone,
    {
        self.update(|current| *current = value);
    }

    /// Update the value in place and notify subscribers
    pub fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut T),
        T: Clone,
    {
        if self.write(f) {
            self.notify();
            // Last, so a woken runner sees what the subscribers changed too.
            crate::activity::wake_application();
        }
    }

    /// Subscribe to value changes with a type-erased callback
    fn subscribe_any_impl(&self, callback: AnyCallback) -> SubscriptionId {
        match &self.inner {
            Storage::Own(inner) => inner.subscribe_any(callback),
            Storage::Derived(source) => source.subscribe(callback),
        }
    }

    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        match &self.inner {
            Storage::Own(inner) => inner.subscribers.lock().len(),
            Storage::Derived(_) => 0,
        }
    }

    /// Unsubscribe a previously registered subscription
    pub fn unsubscribe(&self, id: SubscriptionId) -> bool {
        match &self.inner {
            Storage::Own(inner) => inner.unsubscribe(id),
            Storage::Derived(source) => source.unsubscribe(id),
        }
    }
}

impl<T: Default> State<T> {
    /// Create a new State with a specific ID and default value
    ///
    /// This constructor uses `T::default()` as the initial value,
    /// making it convenient for types that implement Default.
    ///
    /// # Example
    /// ```no_run
    /// use scarlet_ui_core::{State, StateId};
    ///
    /// let counter: State<i32> = State::initial(StateId::new(1));
    /// assert_eq!(counter.get(), 0);
    /// ```
    pub fn initial(id: StateId) -> Self {
        Self {
            id,
            inner: Storage::Own(Arc::new(StateInner::new(T::default()))),
        }
    }
}

/// A state with the default value and an id of its own.
///
/// ```
/// use scarlet_ui_core::State;
///
/// let (first, second) = (State::<i32>::default(), State::<i32>::default());
/// assert_eq!(first.get(), 0);
/// assert_ne!(first.id(), second.id());
/// ```
impl<T: Default> Default for State<T> {
    fn default() -> Self {
        Self::with_id(generate_state_id(), T::default())
    }
}

impl<T> State<alloc::vec::Vec<T>> {
    /// Return the item count without cloning the vector or its items.
    pub fn len(&self) -> usize {
        self.with(alloc::vec::Vec::len)
    }

    /// Return whether the vector is empty without cloning its items.
    pub fn is_empty(&self) -> bool {
        self.with(alloc::vec::Vec::is_empty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::AtomicUsize;

    #[test]
    fn vector_count_does_not_clone_items_and_tracks_updates() {
        struct Item(Arc<AtomicUsize>);
        impl Clone for Item {
            fn clone(&self) -> Self {
                self.0.fetch_add(1, Ordering::Relaxed);
                Self(self.0.clone())
            }
        }
        let clones = Arc::new(AtomicUsize::new(0));
        let state = State::new(generate_state_id(), alloc::vec![Item(clones.clone())]);
        assert_eq!(state.len(), 1);
        assert!(!state.is_empty());
        state.update(|items| items.clear());
        assert_eq!(state.len(), 0);
        assert!(state.is_empty());
        assert_eq!(clones.load(Ordering::Relaxed), 0);
    }
}

impl<T: core::fmt::Debug> core::fmt::Debug for State<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("State")
            .field("id", &self.id)
            .field("value", &"::<T>")
            .finish()
    }
}
