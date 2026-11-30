// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Current form: a slim left sidebar. The top holds the menu label, the
// bottom is the system zone: a Control Center button above the clock.
// The Control Center is a first draft ported from the old Quickshell
// panel: Wi-Fi, Bluetooth and Dark Mode tiles and the Brightness and
// Sound sliders are wired to the same system tools the QML services
// used; the Night Light, Power Profile and Caffeine tiles are visual
// placeholders for now. The panel's trigger is a port of the
// Quickshell StatusCluster: Wi-Fi, Bluetooth and volume glyphs stacked
// in one button, each following live system state. The Bluetooth and
// volume glyphs are the Quickshell project's own svgrepo assets under
// assets/ (black silhouettes there, tinted light here, the way the
// QML ColorOverlay recoloured them); Wi-Fi uses icon-theme names.

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, Grid, Image, Label,
    Orientation, Scale, ToggleButton,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;

const APP_ID: &str = "dev.sahruljamil.JMLShell";
const SIDEBAR_WIDTH: i32 = 52;

const SHELL_CSS: &str = "
window.cc-window { background: transparent; }
.flat-btn { background: rgba(255,255,255,0.06); border: none; box-shadow: none; padding: 8px 0; border-radius: 999px; }
.flat-btn:hover { background: rgba(255,255,255,0.12); }
.flat-btn.cc-open { background: rgba(110,150,210,0.40); }
.flat-btn.cc-open:hover { background: rgba(110,150,210,0.50); }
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

    let cluster = build_status_cluster();
    (cluster.refresh)();

    let cc_button = Button::new();
    cc_button.add_css_class("flat-btn");
    cc_button.set_child(Some(&cluster.widget));
    cc_button.set_tooltip_text(Some("Control Center"));
    let cc_window = cc.window.clone();
    let cc_refresh = cc.refresh.clone();
    let cluster_refresh = cluster.refresh.clone();
    cc_button.connect_clicked(move |btn| {
        let show = !cc_window.is_visible();
        if show {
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

    // Radios and volume also change outside the panel (volume keys,
    // network drops); a slow timer keeps the glyphs honest.
    let timer_refresh = cluster.refresh.clone();
    glib::timeout_add_seconds_local(10, move || {
        timer_refresh();
        glib::ControlFlow::Continue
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

    cc_button.set_halign(gtk4::Align::Fill);
    cc_button.set_margin_start(11);
    cc_button.set_margin_end(11);

    let system_zone = GtkBox::new(Orientation::Vertical, 6);
    system_zone.append(&cc_button);
    system_zone.append(&clock);

    let spacer = GtkBox::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);

    let bar = GtkBox::new(Orientation::Vertical, 0);
    bar.append(&menu_box);
    bar.append(&spacer);
    bar.append(&system_zone);
    bar.set_margin_top(12);
    bar.set_margin_bottom(12);
    bar.set_width_request(SIDEBAR_WIDTH);

    window.set_child(Some(&bar));
    window.present();
}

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
    let mut out = vec![0u8; rowstride * height as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = y * rowstride + x * channels;
            out[i] = 237;
            out[i + 1] = 237;
            out[i + 2] = 237;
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

/// The Control Center trigger: Wi-Fi, Bluetooth and volume glyphs
/// stacked vertically (the sidebar's translation of the Quickshell
/// bar's horizontal status cluster), each following live state.
fn build_status_cluster() -> StatusCluster {
    let widget = GtkBox::new(Orientation::Vertical, 6);
    widget.set_halign(gtk4::Align::Center);

    let wifi = Image::from_icon_name("network-wireless-symbolic");
    wifi.set_pixel_size(18);
    let bluetooth = Image::new();
    bluetooth.set_pixel_size(18);
    let volume = Image::new();
    volume.set_pixel_size(18);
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
