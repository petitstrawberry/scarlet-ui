//! Two-way access to a value that something else owns.

use crate::os::Mutex;
use crate::state::{
    AnyCallback, Listenable, State, StateId, Storage, SubscriptionId, WeakState, access,
    generate_state_id,
};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicUsize, Ordering};

/// Reads and changes a value that a [`State`] owns, or a part of it.
///
/// A component that takes a `Binding` can edit the value without owning it and
/// without knowing what it is a part of. Every control accepts a `State` or a
/// `Binding`:
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// #[derive(Clone)]
/// struct Settings {
///     sound: bool,
///     volume: f32,
/// }
///
/// let settings = State::new(
///     StateId::new(1),
///     Settings { sound: true, volume: 0.5 },
/// );
/// let sound = settings.bind(|settings| &mut settings.sound);
/// let controls = VStack::new((
///     Toggle::new(sound.clone()),
///     Slider::new(settings.bind(|settings| &mut settings.volume)),
/// ));
///
/// sound.set(false);
/// assert!(!settings.get().sound);
/// ```
///
/// A change through a binding is a change of the state behind it, and notifies
/// everything that depends on that state. The other way round, what depends on
/// a derived binding is notified only when its part has a different value.
#[derive(Clone)]
pub struct Binding<T>(pub(crate) State<T>);

/// Two bindings are equal if they are clones of one another, or of one state.
/// Bindings derived separately are not, even to the same part of a value.
impl<T> PartialEq for Binding<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> From<State<T>> for Binding<T> {
    fn from(state: State<T>) -> Self {
        Self(state)
    }
}

impl<T: Any> Listenable for Binding<T> {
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

impl<T> core::fmt::Debug for Binding<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Binding").field(&self.0.id()).finish()
    }
}

impl<T> Binding<T> {
    /// A clone of the current value.
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.0.get()
    }

    /// Replace the value.
    pub fn set(&self, value: T)
    where
        T: Clone,
    {
        self.0.set(value);
    }

    /// Change the value in place. `change` must not use the state it belongs to.
    pub fn update(&self, change: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        self.0.update(change);
    }

    /// Identifies the value among states. A derived binding has an id of its own.
    pub fn id(&self) -> StateId {
        self.0.id()
    }

    pub(crate) fn into_state(self) -> State<T> {
        self.0
    }
}

impl<T: Clone + Send + 'static> Binding<T> {
    /// A value that never changes: setting it does nothing. For previews, and
    /// for showing a control that has nothing to edit.
    pub fn constant(value: T) -> Self {
        Self::derived(Constant(Mutex::new(value)))
    }

    fn derived(source: impl Source<T> + Send + Sync + 'static) -> Self {
        Self(State {
            id: generate_state_id(),
            inner: Storage::Derived(Arc::new(source)),
        })
    }

    fn projected<S: Send + 'static>(parent: &State<S>, lens: impl Lens<S, T>) -> Self
    where
        T: PartialEq,
    {
        Self::derived(Projection {
            parent: parent.clone_handle(),
            lens: Arc::new(lens),
            value: core::marker::PhantomData,
        })
    }
}

macro_rules! binding_methods {
    ($owner:ident, $state:expr) => {
        impl<T: Send + 'static> $owner<T> {
            /// Bind a part of the value, such as a field.
            ///
            /// `part` only points out where the part is. It runs for reading,
            /// too, so it must not change anything, nor use any state.
            ///
            /// ```rust
            /// use scarlet_ui_core::{State, StateId};
            ///
            /// let point = State::new(StateId::new(1), (1, 2));
            /// let y = point.bind(|point| &mut point.1);
            /// y.set(5);
            /// assert_eq!(point.get(), (1, 5));
            /// ```
            pub fn bind<U: Clone + PartialEq + Send + 'static>(
                &self,
                part: impl Fn(&mut T) -> &mut U + Send + Sync + 'static,
            ) -> Binding<U> {
                Binding::projected($state(self), Part(part))
            }

            /// Bind a value computed from this one, with a way to write it back.
            ///
            /// ```rust
            /// use scarlet_ui_core::{State, StateId};
            ///
            /// let celsius = State::new(StateId::new(1), 100.0_f32);
            /// let fahrenheit = celsius.bind_map(
            ///     |celsius| celsius * 1.8 + 32.0,
            ///     |celsius, value| *celsius = (value - 32.0) / 1.8,
            /// );
            /// assert_eq!(fahrenheit.get(), 212.0);
            /// fahrenheit.set(32.0);
            /// assert_eq!(celsius.get(), 0.0);
            /// ```
            pub fn bind_map<U: Clone + PartialEq + Send + 'static>(
                &self,
                get: impl Fn(&T) -> U + Send + Sync + 'static,
                set: impl Fn(&mut T, U) + Send + Sync + 'static,
            ) -> Binding<U> {
                Binding::projected($state(self), Map { get, set })
            }
        }

        impl<T: Clone + PartialEq + Send + 'static> $owner<Vec<T>> {
            /// Bind the first item that `is_item` accepts, or nothing if there
            /// is none now.
            ///
            /// The binding follows the item when the list changes order. Once
            /// the item is gone, reading gives the value it had when bound, and
            /// writing does nothing.
            pub fn bind_item(
                &self,
                is_item: impl Fn(&T) -> bool + Send + Sync + 'static,
            ) -> Option<Binding<T>> {
                let state = $state(self);
                let (index, bound) = state.with(|items: &Vec<T>| {
                    let index = items.iter().position(&is_item)?;
                    Some((index, items[index].clone()))
                })?;
                Some(Binding::projected(state, Item::new(is_item, index, bound)))
            }

            /// Bind every item, to edit each in a row of its own. `key` tells
            /// the items apart, and has to be different for each.
            ///
            /// ```rust
            /// use scarlet_ui_core::prelude::*;
            ///
            /// #[derive(Clone, PartialEq)]
            /// struct Task {
            ///     id: u32,
            ///     done: bool,
            /// }
            ///
            /// let tasks = State::new(
            ///     StateId::new(1),
            ///     vec![Task { id: 1, done: false }, Task { id: 2, done: true }],
            /// );
            /// let rows = tasks
            ///     .bind_items(|task| task.id)
            ///     .into_iter()
            ///     .map(|task| {
            ///         Toggle::new(task.bind(|task| &mut task.done)).key(task.get().id)
            ///     })
            ///     .collect::<Vec<_>>();
            /// let list = VStack::new(rows);
            /// ```
            pub fn bind_items<K: PartialEq + Send + Sync + 'static>(
                &self,
                key: impl Fn(&T) -> K + Clone + Send + Sync + 'static,
            ) -> Vec<Binding<T>> {
                let state = $state(self);
                let items = state.with(Vec::clone);
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        let (key, wanted) = (key.clone(), key(&item));
                        let is_item = move |item: &T| key(item) == wanted;
                        Binding::projected(state, Item::new(is_item, index, item))
                    })
                    .collect()
            }
        }
    };
}

fn itself<T>(state: &State<T>) -> &State<T> {
    state
}

fn bound<T>(binding: &Binding<T>) -> &State<T> {
    &binding.0
}

binding_methods!(State, itself);
binding_methods!(Binding, bound);

impl<T> State<T> {
    /// Another handle, also for values that cannot be cloned.
    pub(super) fn clone_handle(&self) -> Self {
        Self {
            id: self.id,
            inner: self.inner.clone(),
        }
    }
}

/// Runs a function on a value that is somewhere else, unless there is nothing
/// to run it on. Reading always finds something while the owner is alive.
pub(super) trait Access<T> {
    fn access(&self, write: bool, run: &mut dyn FnMut(&mut T));
}

/// A value that belongs to something else.
pub(super) trait Source<T>: Access<T> {
    fn notify(&self);
    fn subscribe(&self, callback: AnyCallback) -> SubscriptionId;
    fn unsubscribe(&self, id: SubscriptionId) -> bool;
    fn downgrade(&self) -> WeakState<T>;
}

struct Constant<T>(Mutex<T>);

impl<T> Access<T> for Constant<T> {
    fn access(&self, write: bool, run: &mut dyn FnMut(&mut T)) {
        if !write {
            run(&mut self.0.lock());
        }
    }
}

impl<T: Clone + Send + 'static> Source<T> for Constant<T> {
    fn notify(&self) {}

    fn subscribe(&self, _: AnyCallback) -> SubscriptionId {
        crate::state::generate_subscription_id()
    }

    fn unsubscribe(&self, _: SubscriptionId) -> bool {
        false
    }

    fn downgrade(&self) -> WeakState<T> {
        WeakState::Derived(Arc::new(Self(Mutex::new(self.0.lock().clone()))))
    }
}

/// Where in an `S` a `T` is.
trait Lens<S, T>: Send + Sync + 'static {
    fn access(&self, whole: &mut S, write: bool, run: &mut dyn FnMut(&mut T));
}

struct Part<F>(F);

impl<S, T, F> Lens<S, T> for Part<F>
where
    F: Fn(&mut S) -> &mut T + Send + Sync + 'static,
{
    fn access(&self, whole: &mut S, _: bool, run: &mut dyn FnMut(&mut T)) {
        run((self.0)(whole));
    }
}

struct Map<G, P> {
    get: G,
    set: P,
}

impl<S, T, G, P> Lens<S, T> for Map<G, P>
where
    G: Fn(&S) -> T + Send + Sync + 'static,
    P: Fn(&mut S, T) + Send + Sync + 'static,
{
    fn access(&self, whole: &mut S, write: bool, run: &mut dyn FnMut(&mut T)) {
        let mut value = (self.get)(whole);
        run(&mut value);
        if write {
            (self.set)(whole, value);
        }
    }
}

struct Item<T, F> {
    is_item: F,
    /// Where the item was last. Looking there first makes a list of bound rows
    /// linear, not quadratic.
    index: AtomicUsize,
    bound: Mutex<T>,
}

impl<T, F: Fn(&T) -> bool> Item<T, F> {
    fn new(is_item: F, index: usize, bound: T) -> Self {
        Self {
            is_item,
            index: AtomicUsize::new(index),
            bound: Mutex::new(bound),
        }
    }
}

impl<T, F> Lens<Vec<T>, T> for Item<T, F>
where
    T: Send + 'static,
    F: Fn(&T) -> bool + Send + Sync + 'static,
{
    fn access(&self, items: &mut Vec<T>, write: bool, run: &mut dyn FnMut(&mut T)) {
        let mut index = self.index.load(Ordering::Relaxed);
        if !items.get(index).is_some_and(&self.is_item) {
            let Some(found) = items.iter().position(&self.is_item) else {
                if !write {
                    run(&mut self.bound.lock());
                }
                return;
            };
            index = found;
            self.index.store(index, Ordering::Relaxed);
        }
        run(&mut items[index]);
    }
}

/// The part of `P`, a state or a weak one, that a lens looks at.
struct Projection<P, L, T> {
    parent: P,
    lens: Arc<L>,
    value: core::marker::PhantomData<fn() -> T>,
}

impl<S, T, L: Lens<S, T>> Access<T> for Projection<State<S>, L, T> {
    fn access(&self, write: bool, run: &mut dyn FnMut(&mut T)) {
        let mut run = |whole: &mut S| self.lens.access(whole, write, run);
        match &self.parent.inner {
            Storage::Own(inner) => run(&mut inner.value.lock()),
            Storage::Derived(source) => {
                access(source.as_ref(), write, run);
            }
        }
    }
}

impl<S, T, L: Lens<S, T>> Access<T> for Projection<WeakState<S>, L, T> {
    fn access(&self, write: bool, run: &mut dyn FnMut(&mut T)) {
        let mut run = |whole: &mut S| self.lens.access(whole, write, run);
        match &self.parent {
            WeakState::Own(inner) => {
                if let Some(inner) = inner.upgrade() {
                    run(&mut inner.value.lock());
                }
            }
            WeakState::Derived(source) => {
                access(source.as_ref(), write, run);
            }
        }
    }
}

impl<S, T, L> Source<T> for Projection<State<S>, L, T>
where
    S: Send + 'static,
    T: Clone + PartialEq + Send + 'static,
    L: Lens<S, T>,
{
    fn notify(&self) {
        self.parent.notify();
    }

    /// Subscribes to the parent, with a filter in between. Nothing is kept
    /// here, so a binding can be made for each use and thrown away.
    fn subscribe(&self, callback: AnyCallback) -> SubscriptionId {
        let part = self.downgrade();
        let last = Mutex::new(part.with(T::clone));
        self.parent.subscribe_any_impl(Arc::new(move || {
            let changed = part.with(|value| {
                let mut last = last.lock();
                let changed = last.as_ref() != Some(value);
                if changed {
                    *last = Some(value.clone());
                }
                changed
            });
            if changed == Some(true) {
                callback();
            }
        }))
    }

    fn unsubscribe(&self, id: SubscriptionId) -> bool {
        self.parent.unsubscribe(id)
    }

    fn downgrade(&self) -> WeakState<T> {
        WeakState::Derived(Arc::new(Projection {
            parent: self.parent.downgrade(),
            lens: self.lens.clone(),
            value: core::marker::PhantomData,
        }))
    }
}
