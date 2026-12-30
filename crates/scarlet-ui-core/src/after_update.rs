//! Actions that wait until a build and its layout are over.
//!
//! What calls for them is found in the middle of an update, where setting a
//! state or removing a view would meet a half finished tree.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::RefCell;

type Action = Box<dyn FnOnce()>;

/// How often actions that ask for more actions are followed at once.
const MAX_ROUNDS: usize = 16;

// The queue belongs to the thread, not to a window. An action that runs in the
// update of another window does no harm, as states mark their own windows.
std::thread_local! {
    static WAITING: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
}

/// Run `action` once the current build and layout are over.
pub(crate) fn after_update(action: Action) {
    // A window can close while its thread ends. Nobody is left to tell then.
    let _ = WAITING.try_with(|waiting| waiting.borrow_mut().push(action));
}

fn take() -> Vec<Action> {
    WAITING.try_with(RefCell::take).unwrap_or_default()
}

/// Run what waits, and what that adds, for a limited number of rounds. Returns
/// whether anything ran.
pub(crate) fn run_after_update() -> bool {
    for round in 0..MAX_ROUNDS {
        let actions = take();
        if actions.is_empty() {
            return round > 0;
        }
        for action in actions {
            action();
        }
    }
    let rest = WAITING.try_with(|waiting| waiting.borrow().len());
    if let Ok(rest @ 1..) = rest {
        crate::logln!("[ScarletUI] {rest} actions after an update keep adding more; they wait");
    }
    true
}

/// The same after a tree was taken down, which a panic can be the reason for.
/// Another panic would end the process, so nothing runs then.
pub(crate) fn run_after_removal() {
    if std::thread::panicking() {
        drop(take());
    } else {
        run_after_update();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::rc::Rc;
    use core::cell::Cell;

    #[test]
    fn actions_run_in_order_together_with_what_they_add() {
        let order = Rc::new(RefCell::new(Vec::new()));
        for name in ["first", "second"] {
            let order = order.clone();
            after_update(Box::new(move || {
                order.borrow_mut().push(name);
                let order = order.clone();
                after_update(Box::new(move || order.borrow_mut().push("added")));
            }));
        }
        assert!(order.borrow().is_empty());
        assert!(run_after_update());
        assert_eq!(*order.borrow(), ["first", "second", "added", "added"]);
        assert!(!run_after_update());
    }

    #[test]
    fn actions_that_add_each_other_forever_wait_after_some_rounds() {
        fn again(count: Rc<Cell<usize>>) {
            after_update(Box::new(move || {
                count.set(count.get() + 1);
                again(count);
            }));
        }
        let count = Rc::new(Cell::new(0));
        again(count.clone());
        assert!(run_after_update());
        assert_eq!(count.get(), MAX_ROUNDS);
        assert!(run_after_update());
        assert_eq!(count.get(), 2 * MAX_ROUNDS);
        drop(take());
    }

    #[test]
    fn nothing_waiting_costs_no_allocation() {
        let work = crate::testing::alloc_counter::measure_allocations(|| {
            assert!(!run_after_update());
        });
        assert_eq!(work.allocations, 0);
    }
}
