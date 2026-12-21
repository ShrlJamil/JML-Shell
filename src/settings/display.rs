//! Settings > Display: the arrangement canvas and the
//! selected monitor's controls, with the new two-card
//! layout Sahrul approved (QS's stacked-cards page was
//! the thing being replaced). Every control applies
//! live through crate::display, QS's rule: one eval with
//! every spec, then the same specs persisted to
//! monitors.lua.
//!
//! Deliberately plain, per Sahrul's corrections on the
//! mockup: no subtitles under the row titles, no usage
//! hints, no decorative separators.

use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, Button, DrawingArea, DropDown, Label, Orientation, StringList,
    Switch,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::display::{self, DispMon};
use crate::theme::{load_theme, Rgb};

const CANVAS_H: i32 = 212;
const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const SNAP: i32 = 60;

struct DragState {
    name: String,
    start: (i32, i32),
    cur: (i32, i32),
    moved: bool,
}

struct PageState {
    mons: RefCell<Vec<DispMon>>,
    selected: RefCell<String>,
    drag: RefCell<Option<DragState>>,
    canvas: DrawingArea,
    settings_inner: GtkBox,
    footer_name: Label,
    footer_desc: Label,
    seg_extend: Button,
    seg_mirror: Button,
    building: Cell<bool>,
}

// ---------- small builders (the Bar page's language) ----------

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

fn row(title: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let lab = Label::new(Some(title));
    lab.add_css_class("set-row-value");
    lab.set_halign(gtk4::Align::Start);
    lab.set_valign(gtk4::Align::Center);
    row.append(&lab);
    row.append(&spacer());
    row.append(control);
    row
}

// ---------- canvas geometry ----------

/// Visible blocks: enabled outputs that are not mirrors
/// of another (a mirrored output has no place of its own
/// on the canvas).
fn blocks(mons: &[DispMon]) -> Vec<DispMon> {
    mons.iter()
        .filter(|m| !m.disabled && m.mirror_of.is_empty())
        .cloned()
        .collect()
}

/// Fit the blocks' bounding box into the canvas.
fn fit(blocks: &[DispMon], w: f64, h: f64) -> (f64, f64, f64) {
    if blocks.is_empty() {
        return (1.0, 0.0, 0.0);
    }
    let (mut min_x, mut min_y) = (i32::MAX, i32::MAX);
    let (mut max_x, mut max_y) = (i32::MIN, i32::MIN);
    for m in blocks {
        let (x, y, bw, bh) = m.logical_rect();
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + bw);
        max_y = max_y.max(y + bh);
    }
    let bw = (max_x - min_x) as f64;
    let bh = (max_y - min_y) as f64;
    let pad = 20.0;
    let s = ((w - 2.0 * pad) / bw).min((h - 2.0 * pad) / bh).max(0.01);
    let ox = (w - bw * s) / 2.0 - min_x as f64 * s;
    let oy = (h - bh * s) / 2.0 - min_y as f64 * s;
    (s, ox, oy)
}

fn block_rect(
    m: &DispMon,
    drag: &Option<DragState>,
    s: f64,
    ox: f64,
    oy: f64,
) -> (f64, f64, f64, f64) {
    let (_, _, bw, bh) = m.logical_rect();
    let (lx, ly) = match drag {
        Some(d) if d.name == m.name => (d.cur.0, d.cur.1),
        _ => (m.x, m.y),
    };
    (
        ox + lx as f64 * s,
        oy + ly as f64 * s,
        bw as f64 * s,
        bh as f64 * s,
    )
}

fn set_rgb(cr: &gtk4::cairo::Context, c: Rgb) {
    cr.set_source_rgb(c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0);
}

fn set_rgba(cr: &gtk4::cairo::Context, c: Rgb, a: f64) {
    cr.set_source_rgba(c.0 as f64 / 255.0, c.1 as f64 / 255.0, c.2 as f64 / 255.0, a);
}

fn text(
    area: &DrawingArea,
    cr: &gtk4::cairo::Context,
    s: &str,
    font: &str,
    color: Rgb,
    cx: f64,
    cy: f64,
) {
    let layout = area.create_pango_layout(Some(s));
    layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
    layout.set_alignment(pango::Alignment::Center);
    let (w, h) = layout.pixel_size();
    set_rgb(cr, color);
    cr.move_to(cx - w as f64 / 2.0, cy - h as f64 / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
}

// ---------- snapping (the QS rules) ----------

fn overlaps_v(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1) > 0
}

fn overlaps_h(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0) > 0
}

fn snap_position(mons: &[DispMon], name: &str, x: i32, y: i32) -> (i32, i32) {
    let Some(me) = mons.iter().find(|m| m.name == name) else {
        return (x, y);
    };
    let (_, _, w, h) = me.logical_rect();
    let mon = (x, y, w, h);
    for other in mons.iter().filter(|m| m.name != name && !m.disabled) {
        let o = other.logical_rect();
        if overlaps_v(mon, o) {
            if (x - (o.0 + o.2)).abs() < SNAP {
                return (o.0 + o.2, o.1);
            }
            if ((x + w) - o.0).abs() < SNAP {
                return (o.0 - w, o.1);
            }
        }
        if overlaps_h(mon, o) {
            if (y - (o.1 + o.3)).abs() < SNAP {
                return (o.0, o.1 + o.3);
            }
            if ((y + h) - o.1).abs() < SNAP {
                return (o.0, o.1 - h);
            }
        }
    }
    (x, y)
}

// ---------- apply + refresh ----------

/// Apply the working model, then re-read Hyprland's own
/// report a beat later (it emits no event for an eval
/// change) and repaint everything from the truth.
fn apply_and_refresh(state: &Rc<PageState>) {
    display::apply(&state.mons.borrow());
    let state = state.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
        *state.mons.borrow_mut() = display::sync();
        refresh_ui(&state);
    });
}

fn refresh_ui(state: &Rc<PageState>) {
    let mons = state.mons.borrow();
    // Keep the selection on a live, visible output.
    let vis = blocks(&mons);
    if !vis.iter().any(|m| m.name == *state.selected.borrow()) {
        if let Some(first) = vis.first() {
            *state.selected.borrow_mut() = first.name.clone();
        }
    }
    let mirrored = display::mirror_active(&mons);
    if mirrored {
        state.seg_mirror.add_css_class("set-seg-active");
        state.seg_extend.remove_css_class("set-seg-active");
    } else {
        state.seg_extend.add_css_class("set-seg-active");
        state.seg_mirror.remove_css_class("set-seg-active");
    }
    let sel = state.selected.borrow().clone();
    if let Some(mon) = mons.iter().find(|m| m.name == sel) {
        state.footer_name.set_text(&mon.name);
        state.footer_desc.set_text(&mon.description);
    }
    drop(mons);
    build_settings_card(state);
    state.canvas.queue_draw();
}

// ---------- the selected monitor's card ----------

fn clear_box(b: &GtkBox) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

fn pill(label: &str, active: bool, on_click: Rc<dyn Fn()>) -> Button {
    let btn = Button::with_label(label);
    btn.add_css_class("set-pill");
    if active {
        btn.add_css_class("set-pill-active");
    }
    btn.connect_clicked(move |_| on_click());
    btn
}

fn build_settings_card(state: &Rc<PageState>) {
    state.building.set(true);
    let inner = &state.settings_inner;
    clear_box(inner);
    let mons = state.mons.borrow().clone();
    let sel = state.selected.borrow().clone();
    let Some(mon) = mons.iter().find(|m| m.name == sel).cloned() else {
        state.building.set(false);
        return;
    };

    // Resolution: the advertised modes, deduplicated,
    // labelled "1920 × 1200 @ 60 Hz".
    let mut mode_labels: Vec<String> = Vec::new();
    let mut mode_raw: Vec<String> = Vec::new();
    for raw in &mon.modes {
        if let Some((res, hz)) = raw.split_once('@') {
            let hz_val = hz.trim_end_matches("Hz").trim().parse::<f64>().unwrap_or(0.0);
            let hz = if (hz_val - hz_val.round()).abs() < 0.001 {
                format!("{}", hz_val.round() as i64)
            } else {
                format!("{hz_val:.2}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
            };
            let label = format!("{} @ {} Hz", res.replace('x', " × "), hz);
            if !mode_labels.contains(&label) {
                mode_labels.push(label);
                mode_raw.push(raw.clone());
            }
        }
    }
    let current_mode = mon.mode_string();
    let current_idx = mode_raw
        .iter()
        .position(|r| {
            let base = r.trim_end_matches("Hz");
            base == current_mode
                || base.split('@').next() == current_mode.split('@').next()
                    && (base
                        .split('@')
                        .nth(1)
                        .and_then(|h| h.parse::<f64>().ok())
                        .unwrap_or(0.0)
                        - mon.refresh)
                        .abs()
                        < 1.0
        })
        .unwrap_or(0) as u32;
    let list = StringList::new(&mode_labels.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    let dropdown = DropDown::new(Some(list), None::<gtk4::Expression>);
    dropdown.add_css_class("set-dropdown");
    dropdown.set_selected(current_idx);
    {
        let state = state.clone();
        let mode_raw = mode_raw.clone();
        let name = mon.name.clone();
        dropdown.connect_selected_notify(move |dd| {
            if state.building.get() {
                return;
            }
            let Some(raw) = mode_raw.get(dd.selected() as usize) else {
                return;
            };
            let Some((res, hz)) = raw.trim_end_matches("Hz").split_once('@') else {
                return;
            };
            let mut parts = res.split('x');
            let (Ok(w), Ok(h)) = (
                parts.next().unwrap_or("0").parse::<i32>(),
                parts.next().unwrap_or("0").parse::<i32>(),
            ) else {
                return;
            };
            let refresh = hz.parse::<f64>().unwrap_or(60.0);
            let mut mons = state.mons.borrow_mut();
            if let Some(m) = mons.iter_mut().find(|m| m.name == name) {
                if m.width == w && m.height == h && (m.refresh - refresh).abs() < 0.01 {
                    return;
                }
                m.width = w;
                m.height = h;
                m.refresh = refresh;
            }
            drop(mons);
            apply_and_refresh(&state);
        });
    }
    inner.append(&row("Resolution", &dropdown));

    // Scale: preset pills (QS's control, kept).
    let scale_row = GtkBox::new(Orientation::Horizontal, 6);
    for value in SCALES {
        let label = format!("{}%", (value * 100.0).round() as i32);
        let active = (mon.scale - value).abs() < 0.01;
        let st = state.clone();
        let name = mon.name.clone();
        scale_row.append(&pill(&label, active, Rc::new(move || {
            let mut mons = st.mons.borrow_mut();
            if let Some(m) = mons.iter_mut().find(|m| m.name == name) {
                if (m.scale - value).abs() < 0.01 {
                    return;
                }
                m.scale = value;
            }
            drop(mons);
            apply_and_refresh(&st);
        })));
    }
    inner.append(&row("Scale", &scale_row));

    // Rotation: the four transforms as degree pills.
    let rot_row = GtkBox::new(Orientation::Horizontal, 6);
    for t in 0..4i32 {
        let label = format!("{}°", t * 90);
        let active = mon.transform == t;
        let st = state.clone();
        let name = mon.name.clone();
        rot_row.append(&pill(&label, active, Rc::new(move || {
            let mut mons = st.mons.borrow_mut();
            if let Some(m) = mons.iter_mut().find(|m| m.name == name) {
                if m.transform == t {
                    return;
                }
                m.transform = t;
            }
            drop(mons);
            apply_and_refresh(&st);
        })));
    }
    inner.append(&row("Rotation", &rot_row));

    // Position: the layout coordinates the drag (or the
    // other controls) left this output at.
    let pos_box = GtkBox::new(Orientation::Horizontal, 12);
    pos_box.add_css_class("set-chip");
    pos_box.set_margin_start(0);
    let pos_in = GtkBox::new(Orientation::Horizontal, 12);
    pos_in.set_margin_start(12);
    pos_in.set_margin_end(12);
    pos_in.set_margin_top(7);
    pos_in.set_margin_bottom(7);
    let x_lab = Label::new(Some(&format!("X  {}", mon.x)));
    x_lab.add_css_class("set-row-value");
    let y_lab = Label::new(Some(&format!("Y  {}", mon.y)));
    y_lab.add_css_class("set-row-value");
    pos_in.append(&x_lab);
    pos_in.append(&y_lab);
    pos_box.append(&pos_in);
    inner.append(&row("Position", &pos_box));

    // Primary: the preferred output owns the origin.
    let primary_name = display::preferred_primary(&mons);
    let is_primary = primary_name.as_deref() == Some(mon.name.as_str());
    let switch = Switch::new();
    switch.set_active(is_primary);
    switch.set_valign(gtk4::Align::Center);
    {
        let st = state.clone();
        let name = mon.name.clone();
        switch.connect_state_set(move |_, on| {
            if st.building.get() {
                return glib::Propagation::Proceed;
            }
            // A state-set that only restates the model's
            // current primary is not a user change (the
            // switch is rebuilt on every refresh); acting
            // on it would flip the layout origin for no
            // reason.
            let now = display::preferred_primary(&st.mons.borrow());
            if on == (now.as_deref() == Some(name.as_str())) {
                return glib::Propagation::Proceed;
            }
            let mut mons = st.mons.borrow().clone();
            let target = if on {
                mons.iter().find(|m| m.name == name).cloned()
            } else {
                // Turning this one off hands the role to
                // the internal panel (or the first other
                // enabled output).
                mons.iter()
                    .find(|m| m.internal && m.name != name && !m.disabled)
                    .or_else(|| {
                        mons.iter().find(|m| m.name != name && !m.disabled)
                    })
                    .cloned()
            };
            if let Some(target) = target {
                display::set_primary_pref(&target);
                display::origin_to_primary(&mut mons);
                *st.mons.borrow_mut() = mons;
                apply_and_refresh(&st);
            }
            glib::Propagation::Proceed
        });
    }
    inner.append(&row("Primary display", &switch));

    state.building.set(false);
}

// ---------- mirror engage / disengage ----------

/// name -> current workspace id, from the active list.
fn workspace_map() -> (Vec<(String, i64)>, String) {
    let mut map = Vec::new();
    let mut focused = String::new();
    if let Some(out) = crate::cmd_out("hyprctl", &["monitors", "-j"]) {
        if let Ok(serde_json::Value::Array(list)) =
            serde_json::from_str::<serde_json::Value>(&out)
        {
            for m in &list {
                if let (Some(name), Some(ws)) = (
                    m["name"].as_str(),
                    m["activeWorkspace"]["id"].as_i64(),
                ) {
                    map.push((name.to_string(), ws));
                }
                if m["focused"].as_bool().unwrap_or(false) {
                    focused = m["name"].as_str().unwrap_or_default().to_string();
                }
            }
        }
    }
    (map, focused)
}

fn engage_mirror(state: &Rc<PageState>) {
    let mut mons = state.mons.borrow().clone();
    if display::mirror_active(&mons) {
        return;
    }
    let Some(source) = display::mirror_source(&mons) else {
        return;
    };
    let (ws_map, _) = workspace_map();
    let (sx, sy) = mons
        .iter()
        .find(|m| m.name == source)
        .map(|m| (m.x, m.y))
        .unwrap_or((0, 0));
    // Snapshot the positions about to be mirrored away,
    // so disengaging restores the exact arrangement
    // instead of guessing a side of the source.
    {
        let mut positions = serde_json::Map::new();
        for mon in mons.iter().filter(|m| m.name != source && !m.disabled) {
            positions.insert(
                mon.name.clone(),
                serde_json::json!([mon.x, mon.y]),
            );
        }
        let path = crate::state_json_path();
        let mut root = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .unwrap_or(serde_json::json!({}));
        root["display_mirror_pos"] = serde_json::Value::Object(positions);
        if let Ok(text) = serde_json::to_string(&root) {
            let _ = std::fs::write(&path, text);
        }
    }
    for mon in mons.iter_mut() {
        if mon.name != source && !mon.disabled {
            // The same workspace snapshot the Control
            // Center tile takes, so un-mirroring from
            // either place restores the workspace.
            if let Some((_, ws)) = ws_map.iter().find(|(n, _)| n == &mon.name) {
                crate::control_center::save_mirror_snapshot(&mon.name, *ws);
            }
            mon.mirror_of = source.clone();
            mon.x = sx;
            mon.y = sy;
        }
    }
    *state.mons.borrow_mut() = mons;
    apply_and_refresh(state);
}

fn disengage_mirror(state: &Rc<PageState>) {
    let mut mons = state.mons.borrow().clone();
    if !display::mirror_active(&mons) {
        return;
    }
    let (_, focused) = workspace_map();
    // Un-mirror in place: every output keeps its position
    // except the ones that were mirroring - they sat on
    // top of their source, so they move to the source's
    // right edge, in name order, tops aligned with it.
    // (QS's extend preset re-laid everything from the
    // origin in name order, which put DP-1 at 0 and the
    // internal panel after it - not an arrangement
    // anyone chose.)
    // Positions snapshotted when the mirror engaged win
    // over every heuristic.
    let saved_pos: Vec<(String, i32, i32)> = {
        let path = crate::state_json_path();
        let mut out = Vec::new();
        if let Some(root) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        {
            if let Some(obj) = root["display_mirror_pos"].as_object() {
                for (name, v) in obj {
                    if let (Some(x), Some(y)) = (
                        v[0].as_i64(),
                        v[1].as_i64(),
                    ) {
                        out.push((name.clone(), x as i32, y as i32));
                    }
                }
            }
        }
        out
    };
    let sources: Vec<(String, i32, i32, i32)> = mons
        .iter()
        .filter(|m| !m.disabled)
        .map(|m| (m.name.clone(), m.x, m.y, m.logical_size().0))
        .collect();
    let mut placed: Vec<(String, i32)> = Vec::new();
    let mut mirrored: Vec<String> = mons
        .iter()
        .filter(|m| !m.mirror_of.is_empty())
        .map(|m| m.name.clone())
        .collect();
    mirrored.sort();
    for name in &mirrored {
        let src_name = mons
            .iter()
            .find(|m| &m.name == name)
            .map(|m| m.mirror_of.clone())
            .unwrap_or_default();
        let Some((_, sx, sy, sw)) = sources.iter().find(|(n, _, _, _)| n == &src_name)
        else {
            continue;
        };
        let mut x = sx + sw;
        for (psrc, pw) in placed.iter().filter(|(n, _)| n == &src_name) {
            let _ = psrc;
            x += pw;
        }
        if let Some(mon) = mons.iter_mut().find(|m| &m.name == name) {
            mon.mirror_of.clear();
            // Full resolution again: mirror mode may have
            // left this output at a low leftover mode.
            mon.apply_preferred_mode();
            if let Some((_, px, py)) =
                saved_pos.iter().find(|(n, _, _)| n == &mon.name)
            {
                mon.x = *px;
                mon.y = *py;
            } else {
                mon.x = x;
                mon.y = *sy;
            }
        }
        let w = mons
            .iter()
            .find(|m| &m.name == name)
            .map(|m| m.logical_size().0)
            .unwrap_or(0);
        placed.push((src_name, w));
    }
    *state.mons.borrow_mut() = mons;
    display::apply(&state.mons.borrow());
    let state = state.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
        crate::control_center::restore_mirror_workspace(&focused);
        *state.mons.borrow_mut() = display::sync();
        refresh_ui(&state);
    });
}

// ---------- the page ----------

pub fn build() -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 14);
    root.set_margin_start(22);
    root.set_margin_end(22);
    root.set_margin_top(4);
    root.set_margin_bottom(22);

    // ----- arrangement card -----
    let arr_card = card();
    let arr = card_inner(&arr_card);
    let head = GtkBox::new(Orientation::Horizontal, 10);
    let head_lab = Label::new(Some("Arrangement"));
    head_lab.add_css_class("set-section");
    head.append(&head_lab);
    head.append(&spacer());
    let seg = GtkBox::new(Orientation::Horizontal, 3);
    seg.add_css_class("set-seg");
    let seg_extend = Button::with_label("Extend");
    seg_extend.add_css_class("set-seg-btn");
    let seg_mirror = Button::with_label("Mirror");
    seg_mirror.add_css_class("set-seg-btn");
    seg.append(&seg_extend);
    seg.append(&seg_mirror);
    head.append(&seg);
    arr.append(&head);

    let canvas = DrawingArea::new();
    canvas.set_size_request(-1, CANVAS_H);
    canvas.set_hexpand(true);
    arr.append(&canvas);

    let foot = GtkBox::new(Orientation::Horizontal, 8);
    let sel_lab = Label::new(Some("Selected"));
    sel_lab.add_css_class("set-row-label");
    foot.append(&sel_lab);
    let footer_name = Label::new(None);
    footer_name.add_css_class("set-row-value");
    foot.append(&footer_name);
    let footer_desc = Label::new(None);
    footer_desc.add_css_class("set-row-label");
    foot.append(&footer_desc);
    arr.append(&foot);
    root.append(&arr_card);

    // ----- selected monitor card -----
    let set_card = card();
    let settings_inner = card_inner(&set_card);
    root.append(&set_card);

    let mons = display::sync();
    let selected = mons
        .iter()
        .find(|m| m.focused && m.mirror_of.is_empty())
        .or_else(|| mons.iter().find(|m| m.mirror_of.is_empty()))
        .map(|m| m.name.clone())
        .unwrap_or_default();
    let state = Rc::new(PageState {
        mons: RefCell::new(mons),
        selected: RefCell::new(selected),
        drag: RefCell::new(None),
        canvas: canvas.clone(),
        settings_inner,
        footer_name,
        footer_desc,
        seg_extend: seg_extend.clone(),
        seg_mirror: seg_mirror.clone(),
        building: Cell::new(false),
    });

    // ----- canvas drawing -----
    {
        let state = state.clone();
        canvas.set_draw_func(move |area, cr, w, h| {
            let t = load_theme();
            let mons = state.mons.borrow();
            let vis = blocks(&mons);
            // The stage.
            crate::squircle::path(cr, 0.5, 0.5, w as f64 - 1.0, h as f64 - 1.0, 12.0);
            set_rgb(cr, t.sunken);
            cr.fill().ok();
            if vis.is_empty() {
                text(
                    area,
                    cr,
                    "No displays detected",
                    &format!("{} 13", t.font),
                    t.text_muted,
                    w as f64 / 2.0,
                    h as f64 / 2.0,
                );
                return;
            }
            let drag = state.drag.borrow();
            let (s, ox, oy) = fit(&vis, w as f64, h as f64);
            let primary = display::preferred_primary(&mons);
            let selected = state.selected.borrow().clone();
            for mon in &vis {
                let (x, y, bw, bh) = block_rect(mon, &drag, s, ox, oy);
                let is_sel = mon.name == selected;
                crate::squircle::path(cr, x, y, bw, bh, 10.0);
                set_rgb(cr, t.panel_raised);
                cr.fill().ok();
                if is_sel {
                    crate::squircle::path(cr, x + 1.0, y + 1.0, bw - 2.0, bh - 2.0, 9.0);
                    set_rgb(cr, t.active);
                    cr.set_line_width(2.5);
                    cr.stroke().ok();
                } else {
                    crate::squircle::path(cr, x + 0.5, y + 0.5, bw - 1.0, bh - 1.0, 10.0);
                    set_rgba(cr, t.text_muted, 0.45);
                    cr.set_line_width(1.0);
                    cr.stroke().ok();
                }
                let cx = x + bw / 2.0;
                let has_badge = primary.as_deref() == Some(mon.name.as_str());
                let mid = if has_badge { y + bh / 2.0 - 12.0 } else { y + bh / 2.0 - 9.0 };
                text(
                    area,
                    cr,
                    &mon.name,
                    &format!("{} Bold 13", t.font),
                    t.text,
                    cx,
                    mid,
                );
                text(
                    area,
                    cr,
                    &format!("{} × {}", mon.width, mon.height),
                    &format!("{} 11", t.font),
                    t.text_muted,
                    cx,
                    mid + 17.0,
                );
                if has_badge {
                    let label = "PRIMARY";
                    let layout = area.create_pango_layout(Some(label));
                    layout.set_font_description(Some(
                        &pango::FontDescription::from_string(&format!("{} Bold 8", t.font)),
                    ));
                    let (tw, th) = layout.pixel_size();
                    let (pw, ph) = (tw as f64 + 14.0, th as f64 + 5.0);
                    crate::squircle::path(
                        cr,
                        cx - pw / 2.0,
                        mid + 27.0,
                        pw,
                        ph,
                        ph / 2.0,
                    );
                    set_rgb(cr, t.active);
                    cr.fill().ok();
                    set_rgb(cr, t.on_active);
                    cr.move_to(cx - tw as f64 / 2.0, mid + 27.0 + 2.5);
                    pangocairo::functions::show_layout(cr, &layout);
                }
            }
        });
    }

    // ----- canvas drag -----
    let drag = gtk4::GestureDrag::new();
    drag.set_button(1);
    {
        let state = state.clone();
        drag.connect_drag_begin(move |gesture, px, py| {
            let mons = state.mons.borrow();
            let vis = blocks(&mons);
            if vis.is_empty() {
                return;
            }
            let area = gesture.widget().and_downcast::<DrawingArea>();
            let (w, h) = area
                .map(|a| (a.width() as f64, a.height() as f64))
                .unwrap_or((1.0, 1.0));
            let (s, ox, oy) = fit(&vis, w, h);
            let none: Option<DragState> = None;
            for mon in vis.iter().rev() {
                let (x, y, bw, bh) = block_rect(mon, &none, s, ox, oy);
                if px >= x && px <= x + bw && py >= y && py <= y + bh {
                    let changed = *state.selected.borrow() != mon.name;
                    *state.selected.borrow_mut() = mon.name.clone();
                    if !display::mirror_active(&mons) && vis.len() > 1 {
                        *state.drag.borrow_mut() = Some(DragState {
                            name: mon.name.clone(),
                            start: (mon.x, mon.y),
                            cur: (mon.x, mon.y),
                            moved: false,
                        });
                    }
                    drop(mons);
                    if changed {
                        refresh_ui(&state);
                    } else {
                        state.canvas.queue_draw();
                    }
                    return;
                }
            }
        });
    }
    {
        let state = state.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            let mut drag = state.drag.borrow_mut();
            let Some(d) = drag.as_mut() else {
                return;
            };
            let mons = state.mons.borrow();
            let vis = blocks(&mons);
            let area = state.canvas.clone();
            let (s, _, _) = fit(&vis, area.width() as f64, area.height() as f64);
            // The block follows the pointer by the drag
            // offset (the press landed on the block, so
            // pointer delta == block delta), then snaps.
            let target = (
                d.start.0 + (dx / s).round() as i32,
                d.start.1 + (dy / s).round() as i32,
            );
            let snapped = snap_position(&mons, &d.name, target.0, target.1);
            if dx.abs() > 4.0 || dy.abs() > 4.0 {
                d.moved = true;
            }
            d.cur = snapped;
            drop(drag);
            drop(mons);
            state.canvas.queue_draw();
        });
    }
    {
        let state = state.clone();
        drag.connect_drag_end(move |_, _, _| {
            let Some(d) = state.drag.borrow_mut().take() else {
                return;
            };
            if !d.moved {
                state.canvas.queue_draw();
                return;
            }
            let mut mons = state.mons.borrow().clone();
            // Drop-on-top gesture (QS): a block dropped
            // mostly onto another becomes its mirror.
            let me_rect = mons
                .iter()
                .find(|m| m.name == d.name)
                .map(|m| {
                    let (_, _, w, h) = m.logical_rect();
                    (d.cur.0, d.cur.1, w, h)
                });
            let mut mirrored = false;
            if let Some((mx, my, mw, mh)) = me_rect {
                let others: Vec<(String, (i32, i32, i32, i32))> = mons
                    .iter()
                    .filter(|m| m.name != d.name && !m.disabled)
                    .map(|m| (m.name.clone(), m.logical_rect()))
                    .collect();
                for (other_name, o) in others {
                    let ox = (mx + mw).min(o.0 + o.2) - mx.max(o.0);
                    let oy = (my + mh).min(o.1 + o.3) - my.max(o.1);
                    if ox > (mw as f64 * 0.6) as i32 && oy > (mh as f64 * 0.6) as i32 {
                        let (ws_map, _) = workspace_map();
                        if let Some((_, ws)) =
                            ws_map.iter().find(|(n, _)| n == &d.name)
                        {
                            crate::control_center::save_mirror_snapshot(&d.name, *ws);
                        }
                        if let Some(m) = mons.iter_mut().find(|m| m.name == d.name) {
                            m.mirror_of = other_name;
                            m.x = o.0;
                            m.y = o.1;
                        }
                        mirrored = true;
                        break;
                    }
                }
            }
            if !mirrored {
                if let Some(m) = mons.iter_mut().find(|m| m.name == d.name) {
                    m.x = d.cur.0;
                    m.y = d.cur.1;
                    m.mirror_of.clear();
                }
            }
            *state.mons.borrow_mut() = mons;
            apply_and_refresh(&state);
        });
    }
    canvas.add_controller(drag);

    // ----- segmented wiring -----
    {
        let state = state.clone();
        seg_extend.connect_clicked(move |_| disengage_mirror(&state));
    }
    {
        let state = state.clone();
        seg_mirror.connect_clicked(move |_| {
            engage_mirror(&state);
        });
    }

    // Re-read the world every time the page is shown:
    // monitors change outside this window too.
    {
        let state = state.clone();
        root.connect_map(move |_| {
            *state.mons.borrow_mut() = display::sync();
            refresh_ui(&state);
        });
    }

    refresh_ui(&state);
    root
}
