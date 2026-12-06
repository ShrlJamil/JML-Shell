//! The Bar settings page (draft, approved by Sahrul
//! 2026-12-05): bar mode (attached / float / island),
//! background transparency with an opacity slider,
//! bar height and task icon size sliders, per-widget
//! visibility switches, auto-hide while a window is
//! fullscreen, and a reset-to-defaults button. Every
//! control writes through crate::barcfg and applies
//! live via crate::bar::apply_bar_settings.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, DropDown, Label, Orientation, StringList, Switch};
use std::cell::Cell;
use std::rc::Rc;

use crate::barcfg::{self, BarCfg, BarMode, BarPos};
use crate::control_center::qs_scale::QsScale;

/// The position dropdown's order: index in this
/// array is the dropdown's selected index.
const POSITIONS: [BarPos; 4] = [BarPos::Bottom, BarPos::Top, BarPos::Left, BarPos::Right];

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

/// A compact toggle chip for the widget-visibility
/// grid: the label and a small switch inside a
/// sunken, rounded chip, two of which share a row,
/// so the six visibility toggles take three rows
/// instead of six.
fn chip_switch(label: &str, initial: bool, on_change: Rc<dyn Fn(bool)>) -> (GtkBox, Switch) {
    let chip = GtkBox::new(Orientation::Horizontal, 8);
    chip.add_css_class("set-chip");
    chip.set_size_request(-1, 40);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-row-value");
    lab.set_valign(gtk4::Align::Center);
    lab.set_margin_start(12);
    chip.append(&lab);
    chip.append(&spacer());
    let sw = Switch::new();
    sw.add_css_class("set-chip-switch");
    sw.set_valign(gtk4::Align::Center);
    sw.set_margin_end(10);
    sw.set_active(initial);
    sw.connect_active_notify(move |sw| on_change(sw.is_active()));
    chip.append(&sw);
    (chip, sw)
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
    scale.set_scroll_enabled(false);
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

/// One furniture block in the miniature bar: a
/// plain box painted by a .set-mini-* class.
fn furn(w: i32, h: i32, cls: &str, extra: Option<&str>) -> GtkBox {
    let b = GtkBox::new(Orientation::Horizontal, 0);
    b.add_css_class(cls);
    if let Some(e) = extra {
        b.add_css_class(e);
    }
    b.set_size_request(w, h);
    b.set_valign(gtk4::Align::Center);
    b
}

/// The miniature bar's three zones, laid out like
/// the real bar: the two-line workspace widget on
/// the left, the start button and app squares in
/// the centre, and the tray, Control Center pill
/// and two-line clock on the right.
fn mini_realbar(mode: BarMode) -> GtkBox {
    let bar = GtkBox::new(Orientation::Horizontal, 6);
    bar.add_css_class("set-mini-realbar");
    match mode {
        BarMode::Float => bar.add_css_class("float"),
        BarMode::Island => bar.add_css_class("island"),
        BarMode::Attached => {}
    }
    bar.set_size_request(-1, 22);
    // Left: Workspace N over the window title.
    let left = GtkBox::new(Orientation::Vertical, 2);
    left.set_margin_start(7);
    left.set_valign(gtk4::Align::Center);
    left.append(&furn(13, 4, "set-mini-line", None));
    left.append(&furn(19, 3, "set-mini-line", Some("dim")));
    bar.append(&left);
    bar.append(&spacer());
    // Centre: the start button's 2x2 grid, then apps.
    let centre = GtkBox::new(Orientation::Horizontal, 4);
    centre.set_valign(gtk4::Align::Center);
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(1);
    grid.set_column_spacing(1);
    grid.set_valign(gtk4::Align::Center);
    for r in 0..2 {
        for c in 0..2 {
            grid.attach(&furn(3, 3, "set-mini-line", None), c, r, 1, 1);
        }
    }
    centre.append(&grid);
    for i in 0..3 {
        centre.append(&furn(
            8,
            8,
            "set-mini-app",
            if i == 0 { Some("on") } else { None },
        ));
    }
    bar.append(&centre);
    bar.append(&spacer());
    // Right: tray square, the CC pill, and the
    // one-line clock (hour bright, minutes dim).
    let right = GtkBox::new(Orientation::Horizontal, 4);
    right.set_margin_end(7);
    right.set_valign(gtk4::Align::Center);
    right.append(&furn(5, 5, "set-mini-line", Some("dim")));
    right.append(&furn(15, 7, "set-mini-chip", None));
    let clock = GtkBox::new(Orientation::Horizontal, 3);
    clock.set_valign(gtk4::Align::Center);
    clock.append(&furn(11, 4, "set-mini-line", None));
    clock.append(&furn(11, 4, "set-mini-line", Some("dim")));
    right.append(&clock);
    bar.append(&right);
    bar
}

/// The stage is the screen in miniature: a sunken
/// area with the bar at its foot, placed the way
/// the mode really places it. Attached spans the
/// full width flush with square corners, Float
/// insets on every side with rounded corners, and
/// Island shrinks to a centred segment.
fn mini_stage(mode: BarMode) -> GtkBox {
    let stage = GtkBox::new(Orientation::Vertical, 0);
    stage.add_css_class("set-mini-stage");
    stage.set_size_request(-1, 68);
    let fill = GtkBox::new(Orientation::Vertical, 0);
    fill.set_vexpand(true);
    stage.append(&fill);
    let bar = mini_realbar(mode);
    match mode {
        BarMode::Attached => {}
        BarMode::Float => {
            bar.set_margin_start(6);
            bar.set_margin_end(6);
            bar.set_margin_bottom(6);
        }
        BarMode::Island => {
            bar.set_margin_start(34);
            bar.set_margin_end(34);
            bar.set_margin_bottom(5);
        }
    }
    stage.append(&bar);
    stage
}

/// One selectable bar-mode card: the miniature
/// screen above the mode's name. The chosen card
/// wears the accent ring (.set-mode-card-on).
fn mode_option_card(mode: BarMode, name: &str) -> Button {
    let btn = Button::new();
    btn.add_css_class("set-mode-card");
    btn.set_hexpand(true);
    let v = GtkBox::new(Orientation::Vertical, 10);
    v.append(&mini_stage(mode));
    let lab = Label::new(Some(name));
    lab.add_css_class("set-mode-name");
    lab.set_halign(gtk4::Align::Center);
    v.append(&lab);
    btn.set_child(Some(&v));
    btn
}

/// Everything the reset button needs to repaint: the
/// page's controls, refreshed from the stored config.
struct Ui {
    guard: Rc<Cell<bool>>,
    pos_dropdown: DropDown,
    mode_cards: Vec<(BarMode, Button)>,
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
    ui.pos_dropdown.set_selected(
        POSITIONS.iter().position(|p| *p == cfg.position).unwrap_or(0) as u32,
    );
    for (mode, btn) in &ui.mode_cards {
        if *mode == cfg.mode {
            btn.add_css_class("set-mode-card-on");
        } else {
            btn.remove_css_class("set-mode-card-on");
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

    // ---------- Position ----------
    // The section sits in the same raised card as
    // the page's other sections so it reads as one
    // piece with them, and the dropdown stretches
    // the card's full width.
    let pos_card = card();
    let pos_in = card_inner(&pos_card);
    pos_in.append(&section_label("Position"));
    let pos_model = StringList::new(&["Bottom", "Top", "Left", "Right"]);
    let pos_dropdown = DropDown::new(Some(pos_model), None::<gtk4::Expression>);
    pos_dropdown.add_css_class("set-dropdown");
    pos_dropdown.set_hexpand(true);
    pos_dropdown.set_selected(
        POSITIONS.iter().position(|p| *p == cfg.position).unwrap_or(0) as u32,
    );
    pos_dropdown.connect_selected_notify(move |dd| {
        if let Some(pos) = POSITIONS.get(dd.selected() as usize) {
            if barcfg::get().position != *pos {
                let pos = *pos;
                barcfg::update(|c| c.position = pos);
                crate::bar::apply_bar_settings();
            }
        }
    });
    pos_in.append(&pos_dropdown);
    page.append(&pos_card);

    // ---------- Mode ----------
    page.append(&section_label("Bar Mode"));
    let mode_row = GtkBox::new(Orientation::Horizontal, 10);
    let mode_cards: Vec<(BarMode, Button)> = vec![
        (BarMode::Attached, mode_option_card(BarMode::Attached, "Attached")),
        (BarMode::Float, mode_option_card(BarMode::Float, "Float")),
        (BarMode::Island, mode_option_card(BarMode::Island, "Island")),
    ];
    for (mode, btn) in &mode_cards {
        if *mode == cfg.mode {
            btn.add_css_class("set-mode-card-on");
        }
        mode_row.append(btn);
    }
    for (mode, btn) in &mode_cards {
        let all: Vec<Button> = mode_cards.iter().map(|(_, b)| b.clone()).collect();
        let mode = *mode;
        btn.connect_clicked(move |me| {
            for b in &all {
                b.remove_css_class("set-mode-card-on");
            }
            me.add_css_class("set-mode-card-on");
            barcfg::update(|c| c.mode = mode);
            crate::bar::apply_bar_settings();
        });
    }
    page.append(&mode_row);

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
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(8);
    grid.set_column_homogeneous(true);
    let mut widget_switches: Vec<Switch> = Vec::new();
    for (i, (label, initial, setter)) in toggles.into_iter().enumerate() {
        let (chip, sw) = chip_switch(
            label,
            initial,
            Rc::new(move |on| {
                barcfg::update(|c| setter(c, on));
                crate::bar::apply_bar_settings();
            }),
        );
        grid.attach(&chip, (i % 2) as i32, (i / 2) as i32, 1, 1);
        widget_switches.push(sw);
    }
    widgets_in.append(&grid);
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
        pos_dropdown,
        guard,
        mode_cards,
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
