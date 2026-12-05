//! Mutual exclusion for the shell's popups.
//!
//! The start menu, the Control Center, the bar popovers,
//! the tray flyout and the overview each own a fullscreen
//! backdrop window; left alone they stack on top of each
//! other. Every panel registers a closer here, and every
//! open path calls `close_others` with its own name first,
//! so at most one of them is ever visible.

use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static CLOSERS: RefCell<Vec<(&'static str, Rc<dyn Fn()>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Register a panel's close action under a stable name.
/// Registering the same name again replaces the old closer.
pub fn register(name: &'static str, closer: Rc<dyn Fn()>) {
    CLOSERS.with(|slot| {
        let mut list = slot.borrow_mut();
        list.retain(|(n, _)| *n != name);
        list.push((name, closer));
    });
}

/// Close every registered panel except `except`.
pub fn close_others(except: &str) {
    let closers: Vec<Rc<dyn Fn()>> = CLOSERS.with(|slot| {
        slot.borrow()
            .iter()
            .filter(|(n, _)| *n != except)
            .map(|(_, f)| f.clone())
            .collect()
    });
    for closer in closers {
        closer();
    }
}
