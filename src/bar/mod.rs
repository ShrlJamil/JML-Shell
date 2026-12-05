//! The bottom bar itself: the layer-shell window
//! on the primary monitor, its generated CSS, and
//! the assembly of every surface that lives on
//! it — the left workspace/title widget, the
//! start button and centred task group, the media
//! chip, and the right status cluster — plus the
//! live application of the Bar settings page
//! (mode, transparency, height, icon size, widget
//! visibility, fullscreen autohide).
//!
//! Submodules hold the bar's surfaces:
//! left (workspace/title), tasks (the centred
//! group), status (the right cluster), popovers
//! (battery and clock/calendar).

pub mod left;
pub mod popovers;
pub mod status;
pub mod tasks;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CenterBox, CssProvider, Image, Label,
    Orientation,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::apps::{
    collect_apps, load_launch_counts, load_pins, load_search_history, State,
};
use crate::assets::{asset_texture, start_icon_texture, tint_key};
use crate::{
    capture, clipboard, cmd_out, cmd_run, control_center, hypr, ipc, overview, panels,
    pin_to_primary, settings, start_menu, superkey, tray, wallpaper, SHELL_CSS,
};
use crate::hypr::{Client, HyprEvent};
use left::{build_left_widget, update_left};
use status::{
    build_battery_widget, build_caps_chip, build_mic_button, build_status_cluster,
    update_clock_pair,
};
use tasks::refresh;

pub(crate) const BAR_HEIGHT: i32 = 48;

thread_local! {
    static BAR_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    /// The bar widgets whose glyphs are baked textures
    /// (microphone, battery, the status cluster): a
    /// palette regeneration pokes them through
    /// refresh_bar_theme so they re-bake under the new
    /// colours immediately.
    static BAR_REFRESHERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}/// The bar family's colours, generated from the current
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
    // The Bar page's draft settings ride along in the
    // generated CSS: background alpha when transparency
    // is on, and rounded corners in float / island mode.
    let cfg = crate::barcfg::get();
    let bar_bg_css = if cfg.transparency {
        rgba(t.panel_bg, cfg.opacity as f32 / 100.0)
    } else {
        t.panel_bg.css()
    };
    let bar_radius = match cfg.mode {
        crate::barcfg::BarMode::Attached => 0,
        _ => 18,
    };
    format!(
        "
window.bar-window {{ background-color: {bar_bg}; border-radius: {bar_radius}px; color: {text}; }}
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
        bar_bg = bar_bg_css,
        bar_radius = bar_radius,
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
    BAR_REFRESHERS.with(|list| {
        for f in list.borrow().iter() {
            f();
        }
    });
}

/// The live bar's moving parts, registered by build_bar
/// so the Settings Bar page can reshape the bar without
/// a restart.
struct BarUi {
    window: ApplicationWindow,
    bar: CenterBox,
    left: GtkBox,
    mic: Button,
    battery: Button,
    clock: Button,
    state: Rc<RefCell<State>>,
    tasks: GtkBox,
    start_box: GtkBox,
    center_zone: GtkBox,
    system_zone: GtkBox,
    spacer_left: GtkBox,
    spacer_right: GtkBox,
}

thread_local! {
    static BAR_UI: RefCell<Option<BarUi>> = const { RefCell::new(None) };
}

/// Apply the Bar page's settings to the live bar: the
/// generated CSS (alpha + corner radius), the layer
/// anchors and margins for the mode, the height, the
/// widget visibility toggles, and a task rebuild for
/// the icon size.
pub(crate) fn apply_bar_settings() {
    let cfg = crate::barcfg::get();
    refresh_bar_theme();
    BAR_UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else {
            return;
        };
        match cfg.mode {
            crate::barcfg::BarMode::Attached => {
                ui.window.set_anchor(Edge::Left, true);
                ui.window.set_anchor(Edge::Right, true);
                ui.window.set_margin(Edge::Left, 0);
                ui.window.set_margin(Edge::Right, 0);
                ui.window.set_margin(Edge::Bottom, 0);
            }
            crate::barcfg::BarMode::Float => {
                ui.window.set_anchor(Edge::Left, true);
                ui.window.set_anchor(Edge::Right, true);
                ui.window.set_margin(Edge::Left, 10);
                ui.window.set_margin(Edge::Right, 10);
                ui.window.set_margin(Edge::Bottom, 10);
            }
            crate::barcfg::BarMode::Island => {
                ui.window.set_anchor(Edge::Left, false);
                ui.window.set_anchor(Edge::Right, false);
                ui.window.set_margin(Edge::Left, 0);
                ui.window.set_margin(Edge::Right, 0);
                ui.window.set_margin(Edge::Bottom, 10);
            }
        }
        // Island packs its groups tighter (Sahrul's
        // call), but the bar's edge margins stay as
        // they are in every mode, the right cluster
        // keeps its normal internal spacing, and the
        // app group gets an empty spacer on both sides
        // (22px, Island only) so the cluster boundary
        // still reads: without it the mic sat right
        // against the last app icon and looked like
        // one of the apps.
        let island = cfg.mode == crate::barcfg::BarMode::Island;
        ui.start_box.set_spacing(if island { 6 } else { 10 });
        ui.center_zone.set_spacing(if island { 2 } else { 4 });
        ui.tasks.set_spacing(if island { 2 } else { 4 });
        let spacer_w = if island { 22 } else { 0 };
        ui.spacer_left.set_size_request(spacer_w, -1);
        ui.spacer_right.set_size_request(spacer_w, -1);
        ui.bar.set_size_request(-1, cfg.height);
        ui.left.set_visible(cfg.show_workspace);
        ui.mic.set_visible(cfg.show_mic);
        ui.battery.set_visible(cfg.show_battery);
        ui.clock.set_visible(cfg.show_clock);
        crate::tray::refresh_visibility();
        crate::media::poke_chip_refresh();
        refresh(&ui.state, &ui.tasks);
    });
}

/// Cheap live previews for the Bar page's sliders:
/// each touches only the one visible property, so a
/// drag can run them per motion tick. The full
/// apply_bar_settings (CSS, anchors, visibility, task
/// rebuild) runs once when the drag commits.
pub(crate) fn preview_bar_opacity() {
    refresh_bar_theme();
}

pub(crate) fn preview_bar_height() {
    let cfg = crate::barcfg::get();
    BAR_UI.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            ui.bar.set_size_request(-1, cfg.height);
        }
    });
}

pub(crate) fn preview_bar_icons() {
    BAR_UI.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            refresh(&ui.state, &ui.tasks);
        }
    });
}

pub(crate) fn build_bar(app: &Application) {
    crate::media::start();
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
    clipboard::start();
    superkey::start();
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
    panels::register("start-menu", start_menu.hide.clone());
    // One toggle shared by the start button and the IPC handler,
    // so both paths also keep the button's open highlight in sync.
    // The toggle itself lives in the start menu now, where it
    // drives the open/close animation.
    let toggle_start_menu: Rc<dyn Fn()> = start_menu.toggle.clone();
    {
        let toggle = toggle_start_menu.clone();
        menu_button.connect_clicked(move |_| toggle());
    }
    {
        // Bare-Super taps toggle the same menu. They
        // are detected by the shell's own keyboard
        // watcher: Hyprland never dispatches a bind
        // whose key is Super itself (proven on real
        // hardware 2026-12-05, see superkey/mod.rs),
        // so there is deliberately no compositor bind
        // for this any more.
        if let Some(rx) = superkey::taps() {
            let toggle = toggle_start_menu.clone();
            glib::MainContext::default().spawn_local(async move {
                while rx.recv().await.is_ok() {
                    toggle();
                }
            });
        }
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
    let cc_toggle = cc.toggle.clone();
    let cc_is_open = cc.is_open.clone();
    let cluster_refresh = cluster.refresh.clone();
    let cc_window_notify = cc_window.clone();
    panels::register("control-center", cc.hide.clone());
    cc_button.connect_clicked(move |_| {
        if cc_is_open() && cc_on_notifs() {
            // The panel is open on the notifications page: the
            // pill just switches it back to the Control Center.
            cc_refresh();
            return;
        }
        cc_toggle();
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
    // Caps Lock chip: appears next to the mic while
    // Caps is engaged (polled from the keyboard LED).
    let caps_chip = build_caps_chip();
    system_zone.append(&caps_chip);
    let (battery_widget, battery_refresh) = build_battery_widget();
    battery_refresh();
    {
        let app = app.clone();
        let anchor = battery_widget.clone();
        let bar = window.clone();
        battery_widget
            .connect_clicked(move |_| popovers::toggle_battery(&app, &anchor, &bar));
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
    {
        // refresh_bar_theme pokes these on every palette
        // regeneration, so the tinted glyphs re-bake with
        // the new colours at once instead of whenever
        // their next poll happens to land.
        BAR_REFRESHERS.with(|list| {
            let mut list = list.borrow_mut();
            list.push(mic_refresh.clone());
            list.push(battery_refresh.clone());
            list.push(cluster.refresh.clone());
            let menu_icon2 = menu_icon.clone();
            let start_refresh: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(mark) = start_icon_texture() {
                    menu_icon2.set_paintable(Some(&mark));
                }
            });
            list.push(start_refresh);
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

    // Start slot: the workspace widget, then the
    // media chip (MPRIS) to its right — the placement
    // Sahrul specified, left of the centred apps.
    let media_chip = crate::media::build_bar_chip(app, &window);
    let start_box = GtkBox::new(Orientation::Horizontal, 10);
    start_box.append(&left_widget.widget);
    start_box.append(&media_chip);
    // Empty spacers flanking the centred app group,
    // widened only in Island mode (see apply_bar_settings).
    let spacer_left = GtkBox::new(Orientation::Horizontal, 0);
    spacer_left.set_size_request(0, -1);
    start_box.append(&spacer_left);
    let spacer_right = GtkBox::new(Orientation::Horizontal, 0);
    spacer_right.set_size_request(0, -1);
    system_zone.prepend(&spacer_right);

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Horizontal);
    bar.set_start_widget(Some(&start_box));
    bar.set_center_widget(Some(&center_zone));
    bar.set_end_widget(Some(&system_zone));
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    bar.set_margin_top(4);
    bar.set_margin_bottom(4);

    BAR_UI.with(|slot| {
        *slot.borrow_mut() = Some(BarUi {
            window: window.clone(),
            bar: bar.clone(),
            left: left_widget.widget.clone(),
            mic: mic_button.clone(),
            battery: battery_widget.clone(),
            clock: clock_button.clone(),
            state: state.clone(),
            tasks: tasks.clone(),
            start_box: start_box.clone(),
            center_zone: center_zone.clone(),
            system_zone: system_zone.clone(),
            spacer_left: spacer_left.clone(),
            spacer_right: spacer_right.clone(),
        });
    });
    apply_bar_settings();
    {
        // Auto-hide while a window is fullscreen (Bar
        // page toggle): a slow poll of the active
        // window's fullscreen flag.
        let win = window.clone();
        glib::timeout_add_seconds_local(2, move || {
            let cfg = crate::barcfg::get();
            if cfg.autohide_fullscreen {
                let fs = hypr::active_fullscreen();
                if win.is_visible() == fs {
                    win.set_visible(!fs);
                }
            } else if !win.is_visible() {
                win.set_visible(true);
            }
            glib::ControlFlow::Continue
        });
    }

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
        const OSD_NAMES: [&str; 7] = [
            "volume-off",
            "volume-low",
            "volume-medium",
            "volume-high",
            "brightness-low",
            "brightness-medium",
            "brightness-high",
        ];
        let osd_textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> =
            Rc::new(RefCell::new(
                OSD_NAMES
                    .iter()
                    .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
                    .collect(),
            ));
        let osd_built = Rc::new(Cell::new(tint_key()));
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
            if osd_built.get() != tint_key() {
                *osd_textures.borrow_mut() = OSD_NAMES
                    .iter()
                    .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
                    .collect();
                osd_built.set(tint_key());
            }
            let osd_textures = osd_textures.borrow();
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
    let cc_power_ipc = cc.open_power.clone();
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
            } else if let Some(page) = command.strip_prefix("settings ") {
                settings::open_settings_at(match page {
                    "display" => "display",
                    "about" => "about",
                    _ => "appearance",
                });
            } else if let Some(mode) = command.strip_prefix("capture ") {
                capture::handle(&app_ipc, mode);
            } else if command == "power-menu" {
                cc_power_ipc();
            } else if command == "toggle-overview" {
                overview::toggle(&app_ipc);
            }
        }
    });
}