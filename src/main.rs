// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Current form: one bar. The top bar (active window class on
// the left, clock on the right) was removed on the user's call:
// the layout is a single Windows-style taskbar, with the window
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

mod control_center;
mod hypr;
mod ipc;
mod overview;
mod palette;
mod popovers;
mod start_menu;
mod search;
mod settings;
mod theme;
mod tray;
mod wallpaper;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CenterBox, CssProvider, GestureClick,
    Image, Label, Orientation, Popover, Separator,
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
popover.task-menu { background: transparent; box-shadow: none; }
popover.task-menu > contents { border: 1px solid rgba(255,255,255,0.09); border-radius: 10px; padding: 6px; box-shadow: 0 10px 28px rgba(0,0,0,0.5); }

window.sm-window { background: transparent; }
window.cc-window { background: transparent; }
.clock-time { font-size: 12.5px; font-weight: 600; }
.ws-name { font-size: 11px; font-weight: 700; }
.win-title-sm { font-size: 10.5px; }
.clock-date { font-size: 10.5px; }
.batt-pct { font-size: 13.5px; font-weight: 600; }
.batt-pct.low { color: #F68E66; }
.flat-btn { background: transparent; border: none; box-shadow: none; padding: 8px 10px; border-radius: 10px; }
.flat-btn.start-btn { padding: 8px 10px; border-radius: 10px; }
.side-chip { background: transparent; border-radius: 10px; }
.clock-btn { padding: 2px 10px; }
.cluster-btn { padding: 5px 10px; }
.task-button { background: transparent; border: none; box-shadow: none; outline: none; padding: 3px 7px 1px 7px; border-radius: 10px; }
.dot { border-radius: 999px; background: transparent; }
.cc-panel { background-color: #26282c; border-radius: 18px; padding: 16px; }
.cc-title { font-size: 15px; font-weight: bold; }
.cc-tile { background: rgba(255,255,255,0.06); border: none; box-shadow: none; border-radius: 12px; padding: 10px 6px; }
.cc-tile:checked { background: rgba(110,150,210,0.45); }
.cc-tile-label { font-size: 12px; }
.cc-slider-label { font-size: 12px; }
.osd-card { border-radius: 14px; padding: 12px 16px; }
.tray-card { border-radius: 16px; padding: 8px; }
.tray-icon-btn { padding: 0; border-radius: 10px; }
.tray-menu-row { padding: 6px 10px; border-radius: 8px; }
.tray-menu-row label { font-size: 13px; }
.tray-menu-sep { min-height: 1px; margin: 4px 6px; }
.osd-label { font-size: 12px; }
levelbar.osd-level trough { min-height: 6px; border-radius: 3px; }
levelbar.osd-level block.filled { border-radius: 3px; border: none; }
levelbar.osd-level block.empty { border-radius: 3px; border: none; }
";

fn main() {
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
    // IPC client mode: `jml-shell --settings` asks the
    // running shell to open (or raise) its Settings window.
    if std::env::args().any(|a| a == "--settings") {
        match ipc::send_command("settings") {
            Ok(()) => return,
            Err(e) => {
                eprintln!("jml-shell: cannot reach the running shell: {e}");
                std::process::exit(1);
            }
        }
    }
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_bar);
    app.run();
}

/// Pin a layer window to the laptop panel. Layer surfaces are not
/// windows, so the compositor's monitor rule for the app does not
/// apply and GTK otherwise picks an output on its own (it chose the
/// external monitor). The shell's home is eDP-1, like the old
/// Quickshell bar which only ever lived on the primary display.
pub(crate) fn pin_to_primary(window: &ApplicationWindow) {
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

/// The start button's icon: the user's own JMLSHELL mark
/// (white tiles, accent star), rendered from the shipped SVG
/// at 4x so it stays crisp at button size.
pub(crate) fn start_icon_texture() -> Option<gdk::Texture> {
    let bytes: &[u8] = include_bytes!("../assets/start-icon.svg");
    let stream =
        gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_static(bytes));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        96,
        96,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

thread_local! {
    static BAR_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
}

/// The bar family's colours, generated from the current
/// theme so the bar follows the wallpaper like the
/// panels do: the bar itself wears the panels' own
/// background colour (the Control Center's and the
/// start menu's), its floating cards the same, the
/// task menu one step up, and every foreground and
/// hover overlay derives from the theme's text colour
/// (near-white in dark mode, near-black in light) with
/// the accent for the open Control Center pill.
/// Reloaded by refresh_bar_theme whenever the palette
/// regenerates.
fn bar_css(t: &crate::theme::Theme) -> String {
    let rgba = |c: crate::theme::Rgb, a: f32| format!("rgba({},{},{},{a})", c.0, c.1, c.2);
    format!(
        "
window.bar-window {{ background-color: {bar_bg}; }}
popover.task-menu > contents {{ background-color: {bar_surface}; }}
.osd-card {{ background-color: {bar_bg}; }}
.tray-card {{ background-color: {bar_bg}; }}
.clock-time {{ color: {text}; }}
.ws-name {{ color: {text}; }}
.batt-pct {{ color: {text}; }}
.win-title-sm {{ color: {muted}; }}
.clock-date {{ color: {muted}; }}
.tray-menu-row label {{ color: {text}; }}
.osd-label {{ color: {text}; }}
.flat-btn:hover {{ background: {hover}; }}
.flat-btn:active {{ background: {pressed}; }}
.task-button:hover {{ background: {task_hover}; }}
.tray-icon-btn:hover {{ background-color: {soft}; }}
.tray-menu-row:hover {{ background-color: {soft}; }}
.tray-menu-sep {{ background-color: {sep}; }}
.dot-run {{ background: {run}; }}
.dot-focus {{ background: {text}; }}
.flat-btn.cc-open {{ background: {open}; }}
.flat-btn.cc-open:hover {{ background: {open_hover}; }}
levelbar.osd-level block.filled {{ background-color: {text}; }}
levelbar.osd-level block.empty {{ background-color: {empty}; }}
",
        bar_bg = t.panel_bg.css(),
        bar_surface = t.panel_surface.css(),
        text = t.text.css(),
        muted = t.text_muted.css(),
        hover = rgba(t.text, 0.12),
        pressed = rgba(t.text, 0.18),
        task_hover = rgba(t.text, 0.10),
        soft = rgba(t.text, 0.08),
        sep = rgba(t.text, 0.12),
        run = rgba(t.text, 0.40),
        open = rgba(t.active, 0.40),
        open_hover = rgba(t.active, 0.50),
        empty = rgba(t.text, 0.18),
    )
}

/// Repaint the bar family with the theme the palette
/// generator just produced; the palette module calls
/// this on every regeneration.
pub(crate) fn refresh_bar_theme() {
    BAR_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            let css = format!("{}\n{}", bar_css(&crate::theme::load_theme()), SHELL_CSS);
            provider.load_from_data(&css);
        }
    });
}

fn build_bar(app: &Application) {
    let provider = CssProvider::new();
    provider.load_from_data(&format!(
        "{}\n{}",
        bar_css(&crate::theme::load_theme()),
        SHELL_CSS
    ));
    BAR_PROVIDER.with(|slot| *slot.borrow_mut() = Some(provider.clone()));
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    // ---------- Control Center panel ----------
    let cc = control_center::build_control_center(app);

    // ---------- Wallpaper engine ----------
    // One background-layer surface per monitor, restored to
    // the saved image before anything else draws.
    let wallpaper_engine = wallpaper::WallpaperEngine::init(app);
    wallpaper_engine.restore();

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
    let launch_counts = load_launch_counts();
    let search_history = load_search_history(&launch_counts);
    let state = Rc::new(RefCell::new(State {
        db,
        pins,
        active_address: hypr::active_address(),
        launch_counts,
        search_history,
        ..Default::default()
    }));

    // Left: the start menu. Its panel is the Control Center's
    // mirror image, anchored above this button at the bar's left
    // end; the button toggles it and carries the same open-state
    // highlight as the Control Center pill.
    let start_menu = start_menu::build_start_menu(app, &state);
    let menu_box = GtkBox::new(Orientation::Horizontal, 0);
    let menu_button = Button::new();
    menu_button.add_css_class("flat-btn");
    // The start button's background is as wide as a task
    // button's (icon 24 + 10px each side = 44, matching the
    // centre apps' 30 + 7px each side), so its hover and
    // open highlight sit in proportion with the task area.
    menu_button.add_css_class("start-btn");
    let menu_icon = Image::new();
    if let Some(mark) = start_icon_texture() {
        menu_icon.set_paintable(Some(&mark));
    } else {
        menu_icon.set_icon_name(Some("view-app-grid-symbolic"));
    }
    menu_icon.set_pixel_size(24);
    menu_button.set_child(Some(&menu_icon));
    menu_button.set_tooltip_text(Some("Start menu"));
    let sm_window = start_menu.window.clone();
    let sm_refresh = start_menu.refresh.clone();
    // One toggle shared by the start button and the IPC handler,
    // so both paths also keep the button's open highlight in sync.
    let toggle_start_menu: Rc<dyn Fn()> = {
        let window = sm_window.clone();
        let refresh = sm_refresh.clone();
        Rc::new(move || {
            let show = !window.is_visible();
            if show {
                refresh();
            }
            window.set_visible(show);
        })
    };
    {
        let toggle = toggle_start_menu.clone();
        menu_button.connect_clicked(move |_| toggle());
    }
    {
        // The button's open highlight follows the window's real
        // visibility, so Escape and outside clicks (which close
        // the menu from inside menu.rs) stay in sync too.
        let button = menu_button.clone();
        sm_window.connect_notify_local(Some("visible"), move |w, _| {
            if w.is_visible() {
                button.add_css_class("cc-open");
            } else {
                button.remove_css_class("cc-open");
            }
        });
    }
    menu_box.append(&menu_button);

    // Centre: the task area.
    let tasks = GtkBox::new(Orientation::Horizontal, 4);
    tasks.set_halign(gtk4::Align::Center);
    tasks.set_valign(gtk4::Align::Center);

    // Right: the Control Center pill over the status cluster. It
    // opens the panel above the bar on its Control Center page;
    // the notifications page is a swipe away inside the panel.
    let cluster = build_status_cluster();
    (cluster.refresh)();

    let cc_button = Button::new();
    cc_button.add_css_class("flat-btn");
    cc_button.add_css_class("cluster-btn");
    cc_button.add_css_class("side-chip");
    cc_button.set_size_request(-1, 34);
    cc_button.set_child(Some(&cluster.widget));
    cc_button.set_tooltip_text(Some("Control Center"));
    let cc_window = cc.window.clone();
    let cc_refresh = cc.refresh.clone();
    let cc_on_notifs = cc.on_notifs.clone();
    let cluster_refresh = cluster.refresh.clone();
    let cc_window_notify = cc_window.clone();
    cc_button.connect_clicked(move |_| {
        if cc_window.is_visible() && cc_on_notifs() {
            // The panel is open on the notifications page: the
            // pill just switches it back to the Control Center.
            cc_refresh();
            return;
        }
        let show = !cc_window.is_visible();
        if show {
            cc_refresh();
        }
        cc_window.set_visible(show);
    });
    {
        // The pill's open highlight follows the window's real
        // visibility, so Escape and outside clicks (which close
        // the panel from inside cc.rs) stay in sync too; on
        // close the cluster re-reads radio and volume state.
        let button = cc_button.clone();
        cc_window_notify.connect_notify_local(Some("visible"), move |w, _| {
            if w.is_visible() {
                button.add_css_class("cc-open");
            } else {
                button.remove_css_class("cc-open");
                cluster_refresh();
            }
        });
    }

    // Radios and volume also change outside the panel (volume keys,
    // network drops); a slow timer keeps the glyphs honest.
    let timer_refresh = cluster.refresh.clone();
    glib::timeout_add_seconds_local(10, move || {
        timer_refresh();
        glib::ControlFlow::Continue
    });

    // The tray chevron sits left of the Control Center pill;
    // it hides itself while no StatusNotifier item is
    // registered.
    let tray = tray::build_tray(app, &window);

    // The clock ends the bar, Windows style: time over date,
    // two lines at the far right, after the Control Center
    // pill.
    let clock_box = GtkBox::new(Orientation::Vertical, 0);
    clock_box.set_valign(gtk4::Align::Center);
    let clock_time = Label::new(None);
    clock_time.add_css_class("clock-time");
    clock_time.set_halign(gtk4::Align::End);
    let clock_date = Label::new(None);
    clock_date.add_css_class("clock-date");
    clock_date.set_halign(gtk4::Align::End);
    update_clock_pair(&clock_time, &clock_date);
    clock_box.append(&clock_time);
    clock_box.append(&clock_date);
    // The clock rides in a button like the other right-side
    // widgets, so its hover background matches theirs; a
    // click opens the calendar popover.
    let clock_button = Button::new();
    clock_button.add_css_class("flat-btn");
    clock_button.add_css_class("clock-btn");
    clock_button.add_css_class("side-chip");
    clock_button.set_child(Some(&clock_box));
    clock_button.set_size_request(-1, 34);
    {
        let time_ref = clock_time.downgrade();
        let date_ref = clock_date.downgrade();
        glib::timeout_add_seconds_local(1, move || {
            match (time_ref.upgrade(), date_ref.upgrade()) {
                (Some(t), Some(d)) => {
                    update_clock_pair(&t, &d);
                    glib::ControlFlow::Continue
                }
                _ => glib::ControlFlow::Break,
            }
        });
    }

    {
        let app = app.clone();
        clock_button.connect_clicked(move |_| popovers::toggle_clock(&app));
    }

    let system_zone = GtkBox::new(Orientation::Horizontal, 8);
    system_zone.set_valign(gtk4::Align::Center);
    system_zone.append(&tray.button);
    // Microphone, then battery, then the Control Center pill:
    // the QML bar's order (mic just left of the battery), with
    // the battery immediately left of the pill as asked.
    let (mic_button, mic_refresh) = build_mic_button();
    mic_refresh();
    system_zone.append(&mic_button);
    let (battery_widget, battery_refresh) = build_battery_widget();
    battery_refresh();
    {
        let app = app.clone();
        battery_widget.connect_clicked(move |_| popovers::toggle_battery(&app));
    }
    system_zone.append(&battery_widget);
    {
        let refresh = mic_refresh.clone();
        let indicators = cluster.refresh_indicators.clone();
        glib::timeout_add_seconds_local(5, move || {
            refresh();
            indicators();
            glib::ControlFlow::Continue
        });
        let refresh = battery_refresh.clone();
        glib::timeout_add_seconds_local(30, move || {
            refresh();
            glib::ControlFlow::Continue
        });
    }
    system_zone.append(&cc_button);
    system_zone.append(&clock_button);

    // Left end: the two-row widget the user specced, workspace
    // over window title. The start button leaves the left end
    // and joins the apps in the centre, Windows 11 style.
    let left_widget = build_left_widget();

    let center_zone = GtkBox::new(Orientation::Horizontal, 4);
    center_zone.set_valign(gtk4::Align::Center);
    center_zone.append(&menu_box);
    center_zone.append(&tasks);

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Horizontal);
    bar.set_start_widget(Some(&left_widget.widget));
    bar.set_center_widget(Some(&center_zone));
    bar.set_end_widget(Some(&system_zone));
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    bar.set_margin_top(4);
    bar.set_margin_bottom(4);

    window.set_child(Some(&bar));
    window.present();

    // The screen frame (side rails and rounded corners) was
    // tried and removed on the user's verdict: only the bottom
    // bar carries a background; the top bar floats transparent.

    // Initial population, then live updates from the event socket.
    refresh(&state, &tasks);
    update_left(&state, &left_widget);
    let (tx, rx) = async_channel::unbounded::<HyprEvent>();
    std::thread::spawn(move || hypr::event_listener(tx));
    let state_events = state.clone();
    let left_events = left_widget.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(event) = rx.recv().await {
            match event {
                HyprEvent::WindowsChanged => {
                    refresh(&state_events, &tasks);
                    update_left(&state_events, &left_events);
                }
                HyprEvent::ActiveChanged(address) => {
                    state_events.borrow_mut().active_address = address;
                    refresh(&state_events, &tasks);
                    update_left(&state_events, &left_events);
                }
                HyprEvent::WorkspaceChanged => {
                    update_left(&state_events, &left_events);
                }
            }
        }
    });

    // The on-screen display for the volume and brightness keys:
    // a pill at the bottom centre, icon plus level bar plus
    // percentage, gone again after a second and a half. The
    // keys are bound to this binary's --osd client mode, which
    // lands here as an IPC command; the shell performs the
    // change itself (the same wpctl and brightnessctl calls the
    // Control Center makes) and then shows the result.
    let osd_show: Rc<dyn Fn(&str)> = {
        let window = ApplicationWindow::builder()
            .application(app)
            .title("JML Shell \u{2014} OSD")
            .build();
        window.add_css_class("cc-window");
        window.init_layer_shell();
        pin_to_primary(&window);
        window.set_namespace(Some("jml-shell-osd"));
        window.set_layer(Layer::Overlay);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Top, false);
        window.set_anchor(Edge::Left, false);
        window.set_anchor(Edge::Right, false);
        window.set_margin(Edge::Bottom, 14);
        window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::None);
        let card = GtkBox::new(Orientation::Horizontal, 10);
        card.add_css_class("osd-card");
        let icon = Image::new();
        icon.set_pixel_size(24);
        card.append(&icon);
        let level = gtk4::LevelBar::new();
        level.add_css_class("osd-level");
        level.set_min_value(0.0);
        level.set_max_value(1.0);
        level.set_value(0.0);
        level.set_size_request(160, -1);
        level.set_valign(gtk4::Align::Center);
        card.append(&level);
        let label = Label::new(Some(""));
        label.add_css_class("osd-label");
        label.set_width_chars(4);
        label.set_xalign(1.0);
        card.append(&label);
        window.set_child(Some(&card));
        window.set_visible(false);
        // The hide timer is generation-guarded, never cancelled:
        // removing an already-fired glib source panics in this
        // glib version, and a panic inside the IPC consumer
        // would silently kill it. Each show bumps the
        // generation; a timer hides the pill only when its
        // generation is still the latest.
        let hide_gen: Rc<Cell<u32>> = Rc::new(Cell::new(0));
        // The QML OSD's glyphs: the bundled volume and brightness
        // asset sets, swapped by level band, not theme icons.
        let osd_textures: std::collections::HashMap<&'static str, gdk::Texture> = [
            "volume-off",
            "volume-low",
            "volume-medium",
            "volume-high",
            "brightness-low",
            "brightness-medium",
            "brightness-high",
        ]
        .iter()
        .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
        .collect();
        Rc::new(move |kind: &str| {
            let is_volume = kind.starts_with("volume");
            match kind {
                "volume-up" => cmd_run(
                    "wpctl",
                    &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"],
                ),
                "volume-down" => cmd_run(
                    "wpctl",
                    &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%-"],
                ),
                "volume-mute" => {
                    cmd_run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                }
                "brightness-up" => cmd_run("brightnessctl", &["set", "5%+"]),
                "brightness-down" => cmd_run("brightnessctl", &["set", "5%-"]),
                _ => return,
            }
            let (fraction, muted) = if is_volume {
                let out = cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
                    .unwrap_or_default();
                let vol = out
                    .split_whitespace()
                    .nth(1)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.0);
                (vol, out.contains("MUTED"))
            } else {
                let pct = cmd_out("brightnessctl", &["-m"])
                    .and_then(|out| {
                        out.split(',')
                            .nth(3)
                            .and_then(|f| f.trim().trim_end_matches('%').parse::<f64>().ok())
                    })
                    .unwrap_or(0.0);
                (pct / 100.0, false)
            };
            let pct = (fraction * 100.0).round() as i32;
            if is_volume {
                // The QML OSD's bands: thirds, with the off
                // glyph carrying mute and zero.
                let name = if muted || pct == 0 {
                    "volume-off"
                } else if pct <= 33 {
                    "volume-low"
                } else if pct <= 66 {
                    "volume-medium"
                } else {
                    "volume-high"
                };
                if let Some(texture) = osd_textures.get(name) {
                    icon.set_paintable(Some(texture));
                }
                let text = if muted {
                    "Muted".to_string()
                } else {
                    format!("{pct}%")
                };
                label.set_text(&text);
            } else {
                let name = if pct <= 33 {
                    "brightness-low"
                } else if pct <= 66 {
                    "brightness-medium"
                } else {
                    "brightness-high"
                };
                if let Some(texture) = osd_textures.get(name) {
                    icon.set_paintable(Some(texture));
                }
                label.set_text(&format!("{pct}%"));
            }
            level.set_value(fraction.clamp(0.0, 1.0));
            window.set_visible(true);
            let generation = hide_gen.get() + 1;
            hide_gen.set(generation);
            let gen_check = hide_gen.clone();
            let win = window.clone();
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(1500),
                move || {
                    if gen_check.get() == generation {
                        win.set_visible(false);
                    }
                },
            );
        })
    };

    // IPC commands from keybinds and scripts (see src/ipc.rs):
    // the SUPER tap bind re-invokes this binary with
    // --toggle-start-menu, which lands here.
    let (ipc_tx, ipc_rx) = async_channel::unbounded::<String>();
    ipc::serve(ipc_tx);
    let toggle_ipc = toggle_start_menu.clone();
    let wallpaper_ipc = wallpaper_engine.clone();
    let app_ipc = app.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(command) = ipc_rx.recv().await {
            if command == "toggle-start-menu" {
                toggle_ipc();
            } else if let Some(kind) = command.strip_prefix("osd ") {
                osd_show(kind);
            } else if let Some(path) = command.strip_prefix("wallpaper ") {
                wallpaper_ipc.set(path);
            } else if command == "settings" {
                settings::open_settings();
            } else if command == "toggle-overview" {
                overview::toggle(&app_ipc);
            }
        }
    });
}

// ---------- Launch counts ----------

pub(crate) fn state_json_path() -> std::path::PathBuf {
    glib::user_config_dir().join("jml-shell").join("state.json")
}

fn load_launch_counts() -> HashMap<String, u64> {
    let Ok(text) = std::fs::read_to_string(state_json_path()) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return HashMap::new();
    };
    value["launch_counts"]
        .as_object()
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, n)| n.as_u64().map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default()
}

fn save_launch_counts(counts: &HashMap<String, u64>) {
    let path = state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the Control Center's keys.
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::json!({}));
    value["launch_counts"] = serde_json::json!(counts);
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&path, text);
    }
}

/// Record one launch of an app through the shell (task button,
/// task menu, start menu) for the start menu's frequent list.
pub(crate) fn note_launch(state: &Rc<RefCell<State>>, id: &str) {
    let counts = {
        let mut st = state.borrow_mut();
        *st.launch_counts.entry(id.to_string()).or_insert(0) += 1;
        st.launch_counts.clone()
    };
    save_launch_counts(&counts);
}

// ---------- Search history (frecency) ----------

/// One app's record in one history bucket: how much it was
/// launched (with decay applied at record time, capped like
/// AppProvider's recordLaunch) and when it last happened.
#[derive(Clone, Copy)]
pub(crate) struct LaunchRec {
    pub amount: f64,
    pub last: i64,
}

/// Query bucket -> desktop id -> record. The "*" bucket holds
/// launches made with an empty query; other buckets are keyed
/// by the normalised query the app was launched from. Mirrors
/// the Quickshell launcher's history shape.
pub(crate) type SearchHistory = HashMap<String, HashMap<String, LaunchRec>>;

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn load_search_history(counts: &HashMap<String, u64>) -> SearchHistory {
    let text = std::fs::read_to_string(state_json_path()).unwrap_or_default();
    let value = serde_json::from_str::<serde_json::Value>(&text).unwrap_or(serde_json::json!({}));
    if let Some(buckets) = value["search_history"].as_object() {
        let mut history = SearchHistory::new();
        for (bucket, apps) in buckets {
            let mut map = HashMap::new();
            if let Some(apps) = apps.as_object() {
                for (id, rec) in apps {
                    if let (Some(amount), Some(last)) =
                        (rec["amount"].as_f64(), rec["last"].as_i64())
                    {
                        map.insert(id.clone(), LaunchRec { amount, last });
                    }
                }
            }
            history.insert(bucket.clone(), map);
        }
        return history;
    }
    // First run with the new engine: migrate the flat launch
    // counts into the global bucket, as AppProvider's history
    // migration does, so the frecency starts warm.
    let mut history = SearchHistory::new();
    if !counts.is_empty() {
        let now = unix_now();
        history.insert(
            "*".to_string(),
            counts
                .iter()
                .map(|(id, n)| {
                    (
                        id.clone(),
                        LaunchRec {
                            amount: *n as f64,
                            last: now,
                        },
                    )
                })
                .collect(),
        );
    }
    history
}

fn save_search_history(history: &SearchHistory) {
    let path = state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the Control Center's keys.
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::json!({}));
    let buckets: serde_json::Map<String, serde_json::Value> = history
        .iter()
        .map(|(bucket, apps)| {
            let apps: serde_json::Map<String, serde_json::Value> = apps
                .iter()
                .map(|(id, rec)| {
                    (
                        id.clone(),
                        serde_json::json!({ "amount": rec.amount, "last": rec.last }),
                    )
                })
                .collect();
            (bucket.clone(), serde_json::Value::Object(apps))
        })
        .collect();
    value["search_history"] = serde_json::Value::Object(buckets);
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&path, text);
    }
}

/// Record one launch through the start menu for the search
/// frecency: AppProvider's recordLaunch, with the query the app
/// was launched from as the bucket (empty query -> "*").
pub(crate) fn note_search_launch(state: &Rc<RefCell<State>>, id: &str, query: &str) {
    let now = unix_now();
    let snapshot = {
        let mut st = state.borrow_mut();
        let q = query.trim().to_lowercase();
        let bucket_key = if q.is_empty() { "*".to_string() } else { q };
        let bucket = st.search_history.entry(bucket_key).or_default();
        match bucket.get_mut(id) {
            Some(rec) => {
                let days = ((now - rec.last).max(0) as f64) / 86_400.0;
                let decayed = rec.amount * 0.5f64.powf(days / search::HALF_LIFE_DAYS);
                rec.amount = (decayed + 1.0).min(search::CAP_AMOUNT);
                rec.last = now;
            }
            None => {
                bucket.insert(
                    id.to_string(),
                    LaunchRec {
                        amount: 1.0,
                        last: now,
                    },
                );
            }
        }
        st.search_history.clone()
    };
    save_search_history(&snapshot);
}

// ---------- Task area ----------

struct AppEntry {
    /// Desktop-file basename without ".desktop", lowercased.
    id: String,
    name: String,
    /// The desktop file's GenericName, Exec and Keywords, read
    /// by desktop_fields; the search engine scores against them.
    generic_name: String,
    exec_string: String,
    keywords: Vec<String>,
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
    /// Group key -> app icon texture, rendered once per app.
    icon_textures: RefCell<HashMap<String, gdk::Texture>>,
    /// A task button's right-click menu is open; refresh() defers
    /// while it is, because rebuilding would destroy the menu's
    /// anchor button under it.
    menu_open: bool,
    /// A refresh was deferred while a menu was open; flush it when
    /// the menu closes.
    pending_refresh: bool,
    /// Desktop id -> how often the app was launched through the
    /// shell. Feeds the start menu's frequent list; persisted
    /// merged into ~/.config/jml-shell/state.json.
    launch_counts: HashMap<String, u64>,
    /// Frecency history for the start menu's search, in the
    /// Quickshell launcher's bucketed shape; persisted merged
    /// into state.json next to the launch counts.
    search_history: SearchHistory,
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
        let fields = desktop_fields(&file_name);
        let entry = Rc::new(AppEntry {
            id: base.clone(),
            name: info.name().to_string(),
            generic_name: fields.generic_name,
            exec_string: fields.exec_string,
            keywords: fields.keywords,
            icon,
            info,
        });
        db.by_class.insert(base.clone(), entry.clone());
        if let Some(wm) = fields.wm_class {
            db.by_class.entry(wm.to_lowercase()).or_insert_with(|| entry.clone());
        }
        db.by_id.insert(base, entry);
    }
    db
}

/// The desktop-file fields the shell reads itself (gio's
/// AppInfo does not surface them): StartupWMClass for window
/// matching, and GenericName, Exec and Keywords for the search
/// engine. Only the first section ([Desktop Entry]) is read,
/// so Desktop Action entries cannot leak their own Exec lines
/// in. The first readable file in the usual applications
/// directories wins, matching desktop-file shadowing.
#[derive(Default)]
struct DesktopFields {
    wm_class: Option<String>,
    generic_name: String,
    exec_string: String,
    keywords: Vec<String>,
}

fn desktop_fields(file_name: &str) -> DesktopFields {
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
    let mut fields = DesktopFields::default();
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join(file_name)) else {
            continue;
        };
        let mut seen_section = false;
        let mut in_first = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                if seen_section {
                    break;
                }
                seen_section = true;
                in_first = t == "[Desktop Entry]";
                continue;
            }
            if !in_first {
                continue;
            }
            if let Some(value) = t.strip_prefix("StartupWMClass=") {
                fields.wm_class = Some(value.trim().to_string());
            } else if let Some(value) = t.strip_prefix("GenericName=") {
                fields.generic_name = value.trim().to_string();
            } else if let Some(value) = t.strip_prefix("Exec=") {
                if fields.exec_string.is_empty() {
                    fields.exec_string = value.trim().to_string();
                }
            } else if let Some(value) = t.strip_prefix("Keywords=") {
                fields.keywords = value
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
        return fields;
    }
    fields
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ShellConfig {
    pinned: Vec<String>,
}

/// Persist the pinned set to ~/.config/jml-shell/config.json, the
/// file load_pins reads at startup.
fn save_pins(pins: &[String]) {
    let path = glib::user_config_dir()
        .join("jml-shell")
        .join("config.json");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&ShellConfig {
        pinned: pins.to_vec(),
    }) {
        let _ = std::fs::write(&path, text);
    }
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
    save_pins(&pins);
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

/// One row of a task button's right-click menu.
fn menu_item(pop: &Popover, label: &str, f: impl Fn() + 'static) -> Button {
    let btn = Button::new();
    btn.add_css_class("qs-popbtn");
    btn.set_focusable(false);
    let l = Label::new(Some(label));
    l.set_halign(gtk4::Align::Start);
    l.set_max_width_chars(52);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    btn.set_child(Some(&l));
    let pop_ref = pop.clone();
    btn.connect_clicked(move |_| {
        pop_ref.popdown();
        f();
    });
    btn
}

/// The right-click menu for one task button: the app's windows
/// (click one to focus it), Launch when the app is not running,
/// pin or unpin, and close-all for a running app. The frame is a
/// bar-local class (the Control Center's qs-pop frame would paint
/// its palette brown around the menu); the rows reuse qs-popbtn.
fn task_menu(
    anchor: &Button,
    state: &Rc<RefCell<State>>,
    tasks: &GtkBox,
    key: &str,
    entry: Option<Rc<AppEntry>>,
    windows: Vec<(String, String)>,
    pinned: bool,
) {
    let pop = Popover::new();
    pop.set_has_arrow(false);
    pop.set_position(gtk4::PositionType::Top);
    pop.add_css_class("task-menu");
    let content = GtkBox::new(Orientation::Vertical, 2);
    content.set_size_request(180, -1);

    let mut any_above = false;
    if windows.is_empty() {
        if let Some(app) = &entry {
            let launch = app.clone();
            let launch_state = state.clone();
            let item = menu_item(&pop, "Launch", move || {
                note_launch(&launch_state, &launch.id);
                let files: &[gio::File] = &[];
                let _ = launch
                    .info
                    .launch(files, Option::<&gio::AppLaunchContext>::None);
            });
            content.append(&item);
            any_above = true;
        }
    } else {
        for (address, window_title) in &windows {
            let address = address.clone();
            let item = menu_item(&pop, window_title, move || {
                hypr::focus_window(&address);
            });
            content.append(&item);
        }
        any_above = true;
    }
    if any_above {
        let sep = Separator::new(Orientation::Horizontal);
        sep.set_margin_top(3);
        sep.set_margin_bottom(3);
        content.append(&sep);
    }

    // New window for a running app: relaunch it. Multi-window
    // apps open a fresh window; single-instance apps (Telegram)
    // just raise the window they already have.
    if !windows.is_empty() {
        if let Some(app) = &entry {
            let launch = app.clone();
            let launch_state = state.clone();
            let item = menu_item(&pop, "New window", move || {
                note_launch(&launch_state, &launch.id);
                let files: &[gio::File] = &[];
                let _ = launch
                    .info
                    .launch(files, Option::<&gio::AppLaunchContext>::None);
            });
            content.append(&item);
        }
    }

    let pin_state = state.clone();
    let pin_tasks = tasks.clone();
    let pin_key = key.to_string();
    let pin_item = menu_item(
        &pop,
        if pinned {
            "Unpin from taskbar"
        } else {
            "Pin to taskbar"
        },
        move || {
            {
                let mut st = pin_state.borrow_mut();
                if st.pins.contains(&pin_key) {
                    st.pins.retain(|p| p != &pin_key);
                } else {
                    st.pins.push(pin_key.clone());
                }
                save_pins(&st.pins);
            }
            refresh(&pin_state, &pin_tasks);
        },
    );
    content.append(&pin_item);

    if !windows.is_empty() {
        let addresses: Vec<String> = windows.iter().map(|(a, _)| a.clone()).collect();
        let close_item = menu_item(&pop, "Close all windows", move || {
            for address in &addresses {
                hypr::close_window(address);
            }
        });
        content.append(&close_item);
    }

    state.borrow_mut().menu_open = true;
    let close_state = state.clone();
    let close_tasks = tasks.clone();
    pop.connect_unmap(move |_| {
        let flush = {
            let mut st = close_state.borrow_mut();
            st.menu_open = false;
            std::mem::take(&mut st.pending_refresh)
        };
        if flush {
            refresh(&close_state, &close_tasks);
        }
    });

    pop.set_child(Some(&content));
    pop.set_parent(anchor);
    pop.popup();
}

/// Re-read the window list, rebuild the task buttons, and update
/// the top bar's window-class label.
fn refresh(state: &Rc<RefCell<State>>, tasks: &GtkBox) {
    {
        let mut st = state.borrow_mut();
        if st.menu_open {
            st.pending_refresh = true;
            return;
        }
    }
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
                    note_launch(&state_click, &app.id);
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

        // Right-click opens the app's menu (windows, pin, close).
        let gesture = GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        let menu_state = state.clone();
        let menu_tasks = tasks.clone();
        let menu_key = key.clone();
        let menu_entry = entry.clone();
        let menu_windows: Vec<(String, String)> = windows
            .iter()
            .map(|c| (c.address.clone(), c.title.clone()))
            .collect();
        let menu_pinned = state.borrow().pins.contains(&key);
        gesture.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(btn) = g
                .widget()
                .and_then(|w| w.downcast::<Button>().ok())
            {
                task_menu(
                    &btn,
                    &menu_state,
                    &menu_tasks,
                    &menu_key,
                    menu_entry.clone(),
                    menu_windows.clone(),
                    menu_pinned,
                );
            }
        });
        button.add_controller(gesture);

        tasks.append(&button);
    }

    // The active window's class is no longer displayed here:
    // it moves to the planned two-row widget at the bar's left
    // end (workspace indicator above, window title below).
}

/// "kitty" -> "Kitty"; leaves the rest of the string untouched.
fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => {
            first.to_uppercase().collect::<String>() + chars.as_str()
        }
        None => String::new(),
    }
}

/// The icon for one task button: the app's own icon in its
/// original colours, cached per group key. Falls back to the
/// themed icon untouched when the file behind it cannot be
/// reached (e.g. a resource icon with no file behind it).
fn task_icon(
    state: &Rc<RefCell<State>>,
    theme: &gtk4::IconTheme,
    key: &str,
    entry: Option<&AppEntry>,
) -> Image {
    if let Some(texture) = state.borrow().icon_textures.borrow().get(key) {
        return Image::from_paintable(Some(texture));
    }
    let icon = entry.map(|app| app.icon.clone()).or_else(|| {
        theme
            .has_icon(key)
            .then(|| gio::ThemedIcon::new(key).upcast::<gio::Icon>())
    });
    if let Some(icon) = icon {
        if let Some(texture) = icon_texture(theme, &icon) {
            state
                .borrow()
                .icon_textures
                .borrow_mut()
                .insert(key.to_string(), texture.clone());
            return Image::from_paintable(Some(&texture));
        }
        return Image::from_gicon(&icon);
    }
    Image::from_icon_name("application-x-executable")
}

/// An app icon's texture in its own colours, exactly as the
/// icon theme ships it. (The colours were faded toward grey
/// for a while; the user asked for the icons as they are.)
fn icon_texture(theme: &gtk4::IconTheme, icon: &gio::Icon) -> Option<gdk::Texture> {
    let paintable = theme.lookup_by_gicon(
        icon,
        64,
        1,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    let path = paintable.file()?.path()?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 64, 64, true).ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

// ---------- Status cluster ----------

/// One tinted glyph texture from the bundled Quickshell assets.
fn asset_texture(name: &str) -> Option<gdk::Texture> {
    asset_texture_tinted(name, TINT)
}

/// The same glyph tinted with the palette accent, for states
/// that ask for attention (battery charging or critically low,
/// the QML colour for both).
fn asset_texture_accent(name: &str) -> Option<gdk::Texture> {
    let hex = crate::theme::accent_hex();
    let channel = |i: usize| {
        hex.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .unwrap_or(246) as f32
    };
    let tint = if hex.len() == 7 && hex.starts_with('#') {
        (channel(1), channel(3), channel(5))
    } else {
        (246.0, 142.0, 102.0)
    };
    asset_texture_tinted(name, tint)
}

fn asset_texture_tinted(name: &str, tint: (f32, f32, f32)) -> Option<gdk::Texture> {
    tint_texture(&asset_pixbuf(name, 64)?, tint)
}

/// A glyph texture fitted by its painted content into a
/// common square: the bundled sets pad their canvases
/// differently, so equal pixel sizes still draw at different
/// optical sizes. The glyph is trimmed to its alpha bounding
/// box and scaled to fit the square, centred, so a row of
/// glyphs from mixed sets reads at one uniform size.
fn asset_texture_fitted(name: &str) -> Option<gdk::Texture> {
    const RENDER: i32 = 96;
    const BOX: i32 = 40;
    // The painted content fits in FIT, not the whole canvas:
    // the built-in glyphs (Wi-Fi, Bluetooth, volume) leave air
    // around themselves in their own canvases, and a glyph
    // fitted edge to edge reads visibly larger than they do.
    const FIT: i32 = 32;
    let pixbuf = asset_pixbuf(name, RENDER)?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    let src = unsafe { pixbuf.pixels() };
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if src[y as usize * rowstride + x as usize * channels + 3] >= 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < 0 {
        return None;
    }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    let cropped = pixbuf.new_subpixbuf(x0, y0, bw, bh);
    let scale = (FIT as f64 / bw as f64).min(FIT as f64 / bh as f64);
    let sw = ((bw as f64 * scale).round() as i32).max(1);
    let sh = ((bh as f64 * scale).round() as i32).max(1);
    let scaled = cropped.scale_simple(sw, sh, gtk4::gdk_pixbuf::InterpType::Bilinear)?;
    let canvas = gtk4::gdk_pixbuf::Pixbuf::new(
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        BOX,
        BOX,
    )?;
    canvas.fill(0);
    scaled.copy_area(0, 0, sw, sh, &canvas, (BOX - sw) / 2, (BOX - sh) / 2);
    tint_texture(&canvas, TINT)
}

fn asset_bytes(name: &str) -> Option<&'static [u8]> {
    let bytes: &[u8] = match name {
        "bluetooth-off" => include_bytes!("../assets/bluetooth-off-svgrepo-com.svg"),
        "bluetooth-on" => include_bytes!("../assets/bluetooth-on-svgrepo-com.svg"),
        "bluetooth-signal" => include_bytes!("../assets/bluetooth-signal-svgrepo-com.svg"),
        "bluetooth-connect" => include_bytes!("../assets/bluetooth-connect-svgrepo-com.svg"),
        "volume-off" => include_bytes!("../assets/volume-off-svgrepo-com.svg"),
        "volume-low" => include_bytes!("../assets/volume-low-svgrepo-com.svg"),
        "volume-medium" => include_bytes!("../assets/volume-medium-svgrepo-com.svg"),
        "volume-high" => include_bytes!("../assets/volume-high-svgrepo-com.svg"),
        "brightness-low" => include_bytes!("../assets/brightness-low-svgrepo-com.svg"),
        "brightness-medium" => include_bytes!("../assets/brightness-medium-svgrepo-com.svg"),
        "brightness-high" => include_bytes!("../assets/brightness-high-svgrepo-com.svg"),
        "battery-0" => include_bytes!("../assets/battery-0-svgrepo-com.svg"),
        "battery-1" => include_bytes!("../assets/battery-1-svgrepo-com.svg"),
        "battery-2" => include_bytes!("../assets/battery-2-svgrepo-com.svg"),
        "battery-3" => include_bytes!("../assets/battery-3-svgrepo-com.svg"),
        "battery-4" => include_bytes!("../assets/battery-4-svgrepo-com.svg"),
        "battery-5" => include_bytes!("../assets/battery-5-svgrepo-com.svg"),
        "battery-6" => include_bytes!("../assets/battery-6-svgrepo-com.svg"),
        "battery-7" => include_bytes!("../assets/battery-7-svgrepo-com.svg"),
        "battery-8" => include_bytes!("../assets/battery-8-svgrepo-com.svg"),
        "battery-9" => include_bytes!("../assets/battery-9-svgrepo-com.svg"),
        "battery-full" => include_bytes!("../assets/battery-full-svgrepo-com.svg"),
        "battery-charge" => include_bytes!("../assets/battery-charge-svgrepo-com.svg"),
        "coffee" => include_bytes!("../assets/coffee-svgrepo-com.svg"),
        "moon" => include_bytes!("../assets/moon-svgrepo-com.svg"),
        "bell-off" => include_bytes!("../assets/bell-off-svgrepo-com.svg"),
        "display-mode" => include_bytes!("../assets/display-mode.svg"),
        "mic-on" => include_bytes!("../assets/mic-on.svg"),
        "mic-off" => include_bytes!("../assets/mic-off.svg"),
        _ => return None,
    };
    Some(bytes)
}

fn asset_pixbuf(name: &str, size: i32) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    let bytes = asset_bytes(name)?;
    let stream = gtk4::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(bytes));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        size,
        size,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    if pixbuf.has_alpha() {
        Some(pixbuf)
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()
    }
}

fn tint_texture(pixbuf: &gtk4::gdk_pixbuf::Pixbuf, tint: (f32, f32, f32)) -> Option<gdk::Texture> {
    // The svgrepo glyphs are black silhouettes; the QML shell tinted
    // them with a ColorOverlay, here the tint is baked into the pixels.
    let width = pixbuf.width();
    let height = pixbuf.height();
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    // Safety: the pixbuf outlives the slice, which is only read.
    let src = unsafe { pixbuf.pixels() };
    let (tr, tg, tb) = tint;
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
    refresh_indicators: Rc<dyn Fn()>,
}

/// One pill indicator's animation state: where its slot
/// width is, where it is heading, and whether a tick
/// callback is already driving it.
struct IndAnim {
    slot: grow_slot::GrowSlotWidget,
    img: Image,
    full: i32,
    pos: Cell<f32>,
    goal: Cell<f32>,
    ticking: Cell<bool>,
}

/// Advance one indicator's slot by fixed steps, one per
/// frame tick (~9 ticks for the full width, about 150 ms at
/// 60 Hz). Because the step is per tick rather than per
/// elapsed time, a frame the main thread delivers late can
/// only stretch the animation by that frame; it can never
/// make the width jump two steps at once, which is what made
/// the time-based revealer growth feel catchy.
fn drive_indicator(
    anim: &Rc<IndAnim>,
    indicators: &GtkBox,
    all: &[Rc<IndAnim>],
    wifi_gap: &Image,
) {
    if anim.ticking.get() {
        return;
    }
    anim.ticking.set(true);
    let anim = anim.clone();
    let indicators = indicators.clone();
    let all: Vec<Rc<IndAnim>> = all.to_vec();
    let wifi_gap = wifi_gap.clone();
    let slot = anim.slot.clone();
    slot.add_tick_callback(move |_, _| {
        let step = (anim.full as f32 / 9.0).max(1.0);
        let pos = anim.pos.get();
        let goal = anim.goal.get();
        let next = if (goal - pos).abs() <= step {
            goal
        } else if goal > pos {
            pos + step
        } else {
            pos - step
        };
        anim.pos.set(next);
        anim.slot.set_grow_width(next.round() as i32);
        // The gap between the indicators and the Wi-Fi glyph
        // rides on the glyph's margin, driven here in the
        // same fixed steps (it follows the most-grown slot),
        // so it never lands as a discrete jump at either end.
        let frac = all
            .iter()
            .map(|a| {
                if a.full > 0 {
                    a.pos.get() / a.full as f32
                } else {
                    0.0
                }
            })
            .fold(0.0f32, f32::max);
        wifi_gap.set_margin_start((6.0 * frac).round() as i32);
        if next == goal {
            anim.ticking.set(false);
            if goal > 0.0 {
                // Fully grown: only now may the glyph appear.
                anim.img.set_opacity(1.0);
            } else {
                anim.slot.set_visible(false);
                if all.iter().all(|a| !a.slot.is_visible()) {
                    indicators.set_visible(false);
                }
            }
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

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
            if orientation == gtk4::Orientation::Horizontal {
                let w = self.width.get();
                (w, w, -1, -1)
            } else {
                match self.child.borrow().as_ref() {
                    Some(child) => child.measure(orientation, for_size),
                    None => (0, 0, -1, -1),
                }
            }
        }

        fn size_allocate(&self, _width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                // The child keeps its natural width even when
                // the slot claims less; snapshot() clips it.
                let natural = child.measure(gtk4::Orientation::Horizontal, height).1;
                child.allocate(natural.max(0), height, baseline, None);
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
    }
}

/// The Control Center trigger: Wi-Fi, Bluetooth and volume glyphs in
/// a row inside one pill button (the Quickshell bar's status cluster),
/// each following live system state.
/// The first battery under /sys/class/power_supply, as
/// (percent, status): the widget's whole data source.
fn read_battery() -> Option<(i32, String)> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("BAT") {
            let percent: i32 = std::fs::read_to_string(entry.path().join("capacity"))
                .ok()?
                .trim()
                .parse()
                .ok()?;
            let status = std::fs::read_to_string(entry.path().join("status"))
                .unwrap_or_default();
            return Some((percent, status.trim().to_string()));
        }
    }
    None
}

/// The bar's battery widget, a port of the QML BatteryWidget:
/// the Microsoft Fluent glyph ladder from the bundled assets
/// (battery-0 .. battery-9 in 10% floor steps, battery-full
/// at 100, the charge glyph while charging), accent-tinted
/// while charging or critically low (discharging at 15% or
/// under), with the percentage beside the glyph. The QML
/// A click opens the battery popover (the popovers
/// module), which shows the estimate and health rows.
fn build_battery_widget() -> (Button, Rc<dyn Fn()>) {
    let widget = GtkBox::new(Orientation::Horizontal, 3);
    widget.set_valign(gtk4::Align::Center);
    let image = Image::new();
    image.set_pixel_size(24);
    let label = Label::new(None);
    label.add_css_class("batt-pct");
    widget.append(&image);
    widget.append(&label);

    const NAMES: [&str; 12] = [
        "battery-0",
        "battery-1",
        "battery-2",
        "battery-3",
        "battery-4",
        "battery-5",
        "battery-6",
        "battery-7",
        "battery-8",
        "battery-9",
        "battery-full",
        "battery-charge",
    ];
    let white: std::collections::HashMap<&'static str, gdk::Texture> = NAMES
        .iter()
        .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
        .collect();
    let accent: std::collections::HashMap<&'static str, gdk::Texture> = NAMES
        .iter()
        .filter_map(|n| asset_texture_accent(n).map(|t| (*n, t)))
        .collect();

    let button = Button::new();
    button.add_css_class("flat-btn");
    button.add_css_class("cluster-btn");
    button.add_css_class("side-chip");
    button.set_child(Some(&widget));
    button.set_size_request(-1, 34);
    let refresh: Rc<dyn Fn()> = {
        let widget = button.clone();
        Rc::new(move || {
            let Some((percent, status)) = read_battery() else {
                widget.set_visible(false);
                return;
            };
            widget.set_visible(true);
            let charging = status == "Charging";
            let low = status == "Discharging" && percent <= 15;
            let name: &str = if charging {
                "battery-charge"
            } else if percent >= 100 {
                "battery-full"
            } else {
                match (percent.clamp(0, 99)) / 10 {
                    0 => "battery-0",
                    1 => "battery-1",
                    2 => "battery-2",
                    3 => "battery-3",
                    4 => "battery-4",
                    5 => "battery-5",
                    6 => "battery-6",
                    7 => "battery-7",
                    8 => "battery-8",
                    _ => "battery-9",
                }
            };
            let texture = if charging || low {
                accent.get(name).or_else(|| white.get(name))
            } else {
                white.get(name)
            };
            if let Some(texture) = texture {
                image.set_paintable(Some(texture));
            }
            label.set_text(&format!("{percent}%"));
            if low {
                label.add_css_class("low");
            } else {
                label.remove_css_class("low");
            }
        })
    };
    (button, refresh)
}

/// The bar's microphone indicator, a port of the QML one: the
/// bundled mic glyph (on / off by the default source's mute),
/// and a click toggles that mute through wpctl, the same call
/// the Control Center's audio code makes.
fn build_mic_button() -> (Button, Rc<dyn Fn()>) {
    let button = Button::new();
    button.add_css_class("flat-btn");
    button.add_css_class("side-chip");
    button.set_size_request(-1, 34);
    button.set_tooltip_text(Some("Toggle microphone mute"));
    let image = Image::new();
    image.set_pixel_size(18);
    button.set_child(Some(&image));
    let textures: std::collections::HashMap<&'static str, gdk::Texture> = ["mic-on", "mic-off"]
        .iter()
        .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
        .collect();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let muted = cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
            .map(|out| out.contains("MUTED"))
            .unwrap_or(false);
        let name = if muted { "mic-off" } else { "mic-on" };
        if let Some(texture) = textures.get(name) {
            image.set_paintable(Some(texture));
        }
    });
    {
        let refresh = refresh.clone();
        button.connect_clicked(move |_| {
            let _ = std::process::Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            let refresh = refresh.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                refresh()
            });
        });
    }
    (button, refresh)
}

fn build_status_cluster() -> StatusCluster {
    // Spacing 0 with the gaps carried as margins on the status
    // glyphs instead: when the indicators box hides at the end
    // of a shrink, a box spacing would vanish with it in one
    // frame and snap the pill's tail; a margin on a glyph that
    // stays costs nothing when the box goes.
    let widget = GtkBox::new(Orientation::Horizontal, 0);
    widget.set_valign(gtk4::Align::Center);

    // Glyph sizes from the QML cluster: Wi-Fi 23, Bluetooth 19,
    // volume 21 (all three sat at a too-small 17 before).
    let wifi = Image::from_icon_name("network-wireless-symbolic");
    wifi.set_pixel_size(23);
    let bluetooth = Image::new();
    bluetooth.set_pixel_size(19);
    let volume = Image::new();
    volume.set_pixel_size(21);

    // Persistent-feature indicators: glyphs for the Control
    // Center toggles that stay on (Caffeine, Mirror, Night
    // Light, Focus), shown ahead of the status glyphs; the
    // pill widens to fit however many are active.
    let indicators = GtkBox::new(Orientation::Horizontal, 6);
    indicators.set_valign(gtk4::Align::Center);
    indicators.set_visible(false);
    widget.append(&indicators);
    // One grow slot per persistent feature, in the grid's
    // order. The slot is a custom clip widget whose claimed
    // width the grow animation drives directly; GtkRevealer's
    // own animation is time-based, so a busy frame makes it
    // skip ahead and the growth lands in uneven lurches. Here
    // every frame tick advances the width by one fixed step,
    // so a late frame only makes the animation a frame
    // longer, never jumpier. Textures are content-fitted, so
    // the four glyphs read at one uniform size despite their
    // sets padding their canvases differently.
    let mut ind_slots: Vec<Rc<IndAnim>> = Vec::new();
    for name in ["coffee", "display-mode", "moon", "bell-off"] {
        let img = Image::new();
        img.set_pixel_size(20);
        // The glyph itself stays invisible until the pill has
        // finished growing into its new width; the animation
        // driver fades it in at the end.
        img.set_opacity(0.0);
        if let Some(tex) = asset_texture_fitted(name) {
            img.set_paintable(Some(&tex));
        }
        let full = img.measure(gtk4::Orientation::Horizontal, -1).1;
        let slot = grow_slot::GrowSlotWidget::new(&img);
        slot.set_visible(false);
        indicators.append(&slot);
        ind_slots.push(Rc::new(IndAnim {
            slot,
            img,
            full,
            pos: Cell::new(0.0),
            goal: Cell::new(0.0),
            ticking: Cell::new(false),
        }));
    }
    let ind_prev = Rc::new(RefCell::new([false; 4]));
    // Applying a state set is pure UI work (slots and tick
    // callbacks); probing the system for it spawns processes.
    // The two are kept apart so the Control Center's real-time
    // hook, which already knows the states, can apply them
    // without a single spawn stalling the grow animation.
    let apply_indicators: Rc<dyn Fn([bool; 4])> = {
        let indicators = indicators.clone();
        let slots = ind_slots.clone();
        let wifi_gap = wifi.clone();
        Rc::new(move |states| {
            let mut prev = ind_prev.borrow_mut();
            for (i, anim) in slots.iter().enumerate() {
                if states[i] == prev[i] {
                    continue;
                }
                if states[i] {
                    indicators.set_visible(true);
                    anim.slot.set_visible(true);
                    anim.goal.set(anim.full as f32);
                } else {
                    anim.img.set_opacity(0.0);
                    anim.goal.set(0.0);
                }
                drive_indicator(anim, &indicators, &slots, &wifi_gap);
            }
            *prev = states;
        })
    };

    // The probing refresh, for the paths with no better
    // informant (startup, panel close, the slow poll): it
    // derives the states from the same sources the Control
    // Center reads — the inhibit process for Caffeine, the
    // monitors' mirrorOf for Mirror, the hyprsunset process
    // for Night Light, the shared state file for Focus — and
    // feeds them to apply_indicators.
    let refresh_indicators: Rc<dyn Fn()> = {
        let apply = apply_indicators.clone();
        Rc::new(move || {
            let caffeine = cmd_out("pgrep", &["-f", "Caffeine active"]).is_some();
            let mirror = cmd_out("hyprctl", &["monitors", "all", "-j"])
                .and_then(|out| serde_json::from_str::<serde_json::Value>(&out).ok())
                .and_then(|v| v.as_array().cloned())
                .map(|arr| {
                    arr.iter().any(|m| {
                        let mo = &m["mirrorOf"];
                        !(mo.is_null()
                            || mo.as_str() == Some("none")
                            || mo.as_str() == Some("")
                            || mo.as_i64() == Some(-1))
                    })
                })
                .unwrap_or(false);
            let night = cmd_out("pgrep", &["-x", "hyprsunset"]).is_some();
            let focus = std::fs::read_to_string(state_json_path())
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|v| v["dnd"].as_bool())
                .unwrap_or(false);
            apply([caffeine, mirror, night, focus]);
        })
    };
    // Real-time: the Control Center applies its flips the
    // moment they happen, states included, no probing.
    crate::control_center::set_persistent_hook(apply_indicators);

    bluetooth.set_margin_start(6);
    volume.set_margin_start(6);
    widget.append(&wifi);
    widget.append(&bluetooth);
    widget.append(&volume);

    let textures: std::collections::HashMap<&'static str, gdk::Texture> = [
        "bluetooth-off",
        "bluetooth-on",
        "bluetooth-signal",
        "bluetooth-connect",
        "volume-off",
        "volume-low",
        "volume-medium",
        "volume-high",
    ]
    .iter()
    .filter_map(|name| asset_texture(name).map(|t| (*name, t)))
    .collect();

    let refresh_indicators_main = refresh_indicators.clone();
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
        // A connected device takes the connect glyph, as in the
        // QML cluster (the signal glyph there means scanning,
        // which this cluster does not track).
        let bt_name = if !powered {
            "bluetooth-off"
        } else if cmd_out("bluetoothctl", &["devices", "Connected"])
            .map(|out| !out.is_empty())
            .unwrap_or(false)
        {
            "bluetooth-connect"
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
        refresh_indicators_main();
    });

    StatusCluster {
        widget,
        refresh,
        refresh_indicators,
    }
}


pub(crate) fn icon_theme() -> gtk4::IconTheme {
    match gdk::Display::default() {
        Some(display) => gtk4::IconTheme::for_display(&display),
        None => gtk4::IconTheme::default(),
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

/// The bar's left-end widget: two stacked labels, the active
/// workspace over the active window's title.
#[derive(Clone)]
struct LeftWidget {
    widget: GtkBox,
    workspace: Label,
    title: Label,
}

fn build_left_widget() -> LeftWidget {
    let widget = GtkBox::new(Orientation::Vertical, 0);
    widget.set_valign(gtk4::Align::Center);
    let workspace = Label::new(Some("Workspace 1"));
    workspace.add_css_class("ws-name");
    workspace.set_halign(gtk4::Align::Start);
    let title = Label::new(Some("Desktop"));
    title.add_css_class("win-title-sm");
    title.set_halign(gtk4::Align::Start);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(30);
    widget.append(&workspace);
    widget.append(&title);
    LeftWidget {
        widget,
        workspace,
        title,
    }
}

/// Refresh the left widget's two lines from live state: the
/// workspace id is queried fresh (switches are rare), the
/// title comes from the tracked active window, with "Desktop"
/// when nothing is focused.
fn update_left(state: &Rc<RefCell<State>>, left: &LeftWidget) {
    left.workspace
        .set_text(&format!("Workspace {}", hypr::active_workspace()));
    let st = state.borrow();
    let title = st
        .clients
        .iter()
        .find(|c| c.address == st.active_address)
        .map(|c| c.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Desktop".to_string());
    left.title.set_text(&title);
}

fn update_clock_pair(time: &Label, date: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    time.set_text(&now.format("%H:%M").expect("format clock"));
    // Day and month names are mapped by hand in English (the
    // shell's UI language for now): glib formats in the process
    // locale, which is not guaranteed to match either.
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // glib counts Monday as 1 through Sunday as 7; the table
    // starts at Sunday.
    let dow = (now.day_of_week() % 7) as usize;
    let month = (now.month() - 1).clamp(0, 11) as usize;
    date.set_text(&format!(
        "{}, {} {}",
        DAYS[dow],
        now.day_of_month(),
        MONTHS[month]
    ));
}
