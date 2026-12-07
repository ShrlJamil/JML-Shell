//! The Lock Screen settings page: the idle stage
//! timeouts the shell's own idle daemon reads
//! (idle_dim, idle_lock, idle_suspend in state.json),
//! the lock-before-sleep switch the logind watcher
//! honours, a lock-now button, and the lockscreen's
//! own appearance preferences (wallpaper dim, avatar
//! and power button visibility, clock format), which
//! the lock process reads from the same state file
//! when it starts, so every change lands at the next
//! lock with nothing to restart.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, DropDown, Label, Orientation, StringList, Switch};
use std::cell::Cell;
use std::rc::Rc;

use crate::control_center::qs_scale::QsScale;

const DIM_OPTS: &[(u64, &str)] = &[
    (0, "Never"),
    (60, "1 minute"),
    (150, "2 minutes 30 seconds"),
    (300, "5 minutes"),
    (600, "10 minutes"),
];
const LOCK_OPTS: &[(u64, &str)] = &[
    (0, "Never"),
    (300, "5 minutes"),
    (600, "10 minutes"),
    (900, "15 minutes"),
    (1800, "30 minutes"),
];
const SUSPEND_OPTS: &[(u64, &str)] = &[
    (0, "Never"),
    (600, "10 minutes"),
    (1200, "20 minutes"),
    (1800, "30 minutes"),
    (3600, "1 hour"),
];

fn read_state() -> serde_json::Value {
    std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::json!({}))
}

fn write_key(key: &str, value: serde_json::Value) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut state = read_state();
    state[key] = value;
    let _ = std::fs::write(path, state.to_string());
}

fn get_secs(key: &str, default: u64) -> u64 {
    read_state()[key].as_u64().unwrap_or(default)
}

fn get_bool(key: &str, default: bool) -> bool {
    read_state()[key].as_bool().unwrap_or(default)
}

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

/// A label + QsScale + value readout row, the Bar
/// page's shape: live changes only move the readout,
/// the commit lands once when the value settles or
/// the drag ends.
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
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(220), move || {
                if genctr.get() == g {
                    on_commit(s2.value());
                }
            });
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

/// A label + duration dropdown row; the chosen seconds
/// land in state.json under the given key, where the
/// idle thread picks them up within a few seconds.
fn dropdown_row(label: &str, options: &[(u64, &str)], current: u64, key: &'static str) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-row-value");
    lab.set_valign(gtk4::Align::Center);
    lab.set_size_request(130, -1);
    lab.set_xalign(0.0);
    row.append(&lab);
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    let model = StringList::new(&labels);
    let dd = DropDown::new(Some(model), None::<gtk4::Expression>);
    dd.add_css_class("set-dropdown");
    dd.set_hexpand(true);
    dd.set_valign(gtk4::Align::Center);
    let idx = options.iter().position(|(v, _)| *v == current).unwrap_or(0);
    dd.set_selected(idx as u32);
    let opts: Vec<u64> = options.iter().map(|(v, _)| *v).collect();
    dd.connect_selected_notify(move |dd| {
        if let Some(v) = opts.get(dd.selected() as usize) {
            write_key(key, serde_json::json!(*v));
        }
    });
    row.append(&dd);
    row
}

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    // ---------- Idle ----------
    let idle_card = card();
    let idle_in = card_inner(&idle_card);
    idle_in.append(&section_label("Idle"));
    idle_in.append(&dropdown_row(
        "Dim screen",
        DIM_OPTS,
        get_secs("idle_dim", 150),
        "idle_dim",
    ));
    idle_in.append(&dropdown_row(
        "Lock",
        LOCK_OPTS,
        get_secs("idle_lock", 300),
        "idle_lock",
    ));
    idle_in.append(&dropdown_row(
        "Suspend",
        SUSPEND_OPTS,
        get_secs("idle_suspend", 600),
        "idle_suspend",
    ));
    page.append(&idle_card);

    // ---------- Locking ----------
    let lock_card = card();
    let lock_in = card_inner(&lock_card);
    lock_in.append(&section_label("Locking"));
    let (sleep_row, _) = switch_row(
        "Lock before sleep",
        get_bool("lock_before_sleep", true),
        Rc::new(|on| write_key("lock_before_sleep", serde_json::json!(on))),
    );
    lock_in.append(&sleep_row);
    let now_row = GtkBox::new(Orientation::Horizontal, 10);
    let now_btn = Button::with_label("Lock now");
    now_btn.add_css_class("set-browse");
    now_btn.connect_clicked(|_| crate::lock::spawn_lock());
    now_row.append(&now_btn);
    let now_note = Label::new(Some("Try the lock screen right away"));
    now_note.add_css_class("set-card-sub");
    now_note.set_valign(gtk4::Align::Center);
    now_row.append(&now_note);
    lock_in.append(&now_row);
    page.append(&lock_card);

    // ---------- Appearance ----------
    let app_card = card();
    let app_in = card_inner(&app_card);
    app_in.append(&section_label("Appearance"));
    let (dim_row, _, _, _) = slider_row(
        "Wallpaper dim",
        get_secs("lock_dim", 52) as f64,
        Rc::new(|pct| format!("{}%", pct.round() as i32)),
        Rc::new(|_| {}),
        Rc::new(|pct| write_key("lock_dim", serde_json::json!(pct.round() as u64))),
    );
    app_in.append(&dim_row);
    let (avatar_row, _) = switch_row(
        "Show avatar",
        get_bool("lock_show_avatar", true),
        Rc::new(|on| write_key("lock_show_avatar", serde_json::json!(on))),
    );
    app_in.append(&avatar_row);
    let (power_row, _) = switch_row(
        "Show power buttons",
        get_bool("lock_show_power", true),
        Rc::new(|on| write_key("lock_show_power", serde_json::json!(on))),
    );
    app_in.append(&power_row);
    let (h12_row, _) = switch_row(
        "12-hour clock",
        get_bool("lock_12h", false),
        Rc::new(|on| write_key("lock_12h", serde_json::json!(on))),
    );
    app_in.append(&h12_row);
    page.append(&app_card);

    page
}
