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
}

impl<T: Any> Listenable for State<T> {
    fn subscribe_any(&self, callback: Arc<dyn Fn() + Send + Sync>) -> SubscriptionId {
        self.subscribe_any_impl(callback)
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.unsubscribe(id)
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

    fn get(&self) -> T
    where
        T: Clone,
    {
        self.value.lock().clone()
    }

    fn set(&self, value: T) {
        *self.value.lock() = value;
    }

    fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut T),
    {
        let mut value = self.value.lock();
        f(&mut value);
    }

    fn notify(&self)
    where
        T: Clone,
    {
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
#[derive(Clone)]
pub struct State<T> {
    id: StateId,
    inner: Arc<StateInner<T>>,
}

/// A state that does not keep its value alive.
pub(crate) struct WeakState<T>(alloc::sync::Weak<StateInner<T>>);

impl<T> WeakState<T> {
    pub(crate) fn with<R>(&self, read: impl FnOnce(&T) -> R) -> Option<R> {
        self.0.upgrade().map(|inner| read(&inner.value.lock()))
    }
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
            inner: Arc::new(StateInner::new(value)),
        }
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
        self.inner.get()
    }

    /// Read the value in place. `read` must not use this state otherwise.
    pub(crate) fn with<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&self.inner.value.lock())
    }

    /// For subscribers, which the state would otherwise keep alive for good.
    pub(crate) fn downgrade(&self) -> WeakState<T> {
        WeakState(Arc::downgrade(&self.inner))
    }

    /// Set a new value and notify subscribers
    pub fn set(&self, value: T)
    where
        T: Clone,
    {
        self.inner.set(value);
        self.inner.notify();
        // Last, so a woken runner sees what the subscribers changed too.
        crate::activity::wake_application();
    }

    /// Update the value in place and notify subscribers
    pub fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut T),
        T: Clone,
    {
        self.inner.update(f);
        self.inner.notify();
        crate::activity::wake_application();
    }

    /// Subscribe to value changes with a type-erased callback
    fn subscribe_any_impl(&self, callback: AnyCallback) -> SubscriptionId {
        self.inner.subscribe_any(callback)
    }

    /// Unsubscribe a previously registered subscription
    pub fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.inner.unsubscribe(id)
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
            inner: Arc::new(StateInner::new(T::default())),
        }
    }
}

impl<T> State<alloc::vec::Vec<T>> {
    /// Return the item count without cloning the vector or its items.
    pub fn len(&self) -> usize {
        self.inner.value.lock().len()
    }

    /// Return whether the vector is empty without cloning its items.
    pub fn is_empty(&self) -> bool {
        self.inner.value.lock().is_empty()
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
