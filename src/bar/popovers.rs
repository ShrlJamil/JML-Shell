//! Bar popovers for the battery and the clock: small
//! cards in card-sized windows at the bottom right,
//! the tray flyout's pattern (key-focus loss and
//! Escape close, focus grabbed on show). Both are
//! built on first use and kept; refreshes only run
//! while a popover is visible, so a closed popover
//! costs nothing.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, Grid, Image, Label,
    Orientation, ProgressBar,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

thread_local! {
    static STATE: RefCell<Option<Rc<Popovers>>> = const { RefCell::new(None) };
}

struct Popovers {
    battery_window: ApplicationWindow,
    battery_anim: Rc<crate::anim::PanelAnim>,
    battery_pose: crate::anim::PoseWidget,
    battery_backdrop: GtkBox,
    battery_spacer: GtkBox,
    battery: Rc<BatteryUi>,
    battery_gen: Cell<u32>,
    /// The battery card's centred seat, frozen per
    /// bar layout: the layout key (bar position and
    /// monitor geometry) and the margin it earned.
    /// See center_battery.
    battery_seat: Cell<Option<((u8, u8, (i32, i32, i32, i32), i32, i32), i32)>>,
    clock_window: ApplicationWindow,
    clock_anim: Rc<crate::anim::PanelAnim>,
    clock_pose: crate::anim::PoseWidget,
    clock_backdrop: GtkBox,
    clock_spacer: GtkBox,
    clock: Rc<ClockUi>,
    clock_gen: Cell<u32>,
    /// The clock card's centred seat, frozen per
    /// bar layout like the battery's. See
    /// center_clock.
    clock_seat: Cell<Option<((u8, u8, (i32, i32, i32, i32), i32, i32), i32)>>,
}

struct BatteryUi {
    pct: Label,
    status: Label,
    bar: ProgressBar,
    time_label: Label,
    time_value: Label,
    power_value: Label,
    health_value: Label,
    maxcap_value: Label,
    design_value: Label,
}

struct ClockUi {
    time: Label,
    date: Label,
    title: Label,
    grid: Grid,
    shown: Cell<(i32, i32)>,
    day_seen: Cell<(i32, i32, i32)>,
}

// ---------- window factory ----------

/// A fullscreen transparent backdrop window with one
/// card in the bottom-right corner, exactly the tray
/// flyout's behaviour. Returns the window and the
/// card to fill.
fn popover_window(
    app: &Application,
    namespace: &str,
) -> (
    ApplicationWindow,
    GtkBox,
    GtkBox,
    GtkBox,
    crate::anim::PoseWidget,
    Rc<RefCell<Option<Rc<dyn Fn()>>>>,
) {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some(namespace));
    window.set_layer(Layer::Top);
    // The window hugs the card: a fullscreen surface
    // costs a full-output frame per animation tick,
    // which pushed the big panels' animations into
    // half rate. place_popover re-seats the anchors
    // when the bar moves; these are the bottom bar's.
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::OnDemand);
    let backdrop = GtkBox::new(Orientation::Vertical, 0);
    let spacer = GtkBox::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    backdrop.append(&spacer);
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("pop-card");
    // The open/close pose wraps the card (see
    // crate::anim); alignment and margins live on the
    // wrapper, the card fills it.
    let pose = crate::anim::PoseWidget::new(&card);
    pose.set_halign(gtk4::Align::End);
    pose.set_margin_end(12);
    pose.set_margin_bottom(10);
    backdrop.append(&pose);
    window.set_child(Some(&backdrop));
    // The animated hide is registered by build() once
    // the animator exists; until then (and if it never
    // is) the handlers fall back to a plain hide.
    let hide_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let hide: Rc<dyn Fn()> = {
        let win = window.clone();
        let slot = hide_slot.clone();
        Rc::new(move || {
            if let Some(h) = slot.borrow().as_ref() {
                h();
            } else {
                win.set_visible(false);
            }
        })
    };
    {
        let hide = hide.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                hide();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
    {
        let win = window.clone();
        window.connect_notify_local(Some("visible"), move |_, _| {
            if win.is_visible() {
                win.grab_focus();
            }
        });
    }
    {
        // No backdrop is left to catch outside presses;
        // the popover closes when it loses key focus,
        // which is what a press anywhere else causes.
        // (Focus is grabbed on show, above.) The loss is
        // judged a moment later, not on the spot: a
        // rebuild under the click (the calendar's month
        // switch) can drop focus for a frame, and a child
        // popover holds it while it is up; neither is an
        // outside press.
        let hide = hide.clone();
        window.connect_notify_local(Some("is-active"), move |win, _| {
            if !win.is_active() {
                let win = win.clone();
                let hide = hide.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(250),
                    move || {
                        if !win.is_active() && !crate::panels::popover_open(&win) {
                            hide();
                        }
                    },
                );
            }
        });
    }
    window.set_visible(false);
    (window, card, backdrop, spacer, pose, hide_slot)
}

/// Seat a popover card against the bar, wherever
/// the bar currently stands: the end-zone cards
/// (battery, clock) hug the corner their widgets
/// live in, flipping with the bar's edge, and the
/// pop grows out of that corner.
fn place_popover(
    window: &ApplicationWindow,
    backdrop: &GtkBox,
    spacer: &GtkBox,
    pose: &crate::anim::PoseWidget,
) {
    use crate::barcfg::BarPos as P;
    match crate::barcfg::get().position {
        P::Top => {
            window.set_anchor(Edge::Right, true);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Bottom, false);
            window.set_anchor(Edge::Left, false);
        }
        P::Left => {
            window.set_anchor(Edge::Left, true);
            window.set_anchor(Edge::Bottom, true);
            window.set_anchor(Edge::Right, false);
            window.set_anchor(Edge::Top, false);
        }
        _ => {
            window.set_anchor(Edge::Right, true);
            window.set_anchor(Edge::Bottom, true);
            window.set_anchor(Edge::Top, false);
            window.set_anchor(Edge::Left, false);
        }
    }
    match crate::barcfg::get().position {
        P::Top => backdrop.reorder_child_after(spacer, Some(pose)),
        _ => backdrop.reorder_child_after(pose, Some(spacer)),
    }
    let (halign, ms, me, mt, mb, ax, ay) = match crate::barcfg::get().position {
        P::Bottom => (gtk4::Align::End, 0, 12, 0, 10, 0.85, 1.0),
        P::Top => (gtk4::Align::End, 0, 12, 10, 0, 0.85, 0.0),
        P::Left => (gtk4::Align::Start, 12, 0, 0, 10, 0.0, 0.85),
        P::Right => (gtk4::Align::End, 0, 12, 0, 10, 1.0, 0.85),
    };
    pose.set_halign(halign);
    pose.set_margin_start(ms);
    pose.set_margin_end(me);
    pose.set_margin_top(mt);
    pose.set_margin_bottom(mb);
    pose.set_anchor(ax, ay);
}

/// Centre the battery card on its bar button,
/// along the bar's axis. The seat is worked out
/// once per bar layout and then kept frozen: the
/// button's live spot wanders as the pill's
/// indicators come and go, so a seat recomputed
/// from it at every open lands in a different
/// place each time (the reason centring was
/// dropped once before). Frozen, the card sits
/// centred on the button as it rests in the
/// settled cluster and never moves between
/// clicks; a bar move or a monitor change is a
/// new layout and earns one recompute.
fn center_battery(pops: &Popovers, button: &Button) {
    let pos = crate::barcfg::get().position;
    let Some(monitor) = pops.battery_window.monitor() else {
        return;
    };
    let geo = monitor.geometry();
    let Some(key) = seat_key(button, pos, &geo) else {
        return;
    };
    if let Some((k, margin)) = pops.battery_seat.get() {
        if k == key {
            apply_battery_seat(pops, pos, margin);
            return;
        }
    }
    let Some(margin) = seat_margin(
        &pops.battery_window,
        &pops.battery_pose,
        button,
        &geo,
        pos,
    ) else {
        return;
    };
    pops.battery_seat.set(Some((key, margin)));
    apply_battery_seat(pops, pos, margin);
}

/// The layout key a frozen seat belongs to: the
/// bar's position, the monitor's geometry, and
/// the bar window's own offset and size along the
/// bar's axis. The offset and size ride along
/// because the bar's frame inside its monitor is
/// part of the layout: a spanning bar starts at
/// the output's edge, a floating one is inset by
/// its margins, and an island is centred at
/// whatever width its content gives it, so the
/// same button can rest at a different
/// monitor-relative spot in each mode, and a seat
/// frozen under one frame must not be reused
/// under another.
fn seat_key(
    button: &Button,
    pos: crate::barcfg::BarPos,
    geo: &gtk4::gdk::Rectangle,
) -> Option<(u8, u8, (i32, i32, i32, i32), i32, i32)> {
    use crate::barcfg::BarPos as P;
    let root = button.root()?;
    let bar = root.downcast_ref::<ApplicationWindow>()?;
    let (off, dim) = match pos {
        P::Bottom | P::Top => {
            (crate::panels::bar_axis_offset(bar, geo, true), bar.width())
        }
        P::Left | P::Right => {
            (crate::panels::bar_axis_offset(bar, geo, false), bar.height())
        }
    };
    if dim <= 0 {
        return None;
    }
    Some((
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
    ))
}

/// The margin that centres a popover card on its
/// bar button, in the monitor's frame: the
/// button's centre inside the bar window, shifted
/// by the bar window's own offset on the output,
/// with the result clamped to the output's edges,
/// so a button resting too close to a corner
/// seats its card against that wall instead of
/// centring it off screen.
fn seat_margin(
    window: &ApplicationWindow,
    pose: &crate::anim::PoseWidget,
    button: &Button,
    geo: &gtk4::gdk::Rectangle,
    pos: crate::barcfg::BarPos,
) -> Option<i32> {
    use crate::barcfg::BarPos as P;
    let root = button.root()?;
    let bar = root.downcast_ref::<ApplicationWindow>()?;
    let bounds = button.compute_bounds(&root)?;
    match pos {
        P::Bottom | P::Top => {
            let cx = crate::panels::bar_axis_offset(bar, geo, true)
                + (bounds.x() + bounds.width() / 2.0).round() as i32;
            let (_, nat, _, _) = window.measure(Orientation::Horizontal, -1);
            let content = nat - pose.margin_end();
            Some(
                ((geo.width() - cx) - content / 2)
                    .clamp(8, (geo.width() - content - 8).max(8)),
            )
        }
        P::Left | P::Right => {
            let cy = crate::panels::bar_axis_offset(bar, geo, false)
                + (bounds.y() + bounds.height() / 2.0).round() as i32;
            let (_, nat, _, _) = window.measure(Orientation::Vertical, -1);
            let content = nat - pose.margin_bottom();
            Some(
                ((geo.height() - cy) - content / 2)
                    .clamp(8, (geo.height() - content - 8).max(8)),
            )
        }
    }
}

/// Centre the clock card on its bar button, on
/// the same frozen seat as the battery's: the
/// clock used to hug the corner like the end-zone
/// card it is, which left its middle well off the
/// button's whenever the bar did not span the
/// output.
fn center_clock(pops: &Popovers, button: &Button) {
    let pos = crate::barcfg::get().position;
    let Some(monitor) = pops.clock_window.monitor() else {
        return;
    };
    let geo = monitor.geometry();
    let Some(key) = seat_key(button, pos, &geo) else {
        return;
    };
    if let Some((k, margin)) = pops.clock_seat.get() {
        if k == key {
            apply_clock_seat(pops, pos, margin);
            return;
        }
    }
    let Some(margin) = seat_margin(
        &pops.clock_window,
        &pops.clock_pose,
        button,
        &geo,
        pos,
    ) else {
        return;
    };
    pops.clock_seat.set(Some((key, margin)));
    apply_clock_seat(pops, pos, margin);
}

/// Put the clock's frozen seat in place, the same
/// shape as the battery's.
fn apply_clock_seat(pops: &Popovers, pos: crate::barcfg::BarPos, margin: i32) {
    use crate::barcfg::BarPos as P;
    match pos {
        P::Bottom => {
            pops.clock_pose.set_margin_end(margin);
            pops.clock_pose.set_anchor(0.5, 1.0);
        }
        P::Top => {
            pops.clock_pose.set_margin_end(margin);
            pops.clock_pose.set_anchor(0.5, 0.0);
        }
        P::Left => {
            pops.clock_pose.set_margin_bottom(margin);
            pops.clock_pose.set_anchor(0.0, 0.5);
        }
        P::Right => {
            pops.clock_pose.set_margin_bottom(margin);
            pops.clock_pose.set_anchor(1.0, 0.5);
        }
    }
}

/// Put the frozen seat in place: the margin on
/// the bar's axis, and the pose growing from the
/// card's centre on that axis instead of from
/// the corner it used to hug.
fn apply_battery_seat(pops: &Popovers, pos: crate::barcfg::BarPos, margin: i32) {
    use crate::barcfg::BarPos as P;
    match pos {
        P::Bottom => {
            pops.battery_pose.set_margin_end(margin);
            pops.battery_pose.set_anchor(0.5, 1.0);
        }
        P::Top => {
            pops.battery_pose.set_margin_end(margin);
            pops.battery_pose.set_anchor(0.5, 0.0);
        }
        P::Left => {
            pops.battery_pose.set_margin_bottom(margin);
            pops.battery_pose.set_anchor(0.0, 0.5);
        }
        P::Right => {
            pops.battery_pose.set_margin_bottom(margin);
            pops.battery_pose.set_anchor(1.0, 0.5);
        }
    }
}

fn state(app: &Application) -> Rc<Popovers> {
    STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(pops) = slot.as_ref() {
            return pops.clone();
        }
        let pops = Rc::new(build(app));
        crate::panels::register("popovers", {
            let battery = pops.battery_anim.clone();
            let clock = pops.clock_anim.clone();
            Rc::new(move || {
                battery.hide();
                clock.hide();
            })
        });
        crate::panels::track_window("popovers", &pops.battery_window);
        crate::panels::track_window("popovers", &pops.clock_window);
        *slot = Some(pops.clone());
        pops
    })
}

fn build(app: &Application) -> Popovers {
    let (battery_window, battery_card, battery_backdrop, battery_spacer, battery_pose, battery_slot) =
        popover_window(app, "jml-shell-battery-popover");
    let battery = build_battery(&battery_card);
    let (clock_window, clock_card, clock_backdrop, clock_spacer, clock_pose, clock_slot) =
        popover_window(app, "jml-shell-clock-popover");
    // Both cards hug the right edge at a fixed margin,
    // so both pop from near their bottom-right, like
    // their widgets.
    battery_pose.set_anchor(0.85, 1.0);
    clock_pose.set_anchor(0.85, 1.0);
    let clock = build_clock(&clock_card);
    let battery_anim = crate::anim::PanelAnim::new(battery_window.clone(), {
        let pose = battery_pose.clone();
        move |e| pose.set_anim(e)
    });
    let clock_anim = crate::anim::PanelAnim::new(clock_window.clone(), {
        let pose = clock_pose.clone();
        move |e| pose.set_anim(e)
    });
    *battery_slot.borrow_mut() = Some({
        let anim = battery_anim.clone();
        Rc::new(move || anim.hide()) as Rc<dyn Fn()>
    });
    *clock_slot.borrow_mut() = Some({
        let anim = clock_anim.clone();
        Rc::new(move || anim.hide()) as Rc<dyn Fn()>
    });
    Popovers {
        battery_window,
        battery_anim,
        battery_pose,
        battery_backdrop,
        battery_spacer,
        battery,
        battery_gen: Cell::new(0),
        battery_seat: Cell::new(None),
        clock_window,
        clock_anim,
        clock_pose,
        clock_backdrop,
        clock_spacer,
        clock,
        clock_gen: Cell::new(0),
        clock_seat: Cell::new(None),
    }
}

// ---------- battery ----------

struct BatteryInfo {
    percent: i32,
    status: String,
    energy_now: f64,
    energy_full: f64,
    energy_full_design: f64,
    power_now: f64,
}

fn read_battery_info() -> Option<BatteryInfo> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let mut dir: Option<PathBuf> = None;
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("BAT") {
            dir = Some(entry.path());
            break;
        }
    }
    let dir = dir?;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let num = |name: &str| read(name)?.trim().parse::<f64>().ok();
    Some(BatteryInfo {
        percent: read("capacity")?.trim().parse().ok()?,
        status: read("status").unwrap_or_default().trim().to_string(),
        energy_now: num("energy_now").unwrap_or(0.0) / 1e6,
        energy_full: num("energy_full").unwrap_or(0.0) / 1e6,
        energy_full_design: num("energy_full_design").unwrap_or(0.0) / 1e6,
        power_now: num("power_now").unwrap_or(0.0) / 1e6,
    })
}

fn hours_text(hours: f64) -> String {
    if !hours.is_finite() || hours <= 0.0 {
        return "—".to_string();
    }
    let total_min = (hours * 60.0).round() as i64;
    let (h, m) = (total_min / 60, total_min % 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else {
        format!("{m} min")
    }
}

fn detail_row(label_text: &str) -> (GtkBox, Label, Label) {
    let row = GtkBox::new(Orientation::Horizontal, 0);
    let label = Label::new(Some(label_text));
    label.add_css_class("pop-row-label");
    label.set_halign(gtk4::Align::Start);
    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let value = Label::new(None);
    value.add_css_class("pop-row-value");
    value.set_halign(gtk4::Align::End);
    row.append(&label);
    row.append(&spacer);
    row.append(&value);
    (row, label, value)
}

fn build_battery(card: &GtkBox) -> Rc<BatteryUi> {
    let inner = GtkBox::new(Orientation::Vertical, 10);
    inner.set_size_request(264, -1);
    let head = GtkBox::new(Orientation::Horizontal, 10);
    let pct = Label::new(None);
    pct.add_css_class("pop-big");
    pct.set_valign(gtk4::Align::Center);
    let status = Label::new(None);
    status.add_css_class("pop-status");
    status.set_valign(gtk4::Align::Center);
    head.append(&pct);
    head.append(&status);
    inner.append(&head);
    let bar = ProgressBar::new();
    bar.add_css_class("pop-bar");
    inner.append(&bar);
    let (time_row, time_label, time_value) = detail_row("Time remaining");
    inner.append(&time_row);
    let (power_row, _, power_value) = detail_row("Power draw");
    inner.append(&power_row);
    let (health_row, _, health_value) = detail_row("Battery health");
    inner.append(&health_row);
    let (maxcap_row, _, maxcap_value) = detail_row("Max capacity");
    inner.append(&maxcap_row);
    let (design_row, _, design_value) = detail_row("Design capacity");
    inner.append(&design_row);
    card.append(&inner);
    Rc::new(BatteryUi {
        pct,
        status,
        bar,
        time_label,
        time_value,
        power_value,
        health_value,
        maxcap_value,
        design_value,
    })
}

fn refresh_battery(ui: &BatteryUi) {
    let Some(info) = read_battery_info() else {
        return;
    };
    ui.pct.set_text(&format!("{}%", info.percent));
    ui.status.set_text(&info.status);
    ui.bar.set_fraction((info.percent as f64 / 100.0).clamp(0.0, 1.0));
    match info.status.as_str() {
        "Charging" => {
            ui.time_label.set_text("Time to full");
            ui.time_value.set_text(&hours_text(
                (info.energy_full - info.energy_now) / info.power_now,
            ));
        }
        "Discharging" => {
            ui.time_label.set_text("Time remaining");
            ui.time_value
                .set_text(&hours_text(info.energy_now / info.power_now));
        }
        _ => {
            ui.time_label.set_text("Time remaining");
            ui.time_value.set_text("—");
        }
    }
    let power_text = if info.power_now >= 0.05 {
        format!("{:.1} W", info.power_now)
    } else {
        "—".to_string()
    };
    ui.power_value.set_text(&power_text);
    let health_text = if info.energy_full_design > 0.0 {
        format!(
            "{:.0}%",
            info.energy_full / info.energy_full_design * 100.0
        )
    } else {
        "—".to_string()
    };
    ui.health_value.set_text(&health_text);
    let maxcap_text = if info.energy_full > 0.0 {
        format!("{:.1} Wh", info.energy_full)
    } else {
        "—".to_string()
    };
    ui.maxcap_value.set_text(&maxcap_text);
    let design_text = if info.energy_full_design > 0.0 {
        format!("{:.1} Wh", info.energy_full_design)
    } else {
        "—".to_string()
    };
    ui.design_value.set_text(&design_text);
}

pub fn toggle_battery(app: &Application, button: &Button) {
    let pops = state(app);
    if pops.battery_anim.is_open() {
        pops.battery_anim.hide();
        return;
    }
    pops.clock_anim.hide();
    crate::panels::close_others("popovers");
    refresh_battery(&pops.battery);
    place_popover(
        &pops.battery_window,
        &pops.battery_backdrop,
        &pops.battery_spacer,
        &pops.battery_pose,
    );
    center_battery(&pops, button);
    pops.battery_anim.show();
    let generation = pops.battery_gen.get() + 1;
    pops.battery_gen.set(generation);
    let win = pops.battery_window.downgrade();
    let ui = pops.battery.clone();
    let pops_tick = pops.clone();
    glib::timeout_add_seconds_local(10, move || {
        let Some(win) = win.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if !win.is_visible() || pops_tick.battery_gen.get() != generation {
            return glib::ControlFlow::Break;
        }
        refresh_battery(&ui);
        glib::ControlFlow::Continue
    });
}

// ---------- clock & calendar ----------

const WEEKDAYS_FULL: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS_FULL: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn build_clock(card: &GtkBox) -> Rc<ClockUi> {
    let inner = GtkBox::new(Orientation::Vertical, 8);
    inner.set_size_request(264, -1);
    let time = Label::new(None);
    time.add_css_class("pop-big");
    time.set_halign(gtk4::Align::Start);
    let date = Label::new(None);
    date.add_css_class("pop-date");
    date.set_halign(gtk4::Align::Start);
    inner.append(&time);
    inner.append(&date);

    let nav = GtkBox::new(Orientation::Horizontal, 6);
    nav.set_margin_top(6);
    let prev = Button::new();
    prev.add_css_class("qs-iconbtn");
    prev.set_size_request(26, 26);
    let prev_img = crate::control_center::glyph_image(
        "left-arrow",
        crate::theme::load_theme().icon,
        14,
    );
    crate::control_center::register_dynamic_icon(&prev_img, "left-arrow");
    prev.set_child(Some(&prev_img));
    let title = Label::new(None);
    title.add_css_class("pop-cal-title");
    title.set_hexpand(true);
    let next = Button::new();
    next.add_css_class("qs-iconbtn");
    next.set_size_request(26, 26);
    let next_img = crate::control_center::glyph_image(
        "right-arrow",
        crate::theme::load_theme().icon,
        14,
    );
    crate::control_center::register_dynamic_icon(&next_img, "right-arrow");
    next.set_child(Some(&next_img));
    nav.append(&prev);
    nav.append(&title);
    nav.append(&next);
    inner.append(&nav);

    let grid = Grid::new();
    grid.set_row_homogeneous(true);
    grid.set_column_homogeneous(true);
    grid.set_row_spacing(2);
    grid.set_column_spacing(2);
    inner.append(&grid);
    card.append(&inner);

    let now = glib::DateTime::now_local().expect("local time");
    let ui = Rc::new(ClockUi {
        time,
        date,
        title,
        grid,
        shown: Cell::new((now.year(), now.month())),
        day_seen: Cell::new((now.year(), now.month(), now.day_of_month())),
    });
    {
        let ui = ui.clone();
        prev.connect_clicked(move |_| {
            let (y, m) = ui.shown.get();
            ui.shown.set(if m == 1 { (y - 1, 12) } else { (y, m - 1) });
            fill_calendar(&ui);
        });
    }
    {
        let ui = ui.clone();
        next.connect_clicked(move |_| {
            let (y, m) = ui.shown.get();
            ui.shown.set(if m == 12 { (y + 1, 1) } else { (y, m + 1) });
            fill_calendar(&ui);
        });
    }
    refresh_clock(&ui);
    fill_calendar(&ui);
    ui
}

/// The popover's clock line in the form the Clock
/// & Date page chose: 24-hour, or 12-hour with the
/// AM/PM marker.
fn popover_time(now: &glib::DateTime) -> String {
    if super::status::clock_prefs().h24 {
        now.format("%H:%M").expect("format clock").to_string()
    } else {
        let h = now.format("%I").expect("format hour");
        format!(
            "{}:{} {}",
            h.trim_start_matches('0'),
            now.format("%M").expect("format minute"),
            now.format("%p").expect("format ampm")
        )
    }
}

fn refresh_clock(ui: &ClockUi) {
    let now = glib::DateTime::now_local().expect("local time");
    ui.time.set_text(&popover_time(&now));
    // glib counts Monday as 1 through Sunday as 7.
    let weekday = WEEKDAYS_FULL[(now.day_of_week() - 1) as usize];
    let month = MONTHS_FULL[(now.month() - 1) as usize];
    ui.date.set_text(&format!(
        "{weekday}, {} {month} {}",
        now.day_of_month(),
        now.year()
    ));
}

/// Land the calendar on the current month and refresh
/// the header; called on every open so a popover left
/// on another month comes back to today.
fn reset_clock(ui: &ClockUi) {
    let now = glib::DateTime::now_local().expect("local time");
    ui.shown.set((now.year(), now.month()));
    ui.day_seen
        .set((now.year(), now.month(), now.day_of_month()));
    refresh_clock(ui);
    fill_calendar(ui);
}

fn fill_calendar(ui: &ClockUi) {
    while let Some(child) = ui.grid.first_child() {
        ui.grid.remove(&child);
    }
    let (year, month) = ui.shown.get();
    ui.title
        .set_text(&format!("{} {year}", MONTHS_FULL[(month - 1) as usize]));
    let sunday_first = super::status::clock_prefs().week_sunday;
    let headers: [&str; 7] = if sunday_first {
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    } else {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    };
    for (col, name) in headers.iter().enumerate() {
        let label = Label::new(Some(name));
        label.add_css_class("pop-dow");
        label.set_size_request(30, 20);
        ui.grid.attach(&label, col as i32, 0, 1, 1);
    }
    let tz = glib::TimeZone::local();
    let Ok(first) = glib::DateTime::new(&tz, year, month, 1, 0, 0, 0.0) else {
        return;
    };
    // Monday-first columns: Monday is day 1 for
    // glib; a Sunday-first week wraps Sunday (7)
    // back to column 0.
    let offset = if sunday_first {
        (first.day_of_week() % 7) as i32
    } else {
        (first.day_of_week() - 1) as i32
    };
    let days_in_month = first
        .add_months(1)
        .and_then(|d| d.add_days(-1))
        .map(|d| d.day_of_month())
        .unwrap_or(30);
    let prev_last = first.add_days(-1).map(|d| d.day_of_month()).unwrap_or(31);
    let now = glib::DateTime::now_local().expect("local time");
    let (ty, tm, td) = (now.year(), now.month(), now.day_of_month());
    for cell in 0..42 {
        let day_num = cell - offset + 1;
        let (text, dim, is_today) = if day_num < 1 {
            (prev_last + day_num, true, false)
        } else if day_num > days_in_month {
            (day_num - days_in_month, true, false)
        } else {
            (day_num, false, (year, month, day_num) == (ty, tm, td))
        };
        let label = Label::new(Some(&text.to_string()));
        label.add_css_class("pop-day");
        if dim {
            label.add_css_class("dim");
        }
        if is_today {
            label.add_css_class("today");
        }
        label.set_size_request(30, 30);
        ui.grid
            .attach(&label, (cell % 7) as i32, (cell / 7 + 1) as i32, 1, 1);
    }
}

pub fn toggle_clock(app: &Application, button: &Button) {
    let pops = state(app);
    if pops.clock_anim.is_open() {
        pops.clock_anim.hide();
        return;
    }
    pops.battery_anim.hide();
    crate::panels::close_others("popovers");
    reset_clock(&pops.clock);
    place_popover(
        &pops.clock_window,
        &pops.clock_backdrop,
        &pops.clock_spacer,
        &pops.clock_pose,
    );
    center_clock(&pops, button);
    pops.clock_anim.show();
    let generation = pops.clock_gen.get() + 1;
    pops.clock_gen.set(generation);
    let win = pops.clock_window.downgrade();
    let ui = pops.clock.clone();
    let pops_tick = pops.clone();
    glib::timeout_add_seconds_local(1, move || {
        let Some(win) = win.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if !win.is_visible() || pops_tick.clock_gen.get() != generation {
            return glib::ControlFlow::Break;
        }
        let now = glib::DateTime::now_local().expect("local time");
        let today = (now.year(), now.month(), now.day_of_month());
        if today != ui.day_seen.get() {
            ui.day_seen.set(today);
            reset_clock(&ui);
        } else {
            ui.time.set_text(&popover_time(&now));
        }
        glib::ControlFlow::Continue
    });
}
