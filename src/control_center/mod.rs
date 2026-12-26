// Control Center — a port of the Quickshell shell's ControlCenter
// panel to Rust + GTK4, following the QML original's geometry,
// layout and system backends:
//
//   panel 464x580, radius 36, padding 14, section gap 12
//   header: "Uptime ..." left, settings + power round buttons right
//   top block: a network card (Wi-Fi over Bluetooth hero rows with
//     46px state circles) beside Dark Mode and Focus hero cards
//   Brightness and Sound slider cards (ControlSlider: header row
//     over a 26px pill track, light activeSurface fill and knob)
//   quick grid 4x2 of compact tiles: Caffeine, Mirror Screen,
//     Screen Record, Night Light, Color Picker, Output, Zoom,
//     Power Profile
//   sub-panels for Wi-Fi, Bluetooth, Audio Output, Power Profile,
//     plus a hold-to-confirm Power page (the QML power button opens
//     the shell's PowerMenu surface; the actions and their commands
//     are the PowerMenu's)
//
// Colours are not hardcoded: they are computed from the Quickshell
// palette.json with Theme.qml's own HSL formulas, so the panel
// follows wallust exactly like the QML one. Backends mirror the QML
// services: nmcli (Wi-Fi), bluetoothctl (Bluetooth; the QML service
// uses native BlueZ D-Bus, the CLI drives the same daemon),
// wpctl/pactl (PipeWire), brightnessctl, hyprsunset, busctl against
// net.hadess.PowerProfiles (tlp-pd), systemd-inhibit (Caffeine),
// wf-recorder, hyprpicker, and hyprctl eval for zoom and mirroring.
// Dark Mode flips the Quickshell preferences file and runs its
// theme-mode.sh, exactly what PreferencesService.setDarkMode does.

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, Entry, Grid, Image, Label,
    Orientation, PasswordEntry, Popover, ScrolledWindow, Stack,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::{cmd_out, cmd_run, cmd_spawn, icon_theme};

use crate::theme::{home, load_theme, read_json, theme_css, Rgb, Theme};

pub struct ControlCenter {
    pub window: ApplicationWindow,
    pub refresh: Rc<dyn Fn()>,
    pub on_notifs: Rc<dyn Fn() -> bool>,
    /// Open the panel straight onto the power page (or close
    /// it when it is already there): the SUPER + X keybind's
    /// target, replacing the old QS power surface.
    pub open_power: Rc<dyn Fn()>,
    /// Animated open/close (see crate::anim), shared by
    /// the bar pill and the panels registry.
    pub toggle: Rc<dyn Fn(&Button)>,
    pub hide: Rc<dyn Fn()>,
    pub is_open: Rc<dyn Fn() -> bool>,
    /// Small dot the bar overlays on its Control Center
    /// pill while notifications are waiting, mirroring
    /// the rail bell's badge.
    pub notif_dot: GtkBox,
}

// ---------------------------------------------------------------------
// Persistent-feature change hook: the bar's pill mirrors the
// Control Center's persistent toggles (Caffeine, Mirror, Night
// Light, Focus) and wants to know the moment their set changes,
// while the panel is still open. refresh_widgets is the funnel
// every toggle runs through, so the set is diffed there.
// ---------------------------------------------------------------------

thread_local! {
    static PERSISTENT_HOOK: RefCell<Option<Rc<dyn Fn([bool; 4])>>> = const { RefCell::new(None) };
    static PERSISTENT_SENT: Cell<(bool, bool, bool, bool)> =
        const { Cell::new((false, false, false, false)) };
}

pub(crate) fn set_persistent_hook(hook: Rc<dyn Fn([bool; 4])>) {
    PERSISTENT_HOOK.with(|h| *h.borrow_mut() = Some(hook));
}

thread_local! {
    static THEME_HOOK: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Repaint the panel with the theme the palette generator
/// just produced. The palette module calls this whenever
/// the theme changes outside the panel's own toggles (a
/// wallpaper change, a mode flip from Settings).
pub(crate) fn refresh_theme() {
    THEME_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow().as_ref() {
            hook();
        }
    });
}

fn notify_persistent(now: [bool; 4]) {
    PERSISTENT_HOOK.with(|h| {
        if let Some(f) = h.borrow().as_ref() {
            f(now);
        }
    });
}

// ---------------------------------------------------------------------
// Theme: Theme.qml's formulas over palette.json + preferences.json
// ---------------------------------------------------------------------


// ---------------------------------------------------------------------
// Bundled glyphs (the Quickshell project's svgrepo assets), tinted
// ---------------------------------------------------------------------

pub(crate) fn glyph_bytes(name: &str) -> Option<&'static [u8]> {
    let bytes: &[u8] = match name {
        "settings" => include_bytes!("../../assets/settings-1-svgrepo-com.svg"),
        "power" => include_bytes!("../../assets/power-material-svgrepo-com.svg"),
        "dark-mode" => include_bytes!("../../assets/dark-mode-svgrepo-com.svg"),
        "bell-off" => include_bytes!("../../assets/bell-off-svgrepo-com.svg"),
        "sliders" => include_bytes!("../../assets/sliders.svg"),
        "bell" => include_bytes!("../../assets/bell.svg"),
        "set-connected" => {
            include_bytes!("../../assets/link-connect-connection-seo-svgrepo-com.svg")
        }
        "device-ring" => include_bytes!("../../assets/bell.svg"),
        "device-clipboard" => {
            include_bytes!("../../assets/clipboard-text-svgrepo-com.svg")
        }
        "device-pause" => include_bytes!("../../assets/pause.svg"),
        "device-play" => include_bytes!("../../assets/play.svg"),
        "device-camera" => include_bytes!("../../assets/camera-alt-1-svgrepo-com.svg"),
        "battery-0" => include_bytes!("../../assets/battery-0-svgrepo-com.svg"),
        "battery-1" => include_bytes!("../../assets/battery-1-svgrepo-com.svg"),
        "battery-2" => include_bytes!("../../assets/battery-2-svgrepo-com.svg"),
        "battery-3" => include_bytes!("../../assets/battery-3-svgrepo-com.svg"),
        "battery-4" => include_bytes!("../../assets/battery-4-svgrepo-com.svg"),
        "battery-5" => include_bytes!("../../assets/battery-5-svgrepo-com.svg"),
        "battery-6" => include_bytes!("../../assets/battery-6-svgrepo-com.svg"),
        "battery-7" => include_bytes!("../../assets/battery-7-svgrepo-com.svg"),
        "battery-8" => include_bytes!("../../assets/battery-8-svgrepo-com.svg"),
        "battery-9" => include_bytes!("../../assets/battery-9-svgrepo-com.svg"),
        "battery-full" => include_bytes!("../../assets/battery-full-svgrepo-com.svg"),
        "battery-charge" => include_bytes!("../../assets/battery-charge-svgrepo-com.svg"),
        "trash" => include_bytes!("../../assets/trash-svgrepo-com.svg"),
        "hourglass" => {
            include_bytes!("../../assets/hourglass-simple-low-fill-svgrepo-com.svg")
        }
        "moon" => include_bytes!("../../assets/moon-svgrepo-com.svg"),
        "coffee" => include_bytes!("../../assets/coffee-svgrepo-com.svg"),
        "display-mode" => include_bytes!("../../assets/display-mode.svg"),
        "record" => include_bytes!("../../assets/record.svg"),
        "picker" => include_bytes!("../../assets/picker-svgrepo-com.svg"),
        "media-output" => include_bytes!("../../assets/media-output.svg"),
        "speedometer" => include_bytes!("../../assets/speedometer-04-svgrepo-com.svg"),
        "zoom" => include_bytes!("../../assets/zoom-out-svgrepo-com.svg"),
        "brightness-low" => include_bytes!("../../assets/brightness-low-svgrepo-com.svg"),
        "brightness-medium" => include_bytes!("../../assets/brightness-medium-svgrepo-com.svg"),
        "brightness-high" => include_bytes!("../../assets/brightness-high-svgrepo-com.svg"),
        "volume-off" => include_bytes!("../../assets/volume-off-svgrepo-com.svg"),
        "volume-low" => include_bytes!("../../assets/volume-low-svgrepo-com.svg"),
        "volume-medium" => include_bytes!("../../assets/volume-medium-svgrepo-com.svg"),
        "volume-high" => include_bytes!("../../assets/volume-high-svgrepo-com.svg"),
        "lock" => include_bytes!("../../assets/lock-svgrepo-com.svg"),
        "logout" => include_bytes!("../../assets/logout-svgrepo-com.svg"),
        "reboot" => include_bytes!("../../assets/system-reboot-svgrepo-com.svg"),
        "moon-sleep" => include_bytes!("../../assets/moon-sleep-svgrepo-com.svg"),
        "capture-region" => include_bytes!("../../assets/selection-fill.svg"),
        "capture-window" => include_bytes!("../../assets/window-alt.svg"),
        "capture-screen" => include_bytes!("../../assets/fullscreen.svg"),
        "capture-cancel" => include_bytes!("../../assets/close-square-svgrepo-com.svg"),
        "up-arrow" => include_bytes!("../../assets/up-arrow-svgrepo-com.svg"),
        "left-arrow" => include_bytes!("../../assets/left-arrow-svgrepo-com.svg"),
        "right-arrow" => include_bytes!("../../assets/right-arrow-svgrepo-com.svg"),
        "down-arrow" => include_bytes!("../../assets/down-arrow-svgrepo-com.svg"),
        "bluetooth-on" => include_bytes!("../../assets/bluetooth-on-svgrepo-com.svg"),
        "bluetooth-off" => include_bytes!("../../assets/bluetooth-off-svgrepo-com.svg"),
        "bluetooth-connect" => {
            include_bytes!("../../assets/bluetooth-connect-svgrepo-com.svg")
        }
        "bluetooth-signal" => {
            include_bytes!("../../assets/bluetooth-signal-svgrepo-com.svg")
        }
        "tray-chevron-up" => include_bytes!("../../assets/chevron-up.svg"),
        "tray-chevron-down" => include_bytes!("../../assets/chevron-down.svg"),
        "tray-chevron-left" => include_bytes!("../../assets/chevron-left.svg"),
        "tray-chevron-right" => include_bytes!("../../assets/chevron-right.svg"),
        _ => return None,
    };
    Some(bytes)
}

thread_local! {
    static GLYPH_CACHE: RefCell<HashMap<(&'static str, (u8, u8, u8)), gdk::Texture>> =
        RefCell::new(HashMap::new());
}

/// A glyph texture with the tint baked in (the assets are black
/// silhouettes; the QML shell recoloured them with a ColorOverlay).
pub(crate) fn glyph(name: &'static str, tint: Rgb) -> Option<gdk::Texture> {
    GLYPH_CACHE.with(|cache| {
        let key = (name, (tint.0, tint.1, tint.2));
        if let Some(tex) = cache.borrow().get(&key) {
            return Some(tex.clone());
        }
        let bytes = glyph_bytes(name)?;
        let stream =
            gtk4::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(bytes));
        let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
            &stream,
            96,
            96,
            true,
            Option::<&gtk4::gio::Cancellable>::None,
        )
        .ok()?;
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
        let mut out = vec![0u8; rowstride * height as usize];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let i = y * rowstride + x * channels;
                out[i] = tint.0;
                out[i + 1] = tint.1;
                out[i + 2] = tint.2;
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
        let tex = gdk::Texture::for_pixbuf(&processed);
        cache.borrow_mut().insert(key, tex.clone());
        Some(tex)
    })
}

thread_local! {
    static DYNAMIC_ICONS: RefCell<Vec<(Image, &'static str)>> =
        const { RefCell::new(Vec::new()) };
}

/// Remember an icon so theme changes re-bake it live.
pub(crate) fn register_dynamic_icon(img: &Image, name: &'static str) {
    DYNAMIC_ICONS.with(|slot| slot.borrow_mut().push((img.clone(), name)));
}

pub(crate) fn refresh_dynamic_icons() {
    let tint = crate::theme::load_theme().icon;
    DYNAMIC_ICONS.with(|slot| {
        for (img, name) in slot.borrow().iter() {
            if let Some(tex) = glyph(name, tint) {
                img.set_paintable(Some(&tex));
            }
        }
    });
}

pub(crate) fn glyph_image(name: &'static str, tint: Rgb, size: i32) -> Image {
    let image = Image::new();
    if let Some(tex) = glyph(name, tint) {
        image.set_paintable(Some(&tex));
    }
    image.set_pixel_size(size);
    image
}

/// First icon-theme name that exists (the kora theme does not carry
/// every symbolic name).
fn themed_image(names: &[&str], size: i32, css_class: &str) -> Image {
    let theme = icon_theme();
    for name in names {
        if theme.has_icon(name) {
            let image = Image::from_icon_name(name);
            image.set_pixel_size(size);
            image.add_css_class(css_class);
            return image;
        }
    }
    let image = Image::new();
    image.set_pixel_size(size);
    image
}

// ---------------------------------------------------------------------
// System state
// ---------------------------------------------------------------------

#[derive(Clone, Default)]
struct Net {
    ssid: String,
    signal: i32,
    secured: bool,
    active: bool,
    known: bool,
}

#[derive(Clone, Default)]
struct BtDev {
    addr: String,
    name: String,
    connected: bool,
    paired: bool,
    trusted: bool,
}

#[derive(Clone, Default)]
struct Sink {
    name: String,
    desc: String,
    is_default: bool,
}

#[derive(Default)]
struct Sys {
    wifi_on: bool,
    ssid: String,
    nets: Vec<Net>,
    bt_on: bool,
    bt_connected_name: String,
    devs: Vec<BtDev>,
    vol: i32,
    muted: bool,
    sinks: Vec<Sink>,
    bright: i32,
    night: bool,
    zoom: bool,
    mirror: bool,
    can_mirror: bool,
    profile: String,
    pp_ok: bool,
    dnd: bool,
    uptime: u64,
    caffeine: bool,
    record: Option<Child>,
    record_file: String,
    record_started: Option<Instant>,
    bt_scan: Option<Child>,
}

/// Spawn a long-lived helper whose lifetime is bound to the shell:
/// the child gets PR_SET_PDEATHSIG so it dies with us (the QML
/// shell's Process semantics — a shell restart or crash must not
/// leave a recorder running behind).
fn spawn_child(program: &str, args: &[&str]) -> Option<Child> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().ok()
}

/// Runs one Power page action. The Lock entry carries the
/// sentinel program "jml-lock": it starts this shell's own lock
/// process instead of an external program.
fn run_power_action(cmd: &[&str]) {
    if cmd.first() == Some(&"jml-lock") {
        crate::lock::spawn_lock();
    } else if !cmd.is_empty() {
        spawn_detached(cmd[0], &cmd[1..]);
    }
}

fn spawn_detached(program: &str, args: &[&str]) {
    let _ = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// The values refresh_basics collects from subprocesses.
/// Collected off the main thread (see refresh_basics_async)
/// and applied back onto Sys in one go.
#[derive(Default)]
struct Basics {
    wifi_on: bool,
    ssid: String,
    bt_on: bool,
    bt_connected_name: String,
    vol: i32,
    muted: bool,
    bright: i32,
    night: bool,
    zoom: bool,
    mirror: bool,
    can_mirror: bool,
    profile: String,
    pp_ok: bool,
    uptime: u64,
}

fn collect_basics() -> Basics {
    let mut b = Basics::default();
    b.wifi_on = cmd_out("nmcli", &["radio", "wifi"]).as_deref() == Some("enabled");
    b.ssid = String::new();
    if b.wifi_on {
        if let Some(out) = cmd_out(
            "nmcli",
            &[
                "-t",
                "-f",
                "IN-USE,SSID",
                "device",
                "wifi",
                "list",
                "--rescan",
                "no",
            ],
        ) {
            for line in out.lines() {
                let mut parts = line.splitn(2, ':');
                if parts.next() == Some("*") {
                    b.ssid = parts.next().unwrap_or("").replace("\\:", ":");
                    break;
                }
            }
        }
    }

    b.bt_on = cmd_out("bluetoothctl", &["show"])
        .map(|out| out.contains("Powered: yes"))
        .unwrap_or(false);
    b.bt_connected_name = String::new();
    if b.bt_on {
        if let Some(out) = cmd_out("bluetoothctl", &["devices", "Connected"]) {
            if let Some(line) = out.lines().next() {
                // "Device AA:BB:CC:DD:EE:FF Name"
                b.bt_connected_name = line.splitn(3, ' ').nth(2).unwrap_or("").to_string();
            }
        }
    }

    if let Some(out) = cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        b.muted = out.contains("MUTED");
        b.vol = out
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| (v * 100.0).round() as i32)
            .unwrap_or(0);
    }

    if let Some(pct) = cmd_out("brightnessctl", &["-m"]).and_then(|out| {
        out.split(',')
            .nth(3)
            .and_then(|f| f.trim().trim_end_matches('%').parse::<i32>().ok())
    }) {
        b.bright = pct;
    }

    b.night = cmd_out("pgrep", &["-x", "hyprsunset"]).is_some();

    if let Some(out) = cmd_out("hyprctl", &["getoption", "cursor:zoom_factor", "-j"]) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) {
            if let Some(f) = v["float"].as_f64() {
                b.zoom = f > 1.01;
            }
        }
    }

    if let Some(out) = cmd_out("hyprctl", &["monitors", "all", "-j"]) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) {
            if let Some(arr) = v.as_array() {
                b.can_mirror = arr.len() >= 2;
                b.mirror = arr.iter().any(|m| {
                    let mo = &m["mirrorOf"];
                    !(mo.is_null()
                        || mo.as_str() == Some("none")
                        || mo.as_str() == Some("")
                        || mo.as_i64() == Some(-1))
                });
                if b.mirror {
                    b.can_mirror = true;
                }
            }
        }
    }

    b.pp_ok = Command::new("busctl")
        .args([
            "--system",
            "--no-pager",
            "status",
            "net.hadess.PowerProfiles",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    b.profile = String::new();
    if b.pp_ok {
        if let Some(out) = cmd_out(
            "busctl",
            &[
                "--system",
                "get-property",
                "net.hadess.PowerProfiles",
                "/net/hadess/PowerProfiles",
                "net.hadess.PowerProfiles",
                "ActiveProfile",
            ],
        ) {
            // s "balanced"
            b.profile = out
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .trim_matches('"')
                .to_string();
        }
    }

    if let Ok(text) = std::fs::read_to_string("/proc/uptime") {
        b.uptime = text
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|v| v as u64)
            .unwrap_or(0);
    }
    b
}

fn apply_basics(sys: &mut Sys, b: Basics) {
    sys.wifi_on = b.wifi_on;
    sys.ssid = b.ssid;
    sys.bt_on = b.bt_on;
    sys.bt_connected_name = b.bt_connected_name;
    sys.vol = b.vol;
    sys.muted = b.muted;
    sys.bright = b.bright;
    sys.night = b.night;
    sys.zoom = b.zoom;
    sys.mirror = b.mirror;
    sys.can_mirror = b.can_mirror;
    sys.profile = b.profile;
    sys.pp_ok = b.pp_ok;
    sys.uptime = b.uptime;
}

fn refresh_basics(sys: &mut Sys) {
    apply_basics(sys, collect_basics());
}

/// refresh_basics without stalling the main thread: the
/// bundle spawns about a dozen subprocesses (nmcli,
/// bluetoothctl, wpctl, brightnessctl, hyprctl, busctl)
/// and measured 60-100 ms, which used to land inside
/// panel animations whenever a refresh came due while
/// the panel was up. The collection runs on the gio
/// thread pool and the result returns over the basics
/// channel (drained in build_control_center); meanwhile
/// the panel keeps showing the last known state. `after`
/// callbacks queue up and run once fresh data is applied.
/// Land one collected bundle: apply it, repaint, and run
/// the queued follow-ups. A bundle that arrives while a
/// show or hide animation is running is held in
/// pending_basics instead, so a refresh can never repaint
/// the card mid-animation; a short timer flushes it as
/// soon as the animation settles.
fn land_basics(ui: &Rc<Ui>, b: Basics) {
    if ui.anim.is_animating() {
        *ui.pending_basics.borrow_mut() = Some(b);
        if !ui.landing_armed.get() {
            ui.landing_armed.set(true);
            let ui2 = ui.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                ui2.landing_armed.set(false);
                // Take in a statement of its own: an if-let
                // scrutinee would keep the RefMut alive for
                // the whole body and land_basics borrows
                // pending_basics again when it re-defers.
                let b = ui2.pending_basics.borrow_mut().take();
                if let Some(b) = b {
                    land_basics(&ui2, b);
                }
            });
        }
        return;
    }
    ui.poll_in_flight.set(false);
    apply_basics(&mut ui.sys.borrow_mut(), b);
    refresh_widgets(ui);
    let afters: Vec<Rc<dyn Fn(&Rc<Ui>)>> =
        ui.pending_after.borrow_mut().drain(..).collect();
    for f in afters {
        f(ui);
    }
}

fn refresh_basics_async(ui: &Rc<Ui>, after: Option<Rc<dyn Fn(&Rc<Ui>)>>) {
    if let Some(f) = after {
        ui.pending_after.borrow_mut().push(f);
    }
    if ui.poll_in_flight.get() {
        return;
    }
    ui.poll_in_flight.set(true);
    let tx = ui.basics_tx.clone();
    gtk4::gio::spawn_blocking(move || {
        let _ = tx.send_blocking(collect_basics());
    });
}
fn load_nets(sys: &mut Sys) {
    sys.nets.clear();
    if !sys.wifi_on {
        return;
    }
    let known: HashSet<String> = cmd_out("nmcli", &["-t", "-f", "NAME", "connection", "show"])
        .map(|out| out.lines().map(|l| l.replace("\\:", ":")).collect())
        .unwrap_or_default();
    if let Some(out) = cmd_out(
        "nmcli",
        &[
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
            "--rescan",
            "no",
        ],
    ) {
        let mut seen: HashSet<String> = HashSet::new();
        for line in out.lines() {
            // Terse nmcli escapes ':' inside fields as '\:'; SSIDs
            // with colons are rare enough that a simple split with
            // the fixed field positions from both ends is fine:
            // IN-USE first, SIGNAL/SECURITY last two.
            let fields: Vec<&str> = line.split(':').collect();
            if fields.len() < 4 {
                continue;
            }
            let active = fields[0] == "*";
            let security = fields[fields.len() - 1];
            let signal: i32 = fields[fields.len() - 2].parse().unwrap_or(0);
            let ssid = fields[1..fields.len() - 2].join(":");
            if ssid.is_empty() || !seen.insert(ssid.clone()) {
                continue;
            }
            sys.nets.push(Net {
                known: known.contains(&ssid),
                ssid,
                signal,
                secured: !security.is_empty() && security != "--",
                active,
            });
        }
        sys.nets
            .sort_by(|a, b| b.active.cmp(&a.active).then(b.signal.cmp(&a.signal)));
    }
}

fn load_devs(sys: &mut Sys) {
    sys.devs.clear();
    if !sys.bt_on {
        return;
    }
    let parse_set = |out: Option<String>| -> HashMap<String, String> {
        let mut map = HashMap::new();
        if let Some(out) = out {
            for line in out.lines() {
                let mut parts = line.splitn(3, ' ');
                let _ = parts.next();
                if let (Some(addr), Some(name)) = (parts.next(), parts.next()) {
                    map.insert(addr.to_string(), name.to_string());
                }
            }
        }
        map
    };
    let all = parse_set(cmd_out("bluetoothctl", &["devices"]));
    let paired = parse_set(cmd_out("bluetoothctl", &["devices", "Paired"]));
    let connected = parse_set(cmd_out("bluetoothctl", &["devices", "Connected"]));
    for (addr, name) in &all {
        sys.devs.push(BtDev {
            addr: addr.clone(),
            name: name.clone(),
            connected: connected.contains_key(addr),
            paired: paired.contains_key(addr),
            trusted: false,
        });
    }
    sys.devs.sort_by(|a, b| {
        let rank = |d: &BtDev| if d.connected { 0 } else if d.paired { 1 } else { 2 };
        rank(a).cmp(&rank(b)).then(a.name.cmp(&b.name))
    });
}

fn load_sinks(sys: &mut Sys) {
    sys.sinks.clear();
    let default = cmd_out("pactl", &["get-default-sink"]).unwrap_or_default();
    if let Some(out) = cmd_out("pactl", &["list", "sinks"]) {
        let mut name = String::new();
        let mut desc = String::new();
        let mut flush = |name: &str, desc: &str, sinks: &mut Vec<Sink>| {
            if !name.is_empty() {
                sinks.push(Sink {
                    is_default: name == default,
                    name: name.to_string(),
                    desc: if desc.is_empty() {
                        name.to_string()
                    } else {
                        desc.to_string()
                    },
                });
            }
        };
        for line in out.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("Name: ") {
                flush(&name, &desc, &mut sys.sinks);
                name = v.to_string();
                desc = String::new();
            } else if let Some(v) = line.strip_prefix("Description: ") {
                desc = v.to_string();
            }
        }
        flush(&name, &desc, &mut sys.sinks);
    }
}

fn uptime_pretty(total: u64) -> String {
    if total == 0 {
        return "<1m".to_string();
    }
    let d = total / 86400;
    let h = (total % 86400) / 3600;
    let m = (total % 3600) / 60;
    let mut parts: Vec<String> = Vec::new();
    if d > 0 {
        parts.push(format!("{d}d"));
    }
    if h > 0 {
        parts.push(format!("{h}h"));
    }
    // Minutes only matter below the day scale (UptimeService.pretty).
    if d == 0 && m > 0 {
        parts.push(format!("{m}m"));
    }
    if parts.is_empty() {
        "<1m".to_string()
    } else {
        parts.join(" ")
    }
}

fn dnd_path() -> std::path::PathBuf {
    std::path::PathBuf::from(format!("{}/.config/jml-shell/state.json", home()))
}

/// Focus and Caffeine are per-session switches: they reset
/// on every shell start, so a reboot always begins with
/// notifications flowing and the idle stages armed, no
/// matter how the previous session ended. Wi-Fi and
/// Bluetooth are system state and keep theirs; Dark Mode
/// is an appearance preference and keeps its own. Called
/// before the Control Center reads either flag, or its
/// tiles would load the previous session's values.
pub(crate) fn reset_session_toggles() {
    let path = dnd_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let mut changed = false;
    for key in ["dnd", "idle_caffeine"] {
        if value[key].as_bool() == Some(true) {
            value[key] = serde_json::json!(false);
            changed = true;
        }
    }
    if changed {
        let _ = std::fs::write(&path, value.to_string());
    }
}

fn load_dnd() -> bool {
    read_json(&dnd_path())
        .and_then(|v| v["dnd"].as_bool())
        .unwrap_or(false)
}

fn save_dnd(on: bool) {
    let path = dnd_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the shell's other keys
    // (the start menu's launch counts live there too).
    let mut value = read_json(&path).unwrap_or(serde_json::json!({}));
    value["dnd"] = serde_json::json!(on);
    let _ = std::fs::write(path, value.to_string());
}

fn load_caffeine() -> bool {
    read_json(&dnd_path())
        .and_then(|v| v["idle_caffeine"].as_bool())
        .unwrap_or(false)
}

fn save_caffeine(on: bool) {
    let path = dnd_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut value = read_json(&path).unwrap_or(serde_json::json!({}));
    value["idle_caffeine"] = serde_json::json!(on);
    let _ = std::fs::write(path, value.to_string());
}

// ---------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------

struct Hero {
    root: GtkBox,
    circle: Button,
    circle_img: Image,
    text_btn: Button,
    sub: Label,
}

struct Tile {
    btn: Button,
    img: Image,
    label: Label,
}

struct Ui {
    window: ApplicationWindow,
    anim: Rc<crate::anim::PanelAnim>,
    card_bg: crate::squircle::SquircleCard,
    pose: crate::anim::PoseWidget,
    backdrop: GtkBox,
    backdrop_spacer: GtkBox,
    stack: Stack,
    pager: Stack,
    nav_cc: Button,
    nav_notif: Button,
    nav_cc_img: Image,
    nav_notif_img: Image,
    /// The panel's centred seat on the bar pill,
    /// frozen per bar layout: the layout key and
    /// the (axis margin, pose anchor fraction) it
    /// earned. See seat_cc.
    seat: Cell<Option<((u8, u8, (i32, i32, i32, i32), i32, i32), (i32, f32))>>,
    provider: gtk4::CssProvider,
    theme: RefCell<Theme>,
    sys: RefCell<Sys>,
    guard: Cell<bool>,
    poll_in_flight: Cell<bool>,
    pending_after: RefCell<Vec<Rc<dyn Fn(&Rc<Ui>)>>>,
    pending_basics: RefCell<Option<Basics>>,
    landing_armed: Cell<bool>,
    basics_tx: async_channel::Sender<Basics>,
    uptime: Label,
    uptime_img: Image,
    clear_img: Image,
    wifi: Hero,
    bt: Hero,
    dark: Hero,
    focus: Hero,
    bright_scale: qs_scale::QsScale,
    bright_val: Label,
    bright_img: Image,
    sound_scale: qs_scale::QsScale,
    sound_val: Label,
    sound_img: Image,
    tiles: HashMap<&'static str, Tile>,
    nav_device: Button,
    nav_device_img: Image,
    device_name: Label,
    device_sub: Label,
    device_batt_img: Image,
    device_batt_label: Label,
    device_batt_box: GtkBox,
    device_pause_label: Label,
    device_pause_img: Image,
    device_imgs: Vec<(Image, &'static str)>,
    wifi_list: GtkBox,
    bt_list: GtkBox,
    audio_list: GtkBox,
    profile_list: GtkBox,
    power_imgs: Vec<(Image, &'static str)>,
    prompt_ssid: RefCell<Option<String>>,
    hidden_form: Cell<bool>,
    wifi_sig: RefCell<String>,
    bt_sig: RefCell<String>,
    audio_sig: RefCell<String>,
    pp_sig: RefCell<String>,
    /// The notification server's session-bus connection (kept
    /// alive for the shell's lifetime) and its list renderer.
    notif_conn: Rc<RefCell<Option<gtk4::gio::DBusConnection>>>,
    render_notifs: Rc<dyn Fn()>,
}

fn hoverable(widget: &impl IsA<gtk4::Widget>) {
    let motion = gtk4::EventControllerMotion::new();
    let target = widget.clone().upcast::<gtk4::Widget>();
    motion.connect_enter(move |_, _, _| target.add_css_class("qs-hover"));
    let target = widget.clone().upcast::<gtk4::Widget>();
    motion.connect_leave(move |_| target.remove_css_class("qs-hover"));
    widget.add_controller(motion);
    widget.set_cursor_from_name(Some("pointer"));
}

fn clickable(widget: &impl IsA<gtk4::Widget>, f: impl Fn() + 'static) {
    let gesture = gtk4::GestureClick::new();
    gesture.set_button(gdk::BUTTON_PRIMARY);
    gesture.connect_pressed(move |_, _, _, _| f());
    widget.add_controller(gesture);
    widget.set_cursor_from_name(Some("pointer"));
}

/// One hero row: a 46px state circle plus a title/subtitle column.
/// In card mode the row is its own 215x68 radius-24 card (Dark Mode,
/// Focus); inside the network card it is a 63px transparent row
/// whose hover lifts (Wi-Fi, Bluetooth).
fn hero(card: bool, title: &str, title_class: &str, sub_class: &str) -> Hero {
    let root = GtkBox::new(Orientation::Horizontal, 0);
    if card {
        root.add_css_class("qs-card24");
        root.set_size_request(215, 68);
    } else {
        root.add_css_class("qs-hero");
        root.set_size_request(-1, 63);
        hoverable(&root);
    }
    let circle = Button::new();
    circle.add_css_class("qs-circle");
    circle.set_margin_start(12);
    circle.set_size_request(46, 46);
    circle.set_valign(gtk4::Align::Center);
    circle.set_focusable(false);
    let circle_img = Image::new();
    circle_img.set_pixel_size(24);
    circle.set_child(Some(&circle_img));
    root.append(&circle);

    let text_btn = Button::new();
    text_btn.add_css_class("qs-ghost");
    text_btn.set_hexpand(true);
    text_btn.set_focusable(false);
    let texts = GtkBox::new(Orientation::Vertical, 2);
    texts.set_valign(gtk4::Align::Center);
    texts.set_margin_start(12);
    let title_label = Label::new(Some(title));
    title_label.add_css_class(title_class);
    title_label.set_halign(gtk4::Align::Start);
    let sub = Label::new(None);
    sub.add_css_class(sub_class);
    sub.set_halign(gtk4::Align::Start);
    sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    sub.set_max_width_chars(18);
    texts.append(&title_label);
    texts.append(&sub);
    text_btn.set_child(Some(&texts));
    root.append(&text_btn);

    Hero {
        root,
        circle,
        circle_img,
        text_btn,
        sub,
    }
}

/// A slider drawn by hand. GtkScale cannot hold this design's
/// constant fill-to-knob gap: it lays the highlight out over
/// the full trough width while the knob travels an inset range
/// (the trough minus the knob's own footprint, 18 px here), so
/// a fixed CSS margin on the highlight buys a gap that shrinks
/// by that footprint across the range — measured 12 px at 15%,
/// 5.6 px at 50%, nothing at 85%. Here a single mapping drives
/// both parts: the knob travels [6.5, W - 6.5 - 5] exactly as
/// the stock knob did, and the fill always ends GAP px before
/// the knob's left edge, at every value.
pub(crate) mod qs_scale;

/// A ControlSlider card: header row (icon + label, value at the
/// right) over the pill slider, inside a radius-24 sunken card.
fn slider_card(label: &str) -> (GtkBox, Button, Image, Label, qs_scale::QsScale) {
    let card = GtkBox::new(Orientation::Horizontal, 0);
    card.add_css_class("qs-card24");
    card.set_size_request(-1, 84);
    card.set_margin_start(14);
    card.set_margin_end(14);

    let content = GtkBox::new(Orientation::Vertical, 4);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_valign(gtk4::Align::Center);
    content.set_hexpand(true);

    let header = GtkBox::new(Orientation::Horizontal, 8);
    let icon_btn = Button::new();
    icon_btn.add_css_class("qs-ghost");
    icon_btn.set_size_request(20, 20);
    icon_btn.set_focusable(false);
    let img = Image::new();
    img.set_pixel_size(18);
    icon_btn.set_child(Some(&img));
    header.append(&icon_btn);
    let label_widget = Label::new(Some(label));
    label_widget.add_css_class("qs-slabel");
    label_widget.set_valign(gtk4::Align::Center);
    header.append(&label_widget);
    let value = Label::new(None);
    value.add_css_class("qs-svalue");
    value.set_hexpand(true);
    value.set_halign(gtk4::Align::End);
    value.set_valign(gtk4::Align::Center);
    header.append(&value);
    content.append(&header);

    let scale = qs_scale::QsScale::new();
    let t = load_theme();
    scale.set_colors(t.panel_surface, t.active);
    scale.set_hexpand(true);
    scale.set_size_request(-1, 32);
    content.append(&scale);

    card.append(&content);
    (card, icon_btn, img, value, scale)
}

fn quick_tile(label: &str) -> Tile {
    let btn = Button::new();
    btn.add_css_class("qs-tile");
    btn.set_size_request(105, 80);
    btn.set_focusable(false);
    let content = GtkBox::new(Orientation::Vertical, 0);
    let img = Image::new();
    img.set_pixel_size(30);
    img.set_margin_top(13);
    img.set_halign(gtk4::Align::Center);
    content.append(&img);
    let label_widget = Label::new(Some(label));
    label_widget.add_css_class("qs-tile-label");
    label_widget.set_halign(gtk4::Align::Center);
    label_widget.set_justify(gtk4::Justification::Center);
    // No wrap: at 105px wide every label fits one line, and a
    // wrapping label's natural height (measured at its minimum
    // width) would inflate the tile past the QML tile height.
    label_widget.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label_widget.set_margin_top(6);
    label_widget.set_margin_start(6);
    label_widget.set_margin_end(6);
    content.append(&label_widget);
    btn.set_child(Some(&content));
    Tile {
        btn,
        img,
        label: label_widget,
    }
}

/// A sub-panel page shell: back button + title (+ optional header
/// action) over a scrolling list.
fn sub_page(
    title: &str,
    action_icon: Option<&str>,
) -> (GtkBox, Button, Option<Button>, GtkBox) {
    let page = GtkBox::new(Orientation::Vertical, 0);
    let header = GtkBox::new(Orientation::Horizontal, 0);
    header.set_margin_start(14);
    header.set_margin_end(14);
    header.set_margin_top(14);
    header.set_size_request(-1, 32);

    let back = Button::new();
    back.add_css_class("qs-back");
    back.set_size_request(32, 32);
    back.set_focusable(false);
    let back_img = glyph_image("left-arrow", crate::theme::load_theme().icon, 22);
    register_dynamic_icon(&back_img, "left-arrow");
    back.set_child(Some(&back_img));
    header.append(&back);

    let title_label = Label::new(Some(title));
    title_label.add_css_class("qs-ptitle");
    title_label.set_margin_start(10);
    title_label.set_valign(gtk4::Align::Center);
    header.append(&title_label);

    let mut action = None;
    if let Some(icon) = action_icon {
        let btn = Button::new();
        btn.add_css_class("qs-back");
        btn.set_size_request(32, 32);
        btn.set_focusable(false);
        btn.set_hexpand(false);
        btn.set_halign(gtk4::Align::End);
        let img = themed_image(&[icon, "view-refresh-symbolic"], 18, "qs-ic-text");
        btn.set_child(Some(&img));
        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);
        header.append(&btn);
        action = Some(btn);
    }
    page.append(&header);

    let list = GtkBox::new(Orientation::Vertical, 6);
    list.set_margin_start(14);
    list.set_margin_end(14);
    list.set_margin_top(12);
    list.set_margin_bottom(14);
    let scroll = ScrolledWindow::new();
    scroll.add_css_class("qs-scroll");
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    page.append(&scroll);

    (page, back, action, list)
}

fn clear_box(b: &GtkBox) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

fn list_row() -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 0);
    row.add_css_class("qs-row");
    row.set_size_request(-1, 52);
    hoverable(&row);
    row
}

fn row_texts(name: &str, sub: &str) -> (GtkBox, Label) {
    let texts = GtkBox::new(Orientation::Vertical, 2);
    texts.set_valign(gtk4::Align::Center);
    texts.set_margin_start(10);
    texts.set_hexpand(true);
    let name_label = Label::new(Some(name));
    name_label.add_css_class("qs-row-name");
    name_label.set_halign(gtk4::Align::Start);
    name_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let sub_label = Label::new(Some(sub));
    sub_label.add_css_class("qs-row-sub");
    sub_label.set_halign(gtk4::Align::Start);
    sub_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    texts.append(&name_label);
    texts.append(&sub_label);
    (texts, sub_label)
}

fn check_img(visible: bool) -> Image {
    let img = themed_image(
        &["object-select-symbolic", "emblem-ok-symbolic", "dialog-ok"],
        18,
        "qs-ic",
    );
    img.set_valign(gtk4::Align::Center);
    img.set_visible(visible);
    img
}

/// A small popup menu anchored to a row's "more" button.
pub(crate) fn pop_menu(anchor: &impl IsA<gtk4::Widget>, items: Vec<(String, Rc<dyn Fn()>)>) {
    let pop = Popover::new();
    pop.set_has_arrow(false);
    pop.add_css_class("qs-pop");
    let content = GtkBox::new(Orientation::Vertical, 2);
    for (label, f) in items {
        let btn = Button::new();
        btn.add_css_class("qs-popbtn");
        btn.set_focusable(false);
        let l = Label::new(Some(&label));
        l.set_halign(gtk4::Align::Start);
        btn.set_child(Some(&l));
        let pop_ref = pop.clone();
        btn.connect_clicked(move |_| {
            pop_ref.popdown();
            f();
        });
        content.append(&btn);
    }
    pop.set_child(Some(&content));
    pop.set_parent(anchor);
    pop.popup();
}

// ---------------------------------------------------------------------
// Sub-panel lists
// ---------------------------------------------------------------------

fn sig_of(s: &str, parts: &[String]) -> String {
    let mut out = s.to_string();
    for p in parts {
        out.push('|');
        out.push_str(p);
    }
    out
}

fn rebuild_wifi_list(ui: &Rc<Ui>) {
    let sys = ui.sys.borrow();
    let sig = sig_of(
        "wifi",
        &sys.nets
            .iter()
            .map(|n| {
                format!(
                    "{}:{}:{}:{}:{}",
                    n.ssid, n.signal, n.secured, n.active, n.known
                )
            })
            .collect::<Vec<_>>(),
    );
    let prompt = ui.prompt_ssid.borrow().clone();
    let sig = format!("{sig}#{prompt:?}#{}", ui.hidden_form.get());
    if *ui.wifi_sig.borrow() == sig && prompt.is_none() {
        return;
    }
    *ui.wifi_sig.borrow_mut() = sig;
    let nets = sys.nets.clone();
    let wifi_on = sys.wifi_on;
    drop(sys);

    let list = &ui.wifi_list;
    clear_box(list);
    if !wifi_on {
        let l = Label::new(Some("Wi-Fi is off"));
        l.add_css_class("qs-hint");
        l.set_margin_top(8);
        list.append(&l);
        return;
    }
    for net in &nets {
        let row = list_row();
        let band = if net.active || net.signal >= 75 {
            crate::assets::WifiState::Excellent
        } else if net.signal >= 50 {
            crate::assets::WifiState::Good
        } else if net.signal >= 25 {
            crate::assets::WifiState::Ok
        } else if net.signal > 0 {
            crate::assets::WifiState::Weak
        } else {
            crate::assets::WifiState::None
        };
        let theme = load_theme();
        let img = Image::new();
        if let Some(tex) = crate::assets::wifi_texture(
            band,
            Some(if net.active {
                theme.icon
            } else {
                theme.text_muted
            }),
        ) {
            img.set_paintable(Some(&tex));
        }
        img.set_pixel_size(20);
        img.set_valign(gtk4::Align::Center);
        row.append(&img);

        let status = if net.active {
            "Connected".to_string()
        } else if !net.known && net.secured {
            "Password required".to_string()
        } else if net.secured {
            format!("Secured · {}%", net.signal)
        } else {
            format!("Open · {}%", net.signal)
        };
        let (texts, _) = row_texts(&net.ssid, &status);
        row.append(&texts);
        row.append(&check_img(net.active));

        // "More" menu: Disconnect / Forget Network.
        if net.active || net.known {
            let more = Button::new();
            more.add_css_class("qs-menubtn");
            more.set_size_request(28, 28);
            more.set_valign(gtk4::Align::Center);
            more.set_focusable(false);
            let more_img = themed_image(
                &["view-more-symbolic", "open-menu-symbolic"],
                16,
                "qs-ic-muted",
            );
            more.set_child(Some(&more_img));
            let ui2 = ui.clone();
            let net2 = net.clone();
            more.connect_clicked(move |btn| {
                let mut items: Vec<(String, Rc<dyn Fn()>)> = Vec::new();
                if net2.active {
                    let ssid = net2.ssid.clone();
                    let ui3 = ui2.clone();
                    items.push((
                        "Disconnect".to_string(),
                        Rc::new(move || {
                            cmd_run("nmcli", &["connection", "down", "id", &ssid]);
                            later(ui3.clone(), 900, true);
                        }) as Rc<dyn Fn()>,
                    ));
                }
                if net2.known {
                    let ssid = net2.ssid.clone();
                    let ui3 = ui2.clone();
                    items.push((
                        "Forget Network".to_string(),
                        Rc::new(move || {
                            cmd_run("nmcli", &["connection", "delete", "id", &ssid]);
                            later(ui3.clone(), 900, true);
                        }) as Rc<dyn Fn()>,
                    ));
                }
                pop_menu(btn, items);
            });
            row.append(&more);
        }

        if !net.active {
            let ui2 = ui.clone();
            let net2 = net.clone();
            clickable(&row, move || wifi_connect(ui2.clone(), net2.clone()));
        }
        list.append(&row);

        // Inline password prompt under the chosen network's row.
        if prompt.as_deref() == Some(net.ssid.as_str()) {
            list.append(&wifi_prompt(ui, net));
        }
    }

    // Add Hidden Network: a ghost row opening an inline form.
    let add = Button::new();
    add.add_css_class("qs-ghost");
    add.set_focusable(false);
    let add_label = Label::new(Some("Add Hidden Network…"));
    add_label.add_css_class("qs-row-name");
    add_label.set_halign(gtk4::Align::Start);
    add.set_child(Some(&add_label));
    let ui2 = ui.clone();
    add.connect_clicked(move |_| {
        ui2.hidden_form.set(!ui2.hidden_form.get());
        *ui2.wifi_sig.borrow_mut() = String::new();
        rebuild_wifi_list(&ui2);
    });
    list.append(&add);
    if ui.hidden_form.get() {
        list.append(&hidden_form(ui));
    }
}

fn wifi_prompt(ui: &Rc<Ui>, net: &Net) -> GtkBox {
    let form = GtkBox::new(Orientation::Vertical, 6);
    form.set_margin_start(12);
    form.set_margin_end(12);
    let entry = PasswordEntry::new();
    entry.add_css_class("qs-entry");
    entry.set_placeholder_text(Some("Password"));
    form.append(&entry);
    let buttons = GtkBox::new(Orientation::Horizontal, 6);
    buttons.set_halign(gtk4::Align::End);
    let cancel = Button::with_label("Cancel");
    cancel.add_css_class("qs-smallbtn");
    cancel.set_focusable(false);
    let ui2 = ui.clone();
    cancel.connect_clicked(move |_| {
        *ui2.prompt_ssid.borrow_mut() = None;
        *ui2.wifi_sig.borrow_mut() = String::new();
        rebuild_wifi_list(&ui2);
    });
    buttons.append(&cancel);
    let connect = Button::with_label("Connect");
    connect.add_css_class("qs-smallbtn");
    connect.add_css_class("accent");
    connect.set_focusable(false);
    let ui3 = ui.clone();
    let ssid = net.ssid.clone();
    connect.connect_clicked(move |_| {
        let password = entry.text().to_string();
        spawn_detached(
            "nmcli",
            &["device", "wifi", "connect", &ssid, "password", &password],
        );
        *ui3.prompt_ssid.borrow_mut() = None;
        later(ui3.clone(), 2500, true);
    });
    buttons.append(&connect);
    form.append(&buttons);
    form
}

fn hidden_form(ui: &Rc<Ui>) -> GtkBox {
    let form = GtkBox::new(Orientation::Vertical, 6);
    form.set_margin_start(12);
    form.set_margin_end(12);
    let ssid = Entry::new();
    ssid.add_css_class("qs-entry");
    ssid.set_placeholder_text(Some("Network name"));
    form.append(&ssid);
    let password = PasswordEntry::new();
    password.add_css_class("qs-entry");
    password.set_placeholder_text(Some("Password (if any)"));
    form.append(&password);
    let buttons = GtkBox::new(Orientation::Horizontal, 6);
    buttons.set_halign(gtk4::Align::End);
    let connect = Button::with_label("Connect");
    connect.add_css_class("qs-smallbtn");
    connect.add_css_class("accent");
    connect.set_focusable(false);
    let ui2 = ui.clone();
    connect.connect_clicked(move |_| {
        let name = ssid.text().to_string();
        let pw = password.text().to_string();
        if name.is_empty() {
            return;
        }
        if pw.is_empty() {
            spawn_detached("nmcli", &["device", "wifi", "connect", &name, "hidden", "yes"]);
        } else {
            spawn_detached(
                "nmcli",
                &[
                    "device",
                    "wifi",
                    "connect",
                    &name,
                    "password",
                    &pw,
                    "hidden",
                    "yes",
                ],
            );
        }
        ui2.hidden_form.set(false);
        later(ui2.clone(), 2500, true);
    });
    buttons.append(&connect);
    form.append(&buttons);
    form
}

fn wifi_connect(ui: Rc<Ui>, net: Net) {
    if net.known {
        let script = format!(
            "nmcli connection up id '{}' 2>/dev/null || nmcli device wifi connect '{}'",
            net.ssid.replace('\'', "'\\''"),
            net.ssid.replace('\'', "'\\''")
        );
        spawn_detached("bash", &["-c", &script]);
        later(ui, 2500, true);
    } else if net.secured {
        *ui.prompt_ssid.borrow_mut() = Some(net.ssid.clone());
        *ui.wifi_sig.borrow_mut() = String::new();
        rebuild_wifi_list(&ui);
    } else {
        spawn_detached("nmcli", &["device", "wifi", "connect", &net.ssid]);
        later(ui, 2500, true);
    }
}

fn rebuild_bt_list(ui: &Rc<Ui>) {
    let sys = ui.sys.borrow();
    let sig = sig_of(
        "bt",
        &sys.devs
            .iter()
            .map(|d| format!("{}:{}:{}:{}", d.addr, d.name, d.connected, d.paired))
            .collect::<Vec<_>>(),
    );
    if *ui.bt_sig.borrow() == sig {
        return;
    }
    *ui.bt_sig.borrow_mut() = sig;
    let devs = sys.devs.clone();
    let bt_on = sys.bt_on;
    drop(sys);

    let list = &ui.bt_list;
    clear_box(list);
    if !bt_on {
        let l = Label::new(Some("Bluetooth is off"));
        l.add_css_class("qs-hint");
        l.set_margin_top(8);
        list.append(&l);
        return;
    }
    if devs.is_empty() {
        let l = Label::new(Some("No devices found"));
        l.add_css_class("qs-hint");
        l.set_margin_top(8);
        list.append(&l);
        return;
    }
    for dev in &devs {
        let row = list_row();
        let theme = load_theme();
        let img = glyph_image(
            if dev.connected {
                "bluetooth-connect"
            } else if dev.paired {
                "bluetooth-on"
            } else {
                "bluetooth-signal"
            },
            if dev.connected {
                theme.icon
            } else {
                theme.text_muted
            },
            20,
        );
        img.set_valign(gtk4::Align::Center);
        row.append(&img);
        let status = if dev.connected {
            "Connected"
        } else if dev.paired {
            "Paired"
        } else {
            "Not paired"
        };
        let (texts, _) = row_texts(&dev.name, status);
        row.append(&texts);
        row.append(&check_img(dev.connected));

        {
            let more = Button::new();
            more.add_css_class("qs-menubtn");
            more.set_size_request(28, 28);
            more.set_valign(gtk4::Align::Center);
            more.set_focusable(false);
            let more_img = themed_image(
                &["view-more-symbolic", "open-menu-symbolic"],
                16,
                "qs-ic-muted",
            );
            more.set_child(Some(&more_img));
            let ui2 = ui.clone();
            let addr = dev.addr.clone();
            let dev_menu = dev.clone();
            more.connect_clicked(move |btn| {
                let addr2 = addr.clone();
                let ui3 = ui2.clone();
                let dev3 = dev_menu.clone();
                let connect_label = if dev3.connected {
                    "Disconnect"
                } else if dev3.paired {
                    "Connect"
                } else {
                    "Pair and Connect"
                };
                let mut items: Vec<(String, Rc<dyn Fn()>)> = vec![(
                    connect_label.to_string(),
                    Rc::new(move || {
                        if dev3.connected {
                            cmd_run("bluetoothctl", &["disconnect", &dev3.addr]);
                        } else if dev3.paired {
                            spawn_detached("bluetoothctl", &["connect", &dev3.addr]);
                        } else {
                            let script = format!(
                                "(echo agent KeyboardDisplay; echo default-agent; echo pairable on; echo pair {0}; sleep 8; echo yes; sleep 4; echo trust {0}; echo connect {0}; sleep 3) | bluetoothctl",
                                dev3.addr
                            );
                            spawn_detached("bash", &["-c", &script]);
                        }
                        later(ui3.clone(), 1500, true);
                    }) as Rc<dyn Fn()>,
                )];
                if dev_menu.paired {
                    let addr3 = addr2.clone();
                    let ui4 = ui2.clone();
                    items.push((
                        "Forget Device".to_string(),
                        Rc::new(move || {
                            cmd_run("bluetoothctl", &["remove", &addr3]);
                            later(ui4.clone(), 900, true);
                        }) as Rc<dyn Fn()>,
                    ));
                }
                pop_menu(btn, items);
            });
            row.append(&more);
        }

        let ui2 = ui.clone();
        let dev2 = dev.clone();
        clickable(&row, move || {
            if dev2.connected {
                cmd_run("bluetoothctl", &["disconnect", &dev2.addr]);
            } else if dev2.paired {
                spawn_detached("bluetoothctl", &["connect", &dev2.addr]);
            } else {
                // Pair with an agent answering confirmations,
                // then trust so the device reconnects on its
                // own, then connect.
                let script = format!(
                    "(echo agent KeyboardDisplay; echo default-agent; echo pairable on; echo pair {0}; sleep 8; echo yes; sleep 4; echo trust {0}; echo connect {0}; sleep 3) | bluetoothctl",
                    dev2.addr
                );
                spawn_detached("bash", &["-c", &script]);
            }
            later(ui2.clone(), 1500, true);
        });
        list.append(&row);
    }
}

fn rebuild_audio_list(ui: &Rc<Ui>) {
    let sys = ui.sys.borrow();
    let sig = sig_of(
        "audio",
        &sys.sinks
            .iter()
            .map(|s| format!("{}:{}", s.name, s.is_default))
            .collect::<Vec<_>>(),
    );
    if *ui.audio_sig.borrow() == sig {
        return;
    }
    *ui.audio_sig.borrow_mut() = sig;
    let sinks = sys.sinks.clone();
    drop(sys);
    let list = &ui.audio_list;
    clear_box(list);
    if sinks.is_empty() {
        let l = Label::new(Some("No output devices"));
        l.add_css_class("qs-hint");
        l.set_margin_top(8);
        list.append(&l);
        return;
    }
    for sink in &sinks {
        let row = list_row();
        let img = themed_image(
            &["audio-speakers-symbolic", "audio-card-symbolic", "audio-card"],
            20,
            if sink.is_default { "qs-ic" } else { "qs-ic-muted" },
        );
        img.set_valign(gtk4::Align::Center);
        row.append(&img);
        let (texts, _) = row_texts(&sink.desc, if sink.is_default { "Default output" } else { "" });
        row.append(&texts);
        row.append(&check_img(sink.is_default));
        let ui2 = ui.clone();
        let name = sink.name.clone();
        clickable(&row, move || {
            spawn_detached("pactl", &["set-default-sink", &name]);
            later(ui2.clone(), 700, true);
        });
        list.append(&row);
    }
}

const PROFILES: [(&str, &str, &str); 3] = [
    ("performance", "Performance", "power-profile-performance-symbolic"),
    ("balanced", "Balanced", "power-profile-balanced-symbolic"),
    ("power-saver", "Power Saver", "power-profile-power-saver-symbolic"),
];

fn rebuild_profile_list(ui: &Rc<Ui>) {
    let sys = ui.sys.borrow();
    let (ok, current) = (sys.pp_ok, sys.profile.clone());
    drop(sys);
    let sig = format!("pp:{ok}:{current}");
    if *ui.pp_sig.borrow() == sig {
        return;
    }
    *ui.pp_sig.borrow_mut() = sig;
    let list = &ui.profile_list;
    clear_box(list);
    if !ok {
        let l = Label::new(Some("Power profiles are unavailable on this system"));
        l.add_css_class("qs-hint");
        l.set_margin_top(8);
        list.append(&l);
        return;
    }
    for (id, name, icon) in PROFILES {
        let row = list_row();
        let img = themed_image(
            &[icon, "power-profile-balanced-symbolic"],
            20,
            if current == id { "qs-ic" } else { "qs-ic-muted" },
        );
        img.set_valign(gtk4::Align::Center);
        row.append(&img);
        let (texts, _) = row_texts(name, if current == id { "Active" } else { "" });
        row.append(&texts);
        row.append(&check_img(current == id));
        let ui2 = ui.clone();
        clickable(&row, move || {
            cmd_run(
                "busctl",
                &[
                    "--system",
                    "set-property",
                    "net.hadess.PowerProfiles",
                    "/net/hadess/PowerProfiles",
                    "net.hadess.PowerProfiles",
                    "ActiveProfile",
                    "s",
                    id,
                ],
            );
            later(ui2.clone(), 700, true);
        });
        list.append(&row);
    }
}

// ---------------------------------------------------------------------
// Refresh
// ---------------------------------------------------------------------

fn later(ui: Rc<Ui>, ms: u32, lists: bool) {
    glib::timeout_add_local_once(Duration::from_millis(ms as u64), move || {
        let after: Option<Rc<dyn Fn(&Rc<Ui>)>> = if lists {
            Some(Rc::new(|ui: &Rc<Ui>| rebuild_current_list(ui)))
        } else {
            None
        };
        refresh_basics_async(&ui, after);
    });
}

fn rebuild_current_list(ui: &Rc<Ui>) {
    match ui.stack.visible_child_name().as_deref() {
        Some("wifi") => {
            load_nets(&mut ui.sys.borrow_mut());
            rebuild_wifi_list(ui);
        }
        Some("bluetooth") => {
            load_devs(&mut ui.sys.borrow_mut());
            rebuild_bt_list(ui);
        }
        Some("audio") => {
            load_sinks(&mut ui.sys.borrow_mut());
            rebuild_audio_list(ui);
        }
        Some("profiles") => rebuild_profile_list(ui),
        _ => {}
    }
}

fn set_tile(ui: &Ui, key: &str, on: bool, glyph_name: &'static str) {
    let Some(tile) = ui.tiles.get(key) else { return };
    let t = ui.theme.borrow();
    if on {
        tile.btn.add_css_class("on");
    } else {
        tile.btn.remove_css_class("on");
    }
    let tint = if on { t.on_active } else { t.icon };
    let tex = if glyph_name == "coffee" {
        crate::assets::caffeine_texture(Some(tint))
    } else {
        glyph(glyph_name, tint)
    };
    if let Some(tex) = tex {
        tile.img.set_paintable(Some(&tex));
    }
}

fn refresh_widgets(ui: &Ui) {
    // Caffeine's stored switch is the shared truth (the
    // idle thread reads it too), so re-read it here: a
    // state written outside the tile still lands on the
    // tile and the bar pill at the next refresh.
    ui.sys.borrow_mut().caffeine = load_caffeine();
    refresh_dynamic_icons();
    let t = ui.theme.borrow().clone();
    let sys = ui.sys.borrow();

    if let Some(tex) = glyph("trash", t.icon) {
        ui.clear_img.set_paintable(Some(&tex));
    }
    if let Some(tex) = glyph("hourglass", t.icon) {
        ui.uptime_img.set_paintable(Some(&tex));
    }
    ui.uptime
        .set_text(
            &uptime_pretty(sys.uptime)
                .to_uppercase()
                .replace(' ', "\n"),
        );

    // Wi-Fi hero.
    if sys.wifi_on {
        ui.wifi.circle.add_css_class("on");
    } else {
        ui.wifi.circle.remove_css_class("on");
    }
    if let Some(tex) = crate::assets::wifi_texture(
        if sys.wifi_on {
            crate::assets::WifiState::Excellent
        } else {
            crate::assets::WifiState::Disabled
        },
        Some(if sys.wifi_on { t.on_active } else { t.icon }),
    ) {
        // Narrower canvas than the other hero glyphs:
        // 23 wide keeps the same optical height.
        ui.wifi.circle_img.set_pixel_size(23);
        ui.wifi.circle_img.set_paintable(Some(&tex));
    }
    ui.wifi.sub.set_text(if !sys.wifi_on {
        "Off"
    } else if !sys.ssid.is_empty() {
        &sys.ssid
    } else {
        "Not connected"
    });

    // Bluetooth hero.
    if sys.bt_on {
        ui.bt.circle.add_css_class("on");
    } else {
        ui.bt.circle.remove_css_class("on");
    }
    // The prepared dynamic set: crossed glyph when off,
    // plain when on, connect dots when a device is linked.
    let bt_glyph = if !sys.bt_on {
        "bluetooth-off"
    } else if !sys.bt_connected_name.is_empty() {
        "bluetooth-connect"
    } else {
        "bluetooth-on"
    };
    if let Some(tex) = glyph(bt_glyph, if sys.bt_on { t.on_active } else { t.icon }) {
        ui.bt.circle_img.set_pixel_size(24);
        ui.bt.circle_img.set_paintable(Some(&tex));
    }
    ui.bt.sub.set_text(if !sys.bt_on {
        "Off"
    } else if !sys.bt_connected_name.is_empty() {
        &sys.bt_connected_name
    } else {
        "On"
    });

    // Dark Mode hero: the state is the theme's own dark flag.
    if t.dark {
        ui.dark.circle.add_css_class("on");
    } else {
        ui.dark.circle.remove_css_class("on");
    }
    if let Some(tex) = glyph("dark-mode", if t.dark { t.on_active } else { t.icon }) {
        ui.dark.circle_img.set_paintable(Some(&tex));
    }
    ui.dark.sub.set_text(if t.dark { "On" } else { "Off" });

    // Focus hero (Do Not Disturb).
    if sys.dnd {
        ui.focus.circle.add_css_class("on");
    } else {
        ui.focus.circle.remove_css_class("on");
    }
    if let Some(tex) = glyph("bell-off", if sys.dnd { t.on_active } else { t.icon }) {
        ui.focus.circle_img.set_paintable(Some(&tex));
    }
    ui.focus.sub.set_text(if sys.dnd { "On" } else { "Off" });

    // Sliders.
    ui.guard.set(true);
    ui.bright_scale.set_value(sys.bright as f64);
    ui.sound_scale.set_value(sys.vol as f64);
    ui.guard.set(false);
    ui.bright_val.set_text(&format!("{}%", sys.bright));
    let bright_glyph = if sys.bright < 34 {
        "brightness-low"
    } else if sys.bright < 67 {
        "brightness-medium"
    } else {
        "brightness-high"
    };
    if let Some(tex) = glyph(bright_glyph, t.icon) {
        ui.bright_img.set_paintable(Some(&tex));
    }
    let sound_text = if sys.muted {
        "Muted".to_string()
    } else {
        format!("{}%", sys.vol)
    };
    ui.sound_val.set_text(&sound_text);
    let sound_level: u8 = if sys.muted || sys.vol <= 0 {
        0
    } else if sys.vol < 34 {
        1
    } else if sys.vol < 60 {
        2
    } else {
        3
    };
    if let Some(tex) = crate::assets::volume_texture(
        sound_level,
        Some(if sys.muted { t.text_muted } else { t.icon }),
    ) {
        ui.sound_img.set_paintable(Some(&tex));
    }

    // Quick tiles.
    let recording = sys.record.is_some();
    set_tile(ui, "caffeine", sys.caffeine, "coffee");
    set_tile(ui, "mirror", sys.mirror, "display-mode");
    if let Some(tile) = ui.tiles.get("mirror") {
        tile.btn.set_opacity(if sys.can_mirror { 1.0 } else { 0.4 });
        tile.btn.set_sensitive(sys.can_mirror);
    }
    set_tile(ui, "record", recording, "record");
    if let Some(tile) = ui.tiles.get("record") {
        if recording {
            let secs = sys
                .record_started
                .map(|i| i.elapsed().as_secs())
                .unwrap_or(0);
            tile.label.set_text(&format!("{}:{:02}", secs / 60, secs % 60));
        } else {
            tile.label.set_text("Screen Record");
        }
    }
    set_tile(ui, "night", sys.night, "moon");
    set_tile(ui, "picker", false, "picker");
    set_tile(ui, "output", false, "media-output");
    set_tile(ui, "zoom", sys.zoom, "zoom");
    set_tile(ui, "profile", false, "speedometer");

    // Connected device rail button and page: read from
    // the HyprConnect daemon's control socket, hidden
    // entirely when HyprConnect is not installed.
    if crate::hyprconnect::installed() {
        ui.nav_device.set_visible(true);
        match crate::hyprconnect::connected_device() {
            Some(device) => {
                ui.device_name.set_text(&device.name);
                ui.device_sub.set_text("Connected");
                match device.battery {
                    Some(b) => {
                        let name: &'static str = if device.charging {
                            "battery-charge"
                        } else {
                            match b {
                                0..=9 => "battery-0",
                                10..=19 => "battery-1",
                                20..=29 => "battery-2",
                                30..=39 => "battery-3",
                                40..=49 => "battery-4",
                                50..=59 => "battery-5",
                                60..=69 => "battery-6",
                                70..=79 => "battery-7",
                                80..=89 => "battery-8",
                                90..=99 => "battery-9",
                                _ => "battery-full",
                            }
                        };
                        if let Some(tex) = glyph(name, t.icon) {
                            ui.device_batt_img.set_paintable(Some(&tex));
                        }
                        ui.device_batt_label.set_text(&format!("{b}%"));
                        ui.device_batt_box.set_visible(true);
                    }
                    None => ui.device_batt_box.set_visible(false),
                }
                ui.nav_device.set_tooltip_text(Some(&device.name));
            }
            None => {
                ui.device_name.set_text("Connected device");
                ui.device_sub.set_text("Not connected");
                ui.device_batt_box.set_visible(false);
                ui.nav_device
                    .set_tooltip_text(Some("Connected device · Not connected"));
            }
        }
        let paused = crate::hyprconnect::clipboard_paused();
        ui.device_pause_label.set_text(if paused {
            "Resume clipboard sync"
        } else {
            "Pause clipboard sync"
        });
        if let Some(tex) = glyph(
            if paused { "device-play" } else { "device-pause" },
            t.icon,
        ) {
            ui.device_pause_img.set_paintable(Some(&tex));
        }
    } else {
        ui.nav_device.set_visible(false);
    }

    // Device action glyphs follow the theme too.
    for (img, name) in &ui.device_imgs {
        if *name == "device-pause" {
            continue;
        }
        if let Some(tex) = glyph(name, t.icon) {
            img.set_paintable(Some(&tex));
        }
    }
    // Header + power glyphs share the theme icon tint.
    for (img, name) in &ui.power_imgs {
        if let Some(tex) = glyph(name, t.icon) {
            img.set_paintable(Some(&tex));
        }
    }

    // The persistent set, diffed for the bar's pill: fire the
    // hook the moment it changes so the pill reacts to the
    // click itself, not to the panel closing later.
    {
        let now = {
            let s = ui.sys.borrow();
            (s.caffeine, s.mirror, s.night, s.dnd)
        };
        let changed = PERSISTENT_SENT.with(|c| {
            let was = c.get();
            c.set(now);
            was != now
        });
        if changed {
            // The states travel with the call: the bar must
            // not re-derive them with process spawns of its
            // own, which stall the main thread right at the
            // click and make the time-based grow animation
            // skip its first frames.
            notify_persistent([now.0, now.1, now.2, now.3]);
        }
    }
}

fn apply_theme(ui: &Ui) {
    apply_theme_inner(ui, false);
}

fn apply_theme_inner(ui: &Ui, force: bool) {
    let t = load_theme();
    let changed = force || {
        let cur = ui.theme.borrow();
        cur.dark != t.dark || cur.font != t.font || cur.panel_bg != t.panel_bg
    };
    if changed {
        ui.provider.load_from_data(&theme_css(&t));
        ui.bright_scale.set_colors(t.panel_surface, t.active);
        ui.sound_scale.set_colors(t.panel_surface, t.active);
        ui.card_bg.set_color(t.panel_bg);
        *ui.theme.borrow_mut() = t;
        paint_nav(ui);
    }
    // The rail's zone alpha follows the transparency
    // switch, which is not part of the theme proper:
    // repaint it even when the theme itself is unchanged.
    let surface = ui.theme.borrow().panel_surface;
    ui.card_bg.set_rail(68.0, surface);
}

/// Repaint the rail's nav buttons for the visible pager page:
/// the active one carries the accent fill and the on-accent
/// glyph, the other stays quiet with the plain icon tint. The
/// glyph tints are baked into the textures, so this runs on
/// page switches as well as theme changes.
fn paint_nav(ui: &Ui) {
    let page = ui.pager.visible_child_name();
    let page = page.as_deref().unwrap_or("cc");
    let (icon, on_active) = {
        let t = ui.theme.borrow();
        (t.icon, t.on_active)
    };
    let tint = |active: bool| if active { on_active } else { icon };
    if let Some(tex) = glyph("sliders", tint(page == "cc")) {
        ui.nav_cc_img.set_paintable(Some(&tex));
    }
    if let Some(tex) = glyph("bell", tint(page == "notifs")) {
        ui.nav_notif_img.set_paintable(Some(&tex));
    }
    if let Some(tex) = glyph("set-connected", tint(page == "device")) {
        ui.nav_device_img.set_paintable(Some(&tex));
    }
    for (btn, active) in [
        (&ui.nav_cc, page == "cc"),
        (&ui.nav_notif, page == "notifs"),
        (&ui.nav_device, page == "device"),
    ] {
        if active {
            btn.add_css_class("on");
        } else {
            btn.remove_css_class("on");
        }
    }
}

/// Switch the panel's top-level page. The notifications page sits
/// to the LEFT of the Control Center page: heading there slides
/// the content rightward (a rightward swipe), heading back slides
/// it left. The rail's nav buttons follow the page.
fn show_pager_page(ui: &Rc<Ui>, page: &str) {
    if ui.pager.visible_child_name().as_deref() == Some(page) {
        return;
    }
    ui.pager
        .set_transition_type(gtk4::StackTransitionType::Crossfade);
    ui.pager.set_visible_child_name(page);
    paint_nav(ui);
}

fn refresh_full(ui: &Rc<Ui>) {
    // Take keyboard focus so Escape reaches the panel's key
    // controller even though it was opened by a bar click.
    ui.window.grab_focus();
    (ui.render_notifs)();
    show_pager_page(ui, "cc");
    apply_theme(ui);
    // Paint instantly with the last known state; the fresh
    // subprocess bundle lands a moment later (see
    // refresh_basics_async), repaints, and only then is the
    // visible page's list rebuilt from the new data.
    refresh_widgets(ui);
    refresh_basics_async(
        ui,
        Some(Rc::new(|ui: &Rc<Ui>| rebuild_current_list(ui))),
    );
}

// ---------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------

/// Switch the colour scheme. Shared by the Dark Mode tile
/// below and the Settings Appearance page. The palette
/// module owns the mode now: it records the choice, runs
/// the system bridge, and regenerates the theme, which
/// repaints this panel through the theme hook as well.
pub(crate) fn set_dark_mode(dark: bool) {
    crate::palette::set_dark_mode(dark);
}

fn toggle_dark(ui: &Rc<Ui>) {
    let new_dark = !ui.theme.borrow().dark;
    set_dark_mode(new_dark);
    apply_theme(ui);
    refresh_widgets(ui);
}

fn toggle_caffeine(ui: &Rc<Ui>) {
    {
        let mut sys = ui.sys.borrow_mut();
        sys.caffeine = !sys.caffeine;
        save_caffeine(sys.caffeine);
    }
    refresh_widgets(ui);
}

fn toggle_night(ui: &Rc<Ui>) {
    if ui.sys.borrow().night {
        cmd_run("pkill", &["-x", "hyprsunset"]);
    } else {
        spawn_detached("bash", &["-c", "hyprsunset -t 4500 >/dev/null 2>&1 &"]);
    }
    later(ui.clone(), 500, false);
}

fn toggle_zoom(ui: &Rc<Ui>) {
    let target = if ui.sys.borrow().zoom { "1.0" } else { "2.0" };
    let eval = format!(
        "hl.config({{ cursor = {{ zoom_factor = {target}, zoom_rigid = false }} }})"
    );
    cmd_run("hyprctl", &["eval", &eval]);
    later(ui.clone(), 500, false);
}

/// Hardware encoding for the recorder when the machine offers
/// it: a DRM render node plus ffmpeg's h264_vaapi encoder means
/// wf-recorder can encode on the GPU (any VAAPI-capable vendor)
/// at a fraction of the software x264 cost. Returns None when
/// either piece is missing, and the recording then keeps the
/// software default. Probed on every start; both checks are
/// cheap next to a recording session.
fn vaapi_args() -> Option<Vec<String>> {
    let node = (128..=135)
        .map(|n| format!("/dev/dri/renderD{n}"))
        .find(|p| std::path::Path::new(p).exists())?;
    let encoders = cmd_out("ffmpeg", &["-hide_banner", "-encoders"])?;
    if !encoders.contains("h264_vaapi") {
        return None;
    }
    Some(vec![
        "-c".to_string(),
        "h264_vaapi".to_string(),
        "-d".to_string(),
        node,
    ])
}

fn toggle_record(ui: &Rc<Ui>) {
    let mut started = false;
    {
        let mut sys = ui.sys.borrow_mut();
        if let Some(child) = sys.record.take() {
            let pid = child.id();
            cmd_run("kill", &["-INT", &pid.to_string()]);
            std::thread::spawn(move || {
                let mut child = child;
                let _ = child.wait();
            });
            sys.record_started = None;
        } else {
            let dir = format!("{}/Videos/Screencasts", home());
            let _ = std::fs::create_dir_all(&dir);
            let now = glib::DateTime::now_local().expect("local time");
            let stamp = now.format("%Y%m%d_%H%M%S").expect("stamp");
            let file = format!("{dir}/Recording_{stamp}.mp4");
            let mut args: Vec<String> = vec!["wf-recorder".to_string()];
            if let Some(out) = cmd_out("hyprctl", &["monitors", "-j"]) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) {
                    if let Some(name) = v.as_array().and_then(|arr| {
                        arr.iter()
                            .find(|m| m["focused"].as_bool() == Some(true))
                            .and_then(|m| m["name"].as_str().map(|s| s.to_string()))
                    }) {
                        if name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
                        {
                            args.push("-o".to_string());
                            args.push(name);
                        }
                    }
                }
            }
            if let Some(codec) = vaapi_args() {
                args.extend(codec);
            }
            args.push("-a".to_string());
            args.push("-f".to_string());
            args.push(file.clone());
            let arg_refs: Vec<&str> = args[1..].iter().map(|s| s.as_str()).collect();
            if let Some(child) = spawn_child(&args[0], &arg_refs) {
                sys.record = Some(child);
                sys.record_started = Some(Instant::now());
                sys.record_file = file;
                started = true;
            }
        }
    }
    if started {
        let file_name = ui
            .sys
            .borrow()
            .record_file
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string();
        // Fire-and-forget, never cmd_run: this shell owns the
        // notification service, so a blocking notify-send waits
        // for a reply only this same main loop can produce and
        // the whole interface freezes until the D-Bus timeout
        // (the old "screen recording freezes the shell" bug).
        cmd_spawn(
            "notify-send",
            &["-a", "Screencast", "-t", "4000", "Screencast recording", &file_name],
        );
    }
    refresh_widgets(ui);
}

/// Mirror toggle in the DisplayService spirit: full monitor specs
/// for every output through one eval, mirror cleared explicitly
/// (an absent mirror field does not un-mirror on this Hyprland).
/// Runtime-only — the QML service also persists monitors.lua.
fn toggle_mirror(ui: &Rc<Ui>) {
    let Some(out) = cmd_out("hyprctl", &["monitors", "all", "-j"]) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) else {
        return;
    };
    let Some(arr) = v.as_array() else { return };
    struct Mon {
        name: String,
        mode: String,
        x: i64,
        y: i64,
        scale: f64,
        mirror_of: String,
        ws: i64,
        focused: bool,
    }
    let mons: Vec<Mon> = arr
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?.to_string();
            let w = m["width"].as_i64()?;
            let h = m["height"].as_i64()?;
            let r = m["refreshRate"].as_f64().unwrap_or(60.0);
            let mirror_of = match &m["mirrorOf"] {
                serde_json::Value::String(s) if s != "none" && !s.is_empty() => s.clone(),
                serde_json::Value::Number(n) if n.as_i64() != Some(-1) => n.to_string(),
                _ => String::new(),
            };
            Some(Mon {
                name,
                mode: format!("{w}x{h}@{r:.2}"),
                x: m["x"].as_i64().unwrap_or(0),
                y: m["y"].as_i64().unwrap_or(0),
                scale: m["scale"].as_f64().unwrap_or(1.0),
                mirror_of,
                ws: m["activeWorkspace"]["id"].as_i64().unwrap_or(1),
                focused: m["focused"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    if mons.len() < 2 {
        return;
    }
    let spec = |m: &Mon, x: i64, y: i64, mirror: &str| {
        let scale = if m.scale.fract() == 0.0 {
            format!("{}", m.scale as i64)
        } else {
            format!("{}", m.scale)
        };
        format!(
            "hl.monitor({{ output = \"{}\", mode = \"{}\", position = \"{}x{}\", scale = {}, mirror = \"{}\" }})",
            m.name, m.mode, x, y, scale, mirror
        )
    };
    let any_mirror = mons.iter().any(|m| !m.mirror_of.is_empty());
    let focused_name = mons
        .iter()
        .find(|m| m.focused)
        .map(|m| m.name.clone())
        .unwrap_or_default();
    let mut lua = String::new();
    if any_mirror {
        // Layout restore: lay the outputs side by side
        // at y=0, like DisplayService's booted-mirrored
        // path. The workspace restore is separate —
        // scheduled below from the snapshot taken when
        // mirroring was switched on.
        let mut cursor: i64 = 0;
        for m in &mons {
            lua.push_str(&spec(m, cursor, 0, ""));
            lua.push('\n');
            let logical_w = (m.mode.split('x').next().and_then(|w| w.parse::<f64>().ok())
                .unwrap_or(1920.0)
                / m.scale)
                .round() as i64;
            cursor += logical_w;
        }
    } else {
        let source = mons
            .iter()
            .find(|m| m.name.starts_with("eDP"))
            .unwrap_or(&mons[0]);
        let target = mons
            .iter()
            .find(|m| m.name != source.name)
            .unwrap_or(&mons[1]);
        // Snapshot the target's workspace: un-mirroring
        // later puts it back there instead of landing
        // on a fresh empty workspace (Sahrul's ask).
        save_mirror_snapshot(&target.name, target.ws);
        for m in &mons {
            let mirror = if m.name == target.name {
                source.name.as_str()
            } else {
                ""
            };
            lua.push_str(&spec(m, m.x, m.y, mirror));
            lua.push('\n');
        }
    }
    cmd_run("hyprctl", &["eval", &lua]);
    if any_mirror {
        // Give the new layout a moment to land, then
        // put the un-mirrored output back on the
        // workspace it had before mirroring.
        glib::timeout_add_local_once(Duration::from_millis(700), move || {
            restore_mirror_workspace(&focused_name);
        });
    }
    later(ui.clone(), 800, false);
}

/// Persist the mirrored output's workspace at
/// mirror-on, in state.json under "mirror_restore"
/// (merge-written like every other key there).
pub(crate) fn save_mirror_snapshot(name: &str, ws: i64) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    root["mirror_restore"] = serde_json::json!({ "monitor": name, "workspace": ws });
    if let Ok(text) = serde_json::to_string_pretty(&root) {
        let _ = std::fs::write(&path, text);
    }
}

/// Read the snapshot back and clear it, so a stale
/// one can never fire twice.
fn take_mirror_snapshot() -> Option<(String, i64)> {
    let path = crate::state_json_path();
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())?;
    let snap = root.get("mirror_restore")?.clone();
    let name = snap["monitor"].as_str()?.to_string();
    let ws = snap["workspace"].as_i64()?;
    if let Some(obj) = root.as_object_mut() {
        obj.remove("mirror_restore");
    }
    if let Ok(text) = serde_json::to_string_pretty(&root) {
        let _ = std::fs::write(&path, text);
    }
    Some((name, ws))
}

/// After an un-mirror: if the output that was
/// mirrored is not showing the workspace it had
/// before mirroring, focus that workspace (which
/// shows it on its owning output) and hand focus
/// back to the output the user was on.
pub(crate) fn restore_mirror_workspace(focused_name: &str) {
    let Some((name, ws)) = take_mirror_snapshot() else {
        return;
    };
    let Some(out) = cmd_out("hyprctl", &["monitors", "-j"]) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&out) else {
        return;
    };
    let Some(arr) = v.as_array() else { return };
    let current = arr
        .iter()
        .find(|m| m["name"].as_str() == Some(name.as_str()))
        .and_then(|m| m["activeWorkspace"]["id"].as_i64());
    if current == Some(ws) {
        return; // already back where it belongs
    }
    // hl.dsp.* calls only BUILD a dispatcher table;
    // nothing happens until hl.dispatch() runs it
    // (that is why a bare hl.dsp.focus eval silently
    // did nothing here). The workspace focus also
    // recreates the workspace if mirroring let an
    // empty one be destroyed.
    let mut lua = format!("hl.dispatch(hl.dsp.focus({{ workspace = {ws} }}))");
    if !focused_name.is_empty() && focused_name != name {
        lua.push_str(&format!(
            "\nhl.dispatch(hl.dsp.focus({{ monitor = \"{focused_name}\" }}))"
        ));
    }
    cmd_run("hyprctl", &["eval", &lua]);
}

fn start_bt_scan(ui: &Rc<Ui>) {
    let mut sys = ui.sys.borrow_mut();
    if sys.bt_on && sys.bt_scan.is_none() {
        // bluetoothctl scan on exits at once outside an
        // interactive session, so hold discovery open by
        // feeding scan on and keeping stdin alive.
        sys.bt_scan = spawn_child(
            "bash",
            &["-c", "(echo scan on; sleep infinity) | bluetoothctl"],
        );
    }
}

fn stop_bt_scan(ui: &Rc<Ui>) {
    if let Some(mut child) = ui.sys.borrow_mut().bt_scan.take() {
        let _ = child.kill();
    }
}

// ---------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------

const POWER_ACTIONS: [(&str, &str, &[&str]); 6] = [
    ("Lock", "lock", &["jml-lock"]),
    ("Hibernate", "moon-sleep", &["systemctl", "hibernate"]),
    ("Logout", "logout", &["hyprctl", "dispatch", "exit"]),
    ("Shutdown", "power", &["systemctl", "poweroff"]),
    ("Suspend", "moon", &["systemctl", "suspend"]),
    ("Restart", "reboot", &["systemctl", "reboot"]),
];

/// A widget that snapshots its single child through a rounded
/// clip matching the panel's 36px corners. GtkStack clips its
/// sliding pages to its own sharp rectangle, so without this the
/// pages' content pokes past the panel's rounded outline during
/// a swipe, showing up as sharp-cornered fragments at the corners.
pub(crate) mod rounded_clip;


// ---------------------------------------------------------------------
// Notification server: org.freedesktop.Notifications on the session
// bus (gio D-Bus, dispatched on the GTK main context). Notifications
// land in a bounded store (50; image payloads are never kept, only
// the icon name/path) that the panel's second page renders. Closed
// reasons follow the spec: 1 expired, 2 dismissed, 3 closed by call.
// ---------------------------------------------------------------------

const NOTIF_XML: &str = r#"<node>
  <interface name="org.freedesktop.Notifications">
    <method name="GetCapabilities">
      <arg type="as" direction="out"/>
    </method>
    <method name="Notify">
      <arg type="s" direction="in"/><arg type="u" direction="in"/>
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="s" direction="in"/><arg type="as" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
      <arg type="u" direction="out"/>
    </method>
    <method name="CloseNotification">
      <arg type="u" direction="in"/>
    </method>
    <method name="GetServerInformation">
      <arg type="s" direction="out"/><arg type="s" direction="out"/>
      <arg type="s" direction="out"/><arg type="s" direction="out"/>
    </method>
    <signal name="NotificationClosed">
      <arg type="u"/><arg type="u"/>
    </signal>
    <signal name="ActionInvoked">
      <arg type="u"/><arg type="s"/>
    </signal>
  </interface>
</node>"#;

const NOTIF_PATH: &str = "/org/freedesktop/Notifications";
const NOTIF_IFACE: &str = "org.freedesktop.Notifications";
const MAX_NOTIFS: usize = 50;

#[derive(Clone)]
struct Notif {
    id: u32,
    app_name: String,
    app_icon: String,
    summary: String,
    body: String,
    actions: Vec<(String, String)>,
    /// Placeholder for the inline-reply entry, from the
    /// x-kde-reply-placeholder-text hint.
    reply_placeholder: Option<String>,
    received: std::time::SystemTime,
}

type NotifStore = Rc<RefCell<Vec<Notif>>>;
type NotifConn = Rc<RefCell<Option<gtk4::gio::DBusConnection>>>;

fn emit_notif_closed(conn: &NotifConn, id: u32, reason: u32) {
    if let Some(c) = conn.borrow().as_ref() {
        let _ = c.emit_signal(
            None,
            NOTIF_PATH,
            NOTIF_IFACE,
            "NotificationClosed",
            Some(&(id, reason).to_variant()),
        );
    }
}

fn emit_action_invoked(conn: &NotifConn, id: u32, key: &str) {
    if let Some(c) = conn.borrow().as_ref() {
        let _ = c.emit_signal(
            None,
            NOTIF_PATH,
            NOTIF_IFACE,
            "ActionInvoked",
            Some(&(id, key.to_string()).to_variant()),
        );
    }
}

/// The inline-reply answer, the KDE extension signal
/// chat apps listen for after offering the inline-reply
/// action.
/// Whether an action label is a reply action in one of the
/// languages senders commonly ship. Phone forwarders send
/// the phone's own reply button beside the inline-reply
/// action; that button stays, with its own label, and
/// pressing it opens the inline entry instead of firing
/// the plain action.
fn is_reply_label(label: &str) -> bool {
    matches!(
        label.trim().to_lowercase().as_str(),
        "reply" | "balas" | "responder" | "répondre" | "antworten" | "rispondi"
            | "responderen" | "odpowiedz" | "yanıtla" | "ответить" | "返信" | "回复" | "답장"
    )
}

fn emit_notification_replied(conn: &NotifConn, id: u32, text: &str) {
    if let Some(c) = conn.borrow().as_ref() {
        let _ = c.emit_signal(
            None,
            NOTIF_PATH,
            NOTIF_IFACE,
            "NotificationReplied",
            Some(&(id, text.to_string()).to_variant()),
        );
    }
}

/// Remove one notification from the store; true when it existed.
fn notif_remove(store: &NotifStore, id: u32) -> bool {
    let mut list = store.borrow_mut();
    let before = list.len();
    list.retain(|n| n.id != id);
    list.len() != before
}

// ---------- Notification sounds ----------

/// Where a bundled notification sound is extracted so pw-play
/// can open it: the player takes a file path, so the embedded
/// bytes are written out once (and again if their size changes).
fn notif_sound_file(asset: &str) -> Option<std::path::PathBuf> {
    let bytes = crate::assets::asset_bytes(asset)?;
    let dir = std::path::PathBuf::from(format!("{}/.cache/jml-shell/sounds", home()));
    let file = dir.join(format!("{asset}.wav"));
    let fresh = std::fs::metadata(&file)
        .map(|m| m.len() == bytes.len() as u64)
        .unwrap_or(false);
    if !fresh {
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(&file, bytes).ok()?;
    }
    Some(file)
}

/// Play the sound for an incoming notification. Focus (DND)
/// mode silences sounds along with banners, an app's own
/// suppress-sound hint is honoured, and an app-supplied sound
/// file wins over the bundled pair. Low urgency stays silent;
/// critical takes the brighter bundled sound, normal the
/// softer one.
fn play_notif_sound(hints: &std::collections::HashMap<String, glib::Variant>) {
    if load_dnd() {
        return;
    }
    if hints.get("suppress-sound").and_then(|v| v.get::<bool>()) == Some(true) {
        return;
    }
    if let Some(path) = hints.get("sound-file").and_then(|v| v.get::<String>()) {
        if std::path::Path::new(&path).exists() {
            spawn_detached("pw-play", &[&path]);
        }
        return;
    }
    let urgency = hints.get("urgency").and_then(|v| v.get::<u8>()).unwrap_or(1);
    if urgency == 0 {
        return;
    }
    let asset = if urgency >= 2 { "notif-critical" } else { "notif" };
    if let Some(file) = notif_sound_file(asset) {
        spawn_detached("pw-play", &[&file.to_string_lossy()]);
    }
}

// ---------- Notification banners ----------

/// Action buttons sit two to a row, never all on one:
/// a plain horizontal box reports the sum of every button
/// as its minimum and natural width, which stretched the
/// toast far past its 368px maximum whenever a sender
/// offered many actions (CSS max-width cannot shrink a
/// widget below its minimum, and a FlowBox still reports
/// a full line as its natural width). Hand-built rows of
/// two keep the card at its width and stack downward;
/// each label ellipsizes with the full text as tooltip.
fn action_rows(buttons: Vec<Button>) -> GtkBox {
    let rows = GtkBox::new(Orientation::Vertical, 6);
    rows.set_margin_top(6);
    let mut iter = buttons.into_iter();
    loop {
        let pair: Vec<Button> = iter.by_ref().take(2).collect();
        if pair.is_empty() {
            break;
        }
        let row = GtkBox::new(Orientation::Horizontal, 6);
        row.set_homogeneous(true);
        for btn in pair {
            btn.set_hexpand(true);
            row.append(&btn);
        }
        rows.append(&row);
    }
    rows
}

fn action_button(label: &str) -> Button {
    let btn = Button::with_label(label);
    btn.add_css_class("qs-smallbtn");
    if let Some(l) = btn.child().and_downcast::<Label>() {
        l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        l.set_max_width_chars(14);
    }
    btn.set_tooltip_text(Some(label));
    btn.set_focusable(false);
    btn
}

thread_local! {
    /// Notifications whose actions are expanded. Kept by id
    /// outside the widgets so re-rendering the center list
    /// (a new notification arriving, one being dismissed)
    /// does not fold a card the user opened back up.
    static EXPANDED_NOTIFS: RefCell<HashSet<u32>> =
        RefCell::new(HashSet::new());
}

/// Drop expanded state for notifications that are gone.
fn prune_expanded_notifs(live: &[Notif]) {
    EXPANDED_NOTIFS.with(|set| {
        set.borrow_mut()
            .retain(|id| live.iter().any(|n| n.id == *id));
    });
}

/// Wrap a card's actions in a revealer with its chevron:
/// closed cards all sit at the same compact height no
/// matter how many actions the sender offered, and the
/// chevron (down to open, up to close) expands the card
/// downward to show every action two to a row. The
/// chevron lives outside the card's clickable text area,
/// so toggling it never fires the default action.
fn expandable_actions(id: u32, content: GtkBox) -> (gtk4::Revealer, Button) {
    let expanded = EXPANDED_NOTIFS.with(|set| set.borrow().contains(&id));
    let revealer = gtk4::Revealer::new();
    revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
    revealer.set_transition_duration(180);
    revealer.set_child(Some(&content));
    revealer.set_reveal_child(expanded);
    let chevron = Button::new();
    chevron.add_css_class("qs-menubtn");
    chevron.set_size_request(28, 28);
    chevron.set_margin_end(8);
    chevron.set_valign(gtk4::Align::Start);
    chevron.set_focusable(false);
    let glyph_name = if expanded {
        "tray-chevron-up"
    } else {
        "tray-chevron-down"
    };
    chevron.set_child(Some(&glyph_image(
        glyph_name,
        load_theme().icon,
        16,
    )));
    chevron.set_tooltip_text(Some(if expanded {
        "Hide actions"
    } else {
        "Show actions"
    }));
    let revealer_c = revealer.clone();
    chevron.connect_clicked(move |btn| {
        let now = EXPANDED_NOTIFS.with(|set| {
            let mut set = set.borrow_mut();
            if set.contains(&id) {
                set.remove(&id);
                false
            } else {
                set.insert(id);
                true
            }
        });
        revealer_c.set_reveal_child(now);
        btn.set_child(Some(&glyph_image(
            if now {
                "tray-chevron-up"
            } else {
                "tray-chevron-down"
            },
            load_theme().icon,
            16,
        )));
        btn.set_tooltip_text(Some(if now {
            "Hide actions"
        } else {
            "Show actions"
        }));
    });
    (revealer, chevron)
}

/// The transient banner stack: cards in a small layer window
/// above the bar's right end, announcing notifications as they
/// arrive. Banners are a view on the store, not the store
/// itself: a banner timing out hides only its card, while
/// dismissing from a banner closes the notification for real.
/// Focus (DND) mode suppresses banners entirely; the
/// notifications still land in the panel's history.
struct Banners {
    window: ApplicationWindow,
    list: GtkBox,
    cards: RefCell<std::collections::HashMap<u32, gtk4::Widget>>,
    order: RefCell<Vec<u32>>,
    store: NotifStore,
    conn: NotifConn,
    changed: Rc<dyn Fn()>,
}

impl Banners {
    fn announce(self: &Rc<Self>, n: &Notif, timeout_ms: u64) {
        if load_dnd() {
            return;
        }
        self.hide(n.id);
        let card = self.build_card(n);
        self.list.append(&card);
        self.cards
            .borrow_mut()
            .insert(n.id, card.upcast::<gtk4::Widget>());
        self.order.borrow_mut().push(n.id);
        while self.order.borrow().len() > 4 {
            let oldest = self.order.borrow()[0];
            self.hide(oldest);
        }
        // Anchor follows the bar, like the panel: the
        // toast stack hugs the corner nearest the bar's
        // Control Center seat.
        {
            use crate::barcfg::BarPos as P;
            let (top, bottom, left, right) = match crate::barcfg::get().position {
                P::Top => (true, false, false, true),
                P::Left => (false, true, true, false),
                P::Right => (false, true, false, true),
                P::Bottom => (false, true, false, true),
            };
            self.window.set_anchor(Edge::Top, top);
            self.window.set_anchor(Edge::Bottom, bottom);
            self.window.set_anchor(Edge::Left, left);
            self.window.set_anchor(Edge::Right, right);
            self.window.set_margin(Edge::Top, if top { 10 } else { 0 });
            self.window.set_margin(Edge::Bottom, if bottom { 10 } else { 0 });
            self.window.set_margin(Edge::Left, if left { 12 } else { 0 });
            self.window.set_margin(Edge::Right, if right { 12 } else { 0 });
        }
        self.window.set_visible(true);
        let me = self.clone();
        let id = n.id;
        glib::timeout_add_local_once(
            std::time::Duration::from_millis(timeout_ms),
            move || me.hide(id),
        );
    }

    fn hide(&self, id: u32) {
        if let Some(w) = self.cards.borrow_mut().remove(&id) {
            self.list.remove(&w);
        }
        self.order.borrow_mut().retain(|x| *x != id);
        if self.cards.borrow().is_empty() {
            self.window.set_visible(false);
        }
    }

    fn hide_all(&self) {
        for id in self.order.borrow().clone() {
            self.hide(id);
        }
    }

    fn dismiss(&self, id: u32) {
        if notif_remove(&self.store, id) {
            emit_notif_closed(&self.conn, id, 2);
        }
        self.hide(id);
        (self.changed)();
    }

    fn build_card(self: &Rc<Self>, n: &Notif) -> GtkBox {
        let theme = gtk4::IconTheme::for_display(
            &gtk4::gdk::Display::default().expect("display available"),
        );
        let card = GtkBox::new(Orientation::Horizontal, 0);
        card.add_css_class("qs-notif");
        card.add_css_class("qs-banner");
        let disc = gtk4::CenterBox::new();
        disc.add_css_class("qs-circle");
        disc.set_size_request(40, 40);
        disc.set_margin_start(12);
        disc.set_margin_top(12);
        disc.set_margin_bottom(12);
        disc.set_valign(gtk4::Align::Start);
        let icon_widget: gtk4::Widget = if n.app_icon.starts_with('/')
            || n.app_icon.starts_with("file://")
        {
            let path = n.app_icon.strip_prefix("file://").unwrap_or(&n.app_icon);
            let img = Image::from_file(path);
            img.set_pixel_size(20);
            img.upcast()
        } else if !n.app_icon.is_empty() && theme.has_icon(&n.app_icon) {
            let img = Image::from_icon_name(&n.app_icon);
            img.set_pixel_size(20);
            img.upcast()
        } else {
            let letter = n
                .app_name
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            let label = Label::new(Some(&letter));
            label.add_css_class("qs-ctitle");
            label.upcast()
        };
        disc.set_center_widget(Some(&icon_widget));
        card.append(&disc);

        let middle = GtkBox::new(Orientation::Vertical, 0);
        middle.set_hexpand(true);
        middle.set_margin_start(10);
        middle.set_margin_top(10);
        middle.set_margin_bottom(10);
        let app_label = Label::new(Some(&n.app_name));
        app_label.add_css_class("qs-csub");
        app_label.set_halign(gtk4::Align::Start);
        app_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        app_label.set_max_width_chars(34);
        middle.append(&app_label);
        let summary = Label::new(Some(&n.summary));
        summary.add_css_class("qs-ctitle");
        summary.set_halign(gtk4::Align::Start);
        summary.set_wrap(true);
        summary.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        summary.set_lines(2);
        summary.set_max_width_chars(30);
        summary.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        middle.append(&summary);
        if !n.body.is_empty() {
            let body = Label::new(Some(&n.body));
            body.add_css_class("qs-hsub");
            body.set_halign(gtk4::Align::Start);
            body.set_wrap(true);
            body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body.set_lines(2);
            body.set_max_width_chars(34);
            body.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            middle.append(&body);
        }
        let named: Vec<(String, String)> = n
            .actions
            .iter()
            .filter(|(key, label)| {
                key != "default"
                    && key != "inline-reply"
                    && !(n.actions.iter().any(|(k, _)| k == "inline-reply")
                        && is_reply_label(label))
            })
            .cloned()
            .collect();
        let reply_label = n
            .actions
            .iter()
            .find(|(key, _)| key == "inline-reply")
            .map(|(_, label)| label.clone());
        // Actions hide behind the card's chevron (see
        // expandable_actions), so every action can stay:
        // a closed toast is the same compact height
        // however many the sender offered, and expanding
        // shows them all two to a row.
        let actions_box = GtkBox::new(Orientation::Vertical, 0);
        let mut action_btns: Vec<Button> = Vec::new();
        for (key, label) in named {
            let btn = action_button(&label);
            let me = self.clone();
            let conn = self.conn.clone();
            let id = n.id;
            btn.connect_clicked(move |_| {
                emit_action_invoked(&conn, id, &key);
                me.dismiss(id);
            });
            action_btns.push(btn);
        }
        if reply_label.is_none() && !action_btns.is_empty() {
            actions_box.append(&action_rows(std::mem::take(&mut action_btns)));
        }
        if reply_label.is_some() {
            // The reply action first, like every other
            // action; the entry appears when it is pressed.
            // A sender's own reply button (a forwarded
            // phone notification's Balas) keeps its label.
            let btn_label = n
                .actions
                .iter()
                .find(|(key, label)| key != "inline-reply" && is_reply_label(label))
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| "Reply".to_string());
            let reply_btn = action_button(&btn_label);
            action_btns.push(reply_btn.clone());
            actions_box.append(&action_rows(std::mem::take(&mut action_btns)));
            let row = GtkBox::new(Orientation::Horizontal, 6);
            row.set_margin_top(6);
            row.set_visible(false);
            let entry = gtk4::Entry::new();
            entry.add_css_class("qs-reply-entry");
            entry.set_hexpand(true);
            let placeholder = n
                .reply_placeholder
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Write a reply...".to_string());
            entry.set_placeholder_text(Some(&placeholder));
            let send = Button::with_label("Send");
            send.add_css_class("qs-smallbtn");
            send.set_focusable(false);
            let me = self.clone();
            let conn = self.conn.clone();
            let id = n.id;
            let entry_c = entry.clone();
            let submit = move || {
                let text = entry_c.text().to_string();
                if !text.trim().is_empty() {
                    emit_notification_replied(&conn, id, &text);
                    me.dismiss(id);
                }
            };
            let submit_c = submit.clone();
            entry.connect_activate(move |_| submit_c());
            send.connect_clicked(move |_| submit());
            row.append(&entry);
            row.append(&send);
            actions_box.append(&row);
            let row_c = row.clone();
            let entry_c = entry.clone();
            let win_c = self.window.clone();
            reply_btn.connect_clicked(move |btn| {
                btn.set_visible(false);
                row_c.set_visible(true);
                win_c.set_keyboard_mode(
                    gtk4_layer_shell::KeyboardMode::OnDemand,
                );
                entry_c.grab_focus();
            });
        }
        let mut chevron = None;
        if actions_box.first_child().is_some() {
            let (revealer, btn) = expandable_actions(n.id, actions_box);
            middle.append(&revealer);
            chevron = Some(btn);
        }
        if n.actions.iter().any(|(key, _)| key == "default") {
            let me = self.clone();
            let conn = self.conn.clone();
            let id = n.id;
            clickable(&middle, move || {
                emit_action_invoked(&conn, id, "default");
                me.dismiss(id);
            });
        }
        card.append(&middle);

        let close_btn = Button::new();
        close_btn.add_css_class("qs-menubtn");
        close_btn.set_size_request(28, 28);
        close_btn.set_margin_top(8);
        close_btn.set_margin_end(8);
        close_btn.set_valign(gtk4::Align::Start);
        close_btn.set_focusable(false);
        let x_label = Label::new(Some("\u{00d7}"));
        x_label.add_css_class("qs-x");
        close_btn.set_child(Some(&x_label));
        let me = self.clone();
        let id = n.id;
        close_btn.connect_clicked(move |_| me.dismiss(id));
        let side = GtkBox::new(Orientation::Vertical, 0);
        side.set_valign(gtk4::Align::Start);
        side.append(&close_btn);
        if let Some(btn) = chevron {
            side.append(&btn);
        }
        card.append(&side);
        card
    }
}

fn build_banners(
    app: &Application,
    store: &NotifStore,
    conn: &NotifConn,
    changed: &Rc<dyn Fn()>,
) -> Rc<Banners> {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell \u{2014} Notifications")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-banners"));
    window.set_layer(Layer::Overlay);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.set_anchor(Edge::Left, false);
    window.set_margin(Edge::Right, 12);
    window.set_margin(Edge::Bottom, 10);
    // No keyboard by default: a toast must never steal
    // focus when it appears. The inline-reply button
    // switches the window to on-demand so its entry can
    // take the keyboard only after a deliberate click.
    window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::None);
    crate::panels::register_focus_guard(&window);
    // Presses on a toast are presses on the Control
    // Center's own surface for the outside-press watcher:
    // dismissing or acting on a banner must not close the
    // panel behind it.
    crate::panels::track_window("control-center", &window);
    let list = GtkBox::new(Orientation::Vertical, 8);
    list.set_size_request(368, -1);
    window.set_child(Some(&list));
    window.set_visible(false);
    Rc::new(Banners {
        window,
        list,
        cards: RefCell::new(std::collections::HashMap::new()),
        order: RefCell::new(Vec::new()),
        store: store.clone(),
        conn: conn.clone(),
        changed: changed.clone(),
    })
}

fn rel_time(at: std::time::SystemTime) -> String {
    let secs = at.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    if secs < 60 {
        "now".to_string()
    } else if secs < 3600 {
        format!("{} min", secs / 60)
    } else if secs < 86400 {
        format!("{} hr", secs / 3600)
    } else {
        format!("{} d", secs / 86400)
    }
}

/// Own org.freedesktop.Notifications and serve it. The connection
/// is shared with the panel (close buttons emit signals on it).
/// Fills `conn_out` once the name is ours; a no-op if another
/// daemon already holds the name.
fn start_notification_server(
    store: NotifStore,
    changed: Rc<dyn Fn()>,
    conn_out: NotifConn,
    on_notify: Rc<dyn Fn(u32, u64)>,
    on_closed: Rc<dyn Fn(u32)>,
) {
    use gtk4::gio;
    use gtk4::glib;
    let connection = match gio::bus_get_sync(
        gio::BusType::Session,
        Option::<&gio::Cancellable>::None,
    ) {
        Ok(c) => c,
        Err(_) => return,
    };
    let node = match gio::DBusNodeInfo::for_xml(NOTIF_XML) {
        Ok(n) => n,
        Err(_) => return,
    };
    let Some(interface) = node.lookup_interface(NOTIF_IFACE) else {
        return;
    };
    let next_id = Rc::new(Cell::new(1u32));
    let conn_slot = conn_out.clone();
    let registered = connection
        .register_object(NOTIF_PATH, &interface)
        .method_call(
            move |_conn: gio::DBusConnection,
                  _sender: Option<&str>,
                  _path: &str,
                  _iface: Option<&str>,
                  method: &str,
                  params: glib::Variant,
                  invocation: gio::DBusMethodInvocation| {
            match method {
                "GetCapabilities" => {
                    let caps: Vec<String> = ["actions", "body", "icon-static", "persistence", "inline-reply"]
                        .iter()
                        .map(|s| s.to_string())
                        .collect();
                    invocation.return_value(Some(&(caps,).to_variant()));
                }
                "GetServerInformation" => {
                    invocation.return_value(Some(&(
                        "JML Shell".to_string(),
                        "Sahrul Jamil".to_string(),
                        env!("CARGO_PKG_VERSION").to_string(),
                        "1.2".to_string(),
                    )
                        .to_variant()));
                }
                "Notify" => {
                    if params.type_().as_str() != "(susssasa{sv}i)" {
                        invocation.return_dbus_error(
                            "org.freedesktop.DBus.Error.InvalidArgs",
                            "Notify called with unexpected argument types",
                        );
                        return;
                    }
                    let Some((app_name, replaces_id, app_icon, summary, body, action_list, hints, expire_timeout)) =
                        params.get::<(
                            String,
                            u32,
                            String,
                            String,
                            String,
                            Vec<String>,
                            std::collections::HashMap<String, glib::Variant>,
                            i32,
                        )>()
                    else {
                        invocation.return_dbus_error(
                            "org.freedesktop.DBus.Error.InvalidArgs",
                            "Notify arguments could not be read",
                        );
                        return;
                    };
                    let mut actions: Vec<(String, String)> = Vec::new();
                    let mut it = action_list.iter();
                    while let (Some(k), Some(v)) = (it.next(), it.next()) {
                        actions.push((k.clone(), v.clone()));
                    }
                    let reply_placeholder = hints
                        .get("x-kde-reply-placeholder-text")
                        .and_then(|v| v.get::<String>());
                    let app_name = if app_name.is_empty() {
                        hints
                            .get("desktop-entry")
                            .and_then(|v| v.get::<String>())
                            .unwrap_or_else(|| "Notification".to_string())
                    } else {
                        app_name
                    };
                    let id = {
                        let mut list = store.borrow_mut();
                        if replaces_id != 0 {
                            if let Some(existing) =
                                list.iter_mut().find(|n| n.id == replaces_id)
                            {
                                existing.app_name = app_name.clone();
                                existing.app_icon = app_icon.clone();
                                existing.summary = summary.clone();
                                existing.body = body.clone();
                                existing.actions = actions.clone();
                                existing.reply_placeholder = reply_placeholder.clone();
                                existing.received = std::time::SystemTime::now();
                                replaces_id
                            } else {
                                let id = replaces_id;
                                next_id.set(next_id.get().max(id + 1));
                                list.push(Notif {
                                    id,
                                    app_name: app_name.clone(),
                                    app_icon: app_icon.clone(),
                                    summary: summary.clone(),
                                    body: body.clone(),
                                    actions: actions.clone(),
                                    reply_placeholder: reply_placeholder.clone(),
                                    received: std::time::SystemTime::now(),
                                });
                                id
                            }
                        } else {
                            let id = next_id.get();
                            next_id.set(id + 1);
                            list.push(Notif {
                                id,
                                app_name: app_name.clone(),
                                app_icon: app_icon.clone(),
                                summary: summary.clone(),
                                body: body.clone(),
                                actions: actions.clone(),
                                reply_placeholder: reply_placeholder.clone(),
                                received: std::time::SystemTime::now(),
                            });
                            id
                        }
                    };
                    {
                        let mut list = store.borrow_mut();
                        while list.len() > MAX_NOTIFS {
                            list.remove(0);
                        }
                    }
                    changed();
                    play_notif_sound(&hints);
                    on_notify(
                        id,
                        if expire_timeout > 0 {
                            expire_timeout as u64
                        } else {
                            5000
                        },
                    );
                    if expire_timeout > 0 {
                        let store_t = store.clone();
                        let changed_t = changed.clone();
                        let conn_t = conn_slot.clone();
                        let on_closed_t = on_closed.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(expire_timeout as u64),
                            move || {
                                if notif_remove(&store_t, id) {
                                    emit_notif_closed(&conn_t, id, 1);
                                    on_closed_t(id);
                                    changed_t();
                                }
                            },
                        );
                    }
                    invocation.return_value(Some(&(id,).to_variant()));
                }
                "CloseNotification" => {
                    let Some((id,)) = params.get::<(u32,)>() else {
                        invocation.return_dbus_error(
                            "org.freedesktop.DBus.Error.InvalidArgs",
                            "CloseNotification needs a notification id",
                        );
                        return;
                    };
                    if notif_remove(&store, id) {
                        emit_notif_closed(&conn_slot, id, 3);
                        on_closed(id);
                        changed();
                        invocation.return_value(None);
                    } else {
                        invocation.return_dbus_error(
                            "org.freedesktop.Notifications.Error.InvalidId",
                            "Unknown notification id",
                        );
                    }
                }
                _ => {
                    invocation.return_dbus_error(
                        "org.freedesktop.DBus.Error.UnknownMethod",
                        "Unknown notification method",
                    );
                }
            }
            },
        )
        .build();
    if registered.is_err() {
        return;
    }
    let reply = connection.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        Some(&("org.freedesktop.Notifications".to_string(), 0u32).to_variant()),
        Some(glib::VariantTy::new("(u)").unwrap()),
        gio::DBusCallFlags::NONE,
        -1,
        Option::<&gio::Cancellable>::None,
    );
    match reply {
        Ok(v) => {
            if v.get::<(u32,)>() == Some((1,)) {
                *conn_out.borrow_mut() = Some(connection);
            }
        }
        Err(_) => {}
    }
}

/// Seat the panel against the bar's current edge:
/// the Control Center lives in the bar's end zone,
/// so its card hugs that corner on every edge and
/// the pop grows out of it.
fn place_cc(ui: &Rc<Ui>) {
    use crate::barcfg::BarPos as P;
    use gtk4_layer_shell::{Edge, LayerShell};
    let win = &ui.window;
    // Fullscreen backdrop: the transparent area around
    // the card catches outside presses itself, so no
    // focus-loss guessing is needed.
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        win.set_anchor(edge, true);
    }
    let pose = &ui.pose;
    match crate::barcfg::get().position {
        P::Top => ui.backdrop.reorder_child_after(&ui.backdrop_spacer, Some(pose)),
        _ => ui.backdrop.reorder_child_after(pose, Some(&ui.backdrop_spacer)),
    }
    let (halign, ms, me, mt, mb, ax, ay) = match crate::barcfg::get().position {
        P::Bottom => (gtk4::Align::End, 0, 12, 0, 10, 0.82, 1.0),
        P::Top => (gtk4::Align::End, 0, 12, 10, 0, 0.82, 0.0),
        P::Left => (gtk4::Align::Start, 12, 0, 0, 10, 0.0, 0.82),
        P::Right => (gtk4::Align::End, 0, 12, 0, 10, 1.0, 0.82),
    };
    pose.set_halign(halign);
    pose.set_margin_start(ms);
    pose.set_margin_end(me);
    pose.set_margin_top(mt);
    pose.set_margin_bottom(mb);
    pose.set_anchor(ax, ay);
}

/// Centre the panel on the bar pill that opens
/// it, on a seat frozen per bar layout like the
/// popovers': the pill's live spot wanders as
/// indicators come and go, so a seat recomputed
/// at every open would land in a different place
/// each time. The seat follows the pill's centre
/// but is clamped to the output's edges — the
/// wall: on a spanning bar the pill rests too
/// close to the corner for the panel to centre
/// on it, so there the panel hugs the wall
/// instead, as it always has. Openings that did
/// not come from the pill (the power page) reuse
/// the frozen seat when there is one.
fn seat_cc(ui: &Rc<Ui>, pill: Option<&Button>) {
    use crate::barcfg::BarPos as P;
    let pos = crate::barcfg::get().position;
    let Some(monitor) = ui.window.monitor() else {
        return;
    };
    let geo = monitor.geometry();
    let bar = pill
        .and_then(|b| b.root())
        .and_then(|r| r.downcast::<ApplicationWindow>().ok());
    let key = bar.as_ref().map(|bar| {
        let (off, dim) = match pos {
            P::Bottom | P::Top => {
                (crate::panels::bar_axis_offset(bar, &geo, true), bar.width())
            }
            P::Left | P::Right => {
                (crate::panels::bar_axis_offset(bar, &geo, false), bar.height())
            }
        };
        (
            match crate::barcfg::get().mode {
                crate::barcfg::BarMode::Attached => 0u8,
                crate::barcfg::BarMode::Float => 1,
                crate::barcfg::BarMode::Island => 2,
            },
            match pos {
                P::Bottom => 0u8,
                P::Top => 1,
                P::Left => 2,
                P::Right => 3,
            },
            (geo.x(), geo.y(), geo.width(), geo.height()),
            off,
            dim,
        )
    });
    if let (Some(key), Some((k, seat))) = (key, ui.seat.get()) {
        if k == key {
            apply_cc_seat(ui, pos, seat);
            return;
        }
    }
    let (Some(key), Some(pill), Some(bar)) = (key, pill, bar) else {
        return;
    };
    if bar.width() <= 0 || bar.height() <= 0 {
        return;
    }
    let Some(bounds) = pill.compute_bounds(&bar) else {
        return;
    };
    let seat = match pos {
        P::Bottom | P::Top => {
            let off = crate::panels::bar_axis_offset(&bar, &geo, true);
            let cx = off + (bounds.x() + bounds.width() / 2.0).round() as i32;
            let nat = ui.pose.measure(gtk4::Orientation::Horizontal, -1).1
                + ui.pose.margin_start()
                + ui.pose.margin_end();
            let content = nat - ui.pose.margin_end();
            let margin = ((geo.width() - cx) - content / 2)
                .clamp(8, (geo.width() - content - 8).max(8));
            let frac = ((cx - (geo.width() - margin - nat)) as f32
                / nat.max(1) as f32)
                .clamp(0.0, 1.0);
            (margin, frac)
        }
        P::Left | P::Right => {
            let off = crate::panels::bar_axis_offset(&bar, &geo, false);
            let cy = off + (bounds.y() + bounds.height() / 2.0).round() as i32;
            let nat = ui.pose.measure(gtk4::Orientation::Vertical, -1).1
                + ui.pose.margin_top()
                + ui.pose.margin_bottom();
            let content = nat - ui.pose.margin_bottom();
            let margin = ((geo.height() - cy) - content / 2)
                .clamp(8, (geo.height() - content - 8).max(8));
            let frac = ((cy - (geo.height() - margin - nat)) as f32
                / nat.max(1) as f32)
                .clamp(0.0, 1.0);
            (margin, frac)
        }
    };
    ui.seat.set(Some((key, seat)));
    apply_cc_seat(ui, pos, seat);
}

/// Put the Control Center's frozen seat in
/// place: the margin on the bar's axis, and the
/// pose growing from the pill's spot along that
/// axis instead of from the corner it used to
/// hug.
fn apply_cc_seat(ui: &Rc<Ui>, pos: crate::barcfg::BarPos, seat: (i32, f32)) {
    use crate::barcfg::BarPos as P;
    let (margin, frac) = seat;
    match pos {
        P::Bottom => {
            ui.pose.set_margin_end(margin);
            ui.pose.set_anchor(frac, 1.0);
        }
        P::Top => {
            ui.pose.set_margin_end(margin);
            ui.pose.set_anchor(frac, 0.0);
        }
        P::Left => {
            ui.pose.set_margin_bottom(margin);
            ui.pose.set_anchor(0.0, frac);
        }
        P::Right => {
            ui.pose.set_margin_bottom(margin);
            ui.pose.set_anchor(1.0, frac);
        }
    }
}

pub fn build_control_center(app: &Application) -> ControlCenter {
    // The Power page's hold-to-confirm uses the long-press gesture;
    // qs holds for 1000 ms.
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_property("gtk-long-press-time", 1000u32);
    }

    let theme0 = load_theme();

    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Control Center")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-control-center"));
    window.set_layer(Layer::Top);
    // The window hugs the card (place_cc seats it
    // against the bar's edge on every bar position):
    // a fullscreen surface costs a full-output frame
    // per animation tick, which pushed the big panels'
    // close past the vsync edge into half rate, while
    // a card-sized surface stays inside one interval
    // at any refresh rate. Outside presses close the
    // panel through key-focus loss (see the is-active
    // watcher below), and OnDemand keyboard access
    // lets Escape close it too.
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.set_anchor(Edge::Left, false);
    window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::OnDemand);

    let provider = gtk4::CssProvider::new();
    provider.load_from_data(&theme_css(&theme0));
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let stack = Stack::new();

    // ---------- main page ----------
    let main_page = GtkBox::new(Orientation::Vertical, 0);

    let header = GtkBox::new(Orientation::Horizontal, 0);
    header.set_margin_start(22);
    header.set_margin_end(22);
    header.set_margin_top(14);
    header.set_size_request(-1, 30);
    let cc_title = Label::new(Some("Control Center"));
    cc_title.add_css_class("qs-ptitle");
    cc_title.set_valign(gtk4::Align::Center);
    header.append(&cc_title);
    let header_spacer = GtkBox::new(Orientation::Horizontal, 0);
    header_spacer.set_hexpand(true);
    header.append(&header_spacer);

    let mut power_imgs: Vec<(Image, &'static str)> = Vec::new();
    let settings_btn = Button::new();
    settings_btn.add_css_class("qs-iconbtn");
    settings_btn.set_size_request(30, 30);
    settings_btn.set_focusable(false);
    let settings_img = glyph_image("settings", theme0.icon, 20);
    settings_btn.set_child(Some(&settings_img));
    settings_btn.connect_clicked(|_| crate::settings::open_settings());
    power_imgs.push((settings_img, "settings"));
    header.append(&settings_btn);
    let power_btn = Button::new();
    power_btn.add_css_class("qs-iconbtn");
    power_btn.set_size_request(30, 30);
    power_btn.set_margin_start(8);
    power_btn.set_focusable(false);
    let power_img = glyph_image("power", theme0.icon, 16);
    power_btn.set_child(Some(&power_img));
    power_imgs.push((power_img, "power"));
    header.append(&power_btn);
    main_page.append(&header);

    // Top block: network card | Dark Mode / Focus.
    let top = GtkBox::new(Orientation::Horizontal, 5);
    top.set_margin_start(14);
    top.set_margin_end(14);
    top.set_margin_top(12);
    top.set_size_request(-1, 141);

    let network_card = GtkBox::new(Orientation::Vertical, 0);
    network_card.add_css_class("qs-card");
    network_card.set_size_request(215, 141);
    let network_inner = GtkBox::new(Orientation::Vertical, 5);
    network_inner.set_margin_start(5);
    network_inner.set_margin_end(5);
    network_inner.set_margin_top(5);
    network_inner.set_margin_bottom(5);
    let wifi = hero(false, "Wi-Fi", "qs-htitle", "qs-hsub");
    let bt = hero(false, "Bluetooth", "qs-htitle", "qs-hsub");
    network_inner.append(&wifi.root);
    network_inner.append(&bt.root);
    network_card.append(&network_inner);
    top.append(&network_card);

    let right_col = GtkBox::new(Orientation::Vertical, 5);
    let dark = hero(true, "Dark Mode", "qs-ctitle", "qs-csub");
    let focus = hero(true, "Focus", "qs-ctitle", "qs-csub");
    right_col.append(&dark.root);
    right_col.append(&focus.root);
    top.append(&right_col);
    main_page.append(&top);

    let (bright_card, _bright_btn, bright_img, bright_val, bright_scale) =
        slider_card("Brightness");
    bright_card.set_margin_top(12);
    main_page.append(&bright_card);
    let (sound_card, sound_btn, sound_img, sound_val, sound_scale) = slider_card("Sound");
    sound_card.set_margin_top(12);
    main_page.append(&sound_card);

    let grid = Grid::new();
    grid.set_column_spacing(5);
    grid.set_row_spacing(5);
    grid.set_column_homogeneous(true);
    grid.set_margin_start(14);
    grid.set_margin_end(14);
    grid.set_margin_top(12);
    grid.set_margin_bottom(14);
    grid.set_halign(gtk4::Align::Center);
    let mut tiles: HashMap<&'static str, Tile> = HashMap::new();
    let tile_defs: [(&'static str, &str); 8] = [
        ("caffeine", "Caffeine"),
        ("mirror", "Mirror Screen"),
        ("record", "Screen Record"),
        ("night", "Night Light"),
        ("picker", "Color Picker"),
        ("output", "Output"),
        ("zoom", "Zoom"),
        ("profile", "Power Profile"),
    ];
    for (i, (key, label)) in tile_defs.iter().enumerate() {
        let tile = quick_tile(label);
        if *key == "caffeine" {
            // The mug is a wide mark on its square
            // canvas, so at the shared 30px its content
            // stood shorter than the other tiles' and
            // read as floating high. 36px brings the
            // content to their height; the margins give
            // the 6px back so the icon centre and the
            // label stay exactly where the other
            // tiles have them.
            tile.img.set_pixel_size(36);
            tile.img.set_margin_top(10);
            tile.label.set_margin_top(3);
        }
        grid.attach(&tile.btn, (i % 4) as i32, (i / 4) as i32, 1, 1);
        tiles.insert(key, tile);
    }
    main_page.append(&grid);

    stack.add_named(&main_page, Some("main"));

    // ---------- sub-pages ----------
    let (wifi_page, wifi_back, wifi_rescan, wifi_list) =
        sub_page("Wi-Fi", Some("view-refresh-symbolic"));
    stack.add_named(&wifi_page, Some("wifi"));
    let (bt_page, bt_back, bt_rescan, bt_list) =
        sub_page("Bluetooth", Some("view-refresh-symbolic"));
    stack.add_named(&bt_page, Some("bluetooth"));
    let (audio_page, audio_back, _audio_action, audio_list) = sub_page("Audio Output", None);
    stack.add_named(&audio_page, Some("audio"));
    let (profile_page, profile_back, _profile_action, profile_list) =
        sub_page("Power Profile", None);
    stack.add_named(&profile_page, Some("profiles"));

    let (power_page, power_back, _power_action, power_list) = sub_page("Power", None);
    let mut power_buttons: Vec<(Button, &[&str])> = Vec::new();
    for (label, glyph_name, cmd) in POWER_ACTIONS {
        let btn = Button::new();
        btn.add_css_class("qs-powerbtn");
        btn.set_size_request(-1, 52);
        btn.set_vexpand(true);
        btn.set_focusable(false);
        let content = GtkBox::new(Orientation::Horizontal, 0);
        let img = glyph_image(glyph_name, theme0.icon, 20);
        img.set_valign(gtk4::Align::Center);
        power_imgs.push((img.clone(), glyph_name));
        content.append(&img);
        let l = Label::new(Some(label));
        l.set_margin_start(12);
        l.set_valign(gtk4::Align::Center);
        content.append(&l);
        // The QS-style shortcut letter, right-aligned.
        let key = match label {
            "Lock" => "L",
            "Hibernate" => "H",
            "Logout" => "E",
            "Shutdown" => "S",
            "Suspend" => "U",
            "Restart" => "R",
            _ => "",
        };
        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        content.append(&spacer);
        let k = Label::new(Some(key));
        k.add_css_class("qs-powerkey");
        k.set_valign(gtk4::Align::Center);
        content.append(&k);
        btn.set_child(Some(&content));
        power_list.append(&btn);
        power_buttons.push((btn, cmd));
    }
    stack.add_named(&power_page, Some("power"));

    // ---------- notifications page: the server's store, rendered ----
    // The panel's second top-level page, sitting to the LEFT of the
    // Control Center page: a rightward swipe (or the left dot)
    // brings it in. Cards render the notification server's store,
    // newest first; closing a card dismisses (reason 2), Clear all
    // dismisses everything, and action buttons invoke for real.
    let notif_page = GtkBox::new(Orientation::Vertical, 0);
    let notif_header = GtkBox::new(Orientation::Horizontal, 0);
    notif_header.set_margin_start(22);
    notif_header.set_margin_end(22);
    notif_header.set_margin_top(14);
    notif_header.set_size_request(-1, 30);
    let notif_title = Label::new(Some("Notifications"));
    notif_title.add_css_class("qs-ptitle");
    notif_title.set_valign(gtk4::Align::Center);
    notif_header.append(&notif_title);
    let notif_count = Label::new(Some("0"));
    notif_count.add_css_class("qs-hint");
    notif_count.set_margin_start(8);
    notif_count.set_valign(gtk4::Align::Center);
    notif_header.append(&notif_count);
    let notif_spacer = GtkBox::new(Orientation::Horizontal, 0);
    notif_spacer.set_hexpand(true);
    notif_header.append(&notif_spacer);
    let clear_btn = Button::new();
    clear_btn.add_css_class("qs-ghost");
    let clear_content = GtkBox::new(Orientation::Horizontal, 6);
    let clear_img = Image::new();
    clear_img.set_pixel_size(15);
    clear_img.set_valign(gtk4::Align::Center);
    if let Some(tex) = glyph("trash", theme0.icon) {
        clear_img.set_paintable(Some(&tex));
    }
    clear_content.append(&clear_img);
    let clear_label = Label::new(Some("Clear all"));
    clear_label.add_css_class("qs-hint");
    clear_label.set_valign(gtk4::Align::Center);
    clear_content.append(&clear_label);
    clear_btn.set_child(Some(&clear_content));
    clear_btn.set_focusable(false);
    // Pin the height: the button's natural height is
    // taller than the 30px header the other pages use,
    // which centred this page's title a few pixels lower.
    clear_btn.set_size_request(-1, 30);
    clear_btn.set_valign(gtk4::Align::Center);
    notif_header.append(&clear_btn);
    notif_page.append(&notif_header);

    let notif_list = GtkBox::new(Orientation::Vertical, 8);
    let notif_scroll = ScrolledWindow::new();
    notif_scroll.add_css_class("qs-scroll");
    notif_scroll.set_margin_start(14);
    notif_scroll.set_margin_end(14);
    notif_scroll.set_margin_top(12);
    notif_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    notif_scroll.set_max_content_height(478);
    notif_scroll.set_propagate_natural_height(true);
    notif_scroll.set_propagate_natural_width(false);
    notif_scroll.set_child(Some(&notif_list));
    notif_scroll.set_visible(false);
    notif_page.append(&notif_scroll);
    let notif_empty = Label::new(Some("No notifications"));
    notif_empty.add_css_class("qs-hint");
    notif_empty.set_margin_top(80);
    notif_page.append(&notif_empty);

    let notif_store: NotifStore = Rc::new(RefCell::new(Vec::new()));
    let notif_conn: NotifConn = Rc::new(RefCell::new(None));
    // The renderer is created after the card handlers that call
    // it, so they reach it through this slot.
    let render_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    // The rail's notification badge is built with the panel,
    // after this renderer exists, so the renderer reaches it
    // through a slot the same way.
    let badge_slot: Rc<RefCell<Option<GtkBox>>> = Rc::new(RefCell::new(None));
    // The bar pill's notification dot: built here so the
    // renderer below drives it from the same list state
    // as the rail badge, then handed to the bar, which
    // overlays it on the pill's corner.
    let notif_dot = GtkBox::new(Orientation::Horizontal, 0);
    notif_dot.add_css_class("cc-badge");
    notif_dot.set_size_request(8, 8);
    notif_dot.set_halign(gtk4::Align::End);
    notif_dot.set_valign(gtk4::Align::Start);
    notif_dot.set_margin_top(3);
    notif_dot.set_margin_end(3);
    notif_dot.set_can_target(false);
    notif_dot.set_visible(false);
    let notif_changed: Rc<dyn Fn()> = {
        let slot = render_slot.clone();
        Rc::new(move || {
            if let Some(render) = slot.borrow().as_ref() {
                render();
            }
        })
    };
    let banners = build_banners(app, &notif_store, &notif_conn, &notif_changed);
    let render_notifs: Rc<dyn Fn()> = {
        let list = notif_list.clone();
        let count = notif_count.clone();
        let badge = badge_slot.clone();
        let dot = notif_dot.clone();
        let scroll = notif_scroll.clone();
        let empty = notif_empty.clone();
        let store = notif_store.clone();
        let conn = notif_conn.clone();
        let changed = notif_changed.clone();
        let banners = banners.clone();
        Rc::new(move || {
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let items = store.borrow().clone();
            prune_expanded_notifs(&items);
            count.set_text(&items.len().to_string());
            if let Some(badge) = badge.borrow().as_ref() {
                badge.set_visible(!items.is_empty());
            }
            dot.set_visible(!items.is_empty());
            scroll.set_visible(!items.is_empty());
            empty.set_visible(items.is_empty());
            let theme = gdk::Display::default()
                .map(|d| gtk4::IconTheme::for_display(&d));
            for n in items.iter().rev() {
                let card = GtkBox::new(Orientation::Horizontal, 0);
                card.add_css_class("qs-notif");
                // A CenterBox, not a plain box: a box packs its
                // child at the start edge, so the sender's icon
                // sat left of centre in the circle.
                let disc = gtk4::CenterBox::new();
                disc.add_css_class("qs-circle");
                disc.set_size_request(40, 40);
                disc.set_margin_start(12);
                disc.set_margin_top(16);
                disc.set_margin_bottom(12);
                disc.set_valign(gtk4::Align::Start);
                let icon_widget: gtk4::Widget = if n.app_icon.starts_with('/')
                    || n.app_icon.starts_with("file://")
                {
                    let path = n.app_icon.strip_prefix("file://").unwrap_or(&n.app_icon);
                    let img = Image::from_file(path);
                    img.set_pixel_size(20);
                    img.upcast()
                } else if !n.app_icon.is_empty()
                    && theme
                        .as_ref()
                        .map(|t| t.has_icon(&n.app_icon))
                        .unwrap_or(false)
                {
                    let img = Image::from_icon_name(&n.app_icon);
                    img.set_pixel_size(20);
                    img.upcast()
                } else {
                    let letter = n
                        .app_name
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_uppercase()
                        .to_string();
                    let label = Label::new(Some(&letter));
                    label.add_css_class("qs-ctitle");
                    label.upcast()
                };
                disc.set_center_widget(Some(&icon_widget));
                card.append(&disc);
                // The middle column holds the texts and, BELOW them,
                // the action row: the buttons must not sit inside the
                // texts box, whose click gesture (the default action)
                // would compete with theirs for the same presses.
                let middle = GtkBox::new(Orientation::Vertical, 0);
                middle.set_margin_start(10);
                middle.set_margin_top(16);
                middle.set_margin_bottom(12);
                middle.set_hexpand(true);
                let texts = GtkBox::new(Orientation::Vertical, 2);
                texts.set_hexpand(true);
                let meta = GtkBox::new(Orientation::Horizontal, 0);
                let app_label = Label::new(Some(&n.app_name));
                app_label.add_css_class("qs-hsub");
                app_label.set_halign(gtk4::Align::Start);
                app_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                app_label.set_max_width_chars(32);
                meta.append(&app_label);
                let time_label = Label::new(Some(&rel_time(n.received)));
                time_label.add_css_class("qs-hsub");
                time_label.set_halign(gtk4::Align::End);
                time_label.set_hexpand(true);
                meta.append(&time_label);
                texts.append(&meta);
                let title_label = Label::new(Some(&n.summary));
                title_label.add_css_class("qs-ctitle");
                title_label.set_halign(gtk4::Align::Start);
                title_label.set_xalign(0.0);
                title_label.set_wrap(true);
                title_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                title_label.set_lines(2);
                title_label.set_max_width_chars(34);
                title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                texts.append(&title_label);
                if !n.body.is_empty() {
                    let body_label = Label::new(Some(&n.body));
                    body_label.add_css_class("qs-csub");
                    body_label.set_halign(gtk4::Align::Start);
                    body_label.set_xalign(0.0);
                    body_label.set_wrap(true);
                    body_label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                    body_label.set_lines(2);
                    body_label.set_max_width_chars(38);
                    body_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    texts.append(&body_label);
                }
                let named: Vec<&(String, String)> = n
                    .actions
                    .iter()
                    .filter(|(key, label)| {
                        key != "default"
                            && key != "inline-reply"
                            && !(n.actions.iter().any(|(k, _)| k == "inline-reply")
                                && is_reply_label(label))
                    })
                    .collect();
                let reply_label = n
                    .actions
                    .iter()
                    .find(|(key, _)| key == "inline-reply")
                    .map(|(_, label)| label.clone());
                // Same chevron as the toast: closed cards
                // stay one compact height, expanding shows
                // every action two to a row.
                let actions_box = GtkBox::new(Orientation::Vertical, 0);
                let mut action_btns: Vec<Button> = Vec::new();
                {
                    for (key, label) in named {
                        let btn = action_button(label);
                        let store_c = store.clone();
                        let conn_c = conn.clone();
                        let changed_c = changed.clone();
                        let banners_c = banners.clone();
                        let id = n.id;
                        let key_c = key.clone();
                        btn.connect_clicked(move |_| {
                            emit_action_invoked(&conn_c, id, &key_c);
                            if notif_remove(&store_c, id) {
                                emit_notif_closed(&conn_c, id, 2);
                            }
                            banners_c.hide(id);
                            changed_c();
                        });
                        action_btns.push(btn);
                    }
                }
                if n.actions.iter().any(|(key, _)| key == "default") {
                    let store_c = store.clone();
                    let conn_c = conn.clone();
                    let changed_c = changed.clone();
                    let banners_c = banners.clone();
                    let id = n.id;
                    clickable(&texts, move || {
                        emit_action_invoked(&conn_c, id, "default");
                        if notif_remove(&store_c, id) {
                            emit_notif_closed(&conn_c, id, 2);
                        }
                        banners_c.hide(id);
                        changed_c();
                    });
                }
                middle.append(&texts);
                if reply_label.is_none() && !action_btns.is_empty() {
                    actions_box
                        .append(&action_rows(std::mem::take(&mut action_btns)));
                }
                if reply_label.is_some() {
                    let btn_label = n
                        .actions
                        .iter()
                        .find(|(key, label)| key != "inline-reply" && is_reply_label(label))
                        .map(|(_, label)| label.clone())
                        .unwrap_or_else(|| "Reply".to_string());
                    let reply_btn = action_button(&btn_label);
                    action_btns.push(reply_btn.clone());
                    actions_box
                        .append(&action_rows(std::mem::take(&mut action_btns)));
                    let row = GtkBox::new(Orientation::Horizontal, 6);
                    row.set_margin_top(6);
                    row.set_visible(false);
                    let entry = gtk4::Entry::new();
                    entry.add_css_class("qs-reply-entry");
                    entry.set_hexpand(true);
                    let placeholder = n
                        .reply_placeholder
                        .clone()
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| "Write a reply...".to_string());
                    entry.set_placeholder_text(Some(&placeholder));
                    let send = Button::with_label("Send");
                    send.add_css_class("qs-smallbtn");
                    send.set_focusable(false);
                    let store_c = store.clone();
                    let conn_c = conn.clone();
                    let changed_c = changed.clone();
                    let banners_c = banners.clone();
                    let id = n.id;
                    let entry_c = entry.clone();
                    let submit = move || {
                        let text = entry_c.text().to_string();
                        if !text.trim().is_empty() {
                            emit_notification_replied(&conn_c, id, &text);
                            if notif_remove(&store_c, id) {
                                emit_notif_closed(&conn_c, id, 2);
                            }
                            banners_c.hide(id);
                            changed_c();
                        }
                    };
                    let submit_c = submit.clone();
                    entry.connect_activate(move |_| submit_c());
                    send.connect_clicked(move |_| submit());
                    row.append(&entry);
                    row.append(&send);
                    actions_box.append(&row);
                    let row_c = row.clone();
                    let entry_c = entry.clone();
                    reply_btn.connect_clicked(move |btn| {
                        btn.set_visible(false);
                        row_c.set_visible(true);
                        entry_c.grab_focus();
                    });
                }
                let mut chevron = None;
                if actions_box.first_child().is_some() {
                    let (revealer, btn) =
                        expandable_actions(n.id, actions_box);
                    middle.append(&revealer);
                    chevron = Some(btn);
                }
                card.append(&middle);
                let close_btn = Button::new();
                close_btn.add_css_class("qs-menubtn");
                close_btn.set_size_request(28, 28);
                close_btn.set_margin_top(8);
                close_btn.set_margin_end(8);
                close_btn.set_valign(gtk4::Align::Start);
                close_btn.set_focusable(false);
                let x_label = Label::new(Some("\u{00d7}"));
                x_label.add_css_class("qs-x");
                close_btn.set_child(Some(&x_label));
                let side = GtkBox::new(Orientation::Vertical, 0);
                side.set_valign(gtk4::Align::Start);
                side.append(&close_btn);
                if let Some(btn) = chevron {
                    side.append(&btn);
                }
                card.append(&side);
                {
                    let store_c = store.clone();
                    let conn_c = conn.clone();
                    let changed_c = changed.clone();
                    let banners_c = banners.clone();
                    let id = n.id;
                    close_btn.connect_clicked(move |_| {
                        if notif_remove(&store_c, id) {
                            emit_notif_closed(&conn_c, id, 2);
                        }
                        banners_c.hide(id);
                        changed_c();
                    });
                }
                list.append(&card);
            }
        })
    };
    *render_slot.borrow_mut() = Some(render_notifs.clone());
    {
        let store_c = notif_store.clone();
        let conn_c = notif_conn.clone();
        let changed_c = notif_changed.clone();
        let banners_c = banners.clone();
        clear_btn.connect_clicked(move |_| {
            let ids: Vec<u32> = store_c.borrow().iter().map(|n| n.id).collect();
            store_c.borrow_mut().clear();
            for id in ids {
                emit_notif_closed(&conn_c, id, 2);
            }
            banners_c.hide_all();
            changed_c();
        });
    }
    start_notification_server(
        notif_store.clone(),
        notif_changed.clone(),
        notif_conn.clone(),
        {
            let banners = banners.clone();
            let store = notif_store.clone();
            Rc::new(move |id: u32, timeout_ms: u64| {
                let found = store.borrow().iter().find(|n| n.id == id).cloned();
                if let Some(n) = found {
                    banners.announce(&n, timeout_ms);
                }
            })
        },
        {
            let banners = banners.clone();
            Rc::new(move |id: u32| banners.hide(id))
        },
    );
    notif_changed();

    // ---------- pager: Control Center page + notifications page -----
    let pager = Stack::new();
    pager.set_transition_duration(200);
    // Device page: the phone at a glance with its quick
    // actions, inside the panel like Wi-Fi and Bluetooth.
    let device_page = GtkBox::new(Orientation::Vertical, 0);
    let device_header = GtkBox::new(Orientation::Horizontal, 0);
    device_header.set_margin_start(22);
    device_header.set_margin_end(22);
    device_header.set_margin_top(14);
    device_header.set_size_request(-1, 30);
    let device_title = Label::new(Some("Connected device"));
    device_title.add_css_class("qs-ptitle");
    device_title.set_valign(gtk4::Align::Center);
    device_header.append(&device_title);
    device_page.append(&device_header);
    let device_card = GtkBox::new(Orientation::Vertical, 4);
    device_card.add_css_class("qs-card");
    device_card.set_margin_start(14);
    device_card.set_margin_end(14);
    device_card.set_margin_top(14);
    let device_card_in = GtkBox::new(Orientation::Vertical, 2);
    device_card_in.set_margin_start(18);
    device_card_in.set_margin_end(18);
    device_card_in.set_margin_top(16);
    device_card_in.set_margin_bottom(16);
    let device_top = GtkBox::new(Orientation::Horizontal, 8);
    let device_name = Label::new(Some("Connected device"));
    device_name.add_css_class("qs-htitle");
    device_name.set_halign(gtk4::Align::Start);
    device_name.set_hexpand(true);
    device_top.append(&device_name);
    let device_batt_box = GtkBox::new(Orientation::Horizontal, 4);
    device_batt_box.set_valign(gtk4::Align::Center);
    let device_batt_img = Image::new();
    device_batt_img.set_pixel_size(22);
    device_batt_box.append(&device_batt_img);
    let device_batt_label = Label::new(None);
    device_batt_label.add_css_class("qs-hsub");
    device_batt_box.append(&device_batt_label);
    device_batt_box.set_visible(false);
    device_top.append(&device_batt_box);
    device_card_in.append(&device_top);
    let device_sub = Label::new(None);
    device_sub.add_css_class("qs-hsub");
    device_sub.set_halign(gtk4::Align::Start);
    device_card_in.append(&device_sub);
    device_card.append(&device_card_in);
    device_page.append(&device_card);
    let device_actions = Grid::new();
    device_actions.set_column_spacing(5);
    device_actions.set_row_spacing(5);
    device_actions.set_column_homogeneous(true);
    device_actions.set_margin_start(14);
    device_actions.set_margin_end(14);
    device_actions.set_margin_top(12);
    let device_action = |label: &str, glyph_name: &'static str| {
        let btn = Button::new();
        btn.add_css_class("qs-tile");
        // Near-square: the page is 464 wide inside its
        // margins, so each column lands around 229.
        btn.set_size_request(-1, 168);
        btn.set_focusable(false);
        let content = GtkBox::new(Orientation::Vertical, 0);
        content.set_valign(gtk4::Align::Center);
        let img = Image::new();
        img.set_pixel_size(44);
        img.set_halign(gtk4::Align::Center);
        if let Some(tex) = glyph(glyph_name, theme0.icon) {
            img.set_paintable(Some(&tex));
        }
        content.append(&img);
        let l = Label::new(Some(label));
        l.add_css_class("qs-tile-label");
        l.set_halign(gtk4::Align::Center);
        l.set_justify(gtk4::Justification::Center);
        l.set_wrap(true);
        l.set_margin_top(12);
        l.set_margin_start(14);
        l.set_margin_end(14);
        content.append(&l);
        btn.set_child(Some(&content));
        (btn, l, img)
    };
    let (device_ring, _, device_ring_img) = device_action("Ring phone", "device-ring");
    device_actions.attach(&device_ring, 0, 0, 1, 1);
    let (device_send, _, device_send_img) = device_action("Send clipboard", "device-clipboard");
    device_actions.attach(&device_send, 1, 0, 1, 1);
    let (device_pause, device_pause_label, device_pause_img) =
        device_action("Pause clipboard sync", "device-pause");
    device_actions.attach(&device_pause, 0, 1, 1, 1);
    let (device_shot, _, device_shot_img) = device_action("Send screenshot", "device-camera");
    device_actions.attach(&device_shot, 1, 1, 1, 1);
    device_page.append(&device_actions);

    pager.add_named(&stack, Some("cc"));
    pager.add_named(&notif_page, Some("notifs"));
    pager.add_named(&device_page, Some("device"));
    pager.set_visible_child_name("cc");

    // ---------- rail: the panel's page navigation ----------
    // Two icon buttons down a surface-coloured strip on the
    // card's left edge (the strip itself is painted by the
    // card, see SquircleCard::set_rail): the sliders open the
    // Control Center page, the bell the notifications page.
    // The bell carries a small badge while notifications are
    // waiting in the list.
    let nav_cc_img = glyph_image("sliders", theme0.icon, 23);
    let nav_cc = Button::new();
    nav_cc.add_css_class("cc-nav");
    nav_cc.add_css_class("on");
    nav_cc.set_focusable(false);
    nav_cc.set_halign(gtk4::Align::Center);
    nav_cc.set_child(Some(&nav_cc_img));
    nav_cc.set_tooltip_text(Some("Control Center"));
    let nav_notif_img = glyph_image("bell", theme0.icon, 23);
    let nav_notif = Button::new();
    nav_notif.add_css_class("cc-nav");
    nav_notif.set_focusable(false);
    nav_notif.set_halign(gtk4::Align::Center);
    nav_notif.set_child(Some(&nav_notif_img));
    nav_notif.set_tooltip_text(Some("Notifications"));
    let nav_badge = GtkBox::new(Orientation::Horizontal, 0);
    nav_badge.add_css_class("cc-badge");
    nav_badge.set_size_request(10, 10);
    nav_badge.set_halign(gtk4::Align::End);
    nav_badge.set_valign(gtk4::Align::Start);
    nav_badge.set_margin_top(6);
    nav_badge.set_margin_end(6);
    nav_badge.set_can_target(false);
    nav_badge.set_visible(false);
    let nav_notif_wrap = gtk4::Overlay::new();
    nav_notif_wrap.set_halign(gtk4::Align::Center);
    nav_notif_wrap.set_child(Some(&nav_notif));
    nav_notif_wrap.add_overlay(&nav_badge);
    *badge_slot.borrow_mut() = Some(nav_badge);
    // Connected device rides the rail too: no panel
    // dimension changes, the tooltip carries the phone
    // name and battery, and a tap lands on Settings >
    // Connected device. Hidden when HyprConnect is not
    // installed.
    // 19, not 23: the connect glyph fills its whole
    // canvas while the slider and bell glyphs carry
    // padding, so at equal pixel size it reads bigger.
    let nav_device_img = glyph_image("set-connected", theme0.icon, 19);
    let nav_device = Button::new();
    nav_device.add_css_class("cc-nav");
    nav_device.set_focusable(false);
    nav_device.set_halign(gtk4::Align::Center);
    nav_device.set_child(Some(&nav_device_img));
    nav_device.set_tooltip_text(Some("Connected device"));
    nav_device.set_visible(false);
    let rail = GtkBox::new(Orientation::Vertical, 10);
    rail.add_css_class("cc-rail");
    rail.set_size_request(68, -1);
    rail.set_margin_top(16);
    rail.append(&nav_cc);
    rail.append(&nav_notif_wrap);
    rail.append(&nav_device);
    let rail_spacer = GtkBox::new(Orientation::Vertical, 0);
    rail_spacer.set_vexpand(true);
    rail.append(&rail_spacer);
    let uptime_img = Image::new();
    uptime_img.set_pixel_size(23);
    uptime_img.set_halign(gtk4::Align::Center);
    if let Some(tex) = glyph("hourglass", theme0.icon) {
        uptime_img.set_paintable(Some(&tex));
    }
    rail.append(&uptime_img);
    let uptime = Label::new(None);
    uptime.add_css_class("qs-uptime");
    uptime.set_halign(gtk4::Align::Center);
    uptime.set_justify(gtk4::Justification::Center);
    uptime.set_margin_bottom(18);
    rail.append(&uptime);

    let panel = GtkBox::new(Orientation::Horizontal, 0);
    panel.add_css_class("qs-panel");
    panel.set_size_request(532, 547);
    panel.append(&rail);
    panel.append(&pager);
    // The card's corners are the superellipse (G2)
    // shape, painted by SquircleCard; the qs-panel
    // box itself is transparent now.
    let panel = crate::squircle::SquircleCard::new(&panel, 36.0);
    panel.set_color(load_theme().panel_bg);
    panel.set_rail(68.0, load_theme().panel_surface);
    // The open/close pose wraps the card (see
    // crate::anim); the margins and alignment live on
    // the wrapper, the card fills it.
    let pose = crate::anim::PoseWidget::new(&panel);
    pose.set_anchor(0.82, 1.0);
    pose.set_margin_end(12);
    pose.set_margin_bottom(10);
    pose.set_halign(gtk4::Align::End);
    let backdrop = GtkBox::new(Orientation::Vertical, 0);
    let backdrop_spacer = GtkBox::new(Orientation::Vertical, 0);
    backdrop_spacer.set_vexpand(true);
    backdrop.append(&backdrop_spacer);
    backdrop.append(&pose);
    window.set_child(Some(&backdrop));
    let cc_anim = crate::anim::PanelAnim::new(window.clone(), {
        let pose = pose.clone();
        move |e| pose.set_anim(e)
    });
    {
        let anim = cc_anim.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                anim.hide();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
    {
        // Outside press: the fullscreen backdrop catches
        // it directly. A press inside the card's pose
        // bounds is the panel's own business.
        let anim = cc_anim.clone();
        let pose2 = pose.clone();
        let backdrop2 = backdrop.clone();
        let press = gtk4::GestureClick::new();
        press.set_button(gdk::BUTTON_PRIMARY);
        press.connect_pressed(move |_, _, x, y| {
            let inside = pose2.compute_bounds(&backdrop2).is_some_and(|b| {
                x >= b.x() as f64
                    && x <= (b.x() + b.width()) as f64
                    && y >= b.y() as f64
                    && y <= (b.y() + b.height()) as f64
            });
            if !inside {
                anim.hide();
            }
        });
        backdrop.add_controller(press);
    }
    window.set_visible(false);

    let mut sys = Sys {
        dnd: load_dnd(),
        caffeine: load_caffeine(),
        ..Default::default()
    };
    refresh_basics(&mut sys);

    let (basics_tx, basics_rx) = async_channel::unbounded::<Basics>();
    let ui = Rc::new(Ui {
        window: window.clone(),
        anim: cc_anim.clone(),
        stack,
        pager,
        card_bg: panel.clone(),
        pose: pose.clone(),
        backdrop: backdrop.clone(),
        backdrop_spacer: backdrop_spacer.clone(),
        nav_cc,
        nav_notif,
        nav_cc_img,
        nav_notif_img,
        seat: Cell::new(None),
        provider,
        theme: RefCell::new(theme0),
        sys: RefCell::new(sys),
        guard: Cell::new(false),
        poll_in_flight: Cell::new(false),
        pending_after: RefCell::new(Vec::new()),
        pending_basics: RefCell::new(None),
        landing_armed: Cell::new(false),
        basics_tx,
        uptime,
        uptime_img,
        clear_img,
        wifi,
        bt,
        dark,
        focus,
        bright_scale,
        bright_val,
        bright_img,
        sound_scale,
        sound_val,
        sound_img,
        tiles,
        nav_device,
        nav_device_img,
        device_name,
        device_sub,
        device_batt_img,
        device_batt_label,
        device_batt_box,
        device_pause_label,
        device_pause_img: device_pause_img.clone(),
        device_imgs: vec![
            (device_ring_img, "device-ring"),
            (device_send_img, "device-clipboard"),
            (device_pause_img, "device-pause"),
            (device_shot_img, "device-camera"),
        ],
        wifi_list,
        bt_list,
        audio_list,
        profile_list,
        power_imgs,
        prompt_ssid: RefCell::new(None),
        hidden_form: Cell::new(false),
        wifi_sig: RefCell::new(String::new()),
        bt_sig: RefCell::new(String::new()),
        audio_sig: RefCell::new(String::new()),
        pp_sig: RefCell::new(String::new()),
        notif_conn,
        render_notifs: notif_changed.clone(),
    });
    refresh_widgets(&ui);

    // ---------- wiring ----------
    {
        let ui2 = ui.clone();
        settings_btn.connect_clicked(move |_| {
            spawn_detached("gnome-control-center", &[]);
            let _ = &ui2;
        });
    }
    {
        let ui2 = ui.clone();
        power_btn.connect_clicked(move |_| {
            ui2.stack.set_visible_child_name("power");
            // The clicked button held focus and just got
            // hidden with its page; without this the
            // window reads inactive and the panel closes
            // itself a moment later.
            ui2.window.grab_focus();
        });
    }
    {
        let ui2 = ui.clone();
        ui.nav_cc.connect_clicked(move |_| show_pager_page(&ui2, "cc"));
    }
    {
        let ui2 = ui.clone();
        ui.nav_notif.connect_clicked(move |_| show_pager_page(&ui2, "notifs"));
    }
    {
        let ui2 = ui.clone();
        ui.nav_device.connect_clicked(move |_| {
            show_pager_page(&ui2, "device");
            refresh_widgets(&ui2);
        });
    }
    device_ring.connect_clicked(|_| {
        if let Some(device) = crate::hyprconnect::connected_device() {
            crate::hyprconnect::command(
                serde_json::json!({"cmd": "ring", "deviceId": device.id}),
            );
        }
    });
    device_send.connect_clicked(|_| {
        if let Some(device) = crate::hyprconnect::connected_device() {
            crate::hyprconnect::command(
                serde_json::json!({"cmd": "send_clipboard", "deviceId": device.id}),
            );
            crate::hyprconnect::notify(
                &format!("Clipboard sent to {}", device.name),
                "",
            );
        }
    });
    let shot_ui = ui.clone();
    device_shot.connect_clicked(move |_| {
        let Some(device) = crate::hyprconnect::connected_device() else {
            return;
        };
        // Close the panel first so it does not cover
        // part of the screenshot, then wait for the
        // close animation before capturing.
        shot_ui.anim.hide();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(450));
            let path = std::env::temp_dir().join("jml-screenshot.png");
            // Active monitor only, not the whole desktop.
            let active = std::process::Command::new("hyprctl")
                .args(["monitors", "-j"])
                .output()
                .ok()
                .and_then(|o| {
                    let v: serde_json::Value =
                        serde_json::from_slice(&o.stdout).ok()?;
                    v.as_array()?.iter().find_map(|m| {
                        if m.get("focused").and_then(|f| f.as_bool()) == Some(true) {
                            m.get("name")?.as_str().map(str::to_string)
                        } else {
                            None
                        }
                    })
                });
            let mut cmd = std::process::Command::new("grim");
            if let Some(name) = active {
                cmd.args(["-o", &name]);
            }
            let shot = cmd
                .arg(&path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if shot {
                crate::hyprconnect::send_file_with_feedback(device, path);
            } else {
                crate::hyprconnect::notify("Screenshot failed", "");
            }
        });
    });
    {
        let ui2 = ui.clone();
        device_pause.connect_clicked(move |_| {
            let paused = crate::hyprconnect::clipboard_paused();
            crate::hyprconnect::set_clipboard_paused(!paused);
            refresh_widgets(&ui2);
        });
    }
    paint_nav(&ui);
    {
        // Swipe between the two panel pages. Drags that start on a
        // control are claimed by that control's own gesture first,
        // so in practice a page swipe starts from a card background,
        // a label, or an empty stretch of the panel.
        let drag = gtk4::GestureDrag::new();
        let ui2 = ui.clone();
        drag.connect_drag_end(move |_, offset_x, _| {
            if offset_x > 60.0 {
                show_pager_page(&ui2, "notifs");
            } else if offset_x < -60.0 {
                show_pager_page(&ui2, "cc");
            }
        });
        panel.add_controller(drag);
    }
    for back in [&wifi_back, &bt_back, &audio_back, &profile_back, &power_back] {
        let ui2 = ui.clone();
        back.connect_clicked(move |_| {
            stop_bt_scan(&ui2);
            ui2.stack.set_visible_child_name("main");
            ui2.window.grab_focus();
        });
    }
    if let Some(rescan) = &wifi_rescan {
        let ui2 = ui.clone();
        rescan.connect_clicked(move |_| {
            cmd_run("nmcli", &["device", "wifi", "rescan"]);
            later(ui2.clone(), 1600, true);
        });
    }
    if let Some(rescan) = &bt_rescan {
        let ui2 = ui.clone();
        let btn = rescan.clone();
        rescan.connect_clicked(move |_| {
            stop_bt_scan(&ui2);
            start_bt_scan(&ui2);
            btn.add_css_class("spinning");
            let btn2 = btn.clone();
            glib::timeout_add_local_once(Duration::from_millis(4000), move || {
                btn2.remove_css_class("spinning");
            });
            // Discovery takes a few seconds to surface a
            // device, so rebuild the list repeatedly while
            // the scan runs instead of once too early.
            for ms in [800, 1600, 2400, 3200, 4800, 6400, 8000] {
                later(ui2.clone(), ms, true);
            }
        });
    }

    // Heroes.
    {
        let ui2 = ui.clone();
        ui.wifi.circle.connect_clicked(move |_| {
            let on = ui2.sys.borrow().wifi_on;
            cmd_run("nmcli", &["radio", "wifi", if on { "off" } else { "on" }]);
            later(ui2.clone(), 800, false);
        });
    }
    {
        let ui2 = ui.clone();
        ui.wifi.text_btn.connect_clicked(move |_| {
            ui2.stack.set_visible_child_name("wifi");
            load_nets(&mut ui2.sys.borrow_mut());
            rebuild_wifi_list(&ui2);
        });
    }
    {
        let ui2 = ui.clone();
        ui.bt.circle.connect_clicked(move |_| {
            let on = ui2.sys.borrow().bt_on;
            cmd_run(
                "bluetoothctl",
                &["power", if on { "off" } else { "on" }],
            );
            if on {
                stop_bt_scan(&ui2);
            }
            later(ui2.clone(), 800, false);
        });
    }
    {
        let ui2 = ui.clone();
        ui.bt.text_btn.connect_clicked(move |_| {
            ui2.stack.set_visible_child_name("bluetooth");
            load_devs(&mut ui2.sys.borrow_mut());
            rebuild_bt_list(&ui2);
            start_bt_scan(&ui2);
            for ms in [1000, 2000, 3000, 4500, 6000, 8000] {
                later(ui2.clone(), ms, true);
            }
        });
    }
    {
        let ui2 = ui.clone();
        ui.dark.circle.connect_clicked(move |_| toggle_dark(&ui2));
        let ui2 = ui.clone();
        ui.dark.text_btn.connect_clicked(move |_| toggle_dark(&ui2));
    }
    {
        let ui2 = ui.clone();
        let toggle_dnd = move |ui2: &Rc<Ui>| {
            let on = !ui2.sys.borrow().dnd;
            ui2.sys.borrow_mut().dnd = on;
            save_dnd(on);
            refresh_widgets(ui2);
        };
        let t1 = toggle_dnd.clone();
        ui.focus.circle.connect_clicked(move |_| t1(&ui2));
        let ui3 = ui.clone();
        ui.focus.text_btn.connect_clicked(move |_| toggle_dnd(&ui3));
    }

    // Sliders (debounced like the QML services' 45 ms apply timer).
    {
        let ui2 = ui.clone();
        let genctr = Rc::new(Cell::new(0u32));
        ui.bright_scale.connect_value_changed(move |scale| {
            if ui2.guard.get() {
                return;
            }
            let v = scale.value();
            let g = genctr.get().wrapping_add(1);
            genctr.set(g);
            let genctr2 = genctr.clone();
            glib::timeout_add_local_once(Duration::from_millis(70), move || {
                if genctr2.get() == g {
                    let pct = (v.round() as i32).max(1);
                    cmd_spawn("brightnessctl", &["set", &format!("{pct}%")]);
                }
            });
        });
    }
    {
        let ui2 = ui.clone();
        let genctr = Rc::new(Cell::new(0u32));
        ui.sound_scale.connect_value_changed(move |scale| {
            if ui2.guard.get() {
                return;
            }
            let v = scale.value();
            let g = genctr.get().wrapping_add(1);
            genctr.set(g);
            let genctr2 = genctr.clone();
            glib::timeout_add_local_once(Duration::from_millis(70), move || {
                if genctr2.get() == g {
                    let level = format!("{:.2}", v / 100.0);
                    cmd_spawn("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &level]);
                }
            });
        });
    }
    {
        let ui2 = ui.clone();
        sound_btn.connect_clicked(move |_| {
            cmd_run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
            later(ui2.clone(), 400, false);
        });
    }

    // Quick tiles.
    {
        let ui2 = ui.clone();
        ui.tiles["caffeine"].btn.connect_clicked(move |_| toggle_caffeine(&ui2));
        let ui2 = ui.clone();
        ui.tiles["mirror"].btn.connect_clicked(move |_| toggle_mirror(&ui2));
        let ui2 = ui.clone();
        ui.tiles["record"].btn.connect_clicked(move |_| toggle_record(&ui2));
        let ui2 = ui.clone();
        ui.tiles["night"].btn.connect_clicked(move |_| toggle_night(&ui2));
        let ui2 = ui.clone();
        ui.tiles["picker"].btn.connect_clicked(move |_| {
            ui2.anim.hide();
            spawn_detached(
                "bash",
                &[
                    "-c",
                    "hyprpicker -a -f hex && notify-send 'Color Picker' 'Color code copied to clipboard'",
                ],
            );
        });
        let ui2 = ui.clone();
        ui.tiles["output"].btn.connect_clicked(move |_| {
            ui2.stack.set_visible_child_name("audio");
            load_sinks(&mut ui2.sys.borrow_mut());
            rebuild_audio_list(&ui2);
        });
        let ui2 = ui.clone();
        ui.tiles["zoom"].btn.connect_clicked(move |_| toggle_zoom(&ui2));
        let ui2 = ui.clone();
        ui.tiles["profile"].btn.connect_clicked(move |_| {
            ui2.stack.set_visible_child_name("profiles");
            rebuild_profile_list(&ui2);
        });
    }

    // Power actions: hold to confirm (long-press), with a filling
    // "holding" state while the press builds.
    for (btn, cmd) in &power_buttons {
        let lp = gtk4::GestureLongPress::new();
        let anim = ui.anim.clone();
        let cmd: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
        lp.connect_pressed(move |_, _, _| {
            anim.hide();
            let full: Vec<&str> = cmd.iter().map(|s| s.as_str()).collect();
            run_power_action(&full);
        });
        btn.add_controller(lp);
        let gc = gtk4::GestureClick::new();
        gc.connect_pressed(|gesture, _, _, _| {
            if let Some(w) = gesture.widget() {
                w.add_css_class("holding");
            }
        });
        gc.connect_released(|gesture, _, _, _| {
            if let Some(w) = gesture.widget() {
                w.remove_css_class("holding");
            }
        });
        btn.add_controller(gc);
    }

    {
        let ui2 = ui.clone();
        ui.window.connect_unmap(move |_| stop_bt_scan(&ui2));
    }

    // Slow tick while the panel is open: keep state honest (radios,
    // volume keys, recording timer) and stream list updates.
    let weak = Rc::downgrade(&ui);
    glib::timeout_add_seconds_local(2, move || {
        let Some(ui) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        // The tick also steps aside while a show or hide
        // animation is running: even the widget repaint and
        // the page list rebuilds stay out of the animation,
        // and the skipped round is caught up 2 s later.
        if ui.window.is_visible() && !ui.anim.is_animating() {
            refresh_basics_async(
                &ui,
                Some(Rc::new(|ui: &Rc<Ui>| {
                    match ui.stack.visible_child_name().as_deref() {
                        Some("bluetooth") => {
                            load_devs(&mut ui.sys.borrow_mut());
                            rebuild_bt_list(ui);
                        }
                        Some("audio") => {
                            load_sinks(&mut ui.sys.borrow_mut());
                            rebuild_audio_list(ui);
                        }
                        Some("profiles") => rebuild_profile_list(ui),
                        Some("wifi") => {
                            if ui.prompt_ssid.borrow().is_none()
                                && !ui.hidden_form.get()
                            {
                                load_nets(&mut ui.sys.borrow_mut());
                                rebuild_wifi_list(ui);
                            }
                        }
                        _ => {}
                    }
                })),
            );
        }
        glib::ControlFlow::Continue
    });

    {
        // Power page shortcuts, QS-style: on the Power
        // page a single key fires its action instantly
        // (no hold) and the panel closes as it fires.
        // L lock, H hibernate, E/X logout, S shutdown,
        // U suspend, R restart.
        let ui2 = ui.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if ui2.pager.visible_child_name().as_deref() != Some("cc")
                || ui2.stack.visible_child_name().as_deref() != Some("power")
            {
                return glib::Propagation::Proceed;
            }
            let label = match key {
                gtk4::gdk::Key::s | gtk4::gdk::Key::S => Some("Shutdown"),
                gtk4::gdk::Key::r | gtk4::gdk::Key::R => Some("Restart"),
                gtk4::gdk::Key::h | gtk4::gdk::Key::H => Some("Hibernate"),
                gtk4::gdk::Key::u | gtk4::gdk::Key::U => Some("Suspend"),
                gtk4::gdk::Key::l | gtk4::gdk::Key::L => Some("Lock"),
                gtk4::gdk::Key::e
                | gtk4::gdk::Key::E
                | gtk4::gdk::Key::x
                | gtk4::gdk::Key::X => Some("Logout"),
                _ => None,
            };
            let Some(label) = label else {
                return glib::Propagation::Proceed;
            };
            let Some((_, _, cmd)) =
                POWER_ACTIONS.iter().find(|(l, _, _)| *l == label)
            else {
                return glib::Propagation::Proceed;
            };
            ui2.anim.hide();
            run_power_action(cmd);
            glib::Propagation::Stop
        });
        ui.window.add_controller(keys);
    }

    {
        // Drain the basics channel: each collected bundle
        // is landed by land_basics, which holds it back
        // while a panel animation is running.
        let ui2 = ui.clone();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(b) = basics_rx.recv().await {
                land_basics(&ui2, b);
            }
        });
    }

    let refresh_ui = ui.clone();
    let page_ui = ui.clone();
    THEME_HOOK.with(|slot| {
        let hook_ui = refresh_ui.clone();
        *slot.borrow_mut() = Some(Rc::new(move || {
            apply_theme_inner(&hook_ui, true);
            refresh_widgets(&hook_ui);
        }));
    });

    let power_ui = ui.clone();
    let power_refresh = refresh_ui.clone();
    ControlCenter {
        notif_dot,
        window: ui.window.clone(),
        refresh: Rc::new(move || refresh_full(&refresh_ui)),
        on_notifs: Rc::new(move || {
            page_ui.pager.visible_child_name().as_deref() == Some("notifs")
        }),
        open_power: {
            let anim = cc_anim.clone();
            Rc::new(move || {
                if anim.is_open()
                    && power_ui.stack.visible_child_name().as_deref() == Some("power")
                {
                    anim.hide();
                    return;
                }
                place_cc(&power_ui);
                seat_cc(&power_ui, None);
                crate::panels::close_others("control-center");
                refresh_full(&power_refresh);
                show_pager_page(&power_ui, "cc");
                power_ui.stack.set_visible_child_name("power");
                anim.show();
            })
        },
        toggle: {
            let anim = cc_anim.clone();
            let ui_t = ui.clone();
            Rc::new(move |pill: &Button| {
                if anim.is_open() {
                    anim.hide();
                } else {
                    place_cc(&ui_t);
                    seat_cc(&ui_t, Some(pill));
                    crate::panels::close_others("control-center");
                    refresh_full(&ui_t);
                    // Every open starts from the main
                    // page, wherever the panel was left
                    // last time (a sub-page like Wi-Fi
                    // does not stick across opens).
                    show_pager_page(&ui_t, "cc");
                    ui_t.stack.set_visible_child_name("main");
                    anim.show();
                }
            })
        },
        hide: {
            let anim = cc_anim.clone();
            Rc::new(move || anim.hide())
        },
        is_open: {
            let anim = cc_anim.clone();
            Rc::new(move || anim.is_open())
        },
    }
}
