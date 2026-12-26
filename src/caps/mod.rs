//! Caps Lock watch.
//!
//! The ground truth is the keyboard's own Caps LED
//! under /sys/class/leds (a `*::capslock` entry): the
//! compositor owns the lock state, and the LED file is
//! the one place a shell can read it back without a
//! keyboard grab. Reading it is a tiny file read, so
//! the OSD watcher polls it a few times a second —
//! cheap enough that no event machinery is warranted,
//! and fast enough that the Caps OSD feels instant.

use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    /// The resolved LED brightness file, re-scanned if
    /// it ever disappears (device replug).
    static LED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn led_path() -> Option<PathBuf> {
    LED.with(|slot| {
        if let Some(p) = slot.borrow().as_ref() {
            if p.exists() {
                return Some(p.clone());
            }
        }
        let found = std::fs::read_dir("/sys/class/leds").ok().and_then(|rd| {
            rd.flatten().find_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.contains("::capslock") {
                    let p = e.path().join("brightness");
                    if p.exists() {
                        return Some(p);
                    }
                }
                None
            })
        });
        *slot.borrow_mut() = found.clone();
        found
    })
}

/// True while Caps Lock is engaged.
pub fn is_on() -> bool {
    led_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim() != "0")
        .unwrap_or(false)
}
