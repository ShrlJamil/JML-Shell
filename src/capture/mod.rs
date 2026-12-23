//! Screen capture, a port of the Quickshell config's
//! capture module (modules/capture in the old QS config),
//! rebuilt as a shell module at Sahrul's order: a picker bar
//! (Region / Window / Screen / Cancel, hotkeys R, W, F or S,
//! Esc), a fullscreen selection overlay on the focused
//! output, grim capture into ~/Pictures/Screenshots with the
//! PNG copied to the clipboard, a notify-send toast, and a
//! floating thumbnail preview at the bottom right that opens
//! the file on click and fades after 3.5 seconds. The
//! picker's glyphs are Sahrul's own QS assets (the
//! screen-capture folder of the old config), bundled and
//! tinted through the Control Center's glyph machinery the
//! way QS's ColorOverlay tinted them: text colour at rest,
//! the accent on hover.
//!
//! The QS behaviours kept on purpose: the focused output is
//! snapshotted when the capture is triggered, not when grim
//! runs; grim waits a beat after the picker and overlay
//! unmap (250 ms for a screen shot, 120 ms after a
//! selection) so no shell surface photobombs the picture;
//! wl-copy's output is sent to /dev/null because the
//! clipboard daemon it forks would otherwise inherit the
//! result pipe and the capture would never report back;
//! the geometry and output name are validated before they
//! are interpolated into the capture command. One deliberate
//! simplification: Esc during a selection cancels the whole
//! flow (QS could fall back to its still-open picker; here
//! arming a mode closes the picker, so there is nothing to
//! fall back to).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Image, Label,
    Orientation, Overlay,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::control_center::rounded_clip::RoundedClipWidget;
use crate::hypr;
use crate::start_menu::cover_picture::CoverPicture;
use crate::theme::load_theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Region,
    Window,
}

#[derive(Clone)]
struct Hovered {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    class: String,
}

struct SelState {
    mode: Mode,
    monitor: hypr::MonitorInfo,
    clients: Vec<hypr::Client>,
    drag_from: Option<(f64, f64)>,
    drag_to: (f64, f64),
    hovered: Option<Hovered>,
}

impl SelState {
    /// The drag rectangle in overlay-local coordinates.
    fn rect(&self) -> Option<(f64, f64, f64, f64)> {
        let (x0, y0) = self.drag_from?;
        let (x1, y1) = self.drag_to;
        Some((x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()))
    }
}

enum Grab {
    Screen(Option<String>),
    Region(String),
}

struct CaptureUi {
    picker: ApplicationWindow,
    overlay_win: ApplicationWindow,
    area: DrawingArea,
    drag: gtk4::GestureDrag,
    click: gtk4::GestureClick,
    badge: Label,
    picker_imgs: Vec<(Image, &'static str)>,
    sel: Rc<RefCell<Option<SelState>>>,
    preview_win: ApplicationWindow,
    preview_pic: CoverPicture,
    preview_path: Rc<RefCell<PathBuf>>,
    preview_gen: Rc<Cell<u64>>,
    results: async_channel::Sender<PathBuf>,
}

thread_local! {
    static UI: RefCell<Option<Rc<CaptureUi>>> = const { RefCell::new(None) };
}

fn ui(app: &Application) -> Rc<CaptureUi> {
    UI.with(|slot| {
        if let Some(existing) = slot.borrow().as_ref() {
            return existing.clone();
        }
        let built = build(app);
        *slot.borrow_mut() = Some(built.clone());
        built
    })
}

/// Entry point for the `capture <mode>` IPC command.
pub fn handle(app: &Application, mode: &str) {
    match mode {
        "open" | "bar" => open_picker(app),
        "screen" | "fullscreen" => trigger_screen(app),
        "region" => arm(app, Mode::Region),
        "window" => arm(app, Mode::Window),
        _ => {}
    }
}

fn open_picker(app: &Application) {
    let ui = ui(app);
    ui.overlay_win.set_visible(false);
    *ui.sel.borrow_mut() = None;
    crate::panels::close_others("capture");
    // Re-bake picker glyphs at the current palette.
    let t = load_theme();
    for (img, name) in &ui.picker_imgs {
        if let Some(tex) = crate::control_center::glyph(name, t.text) {
            img.set_paintable(Some(&tex));
        }
    }
    ui.picker.set_visible(true);
    ui.picker.grab_focus();
}

fn focused_monitor() -> Option<hypr::MonitorInfo> {
    let monitors = hypr::query_monitors();
    monitors
        .iter()
        .find(|m| m.focused)
        .cloned()
        .or_else(|| monitors.into_iter().next())
}

/// Point a layer window at the output with this connector
/// name; when it cannot be found, fall back to the primary.
fn set_window_output(window: &ApplicationWindow, name: &str) {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    let monitors = display.monitors();
    for i in 0..monitors.n_items() {
        let Some(item) = monitors.item(i) else { continue };
        let Ok(monitor) = item.downcast::<gtk4::gdk::Monitor>() else {
            continue;
        };
        if monitor.connector().map(|c| c.as_str() == name).unwrap_or(false) {
            window.set_monitor(Some(&monitor));
            return;
        }
    }
    crate::pin_to_primary(window);
}

fn valid_output(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn trigger_screen(app: &Application) {
    let ui = ui(app);
    // Snapshot the focused output now, QS-style: the shot
    // targets the screen that was active when the user asked.
    let output = focused_monitor()
        .map(|m| m.name)
        .filter(|n| valid_output(n));
    ui.picker.set_visible(false);
    ui.overlay_win.set_visible(false);
    *ui.sel.borrow_mut() = None;
    schedule_grab(ui, Grab::Screen(output), 250);
}

fn arm(app: &Application, mode: Mode) {
    let ui = ui(app);
    let Some(monitor) = focused_monitor() else {
        return;
    };
    let clients = if mode == Mode::Window {
        hypr::query_clients()
    } else {
        Vec::new()
    };
    ui.picker.set_visible(false);
    crate::panels::close_others("capture");
    set_window_output(&ui.overlay_win, &monitor.name);
    *ui.sel.borrow_mut() = Some(SelState {
        mode,
        monitor,
        clients,
        drag_from: None,
        drag_to: (0.0, 0.0),
        hovered: None,
    });
    ui.area.set_cursor_from_name(Some(match mode {
        Mode::Region => "crosshair",
        Mode::Window => "pointer",
    }));
    ui.badge.set_visible(false);
    ui.overlay_win.set_visible(true);
    ui.overlay_win.grab_focus();
    ui.area.queue_draw();
}

fn cancel(ui: &Rc<CaptureUi>) {
    ui.overlay_win.set_visible(false);
    *ui.sel.borrow_mut() = None;
}

fn complete_region(ui: &Rc<CaptureUi>) {
    let geo = {
        let sel = ui.sel.borrow();
        let Some(sel) = sel.as_ref() else { return };
        let Some((x, y, w, h)) = sel.rect() else { return };
        if w < 2.0 || h < 2.0 {
            drop(sel);
            cancel(ui);
            return;
        }
        format!(
            "{},{} {}x{}",
            sel.monitor.x + x.round() as i32,
            sel.monitor.y + y.round() as i32,
            w.round() as i32,
            h.round() as i32
        )
    };
    ui.overlay_win.set_visible(false);
    *ui.sel.borrow_mut() = None;
    schedule_grab(ui.clone(), Grab::Region(geo), 120);
}

fn complete_window(ui: &Rc<CaptureUi>, hov: &Hovered) {
    let geo = format!("{},{} {}x{}", hov.x, hov.y, hov.w, hov.h);
    ui.overlay_win.set_visible(false);
    *ui.sel.borrow_mut() = None;
    schedule_grab(ui.clone(), Grab::Region(geo), 120);
}

/// Run grim after a short unmap delay, on a blocking thread;
/// the resulting path comes back over the results channel
/// and raises the preview thumbnail.
fn schedule_grab(ui: Rc<CaptureUi>, grab: Grab, delay_ms: u64) {
    glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
        let grab_cmd = match &grab {
            Grab::Region(geo) => format!("grim -g \"{geo}\" \"$f\""),
            Grab::Screen(Some(out)) => format!("grim -o \"{out}\" \"$f\""),
            Grab::Screen(None) => "grim \"$f\"".to_string(),
        };
        let cmd = format!(
            "export WAYLAND_DISPLAY=${{WAYLAND_DISPLAY:-wayland-1}}; \
             export XDG_RUNTIME_DIR=${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}; \
             mkdir -p ~/Pictures/Screenshots && \
             f=~/Pictures/Screenshots/Screenshot_$(date +%Y%m%d_%H%M%S).png && \
             {grab_cmd} && wl-copy --type image/png < \"$f\" >/dev/null 2>&1 && \
             {{ command -v notify-send >/dev/null 2>&1 && notify-send \
             -a \"Screenshot\" -i \"$f\" -t 4000 \
             -h string:x-canonical-private-synchronous:screenshot \
             \"Screenshot saved\" \"Copied to clipboard\"; true; }} && echo \"$f\""
        );
        let tx = ui.results.clone();
        gtk4::gio::spawn_blocking(move || {
            if let Ok(out) = Command::new("sh").arg("-c").arg(&cmd).output() {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    if let Some(line) = text.lines().last() {
                        let path = line.trim();
                        if !path.is_empty() {
                            let _ = tx.send_blocking(PathBuf::from(path));
                        }
                    }
                }
            }
        });
    });
}

fn show_preview(ui: &Rc<CaptureUi>, path: PathBuf) {
    *ui.preview_path.borrow_mut() = path.clone();
    ui.preview_pic.set_wallpaper(&path);
    ui.preview_win.set_visible(true);
    let generation = ui.preview_gen.get() + 1;
    ui.preview_gen.set(generation);
    let ui2 = ui.clone();
    glib::timeout_add_local_once(Duration::from_millis(3500), move || {
        if ui2.preview_gen.get() == generation {
            ui2.preview_win.set_visible(false);
        }
    });
}

/// The window under a global point, QS's rule: on the
/// overlay's monitor and its active workspace, mapped and
/// not hidden, the lowest focus-history id wins.
fn window_at(sel: &SelState, gx: i32, gy: i32) -> Option<Hovered> {
    let mut best: Option<(&hypr::Client, i64)> = None;
    for c in &sel.clients {
        if !c.mapped || c.hidden || c.monitor != sel.monitor.id {
            continue;
        }
        if c.workspace.id != sel.monitor.active_workspace.id {
            continue;
        }
        let (x, y) = (c.at[0], c.at[1]);
        let (w, h) = (c.size[0], c.size[1]);
        if gx < x || gx >= x + w || gy < y || gy >= y + h {
            continue;
        }
        if best.map(|(_, fh)| c.focus_history < fh).unwrap_or(true) {
            best = Some((c, c.focus_history));
        }
    }
    best.map(|(c, _)| Hovered {
        x: c.at[0],
        y: c.at[1],
        w: c.size[0],
        h: c.size[1],
        class: c.class.clone(),
    })
}

/// Position the badge label inside the overlay: under the
/// rect when that fits, above it otherwise (QS's rule), and
/// clamped to the overlay's left edge at the rect's x.
fn place_badge(
    ui: &Rc<CaptureUi>,
    text: &str,
    rx: f64,
    ry: f64,
    _rw: f64,
    rh: f64,
    area_w: i32,
    area_h: i32,
) {
    ui.badge.set_text(text);
    ui.badge.set_visible(true);
    // The badge's own size is only known once it is laid out;
    // estimate from its text at 12px plus the CSS padding.
    let bw = (text.chars().count() as f64 * 7.2 + 17.0) as i32;
    let bh = 27;
    let x = (rx as i32).clamp(0, (area_w - bw).max(0));
    let below = ry + rh + 8.0;
    let y = if below + bh as f64 <= area_h as f64 {
        below as i32
    } else {
        ((ry - bh as f64 - 8.0).max(0.0)) as i32
    };
    ui.badge.set_margin_start(x);
    ui.badge.set_margin_top(y);
}

fn rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
    cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
    cr.arc(x + r, y + r, r, pi, 3.0 * pi / 2.0);
    cr.close_path();
}

fn draw_overlay(sel: &SelState, cr: &gtk4::cairo::Context, w: i32, h: i32) {
    let t = load_theme();
    let (pr, pg, pb) = (
        t.panel_bg.0 as f64 / 255.0,
        t.panel_bg.1 as f64 / 255.0,
        t.panel_bg.2 as f64 / 255.0,
    );
    cr.set_source_rgba(pr, pg, pb, 0.35);
    let _ = cr.paint();
    let (ar, ag, ab) = (
        t.seed.0 as f64 / 255.0,
        t.seed.1 as f64 / 255.0,
        t.seed.2 as f64 / 255.0,
    );
    let paint_rect = |cr: &gtk4::cairo::Context, x: f64, y: f64, rw: f64, rh: f64| {
        cr.set_source_rgba(ar, ag, ab, 0.15);
        cr.rectangle(x, y, rw, rh);
        let _ = cr.fill_preserve();
        cr.set_source_rgb(ar, ag, ab);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
    };
    match sel.mode {
        Mode::Region => {
            if let Some((x, y, rw, rh)) = sel.rect() {
                if rw > 0.0 && rh > 0.0 {
                    paint_rect(cr, x, y, rw, rh);
                }
            }
        }
        Mode::Window => {
            if let Some(hov) = &sel.hovered {
                paint_rect(
                    cr,
                    (hov.x - sel.monitor.x) as f64,
                    (hov.y - sel.monitor.y) as f64,
                    hov.w as f64,
                    hov.h as f64,
                );
            }
        }
    }
    let _ = (w, h);
}

fn picker_button(glyph_name: &'static str, label: &str, size: i32) -> (Button, Image) {
    let btn = Button::new();
    btn.add_css_class("cap-btn");
    btn.set_focusable(false);
    let vb = GtkBox::new(Orientation::Vertical, 3);
    let t = load_theme();
    let img = Image::new();
    img.set_pixel_size(size);
    img.set_halign(gtk4::Align::Center);
    if let Some(tex) = crate::control_center::glyph(glyph_name, t.text) {
        img.set_paintable(Some(&tex));
    }
    // QS's ColorOverlay followed the hover; ours swaps the
    // baked tint (the label follows through the button's
    // :hover colour in CSS).
    let motion = gtk4::EventControllerMotion::new();
    let img2 = img.clone();
    motion.connect_enter(move |_, _, _| {
        // Bake at hover time so theme moves apply live.
        let t = load_theme();
        if let Some(tex) = crate::control_center::glyph(glyph_name, t.active) {
            img2.set_paintable(Some(&tex));
        }
    });
    let img3 = img.clone();
    motion.connect_leave(move |_| {
        let t = load_theme();
        if let Some(tex) = crate::control_center::glyph(glyph_name, t.text) {
            img3.set_paintable(Some(&tex));
        }
    });
    btn.add_controller(motion);
    vb.append(&img);
    let l = Label::new(Some(label));
    l.add_css_class("cap-btn-label");
    l.set_halign(gtk4::Align::Center);
    vb.append(&l);
    btn.set_child(Some(&vb));
    (btn, img)
}

fn layer_window(app: &Application, namespace: &str) -> ApplicationWindow {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Capture")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    window.set_namespace(Some(namespace));
    window.set_layer(Layer::Overlay);
    window
}

fn build(app: &Application) -> Rc<CaptureUi> {
    // ---------- picker ----------
    let picker = layer_window(app, "jml-capture-picker");
    crate::pin_to_primary(&picker);
    picker.set_anchor(Edge::Left, true);
    picker.set_anchor(Edge::Right, true);
    picker.set_anchor(Edge::Top, true);
    picker.set_anchor(Edge::Bottom, false);
    picker.set_margin(Edge::Top, 12);
    picker.set_keyboard_mode(KeyboardMode::Exclusive);
    let card = GtkBox::new(Orientation::Horizontal, 6);
    card.add_css_class("cap-card");
    card.set_halign(gtk4::Align::Center);
    let (region_btn, region_img) = picker_button("capture-region", "Region", 20);
    let (window_btn, window_img) = picker_button("capture-window", "Window", 20);
    // QS drew the screen glyph a touch smaller (19 against
    // 20): its fullscreen mark is visually denser.
    let (screen_btn, screen_img) = picker_button("capture-screen", "Screen", 19);
    let (cancel_btn, cancel_img) = picker_button("capture-cancel", "Cancel", 20);
    card.append(&region_btn);
    card.append(&window_btn);
    card.append(&screen_btn);
    card.append(&cancel_btn);
    picker.set_child(Some(&card));

    // ---------- selection overlay ----------
    let overlay_win = layer_window(app, "jml-capture-overlay");
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        overlay_win.set_anchor(edge, true);
    }
    overlay_win.set_keyboard_mode(KeyboardMode::Exclusive);
    // Ignore the bar's exclusive zone: the overlay must
    // cover the whole output or the window selector box
    // shifts by the bar's thickness.
    overlay_win.set_exclusive_zone(-1);
    let area = DrawingArea::new();
    area.set_hexpand(true);
    area.set_vexpand(true);
    let badge = Label::new(None);
    badge.add_css_class("cap-badge");
    badge.set_halign(gtk4::Align::Start);
    badge.set_valign(gtk4::Align::Start);
    badge.set_visible(false);
    let overlay = Overlay::new();
    overlay.set_child(Some(&area));
    overlay.add_overlay(&badge);
    overlay_win.set_child(Some(&overlay));

    // ---------- preview ----------
    // CoverPicture, not GtkPicture: a Picture reports its
    // texture's intrinsic size as its natural size, which
    // blew this window up to the screenshot's full
    // resolution (the lesson the start menu learned first).
    let preview_pic = CoverPicture::new();
    preview_pic.set_fixed_width(180);
    preview_pic.set_size_request(180, 112);
    let clip = RoundedClipWidget::new_with_radius(&preview_pic, 16.0);
    let preview_win = layer_window(app, "jml-capture-preview");
    crate::pin_to_primary(&preview_win);
    preview_win.set_anchor(Edge::Left, true);
    preview_win.set_anchor(Edge::Bottom, true);
    preview_win.set_anchor(Edge::Right, false);
    preview_win.set_anchor(Edge::Top, false);
    preview_win.set_margin(Edge::Left, 24);
    // Bottom left, at Sahrul's order: the corner opposite
    // the notification banners, so the plain 24px QS
    // margin applies again.
    preview_win.set_margin(Edge::Bottom, 24);
    preview_win.set_keyboard_mode(KeyboardMode::None);
    preview_win.set_child(Some(&clip));

    let drag = gtk4::GestureDrag::new();
    let click = gtk4::GestureClick::new();
    let (tx, rx) = async_channel::unbounded::<PathBuf>();
    let ui = Rc::new(CaptureUi {
        picker,
        overlay_win,
        area,
        drag: drag.clone(),
        click: click.clone(),
        badge,
        picker_imgs: vec![
            (region_img, "capture-region"),
            (window_img, "capture-window"),
            (screen_img, "capture-screen"),
            (cancel_img, "capture-cancel"),
        ],
        sel: Rc::new(RefCell::new(None)),
        preview_win,
        preview_pic,
        preview_path: Rc::new(RefCell::new(PathBuf::new())),
        preview_gen: Rc::new(Cell::new(0)),
        results: tx,
    });

    {
        let ui2 = ui.clone();
        glib::MainContext::default().spawn_local(async move {
            while let Ok(path) = rx.recv().await {
                show_preview(&ui2, path);
            }
        });
    }

    crate::panels::register("capture", {
        let ui2 = ui.clone();
        Rc::new(move || {
            ui2.picker.set_visible(false);
            ui2.overlay_win.set_visible(false);
            *ui2.sel.borrow_mut() = None;
        })
    });
    crate::panels::track_window("capture", &ui.overlay_win);
    crate::panels::track_window("capture", &ui.picker);

    // Picker wiring.
    {
        let app2 = app.clone();
        region_btn.connect_clicked(move |_| arm(&app2, Mode::Region));
    }
    {
        let app2 = app.clone();
        window_btn.connect_clicked(move |_| arm(&app2, Mode::Window));
    }
    {
        let app2 = app.clone();
        screen_btn.connect_clicked(move |_| trigger_screen(&app2));
    }
    {
        let ui2 = ui.clone();
        cancel_btn.connect_clicked(move |_| ui2.picker.set_visible(false));
    }
    {
        let app2 = app.clone();
        let ui2 = ui.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk4::gdk::Key;
            match key {
                Key::Escape => {
                    ui2.picker.set_visible(false);
                    glib::Propagation::Stop
                }
                Key::r | Key::R => {
                    arm(&app2, Mode::Region);
                    glib::Propagation::Stop
                }
                Key::w | Key::W => {
                    arm(&app2, Mode::Window);
                    glib::Propagation::Stop
                }
                Key::f | Key::F | Key::s | Key::S => {
                    trigger_screen(&app2);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        ui.picker.add_controller(keys);
    }

    // Overlay drawing.
    {
        let sel = ui.sel.clone();
        ui.area.set_draw_func(move |_, cr, w, h| {
            if let Some(sel) = sel.borrow().as_ref() {
                draw_overlay(sel, cr, w, h);
            }
        });
    }
    // Region drag: begin and end on the drag gesture, the
    // live rectangle follows the motion controller below.
    {
        let ui2 = ui.clone();
        drag.connect_drag_begin(move |_, x, y| {
            let mut sel = ui2.sel.borrow_mut();
            if let Some(sel) = sel.as_mut() {
                if sel.mode == Mode::Region {
                    sel.drag_from = Some((x, y));
                    sel.drag_to = (x, y);
                }
            }
            ui2.area.queue_draw();
        });
        ui.area.add_controller(drag.clone());
    }
    {
        let ui2 = ui.clone();
        drag.connect_drag_end(move |_, ox, oy| {
            let from = {
                let sel = ui2.sel.borrow();
                sel.as_ref().and_then(|s| s.drag_from)
            };
            if let Some((x0, y0)) = from {
                let mut sel = ui2.sel.borrow_mut();
                if let Some(sel) = sel.as_mut() {
                    sel.drag_to = (x0 + ox, y0 + oy);
                }
                drop(sel);
                complete_region(&ui2);
            }
        });
    }
    {
        let ui2 = ui.clone();
        let motion = gtk4::EventControllerMotion::new();
        motion.connect_motion(move |_, x, y| {
            let mut changed = false;
            let mut badge_spec: Option<(String, f64, f64, f64, f64)> = None;
            {
                let mut sel = ui2.sel.borrow_mut();
                if let Some(sel) = sel.as_mut() {
                    match sel.mode {
                        Mode::Region => {
                            if sel.drag_from.is_some() {
                                sel.drag_to = (x, y);
                                changed = true;
                                if let Some((rx, ry, rw, rh)) = sel.rect() {
                                    badge_spec = Some((
                                        format!(
                                            "{} × {}",
                                            rw.round() as i32,
                                            rh.round() as i32
                                        ),
                                        rx, ry, rw, rh,
                                    ));
                                }
                            }
                        }
                        Mode::Window => {
                            let gx = sel.monitor.x + x.round() as i32;
                            let gy = sel.monitor.y + y.round() as i32;
                            let hov = window_at(sel, gx, gy);
                            if hov.as_ref().map(|h| (h.x, h.y, h.w, h.h))
                                != sel.hovered.as_ref().map(|h| (h.x, h.y, h.w, h.h))
                            {
                                changed = true;
                            }
                            if let Some(h) = &hov {
                                badge_spec = Some((
                                    format!("{} — {} × {}", h.class, h.w, h.h),
                                    (h.x - sel.monitor.x) as f64,
                                    (h.y - sel.monitor.y) as f64,
                                    h.w as f64,
                                    h.h as f64,
                                ));
                            }
                            sel.hovered = hov;
                        }
                    }
                }
            }
            match badge_spec {
                Some((text, rx, ry, rw, rh)) => {
                    place_badge(
                        &ui2,
                        &text,
                        rx,
                        ry,
                        rw,
                        rh,
                        ui2.area.width(),
                        ui2.area.height(),
                    );
                }
                None => ui2.badge.set_visible(false),
            }
            if changed {
                ui2.area.queue_draw();
            }
        });
        ui.area.add_controller(motion);
    }
    // Window mode completes on the press itself (QS's
    // click), with the hovered window from the motion
    // handler. The gesture is disabled in region mode.
    {
        let ui2 = ui.clone();
        click.connect_pressed(move |_, _, x, y| {
            let hov = {
                let mut sel = ui2.sel.borrow_mut();
                match sel.as_mut() {
                    Some(sel) if sel.mode == Mode::Window => {
                        let gx = sel.monitor.x + x.round() as i32;
                        let gy = sel.monitor.y + y.round() as i32;
                        let hov = window_at(sel, gx, gy);
                        sel.hovered = hov.clone();
                        hov
                    }
                    _ => None,
                }
            };
            if let Some(hov) = hov {
                complete_window(&ui2, &hov);
            }
        });
        ui.area.add_controller(click.clone());
    }
    // Esc cancels the selection outright.
    {
        let ui2 = ui.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                cancel(&ui2);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        ui.overlay_win.add_controller(keys);
    }
    // Preview click opens the file.
    {
        let ui2 = ui.clone();
        let click = gtk4::GestureClick::new();
        click.connect_released(move |_, _, _, _| {
            let path = ui2.preview_path.borrow().clone();
            if !path.as_os_str().is_empty() {
                let _ = Command::new("xdg-open").arg(&path).spawn();
            }
            ui2.preview_gen.set(ui2.preview_gen.get() + 1);
            ui2.preview_win.set_visible(false);
        });
        ui.preview_win.add_controller(click);
    }

    ui
}
