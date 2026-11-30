// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Current form: a slim left sidebar. The top holds the menu label, the
// bottom is the system zone: a Control Center button above the clock.
// The Control Center is a first draft ported from the old Quickshell
// panel: Wi-Fi, Bluetooth and Dark Mode tiles and the Brightness and
// Sound sliders are wired to the same system tools the QML services
// used; the Night Light, Power Profile and Caffeine tiles are visual
// placeholders for now. Its trigger icon is the Quickshell project's
// own controls-symbolic.svg, kept under assets/.

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CenterBox, CssProvider, Grid, Image,
    Label, Orientation, Scale, ToggleButton,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;

const APP_ID: &str = "dev.sahruljamil.JMLShell";
const SIDEBAR_WIDTH: i32 = 52;

const SHELL_CSS: &str = "
window.cc-window { background: transparent; }
.flat-btn { background: transparent; border: none; box-shadow: none; padding: 4px; }
.flat-btn:hover { background: rgba(255,255,255,0.08); border-radius: 8px; }
.cc-panel { background-color: #26282c; border-radius: 18px; padding: 16px; }
.cc-title { font-size: 15px; font-weight: bold; }
.cc-tile { background: rgba(255,255,255,0.06); border: none; box-shadow: none; border-radius: 12px; padding: 10px 6px; }
.cc-tile:checked { background: rgba(110,150,210,0.45); }
.cc-tile-label { font-size: 12px; }
.cc-slider-label { font-size: 12px; }
";

fn main() {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_shell);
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

fn build_shell(app: &Application) {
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

    // ---------- Sidebar ----------
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();
    window.init_layer_shell();
    pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-sidebar"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Right, false);
    window.auto_exclusive_zone_enable();

    let menu_box = GtkBox::new(Orientation::Horizontal, 0);
    menu_box.set_halign(gtk4::Align::Center);
    menu_box.append(&Label::new(Some("JML")));

    let cc_button = Button::new();
    cc_button.add_css_class("flat-btn");
    cc_button.set_child(Some(&trigger_icon()));
    cc_button.set_tooltip_text(Some("Control Center"));
    let cc_window = cc.window.clone();
    let cc_refresh = cc.refresh.clone();
    cc_button.connect_clicked(move |_| {
        let show = !cc_window.is_visible();
        if show {
            cc_refresh();
        }
        cc_window.set_visible(show);
    });

    let clock = Label::new(None);
    clock.set_justify(gtk4::Justification::Center);
    clock.set_halign(gtk4::Align::Center);
    update_clock(&clock);
    let clock_ref = clock.downgrade();
    glib::timeout_add_seconds_local(1, move || match clock_ref.upgrade() {
        Some(label) => {
            update_clock(&label);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });

    let system_zone = GtkBox::new(Orientation::Vertical, 6);
    system_zone.set_halign(gtk4::Align::Center);
    system_zone.append(&cc_button);
    system_zone.append(&clock);

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Vertical);
    bar.set_start_widget(Some(&menu_box));
    bar.set_end_widget(Some(&system_zone));
    bar.set_margin_top(12);
    bar.set_margin_bottom(12);
    bar.set_width_request(SIDEBAR_WIDTH);

    window.set_child(Some(&bar));
    window.present();
}

/// The Quickshell controls icon as the Control Center trigger.
fn trigger_icon() -> Image {
    let bytes = glib::Bytes::from_static(include_bytes!("../assets/controls-symbolic.svg"));
    let stream = gtk4::gio::MemoryInputStream::from_bytes(&bytes);
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        64,
        64,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    );
    match pixbuf {
        Ok(pixbuf) => {
            let texture = gdk::Texture::for_pixbuf(&pixbuf);
            let image = Image::from_paintable(Some(&texture));
            image.set_pixel_size(22);
            image
        }
        Err(_) => Image::from_icon_name("preferences-system-symbolic"),
    }
}

struct ControlCenter {
    window: ApplicationWindow,
    refresh: Rc<dyn Fn()>,
}

/// Build the (initially hidden) Control Center panel window.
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
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.set_anchor(Edge::Right, false);
    window.set_margin(Edge::Left, SIDEBAR_WIDTH + 8);
    window.set_margin(Edge::Bottom, 10);

    let panel = GtkBox::new(Orientation::Vertical, 12);
    panel.add_css_class("cc-panel");
    panel.set_width_request(324);

    let title = Label::new(Some("Control Center"));
    title.add_css_class("cc-title");
    title.set_halign(gtk4::Align::Start);
    panel.append(&title);

    // Tiles: two columns, in the Quickshell panel's order.
    let theme = gtk4::IconTheme::default();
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
    let text = now.format("%H\n%M").expect("format clock");
    label.set_text(&text);
}
