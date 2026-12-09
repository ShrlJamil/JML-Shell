//! The Quick Settings page, on Sahrul's
//! definition: a short version of the whole
//! settings menu. One card gathers the headline
//! control of every other page, each wired to the
//! very same state and apply path its home page
//! uses, so this page is a working summary, never
//! a copy that can drift.

use crate::barcfg::{self, BarPos};
use crate::control_center::qs_scale::QsScale;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, Button, DropDown, Image, Label, Orientation, StringList, Switch,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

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

fn get_bool(key: &str, default: bool) -> bool {
    std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get(key).and_then(|x| x.as_bool()))
        .unwrap_or(default)
}

fn get_secs(key: &str, default: u64) -> u64 {
    std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get(key).and_then(|x| x.as_u64()))
        .unwrap_or(default)
}

fn write_key(key: &str, value: serde_json::Value) {
    let path = crate::state_json_path();
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    root[key] = value;
    if let Ok(text) = serde_json::to_string_pretty(&root) {
        let _ = std::fs::write(&path, text);
    }
}

fn row_label(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.set_halign(gtk4::Align::Start);
    l.set_valign(gtk4::Align::Center);
    l
}

/// A label on the left, a switch on the right,
/// the switch firing on every flip.
fn switch_row(label: &str, initial: bool, on_change: impl Fn(bool) + 'static) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let lab = row_label(label);
    lab.set_hexpand(true);
    row.append(&lab);
    let sw = Switch::new();
    sw.set_active(initial);
    sw.set_valign(gtk4::Align::Center);
    sw.connect_state_set(move |_, state| {
        on_change(state);
        glib::Propagation::Proceed
    });
    row.append(&sw);
    row
}

/// A label on the left, a dropdown on the right.
fn dropdown_row(label: &str, dd: &DropDown) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.append(&row_label(label));
    dd.add_css_class("set-dropdown");
    dd.set_hexpand(true);
    dd.set_halign(gtk4::Align::End);
    dd.set_valign(gtk4::Align::Center);
    row.append(dd);
    row
}

/// One segment of the theme pair, built the way
/// the Appearance page builds its own.
fn seg_button(asset: &str, fallback: &str, label: &str) -> (Button, Image) {
    let btn = Button::new();
    btn.add_css_class("set-seg-btn");
    let row = GtkBox::new(Orientation::Horizontal, 7);
    row.set_halign(gtk4::Align::Center);
    let img = super::glyph_icon(asset, fallback, 14, false);
    row.append(&img);
    row.append(&Label::new(Some(label)));
    btn.set_child(Some(&row));
    (btn, img)
}

/// The output channel's level as a percent and
/// its mute flag, from wpctl the way the bar
/// reads it.
fn get_volume() -> (i32, bool) {
    match crate::cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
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

const POSITIONS: [BarPos; 4] = [BarPos::Bottom, BarPos::Top, BarPos::Left, BarPos::Right];

const LOCK_OPTS: &[(u64, &str)] = &[
    (0, "Never"),
    (300, "5 minutes"),
    (600, "10 minutes"),
    (900, "15 minutes"),
    (1800, "30 minutes"),
];

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    let card = card();
    let inner = card_inner(&card);

    // Theme, from Appearance: the same segment,
    // the same apply, the same delayed reload.
    {
        let row = GtkBox::new(Orientation::Horizontal, 12);
        let lab = row_label("Theme");
        lab.set_hexpand(true);
        row.append(&lab);
        let seg = GtkBox::new(Orientation::Horizontal, 4);
        seg.add_css_class("set-seg");
        seg.set_valign(gtk4::Align::Center);
        let (dark_seg, dark_img) = seg_button("moon", "weather-clear-night", "Dark");
        let (light_seg, light_img) = seg_button("sun", "weather-clear", "Light");
        let dark_now = crate::palette::controls().2;
        if dark_now {
            dark_seg.add_css_class("set-seg-active");
        } else {
            light_seg.add_css_class("set-seg-active");
        }
        super::set_seg_icon(&dark_img, "moon", dark_now);
        super::set_seg_icon(&light_img, "sun", !dark_now);
        seg.append(&dark_seg);
        seg.append(&light_seg);
        row.append(&seg);
        {
            let light = light_seg.clone();
            let dark_img_c = dark_img.clone();
            let light_img_c = light_img.clone();
            dark_seg.connect_clicked(move |me| {
                crate::control_center::set_dark_mode(true);
                me.add_css_class("set-seg-active");
                light.remove_css_class("set-seg-active");
                super::set_seg_icon(&dark_img_c, "moon", true);
                super::set_seg_icon(&light_img_c, "sun", false);
                glib::timeout_add_local_once(
                    Duration::from_millis(900),
                    super::reload_theme,
                );
            });
        }
        {
            let dark = dark_seg.clone();
            let dark_img_c = dark_img.clone();
            let light_img_c = light_img.clone();
            light_seg.connect_clicked(move |me| {
                crate::control_center::set_dark_mode(false);
                me.add_css_class("set-seg-active");
                dark.remove_css_class("set-seg-active");
                super::set_seg_icon(&dark_img_c, "moon", false);
                super::set_seg_icon(&light_img_c, "sun", true);
                glib::timeout_add_local_once(
                    Duration::from_millis(900),
                    super::reload_theme,
                );
            });
        }
        inner.append(&row);
    }

    // Bar position, from Bar: the same barcfg
    // write and the same apply call.
    {
        let dd = DropDown::new(
            Some(StringList::new(&["Bottom", "Top", "Left", "Right"])),
            Option::<gtk4::Expression>::None,
        );
        dd.set_selected(
            POSITIONS
                .iter()
                .position(|p| *p == barcfg::get().position)
                .unwrap_or(0) as u32,
        );
        dd.connect_selected_notify(move |dd| {
            if let Some(pos) = POSITIONS.get(dd.selected() as usize) {
                if barcfg::get().position != *pos {
                    let pos = *pos;
                    barcfg::update(|c| c.position = pos);
                    crate::bar::apply_bar_settings();
                }
            }
        });
        inner.append(&dropdown_row("Bar position", &dd));
    }

    // Output volume and mute, from Sound: the
    // same QsScale and the same wpctl calls.
    {
        let (vol, muted) = get_volume();
        let row = GtkBox::new(Orientation::Horizontal, 10);
        let lab = row_label("Output volume");
        lab.add_css_class("set-row-value");
        lab.set_size_request(130, -1);
        lab.set_xalign(0.0);
        row.append(&lab);
        let theme = crate::theme::load_theme();
        let scale = QsScale::new();
        scale.set_scroll_enabled(false);
        scale.set_colors(theme.panel_surface, theme.active);
        scale.set_hexpand(true);
        scale.set_valign(gtk4::Align::Center);
        scale.set_value(vol as f64);
        row.append(&scale);
        let pct = Label::new(Some(&format!("{vol}%")));
        pct.add_css_class("set-row-value");
        pct.set_size_request(52, -1);
        pct.set_xalign(1.0);
        pct.set_valign(gtk4::Align::Center);
        row.append(&pct);
        let genctr = Rc::new(Cell::new(0u32));
        scale.connect_value_changed(move |s| {
            let v = s.value();
            pct.set_text(&format!("{}%", v.round() as i32));
            let g = genctr.get().wrapping_add(1);
            genctr.set(g);
            let genctr2 = genctr.clone();
            glib::timeout_add_local_once(Duration::from_millis(70), move || {
                if genctr2.get() == g {
                    let level = format!("{:.2}", v / 100.0);
                    crate::cmd_spawn(
                        "wpctl",
                        &["set-volume", "@DEFAULT_AUDIO_SINK@", &level],
                    );
                }
            });
        });
        inner.append(&row);
        inner.append(&switch_row("Mute output", muted, |on| {
            crate::cmd_spawn(
                "wpctl",
                &["set-mute", "@DEFAULT_AUDIO_SINK@", if on { "1" } else { "0" }],
            );
        }));
    }

    // Icon pack and accent tint, from Icons: the
    // same scan, the same apply, the same key.
    {
        let packs = super::icons::pack_choices();
        let current = super::icons::current_pack();
        let names: Vec<&str> = packs.iter().map(|(_, n)| n.as_str()).collect();
        let dd = DropDown::new(
            Some(StringList::new(&names)),
            Option::<gtk4::Expression>::None,
        );
        let sel = packs.iter().position(|(id, _)| *id == current).unwrap_or(0);
        dd.set_selected(sel as u32);
        dd.connect_selected_notify(move |d| {
            if let Some((id, _)) = packs.get(d.selected() as usize) {
                super::icons::apply_pack(id);
            }
        });
        inner.append(&dropdown_row("Icon pack", &dd));
        inner.append(&switch_row(
            "Accent tint",
            get_bool("icons_tint_accent", false),
            |on| {
                write_key("icons_tint_accent", serde_json::json!(on));
                crate::bar::refresh_app_icons();
            },
        ));
    }

    // 24-hour time, from Clock & Date: the key
    // the bar clock reads on every tick.
    inner.append(&switch_row(
        "24-hour time",
        get_bool("clock_24h", true),
        |on| write_key("clock_24h", serde_json::json!(on)),
    ));

    // Lock after, from Lock Screen: the idle
    // stage the shell's own idle thread reads.
    {
        let labels: Vec<&str> = LOCK_OPTS.iter().map(|(_, l)| *l).collect();
        let dd = DropDown::new(
            Some(StringList::new(&labels)),
            Option::<gtk4::Expression>::None,
        );
        let cur = get_secs("idle_lock", 300);
        let idx = LOCK_OPTS.iter().position(|(v, _)| *v == cur).unwrap_or(1);
        dd.set_selected(idx as u32);
        dd.connect_selected_notify(move |d| {
            if let Some((v, _)) = LOCK_OPTS.get(d.selected() as usize) {
                write_key("idle_lock", serde_json::json!(*v));
            }
        });
        inner.append(&dropdown_row("Lock after", &dd));
    }

    page.append(&card);
    page
}
