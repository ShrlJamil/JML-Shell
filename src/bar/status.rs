//! The bar's right-hand status cluster: mic, the
//! caps indicator, battery, the Control Center
//! pill and the two-row clock, with the battery
//! and clock popovers one click away. The task
//! indicator's slide/fade driver also lives here;
//! the task group animates its dots through it.

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Image, Label, Orientation};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::assets::{
    asset_texture, asset_texture_accent, asset_texture_fitted, glyph_tint, symbolic_texture,
    tint_key,
};
use crate::{cmd_out, state_json_path};
use crate::grow_slot;

pub(crate) struct StatusCluster {
    pub(crate) widget: GtkBox,
    pub(crate) refresh: Rc<dyn Fn()>,
    pub(crate) refresh_indicators: Rc<dyn Fn()>,
    /// The Bluetooth and volume glyphs, whose gap
    /// margins the bar re-aims when it turns vertical
    /// (see apply_bar_settings).
    pub(crate) bluetooth: Image,
    pub(crate) volume: Image,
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

/// The Control Center trigger: Wi-Fi, Bluetooth and volume glyphs in
/// a row inside one pill button (the Quickshell bar's status cluster),
/// each following live system state.
/// The first battery under /sys/class/power_supply, as
/// (percent, status): the widget's whole data source.
pub(crate) fn read_battery() -> Option<(i32, String)> {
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
pub(crate) fn build_battery_widget() -> (Button, Rc<dyn Fn()>) {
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
    // Both ladders are baked textures, so they live
    // behind RefCells: when the palette moves, the
    // refresh rebuilds them under the new colours
    // instead of leaving the glyphs at the old tint.
    let plain: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> = Rc::new(RefCell::new(
        NAMES
            .iter()
            .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
            .collect(),
    ));
    let accent: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> = Rc::new(RefCell::new(
        NAMES
            .iter()
            .filter_map(|n| asset_texture_accent(n).map(|t| (*n, t)))
            .collect(),
    ));
    let built_key = Rc::new(Cell::new(tint_key()));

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
            if built_key.get() != tint_key() {
                *plain.borrow_mut() = NAMES
                    .iter()
                    .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
                    .collect();
                *accent.borrow_mut() = NAMES
                    .iter()
                    .filter_map(|n| asset_texture_accent(n).map(|t| (*n, t)))
                    .collect();
                built_key.set(tint_key());
            }
            let plain = plain.borrow();
            let accent = accent.borrow();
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
                accent.get(name).or_else(|| plain.get(name))
            } else {
                plain.get(name)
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
/// The Caps Lock indicator: a small "CAPS" chip that
/// is only visible while Caps Lock is on. Polled once
/// a second from the LED (see crate::caps).
pub(crate) fn build_caps_chip() -> GtkBox {
    let chip = GtkBox::new(Orientation::Horizontal, 0);
    chip.add_css_class("side-chip");
    chip.set_size_request(-1, 34);
    chip.set_valign(gtk4::Align::Center);
    let label = Label::new(Some("CAPS"));
    label.add_css_class("caps-label");
    label.set_margin_start(8);
    label.set_margin_end(8);
    chip.append(&label);
    chip.set_visible(crate::caps::is_on());
    let chip_ref = chip.clone();
    glib::timeout_add_seconds_local(1, move || {
        let on = crate::caps::is_on();
        if chip_ref.is_visible() != on {
            chip_ref.set_visible(on);
        }
        glib::ControlFlow::Continue
    });
    chip
}

pub(crate) fn build_mic_button() -> (Button, Rc<dyn Fn()>) {
    let button = Button::new();
    button.add_css_class("flat-btn");
    button.add_css_class("side-chip");
    button.set_size_request(-1, 34);
    button.set_tooltip_text(Some("Toggle microphone mute"));
    let image = Image::new();
    image.set_pixel_size(18);
    button.set_child(Some(&image));
    let textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> = Rc::new(RefCell::new(
        ["mic-on", "mic-off"]
            .iter()
            .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
            .collect(),
    ));
    let built_key = Rc::new(Cell::new(tint_key()));
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        if built_key.get() != tint_key() {
            *textures.borrow_mut() = ["mic-on", "mic-off"]
                .iter()
                .filter_map(|n| asset_texture(n).map(|t| (*n, t)))
                .collect();
            built_key.set(tint_key());
        }
        let muted = cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
            .map(|out| out.contains("MUTED"))
            .unwrap_or(false);
        let name = if muted { "mic-off" } else { "mic-on" };
        if let Some(texture) = textures.borrow().get(name) {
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

pub(crate) fn build_status_cluster() -> StatusCluster {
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

    // The Bluetooth and volume ladders, and beside them
    // the Wi-Fi set: the Wi-Fi glyphs' shapes come from
    // the icon theme's symbolic set, but they are baked
    // with the palette's icon colour like everything
    // else in the pill. All of it sits behind RefCells
    // so a palette move re-bakes the lot.
    const CLUSTER_NAMES: [&str; 8] = [
        "bluetooth-off",
        "bluetooth-on",
        "bluetooth-signal",
        "bluetooth-connect",
        "volume-off",
        "volume-low",
        "volume-medium",
        "volume-high",
    ];
    const WIFI_NAMES: [&str; 7] = [
        "network-wireless-disabled-symbolic",
        "network-wireless-offline-symbolic",
        "network-wireless-signal-excellent-symbolic",
        "network-wireless-signal-good-symbolic",
        "network-wireless-signal-ok-symbolic",
        "network-wireless-signal-weak-symbolic",
        "network-wireless-signal-none-symbolic",
    ];
    let textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> = Rc::new(RefCell::new(
        CLUSTER_NAMES
            .iter()
            .filter_map(|name| asset_texture(name).map(|t| (*name, t)))
            .collect(),
    ));
    let wifi_textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> = Rc::new(RefCell::new(
        WIFI_NAMES
            .iter()
            .filter_map(|n| symbolic_texture(n, glyph_tint()).map(|t| (*n, t)))
            .collect(),
    ));
    let built_key = Rc::new(Cell::new(tint_key()));

    // Handles for the bar's orientation pass, cloned
    // before the refresh closure takes the originals.
    let bluetooth_out = bluetooth.clone();
    let volume_out = volume.clone();
    let refresh_indicators_main = refresh_indicators.clone();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        if built_key.get() != tint_key() {
            *textures.borrow_mut() = CLUSTER_NAMES
                .iter()
                .filter_map(|name| asset_texture(name).map(|t| (*name, t)))
                .collect();
            let tint = glyph_tint();
            *wifi_textures.borrow_mut() = WIFI_NAMES
                .iter()
                .filter_map(|n| symbolic_texture(n, tint).map(|t| (*n, t)))
                .collect();
            for (anim, name) in ind_slots.iter().zip([
                "coffee",
                "display-mode",
                "moon",
                "bell-off",
            ]) {
                if let Some(tex) = asset_texture_fitted(name) {
                    anim.img.set_paintable(Some(&tex));
                }
            }
            built_key.set(tint_key());
        }
        let textures = textures.borrow();
        let wifi_textures = wifi_textures.borrow();
        // Wi-Fi: theme glyph by radio, connection and signal level,
        // dimmed while the radio is off, as in the QML cluster.
        let radio_on = cmd_out("nmcli", &["radio", "wifi"]).as_deref() == Some("enabled");
        if !radio_on {
            match wifi_textures.get("network-wireless-disabled-symbolic") {
                Some(tex) => wifi.set_paintable(Some(tex)),
                None => wifi.set_icon_name(Some("network-wireless-disabled-symbolic")),
            }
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
            match wifi_textures.get(glyph) {
                Some(tex) => wifi.set_paintable(Some(tex)),
                None => wifi.set_icon_name(Some(glyph)),
            }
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
        bluetooth: bluetooth_out,
        volume: volume_out,
    }
}

pub(crate) fn update_clock(hour: &Label, min: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    hour.set_text(&now.format("%H").expect("format hour"));
    // The colon rides on the minute label so the
    // pair reads as one time horizontally; stacked
    // on a vertical bar it stays off, where a colon
    // would just dangle under the hour.
    if crate::barcfg::get().vertical() {
        min.set_text(&now.format("%M").expect("format minute"));
    } else {
        min.set_text(&now.format(":%M").expect("format minute"));
    }
}
