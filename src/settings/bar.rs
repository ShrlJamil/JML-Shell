//! The Bar settings page (draft, approved by Sahrul
//! 2026-12-05): bar mode (attached / float / island),
//! background transparency with an opacity slider,
//! bar height and task icon size sliders, per-widget
//! visibility switches, auto-hide while a window is
//! fullscreen, and a reset-to-defaults button. Every
//! control writes through crate::barcfg and applies
//! live via crate::bar::apply_bar_settings.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, Orientation, Switch};
use std::cell::Cell;
use std::rc::Rc;

use crate::barcfg::{self, BarCfg, BarMode};
use crate::control_center::qs_scale::QsScale;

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

fn spacer() -> GtkBox {
    let s = GtkBox::new(Orientation::Horizontal, 0);
    s.set_hexpand(true);
    s
}

/// A label + switch row; returns the row and the
/// switch so the page can refresh it on reset.
fn switch_row(label: &str, initial: bool, on_change: Rc<dyn Fn(bool)>) -> (GtkBox, Switch) {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-row-value");
    lab.set_valign(gtk4::Align::Center);
    row.append(&lab);
    row.append(&spacer());
    let sw = Switch::new();
    sw.set_valign(gtk4::Align::Center);
    sw.set_active(initial);
    sw.connect_active_notify(move |sw| on_change(sw.is_active()));
    row.append(&sw);
    (row, sw)
}

/// A label + QsScale + value readout row. The scale
/// speaks percent; the readout maps percent to the
/// setting's units.
fn slider_row(
    label: &str,
    initial_pct: f64,
    readout: Rc<dyn Fn(f64) -> String>,
    on_live: Rc<dyn Fn(f64)>,
    on_commit: Rc<dyn Fn(f64)>,
) -> (GtkBox, QsScale, Label, Rc<dyn Fn(f64) -> String>) {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-row-value");
    lab.set_valign(gtk4::Align::Center);
    lab.set_size_request(110, -1);
    lab.set_xalign(0.0);
    row.append(&lab);
    let theme = crate::theme::load_theme();
    let scale = QsScale::new();
    scale.set_colors(theme.panel_surface, theme.active);
    scale.set_hexpand(true);
    scale.set_valign(gtk4::Align::Center);
    scale.set_value(initial_pct);
    row.append(&scale);
    let value = Label::new(Some(&readout(initial_pct)));
    value.add_css_class("set-row-value");
    value.set_size_request(52, -1);
    value.set_xalign(1.0);
    row.append(&value);
    // Connected after the initial set_value: QsScale
    // reports programmatic sets through the same hook
    // as user drags.
    //
    // Live updates run per change and must stay cheap
    // (a preview of the one visible property); the
    // commit (persist + full apply) lands once, when
    // the drag ends or the value settles. The old
    // shape ran the full persist-and-apply on every
    // motion tick — a state.json write plus a bar
    // rebuild dozens of times a second — which is
    // what made these sliders stutter.
    let genctr = Rc::new(Cell::new(0u32));
    {
        let value_c = value.clone();
        let readout_c = readout.clone();
        let genctr = genctr.clone();
        let on_commit = on_commit.clone();
        scale.connect_value_changed(move |s| {
            let pct = s.value();
            value_c.set_text(&readout_c(pct));
            on_live(pct);
            let g = genctr.get().wrapping_add(1);
            genctr.set(g);
            let genctr = genctr.clone();
            let on_commit = on_commit.clone();
            let s2 = s.clone();
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(220),
                move || {
                    if genctr.get() == g {
                        on_commit(s2.value());
                    }
                },
            );
        });
    }
    {
        let genctr = genctr.clone();
        scale.connect_drag_end(move |s| {
            genctr.set(genctr.get().wrapping_add(1));
            on_commit(s.value());
        });
    }
    (row, scale, value, readout)
}

fn seg_button(label: &str) -> Button {
    let btn = Button::with_label(label);
    btn.add_css_class("set-seg-btn");
    btn
}

/// Everything the reset button needs to repaint: the
/// page's controls, refreshed from the stored config.
struct Ui {
    guard: Rc<Cell<bool>>,
    mode_btns: Vec<(BarMode, Button)>,
    transparency_switch: Switch,
    opacity_scale: QsScale,
    opacity_value: Label,
    opacity_readout: Rc<dyn Fn(f64) -> String>,
    height_scale: QsScale,
    height_value: Label,
    height_readout: Rc<dyn Fn(f64) -> String>,
    icon_scale: QsScale,
    icon_value: Label,
    icon_readout: Rc<dyn Fn(f64) -> String>,
    widget_switches: Vec<Switch>,
    autohide_switch: Switch,
}

/// Repaint every control from a config. The programmatic
/// sets re-enter the change handlers, but they write
/// back the same values, so the refresh settles.
fn refresh(ui: &Ui, cfg: &BarCfg) {
    // The programmatic sets below re-enter the change
    // handlers; the guard keeps the opacity slider's
    // auto-enable from firing while the page repaints.
    ui.guard.set(true);
    for (mode, btn) in &ui.mode_btns {
        if *mode == cfg.mode {
            btn.add_css_class("set-seg-active");
        } else {
            btn.remove_css_class("set-seg-active");
        }
    }
    ui.transparency_switch.set_active(cfg.transparency);
    ui.opacity_scale.set_value(cfg.opacity as f64);
    ui.opacity_value
        .set_text(&(ui.opacity_readout)(cfg.opacity as f64));
    let height_pct = (cfg.height - 40) as f64 / 16.0 * 100.0;
    ui.height_scale.set_value(height_pct);
    ui.height_value
        .set_text(&(ui.height_readout)(height_pct));
    let icon_pct = (cfg.icon_size - 20) as f64 / 16.0 * 100.0;
    ui.icon_scale.set_value(icon_pct);
    ui.icon_value.set_text(&(ui.icon_readout)(icon_pct));
    let shows = [
        cfg.show_workspace,
        cfg.show_media,
        cfg.show_tray,
        cfg.show_mic,
        cfg.show_battery,
        cfg.show_clock,
    ];
    for (sw, on) in ui.widget_switches.iter().zip(shows) {
        sw.set_active(on);
    }
    ui.autohide_switch.set_active(cfg.autohide_fullscreen);
    ui.guard.set(false);
}

pub fn build() -> GtkBox {
    let cfg = barcfg::get();

    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    // ---------- Mode ----------
    let mode_card = card();
    let mode_in = card_inner(&mode_card);
    mode_in.append(&section_label("Bar Mode"));
    let seg = GtkBox::new(Orientation::Horizontal, 4);
    seg.add_css_class("set-seg");
    seg.set_halign(gtk4::Align::Start);
    let mode_btns: Vec<(BarMode, Button)> = vec![
        (BarMode::Attached, seg_button("Attached")),
        (BarMode::Float, seg_button("Float")),
        (BarMode::Island, seg_button("Island")),
    ];
    for (mode, btn) in &mode_btns {
        if *mode == cfg.mode {
            btn.add_css_class("set-seg-active");
        }
        seg.append(btn);
    }
    for (mode, btn) in &mode_btns {
        let all: Vec<Button> = mode_btns.iter().map(|(_, b)| b.clone()).collect();
        let mode = *mode;
        btn.connect_clicked(move |me| {
            for b in &all {
                b.remove_css_class("set-seg-active");
            }
            me.add_css_class("set-seg-active");
            barcfg::update(|c| c.mode = mode);
            crate::bar::apply_bar_settings();
        });
    }
    mode_in.append(&seg);
    page.append(&mode_card);

    // ---------- Transparency ----------
    let alpha_card = card();
    let alpha_in = card_inner(&alpha_card);
    alpha_in.append(&section_label("Transparency"));
    let (alpha_row, transparency_switch) = switch_row(
        "Enable transparency",
        cfg.transparency,
        Rc::new(|on| {
            barcfg::update(|c| c.transparency = on);
            crate::bar::apply_bar_settings();
        }),
    );
    alpha_in.append(&alpha_row);
    // The opacity slider is always draggable: it used
    // to be greyed out while transparency was off,
    // which read as a dead slider. The first drag now
    // switches transparency on instead.
    let guard = Rc::new(Cell::new(false));
    let (opacity_row, opacity_scale, opacity_value, opacity_readout) = slider_row(
        "Opacity",
        cfg.opacity as f64,
        Rc::new(|pct| format!("{}%", pct.round() as i32)),
        {
            let sw = transparency_switch.clone();
            let guard = guard.clone();
            Rc::new(move |pct| {
                barcfg::preview(|c| c.opacity = pct.round() as u8);
                crate::bar::refresh_bar_theme();
                if !guard.get() && !sw.is_active() {
                    sw.set_active(true);
                }
            })
        },
        Rc::new(|_pct| {
            barcfg::commit();
            crate::bar::apply_bar_settings();
        }),
    );
    alpha_in.append(&opacity_row);
    page.append(&alpha_card);

    // ---------- Size ----------
    let size_card = card();
    let size_in = card_inner(&size_card);
    size_in.append(&section_label("Size"));
    let (height_row, height_scale, height_value, height_readout) = slider_row(
        "Bar height",
        (cfg.height - 40) as f64 / 16.0 * 100.0,
        Rc::new(|pct| format!("{} px", 40 + (pct / 100.0 * 16.0).round() as i32)),
        Rc::new(|pct| {
            barcfg::preview(|c| c.height = 40 + (pct / 100.0 * 16.0).round() as i32);
            crate::bar::preview_bar_height();
        }),
        Rc::new(|_pct| {
            barcfg::commit();
            crate::bar::apply_bar_settings();
        }),
    );
    size_in.append(&height_row);
    let (icon_row, icon_scale, icon_value, icon_readout) = slider_row(
        "Icon size",
        (cfg.icon_size - 20) as f64 / 16.0 * 100.0,
        Rc::new(|pct| format!("{} px", 20 + (pct / 100.0 * 16.0).round() as i32)),
        Rc::new(|pct| {
            barcfg::preview(|c| c.icon_size = 20 + (pct / 100.0 * 16.0).round() as i32);
            crate::bar::preview_bar_icons();
        }),
        Rc::new(|_pct| {
            barcfg::commit();
            crate::bar::apply_bar_settings();
        }),
    );
    size_in.append(&icon_row);
    page.append(&size_card);

    // ---------- Widgets ----------
    let widgets_card = card();
    let widgets_in = card_inner(&widgets_card);
    widgets_in.append(&section_label("Show on the bar"));
    let toggles: [(&str, bool, Rc<dyn Fn(&mut BarCfg, bool)>); 6] = [
        ("Workspace widget", cfg.show_workspace, Rc::new(|c, on| c.show_workspace = on)),
        ("Media chip", cfg.show_media, Rc::new(|c, on| c.show_media = on)),
        ("Tray", cfg.show_tray, Rc::new(|c, on| c.show_tray = on)),
        ("Microphone", cfg.show_mic, Rc::new(|c, on| c.show_mic = on)),
        ("Battery", cfg.show_battery, Rc::new(|c, on| c.show_battery = on)),
        ("Clock", cfg.show_clock, Rc::new(|c, on| c.show_clock = on)),
    ];
    let mut widget_switches: Vec<Switch> = Vec::new();
    for (label, initial, setter) in toggles {
        let (row, sw) = switch_row(
            label,
            initial,
            Rc::new(move |on| {
                barcfg::update(|c| setter(c, on));
                crate::bar::apply_bar_settings();
            }),
        );
        widgets_in.append(&row);
        widget_switches.push(sw);
    }
    page.append(&widgets_card);

    // ---------- Behaviour ----------
    let behaviour_card = card();
    let behaviour_in = card_inner(&behaviour_card);
    behaviour_in.append(&section_label("Behaviour"));
    let (autohide_row, autohide_switch) = switch_row(
        "Hide while a window is fullscreen",
        cfg.autohide_fullscreen,
        Rc::new(|on| {
            barcfg::update(|c| c.autohide_fullscreen = on);
            crate::bar::apply_bar_settings();
        }),
    );
    behaviour_in.append(&autohide_row);
    page.append(&behaviour_card);

    // ---------- Reset ----------
    let ui = Rc::new(Ui {
        guard,
        mode_btns,
        transparency_switch,
        opacity_scale,
        opacity_value,
        opacity_readout,
        height_scale,
        height_value,
        height_readout,
        icon_scale,
        icon_value,
        icon_readout,
        widget_switches,
        autohide_switch,
    });
    let reset_card = card();
    let reset_in = card_inner(&reset_card);
    reset_in.append(&section_label("Reset"));
    let reset_row = GtkBox::new(Orientation::Horizontal, 10);
    let reset_btn = Button::with_label("Reset to defaults");
    reset_btn.add_css_class("set-browse");
    {
        let ui = ui.clone();
        reset_btn.connect_clicked(move |_| {
            barcfg::update(|c| *c = BarCfg::default());
            crate::bar::apply_bar_settings();
            refresh(&ui, &barcfg::get());
        });
    }
    reset_row.append(&reset_btn);
    let reset_note = Label::new(Some("Restore every setting on this page"));
    reset_note.add_css_class("set-card-sub");
    reset_note.set_valign(gtk4::Align::Center);
    reset_row.append(&reset_note);
    reset_in.append(&reset_row);
    page.append(&reset_card);

    let tail = GtkBox::new(Orientation::Vertical, 0);
    tail.set_vexpand(true);
    page.append(&tail);

    page
}
