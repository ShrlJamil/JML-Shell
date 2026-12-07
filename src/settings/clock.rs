//! The Clock & Date settings page: the bar
//! clock's format switches, the calendar
//! popover's first weekday, and a read-only time
//! zone card. The bar and the popover read these
//! keys back from state on every tick, so a flip
//! here lands within a second with no restart and
//! no refresh call. The lock screen keeps its own
//! 12-hour switch on the Lock Screen page.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, DropDown, Label, Orientation, StringList, Switch};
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

fn get_bool(key: &str, default: bool) -> bool {
    std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get(key).and_then(|x| x.as_bool()))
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

/// One settings row: a label and a small note on
/// the left, a switch on the right, the switch
/// firing on every flip.
fn switch_row(
    label: &str,
    note: &str,
    initial: bool,
    on_change: impl Fn(bool) + 'static,
) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let texts = GtkBox::new(Orientation::Vertical, 2);
    texts.set_hexpand(true);
    texts.set_valign(gtk4::Align::Center);
    let lab = Label::new(Some(label));
    lab.set_halign(gtk4::Align::Start);
    texts.append(&lab);
    if !note.is_empty() {
        let n = Label::new(Some(note));
        n.add_css_class("set-note");
        n.set_halign(gtk4::Align::Start);
        n.set_wrap(true);
        texts.append(&n);
    }
    row.append(&texts);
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

/// A read-only row: a label on the left and its
/// value on the right.
fn value_row(label: &str, value: &str) -> (GtkBox, Label) {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let lab = Label::new(Some(label));
    lab.set_hexpand(true);
    lab.set_halign(gtk4::Align::Start);
    lab.set_valign(gtk4::Align::Center);
    row.append(&lab);
    let val = Label::new(Some(value));
    val.add_css_class("set-row-value");
    val.set_halign(gtk4::Align::End);
    val.set_valign(gtk4::Align::Center);
    row.append(&val);
    (row, val)
}

fn full_now() -> String {
    let now = glib::DateTime::now_local().expect("local time");
    now.format("%A, %-d %B %Y, %H:%M:%S")
        .expect("format now")
        .to_string()
}

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    // Time: the bar clock's format. The popover
    // clock follows the 24-hour switch too.
    let time_card = card();
    let inner = card_inner(&time_card);
    inner.append(&section_label("Time"));
    inner.append(&switch_row(
        "24-hour time",
        "Off shows the 12-hour clock with AM and PM",
        get_bool("clock_24h", true),
        |on| write_key("clock_24h", serde_json::json!(on)),
    ));
    inner.append(&switch_row(
        "Show seconds",
        "Add seconds to the bar clock",
        get_bool("clock_seconds", false),
        |on| write_key("clock_seconds", serde_json::json!(on)),
    ));
    inner.append(&switch_row(
        "Show date",
        "Show the date next to the bar clock",
        get_bool("clock_show_date", false),
        |on| write_key("clock_show_date", serde_json::json!(on)),
    ));
    page.append(&time_card);

    // Calendar: which weekday opens the popover
    // calendar's weeks.
    let cal_card = card();
    let inner = card_inner(&cal_card);
    inner.append(&section_label("Calendar"));
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let lab = Label::new(Some("First day of week"));
    lab.set_hexpand(true);
    lab.set_halign(gtk4::Align::Start);
    lab.set_valign(gtk4::Align::Center);
    row.append(&lab);
    let sunday = crate::bar::status::clock_prefs().week_sunday;
    let dd = DropDown::new(
        Some(StringList::new(&["Monday", "Sunday"])),
        Option::<gtk4::Expression>::None,
    );
    dd.add_css_class("set-dropdown");
    dd.set_selected(if sunday { 1 } else { 0 });
    dd.connect_selected_notify(move |d| {
        write_key(
            "clock_week_start",
            serde_json::json!(if d.selected() == 1 { "sunday" } else { "monday" }),
        );
    });
    row.append(&dd);
    inner.append(&row);
    page.append(&cal_card);

    // Time zone: read-only system facts. Changing
    // the zone is timedatectl's job, not the
    // shell's, so this card only reports it.
    let tz_card = card();
    let inner = card_inner(&tz_card);
    inner.append(&section_label("Time Zone"));
    let now = glib::DateTime::now_local().expect("local time");
    let (r, _) = value_row(
        "Time zone",
        &glib::TimeZone::local().identifier(),
    );
    inner.append(&r);
    let (r, _) = value_row(
        "UTC offset",
        &now.format("%Z (%z)").expect("format offset"),
    );
    inner.append(&r);
    let (r, current) = value_row("Current time", &full_now());
    inner.append(&r);
    // The current-time line ticks once a second,
    // but only while the page is actually on
    // screen.
    let weak = current.downgrade();
    glib::timeout_add_local(Duration::from_secs(1), move || {
        let Some(label) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if label.is_mapped() {
            label.set_text(&full_now());
        }
        glib::ControlFlow::Continue
    });
    page.append(&tz_card);

    page
}
