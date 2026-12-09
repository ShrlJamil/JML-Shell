//! The workspace overview: our own overview inside the
//! shell, with Hyprspace only as a design reference.
//!
//! A fullscreen layer surface over a darkened backdrop
//! (a plain tint, no blur: cheap on purpose). The tint
//! covers the real windows behind, so each window appears
//! exactly once, as its preview; a strip of workspace
//! miniatures runs along the top, and the selected
//! workspace's windows sit below as real captured previews
//! (hyprland-toplevel-export), not app logos.
//! Almost no text: a workspace name under each miniature
//! and a window title under each preview is all there is.
//!
//! Clicking a window jumps to it. Windows can be dragged
//! onto another workspace's miniature (or the new
//! workspace tile) to move them there without the view
//! following; windows from other workspaces can equally be
//! dragged into the workspace you are on. Double-clicking
//! a miniature switches to that workspace. Built lazily on
//! first use; while closed it costs nothing, and captures
//! are snapshots taken when the panel opens.

mod capture;
mod preview;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, CssProvider, Fixed,
    GestureClick, Image, Label, Orientation, ScrolledWindow,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Duration;

use crate::hypr;
use crate::theme::{load_theme, Theme};

thread_local! {
    static STATE: RefCell<Option<Rc<Overview>>> = const { RefCell::new(None) };
}

struct Overview {
    window: ApplicationWindow,
    provider: CssProvider,
    strip: GtkBox,
    stage: GtkBox,
    selected: Cell<i64>,
    generation: Cell<u32>,
    dragging: Cell<bool>,
    signature: RefCell<String>,
    textures: RefCell<HashMap<String, gdk::Texture>>,
    aspects: RefCell<HashMap<String, f64>>,
    /// The capture each window's newest texture replaces
    /// (None when there was none): the next rebuild draws
    /// the new preview fading in over it. Filled by the
    /// capture landing, emptied by the rebuild that uses
    /// it.
    fades: RefCell<HashMap<String, Option<gdk::Texture>>>,
    capture_gen: Cell<u32>,
    /// Last strip-card click (workspace, monotonic time):
    /// selecting a card rebuilds the strip, which resets
    /// the fresh widget's own click counter, so the
    /// double-click that means "switch there" is tracked
    /// here where a rebuild cannot erase it.
    last_strip_click: Cell<(i64, i64)>,
}

// ---------- data ----------

#[derive(Clone)]
struct WinRow {
    address: String,
    class: String,
    title: String,
    /// Geometry relative to the window's monitor (0..1).
    rx: f64,
    ry: f64,
    rw: f64,
    rh: f64,
}

#[derive(Clone)]
struct WsRow {
    id: i64,
    name: String,
    wins: Vec<WinRow>,
}

/// One consistent read of the compositor: the workspaces
/// that exist, the windows on them (with geometry relative
/// to each window's monitor) and the active workspace.
fn snapshot() -> (Vec<WsRow>, i64) {
    let monitors = hypr::query_monitors();
    let clients = hypr::query_clients();
    let infos = hypr::query_workspaces();
    let active = hypr::active_workspace() as i64;

    let mut rows: BTreeMap<i64, WsRow> = BTreeMap::new();
    for info in &infos {
        if info.id > 0 {
            rows.insert(
                info.id,
                WsRow {
                    id: info.id,
                    name: info.name.clone(),
                    wins: Vec::new(),
                },
            );
        }
    }
    if active > 0 {
        rows.entry(active).or_insert(WsRow {
            id: active,
            name: String::new(),
            wins: Vec::new(),
        });
    }
    for client in &clients {
        let ws = client.workspace.id;
        if ws <= 0 {
            continue; // special workspaces stay out of the overview
        }
        let mon = monitors
            .iter()
            .find(|m| m.id == client.monitor)
            .or_else(|| monitors.first());
        let (rx, ry, rw, rh) = match mon {
            Some(m) if m.scale > 0.0 => {
                let lw = m.width as f64 / m.scale;
                let lh = m.height as f64 / m.scale;
                (
                    (client.at[0] - m.x) as f64 / lw,
                    (client.at[1] - m.y) as f64 / lh,
                    client.size[0] as f64 / lw,
                    client.size[1] as f64 / lh,
                )
            }
            _ => (0.0, 0.0, 1.0, 1.0),
        };
        let row = rows.entry(ws).or_insert(WsRow {
            id: ws,
            name: String::new(),
            wins: Vec::new(),
        });
        row.wins.push(WinRow {
            address: client.address.clone(),
            class: client.class.clone(),
            title: client.title.clone(),
            rx,
            ry,
            rw,
            rh,
        });
    }
    (rows.into_values().collect(), active)
}

fn signature_of(rows: &[WsRow]) -> String {
    let mut out = String::new();
    for ws in rows {
        out.push_str(&format!("|{}", ws.id));
        for w in &ws.wins {
            out.push_str(&format!(
                ",{}@{:.3},{:.3},{:.3},{:.3}",
                w.address, w.rx, w.ry, w.rw, w.rh
            ));
        }
    }
    out
}

/// The "new workspace" target: one past the last
/// workspace that matters (has windows, or is the one you
/// are on). This machine keeps ten empty persistent
/// workspaces, so the smallest unused id would throw the
/// window to workspace 11 while the overview only shows
/// one or two cards; the new workspace should continue
/// the row the user actually sees.
fn free_workspace_id(rows: &[WsRow], active: i64) -> i64 {
    rows.iter()
        .filter(|r| !r.wins.is_empty() || r.id == active)
        .map(|r| r.id)
        .max()
        .unwrap_or(0)
        + 1
}

// ---------- icons (fallback only) ----------

fn app_icon(class: &str, size: i32) -> Image {
    let theme = crate::icon_theme();
    for name in [class, &class.to_lowercase()] {
        if !name.is_empty() && theme.has_icon(name) {
            let icon = gtk4::gio::ThemedIcon::new(name);
            return crate::assets::app_icon_image(&icon, size);
        }
    }
    let img = Image::from_icon_name("application-x-executable");
    img.set_pixel_size(size);
    img
}

// ---------- build ----------

pub fn toggle(app: &Application) {
    let ov = STATE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(ov) = slot.as_ref() {
            return ov.clone();
        }
        let ov = build(app);
        *slot = Some(ov.clone());
        ov
    });
    crate::panels::register("overview", {
        let ov = ov.clone();
        Rc::new(move || {
            if ov.window.is_visible() {
                ov.capture_gen.set(ov.capture_gen.get() + 1);
                ov.window.set_visible(false);
            }
        })
    });
    crate::panels::track_window("overview", &ov.window);
    if ov.window.is_visible() {
        ov.capture_gen.set(ov.capture_gen.get() + 1);
        ov.window.set_visible(false);
    } else {
        crate::panels::close_others("overview");
        ov.selected.set(hypr::active_workspace() as i64);
        refresh(&ov);
        ov.window.set_visible(true);
        start_poll(ov.clone());
        kick_capture(&ov);
    }
}

fn build(app: &Application) -> Rc<Overview> {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Overview")
        .build();
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-overview"));
    window.set_layer(Layer::Overlay);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::OnDemand);
    window.add_css_class("ov-window");

    let provider = CssProvider::new();
    provider.load_from_data(&overview_css(&load_theme()));
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    // The darkening lives in the stylesheet: a plain
    // translucent tint on the window that covers the real
    // desktop behind. No blur, nothing expensive.
    let backdrop = GtkBox::new(Orientation::Vertical, 0);
    backdrop.set_margin_start(28);
    backdrop.set_margin_end(28);
    backdrop.set_margin_top(24);
    backdrop.set_margin_bottom(24);
    backdrop.set_spacing(18);

    let strip_scroll = ScrolledWindow::new();
    strip_scroll.add_css_class("ov-scroll");
    strip_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Never);
    strip_scroll.set_propagate_natural_height(true);
    strip_scroll.set_vexpand(false);
    let strip = GtkBox::new(Orientation::Horizontal, 0);
    strip.set_spacing(14);
    strip.set_valign(gtk4::Align::Start);
    strip_scroll.set_child(Some(&strip));
    backdrop.append(&strip_scroll);

    let stage_scroll = ScrolledWindow::new();
    stage_scroll.add_css_class("ov-scroll");
    stage_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    stage_scroll.set_vexpand(true);
    let stage = GtkBox::new(Orientation::Vertical, 0);
    stage.set_spacing(18);
    stage.set_valign(gtk4::Align::Start);
    stage_scroll.set_child(Some(&stage));
    backdrop.append(&stage_scroll);

    window.set_child(Some(&backdrop));
    window.set_visible(false);

    let ov = Rc::new(Overview {
        window,
        provider,
        strip,
        stage,
        selected: Cell::new(1),
        generation: Cell::new(0),
        dragging: Cell::new(false),
        signature: RefCell::new(String::new()),
        textures: RefCell::new(HashMap::new()),
        aspects: RefCell::new(HashMap::new()),
        fades: RefCell::new(HashMap::new()),
        capture_gen: Cell::new(0),
        last_strip_click: Cell::new((0, 0)),
    });

    // Escape closes; so does a click on empty space (a
    // click that lands on a card does not count).
    {
        let win = ov.window.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                win.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        ov.window.add_controller(keys);
    }
    // Tab walks the selection one workspace to the right
    // (the stage follows), Shift+Tab one to the left,
    // wrapping at both ends. Only the workspaces the
    // strip actually shows take part.
    {
        let ov2 = ov.clone();
        let keys = gtk4::EventControllerKey::new();
        // Capture phase, before the window's own key
        // handling: GTK itself wants Tab for focus
        // traversal, and left in the default phase it can
        // swallow the key before this handler ever sees
        // it (Shift+Tab, which GTK treats differently,
        // got through; plain Tab did not).
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let step: i64 = if key == gdk::Key::ISO_Left_Tab
                || (key == gdk::Key::Tab && modifiers.contains(gdk::ModifierType::SHIFT_MASK))
            {
                -1
            } else if key == gdk::Key::Tab {
                1
            } else {
                return glib::Propagation::Proceed;
            };
            let (rows, active) = snapshot();
            let shown: Vec<i64> = rows
                .iter()
                .filter(|r| !r.wins.is_empty() || r.id == active)
                .map(|r| r.id)
                .collect();
            if shown.len() > 1 {
                let cur = ov2.selected.get();
                let idx = shown.iter().position(|id| *id == cur).unwrap_or(0) as i64;
                let next = shown[(idx + step).rem_euclid(shown.len() as i64) as usize];
                if next != cur {
                    ov2.selected.set(next);
                    refresh(&ov2);
                }
            }
            glib::Propagation::Stop
        });
        ov.window.add_controller(keys);
    }
    {
        let win = ov.window.clone();
        ov.window.connect_notify_local(Some("visible"), move |_, _| {
            if win.is_visible() {
                win.grab_focus();
            }
        });
    }
    // A session leaves capture buffers and rebuild debris
    // on the heap; hand the pages back when it closes,
    // whichever path closed it.
    ov.window.connect_hide(move |_| crate::trim_heap());
    {
        let backdrop_hit = backdrop.clone();
        let win = ov.window.clone();
        let click = GestureClick::new();
        click.set_button(1);
        click.connect_pressed(move |_, _, x, y| {
            let Some(mut picked) = backdrop_hit.pick(x, y, gtk4::PickFlags::DEFAULT) else {
                return;
            };
            loop {
                if picked.has_css_class("ov-card") || picked.has_css_class("ov-ws-card") {
                    return;
                }
                match picked.parent() {
                    Some(parent) => picked = parent,
                    None => break,
                }
            }
            win.set_visible(false);
        });
        backdrop.add_controller(click);
    }
    ov
}

// ---------- refresh and captures ----------

fn refresh(ov: &Rc<Overview>) {
    ov.provider.load_from_data(&overview_css(&load_theme()));
    let (rows, active) = snapshot();
    *ov.signature.borrow_mut() = signature_of(&rows);
    // Only workspaces worth showing get a card: ones with
    // windows, the one you are on, and the one being
    // browsed. This machine keeps twenty persistent
    // workspaces, most of them empty; twenty near-empty
    // cards would shrink the strip to nothing and bury
    // the windows that actually exist.
    let selected = ov.selected.get();
    let shown: Vec<WsRow> = rows
        .iter()
        .filter(|r| !r.wins.is_empty() || r.id == active || r.id == selected)
        .cloned()
        .collect();
    if !shown.iter().any(|r| r.id == ov.selected.get()) {
        ov.selected.set(active);
    }
    // Captures of windows that no longer exist are dropped.
    let live: std::collections::HashSet<&str> = rows
        .iter()
        .flat_map(|r| r.wins.iter().map(|w| w.address.as_str()))
        .collect();
    ov.textures.borrow_mut().retain(|addr, _| live.contains(addr.as_str()));
    ov.aspects.borrow_mut().retain(|addr, _| live.contains(addr.as_str()));
    let active_addr = hypr::active_address();
    rebuild_strip(ov, &shown, &active_addr);
    rebuild_stage(ov, &shown, &active_addr);
    // The fade sources were for this rebuild only; the
    // next capture batch brings fresh ones.
    ov.fades.borrow_mut().clear();
}

/// After a drop, show the tiling the way Hyprland
/// actually made it, fast: one rebuild almost at once
/// (the compositor has applied the move by then), then a
/// second pass that re-reads the geometry AND always
/// re-captures. The re-capture is the point: a moved
/// window and its re-tiled neighbours changed shape, and
/// their old captures would keep drawing them at the old
/// proportions until the panel was reopened.
fn schedule_refresh(ov: &Rc<Overview>) {
    let ov2 = ov.clone();
    glib::timeout_add_local_once(Duration::from_millis(60), move || refresh(&ov2));
    let ov3 = ov.clone();
    glib::timeout_add_local_once(Duration::from_millis(450), move || {
        let (rows, _) = snapshot();
        if signature_of(&rows) != *ov3.signature.borrow() {
            refresh(&ov3);
        }
        kick_capture(&ov3);
    });
}

/// While the panel is open, keep it honest: windows can be
/// opened, closed or moved behind its back. The check is
/// cheap and a rebuild only happens when something really
/// changed; a drag in progress is never disturbed.
fn start_poll(ov: Rc<Overview>) {
    let generation = ov.generation.get() + 1;
    ov.generation.set(generation);
    glib::timeout_add_local(Duration::from_millis(2500), move || {
        if ov.generation.get() != generation || !ov.window.is_visible() {
            return glib::ControlFlow::Break;
        }
        if !ov.dragging.get() {
            let (rows, _) = snapshot();
            if signature_of(&rows) != *ov.signature.borrow() {
                refresh(&ov);
                kick_capture(&ov);
            }
        }
        glib::ControlFlow::Continue
    });
}

/// Ask the capture thread for a fresh snapshot of every
/// window; when it lands, swap the previews in. Stale
/// batches (panel closed, or a newer batch started) are
/// thrown away.
fn kick_capture(ov: &Rc<Overview>) {
    let generation = ov.capture_gen.get() + 1;
    ov.capture_gen.set(generation);
    let (rows, _) = snapshot();
    let mut targets = Vec::new();
    for row in &rows {
        for win in &row.wins {
            targets.push(capture::Target {
                key: win.address.clone(),
                class: win.class.clone(),
                title: win.title.clone(),
            });
        }
    }
    if targets.is_empty() {
        return;
    }
    let (tx, rx) = async_channel::bounded::<Vec<(String, capture::CapturedImage)>>(1);
    gtk4::gio::spawn_blocking(move || {
        let out = capture::capture_all(targets);
        let _ = tx.send_blocking(out);
    });
    let ov2 = ov.clone();
    glib::MainContext::default().spawn_local(async move {
        if let Ok(results) = rx.recv().await {
            if ov2.capture_gen.get() != generation || !ov2.window.is_visible() {
                return;
            }
            for (addr, img) in &results {
                if let Some(tex) = texture_from_image(img) {
                    ov2.aspects
                        .borrow_mut()
                        .insert(addr.clone(), img.width as f64 / img.height.max(1) as f64);
                    let old = ov2.textures.borrow_mut().insert(addr.clone(), tex);
                    ov2.fades.borrow_mut().insert(addr.clone(), old);
                }
            }
            if !results.is_empty() {
                refresh(&ov2);
            }
        }
    });
}

fn texture_from_image(img: &capture::CapturedImage) -> Option<gdk::Texture> {
    let bytes = glib::Bytes::from(&img.rgba[..]);
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
        &bytes,
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        img.width as i32,
        img.height as i32,
        (img.width * 4) as i32,
    );
    let max_w = 640;
    let scaled = if img.width > max_w {
        pixbuf.scale_simple(
            max_w as i32,
            ((img.height as f64 * max_w as f64 / img.width as f64) as i32).max(1),
            gtk4::gdk_pixbuf::InterpType::Bilinear,
        )?
    } else {
        pixbuf
    };
    Some(gdk::Texture::for_pixbuf(&scaled))
}

fn clear(box_: &GtkBox) {
    while let Some(child) = box_.first_child() {
        box_.remove(&child);
    }
}

fn ws_display_name(row: &WsRow) -> String {
    if row.name.is_empty() || row.name == row.id.to_string() {
        format!("Workspace {}", row.id)
    } else {
        row.name.clone()
    }
}

// ---------- drag and drop ----------

fn attach_drag_source(ov: &Rc<Overview>, widget: &impl IsA<gtk4::Widget>, address: &str) {
    let drag = gtk4::DragSource::new();
    drag.set_actions(gdk::DragAction::MOVE);
    let addr = address.to_string();
    drag.connect_prepare(move |_, _, _| {
        Some(gdk::ContentProvider::for_value(&glib::Value::from(addr.clone())))
    });
    let ov2 = ov.clone();
    let held = widget.upcast_ref::<gtk4::Widget>().clone();
    drag.connect_drag_begin(move |src, _| {
        ov2.dragging.set(true);
        // The cursor carries the window's own preview, so
        // the drag feels like holding the window itself
        // rather than a bare text label.
        let paintable = gtk4::WidgetPaintable::new(Some(&held));
        let hot_x = (held.width() / 2).max(1);
        let hot_y = (held.height() / 2).max(1);
        src.set_icon(Some(&paintable), hot_x, hot_y);
    });
    let ov3 = ov.clone();
    drag.connect_drag_end(move |_, _, _| ov3.dragging.set(false));
    widget.add_controller(drag);
}

fn attach_drop_target(ov: &Rc<Overview>, card: &GtkBox, target: Rc<dyn Fn() -> i64>) {
    let dt = gtk4::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
    let c = card.clone();
    dt.connect_enter(move |_, _, _| {
        c.add_css_class("ov-drop-hover");
        gdk::DragAction::MOVE
    });
    let c = card.clone();
    dt.connect_leave(move |_| {
        c.remove_css_class("ov-drop-hover");
    });
    let ov2 = ov.clone();
    dt.connect_drop(move |_, value, _, _| {
        let Ok(addr) = value.get::<String>() else {
            return false;
        };
        if addr.is_empty() {
            return false;
        }
        let ws = target();
        hypr::move_window_to_workspace(&addr, ws);
        schedule_refresh(&ov2);
        true
    });
    card.add_controller(dt);
}

// ---------- the workspace strip ----------

const MINI_W: f64 = 176.0;
const MINI_H: f64 = 100.0;

fn rebuild_strip(ov: &Rc<Overview>, rows: &[WsRow], active_addr: &str) {
    clear(&ov.strip);
    // Shrink to fit, the way the reference overview does
    // it: every workspace plus the new-workspace tile
    // stays on screen at once, however many there are.
    // This machine persistently has a dozen workspaces,
    // so fixed-size minis would push the last cards and
    // the + tile off the right edge, unreachable.
    let monitors = hypr::query_monitors();
    let mon = monitors
        .iter()
        .find(|m| m.focused)
        .or_else(|| monitors.first());
    let (mut mini_w, mut mini_h) = (MINI_W, MINI_H);
    if let Some(m) = mon {
        if m.scale > 0.0 {
            let lw = m.width as f64 / m.scale;
            let lh = m.height as f64 / m.scale;
            let count = (rows.len() + 1) as f64;
            let avail = lw - 62.0; // side margins plus a safety sliver
            let fit = (avail - (count - 1.0) * 14.0 - count * 12.0) / count;
            mini_w = fit.clamp(76.0, MINI_W);
            mini_h = mini_w * lh / lw;
        }
    }
    for row in rows {
        ov.strip.append(&ws_card(ov, row, active_addr, mini_w, mini_h));
    }
    // The new-workspace tile: click to go there, or drop a
    // window on it to give that window a workspace of its own.
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("ov-ws-card");
    card.set_valign(gtk4::Align::Start);
    card.set_spacing(6);
    let canvas = Fixed::new();
    canvas.add_css_class("ov-canvas");
    canvas.set_size_request(mini_w as i32, mini_h as i32);
    let plus = Label::new(Some("+"));
    plus.add_css_class("ov-plus");
    canvas.put(&plus, mini_w / 2.0 - 9.0, mini_h / 2.0 - 22.0);
    card.append(&canvas);
    let spacer = Label::new(Some(" "));
    spacer.add_css_class("ov-ws-name");
    card.append(&spacer);
    {
        let ov2 = ov.clone();
        let click = GestureClick::new();
        click.set_button(1);
        click.connect_pressed(move |_, _, _, _| {
            let (rows_now, active_now) = snapshot();
            let target = free_workspace_id(&rows_now, active_now);
            hypr::switch_workspace(target);
            ov2.window.set_visible(false);
        });
        card.add_controller(click);
    }
    {
        let ov2 = ov.clone();
        attach_drop_target(ov, &card, Rc::new(move || {
            let (rows_now, active_now) = snapshot();
            let target = free_workspace_id(&rows_now, active_now);
            ov2.selected.set(target);
            target
        }));
    }
    ov.strip.append(&card);
}

fn ws_card(ov: &Rc<Overview>, row: &WsRow, active_addr: &str, mini_w: f64, mini_h: f64) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("ov-ws-card");
    card.set_valign(gtk4::Align::Start);
    if row.id == ov.selected.get() {
        card.add_css_class("ov-ws-selected");
    }
    card.set_spacing(6);

    let canvas = Fixed::new();
    canvas.add_css_class("ov-canvas");
    canvas.set_size_request(mini_w as i32, mini_h as i32);
    for win in &row.wins {
        let w = (win.rw * mini_w).clamp(10.0, mini_w);
        let h = (win.rh * mini_h).clamp(8.0, mini_h);
        let x = (win.rx * mini_w).clamp(0.0, mini_w - w);
        let y = (win.ry * mini_h).clamp(0.0, mini_h - h);
        let cell: gtk4::Widget = if let Some(tex) = ov.textures.borrow().get(&win.address) {
            match ov.fades.borrow().get(&win.address) {
                Some(prev) => {
                    preview::PreviewView::new_fading(prev.as_ref(), tex, w as i32, h as i32, 3.0)
                        .upcast()
                }
                None => preview::PreviewView::new(tex, w as i32, h as i32, 3.0).upcast(),
            }
        } else {
            let rect = GtkBox::new(Orientation::Horizontal, 0);
            rect.add_css_class("ov-mini-rect");
            if win.address == active_addr {
                rect.add_css_class("ov-mini-rect-live");
            }
            rect.set_size_request(w as i32, h as i32);
            rect.upcast()
        };
        attach_drag_source(ov, &cell, &win.address);
        canvas.put(&cell, x, y);
    }
    card.append(&canvas);

    let name = Label::new(Some(&ws_display_name(row)));
    name.add_css_class("ov-ws-name");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    card.append(&name);

    {
        let ov2 = ov.clone();
        let id = row.id;
        let click = GestureClick::new();
        click.set_button(1);
        click.connect_released(move |_, n_press, _, _| {
            if ov2.dragging.get() {
                return;
            }
            let now = glib::monotonic_time();
            let (last_id, last_time) = ov2.last_strip_click.get();
            let double = n_press >= 2 || (last_id == id && now - last_time < 450_000);
            if double {
                ov2.last_strip_click.set((0, 0));
                hypr::switch_workspace(id);
                ov2.window.set_visible(false);
            } else {
                ov2.last_strip_click.set((id, now));
                ov2.selected.set(id);
                refresh(&ov2);
            }
        });
        card.add_controller(click);
    }
    let drop_id = row.id;
    attach_drop_target(ov, &card, Rc::new(move || drop_id));
    card
}

// ---------- the stage ----------

const CARD_W: f64 = 300.0;

fn rebuild_stage(ov: &Rc<Overview>, rows: &[WsRow], active_addr: &str) {
    clear(&ov.stage);
    let Some(row) = rows.iter().find(|r| r.id == ov.selected.get()) else {
        return;
    };
    if row.wins.is_empty() {
        let empty = Label::new(Some("No windows here."));
        empty.add_css_class("ov-empty");
        empty.set_xalign(0.0);
        ov.stage.append(&empty);
        return;
    }
    // Hand-built rows of three: a FlowBox stretches its
    // children to fill each line, which tore the cards'
    // geometry apart; plain boxes keep every card at its
    // natural size.
    for chunk in row.wins.chunks(3) {
        let line = GtkBox::new(Orientation::Horizontal, 0);
        line.set_spacing(20);
        line.set_valign(gtk4::Align::Start);
        for win in chunk {
            line.append(&win_card(ov, win, active_addr));
        }
        ov.stage.append(&line);
    }
}

fn win_card(ov: &Rc<Overview>, win: &WinRow, _active_addr: &str) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("ov-card");
    card.set_valign(gtk4::Align::Start);
    card.set_spacing(8);

    if let Some(tex) = ov.textures.borrow().get(&win.address).cloned() {
        let aspect = ov
            .aspects
            .borrow()
            .get(&win.address)
            .copied()
            .unwrap_or(16.0 / 10.0);
        let h = (CARD_W / aspect).clamp(84.0, 250.0);
        let view = match ov.fades.borrow().get(&win.address) {
            Some(prev) => {
                preview::PreviewView::new_fading(prev.as_ref(), &tex, CARD_W as i32, h as i32, 10.0)
            }
            None => preview::PreviewView::new(&tex, CARD_W as i32, h as i32, 10.0),
        };
        card.append(&view);
    } else {
        // No capture (yet): the window's real geometry with
        // its app icon, the schematic fallback.
        let preview = Fixed::new();
        preview.set_size_request(CARD_W as i32, 168);
        let w = (win.rw * CARD_W).clamp(52.0, CARD_W);
        let h = (win.rh * 168.0).clamp(34.0, 168.0);
        let x = (win.rx * CARD_W).clamp(0.0, CARD_W - w);
        let y = (win.ry * 168.0).clamp(0.0, 168.0 - h);
        let rect = GtkBox::new(Orientation::Horizontal, 0);
        rect.add_css_class("ov-win-rect");
        rect.set_size_request(w as i32, h as i32);
        let icon = app_icon(&win.class, 36);
        icon.set_hexpand(true);
        icon.set_halign(gtk4::Align::Center);
        icon.set_valign(gtk4::Align::Center);
        rect.append(&icon);
        preview.put(&rect, x, y);
        card.append(&preview);
    }

    let title = Label::new(Some(if win.title.is_empty() {
        &win.class
    } else {
        &win.title
    }));
    title.add_css_class("ov-win-title");
    title.set_xalign(0.0);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(36);
    card.append(&title);

    {
        let ov2 = ov.clone();
        let addr = win.address.clone();
        let click = GestureClick::new();
        click.set_button(1);
        click.connect_released(move |_, _, _, _| {
            if ov2.dragging.get() {
                return;
            }
            hypr::focus_window(&addr);
            ov2.window.set_visible(false);
        });
        card.add_controller(click);
    }
    attach_drag_source(ov, &card, &win.address);
    card
}

// ---------- stylesheet ----------

fn overview_css(t: &Theme) -> String {
    format!(
        "
window.ov-window {{ background: rgba(5, 7, 11, 0.88); }}
.ov-scroll {{ background: transparent; }}
.ov-scroll > viewport {{ background: transparent; }}
.ov-ws-card {{ background: transparent; border-radius: 14px; padding: 6px; border: 2px solid transparent; }}
.ov-ws-selected {{ border-color: {active}; }}
.ov-ws-card.ov-drop-hover {{ border-color: {active}; background: {hover}; }}
.ov-canvas {{ background: rgba(10, 13, 18, 0.55); border-radius: 8px; }}
.ov-mini-rect {{ background: rgba(255, 255, 255, 0.30); border-radius: 3px; }}
.ov-mini-rect-live {{ background: {active}; }}
.ov-ws-name {{ color: {text}; font-size: 12px; font-weight: 600; }}
.ov-plus {{ color: {muted}; font-size: 30px; }}
.ov-card {{ background: transparent; border-radius: 14px; padding: 6px; }}
.ov-card:hover {{ background: {hover}; }}
.ov-win-rect {{ background: {raised}; border-radius: 8px; border: 1px solid rgba(255, 255, 255, 0.16); }}
.ov-win-title {{ color: {text}; font-size: 12.5px; font-weight: 600; }}
.ov-empty {{ color: {muted}; font-size: 13.5px; }}
",
        text = t.text.css(),
        muted = t.text_muted.css(),
        hover = t.hover_rgba,
        raised = t.panel_raised.css(),
        active = t.active.css(),
    )
}
