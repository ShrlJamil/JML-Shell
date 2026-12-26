//! The bottom bar itself: the layer-shell window
//! on the primary monitor, its generated CSS, and
//! the assembly of every surface that lives on
//! it — the start button at the left end (its tiles
//! are the workspace indicator), the centred task
//! group, the media
//! chip, and the right status cluster — plus the
//! live application of the Bar settings page
//! (mode, transparency, height, icon size, widget
//! visibility, fullscreen autohide).
//!
//! Submodules hold the bar's surfaces:
//! tasks (the centred
//! group), status (the right cluster), popovers
//! (clock/calendar).

pub mod left;
pub mod popovers;
pub mod status;
pub mod tasks;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CenterBox, CssProvider, Image, Label,
    Orientation,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::apps::{State, collect_apps, load_launch_counts, load_pins, load_search_history};
use crate::assets::{
    asset_texture, asset_texture_tinted, start_icon_workspace_texture, tint_key,
    volume_texture,
};
use crate::hypr::{Client, HyprEvent};
use crate::{
    SHELL_CSS, capture, clipboard, cmd_out, cmd_run, control_center, hypr, ipc, overview, panels,
    pin_to_primary, settings, start_menu, superkey, tray, wallpaper,
};
use left::{TitleColumn, build_title_column, update_title};
use status::{
    build_mic_button, build_status_cluster, start_battery_alerts, start_volume_watcher,
    update_clock,
};
use tasks::refresh;

pub(crate) const BAR_HEIGHT: i32 = 48;

thread_local! {
    static BAR_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    /// The bar widgets whose glyphs are baked textures
    /// (microphone, battery, the status cluster): a
    /// palette regeneration pokes them through
    /// refresh_bar_theme so they re-bake under the new
    /// colours immediately.
    static BAR_REFRESHERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
}
/// The bar family's colours, generated from the current
/// theme so the bar follows the wallpaper like the
/// panels do: the bar itself wears the panels' own
/// background colour (the Control Center's and the
/// start menu's), its floating cards the same, the
/// task menu one step up, and every foreground and
/// hover overlay derives from the theme's text colour
/// (near-white in dark mode, near-black in light) with
/// the accent for the open Control Center pill.
/// Reloaded by refresh_bar_theme whenever the palette
/// regenerates.
fn bar_css(t: &crate::theme::Theme) -> String {
    let rgba = |c: crate::theme::Rgb, a: f32| format!("rgba({},{},{},{a})", c.0, c.1, c.2);
    // The Bar page's draft settings ride along in the
    // generated CSS: background alpha when transparency
    // is on, and rounded corners in float / island mode.
    let cfg = crate::barcfg::get();
    let mode = crate::theme::surface_mode();
    let bar_bg_css = if mode == crate::theme::SurfaceMode::Opaque {
        t.panel_bg.css()
    } else {
        // The Appearance Transparency slider drives
        // the alpha in every see-through material.
        rgba(t.panel_bg, mode.panel_alpha() as f32)
    };
    // Backdrop blur only for the blur materials.
    // Opaque and Transparent must not blur at all.
    let backdrop = if mode.blur_variant().is_some() {
        "backdrop-filter: blur(12px);"
    } else {
        ""
    };
    let bar_radius = match cfg.mode {
        crate::barcfg::BarMode::Attached => 0,
        _ => 18,
    };
    format!(
        "
window.bar-window {{ background-color: {bar_bg}; border-radius: {bar_radius}px; color: {text}; }}
window.bar-window.bar-island {{ background-color: transparent; }}
window.bar-window.bar-attached {{ {backdrop} border-top: 1px solid rgba(255,255,255,0.22); box-shadow: inset 0 1px 0 rgba(255,255,255,0.10); }}
.bar-upload-field {{ background-color: {panel_solid}; border-radius: 18px; padding: 10px 22px; }}
.bar-upload-label {{ color: {text}; font-size: 14px; font-weight: 700; }}
.bar-upload-label-v {{ transform: rotate(-90deg); }}
.bar-island-surface {{ background-color: {bar_bg}; {backdrop} border-radius: 18px; padding: 4px 12px; border-top: 1px solid rgba(255,255,255,0.22); box-shadow: inset 0 1px 0 rgba(255,255,255,0.10); }}
.bar-island-surface-v {{ padding: 12px 4px; }}
popover.task-menu > contents {{ background-color: {bar_surface}; }}
.osd-card {{ background-color: {bar_bg}; }}
button.media-chip-btn {{ background-color: {sunken}; }}
button.media-chip-btn:hover {{ background-color: {bar_surface}; }}
button.media-chip-btn:active {{ background-color: {bar_surface}; }}
.tray-card {{ background-color: {bar_bg}; }}
.bar-clock-hour {{ color: {icon}; font-size: 16px; font-weight: 700; }}
.bar-clock-min {{ color: {icon}; font-size: 16px; font-weight: 700; }}
.ws-name {{ color: {text}; }}
.win-title-sm {{ color: {text}; }}
.tray-menu-row {{ background-image: none; background-color: transparent; border: none; box-shadow: none; }}
.tray-icon-btn {{ background-image: none; background-color: transparent; border: none; box-shadow: none; }}
.tray-menu-row label {{ color: {text}; }}
.osd-label {{ color: {text}; }}
.flat-btn:hover {{ background: {hover}; }}
.flat-btn:active {{ background: {pressed}; }}
.task-button:hover {{ background: {task_hover}; }}
.tray-icon-btn:hover {{ background-color: {soft}; }}
.tray-menu-row:hover {{ background-color: {soft}; }}
.tray-menu-sep {{ background-color: {sep}; }}
.dot-run {{ background: {run}; }}
.dot-focus {{ background: {text}; }}
.flat-btn.cc-open {{ background: {open}; }}
.flat-btn.cc-open:hover {{ background: {open_hover}; }}
levelbar.osd-level block.filled {{ background-color: {text}; }}
levelbar.osd-level block.empty {{ background-color: {empty}; }}
",
        bar_bg = bar_bg_css,
        panel_solid = t.panel_bg.css(),
        bar_radius = bar_radius,
        bar_surface = t.panel_surface.css(),
        sunken = t.sunken.css(),
        text = t.text.css(),
        icon = t.icon.css(),
        hover = rgba(t.text, 0.12),
        pressed = rgba(t.text, 0.18),
        task_hover = rgba(t.text, 0.10),
        soft = rgba(t.text, 0.08),
        sep = rgba(t.text, 0.12),
        run = rgba(t.text, 0.40),
        open = rgba(t.active, 0.40),
        open_hover = rgba(t.active, 0.50),
        empty = rgba(t.text, 0.18),
    )
}

/// Repaint the bar family with the theme the palette
/// generator just produced; the palette module calls
/// this on every regeneration.
pub(crate) fn refresh_bar_theme() {
    // Wallpaper and display changes reset Hyprland's
    // blur variant and layer rules; re-assert the
    // surface mode so Frosted stays Frosted.
    crate::theme::apply_surface_mode(crate::theme::surface_mode());
    crate::control_center::refresh_dynamic_icons();
    BAR_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            let css = format!("{}\n{}", bar_css(&crate::theme::load_theme()), SHELL_CSS);
            provider.load_from_data(&css);
        }
    });
    BAR_REFRESHERS.with(|list| {
        for f in list.borrow().iter() {
            f();
        }
    });
    crate::tray::refresh_icons();
    crate::media::poke_chip_refresh();
}

/// The live bar's moving parts, registered by build_bar
/// so the Settings Bar page can reshape the bar without
/// a restart.
struct BarUi {
    window: ApplicationWindow,
    bar: CenterBox,
    cap: crate::cap_slot::CapSlotWidget,
    cc_pill: GtkBox,
    cc_wifi: Image,
    cc_volume: Image,
    cc_battery: Image,
    cc_battery_refresh: Rc<dyn Fn()>,
    rec_orient: Rc<dyn Fn(bool)>,
    clock_box: GtkBox,
    clock_min: Label,
    mic: Button,
    clock: Button,
    state: Rc<RefCell<State>>,
    tasks: GtkBox,
    start_box: GtkBox,
    center_zone: GtkBox,
    system_zone: GtkBox,
    spacer_left: GtkBox,
    spacer_right: GtkBox,
    zone_group: gtk4::SizeGroup,
    zone_push: GtkBox,
    menu_button: Button,
    title: TitleColumn,
}

thread_local! {
    static BAR_UI: RefCell<Option<BarUi>> = const { RefCell::new(None) };
}

/// Apply the Bar page's settings to the live bar: the
/// generated CSS (alpha + corner radius), the layer
/// anchors and margins for the mode, the height, the
/// widget visibility toggles, and a task rebuild for
/// the icon size.
/// Re-render the bar's task icons from the current
/// icon theme: the Settings Icons page calls this
/// after switching packs, and the IconTheme changed
/// signal lands here too, so a theme change made
/// anywhere re-bakes the bar's cached app icons.
pub(crate) fn refresh_app_icons() {
    BAR_UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else {
            return;
        };
        ui.state.borrow().icon_textures.borrow_mut().clear();
        refresh(&ui.state, &ui.tasks);
    });
}

/// The start button's centre in its monitor's frame,
/// with the monitor's logical size: the start menu
/// seats its card on the button, wherever the bar's
/// position and mode have put it (an island's left
/// end moves with its content, so the seat is read
/// from the live allocation, not assumed).
pub(crate) fn start_button_seat() -> Option<(i32, i32, i32, i32)> {
    BAR_UI.with(|slot| {
        let slot = slot.borrow();
        let ui = slot.as_ref()?;
        let geo = ui.window.monitor()?.geometry();
        let bounds = ui.menu_button.compute_bounds(&ui.window)?;
        let cx = crate::panels::bar_axis_offset(&ui.window, &geo, true)
            + (bounds.x() + bounds.width() / 2.0).round() as i32;
        let cy = crate::panels::bar_axis_offset(&ui.window, &geo, false)
            + (bounds.y() + bounds.height() / 2.0).round() as i32;
        Some((cx, cy, geo.width(), geo.height()))
    })
}

pub(crate) fn apply_bar_settings() {
    let cfg = crate::barcfg::get();
    refresh_bar_theme();
    BAR_UI.with(|slot| {
        let slot = slot.borrow();
        let Some(ui) = slot.as_ref() else {
            return;
        };
        // Anchors and margins for the mode on the
        // edge the position names: Attached flush,
        // Float inset on every side, Island released
        // along the bar's long axis so it shrinks to
        // a centred segment.
        {
            use crate::barcfg::BarMode as M;
            use crate::barcfg::BarPos as P;
            let edge_m = if cfg.mode == M::Attached { 0 } else { 10 };
            let side_m = if cfg.mode == M::Float { 10 } else { 0 };
            // Island used to release the long-axis anchors
            // and trust the compositor to centre the
            // shrink-wrapped surface. That held on the
            // development machine but not everywhere (a
            // fresh install elsewhere sat at the left
            // edge), so the window now always spans the
            // monitor and GTK centres the island inside
            // it; the window paints nothing in island
            // mode and its input region follows the
            // island (see build_bar).
            let span = true;
            match cfg.position {
                P::Bottom | P::Top => {
                    let bottom = cfg.position == P::Bottom;
                    ui.window.set_anchor(Edge::Left, span);
                    ui.window.set_anchor(Edge::Right, span);
                    ui.window.set_anchor(Edge::Bottom, bottom);
                    ui.window.set_anchor(Edge::Top, !bottom);
                    ui.window.set_margin(Edge::Left, side_m);
                    ui.window.set_margin(Edge::Right, side_m);
                    ui.window
                        .set_margin(if bottom { Edge::Bottom } else { Edge::Top }, edge_m);
                    ui.window
                        .set_margin(if bottom { Edge::Top } else { Edge::Bottom }, 0);
                }
                P::Left | P::Right => {
                    let left = cfg.position == P::Left;
                    ui.window.set_anchor(Edge::Top, span);
                    ui.window.set_anchor(Edge::Bottom, span);
                    ui.window.set_anchor(Edge::Left, left);
                    ui.window.set_anchor(Edge::Right, !left);
                    ui.window.set_margin(Edge::Top, side_m);
                    ui.window.set_margin(Edge::Bottom, side_m);
                    ui.window
                        .set_margin(if left { Edge::Left } else { Edge::Right }, edge_m);
                    ui.window
                        .set_margin(if left { Edge::Right } else { Edge::Left }, 0);
                }
            }
        }
        // Orientation: the whole bar reflows along
        // its edge. The CenterBox and every zone flip
        // together, the clock pair stacks, the
        // the Control Center pill stacks.
        let vertical = cfg.vertical();
        let orient = if vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        };
        ui.bar.set_orientation(orient);
        if vertical {
            ui.bar.set_size_request(cfg.height, -1);
            ui.bar.set_margin_start(4);
            ui.bar.set_margin_end(4);
            ui.bar.set_margin_top(12);
            ui.bar.set_margin_bottom(12);
        } else {
            ui.bar.set_margin_start(12);
            ui.bar.set_margin_end(12);
            ui.bar.set_margin_top(4);
            ui.bar.set_margin_bottom(4);
        }
        {
            let island = cfg.mode == crate::barcfg::BarMode::Island;
            if island {
                ui.window.add_css_class("bar-island");
                ui.window.remove_css_class("bar-attached");
                ui.bar.add_css_class("bar-island-surface");
                if vertical {
                    ui.bar.add_css_class("bar-island-surface-v");
                } else {
                    ui.bar.remove_css_class("bar-island-surface-v");
                }
                ui.bar.set_margin_start(0);
                ui.bar.set_margin_end(0);
                ui.bar.set_margin_top(0);
                ui.bar.set_margin_bottom(0);
                if vertical {
                    ui.bar.set_halign(gtk4::Align::Fill);
                    ui.bar.set_hexpand(true);
                    ui.bar.set_valign(gtk4::Align::Center);
                    ui.bar.set_vexpand(false);
                } else {
                    ui.bar.set_halign(gtk4::Align::Center);
                    ui.bar.set_hexpand(false);
                    ui.bar.set_valign(gtk4::Align::Fill);
                    ui.bar.set_vexpand(true);
                }
            } else {
                ui.window.remove_css_class("bar-island");
                ui.window.add_css_class("bar-attached");
                ui.bar.remove_css_class("bar-island-surface");
                ui.bar.remove_css_class("bar-island-surface-v");
                ui.bar.set_halign(gtk4::Align::Fill);
                ui.bar.set_hexpand(true);
                ui.bar.set_valign(gtk4::Align::Fill);
                ui.bar.set_vexpand(true);
            }
        }
        ui.start_box.set_orientation(orient);
        ui.title.column.set_visible(!vertical && cfg.show_window_title);
        update_title(&ui.state, &ui.title);
        if let Some(mb) = ui.menu_button.parent() {
            if let Ok(mb) = mb.downcast::<GtkBox>() {
                mb.set_orientation(orient);
            }
        }
        ui.zone_group.set_mode(if vertical {
            gtk4::SizeGroupMode::Vertical
        } else {
            gtk4::SizeGroupMode::Horizontal
        });
        // The shadow room above the island is not
        // bar height: reserve only the bar itself
        // plus its edge margin, or windows keep a
        // wider gap than before.
        {
            use crate::barcfg::BarMode as M;
            let edge_m = if cfg.mode == M::Attached { 0 } else { 10 };
            // Reserve the bar's own thickness plus its
            // edge margin. Hyprland's gaps_out stays
            // on top of that, the same breathing room
            // windows get from every screen edge.
            // Every mode reserves the bar height plus
            // its edge margin. The island's shadow
            // room above it is not bar height.
            let reserve = cfg.height + edge_m + if cfg.mode == M::Attached { 10 } else { 0 };
            ui.window.set_exclusive_zone(reserve);
        }
        ui.zone_push.set_hexpand(!vertical);
        ui.zone_push.set_vexpand(vertical);
        ui.menu_button.set_hexpand(vertical);
        ui.center_zone.set_orientation(orient);
        ui.tasks.set_orientation(orient);
        ui.system_zone.set_orientation(orient);
        // A CenterBox hands each side zone the whole
        // region on its side of the centre, and the
        // zone's own alignment along the bar's axis
        // decides where its cluster sits inside that
        // region. The system zone was built valign
        // Centre (its cross axis while horizontal);
        // turned vertical that same centre alignment
        // floats the whole right-hand cluster in the
        // middle of its region instead of letting it
        // land on the bar's end. The alignment has to
        // flip with the axis: End when vertical, back
        // to Centre when horizontal. The start zone
        // mirrors it (Start / Fill).
        ui.system_zone.set_valign(if vertical {
            gtk4::Align::End
        } else {
            gtk4::Align::Center
        });
        ui.start_box.set_valign(if vertical {
            gtk4::Align::Start
        } else {
            gtk4::Align::Fill
        });
        ui.clock_box.set_orientation(orient);
        if vertical {
            ui.clock_min.set_margin_start(0);
            ui.clock_min.set_margin_top(3);
        } else {
            ui.clock_min.set_margin_start(0);
            ui.clock_min.set_margin_top(0);
        }
        ui.cc_pill.set_orientation(orient);
        // The pill's inter-glyph gaps ride on
        // margin_start, a logical left margin that
        // does not rotate with the box. Turned
        // vertical, that left margin shoves the
        // volume and battery glyphs off the Wi-Fi
        // glyph's axis by half the gap. Move the gap
        // onto margin_top there, and put it back on
        // margin_start when horizontal.
        let (gap_start, gap_top) = if vertical { (0, 6) } else { (6, 0) };
        ui.cc_volume.set_margin_start(gap_start);
        ui.cc_volume.set_margin_top(gap_top);
        ui.cc_battery.set_margin_start(gap_start);
        ui.cc_battery.set_margin_top(gap_top);
        // The Wi-Fi glyph's gap rides on whichever
        // margin runs along the bar's axis, driven by
        // the indicator grow animation (see
        // drive_indicator in status.rs); the pass only
        // re-aims it to the resting value for the new
        // orientation — the full gap while any
        // indicator shows, none while the box is dark —
        // and hands the record chip its shape for the
        // orientation at the same time.
        let ind_visible = ui
            .cc_pill
            .first_child()
            .map(|c| c.is_visible())
            .unwrap_or(false);
        let wifi_gap = if ind_visible { 6 } else { 0 };
        if vertical {
            ui.cc_wifi.set_margin_start(0);
            ui.cc_wifi.set_margin_top(wifi_gap);
        } else {
            ui.cc_wifi.set_margin_top(0);
            ui.cc_wifi.set_margin_start(wifi_gap);
        }
        (ui.rec_orient)(vertical);
        // Cross-axis centring for the vertical stack:
        // left at Fill, a glyph widget stretches to the
        // pill's width and its paintable lands off the
        // column's axis by however much air its canvas
        // carries. Centred, every glyph widget takes
        // its natural width on the pill's own centre
        // line. Horizontal restores Fill, where the
        // row's axis is the width and nothing changes.
        let cross = if vertical {
            gtk4::Align::Center
        } else {
            gtk4::Align::Fill
        };
        ui.cc_wifi.set_halign(cross);
        ui.cc_volume.set_halign(cross);
        ui.cc_battery.set_halign(cross);
        if let Some(ind) = ui.cc_pill.first_child() {
            ind.set_halign(cross);
            if let Ok(inner) = ind.downcast::<GtkBox>() {
                inner.set_orientation(orient);
            }
        }
        crate::tray::apply_position();
        crate::media::apply_orientation();
        // Island packs its groups tighter (Sahrul's
        // call), but the bar's edge margins stay as
        // they are in every mode, the right cluster
        // keeps its normal internal spacing, and the
        // app group gets an empty spacer on both sides
        // (22px, Island only) so the cluster boundary
        // still reads: without it the mic sat right
        // against the last app icon and looked like
        // one of the apps.
        let island = cfg.mode == crate::barcfg::BarMode::Island;
        ui.start_box.set_spacing(if island { 6 } else { 10 });
        ui.center_zone.set_spacing(if island { 2 } else { 4 });
        ui.tasks.set_spacing(if island { 2 } else { 4 });
        let spacer_w = if island { 22 } else { 0 };
        // Island padding replaces the old 4px cross-axis
        // margins, so its requested thickness grows by
        // 8 to keep the island the same height it was.
        let thickness = if island { cfg.height + 8 } else { cfg.height };
        if cfg.vertical() {
            ui.spacer_left.set_size_request(-1, spacer_w);
            ui.spacer_right.set_size_request(-1, spacer_w);
            ui.bar.set_size_request(thickness, -1);
        } else {
            ui.spacer_left.set_size_request(spacer_w, -1);
            ui.spacer_right.set_size_request(spacer_w, -1);
            ui.bar.set_size_request(-1, thickness);
        }
        // Island: the zone size group doubles any stretch
        // (a chip growing the system zone forces the start
        // zone to match, and the island grows by both), so
        // release it there; the CenterBox still centres
        // the app group in the shrink-wrapped island.
        if island {
            ui.zone_group.set_mode(gtk4::SizeGroupMode::None);
        }
        // Pin the window to the monitor's long axis in
        // every mode. Anchoring both ends is not enough
        // on its own: gtk-layer-shell renegotiates the
        // surface to the content's natural length when
        // that changes, so turning a contextual
        // indicator (caffeine, mirror, ...) off used to
        // shrink-wrap an Attached bar to its content at
        // the left edge, dragging the right cluster and
        // clock with it. Island already pinned for the
        // same reason; Attached pins the full length
        // and Float the length minus its two side
        // margins, so the pin never runs past the edge.
        if let Some((mw, mh)) = crate::primary_monitor_logical_size() {
            let long = if cfg.vertical() { mh } else { mw };
            let pin = if cfg.mode == crate::barcfg::BarMode::Float {
                long - 20
            } else {
                long
            };
            if cfg.vertical() {
                ui.window.set_size_request(-1, pin.max(0));
            } else {
                ui.window.set_size_request(pin.max(0), -1);
            }
        }
        // Island cap: keep the shrink-wrapped bar inside
        // the primary monitor with a 12px margin at each
        // end of its long axis, whatever stretches it.
        if island {
            let cap_len = crate::primary_monitor_logical_size()
                .map(|(mw, mh)| if cfg.vertical() { mh } else { mw } - 24)
                .unwrap_or(0);
            ui.cap.set_cap(cap_len.max(0), cfg.vertical());
        } else {
            ui.cap.set_cap(0, cfg.vertical());
        }
        ui.mic.set_visible(cfg.show_mic);
        // The battery glyph lives in the pill now
        // and always shows; its refresh owns the
        // orientation of the mark.
        (ui.cc_battery_refresh)();
        ui.clock.set_visible(cfg.show_clock);
        crate::tray::refresh_visibility();
        crate::media::poke_chip_refresh();
        refresh(&ui.state, &ui.tasks);
    });
}

/// Cheap live previews for the Bar page's sliders:
/// each touches only the one visible property, so a
/// drag can run them per motion tick. The full
/// apply_bar_settings (CSS, anchors, visibility, task
/// rebuild) runs once when the drag commits.
pub(crate) fn preview_bar_opacity() {
    refresh_bar_theme();
}

pub(crate) fn preview_bar_height() {
    let cfg = crate::barcfg::get();
    BAR_UI.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            let thickness = if cfg.mode == crate::barcfg::BarMode::Island {
                cfg.height + 8
            } else {
                cfg.height
            };
            if cfg.vertical() {
                ui.bar.set_size_request(thickness, -1);
            } else {
                ui.bar.set_size_request(-1, thickness);
            }
        }
    });
}

pub(crate) fn preview_bar_icons() {
    BAR_UI.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            refresh(&ui.state, &ui.tasks);
        }
    });
}

thread_local! {
    static DROP_WINDOW: RefCell<Option<ApplicationWindow>> =
        const { RefCell::new(None) };
}

fn drop_files(value: &glib::Value) -> bool {
    let Some(device) = crate::hyprconnect::connected_device() else {
        return false;
    };
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(list) = value.get::<gdk::FileList>() {
        for file in list.files() {
            if let Some(path) = file.path() {
                paths.push(path);
            }
        }
    } else if let Ok(text) = value.get::<String>() {
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("file://") {
                paths.push(std::path::PathBuf::from(percent_decode(rest)));
            }
        }
    }
    let mut sent = false;
    for path in paths {
        if path.is_file() {
            crate::hyprconnect::send_file_with_feedback(device.clone(), path);
            sent = true;
        }
    }
    sent
}

pub(crate) fn build_bar(app: &Application) {
    crate::media::start();
    crate::greeting::maybe_show(app);
    crate::theme::apply_surface_mode(crate::theme::surface_mode());
    let provider = CssProvider::new();
    provider.load_from_data(&format!(
        "{}\n{}",
        bar_css(&crate::theme::load_theme()),
        SHELL_CSS
    ));
    BAR_PROVIDER.with(|slot| *slot.borrow_mut() = Some(provider.clone()));
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    // ---------- Control Center panel ----------
    // Focus and Caffeine reset before the panel reads them.
    control_center::reset_session_toggles();
    let cc = control_center::build_control_center(app);

    // ---------- Wallpaper engine ----------
    // One background-layer surface per monitor, restored to
    // the saved image before anything else draws.
    let wallpaper_engine = wallpaper::WallpaperEngine::init(app);
    wallpaper_engine.restore();

    // ---------- Bottom bar ----------
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();
    window.add_css_class("bar-window");
    window.init_layer_shell();
    pin_to_primary(&window);
    panels::track_bar(&window);
    window.set_namespace(Some("jml-shell-bar"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.auto_exclusive_zone_enable();

    let db = collect_apps();
    let pins = load_pins(&db);
    let launch_counts = load_launch_counts();
    let search_history = load_search_history(&launch_counts);
    let state = Rc::new(RefCell::new(State {
        db,
        pins,
        active_address: hypr::active_address(),
        launch_counts,
        search_history,
        ..Default::default()
    }));

    // Left: the start menu. Its panel is the Control Center's
    // mirror image, anchored above this button at the bar's left
    // end; the button toggles it and carries the same open-state
    // highlight as the Control Center pill.
    clipboard::start();
    superkey::start();
    // Watch the applications folders so a fresh
    // install or uninstall shows up without a shell
    // restart. The monitor only wakes on a change.
    {
        let watch_state = state.clone();
        for dir in ["/usr/share/applications", "/usr/local/share/applications"] {
            let file = gio::File::for_path(dir);
            if let Ok(monitor) =
                file.monitor_directory(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>)
            {
                let st = watch_state.clone();
                monitor.connect_changed(move |_, _, _, _| {
                    st.borrow_mut().db = collect_apps();
                });
                std::mem::forget(monitor);
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let dir = std::path::Path::new(&home).join(".local/share/applications");
            let file = gio::File::for_path(&dir);
            if let Ok(monitor) =
                file.monitor_directory(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>)
            {
                let st = watch_state.clone();
                monitor.connect_changed(move |_, _, _, _| {
                    st.borrow_mut().db = collect_apps();
                });
                std::mem::forget(monitor);
            }
        }
    }
    // The start menu's Apps page toggles pins against the
    // shared state; this callback is how it asks for the
    // task row to be rebuilt afterwards. The task box is
    // created further down, so it arrives through a slot.
    let tasks_slot: Rc<RefCell<Option<GtkBox>>> = Rc::new(RefCell::new(None));
    let on_pins_changed: Rc<dyn Fn()> = {
        let cb_state = state.clone();
        let cb_slot = tasks_slot.clone();
        Rc::new(move || {
            if let Some(tasks) = cb_slot.borrow().as_ref() {
                refresh(&cb_state, tasks);
            }
        })
    };
    let start_menu = start_menu::build_start_menu(app, &state, on_pins_changed);
    let menu_box = GtkBox::new(Orientation::Horizontal, 0);
    let menu_button = Button::new();
    menu_button.add_css_class("flat-btn");
    // The start button now anchors the bar's left end
    // (it replaced the workspace widget there), so its
    // mark is sized like a task icon: 30px, up from the
    // 24 it carried inside the centre group.
    menu_button.add_css_class("start-btn");
    let menu_icon = Image::new();
    if let Some(mark) = start_icon_workspace_texture(hypr::active_workspace()) {
        menu_icon.set_paintable(Some(&mark));
    } else {
        menu_icon.set_icon_name(Some("view-app-grid-symbolic"));
    }
    menu_icon.set_pixel_size(30);
    // In a vertical bar the start button must
    // stretch across its box or its glyph sits left
    // of the app column's axis; in a horizontal bar
    // the same stretch would eat the centre zone's
    // slack and shove the apps aside. The expand is
    // therefore driven per orientation from
    // apply_bar_settings, not set here.
    menu_button.set_child(Some(&menu_icon));
    menu_button.set_tooltip_text(Some("Start menu"));
    let sm_window = start_menu.window.clone();
    panels::register("start-menu", start_menu.hide.clone());
    panels::track_window("start-menu", &sm_window);
    // One toggle shared by the start button and the IPC handler,
    // so both paths also keep the button's open highlight in sync.
    // The toggle itself lives in the start menu now, where it
    // drives the open/close animation.
    let toggle_start_menu: Rc<dyn Fn()> = start_menu.toggle.clone();
    {
        let toggle = toggle_start_menu.clone();
        menu_button.connect_clicked(move |_| toggle());
    }
    {
        // Bare-Super taps toggle the same menu. They
        // are detected by the shell's own keyboard
        // watcher: Hyprland never dispatches a bind
        // whose key is Super itself (proven on real
        // hardware 2026-12-05, see superkey/mod.rs),
        // so there is deliberately no compositor bind
        // for this any more.
        if let Some(rx) = superkey::taps() {
            let toggle = toggle_start_menu.clone();
            glib::MainContext::default().spawn_local(async move {
                while rx.recv().await.is_ok() {
                    toggle();
                }
            });
        }
    }
    {
        // Physical presses, heard by the same device
        // watcher: a press that lands outside an open
        // panel's card closes it, even on surfaces that
        // never take key focus (see panels.rs). The
        // position is read back from the compositor
        // here, on the main thread.
        if let Some(rx) = superkey::presses() {
            glib::MainContext::default().spawn_local(async move {
                while let Ok((x, y)) = rx.recv().await {
                    panels::press_at(x, y);
                }
            });
        }
    }
    {
        // The button's open highlight follows the window's real
        // visibility, so Escape and outside clicks (which close
        // the menu from inside menu.rs) stay in sync too.
        let button = menu_button.clone();
        sm_window.connect_notify_local(Some("visible"), move |w, _| {
            if w.is_visible() {
                button.add_css_class("cc-open");
            } else {
                button.remove_css_class("cc-open");
            }
        });
    }
    menu_box.append(&menu_button);

    // Centre: the task area.
    let tasks = GtkBox::new(Orientation::Horizontal, 4);
    tasks.set_halign(gtk4::Align::Center);
    tasks.set_valign(gtk4::Align::Center);
    *tasks_slot.borrow_mut() = Some(tasks.clone());

    // Right: the Control Center pill over the status cluster. It
    // opens the panel above the bar on its Control Center page;
    // the notifications page is a swipe away inside the panel.
    let cluster = build_status_cluster();
    (cluster.refresh)();
    // Volume changes land on the pill the moment the
    // audio server reports them; the slow timer below
    // stays as the fallback for Wi-Fi and a dead
    // watcher, not as the volume's only clock.
    start_volume_watcher(cluster.refresh_volume.clone());

    let cc_button = Button::new();
    cc_button.add_css_class("flat-btn");
    cc_button.add_css_class("cluster-btn");
    cc_button.add_css_class("side-chip");
    cc_button.set_size_request(-1, 34);
    // The notification dot rides the pill's corner as an
    // overlay, so it never shifts the glyphs or the
    // pill's size, in either bar orientation.
    let cc_wrap = gtk4::Overlay::new();
    cc_wrap.set_child(Some(&cluster.widget));
    cc_wrap.add_overlay(&cc.notif_dot);
    cc_button.set_child(Some(&cc_wrap));
    cc_button.set_tooltip_text(Some("Control Center"));
    let cc_window = cc.window.clone();
    let cc_refresh = cc.refresh.clone();
    let cc_on_notifs = cc.on_notifs.clone();
    let cc_toggle = cc.toggle.clone();
    let cc_is_open = cc.is_open.clone();
    let cluster_refresh = cluster.refresh.clone();
    let cc_window_notify = cc_window.clone();
    panels::register("control-center", cc.hide.clone());
    panels::track_window("control-center", &cc_window);
    cc_button.connect_clicked(move |btn| {
        if cc_is_open() && cc_on_notifs() {
            // The panel is open on the notifications page: the
            // pill just switches it back to the Control Center.
            cc_refresh();
            return;
        }
        cc_toggle(btn);
    });
    {
        // The pill's open highlight follows the window's real
        // visibility, so Escape and outside clicks (which close
        // the panel from inside cc.rs) stay in sync too; on
        // close the cluster re-reads radio and volume state.
        let button = cc_button.clone();
        cc_window_notify.connect_notify_local(Some("visible"), move |w, _| {
            if w.is_visible() {
                button.add_css_class("cc-open");
            } else {
                button.remove_css_class("cc-open");
                cluster_refresh();
            }
        });
    }

    // Radios also change outside the panel (network
    // drops); a slow timer keeps the glyphs honest.
    // Volume rides its own audio-event watcher above,
    // with this timer as a stale-state safety net.
    let timer_refresh = cluster.refresh.clone();
    glib::timeout_add_seconds_local(10, move || {
        timer_refresh();
        glib::ControlFlow::Continue
    });

    // The tray chevron sits left of the Control Center pill;
    // it hides itself while no StatusNotifier item is
    // registered.
    let tray = tray::build_tray(app, &window);

    // The clock ends the bar, Windows style: one
    // line at the far right, after the Control
    // Center pill. The colon rides on the minute
    // label so the pair reads as one time; the
    // Clock & Date page can add a date in front and
    // seconds behind, and switch the pair to the
    // 12-hour form. The vertical bar stacks the
    // plain pair instead; the full date lives in
    // the calendar popover.
    let clock_box = GtkBox::new(Orientation::Horizontal, 0);
    clock_box.set_valign(gtk4::Align::Center);
    let clock_hour = Label::new(None);
    clock_hour.add_css_class("bar-clock-hour");
    let clock_min = Label::new(None);
    clock_min.add_css_class("bar-clock-min");
    clock_min.set_margin_start(0);
    let clock_date = Label::new(None);
    clock_date.add_css_class("bar-clock-min");
    clock_date.set_margin_end(8);
    clock_date.set_visible(false);
    let clock_sec = Label::new(None);
    clock_sec.add_css_class("bar-clock-min");
    clock_sec.set_visible(false);
    update_clock(&clock_hour, &clock_min, &clock_sec, &clock_date);
    clock_box.append(&clock_date);
    clock_box.append(&clock_hour);
    clock_box.append(&clock_min);
    clock_box.append(&clock_sec);
    // The clock rides in a button like the other right-side
    // widgets, so its hover background matches theirs; a
    // click opens the calendar popover.
    let clock_button = Button::new();
    clock_button.add_css_class("flat-btn");
    clock_button.add_css_class("clock-btn");
    clock_button.add_css_class("side-chip");
    clock_button.set_child(Some(&clock_box));
    clock_button.set_size_request(-1, 34);
    {
        let hour_ref = clock_hour.downgrade();
        let min_ref = clock_min.downgrade();
        let sec_ref = clock_sec.downgrade();
        let date_ref = clock_date.downgrade();
        glib::timeout_add_seconds_local(1, move || {
            match (
                hour_ref.upgrade(),
                min_ref.upgrade(),
                sec_ref.upgrade(),
                date_ref.upgrade(),
            ) {
                (Some(h), Some(m), Some(s), Some(d)) => {
                    update_clock(&h, &m, &s, &d);
                    glib::ControlFlow::Continue
                }
                _ => glib::ControlFlow::Break,
            }
        });
    }

    {
        let app = app.clone();
        clock_button.connect_clicked(move |btn| popovers::toggle_clock(&app, btn));
    }

    // Spacing 0 (Sahrul's call, every mode and
    // orientation): the right-hand widgets sit
    // directly against each other, their own button
    // padding is the only air between glyphs. The
    // clock's distance to the bar's edge is not
    // spacing — it comes from the bar's own end
    // margin — so it survives this untouched.
    let system_zone = GtkBox::new(Orientation::Horizontal, 0);
    system_zone.set_valign(gtk4::Align::Center);
    system_zone.append(&tray.button);
    // Microphone, then the Control Center pill, whose
    // glyphs are Wi-Fi, volume and the battery.
    let (mic_button, mic_refresh) = build_mic_button();
    mic_refresh();
    system_zone.append(&mic_button);
    let battery_refresh = cluster.battery_refresh.clone();
    start_battery_alerts(app);
    crate::ota::start();
    crate::colorexport::start();
    {
        let refresh = mic_refresh.clone();
        let indicators = cluster.refresh_indicators.clone();
        glib::timeout_add_seconds_local(5, move || {
            refresh();
            indicators();
            glib::ControlFlow::Continue
        });
        let refresh = battery_refresh.clone();
        glib::timeout_add_seconds_local(30, move || {
            refresh();
            glib::ControlFlow::Continue
        });
    }
    {
        // refresh_bar_theme pokes these on every palette
        // regeneration, so the tinted glyphs re-bake with
        // the new colours at once instead of whenever
        // their next poll happens to land.
        BAR_REFRESHERS.with(|list| {
            let mut list = list.borrow_mut();
            list.push(mic_refresh.clone());
            list.push(battery_refresh.clone());
            list.push(cluster.refresh.clone());
            let menu_icon2 = menu_icon.clone();
            let start_refresh: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(mark) = start_icon_workspace_texture(hypr::active_workspace()) {
                    menu_icon2.set_paintable(Some(&mark));
                }
            });
            list.push(start_refresh);
        });
    }
    system_zone.append(&cc_button);
    system_zone.append(&clock_button);

    // Centre: the apps alone, truly centred now that
    // the start button has left the group.
    let center_zone = GtkBox::new(Orientation::Horizontal, 4);
    center_zone.set_valign(gtk4::Align::Center);
    center_zone.append(&tasks);

    // Start slot: the start button at the bar's left
    // end, where the workspace widget used to sit —
    // its tiles and star are the workspace indicator
    // now, so the number badge is gone, but the
    // two-line column (app name over window title)
    // stays beside it. The media chip (MPRIS) stays
    // to its right.
    let media_chip = crate::media::build_bar_chip(app, &window);
    // The focused window's app name over its title,
    // two lines beside the start button, as the old
    // left widget had them.
    let title_label = build_title_column();
    let start_box = GtkBox::new(Orientation::Horizontal, 10);
    start_box.append(&menu_box);
    start_box.append(&title_label.column);
    start_box.append(&media_chip);
    // Empty spacers flanking the centred app group,
    // widened only in Island mode (see apply_bar_settings).
    let spacer_left = GtkBox::new(Orientation::Horizontal, 0);
    spacer_left.set_size_request(0, -1);
    start_box.append(&spacer_left);
    let spacer_right = GtkBox::new(Orientation::Horizontal, 0);
    spacer_right.set_size_request(0, -1);
    system_zone.prepend(&spacer_right);
    // The centre group only lands on the bar's true
    // centre when the two side zones are the same
    // size, so a size group ties the start box and
    // the system zone to the wider of the two (its
    // mode follows the bar's orientation, set in
    // apply_bar_settings). The system zone then has
    // slack to absorb: this expanding spacer at its
    // head soaks it up and keeps the cluster hugging
    // the bar's end edge instead of drifting inward.
    let zone_push = GtkBox::new(Orientation::Horizontal, 0);
    zone_push.set_hexpand(true);
    system_zone.prepend(&zone_push);
    let zone_group = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    zone_group.add_widget(&start_box);
    zone_group.add_widget(&system_zone);

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Horizontal);
    bar.set_start_widget(Some(&start_box));
    bar.set_center_widget(Some(&center_zone));
    bar.set_end_widget(Some(&system_zone));
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    bar.set_margin_top(4);
    bar.set_margin_bottom(4);
    let bar_overlay = gtk4::Overlay::new();
    bar_overlay.set_child(Some(&bar));
    let cap = crate::cap_slot::CapSlotWidget::new(&bar_overlay);
    cap.set_hexpand(true);
    cap.set_vexpand(true);
    // Island mode: the window spans the monitor but
    // only the centred island may catch clicks; the
    // transparent flanks belong to whatever is under
    // them. Track the island allocation and keep the
    // surface input region on it.
    {
        let bar_ref = bar.clone();
        let last = std::cell::Cell::new((i32::MIN, 0, 0, 0));
        window.add_tick_callback(move |win, _clock| {
            let island = crate::barcfg::get().mode == crate::barcfg::BarMode::Island;
            let rect = if island {
                let alloc = bar_ref.allocation();
                let (ox, oy) = bar_ref
                    .translate_coordinates(win, 0.0, 0.0)
                    .unwrap_or((0.0, 0.0));
                (
                    ox.round() as i32,
                    oy.round() as i32,
                    alloc.width(),
                    alloc.height(),
                )
            } else {
                (i32::MIN, 0, 0, 0)
            };
            if rect != last.get() {
                last.set(rect);
                if let Some(surface) = win.surface() {
                    if island {
                        let region = gtk4::cairo::Region::create_rectangle(
                            &gtk4::cairo::RectangleInt::new(rect.0, rect.1, rect.2, rect.3),
                        );
                        surface.set_input_region(Some(&region));
                    } else {
                        surface.set_input_region(None);
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    BAR_UI.with(|slot| {
        *slot.borrow_mut() = Some(BarUi {
            window: window.clone(),
            bar: bar.clone(),
            cap: cap.clone(),
            cc_pill: cluster.widget.clone(),
            cc_wifi: cluster.wifi.clone(),
            cc_volume: cluster.volume.clone(),
            cc_battery: cluster.battery.clone(),
            cc_battery_refresh: cluster.battery_refresh.clone(),
            rec_orient: cluster.orient_rec.clone(),
            clock_box: clock_box.clone(),
            clock_min: clock_min.clone(),
            mic: mic_button.clone(),
            clock: clock_button.clone(),
            state: state.clone(),
            tasks: tasks.clone(),
            start_box: start_box.clone(),
            center_zone: center_zone.clone(),
            system_zone: system_zone.clone(),
            spacer_left: spacer_left.clone(),
            spacer_right: spacer_right.clone(),
            zone_group,
            zone_push,
            menu_button: menu_button.clone(),
            title: title_label.clone(),
        });
    });
    apply_bar_settings();
    {
        // Auto-hide while a window is fullscreen (Bar
        // page toggle): a slow poll of the active
        // window's fullscreen flag.
        let win = window.clone();
        glib::timeout_add_seconds_local(2, move || {
            let cfg = crate::barcfg::get();
            if cfg.autohide_fullscreen {
                let fs = hypr::active_fullscreen();
                if win.is_visible() == fs {
                    win.set_visible(!fs);
                }
            } else if !win.is_visible() {
                win.set_visible(true);
            }
            glib::ControlFlow::Continue
        });
    }

    // Drag a file onto the bar to send it to the phone:
    // the bar content swaps for an upload field while the
    // drag hovers, at the same size, so the layer surface
    // never resizes mid-drag. COPY only, never MOVE, so
    // the source file is never deleted after the drop.
    let upload = GtkBox::new(gtk4::Orientation::Horizontal, 10);
    upload.add_css_class("bar-upload-field");
    upload.set_halign(gtk4::Align::Center);
    upload.set_valign(gtk4::Align::Center);
    let upload_icon = gtk4::Image::new();
    upload_icon.set_pixel_size(22);
    upload_icon.set_halign(gtk4::Align::Center);
    upload_icon.set_valign(gtk4::Align::Center);
    if let Some(tex) = crate::assets::asset_texture("bar-upload") {
        upload_icon.set_paintable(Some(&tex));
    }
    upload.append(&upload_icon);
    {
        let icon = upload_icon.clone();
        let refresh: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(tex) = crate::assets::asset_texture("bar-upload") {
                icon.set_paintable(Some(&tex));
            }
        });
        BAR_REFRESHERS.with(|list| list.borrow_mut().push(refresh));
    }
    let upload_label = gtk4::Label::new(Some("Drop to phone"));
    upload_label.add_css_class("bar-upload-label");
    upload_label.set_halign(gtk4::Align::Center);
    upload_label.set_valign(gtk4::Align::Center);
    upload.set_homogeneous(false);
    upload_label.set_halign(gtk4::Align::Center);
    upload_label.set_valign(gtk4::Align::Center);
    upload_label.set_hexpand(true);
    upload.append(&upload_label);
    upload.set_visible(false);
    bar_overlay.add_overlay(&upload);
    let dt = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    dt.set_preload(true);
    dt.set_types(&[gdk::FileList::static_type(), String::static_type()]);
    let up = upload.clone();
    let lbl = upload_label.clone();
    let cap_size = bar.clone();
    dt.connect_enter(move |_, _, _| {
        if let Some(d) = crate::hyprconnect::connected_device() {
            lbl.set_text(&format!("Drop to {}", d.name));
        }
        // Match the bar's own length: island width in
        // island mode, full width when attached, and
        // follow its orientation on vertical bars.
        up.set_orientation(cap_size.orientation());
        // The label turns with the bar: reading bottom
        // to top on a vertical bar, flat otherwise.
        if cap_size.orientation() == gtk4::Orientation::Vertical {
            lbl.add_css_class("bar-upload-label-v");
            // Rotated label: reserve its turned footprint
            // so it stays inside the bar.
            lbl.set_size_request(cap_size.width(), 220);
        } else {
            lbl.remove_css_class("bar-upload-label-v");
            lbl.set_size_request(-1, -1);
        }
        up.set_size_request(cap_size.width(), cap_size.height());
        up.set_visible(true);
        gdk::DragAction::COPY
    });
    let up = upload.clone();
    let cap_show = cap.clone();
    dt.connect_leave(move |_| {
        up.set_visible(false);
        up.set_size_request(-1, -1);
    });
    let up = upload.clone();
    let cap_show = cap.clone();
    dt.connect_drop(move |_, value, _, _| {
        up.set_visible(false);
        up.set_size_request(-1, -1);
        let Some(device) = crate::hyprconnect::connected_device() else {
            return false;
        };
        let mut paths: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(list) = value.get::<gdk::FileList>() {
            for file in list.files() {
                if let Some(path) = file.path() {
                    paths.push(path);
                }
            }
        } else if let Ok(text) = value.get::<String>() {
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("file://") {
                    let decoded = percent_decode(rest);
                    paths.push(std::path::PathBuf::from(decoded));
                }
            }
        }
        let mut sent = false;
        for path in paths {
            if path.is_file() {
                crate::hyprconnect::send_file_with_feedback(device.clone(), path);
                sent = true;
            }
        }
        sent
    });
    // Accept explicitly: without this handler GTK
    // rejects the drag before enter ever fires.
    dt.connect_accept(|_, _| true);
    bar_overlay.add_controller(dt);
    window.set_child(Some(&cap));
    window.present();

    // The screen frame (side rails and rounded corners) was
    // tried and removed on the user's verdict: only the bottom
    // bar carries a background; the top bar floats transparent.

    // Initial population, then live updates from the event socket.
    refresh(&state, &tasks);
    update_title(&state, &title_label);
    let (tx, rx) = async_channel::unbounded::<HyprEvent>();
    std::thread::spawn(move || hypr::event_listener(tx));
    let state_events = state.clone();
    let start_icon_events = menu_icon.clone();
    let title_events = title_label.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(event) = rx.recv().await {
            match event {
                HyprEvent::WindowsChanged => {
                    refresh(&state_events, &tasks);
                    update_title(&state_events, &title_events);
                }
                HyprEvent::ActiveChanged(address) => {
                    state_events.borrow_mut().active_address = address;
                    refresh(&state_events, &tasks);
                    update_title(&state_events, &title_events);
                }
                HyprEvent::WorkspaceChanged => {
                    // The start mark is the workspace
                    // indicator: relight its tiles for the
                    // workspace just switched to.
                    if let Some(mark) = start_icon_workspace_texture(hypr::active_workspace()) {
                        start_icon_events.set_paintable(Some(&mark));
                    }
                    update_title(&state_events, &title_events);
                }
            }
        }
    });

    // The on-screen display for the volume and brightness keys
    // and for Caps Lock changes:
    // a pill at the bottom centre, icon plus level bar plus
    // percentage, gone again after a second and a half. The
    // keys are bound to this binary's --osd client mode, which
    // lands here as an IPC command; the shell performs the
    // change itself (the same wpctl and brightnessctl calls the
    // Control Center makes) and then shows the result.
    let osd_volume_refresh = cluster.refresh_volume.clone();
    let osd_show: Rc<dyn Fn(&str)> = {
        let window = ApplicationWindow::builder()
            .application(app)
            .title("JML Shell \u{2014} OSD")
            .build();
        window.add_css_class("cc-window");
        window.init_layer_shell();
        pin_to_primary(&window);
        window.set_namespace(Some("jml-shell-osd"));
        window.set_layer(Layer::Overlay);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Top, false);
        window.set_anchor(Edge::Left, false);
        window.set_anchor(Edge::Right, false);
        window.set_margin(Edge::Bottom, 14);
        window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::None);
        let card = GtkBox::new(Orientation::Horizontal, 10);
        card.add_css_class("osd-card");
        let icon = Image::new();
        icon.set_pixel_size(24);
        card.append(&icon);
        let level = gtk4::LevelBar::new();
        level.add_css_class("osd-level");
        level.set_min_value(0.0);
        level.set_max_value(1.0);
        level.set_value(0.0);
        level.set_size_request(160, -1);
        level.set_valign(gtk4::Align::Center);
        card.append(&level);
        let label = Label::new(Some(""));
        label.add_css_class("osd-label");
        label.set_width_chars(4);
        label.set_xalign(1.0);
        card.append(&label);
        window.set_child(Some(&card));
        window.set_visible(false);
        // The hide timer is generation-guarded, never cancelled:
        // removing an already-fired glib source panics in this
        // glib version, and a panic inside the IPC consumer
        // would silently kill it. Each show bumps the
        // generation; a timer hides the pill only when its
        // generation is still the latest.
        let hide_gen: Rc<Cell<u32>> = Rc::new(Cell::new(0));
        // The QML OSD's glyphs: the bundled volume and brightness
        // asset sets, swapped by level band, not theme icons.
        const OSD_NAMES: [&str; 7] = [
            "volume-off",
            "volume-low",
            "volume-medium",
            "volume-high",
            "brightness-low",
            "brightness-medium",
            "brightness-high",
        ];
        // Volume bands use the redesigned speaker;
        // brightness keeps its bundled glyphs.
        let bake_osd = || -> HashMap<&'static str, gdk::Texture> {
            let mut map: HashMap<&'static str, gdk::Texture> = OSD_NAMES
                .iter()
                .enumerate()
                .filter_map(|(i, n)| {
                    let tex = if i < 4 {
                        volume_texture(i as u8, None)
                    } else {
                        asset_texture(n)
                    };
                    tex.map(|t| (*n, t))
                })
                .collect();
            // Caps Lock wears the bundled lock glyph: the
            // full icon tint while engaged, the muted text
            // tint while off, so the two states read apart
            // at a glance next to their labels.
            if let Some(tex) = asset_texture("set-lock") {
                map.insert("caps-on", tex);
            }
            let m = crate::theme::load_theme().text_muted;
            if let Some(tex) =
                asset_texture_tinted("set-lock", (m.0 as f32, m.1 as f32, m.2 as f32))
            {
                map.insert("caps-off", tex);
            }
            map
        };
        let osd_textures: Rc<RefCell<HashMap<&'static str, gdk::Texture>>> =
            Rc::new(RefCell::new(bake_osd()));
        let osd_built = Rc::new(Cell::new(tint_key()));
        Rc::new(move |kind: &str| {
            let is_volume = kind.starts_with("volume");
            let is_caps = kind.starts_with("caps");
            match kind {
                "volume-up" => cmd_run(
                    "wpctl",
                    &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"],
                ),
                "volume-down" => cmd_run(
                    "wpctl",
                    &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%-"],
                ),
                "volume-mute" => cmd_run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]),
                "brightness-up" => cmd_run("brightnessctl", &["set", "5%+"]),
                "brightness-down" => cmd_run("brightnessctl", &["set", "5%-"]),
                // Caps changes nothing here; the watcher
                // below only reports the LED's new state.
                "caps-on" | "caps-off" => {}
                _ => return,
            }
            if osd_built.get() != tint_key() {
                *osd_textures.borrow_mut() = bake_osd();
                osd_built.set(tint_key());
            }
            let osd_textures = osd_textures.borrow();
            let (fraction, muted) = if is_caps {
                (if kind == "caps-on" { 1.0 } else { 0.0 }, false)
            } else if is_volume {
                let out =
                    cmd_out("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]).unwrap_or_default();
                let vol = out
                    .split_whitespace()
                    .nth(1)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.0);
                (vol, out.contains("MUTED"))
            } else {
                let pct = cmd_out("brightnessctl", &["-m"])
                    .and_then(|out| {
                        out.split(',')
                            .nth(3)
                            .and_then(|f| f.trim().trim_end_matches('%').parse::<f64>().ok())
                    })
                    .unwrap_or(0.0);
                (pct / 100.0, false)
            };
            let pct = (fraction * 100.0).round() as i32;
            if is_caps {
                if let Some(texture) = osd_textures.get(kind) {
                    icon.set_paintable(Some(texture));
                }
                label.set_text(if kind == "caps-on" {
                    "Caps On"
                } else {
                    "Caps Off"
                });
            } else if is_volume {
                // The pill follows the key press at once,
                // not at the watcher's next event.
                osd_volume_refresh();
                // The OSD's bands: high from 60%, with the
                // off glyph carrying mute and zero.
                let name = if muted || pct == 0 {
                    "volume-off"
                } else if pct <= 33 {
                    "volume-low"
                } else if pct < 60 {
                    "volume-medium"
                } else {
                    "volume-high"
                };
                if let Some(texture) = osd_textures.get(name) {
                    icon.set_paintable(Some(texture));
                }
                let text = if muted {
                    "Muted".to_string()
                } else {
                    format!("{pct}%")
                };
                label.set_text(&text);
            } else {
                let name = if pct <= 33 {
                    "brightness-low"
                } else if pct <= 66 {
                    "brightness-medium"
                } else {
                    "brightness-high"
                };
                if let Some(texture) = osd_textures.get(name) {
                    icon.set_paintable(Some(texture));
                }
                label.set_text(&format!("{pct}%"));
            }
            level.set_value(fraction.clamp(0.0, 1.0));
            window.set_visible(true);
            let generation = hide_gen.get() + 1;
            hide_gen.set(generation);
            let gen_check = hide_gen.clone();
            let win = window.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                if gen_check.get() == generation {
                    win.set_visible(false);
                }
            });
        })
    };

    // Caps Lock lives in the OSD only, no bar chip: poll
    // the keyboard LED (see crate::caps) and flash the
    // pill on every change. The starting state is taken
    // as-is, so shell start never flashes it. A tiny file
    // read a few times a second is the whole cost.
    {
        let caps_state = Rc::new(Cell::new(crate::caps::is_on()));
        let osd = osd_show.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
            let on = crate::caps::is_on();
            if on != caps_state.get() {
                caps_state.set(on);
                osd(if on { "caps-on" } else { "caps-off" });
            }
            glib::ControlFlow::Continue
        });
    }

    // IPC commands from keybinds and scripts (see src/ipc.rs):
    // the SUPER tap bind re-invokes this binary with
    // --toggle-start-menu, which lands here.
    let (ipc_tx, ipc_rx) = async_channel::unbounded::<String>();
    ipc::serve(ipc_tx);
    crate::lock::watch_logind();
    crate::idle::start();
    crate::icon_theme().connect_changed(|_| refresh_app_icons());
    let toggle_ipc = toggle_start_menu.clone();
    let wallpaper_ipc = wallpaper_engine.clone();
    let app_ipc = app.clone();
    let cc_power_ipc = cc.open_power.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(command) = ipc_rx.recv().await {
            if command == "toggle-start-menu" {
                toggle_ipc();
            } else if let Some(kind) = command.strip_prefix("osd ") {
                osd_show(kind);
            } else if let Some(path) = command.strip_prefix("wallpaper ") {
                wallpaper_ipc.set(path);
            } else if command == "settings" {
                settings::open_settings();
            } else if let Some(page) = command.strip_prefix("settings ") {
                settings::open_settings_at(match page {
                    "display" => "display",
                    "about" => "about",
                    "connected-device" => "connected-device",
                    _ => "appearance",
                });
            } else if let Some(mode) = command.strip_prefix("capture ") {
                capture::handle(&app_ipc, mode);
            } else if command == "lock" {
                crate::lock::spawn_lock();
            } else if command == "power-menu" {
                cc_power_ipc();
            } else if let Some(mode) = command.strip_prefix("bar-mode ") {
                crate::barcfg::update(|cfg| {
                    cfg.mode = match mode {
                        "float" => crate::barcfg::BarMode::Float,
                        "island" => crate::barcfg::BarMode::Island,
                        _ => crate::barcfg::BarMode::Attached,
                    };
                });
                apply_bar_settings();
            } else if command == "toggle-overview" {
                overview::toggle(&app_ipc);
            }
        }
    });
}
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
