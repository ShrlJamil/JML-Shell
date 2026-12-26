//! The bar's right-hand status cluster: mic, the
//! Control Center pill
//! (Wi-Fi, volume and the battery) and the
//! two-row clock, with the clock popover one
//! click away. The task
//! indicator's slide/fade driver also lives here;
//! the task group animates its dots through it.

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Image, Label, Orientation};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::assets::{
    asset_texture, asset_texture_fitted, battery_texture, caffeine_texture, tint_key,
    volume_texture, wifi_texture, WifiState,
};
use crate::{cmd_out, state_json_path};
use crate::grow_slot;

/// The volume ladder's glyph names, low to high; the
/// first carries mute and zero.
const CLUSTER_NAMES: [&str; 4] = [
    "volume-off",
    "volume-low",
    "volume-medium",
    "volume-high",
];

/// Bake the volume ladder in the palette's current
/// icon colour.
fn bake_volume_textures() -> HashMap<&'static str, gdk::Texture> {
    CLUSTER_NAMES
        .iter()
        .enumerate()
        .filter_map(|(level, name)| {
            volume_texture(level as u8, None).map(|t| (*name, t))
        })
        .collect()
}

/// The speaker band for one `wpctl get-volume` reply:
/// high from 60%, with the off glyph carrying mute
/// and zero.
fn volume_band(out: Option<&str>) -> &'static str {
    let Some(out) = out else {
        return "volume-off";
    };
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
    } else if pct < 60 {
        "volume-medium"
    } else {
        "volume-high"
    }
}

/// Whether one `pactl subscribe` line can move the
/// pill's speaker: a sink's volume or mute, the
/// default sink switching (a server change), or a
/// sink arriving or leaving. Sink-input and source
/// traffic is other surfaces' business.
fn audio_event_relevant(line: &str) -> bool {
    line.contains(" on sink ")
        || line.contains(" on server")
        || line.contains(" on card ")
}

/// Watch the audio server for volume changes and
/// poke the pill's speaker the moment one lands,
/// instead of leaving it to the bar's slow poll:
/// volume keys, external wpctl/pactl, the Control
/// Center slider and default-sink switches all
/// surface here as sink or server events. One
/// `pactl subscribe` child, bound to the shell's
/// lifetime with PR_SET_PDEATHSIG so a restart or
/// crash leaves no orphan behind; if the audio
/// server itself restarts the child exits and the
/// watcher reconnects after a short backoff. Events
/// are coalesced over a few tens of milliseconds (a
/// slider drag fires a stream of them) and the
/// refresh itself repaints only on a band change.
pub(crate) fn start_volume_watcher(refresh_volume: Rc<dyn Fn()>) {
    let (tx, rx) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        use std::io::BufRead;
        use std::os::unix::process::CommandExt;
        let mut backoff = std::time::Duration::from_millis(500);
        loop {
            let mut cmd = std::process::Command::new("pactl");
            cmd.arg("subscribe")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null());
            unsafe {
                cmd.pre_exec(|| {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            match cmd.spawn() {
                Ok(mut child) => {
                    if let Some(stdout) = child.stdout.take() {
                        let reader = std::io::BufReader::new(stdout);
                        for line in reader.lines() {
                            let Ok(line) = line else { break };
                            backoff = std::time::Duration::from_millis(500);
                            if audio_event_relevant(&line) {
                                let _ = tx.try_send(());
                            }
                        }
                    }
                    let _ = child.wait();
                }
                Err(_) => {}
            }
            std::thread::sleep(backoff);
            backoff = (backoff * 2).min(std::time::Duration::from_secs(5));
        }
    });
    let generation: Rc<Cell<u32>> = Rc::new(Cell::new(0));
    glib::MainContext::default().spawn_local(async move {
        while rx.recv().await.is_ok() {
            while rx.try_recv().is_ok() {}
            let stamp = generation.get() + 1;
            generation.set(stamp);
            let generation = generation.clone();
            let refresh_volume = refresh_volume.clone();
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(60),
                move || {
                    if generation.get() == stamp {
                        refresh_volume();
                    }
                },
            );
        }
    });
}

pub(crate) struct StatusCluster {
    pub(crate) widget: GtkBox,
    pub(crate) refresh: Rc<dyn Fn()>,
    /// Re-reads only the output volume and repaints
    /// the speaker glyph when its band or mute state
    /// moved; the audio event watcher and the OSD
    /// call it so the pill tracks volume changes the
    /// moment they happen, wherever they came from.
    pub(crate) refresh_volume: Rc<dyn Fn()>,
    pub(crate) refresh_indicators: Rc<dyn Fn()>,
    /// The Wi-Fi, volume and battery glyphs, whose
    /// gap margins and cross-axis alignment the bar
    /// re-aims when it turns vertical (see
    /// apply_bar_settings).
    pub(crate) wifi: Image,
    pub(crate) volume: Image,
    pub(crate) battery: Image,
    /// Re-reads the battery and repaints its icon
    /// when the charge, the charging state or the
    /// palette moved; the bar's slow poll and theme
    /// refresh call it.
    pub(crate) battery_refresh: Rc<dyn Fn()>,
    /// Re-aims the record chip for the bar's
    /// orientation: rotated a quarter turn on a
    /// vertical bar, so its length runs down the
    /// column instead of widening it, in a row on a
    /// horizontal one.
    pub(crate) orient_rec: Rc<dyn Fn(bool)>,
}

/// One pill indicator's animation state: where its slot
/// width is, where it is heading, and whether a tick
/// callback is already driving it.
struct IndAnim {
    slot: grow_slot::GrowSlotWidget,
    content: gtk4::Widget,
    full: Cell<i32>,
    pos: Cell<f32>,
    goal: Cell<f32>,
    ticking: Cell<bool>,
    last_us: Cell<i64>,
}

/// Advance one indicator's slot toward its goal by
/// elapsed frame time: the full width takes about
/// 150 ms at any refresh rate. The step is clamped to
/// just over one 60 Hz frame, so a frame the main
/// thread delivers late can only stretch the run a
/// little; it can never make the width leap, which is
/// what made unclamped time-based revealer growth
/// feel catchy. (The fixed per-tick step this replaces
/// only held its 150 ms at 60 Hz — at 120 Hz the same
/// nine ticks finished in half the time.)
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
    anim.last_us.set(0);
    let anim = anim.clone();
    let indicators = indicators.clone();
    let all: Vec<Rc<IndAnim>> = all.to_vec();
    let wifi_gap = wifi_gap.clone();
    let slot = anim.slot.clone();
    slot.add_tick_callback(move |_, clock| {
        let now = clock.frame_time();
        let last = anim.last_us.get();
        anim.last_us.set(now);
        let dt_ms = if last == 0 {
            0.0
        } else {
            (((now - last).max(0) as f32) / 1000.0).min(25.0)
        };
        let step = anim.full.get() as f32 * dt_ms / 150.0;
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
                if a.full.get() > 0 {
                    a.pos.get() / a.full.get() as f32
                } else {
                    0.0
                }
            })
            .fold(0.0f32, f32::max);
        // Turned vertical, the same gap rides on the
        // top margin instead: a start margin there is a
        // left margin, which would shove the glyph off
        // the column's axis by half the gap.
        let gap = (6.0 * frac).round() as i32;
        if crate::barcfg::get().vertical() {
            wifi_gap.set_margin_start(0);
            wifi_gap.set_margin_top(gap);
        } else {
            wifi_gap.set_margin_top(0);
            wifi_gap.set_margin_start(gap);
        }
        if next == goal {
            anim.ticking.set(false);
            if goal > 0.0 {
                // Fully grown: only now may the glyph appear.
                anim.content.set_opacity(1.0);
            } else {
                anim.slot.set_visible(false);
                if all.iter().all(|a| !a.slot.is_visible()) {
                    indicators.set_visible(false);
                }
                // Island shrink-wrap: a layer window that
                // grew for the chip keeps its grown size
                // unless its default size is released and
                // a resize is queued, so hand the size
                // back to the content here.
                if let Some(root) = anim.slot.root() {
                    if let Ok(win) = root.downcast::<gtk4::Window>() {
                        win.set_default_size(-1, -1);
                        win.queue_resize();
                    }
                }
            }
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

/// The Control Center trigger: Wi-Fi, volume and battery
/// glyphs in a row inside one pill button, each following
/// live system state. Bluetooth left the pill when the
/// battery moved in; it lives in the panel itself.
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

/// The bar's microphone indicator, a port of the QML one: the
/// bundled mic glyph (on / off by the default source's mute),
/// and a click toggles that mute through wpctl, the same call
/// the Control Center's audio code makes.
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

/// The elapsed time of the running screen capture,
/// if one is running: the oldest wf-recorder process
/// is the capture, and its start time (in clock ticks
/// since boot, from /proc/<pid>/stat) set against the
/// system uptime gives the duration with no
/// cross-module bookkeeping — a capture started
/// outside the shell counts too.
fn recording_elapsed() -> Option<std::time::Duration> {
    let uptime: f64 = std::fs::read_to_string("/proc/uptime")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    if hz <= 0.0 {
        return None;
    }
    let mut oldest: Option<f64> = None;
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(comm) = std::fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if comm.trim() != "wf-recorder" {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // Field 22 (starttime) is counted from the
        // field after the parenthesised comm, which
        // may itself contain spaces or parens: split
        // after the last close paren, where index 19
        // of the remainder is field 22.
        let Some(close) = stat.rfind(')') else { continue };
        let fields: Vec<&str> = stat[close + 2..].split_whitespace().collect();
        let Some(start) = fields.get(19).and_then(|v| v.parse::<f64>().ok()) else {
            continue;
        };
        let started = start / hz;
        if oldest.is_none_or(|o| started < o) {
            oldest = Some(started);
        }
    }
    oldest.map(|started| std::time::Duration::from_secs_f64((uptime - started).max(0.0)))
}

pub(crate) fn build_status_cluster() -> StatusCluster {
    // Spacing 0 with the gaps carried as margins on the status
    // glyphs instead: when the indicators box hides at the end
    // of a shrink, a box spacing would vanish with it in one
    // frame and snap the pill's tail; a margin on a glyph that
    // stays costs nothing when the box goes.
    let widget = GtkBox::new(Orientation::Horizontal, 0);
    widget.set_valign(gtk4::Align::Center);

    // Glyph sizes: the Wi-Fi mark is 22x19 logical,
    // the volume mark 22x18. The battery sits a touch
    // shorter so its solid fill does not outweigh its
    // neighbours: 30x16 logical with its reserved
    // bolt slot, so its pixel size is the long side.
    let wifi = Image::new();
    wifi.set_pixel_size(23);
    wifi.set_valign(gtk4::Align::Center);
    let volume = Image::new();
    volume.set_pixel_size(22);
    let battery = Image::new();
    battery.set_pixel_size(30);
    battery.set_valign(gtk4::Align::Center);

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
    // The screen-recording indicator: not a bare glyph
    // but a black chip carrying a red dot and the
    // elapsed duration, because a running capture is
    // the one state here that must never be forgotten.
    // It rides the same grow-slot machinery as the
    // glyphs; its full width is re-measured whenever
    // the duration text gains a digit.
    let rec_chip = GtkBox::new(Orientation::Horizontal, 5);
    rec_chip.add_css_class("rec-chip");
    rec_chip.set_valign(gtk4::Align::Center);
    let rec_dot = GtkBox::new(Orientation::Horizontal, 0);
    rec_dot.add_css_class("rec-dot");
    rec_dot.set_size_request(8, 8);
    rec_dot.set_valign(gtk4::Align::Center);
    rec_chip.append(&rec_dot);
    let rec_label = gtk4::Label::new(Some("0:00"));
    rec_label.add_css_class("rec-label");
    rec_chip.append(&rec_label);
    rec_chip.set_opacity(0.0);
    let rec_full = rec_chip.measure(gtk4::Orientation::Horizontal, -1).1;
    let rec_slot = grow_slot::GrowSlotWidget::new(&rec_chip);
    rec_slot.set_visible(false);
    indicators.append(&rec_slot);
    let rec_anim = Rc::new(IndAnim {
        slot: rec_slot,
        content: rec_chip.clone().upcast::<gtk4::Widget>(),
        full: Cell::new(rec_full),
        pos: Cell::new(0.0),
        goal: Cell::new(0.0),
        ticking: Cell::new(false),
        last_us: Cell::new(0),
    });
    let mut ind_slots: Vec<Rc<IndAnim>> = Vec::new();
    let mut ind_images: Vec<Image> = Vec::new();
    for name in ["coffee", "display-mode", "moon", "bell-off"] {
        let img = Image::new();
        img.set_pixel_size(20);
        // The glyph itself stays invisible until the pill has
        // finished growing into its new width; the animation
        // driver fades it in at the end.
        img.set_opacity(0.0);
        let tex = if name == "coffee" {
            caffeine_texture(None)
        } else {
            asset_texture_fitted(name)
        };
        if let Some(tex) = tex {
            img.set_paintable(Some(&tex));
        }
        let full = img.measure(gtk4::Orientation::Horizontal, -1).1;
        let slot = grow_slot::GrowSlotWidget::new(&img);
        slot.set_visible(false);
        indicators.append(&slot);
        ind_images.push(img.clone());
        ind_slots.push(Rc::new(IndAnim {
            slot,
            content: img.upcast::<gtk4::Widget>(),
            full: Cell::new(full),
            pos: Cell::new(0.0),
            goal: Cell::new(0.0),
            ticking: Cell::new(false),
            last_us: Cell::new(0),
        }));
    }
    // Every slot the drivers treat as one system: the
    // record chip plus the four glyphs. The Wi-Fi gap
    // and the indicators box's own visibility are
    // computed over all of them together.
    let all_slots: Vec<Rc<IndAnim>> = std::iter::once(rec_anim.clone())
        .chain(ind_slots.iter().cloned())
        .collect();
    // The record chip's orientation: on a vertical
    // bar its slot rotates it a quarter turn, so the
    // row of dot and duration runs down the column
    // (and reads a little sideways, accepted); on a
    // horizontal bar it lies flat again. The slot's
    // full length is the chip's row length either
    // way, and a chip that is showing jumps straight
    // to it.
    let orient_rec: Rc<dyn Fn(bool)> = {
        let chip = rec_chip.clone();
        let anim = rec_anim.clone();
        Rc::new(move |vertical: bool| {
            anim.slot.set_rotated(vertical);
            let full = chip.measure(gtk4::Orientation::Horizontal, -1).1;
            anim.full.set(full);
            if anim.goal.get() > 0.0 {
                anim.pos.set(full as f32);
                anim.slot.set_grow_width(full);
            }
        })
    };
    let ind_prev = Rc::new(RefCell::new([false; 4]));
    // Applying a state set is pure UI work (slots and tick
    // callbacks); probing the system for it spawns processes.
    // The two are kept apart so the Control Center's real-time
    // hook, which already knows the states, can apply them
    // without a single spawn stalling the grow animation.
    let apply_indicators: Rc<dyn Fn([bool; 4])> = {
        let indicators = indicators.clone();
        let slots = ind_slots.clone();
        let all = all_slots.clone();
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
                    anim.goal.set(anim.full.get() as f32);
                } else {
                    anim.content.set_opacity(0.0);
                    anim.goal.set(0.0);
                }
                drive_indicator(anim, &indicators, &all, &wifi_gap);
            }
            *prev = states;
        })
    };

    // The probing refresh, for the paths with no better
    // informant (startup, panel close, the slow poll): it
    // derives the states from the same sources the Control
    // Center reads — the shared state file for Caffeine
    // and Focus, the monitors' mirrorOf for Mirror, the
    // hyprsunset process for Night Light — and feeds
    // them to apply_indicators.
    let refresh_indicators: Rc<dyn Fn()> = {
        let apply = apply_indicators.clone();
        Rc::new(move || {
            let state = std::fs::read_to_string(state_json_path())
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
            let caffeine = state
                .as_ref()
                .and_then(|v| v["idle_caffeine"].as_bool())
                .unwrap_or(false);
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
            let focus = state
                .and_then(|v| v["dnd"].as_bool())
                .unwrap_or(false);
            apply([caffeine, mirror, night, focus]);
        })
    };
    // The recording chip's apply, the same shape as a
    // glyph's: grow in with the content faded until the
    // slot is full, fade out before the shrink.
    let apply_recording: Rc<dyn Fn(bool)> = {
        let indicators = indicators.clone();
        let all = all_slots.clone();
        let anim = rec_anim.clone();
        let wifi_gap = wifi.clone();
        Rc::new(move |on| {
            if on {
                indicators.set_visible(true);
                anim.slot.set_visible(true);
                anim.goal.set(anim.full.get() as f32);
            } else {
                anim.content.set_opacity(0.0);
                anim.goal.set(0.0);
            }
            drive_indicator(&anim, &indicators, &all, &wifi_gap);
        })
    };
    // Once a second: follow the capture's state and
    // its clock. The probe is a /proc scan, no process
    // spawns; while nothing records it costs one
    // directory pass.
    {
        let apply = apply_recording.clone();
        let anim = rec_anim.clone();
        let chip = rec_chip.clone();
        let label = rec_label.clone();
        let indicators = indicators.clone();
        let all = all_slots.clone();
        let wifi_gap = wifi.clone();
        let on = Rc::new(Cell::new(false));
        glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
            let elapsed = recording_elapsed();
            match (elapsed.is_some(), on.get()) {
                (true, false) => {
                    on.set(true);
                    apply(true);
                }
                (false, true) => {
                    on.set(false);
                    apply(false);
                }
                _ => {}
            }
            if let Some(elapsed) = elapsed {
                let secs = elapsed.as_secs();
                let text = if secs >= 3600 {
                    format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
                } else {
                    format!("{}:{:02}", secs / 60, secs % 60)
                };
                if label.text().as_str() != text.as_str() {
                    label.set_text(&text);
                    let full = chip.measure(gtk4::Orientation::Horizontal, -1).1;
                    if full != anim.full.get() {
                        anim.full.set(full);
                        if on.get() {
                            anim.goal.set(full as f32);
                            drive_indicator(&anim, &indicators, &all, &wifi_gap);
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }
    // Real-time: the Control Center applies its flips the
    // moment they happen, states included, no probing.
    crate::control_center::set_persistent_hook(apply_indicators);

    volume.set_margin_start(6);
    battery.set_margin_start(6);
    widget.append(&wifi);
    widget.append(&volume);
    widget.append(&battery);

    // The volume ladder, and beside it
    // the Wi-Fi set: both are the shell's own marks
    // (see assets::volume_texture and
    // assets::wifi_texture), baked with the palette's
    // icon colour like everything else in the pill.
    // All of it sits behind RefCells so a palette
    // move re-bakes the lot.
    const WIFI_STATES: [(&str, WifiState); 7] = [
        ("wifi-disabled", WifiState::Disabled),
        ("wifi-offline", WifiState::Offline),
        ("wifi-excellent", WifiState::Excellent),
        ("wifi-good", WifiState::Good),
        ("wifi-ok", WifiState::Ok),
        ("wifi-weak", WifiState::Weak),
        ("wifi-none", WifiState::None),
    ];
    let bake_wifi_textures = || {
        WIFI_STATES
            .iter()
            .filter_map(|(name, state)| {
                wifi_texture(*state, None).map(|t| (*name, t))
            })
            .collect::<HashMap<&'static str, gdk::Texture>>()
    };
    // The volume ladder is the redesigned solid
    // speaker (see assets::volume_texture), baked
    // per band like the glyphs it replaces.
    let textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> =
        Rc::new(RefCell::new(bake_volume_textures()));
    let wifi_textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> =
        Rc::new(RefCell::new(bake_wifi_textures()));
    let built_key = Rc::new(Cell::new(tint_key()));

    // The speaker's own refresh, split out of the
    // cluster refresh so the audio watcher can poke
    // just it: one wpctl read, and a repaint only
    // when the band or the palette actually moved.
    let volume_built_key = Rc::new(Cell::new(tint_key()));
    let last_volume: Rc<Cell<Option<&'static str>>> =
        Rc::new(Cell::new(None));
    let refresh_volume: Rc<dyn Fn()> = {
        let volume = volume.clone();
        let textures = textures.clone();
        Rc::new(move || {
            let rebaked = volume_built_key.get() != tint_key();
            if rebaked {
                *textures.borrow_mut() = bake_volume_textures();
                volume_built_key.set(tint_key());
            }
            let name = volume_band(
                cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
                    .as_deref(),
            );
            if !rebaked && last_volume.get() == Some(name) {
                return;
            }
            last_volume.set(Some(name));
            if let Some(texture) = textures.borrow().get(name) {
                volume.set_paintable(Some(texture));
            }
        })
    };

    // The battery icon's own refresh: repaint only
    // when the charge, the charging state or the
    // palette actually moved,
    // so the slow poll costs a sysfs read and
    // nothing else. The glyph always shows in
    // the pill; there is no toggle for it.
    let battery_state: Rc<
        RefCell<Option<(i32, bool, bool, (crate::theme::Rgb, crate::theme::Rgb))>>,
    > =
        Rc::new(RefCell::new(None));
    let battery_refresh: Rc<dyn Fn()> = {
        let battery = battery.clone();
        Rc::new(move || {
            let reading = read_battery();
            let (percent, charging) = match &reading {
                Some((percent, status)) => (*percent, status == "Charging"),
                None => (0, false),
            };
            let show = reading.is_some();
            let key = (percent, charging, show, tint_key());
            if *battery_state.borrow() == Some(key)
                && battery.is_visible() == show
            {
                return;
            }
            *battery_state.borrow_mut() = Some(key);
            battery.set_visible(show);
            if show {
                if let Some(tex) =
                    battery_texture(percent, charging)
                {
                    battery.set_paintable(Some(&tex));
                }
            }
        })
    };
    battery_refresh();

    // Handles for the bar's orientation pass, cloned
    // before the refresh closure takes the originals.
    let wifi_out = wifi.clone();
    let volume_out = volume.clone();
    let battery_out = battery.clone();
    let battery_refresh_main = battery_refresh.clone();
    let refresh_volume_main = refresh_volume.clone();
    let refresh_indicators_main = refresh_indicators.clone();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        if built_key.get() != tint_key() {
            *textures.borrow_mut() = bake_volume_textures();
            *wifi_textures.borrow_mut() = bake_wifi_textures();
            for (img, name) in ind_images.iter().zip([
                "coffee",
                "display-mode",
                "moon",
                "bell-off",
            ]) {
                let tex = if name == "coffee" {
                    caffeine_texture(None)
                } else {
                    asset_texture_fitted(name)
                };
                if let Some(tex) = tex {
                    img.set_paintable(Some(&tex));
                }
            }
            built_key.set(tint_key());
        }
        let wifi_textures = wifi_textures.borrow();
        // Wi-Fi: the shell's mark by radio, connection and
        // signal level; the glyph itself carries the
        // dimming for the off and unconnected states.
        let radio_on = cmd_out("nmcli", &["radio", "wifi"]).as_deref() == Some("enabled");
        if !radio_on {
            if let Some(tex) = wifi_textures.get("wifi-disabled") {
                wifi.set_paintable(Some(tex));
            }
        } else {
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
                None => "wifi-offline",
                Some(s) if s >= 75 => "wifi-excellent",
                Some(s) if s >= 50 => "wifi-good",
                Some(s) if s >= 25 => "wifi-ok",
                Some(s) if s > 0 => "wifi-weak",
                Some(_) => "wifi-none",
            };
            if let Some(tex) = wifi_textures.get(glyph) {
                wifi.set_paintable(Some(tex));
            }
        }

        drop(wifi_textures);
        refresh_volume_main();
        battery_refresh_main();
        refresh_indicators_main();
    });

    StatusCluster {
        widget,
        refresh,
        refresh_volume,
        refresh_indicators,
        wifi: wifi_out,
        volume: volume_out,
        battery: battery_out,
        battery_refresh,
        orient_rec,
    }
}

/// The Clock & Date settings, read from state on
/// every use, so a flip on the settings page lands
/// on the bar and the calendar popover within a
/// second, with no restart and no refresh plumbing.
pub(crate) struct ClockPrefs {
    pub h24: bool,
    pub seconds: bool,
    pub show_date: bool,
    pub week_sunday: bool,
}

pub(crate) fn clock_prefs() -> ClockPrefs {
    let root = std::fs::read_to_string(state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let get = |key: &str, default: bool| {
        root.as_ref()
            .and_then(|v| v.get(key).and_then(|x| x.as_bool()))
            .unwrap_or(default)
    };
    ClockPrefs {
        h24: get("clock_24h", true),
        seconds: get("clock_seconds", false),
        show_date: get("clock_show_date", false),
        week_sunday: root
            .as_ref()
            .and_then(|v| v.get("clock_week_start").and_then(|x| x.as_str()))
            == Some("sunday"),
    }
}

pub(crate) fn update_clock(hour: &Label, min: &Label, sec: &Label, date: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    let prefs = clock_prefs();
    let vertical = crate::barcfg::get().vertical();
    if prefs.h24 {
        hour.set_text(&now.format("%H").expect("format hour"));
    } else {
        let h = now.format("%I").expect("format hour");
        hour.set_text(h.trim_start_matches('0'));
    }
    // The colon rides on the minute label so the
    // pair reads as one time horizontally; stacked
    // on a vertical bar it stays off, where a colon
    // would just dangle under the hour. In 12-hour
    // mode the AM/PM marker rides the last visible
    // segment, so seconds shown reads 5:32:54 PM,
    // never 5:32 PM:54.
    let show_sec = prefs.seconds && !vertical;
    let ampm = if prefs.h24 {
        String::new()
    } else {
        format!(" {}", now.format("%p").expect("format ampm"))
    };
    if vertical {
        min.set_text(&now.format("%M").expect("format minute"));
    } else if show_sec {
        min.set_text(&now.format(":%M").expect("format minute"));
    } else {
        min.set_text(&format!(
            ":{}{}",
            now.format("%M").expect("format minute"),
            ampm
        ));
    }
    sec.set_visible(show_sec);
    if show_sec {
        sec.set_text(&format!(
            ":{}{}",
            now.format("%S").expect("format second"),
            ampm
        ));
    }
    let show_date = prefs.show_date && !vertical;
    date.set_visible(show_date);
    if show_date {
        date.set_text(&now.format("%a %-d %b").expect("format date"));
    }
}

// ---------- Low battery alerts ----------

/// Percentage lines for the low battery alerts: a critical
/// notification at the first line and a modal dialog at the
/// second. Each fires once per drop below its line and re-arms
/// after the battery charges or climbs back above the line
/// plus a few points of hysteresis, so hovering near a line
/// cannot retrigger the alert on every poll. A shell started
/// below a line alerts right away instead of waiting for a
/// crossing that already happened.
const LOW_BATT_NOTIFY: i32 = 20;
const LOW_BATT_MODAL: i32 = 10;

fn low_battery_modal(app: &gtk4::Application, percent: i32) {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Baterai")
        .resizable(false)
        .build();
    window.add_css_class("batt-window");
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("batt-card");
    if let Some(tex) = crate::assets::asset_texture("battery-1") {
        let disc = gtk4::CenterBox::new();
        disc.add_css_class("batt-disc");
        disc.set_size_request(64, 64);
        disc.set_halign(gtk4::Align::Center);
        let img = Image::from_paintable(Some(&tex));
        img.set_pixel_size(32);
        disc.set_center_widget(Some(&img));
        card.append(&disc);
    }
    let title = Label::new(Some("Baterai hampir habis"));
    title.add_css_class("batt-title");
    title.set_halign(gtk4::Align::Center);
    title.set_margin_top(16);
    card.append(&title);
    let text = Label::new(Some(&format!(
        "Baterai tinggal {percent} persen dan laptop bisa mati sebentar lagi. Sambungkan pengisi daya sekarang."
    )));
    text.add_css_class("batt-body");
    text.set_wrap(true);
    text.set_max_width_chars(40);
    text.set_justify(gtk4::Justification::Center);
    text.set_halign(gtk4::Align::Center);
    text.set_margin_top(8);
    card.append(&text);
    let close = Button::with_label("Tutup");
    close.add_css_class("batt-btn");
    close.set_halign(gtk4::Align::Center);
    close.set_margin_top(22);
    let win2 = window.clone();
    close.connect_clicked(move |_| win2.destroy());
    card.append(&close);
    window.set_child(Some(&card));
    window.present();
}

/// Watch the battery for the two alert lines, once now and
/// then on the battery widget's own 30 second cadence.
pub(crate) fn start_battery_alerts(app: &gtk4::Application) {
    let app = app.clone();
    let fired = Rc::new(RefCell::new((false, false)));
    let check: Rc<dyn Fn()> = {
        let fired = fired.clone();
        Rc::new(move || {
            let Some((percent, status)) = read_battery() else {
                return;
            };
            let discharging = status == "Discharging";
            let (mut fired_notify, mut fired_modal) = *fired.borrow();
            if !discharging || percent > LOW_BATT_NOTIFY + 5 {
                fired_notify = false;
            }
            if !discharging || percent > LOW_BATT_MODAL + 5 {
                fired_modal = false;
            }
            if discharging {
                if percent <= LOW_BATT_MODAL && !fired_modal {
                    fired_modal = true;
                    fired_notify = true;
                    low_battery_modal(&app, percent);
                } else if percent <= LOW_BATT_NOTIFY && !fired_notify {
                    fired_notify = true;
                    crate::cmd_spawn(
                        "notify-send",
                        &[
                            "-u",
                            "critical",
                            "-a",
                            "JML Shell",
                            "Baterai lemah",
                            &format!(
                                "Baterai tinggal {percent} persen. Sebaiknya sambungkan pengisi daya."
                            ),
                        ],
                    );
                }
            }
            *fired.borrow_mut() = (fired_notify, fired_modal);
        })
    };
    check();
    glib::timeout_add_seconds_local(30, move || {
        check();
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::{audio_event_relevant, volume_band};

    #[test]
    fn volume_bands_follow_wpctl() {
        assert_eq!(volume_band(Some("Volume: 0.70")), "volume-high");
        assert_eq!(volume_band(Some("Volume: 0.60")), "volume-high");
        assert_eq!(volume_band(Some("Volume: 0.59")), "volume-medium");
        assert_eq!(volume_band(Some("Volume: 0.50")), "volume-medium");
        assert_eq!(volume_band(Some("Volume: 0.20")), "volume-low");
        assert_eq!(volume_band(Some("Volume: 0.00")), "volume-off");
        assert_eq!(
            volume_band(Some("Volume: 0.70 [MUTED]")),
            "volume-off"
        );
        assert_eq!(volume_band(None), "volume-off");
    }

    #[test]
    fn audio_events_filter_to_speaker() {
        assert!(audio_event_relevant("Event 'change' on sink #59"));
        assert!(audio_event_relevant("Event 'change' on server"));
        assert!(audio_event_relevant("Event 'new' on sink #60"));
        assert!(!audio_event_relevant(
            "Event 'change' on sink-input #123"
        ));
        assert!(!audio_event_relevant(
            "Event 'change' on source #58"
        ));
        assert!(!audio_event_relevant(
            "Event 'change' on client #2402"
        ));
    }
}
