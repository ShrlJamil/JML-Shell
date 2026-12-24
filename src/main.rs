// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Current form: one bar. The top bar (active window class on
// the left, clock on the right) was removed on the user's call:
// the layout is a single bar, with the window
// title and workspace indicator planned as a two-row widget at
// its left end, and the clock (time over date) at its right
// end, after the Control Center pill. The task area
// mixes pinned apps (from ~/.config/jml-shell/config.json) with
// running unpinned apps, one button per app, and follows the click
// behaviour Noctalia documents for its dock: no windows launches the
// app, one window focuses it, several windows cycle through them;
// clicking the focused app just re-activates it (Hyprland has no
// minimized state to toggle). App icons are shown in their own
// colours, exactly as the icon theme ships them.
//
// The Control Center (src/cc.rs) is a full port of the Quickshell
// panel: same 464x580 geometry and layout, colours computed from
// the Quickshell palette with Theme.qml's formulas, and every tile
// and sub-panel wired to the same system backends the QML services
// used. Its trigger is a port of the Quickshell
// StatusCluster: Wi-Fi, Bluetooth and volume glyphs in one pill
// button, each following live system state. The Bluetooth and volume
// glyphs are the Quickshell project's own svgrepo assets under
// assets/ (black silhouettes there, tinted light here, the way the
// QML ColorOverlay recoloured them); Wi-Fi uses icon-theme names.
//
// The bar is event-driven: Hyprland's event socket says when windows
// open, close, move, or change focus, and only then is state
// refreshed. Timers exist for the clock and the status glyphs only.

mod anim;
mod apps;
mod bar;
mod assets;
mod barcfg;
mod caps;
mod capture;
mod display;
mod greeting;
mod cava;
mod media;
mod clipboard;
mod colorexport;
mod control_center;
mod hypr;
mod hyprconnect;
mod ipc;
mod idle;
mod overview;
mod ota;
mod panels;
mod palette;
mod start_menu;
mod superkey;
mod search;
mod squircle;
mod settings;
mod theme;
mod tray;
mod lock;
mod wallpaper;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow};
use gtk4_layer_shell::LayerShell;
use std::cell::{Cell, RefCell};
use std::process::Command;

const APP_ID: &str = "dev.sahruljamil.JMLShell";

pub(crate) const SHELL_CSS: &str = "
popover.task-menu { background: transparent; box-shadow: none; }
popover.task-menu > contents { border: 1px solid rgba(255,255,255,0.09); border-top: 1px solid rgba(255,255,255,0.20); border-radius: 10px; padding: 6px; box-shadow: 0 10px 28px rgba(0,0,0,0.5); }

window.sm-window { background: transparent; }
window.greeting-window { background: rgba(0,0,0,0.45); }
.greeting-title { font-size: 22px; font-weight: 800; }
.greeting-subtitle { font-size: 13px; opacity: 0.75; }
.greeting-note { font-size: 13.5px; }
button.greeting-close { border-radius: 999px; padding: 8px 22px; font-weight: 700; }
@keyframes jml-spin { from { -gtk-icon-transform: rotate(0deg); } to { -gtk-icon-transform: rotate(360deg); } }
button.spinning image { animation: jml-spin 0.9s linear infinite; }
window.cc-window { background: transparent; }
.clock-time { font-size: 12.5px; font-weight: 600; }
.ws-name { font-size: 13px; font-weight: 700; }
.win-title-sm.ws-desktop { font-weight: 700; }
.win-title-sm { font-size: 10.5px; }
.clock-date { font-size: 10.5px; }
.batt-pct { font-size: 13.5px; font-weight: 600; }
.batt-pct.low { color: #F68E66; }
.flat-btn { background: transparent; border: none; box-shadow: none; padding: 8px 10px; border-radius: 10px; }
.flat-btn.start-btn { padding: 8px 10px; border-radius: 10px; }
button.media-chip-btn { border-radius: 10px; padding: 0; }
.rec-chip { background: #000000; border-radius: 999px; padding: 2px 8px; }
.rec-dot { background: #FF453A; border-radius: 999px; }
.rec-label { color: #FFFFFF; font-weight: 600; font-feature-settings: \"tnum\"; }
.side-chip { background: transparent; border-radius: 10px; }
.caps-label { font-size: 10px; font-weight: 700; }
.clock-btn { padding: 2px 10px; }
.cluster-btn { padding: 5px 10px; }
.task-button { background: transparent; border: none; box-shadow: none; outline: none; padding: 3px 7px 1px 7px; border-radius: 10px; }
.dot { border-radius: 999px; }
.cc-panel { background-color: #26282c; border-radius: 18px; padding: 16px; }
.cc-title { font-size: 15px; font-weight: bold; }
.cc-tile { background: rgba(255,255,255,0.06); border: none; box-shadow: none; border-radius: 12px; padding: 10px 6px; }
.cc-tile:checked { background: rgba(110,150,210,0.45); }
.cc-tile-label { font-size: 12px; }
.cc-slider-label { font-size: 12px; }
.osd-card { border-radius: 14px; padding: 12px 16px; }
.tray-card { border-radius: 16px; padding: 8px; }
.tray-icon-btn { background: transparent; border: none; box-shadow: none; padding: 0; border-radius: 10px; }
.tray-menu-row { padding: 6px 10px; border-radius: 8px; }
.tray-menu-row label { font-size: 13px; }
.tray-menu-sep { min-height: 1px; margin: 4px 6px; }
.osd-label { font-size: 12px; }
levelbar.osd-level trough { min-height: 6px; border-radius: 3px; }
levelbar.osd-level block.filled { border-radius: 3px; border: none; }
levelbar.osd-level block.empty { border-radius: 3px; border: none; }
";

fn main() {
    // Allocator diet, set before GTK starts allocating:
    // cap glibc's per-thread arenas at two and lower the
    // trim threshold, so freed heap is returned to the OS
    // instead of being held as arena slack. The shell's
    // steady-state RSS used to sit ~20 MB above its live
    // set purely from retained free pages; this plus the
    // periodic trim below keeps it near the live set.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 64 * 1024);
    }
    // Version query: `jml-shell --version` prints the build's
    // version tag and exits. The installer uses it to verify the
    // installed binary runs, and it is the first thing to ask
    // for in a bug report.
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("jml-shell {}", ota::current_version());
        return;
    }
    // Headless HyprConnect install: the same download the
    // Connected device page runs, for scripts and tests.
    if std::env::args().any(|a| a == "--install-hyprconnect") {
        match hyprconnect::install(|fraction, message| {
            println!("{:.0}% {message}", fraction * 100.0);
        }) {
            Ok(()) => println!("HyprConnect installed."),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    // Session lock mode: `jml-shell --lock` runs the built-in
    // lockscreen as its own short-lived process (see lock::run).
    // It never forwards to the running shell and never starts GTK.
    if std::env::args().any(|a| a == "--lock") {
        lock::run();
    }
    // IPC client mode: `jml-shell --toggle-start-menu` forwards
    // the command to the running shell and exits, so a keybind
    // can drive the menu without starting a second shell.
    if std::env::args().any(|a| a == "--toggle-start-menu") {
        match ipc::send_command("toggle-start-menu") {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    // IPC client mode: `jml-shell --toggle-overview` forwards
    // the command to the running shell, bound to SUPER + TAB.
    if std::env::args().any(|a| a == "--toggle-overview") {
        match ipc::send_command("toggle-overview") {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    // IPC client mode: `jml-shell --osd volume-up` and friends,
    // bound to the volume and brightness keys; the running shell
    // performs the change and shows the on-screen display.
    let argv: Vec<String> = std::env::args().collect();
    if let Some(pos) = argv.iter().position(|a| a == "--osd") {
        let kind = argv.get(pos + 1).map(|s| s.as_str()).unwrap_or("");
        match ipc::send_command(&format!("osd {kind}")) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    // Offline palette inspection: `jml-shell
    // --dump-palette <image>` prints the colours the
    // generator extracts from an image and the themes its
    // styles would build, then exits.
    if let Some(pos) = argv.iter().position(|a| a == "--dump-palette") {
        match argv.get(pos + 1) {
            Some(path) => palette::dump(std::path::Path::new(path)),
            None => eprintln!("usage: jml-shell --dump-palette <image>"),
        }
        return;
    }
    // IPC client mode: `jml-shell --wallpaper <path>` asks the
    // running shell's own wallpaper engine to show the image.
    // With no path it prints the current wallpaper instead,
    // read from the same state the start menu trusts.
    if let Some(pos) = argv.iter().position(|a| a == "--wallpaper") {
        match argv.get(pos + 1).filter(|s| !s.starts_with("--")) {
            Some(path) => match ipc::send_command(&format!("wallpaper {path}")) {
                Ok(()) => return,
                Err(e) => {
                    eprintln!("jml-shell: cannot reach the running shell: {e}");
                    std::process::exit(1);
                }
            },
            None => {
                match start_menu::wallpaper_path() {
                    Some(path) => println!("{}", path.display()),
                    None => println!("none"),
                }
                return;
            }
        }
    }
    // IPC client mode: `jml-shell --capture <mode>` drives
    // the running shell's screen capture (open, screen,
    // region, window), bound to the screenshot keys.
    if let Some(pos) = argv.iter().position(|a| a == "--capture") {
        let mode = argv.get(pos + 1).map(|s| s.as_str()).unwrap_or("open");
        match ipc::send_command(&format!("capture {mode}")) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    // IPC client mode: `jml-shell --power-menu` asks the
    // running shell to open its Control Center on the power
    // page (the SUPER + X bind, formerly QS's power surface).
    if std::env::args().any(|a| a == "--power-menu") {
        match ipc::send_command("power-menu") {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    // IPC client mode: `jml-shell --settings` asks the
    // running shell to open (or raise) its Settings window;
    // an optional page argument (`--settings display`) lands
    // it on that page directly.
    if let Some(pos) = argv.iter().position(|a| a == "--settings") {
        let command = match argv.get(pos + 1).filter(|s| !s.starts_with("--")) {
            Some(page) => format!("settings {page}"),
            None => "settings".to_string(),
        };
        match ipc::send_command(&command) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    // IPC client mode: `jml-shell --bar-mode island` switches
    // the running shell's bar mode (attached, float, island),
    // the same change the Settings Bar page makes.
    if let Some(pos) = argv.iter().position(|a| a == "--bar-mode") {
        let mode = argv.get(pos + 1).map(|s| s.as_str()).unwrap_or("attached");
        match ipc::send_command(&format!("bar-mode {mode}")) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(bar::build_bar);
    // Once a minute, hand any heap pages the transient
    // work (panel opens, decodes, icon loads) left behind
    // back to the OS. Cheap when there is little to trim,
    // and it stops the slow post-use RSS plateau from
    // sticking around for the rest of the session.
    glib::timeout_add_seconds_local(60, || {
        trim_heap();
        glib::ControlFlow::Continue
    });
    app.run();
}

/// Pin a layer window to the primary monitor. Layer surfaces
/// are not windows, so the compositor's monitor rule for the
/// app does not apply and GTK otherwise picks an output on its
/// own. The primary is the user's own choice in Settings >
/// Display: the display module owns that preference and its
/// identity matching, so the pin resolves through it. The
/// laptop panel stays as the fallback for when the preference
/// cannot be resolved, and the first enumerated monitor as
/// the last resort.
///
/// The pin is live, not a creation-time choice: every
/// pinned window is registered here, and the whole set is
/// re-pinned when the preference changes (the display
/// module calls repin_all after saving it) and when the
/// monitor set changes (a hotplug listener, hooked on the
/// first pin). Moving the primary in Settings moves the
/// shell with no restart, and plugging the preferred
/// display in brings the shell to it.
pub(crate) fn pin_to_primary(window: &ApplicationWindow) {
    PINNED_WINDOWS.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        if !list.iter().any(|w| w.upgrade().as_ref() == Some(window)) {
            list.push(window.downgrade());
        }
    });
    hook_monitor_changes();
    apply_pin(window, primary_target_name().as_deref());
}

/// Re-apply the primary pin to every live registered
/// window, resolving the target once. Called when the
/// primary preference is saved and when the monitor
/// set changes.
pub(crate) fn repin_all() {
    let target = primary_target_name();
    PINNED_WINDOWS.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        for w in list.iter() {
            if let Some(window) = w.upgrade() {
                apply_pin(&window, target.as_deref());
            }
        }
        crate::bar::refresh_bar_theme();
    });
}

thread_local! {
    static PINNED_WINDOWS: RefCell<Vec<glib::WeakRef<ApplicationWindow>>> =
        const { RefCell::new(Vec::new()) };
}

/// Watch the display's monitor list for hotplugs: a
/// monitor arriving or leaving can change where the
/// primary resolves to (the preferred external display
/// plugged in, or the output the shell sits on
/// unplugged), so the whole set re-pins.
fn hook_monitor_changes() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let monitors = display.monitors();
        monitors.connect_items_changed(|_, _, _, _| {
            // The compositor may still be enrolling
            // the new output when this fires; re-pin
            // on the next main-loop turn.
            glib::idle_add_local_once(repin_all);
        });
    });
}

/// The connector name of the monitor the primary
/// preference resolves to, if it resolves at all.
fn primary_target_name() -> Option<String> {
    crate::display::preferred_primary(&crate::display::sync())
}

/// Logical size of the monitor the primary preference
/// resolves to (geometry is already scale-divided), for
/// capping shrink-wrapped surfaces inside the screen.
pub(crate) fn primary_monitor_logical_size() -> Option<(i32, i32)> {
    let display = gdk::Display::default()?;
    let monitors = display.monitors();
    let mut gdk_mons: Vec<gdk::Monitor> = Vec::new();
    for i in 0..monitors.n_items() {
        if let Some(monitor) = monitors.item(i).and_then(|item| item.downcast::<gdk::Monitor>().ok()) {
            gdk_mons.push(monitor);
        }
    }
    let target = primary_target_name();
    let monitor = target
        .as_deref()
        .and_then(|name| gdk_mons.iter().find(|m| m.connector().as_deref() == Some(name)))
        .or_else(|| gdk_mons.iter().find(|m| m.connector().as_deref() == Some("eDP-1")))
        .or_else(|| gdk_mons.first())?;
    let geo = monitor.geometry();
    Some((geo.width(), geo.height()))
}

fn apply_pin(window: &ApplicationWindow, target: Option<&str>) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let monitors = display.monitors();
    let mut gdk_mons: Vec<gdk::Monitor> = Vec::new();
    for i in 0..monitors.n_items() {
        let Some(item) = monitors.item(i) else { continue };
        let Ok(monitor) = item.downcast::<gdk::Monitor>() else {
            continue;
        };
        gdk_mons.push(monitor);
    }
    if let Some(name) = target {
        if let Some(monitor) = gdk_mons
            .iter()
            .find(|m| m.connector().as_deref() == Some(name))
        {
            window.set_monitor(Some(monitor));
            return;
        }
    }
    if let Some(monitor) = gdk_mons
        .iter()
        .find(|m| m.connector().as_deref() == Some("eDP-1"))
    {
        window.set_monitor(Some(monitor));
        return;
    }
    if let Some(monitor) = gdk_mons.first() {
        window.set_monitor(Some(monitor));
    }
}

// ---------- Launch counts ----------

pub(crate) fn state_json_path() -> std::path::PathBuf {
    glib::user_config_dir().join("jml-shell").join("state.json")
}

// ---------- Search history (frecency) ----------

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------- Task area ----------

// ---------- Status cluster ----------

/// A widget that claims an adjustable width in layout while
/// its child keeps its natural size, clipped to the claimed
/// width. This is the grow animation's moving part: layout
/// sees the animated width, the child slides in under the
/// clip, and nothing else about the child changes.
pub(crate) mod grow_slot {
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::{Cell, RefCell};
    
    #[derive(Default)]
    pub struct GrowSlot {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub width: Cell<i32>,
        pub rotated: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GrowSlot {
        const NAME: &'static str = "JmlGrowSlot";
        type Type = GrowSlotWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for GrowSlot {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for GrowSlot {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            // Rotated, the axes swap: the grown length
            // runs down the bar (the vertical measure
            // reports it) and the cross size is the
            // child's own thickness.
            if self.rotated.get() {
                if orientation == gtk4::Orientation::Vertical {
                    let w = self.width.get();
                    (w, w, -1, -1)
                } else {
                    match self.child.borrow().as_ref() {
                        Some(child) => {
                            child.measure(gtk4::Orientation::Vertical, for_size)
                        }
                        None => (0, 0, -1, -1),
                    }
                }
            } else if orientation == gtk4::Orientation::Horizontal {
                let w = self.width.get();
                (w, w, -1, -1)
            } else {
                match self.child.borrow().as_ref() {
                    Some(child) => child.measure(orientation, for_size),
                    None => (0, 0, -1, -1),
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if self.rotated.get() {
                if let Some(child) = self.child.borrow().as_ref() {
                    // The child keeps its natural horizontal
                    // shape and is turned a quarter turn
                    // around the slot's centre, so its
                    // length runs down the bar; the slot's
                    // clip reveals it as the grown length
                    // opens. A left bar reads bottom to top.
                    let nat_w = child.measure(gtk4::Orientation::Horizontal, -1).1;
                    let nat_h = child.measure(gtk4::Orientation::Vertical, -1).1;
                    let transform = gtk4::gsk::Transform::new()
                        .translate(&gtk4::graphene::Point::new(
                            width as f32 / 2.0,
                            height as f32 / 2.0,
                        ))
                        .rotate(-90.0)
                        .translate(&gtk4::graphene::Point::new(
                            -(nat_w as f32) / 2.0,
                            -(nat_h as f32) / 2.0,
                        ));
                    child.allocate(nat_w.max(0), nat_h.max(0), -1, Some(transform));
                }
                return;
            }
            if let Some(child) = self.child.borrow().as_ref() {
                // The child keeps its natural width even when
                // the slot claims less; snapshot() clips it.
                // Allocated more than the natural width —
                // the cross axis of a vertical bar, where the
                // slot stretches to the pill's width — the
                // child centres in the extra room instead of
                // hugging the slot's left edge. Along the
                // bar's own axis the slot never claims more
                // than the child, so the shift stays zero
                // there and the grow reveal is unchanged.
                let natural = child.measure(gtk4::Orientation::Horizontal, height).1;
                let shift = ((width - natural) / 2).max(0);
                let transform = if shift > 0 {
                    Some(
                        gtk4::gsk::Transform::new()
                            .translate(&gtk4::graphene::Point::new(shift as f32, 0.0)),
                    )
                } else {
                    None
                };
                child.allocate(natural.max(0), height, baseline, transform);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let rect = gtk4::graphene::Rect::new(
                0.0,
                0.0,
                obj.width() as f32,
                obj.height() as f32,
            );
            snapshot.push_clip(&rect);
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            snapshot.pop();
        }
    }

    glib::wrapper! {
        pub struct GrowSlotWidget(ObjectSubclass<GrowSlot>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl GrowSlotWidget {
        pub fn new(child: &impl glib::object::IsA<gtk4::Widget>) -> Self {
            let obj: Self = glib::Object::new();
            let widget = child.as_ref().clone();
            widget.set_parent(&obj);
            *obj.imp().child.borrow_mut() = Some(widget.upcast::<gtk4::Widget>());
            obj
        }

        pub fn set_grow_width(&self, w: i32) {
            self.imp().width.set(w);
            self.queue_resize();
        }

        pub fn set_rotated(&self, rotated: bool) {
            self.imp().rotated.set(rotated);
            self.queue_resize();
        }
    }
}

/// A widget that caps its child's claimed length along
/// one axis. Island mode shrink-wraps the bar, so a long
/// chip can stretch it past the screen edge; CSS
/// max-width/max-height cannot help there because the
/// children's minimum sizes win over the cap. This
/// wrapper clamps the measure itself, so the window
/// stops at the cap and the content squeezes/clips
/// inside instead of leaving the monitor.
pub(crate) mod cap_slot {
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    pub struct CapSlot {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub max_len: Cell<i32>,
        pub vertical: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CapSlot {
        const NAME: &'static str = "JmlCapSlot";
        type Type = CapSlotWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CapSlot {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for CapSlot {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().as_ref().cloned() else {
                return (0, 0, -1, -1);
            };
            let (min, nat, min_base, nat_base) = child.measure(orientation, for_size);
            let long_axis = (orientation == gtk4::Orientation::Vertical) == self.vertical.get();
            if long_axis && self.max_len.get() > 0 {
                let cap = self.max_len.get();
                (min.min(cap), nat.min(cap), min_base, nat_base)
            } else {
                (min, nat, min_base, nat_base)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let rect = gtk4::graphene::Rect::new(
                0.0,
                0.0,
                obj.width() as f32,
                obj.height() as f32,
            );
            snapshot.push_clip(&rect);
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            snapshot.pop();
        }
    }

    glib::wrapper! {
        pub struct CapSlotWidget(ObjectSubclass<CapSlot>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl CapSlotWidget {
        pub fn new(child: &impl glib::object::IsA<gtk4::Widget>) -> Self {
            let obj: Self = glib::Object::new();
            let widget = child.as_ref().clone();
            widget.set_parent(&obj);
            *obj.imp().child.borrow_mut() = Some(widget.upcast::<gtk4::Widget>());
            obj
        }

        pub fn set_cap(&self, max_len: i32, vertical: bool) {
            self.imp().max_len.set(max_len);
            self.imp().vertical.set(vertical);
            self.queue_resize();
        }
    }
}

pub(crate) fn icon_theme() -> gtk4::IconTheme {
    match gdk::Display::default() {
        Some(display) => gtk4::IconTheme::for_display(&display),
        None => gtk4::IconTheme::default(),
    }
}

/// Hand freed heap pages back to the OS. glibc's allocator
/// keeps released arenas mapped, so after a known spike (a
/// wallpaper decode, an overview session) the process keeps
/// REPORTING the peak long after the memory is free. Called
/// only at those funnels; it is not a periodic janitor.
pub(crate) fn trim_heap() {
    unsafe {
        libc::malloc_trim(0);
    }
}

pub(crate) fn cmd_out(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub(crate) fn cmd_run(program: &str, args: &[&str]) {
    let _ = Command::new(program).args(args).output();
}

/// Fire-and-forget variant of cmd_run for UI-thread
/// callers that must not wait on the child (the
/// Control Center slider applies): the child is
/// spawned detached with its output dropped, so a
/// slow wpctl or brightnessctl can no longer hitch
/// the interface.
pub(crate) fn cmd_spawn(program: &str, args: &[&str]) {
    let _ = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

