// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Current form: two slim bars. The top bar is deliberately unlike
// any other shell's: it carries only the active window's class on
// the left and the clock on the right. The bottom bar is the
// taskbar: a task area in the centre and the system zone (Control
// Center cluster + notifications button) on the right. The task area
// mixes pinned apps (from ~/.config/jml-shell/config.json) with
// running unpinned apps, one button per app, and follows the click
// behaviour Noctalia documents for its dock: no windows launches the
// app, one window focuses it, several windows cycle through them;
// clicking the focused app just re-activates it (Hyprland has no
// minimized state to toggle). App icons are drawn monochrome: each
// icon is desaturated and tinted with the shell's light foreground,
// luminance preserved, so the row reads as one family of glyphs.
//
// The Control Center is a draft ported from the old Quickshell panel:
// Wi-Fi, Bluetooth and Dark Mode tiles and the Brightness and Sound
// sliders are wired to the same system tools the QML services used;
// the Night Light, Power Profile and Caffeine tiles are visual
// placeholders for now. Its trigger is a port of the Quickshell
// StatusCluster: Wi-Fi, Bluetooth and volume glyphs in one pill
// button, each following live system state. The Bluetooth and volume
// glyphs are the Quickshell project's own svgrepo assets under
// assets/ (black silhouettes there, tinted light here, the way the
// QML ColorOverlay recoloured them); Wi-Fi uses icon-theme names.
//
// The bar is event-driven: Hyprland's event socket says when windows
// open, close, move, or change focus, and only then is state
// refreshed. Timers exist for the clock and the status glyphs only.

mod hypr;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CenterBox, CssProvider, Grid, Image,
    Label, Orientation, Scale, ToggleButton,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use hypr::{Client, HyprEvent};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

const APP_ID: &str = "dev.sahruljamil.JMLShell";
const BAR_HEIGHT: i32 = 48;
const ICON_SIZE: i32 = 30;
/// The shell's light foreground; app icons and the bundled glyphs are
/// both tinted with it so the bar reads as one colour family.
const TINT: (f32, f32, f32) = (237.0, 237.0, 237.0);

const SHELL_CSS: &str = "
window.bar-window { background-color: #1d1f23; border-top: 1px solid rgba(255,255,255,0.07); }
window.topbar-window { background-color: #1d1f23; border-bottom: 1px solid rgba(255,255,255,0.07); }
window.cc-window { background: transparent; }
.win-title { font-size: 12px; font-weight: 600; }
.clock { font-size: 12.5px; font-weight: 600; }
.notif-empty { font-size: 12px; opacity: 0.6; }
.flat-btn { background: transparent; border: none; box-shadow: none; padding: 8px 0; border-radius: 999px; }
.flat-btn:hover { background: rgba(255,255,255,0.12); }
.flat-btn.cc-open { background: rgba(110,150,210,0.40); }
.flat-btn.cc-open:hover { background: rgba(110,150,210,0.50); }
.cluster-btn { padding: 5px 10px; }
.task-button { background: transparent; border: none; box-shadow: none; outline: none; padding: 3px 7px 1px 7px; border-radius: 10px; }
.task-button:hover { background: rgba(255,255,255,0.10); }
.dot { border-radius: 999px; background: transparent; }
.dot-run { background: rgba(255,255,255,0.40); }
.dot-focus { background: #f2f2f2; }
.cc-panel { background-color: #26282c; border-radius: 18px; padding: 16px; }
.cc-title { font-size: 15px; font-weight: bold; }
.cc-tile { background: rgba(255,255,255,0.06); border: none; box-shadow: none; border-radius: 12px; padding: 10px 6px; }
.cc-tile:checked { background: rgba(110,150,210,0.45); }
.cc-tile-label { font-size: 12px; }
.cc-slider-label { font-size: 12px; }
";

fn main() {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_bar);
    app.run();
}

/// Pin a layer window to the laptop panel. Layer surfaces are not
/// windows, so the compositor's monitor rule for the app does not
/// apply and GTK otherwise picks an output on its own (it chose the
/// external monitor). The shell's home is eDP-1, like the old
/// Quickshell bar which only ever lived on the primary display.
fn pin_to_primary(window: &ApplicationWindow) {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let monitors = display.monitors();
    let mut first: Option<gdk::Monitor> = None;
    for i in 0..monitors.n_items() {
        let Some(item) = monitors.item(i) else { continue };
        let Ok(monitor) = item.downcast::<gdk::Monitor>() else {
            continue;
        };
        if first.is_none() {
            first = Some(monitor.clone());
        }
        if monitor.connector().as_deref() == Some("eDP-1") {
            window.set_monitor(Some(&monitor));
            return;
        }
    }
    if let Some(monitor) = first {
        window.set_monitor(Some(&monitor));
    }
}

fn build_bar(app: &Application) {
    let provider = CssProvider::new();
    provider.load_from_data(SHELL_CSS);
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    // ---------- Control Center panel ----------
    let cc = build_control_center(app);
    let notif = build_notifications(app);

    // ---------- Top bar: window class left, clock right ----------
    let top_window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Top Bar")
        .build();
    top_window.add_css_class("topbar-window");
    top_window.init_layer_shell();
    pin_to_primary(&top_window);
    top_window.set_namespace(Some("jml-shell-topbar"));
    top_window.set_layer(Layer::Top);
    top_window.set_anchor(Edge::Left, true);
    top_window.set_anchor(Edge::Right, true);
    top_window.set_anchor(Edge::Top, true);
    top_window.set_anchor(Edge::Bottom, false);
    top_window.auto_exclusive_zone_enable();

    let title_label = Label::new(None);
    title_label.add_css_class("win-title");
    title_label.set_halign(gtk4::Align::Start);
    title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    let clock = Label::new(None);
    clock.add_css_class("clock");
    update_clock(&clock);
    let clock_ref = clock.downgrade();
    glib::timeout_add_seconds_local(1, move || match clock_ref.upgrade() {
        Some(label) => {
            update_clock(&label);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });

    let top_bar_box = CenterBox::new();
    top_bar_box.set_orientation(Orientation::Horizontal);
    top_bar_box.set_start_widget(Some(&title_label));
    top_bar_box.set_end_widget(Some(&clock));
    top_bar_box.set_margin_start(12);
    top_bar_box.set_margin_end(12);
    top_bar_box.set_margin_top(3);
    top_bar_box.set_margin_bottom(3);
    top_window.set_child(Some(&top_bar_box));
    top_window.present();

    // ---------- Bottom bar ----------
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();
    window.add_css_class("bar-window");
    window.init_layer_shell();
    pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-bar"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.auto_exclusive_zone_enable();

    let db = collect_apps();
    let pins = load_pins(&db);
    let state = Rc::new(RefCell::new(State {
        db,
        pins,
        active_address: hypr::active_address(),
        ..Default::default()
    }));

    // Left: empty for now; the launcher/menu returns here later.
    let menu_box = GtkBox::new(Orientation::Horizontal, 0);

    // Centre: the task area.
    let tasks = GtkBox::new(Orientation::Horizontal, 4);
    tasks.set_halign(gtk4::Align::Center);
    tasks.set_valign(gtk4::Align::Center);

    // Right: the Control Center pill over the status cluster, then
    // the notifications button. The two panels share the same corner
    // above the bar, so they are exclusive: opening one closes the
    // other.
    let cluster = build_status_cluster();
    (cluster.refresh)();

    let notif_button = Button::new();
    notif_button.add_css_class("flat-btn");
    notif_button.add_css_class("cluster-btn");
    notif_button.set_child(Some(&bell_image()));
    notif_button.set_tooltip_text(Some("Notifications"));

    let cc_button = Button::new();
    cc_button.add_css_class("flat-btn");
    cc_button.add_css_class("cluster-btn");
    cc_button.set_child(Some(&cluster.widget));
    cc_button.set_tooltip_text(Some("Control Center"));
    let cc_window = cc.window.clone();
    let cc_refresh = cc.refresh.clone();
    let cluster_refresh = cluster.refresh.clone();
    let notif_window_for_cc = notif.window.clone();
    let notif_button_for_cc = notif_button.clone();
    cc_button.connect_clicked(move |btn| {
        let show = !cc_window.is_visible();
        if show {
            notif_window_for_cc.set_visible(false);
            notif_button_for_cc.remove_css_class("cc-open");
            cc_refresh();
        } else {
            // The panel may have changed radio or volume state.
            cluster_refresh();
        }
        cc_window.set_visible(show);
        // The pill carries an active background while its panel is open.
        if show {
            btn.add_css_class("cc-open");
        } else {
            btn.remove_css_class("cc-open");
        }
    });

    let notif_window = notif.window.clone();
    let cc_window_for_notif = cc.window.clone();
    let cc_button_for_notif = cc_button.clone();
    notif_button.connect_clicked(move |btn| {
        let show = !notif_window.is_visible();
        if show {
            cc_window_for_notif.set_visible(false);
            cc_button_for_notif.remove_css_class("cc-open");
        }
        notif_window.set_visible(show);
        if show {
            btn.add_css_class("cc-open");
        } else {
            btn.remove_css_class("cc-open");
        }
    });

    // Radios and volume also change outside the panel (volume keys,
    // network drops); a slow timer keeps the glyphs honest.
    let timer_refresh = cluster.refresh.clone();
    glib::timeout_add_seconds_local(10, move || {
        timer_refresh();
        glib::ControlFlow::Continue
    });

    let system_zone = GtkBox::new(Orientation::Horizontal, 8);
    system_zone.set_valign(gtk4::Align::Center);
    system_zone.append(&cc_button);
    system_zone.append(&notif_button);

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Horizontal);
    bar.set_start_widget(Some(&menu_box));
    bar.set_center_widget(Some(&tasks));
    bar.set_end_widget(Some(&system_zone));
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    bar.set_margin_top(4);
    bar.set_margin_bottom(4);

    window.set_child(Some(&bar));
    window.present();

    // Initial population, then live updates from the event socket.
    refresh(&state, &tasks, &title_label);
    let (tx, rx) = async_channel::unbounded::<HyprEvent>();
    std::thread::spawn(move || hypr::event_listener(tx));
    let state_events = state.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(event) = rx.recv().await {
            match event {
                HyprEvent::WindowsChanged => refresh(&state_events, &tasks, &title_label),
                HyprEvent::ActiveChanged(address) => {
                    state_events.borrow_mut().active_address = address;
                    refresh(&state_events, &tasks, &title_label);
                }
            }
        }
    });
}

// ---------- Task area ----------

struct AppEntry {
    /// Desktop-file basename without ".desktop", lowercased.
    id: String,
    name: String,
    icon: gio::Icon,
    info: gio::AppInfo,
}

#[derive(Default)]
struct AppDb {
    /// Desktop id -> entry.
    by_id: HashMap<String, Rc<AppEntry>>,
    /// Any matchable window-class key (desktop id or StartupWMClass,
    /// lowercased) -> entry.
    by_class: HashMap<String, Rc<AppEntry>>,
}

#[derive(Default)]
struct State {
    /// Group keys of running unpinned apps in first-seen order; the
    /// task area follows this order so buttons never jump around when
    /// focus changes.
    order: Vec<String>,
    clients: Vec<Client>,
    active_address: String,
    db: AppDb,
    /// Pinned desktop ids, in config order.
    pins: Vec<String>,
    /// Group key -> monochrome icon texture, rendered once per app.
    tinted: RefCell<HashMap<String, gdk::Texture>>,
}

/// Index the installed desktop files. A window's class is matched to
/// an app by the desktop-file basename or by the file's
/// StartupWMClass (VS Code's class is "Code" while its file is
/// com.microsoft.VSCode.desktop; without this the pin and the window
/// would never meet).
fn collect_apps() -> AppDb {
    let mut db = AppDb::default();
    for info in gio::AppInfo::all() {
        let Some(id_full) = info.id() else { continue };
        let file_name = id_full.rsplit('/').next().unwrap_or(&id_full).to_string();
        // Strip exactly one ".desktop" suffix: trim_end_matches would
        // also eat the ".desktop" inside org.telegram.desktop.desktop.
        let base = file_name
            .strip_suffix(".desktop")
            .unwrap_or(&file_name)
            .to_lowercase();
        let Some(icon) = info.icon() else { continue };
        if db.by_id.contains_key(&base) {
            continue;
        }
        let entry = Rc::new(AppEntry {
            id: base.clone(),
            name: info.name().to_string(),
            icon,
            info,
        });
        db.by_class.insert(base.clone(), entry.clone());
        if let Some(wm) = startup_wm_class(&file_name) {
            db.by_class.entry(wm.to_lowercase()).or_insert_with(|| entry.clone());
        }
        db.by_id.insert(base, entry);
    }
    db
}

/// Read StartupWMClass out of a desktop file, searching the usual
/// applications directories.
fn startup_wm_class(file_name: &str) -> Option<String> {
    let mut dirs = vec![
        std::path::PathBuf::from("/usr/share/applications"),
        std::path::PathBuf::from("/usr/local/share/applications"),
        std::path::PathBuf::from("/var/lib/flatpak/exports/share/applications"),
    ];
    if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        dirs.insert(0, std::path::PathBuf::from(data).join("applications"));
    } else if let Some(home) = std::env::var_os("HOME") {
        dirs.insert(
            0,
            std::path::PathBuf::from(home).join(".local/share/applications"),
        );
    }
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join(file_name)) else {
            continue;
        };
        for line in text.lines() {
            if let Some(value) = line.trim().strip_prefix("StartupWMClass=") {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ShellConfig {
    pinned: Vec<String>,
}

/// Pinned apps come from ~/.config/jml-shell/config.json. On first
/// run the file is created with the everyday apps that are actually
/// installed, so it can be edited by hand from then on.
fn load_pins(db: &AppDb) -> Vec<String> {
    let path = glib::user_config_dir()
        .join("jml-shell")
        .join("config.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(cfg) = serde_json::from_str::<ShellConfig>(&text) {
            return cfg
                .pinned
                .iter()
                .map(|id| {
                    let raw = id.to_lowercase();
                    if db.by_id.contains_key(&raw) {
                        raw
                    } else {
                        raw.strip_suffix(".desktop")
                            .unwrap_or(&raw)
                            .to_string()
                    }
                })
                .collect();
        }
    }
    let defaults = [
        "firefox",
        "kitty",
        "com.microsoft.vscode",
        "org.gnome.nautilus",
        "org.telegram.desktop",
    ];
    let mut pins: Vec<String> = Vec::new();
    for id in defaults {
        if db.by_id.contains_key(id) {
            pins.push(id.to_string());
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&ShellConfig { pinned: pins.clone() }) {
        let _ = std::fs::write(&path, text);
    }
    pins
}

/// The group a window belongs to: its app's desktop id when the class
/// resolves to an installed app, else the lowercased class itself.
fn group_key(db: &AppDb, class: &str) -> String {
    let lower = class.to_lowercase();
    db.by_class
        .get(&lower)
        .map(|entry| entry.id.clone())
        .unwrap_or(lower)
}

/// Re-read the window list, rebuild the task buttons, and update
/// the top bar's window-class label.
fn refresh(state: &Rc<RefCell<State>>, tasks: &GtkBox, title: &Label) {
    let clients = hypr::query_clients();

    // (group key, entry if known, windows) in display order: pins in
    // config order first, then running unpinned apps first-seen.
    let mut entries: Vec<(String, Option<Rc<AppEntry>>, Vec<Client>)> = Vec::new();
    {
        let mut st = state.borrow_mut();
        st.clients = clients;

        let mut groups: HashMap<String, Vec<Client>> = HashMap::new();
        for client in &st.clients {
            groups
                .entry(group_key(&st.db, &client.class))
                .or_default()
                .push(client.clone());
        }

        // Maintain first-seen order over unpinned groups only; pinned
        // groups take their order from the config instead.
        let live_unpinned: Vec<String> = groups
            .keys()
            .filter(|key| !st.pins.contains(*key))
            .cloned()
            .collect();
        for key in &live_unpinned {
            if !st.order.contains(key) {
                st.order.push(key.clone());
            }
        }
        st.order.retain(|key| live_unpinned.contains(key));

        // The active window may have closed; drop a stale highlight.
        if !st.clients.iter().any(|c| c.address == st.active_address) {
            st.active_address.clear();
        }

        for pin in &st.pins {
            let entry = st.db.by_id.get(pin).cloned();
            let windows = groups.remove(pin).unwrap_or_default();
            entries.push((pin.clone(), entry, windows));
        }
        let order = st.order.clone();
        for key in order {
            let Some(windows) = groups.remove(&key) else {
                continue;
            };
            let entry = st.db.by_id.get(&key).cloned();
            entries.push((key, entry, windows));
        }
    }

    while let Some(child) = tasks.first_child() {
        tasks.remove(&child);
    }

    let theme = gtk4::IconTheme::for_display(&tasks.display());
    for (key, entry, mut windows) in entries {
        windows.sort_by_key(|c| c.focus_history);
        let running = !windows.is_empty();
        let active_address = state.borrow().active_address.clone();
        let is_active = running && windows.iter().any(|c| c.address == active_address);

        let image = task_icon(state, &theme, &key, entry.as_deref());
        image.set_pixel_size(ICON_SIZE);

        let dot = GtkBox::new(Orientation::Horizontal, 0);
        dot.add_css_class("dot");
        if is_active {
            dot.add_css_class("dot-focus");
            dot.set_size_request(14, 4);
        } else if running {
            dot.add_css_class("dot-run");
            dot.set_size_request(5, 4);
        } else {
            dot.set_size_request(5, 4);
        }
        dot.set_halign(gtk4::Align::Center);

        let content = GtkBox::new(Orientation::Vertical, 2);
        content.append(&image);
        content.append(&dot);

        let button = Button::new();
        button.add_css_class("task-button");
        button.set_child(Some(&content));
        button.set_focusable(false);
        if !running {
            button.set_opacity(0.55);
        } else if !is_active {
            button.set_opacity(0.85);
        }
        let tooltip = match (entry.as_ref(), windows.first()) {
            (_, Some(window)) => window.title.clone(),
            (Some(app), None) => app.name.clone(),
            (None, None) => key.clone(),
        };
        button.set_tooltip_text(Some(&tooltip));

        let addresses: Vec<String> = windows.iter().map(|c| c.address.clone()).collect();
        let state_click = state.clone();
        let launch = entry.clone();
        button.connect_clicked(move |_| {
            if addresses.is_empty() {
                // Pinned and not running: launch it.
                if let Some(app) = &launch {
                    let files: &[gio::File] = &[];
                    let _ = app
                        .info
                        .launch(files, Option::<&gio::AppLaunchContext>::None);
                }
                return;
            }
            // Noctalia's rule: one window focuses it, several cycle
            // to the window after the focused one.
            let active = state_click.borrow().active_address.clone();
            let target = match addresses.iter().position(|a| a == &active) {
                Some(pos) if addresses.len() > 1 => {
                    addresses[(pos + 1) % addresses.len()].clone()
                }
                _ => addresses[0].clone(),
            };
            hypr::focus_window(&target);
        });

        tasks.append(&button);
    }

    // The top bar shows the active window's class, nothing else.
    let st = state.borrow();
    let title_text = st
        .clients
        .iter()
        .find(|c| c.address == st.active_address)
        .map(|c| c.class.clone())
        .unwrap_or_default();
    title.set_text(&title_text);
}

/// The monochrome icon for one task button: the app's own icon,
/// desaturated and tinted, cached per group key. Falls back to the
/// colour icon when the pixels cannot be reached (e.g. a resource
/// icon with no file behind it).
fn task_icon(
    state: &Rc<RefCell<State>>,
    theme: &gtk4::IconTheme,
    key: &str,
    entry: Option<&AppEntry>,
) -> Image {
    if let Some(texture) = state.borrow().tinted.borrow().get(key) {
        return Image::from_paintable(Some(texture));
    }
    let icon = entry.map(|app| app.icon.clone()).or_else(|| {
        theme
            .has_icon(key)
            .then(|| gio::ThemedIcon::new(key).upcast::<gio::Icon>())
    });
    if let Some(icon) = icon {
        if let Some(texture) = tint_icon(theme, &icon) {
            state
                .borrow()
                .tinted
                .borrow_mut()
                .insert(key.to_string(), texture.clone());
            return Image::from_paintable(Some(&texture));
        }
        return Image::from_gicon(&icon);
    }
    Image::from_icon_name("application-x-executable")
}

/// Desaturate an icon and tint it with the shell foreground, keeping
/// its internal luminance contrasts (scaled into 30%..100% of the
/// tint) so dark parts of an icon stay visible on the dark bar.
fn tint_icon(theme: &gtk4::IconTheme, icon: &gio::Icon) -> Option<gdk::Texture> {
    let paintable = theme.lookup_by_gicon(
        icon,
        64,
        1,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    let path = paintable.file()?.path()?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 64, 64, true).ok()?;
    let pixbuf = if pixbuf.has_alpha() {
        pixbuf
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()?
    };
    let width = pixbuf.width();
    let height = pixbuf.height();
    let channels = pixbuf.n_channels() as usize;
    if channels < 4 {
        return None;
    }
    let rowstride = pixbuf.rowstride() as usize;
    // Safety: the pixbuf outlives the slice, which is only read.
    let src = unsafe { pixbuf.pixels() };
    let (tr, tg, tb) = TINT;
    let mut out = vec![0u8; rowstride * height as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = y * rowstride + x * channels;
            let lum = (0.299 * src[i] as f32
                + 0.587 * src[i + 1] as f32
                + 0.114 * src[i + 2] as f32)
                / 255.0;
            let f = 0.30 + 0.70 * lum;
            out[i] = (tr * f) as u8;
            out[i + 1] = (tg * f) as u8;
            out[i + 2] = (tb * f) as u8;
            out[i + 3] = src[i + 3];
        }
    }
    let processed = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(out),
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width,
        height,
        rowstride as i32,
    );
    Some(gdk::Texture::for_pixbuf(&processed))
}

// ---------- Status cluster ----------

/// One tinted glyph texture from the bundled Quickshell assets.
fn asset_texture(name: &str) -> Option<gdk::Texture> {
    let bytes: &[u8] = match name {
        "bluetooth-off" => include_bytes!("../assets/bluetooth-off-svgrepo-com.svg"),
        "bluetooth-on" => include_bytes!("../assets/bluetooth-on-svgrepo-com.svg"),
        "bluetooth-signal" => include_bytes!("../assets/bluetooth-signal-svgrepo-com.svg"),
        "bluetooth-connect" => include_bytes!("../assets/bluetooth-connect-svgrepo-com.svg"),
        "volume-off" => include_bytes!("../assets/volume-off-svgrepo-com.svg"),
        "volume-low" => include_bytes!("../assets/volume-low-svgrepo-com.svg"),
        "volume-medium" => include_bytes!("../assets/volume-medium-svgrepo-com.svg"),
        "volume-high" => include_bytes!("../assets/volume-high-svgrepo-com.svg"),
        _ => return None,
    };
    let stream = gtk4::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(bytes));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        64,
        64,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    let pixbuf = if pixbuf.has_alpha() {
        pixbuf
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()?
    };
    // The svgrepo glyphs are black silhouettes; the QML shell tinted
    // them with a ColorOverlay, here the tint is baked into the pixels.
    let width = pixbuf.width();
    let height = pixbuf.height();
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    // Safety: the pixbuf outlives the slice, which is only read.
    let src = unsafe { pixbuf.pixels() };
    let (tr, tg, tb) = TINT;
    let mut out = vec![0u8; rowstride * height as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = y * rowstride + x * channels;
            out[i] = tr as u8;
            out[i + 1] = tg as u8;
            out[i + 2] = tb as u8;
            out[i + 3] = src[i + 3];
        }
    }
    let processed = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(out),
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width,
        height,
        rowstride as i32,
    );
    Some(gdk::Texture::for_pixbuf(&processed))
}

struct StatusCluster {
    widget: GtkBox,
    refresh: Rc<dyn Fn()>,
}

/// The Control Center trigger: Wi-Fi, Bluetooth and volume glyphs in
/// a row inside one pill button (the Quickshell bar's status cluster),
/// each following live system state.
fn build_status_cluster() -> StatusCluster {
    let widget = GtkBox::new(Orientation::Horizontal, 6);
    widget.set_valign(gtk4::Align::Center);

    let wifi = Image::from_icon_name("network-wireless-symbolic");
    wifi.set_pixel_size(17);
    let bluetooth = Image::new();
    bluetooth.set_pixel_size(17);
    let volume = Image::new();
    volume.set_pixel_size(17);
    widget.append(&wifi);
    widget.append(&bluetooth);
    widget.append(&volume);

    let textures: std::collections::HashMap<&'static str, gdk::Texture> = [
        "bluetooth-off",
        "bluetooth-on",
        "bluetooth-signal",
        "volume-off",
        "volume-low",
        "volume-medium",
        "volume-high",
    ]
    .iter()
    .filter_map(|name| asset_texture(name).map(|t| (*name, t)))
    .collect();

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        // Wi-Fi: theme glyph by radio, connection and signal level,
        // dimmed while the radio is off, as in the QML cluster.
        let radio_on = cmd_out("nmcli", &["radio", "wifi"]).as_deref() == Some("enabled");
        if !radio_on {
            wifi.set_icon_name(Some("network-wireless-disabled-symbolic"));
            wifi.set_opacity(0.45);
        } else {
            wifi.set_opacity(1.0);
            let signal = cmd_out(
                "nmcli",
                &["-t", "-f", "IN-USE,SIGNAL", "device", "wifi", "list", "--rescan", "no"],
            )
            .and_then(|out| {
                out.lines()
                    .find(|line| line.starts_with('*'))
                    .and_then(|line| line.split(':').nth(1).and_then(|s| s.parse::<i32>().ok()))
            });
            let glyph = match signal {
                None => "network-wireless-offline-symbolic",
                Some(s) if s >= 75 => "network-wireless-signal-excellent-symbolic",
                Some(s) if s >= 50 => "network-wireless-signal-good-symbolic",
                Some(s) if s >= 25 => "network-wireless-signal-ok-symbolic",
                Some(s) if s > 0 => "network-wireless-signal-weak-symbolic",
                Some(_) => "network-wireless-signal-none-symbolic",
            };
            wifi.set_icon_name(Some(glyph));
        }

        // Bluetooth: the glyph itself carries the state.
        let powered = cmd_out("bluetoothctl", &["show"])
            .map(|out| out.contains("Powered: yes"))
            .unwrap_or(false);
        let bt_name = if !powered {
            "bluetooth-off"
        } else if cmd_out("bluetoothctl", &["devices", "Connected"])
            .map(|out| !out.is_empty())
            .unwrap_or(false)
        {
            "bluetooth-signal"
        } else {
            "bluetooth-on"
        };
        if let Some(texture) = textures.get(bt_name) {
            bluetooth.set_paintable(Some(texture));
        }

        // Volume: level bands and mute, as in the QML cluster.
        let vol_name = match cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
            Some(out) => {
                let level = out
                    .split_whitespace()
                    .nth(1)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let pct = (level * 100.0) as i32;
                if out.contains("MUTED") || pct <= 0 {
                    "volume-off"
                } else if pct < 34 {
                    "volume-low"
                } else if pct < 67 {
                    "volume-medium"
                } else {
                    "volume-high"
                }
            }
            None => "volume-off",
        };
        if let Some(texture) = textures.get(vol_name) {
            volume.set_paintable(Some(texture));
        }
    });

    StatusCluster { widget, refresh }
}

// ---------- Control Center ----------

struct ControlCenter {
    window: ApplicationWindow,
    refresh: Rc<dyn Fn()>,
}

/// Build the (initially hidden) Control Center panel window. It opens
/// above the bar's right end, under the status cluster that triggers
/// it.
fn build_control_center(app: &Application) -> ControlCenter {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Control Center")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-control-center"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.set_anchor(Edge::Left, false);
    window.set_margin(Edge::Right, 8);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 8);

    let panel = GtkBox::new(Orientation::Vertical, 12);
    panel.add_css_class("cc-panel");
    panel.set_width_request(324);

    let title = Label::new(Some("Control Center"));
    title.add_css_class("cc-title");
    title.set_halign(gtk4::Align::Start);
    panel.append(&title);

    // Tiles: two columns, in the Quickshell panel's order.
    let theme = icon_theme();
    let grid = Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(8);
    grid.set_column_homogeneous(true);

    let wifi = tile(&theme, "network-wireless-symbolic", "Wi-Fi");
    wifi.connect_clicked(|btn| {
        let arg = if btn.is_active() { "on" } else { "off" };
        cmd_run("nmcli", &["radio", "wifi", arg]);
    });
    let bluetooth = tile(&theme, "bluetooth-symbolic", "Bluetooth");
    bluetooth.connect_clicked(|btn| {
        let arg = if btn.is_active() { "on" } else { "off" };
        cmd_run("bluetoothctl", &["power", arg]);
    });
    let dark = tile(&theme, "dark-mode-symbolic", "Dark Mode");
    dark.connect_clicked(|btn| {
        let value = if btn.is_active() {
            "prefer-dark"
        } else {
            "prefer-light"
        };
        cmd_run(
            "gsettings",
            &["set", "org.gnome.desktop.interface", "color-scheme", value],
        );
    });
    // Visual placeholders in this draft.
    let night = tile(&theme, "night-light-symbolic", "Night Light");
    let power = tile(&theme, "power-profile-balanced-symbolic", "Power Profile");
    let caffeine = tile(&theme, "coffee-symbolic", "Caffeine");

    grid.attach(&wifi, 0, 0, 1, 1);
    grid.attach(&bluetooth, 1, 0, 1, 1);
    grid.attach(&dark, 0, 1, 1, 1);
    grid.attach(&night, 1, 1, 1, 1);
    grid.attach(&power, 0, 2, 1, 1);
    grid.attach(&caffeine, 1, 2, 1, 1);
    panel.append(&grid);

    // Sliders.
    let refreshing = Rc::new(Cell::new(false));
    let brightness = slider_row("Brightness");
    {
        let guard = refreshing.clone();
        brightness.connect_value_changed(move |scale| {
            if !guard.get() {
                cmd_run("brightnessctl", &["set", &format!("{}%", scale.value() as i32)]);
            }
        });
    }
    let sound = slider_row("Sound");
    {
        let guard = refreshing.clone();
        sound.connect_value_changed(move |scale| {
            if !guard.get() {
                let level = format!("{:.2}", scale.value() / 100.0);
                cmd_run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &level]);
            }
        });
    }
    panel.append(&slider_box("Brightness", &brightness));
    panel.append(&slider_box("Sound", &sound));

    window.set_child(Some(&panel));
    window.set_visible(false);

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        refreshing.set(true);
        wifi.set_active(cmd_out("nmcli", &["radio", "wifi"]).as_deref() == Some("enabled"));
        bluetooth.set_active(
            cmd_out("bluetoothctl", &["show"])
                .map(|out| out.contains("Powered: yes"))
                .unwrap_or(false),
        );
        dark.set_active(
            cmd_out("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"])
                .map(|out| out.contains("prefer-dark"))
                .unwrap_or(false),
        );
        if let Some(pct) = cmd_out("brightnessctl", &["-m"]).and_then(|out| {
            out.split(',')
                .nth(3)
                .and_then(|f| f.trim().trim_end_matches('%').parse::<f64>().ok())
        }) {
            brightness.set_value(pct);
        }
        if let Some(vol) = cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).and_then(|out| {
            out.split_whitespace()
                .nth(1)
                .and_then(|f| f.parse::<f64>().ok())
        }) {
            sound.set_value(vol * 100.0);
        }
        refreshing.set(false);
    });

    ControlCenter { window, refresh }
}

struct NotificationPanel {
    window: ApplicationWindow,
}

/// The notifications panel draft: same corner and chrome as the
/// Control Center, empty state for now — the notification service
/// that feeds it is a later step.
fn build_notifications(app: &Application) -> NotificationPanel {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Notifications")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-notifications"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.set_anchor(Edge::Left, false);
    window.set_margin(Edge::Right, 8);
    window.set_margin(Edge::Bottom, BAR_HEIGHT + 8);

    let panel = GtkBox::new(Orientation::Vertical, 12);
    panel.add_css_class("cc-panel");
    panel.set_width_request(324);

    let title = Label::new(Some("Notifications"));
    title.add_css_class("cc-title");
    title.set_halign(gtk4::Align::Start);
    panel.append(&title);

    let empty = Label::new(Some("No notifications"));
    empty.add_css_class("notif-empty");
    empty.set_halign(gtk4::Align::Start);
    panel.append(&empty);

    window.set_child(Some(&panel));
    window.set_visible(false);

    NotificationPanel { window }
}

/// The display's icon theme. (IconTheme::default() is not bound to
/// a display and only sees GTK's built-in fallback icons — that is
/// why name lookups against the user's theme silently failed.)
fn icon_theme() -> gtk4::IconTheme {
    match gdk::Display::default() {
        Some(display) => gtk4::IconTheme::for_display(&display),
        None => gtk4::IconTheme::default(),
    }
}

/// The bell glyph for the notifications button, from whichever name
/// the active icon theme carries.
fn bell_image() -> Image {
    let theme = icon_theme();
    for name in [
        "bell",
        "bell-symbolic",
        "notification-symbolic",
        "notifications-symbolic",
        "user-notifications-symbolic",
        "dialog-information-symbolic",
    ] {
        if theme.has_icon(name) {
            let image = Image::from_icon_name(name);
            image.set_pixel_size(17);
            return image;
        }
    }
    Image::new()
}

/// One Control Center tile: optional symbolic icon over a label.
fn tile(theme: &gtk4::IconTheme, icon_name: &str, label: &str) -> ToggleButton {
    let content = GtkBox::new(Orientation::Vertical, 4);
    if theme.has_icon(icon_name) {
        let image = Image::from_icon_name(icon_name);
        image.set_pixel_size(20);
        image.set_halign(gtk4::Align::Center);
        content.append(&image);
    }
    let text = Label::new(Some(label));
    text.add_css_class("cc-tile-label");
    text.set_halign(gtk4::Align::Center);
    content.append(&text);

    let button = ToggleButton::new();
    button.add_css_class("cc-tile");
    button.set_child(Some(&content));
    button.set_focusable(false);
    button
}

fn slider_row(_label: &str) -> Scale {
    let scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale
}

fn slider_box(label: &str, scale: &Scale) -> GtkBox {
    let row = GtkBox::new(Orientation::Vertical, 2);
    let text = Label::new(Some(label));
    text.add_css_class("cc-slider-label");
    text.set_halign(gtk4::Align::Start);
    row.append(&text);
    row.append(scale);
    row
}

fn cmd_out(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn cmd_run(program: &str, args: &[&str]) {
    let _ = Command::new(program).args(args).output();
}

fn update_clock(label: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    let text = now.format("%H:%M").expect("format clock");
    label.set_text(&text);
}
