//! Mutual exclusion for the shell's popups, and the
//! outside-press close the card-sized windows need.
//!
//! The start menu, the Control Center, the bar popovers,
//! the tray flyout and the overview each own a fullscreen
//! backdrop window; left alone they stack on top of each
//! other. Every panel registers a closer here, and every
//! open path calls `close_others` with its own name first,
//! so at most one of them is ever visible.
//!
//! Closing on an outside press used to be the backdrop's
//! job. The windows now hug their cards, so the panels
//! close when they lose key focus instead — but a press
//! on the wallpaper or the empty bar moves no focus
//! anywhere, and the panel stays open. The shell hears
//! physical presses itself (the superkey watcher's
//! devices) and calls `press_at` with the pointer's
//! layout position: every open panel whose card does
//! not contain the press closes. Presses on the bar
//! itself are left to the bar's own buttons.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, LayerShell};

thread_local! {
    static CLOSERS: RefCell<Vec<(&'static str, Rc<dyn Fn()>)>> =
        const { RefCell::new(Vec::new()) };
    static WINDOWS: RefCell<Vec<(&'static str, glib::WeakRef<gtk4::ApplicationWindow>)>> =
        const { RefCell::new(Vec::new()) };
    static BAR: RefCell<Option<glib::WeakRef<gtk4::ApplicationWindow>>> =
        const { RefCell::new(None) };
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

/// Attach a panel's window to its registered name, so
/// press_at can test presses against the card's real
/// rectangle. A name may own several windows (the two
/// bar popovers, the tray flyout and its menus), and a
/// window may be tracked again when it is rebuilt;
/// dead references are pruned and duplicates skipped.
pub fn track_window(name: &'static str, window: &gtk4::ApplicationWindow) {
    WINDOWS.with(|slot| {
        let mut list = slot.borrow_mut();
        list.retain(|(_, w)| w.upgrade().is_some());
        let known = list
            .iter()
            .any(|(n, w)| *n == name && w.upgrade().as_ref() == Some(window));
        if !known {
            list.push((name, window.downgrade()));
        }
    });
}

/// The bar's window: presses on it are the bar's own
/// business (its buttons toggle the panels), never an
/// outside press.
pub fn track_bar(window: &gtk4::ApplicationWindow) {
    BAR.with(|slot| *slot.borrow_mut() = Some(window.downgrade()));
}

/// A window's rectangle in layout coordinates, derived
/// from the same facts the compositor places it by:
/// its monitor, its layer anchors and margins, and its
/// current size, all read back from the window itself.
fn window_rect(window: &gtk4::ApplicationWindow) -> Option<(i32, i32, i32, i32)> {
    let monitor = window.monitor()?;
    let geo = monitor.geometry();
    let (w, h) = (window.width(), window.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let x = if window.is_anchor(Edge::Left) {
        geo.x() + window.margin(Edge::Left)
    } else if window.is_anchor(Edge::Right) {
        geo.x() + geo.width() - window.margin(Edge::Right) - w
    } else {
        geo.x() + (geo.width() - w) / 2
    };
    let y = if window.is_anchor(Edge::Top) {
        geo.y() + window.margin(Edge::Top)
    } else if window.is_anchor(Edge::Bottom) {
        geo.y() + geo.height() - window.margin(Edge::Bottom) - h
    } else {
        geo.y() + (geo.height() - h) / 2
    };
    Some((x, y, w, h))
}

/// The bar window's offset along one axis of its
/// monitor, in the monitor's own frame. Layer
/// margins (and a panel's seat) are measured from
/// the output's edges, but a widget's bounds
/// inside the bar are measured from the bar
/// window's own corner, and the two frames only
/// agree when the bar spans the whole output: a
/// floating bar is inset by its side margins and
/// an island bar is centred at whatever width its
/// content gives it. Seats computed from
/// bar-relative bounds add this offset before
/// they are set against the monitor's geometry.
pub fn bar_axis_offset(
    bar: &gtk4::ApplicationWindow,
    geo: &gtk4::gdk::Rectangle,
    horizontal: bool,
) -> i32 {
    if horizontal {
        if bar.is_anchor(Edge::Left) {
            bar.margin(Edge::Left)
        } else if bar.is_anchor(Edge::Right) {
            geo.width() - bar.margin(Edge::Right) - bar.width()
        } else {
            (geo.width() - bar.width()) / 2
        }
    } else if bar.is_anchor(Edge::Top) {
        bar.margin(Edge::Top)
    } else if bar.is_anchor(Edge::Bottom) {
        geo.height() - bar.margin(Edge::Bottom) - bar.height()
    } else {
        (geo.height() - bar.height()) / 2
    }
}

fn contains(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// A physical press landed at a layout position: close
/// every open panel whose card does not contain it.
/// Presses on the bar are ignored, and a panel with no
/// visible tracked window is left alone.
pub fn press_at(x: i32, y: i32) {
    let on_bar = BAR.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
            .and_then(|win| window_rect(&win))
            .is_some_and(|rect| contains(rect, x, y))
    });
    if on_bar {
        return;
    }
    let mut open: Vec<&'static str> = Vec::new();
    let mut hit: Vec<&'static str> = Vec::new();
    WINDOWS.with(|slot| {
        let mut list = slot.borrow_mut();
        list.retain(|(_, w)| w.upgrade().is_some());
        for (name, weak) in list.iter() {
            let Some(win) = weak.upgrade() else { continue };
            if !win.is_visible() {
                continue;
            }
            if !open.contains(name) {
                open.push(name);
            }
            if !hit.contains(name) {
                if let Some(rect) = window_rect(&win) {
                    if contains(rect, x, y) {
                        hit.push(name);
                    }
                }
            }
        }
    });
    let closers: Vec<Rc<dyn Fn()>> = CLOSERS.with(|slot| {
        slot.borrow()
            .iter()
            .filter(|(n, _)| open.contains(n) && !hit.contains(n))
            .map(|(_, f)| f.clone())
            .collect()
    });
    for closer in closers {
        closer();
    }
}
