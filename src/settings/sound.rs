//! The Sound settings page, which replaces the
//! Media placeholder on Sahrul's call: an output
//! card and an input card, each with a volume
//! slider, a mute switch and a device picker,
//! driving the same wpctl and pactl calls the
//! Control Center and the bar already use.

use gtk4::glib;
use gtk4::prelude::*;
use crate::control_center::qs_scale::QsScale;
use gtk4::{Box as GtkBox, DropDown, Label, Orientation, StringList, Switch};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

fn section_label(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("set-section");
    l.set_halign(gtk4::Align::Start);
    l
}

fn card() -> GtkBox {
    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.add_css_class("set-card");
    let inner = GtkBox::new(Orientation::Vertical, 10);
    inner.set_margin_start(14);
    inner.set_margin_end(14);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    outer.append(&inner);
    outer
}

fn card_inner(outer: &GtkBox) -> GtkBox {
    outer
        .first_child()
        .and_then(|c| c.downcast::<GtkBox>().ok())
        .expect("card inner")
}

fn row_label(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.set_halign(gtk4::Align::Start);
    l.set_valign(gtk4::Align::Center);
    l
}

struct Dev {
    name: String,
    desc: String,
}

/// The devices of one kind ("sinks" or "sources")
/// with the current default's name, parsed from
/// pactl the way the Control Center parses its
/// sinks. Monitor sources are not microphones and
/// stay out of the input list.
fn list_devices(kind: &str) -> (Vec<Dev>, String) {
    let singular = &kind[..kind.len() - 1];
    let default = crate::cmd_out("pactl", &[&format!("get-default-{singular}")])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let mut devs: Vec<Dev> = Vec::new();
    if let Some(out) = crate::cmd_out("pactl", &["list", kind]) {
        let mut name = String::new();
        let mut desc = String::new();
        let mut flush = |name: &str, desc: &str, devs: &mut Vec<Dev>| {
            if !name.is_empty() && !name.ends_with(".monitor") {
                devs.push(Dev {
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
                flush(&name, &desc, &mut devs);
                name = v.to_string();
                desc = String::new();
            } else if let Some(v) = line.strip_prefix("Description: ") {
                desc = v.to_string();
            }
        }
        flush(&name, &desc, &mut devs);
    }
    (devs, default)
}

/// A channel's level as a percent and its mute
/// flag, from wpctl the way the bar reads it.
fn get_volume(target: &str) -> (i32, bool) {
    match crate::cmd_out("wpctl", &["get-volume", target]) {
        Some(out) => {
            let level = out
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            ((level * 100.0).round() as i32, out.contains("MUTED"))
        }
        None => (0, false),
    }
}

/// One channel's live widgets, so the device picker
/// can re-read the new default's level and mute
/// into the slider and the switch after a switch.
struct Chan {
    scale: QsScale,
    pct: Label,
    mute: Switch,
    guard: Rc<Cell<bool>>,
}

impl Chan {
    fn refresh(&self, target: &str) {
        let (vol, muted) = get_volume(target);
        self.guard.set(true);
        self.scale.set_value(vol as f64);
        self.guard.set(false);
        self.pct.set_text(&format!("{vol}%"));
        self.mute.set_active(muted);
    }
}

fn build_channel(title: &str, target: &'static str, kind: &'static str) -> GtkBox {
    let card = card();
    let inner = card_inner(&card);
    inner.append(&section_label(title));

    let (vol, muted) = get_volume(target);
    let guard = Rc::new(Cell::new(false));

    // Volume: the shell's own QsScale in the
    // settings row shape the Bar page set, applied
    // through wpctl behind the same 70 ms debounce
    // the Control Center's slider uses.
    let vrow = GtkBox::new(Orientation::Horizontal, 10);
    let vlab = row_label("Volume");
    vlab.add_css_class("set-row-value");
    vlab.set_size_request(110, -1);
    vlab.set_xalign(0.0);
    vrow.append(&vlab);
    let theme = crate::theme::load_theme();
    let scale = QsScale::new();
    scale.set_scroll_enabled(false);
    scale.set_colors(theme.panel_surface, theme.active);
    scale.set_hexpand(true);
    scale.set_valign(gtk4::Align::Center);
    scale.set_value(vol as f64);
    vrow.append(&scale);
    let pct = Label::new(Some(&format!("{vol}%")));
    pct.add_css_class("set-row-value");
    pct.set_size_request(52, -1);
    pct.set_xalign(1.0);
    pct.set_valign(gtk4::Align::Center);
    vrow.append(&pct);
    inner.append(&vrow);
    {
        let guard = guard.clone();
        let pct = pct.clone();
        let genctr = Rc::new(Cell::new(0u32));
        scale.connect_value_changed(move |s| {
            let v = s.value();
            pct.set_text(&format!("{}%", v.round() as i32));
            if guard.get() {
                return;
            }
            let g = genctr.get().wrapping_add(1);
            genctr.set(g);
            let genctr2 = genctr.clone();
            glib::timeout_add_local_once(Duration::from_millis(70), move || {
                if genctr2.get() == g {
                    let level = format!("{:.2}", v / 100.0);
                    crate::cmd_spawn("wpctl", &["set-volume", target, &level]);
                }
            });
        });
    }

    // Mute: an explicit set, never a blind toggle,
    // so the switch and the device cannot disagree.
    let mrow = GtkBox::new(Orientation::Horizontal, 12);
    let mlab = row_label("Mute");
    mlab.set_hexpand(true);
    mrow.append(&mlab);
    let mute = Switch::new();
    mute.set_active(muted);
    mute.set_valign(gtk4::Align::Center);
    mute.connect_state_set(move |_, state| {
        crate::cmd_spawn(
            "wpctl",
            &["set-mute", target, if state { "1" } else { "0" }],
        );
        glib::Propagation::Proceed
    });
    mrow.append(&mute);
    inner.append(&mrow);

    let chan = Rc::new(Chan {
        scale,
        pct,
        mute,
        guard,
    });

    // Device: the pactl default of this kind. A
    // switch re-reads the channel, since levels and
    // mute are per device.
    let (devs, default) = list_devices(kind);
    let drow = GtkBox::new(Orientation::Horizontal, 12);
    drow.append(&row_label("Device"));
    let names: Vec<&str> = devs.iter().map(|d| d.desc.as_str()).collect();
    let dd = DropDown::new(
        Some(StringList::new(&names)),
        Option::<gtk4::Expression>::None,
    );
    dd.add_css_class("set-dropdown");
    dd.set_hexpand(true);
    dd.set_halign(gtk4::Align::End);
    let sel = devs.iter().position(|d| d.name == default).unwrap_or(0);
    dd.set_selected(sel as u32);
    {
        let chan = chan.clone();
        dd.connect_selected_notify(move |d| {
            let idx = d.selected() as usize;
            if let Some(dev) = devs.get(idx) {
                let singular = &kind[..kind.len() - 1];
                crate::cmd_run(
                    "pactl",
                    &[&format!("set-default-{singular}"), &dev.name],
                );
                chan.refresh(target);
            }
        });
    }
    drow.append(&dd);
    inner.append(&drow);

    card
}

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);
    page.append(&build_channel("Output", "@DEFAULT_AUDIO_SINK@", "sinks"));
    page.append(&build_channel("Input", "@DEFAULT_AUDIO_SOURCE@", "sources"));
    page
}
