//! StatusNotifier tray, Windows and Plasma style: the bar
//! shows a single chevron ("^") button, and every tray icon
//! lives in the flyout behind it. This module owns
//! org.kde.StatusNotifierWatcher on the session bus, tracks
//! the registered items, renders their icons into the flyout,
//! and forwards clicks: Activate on the left button,
//! SecondaryActivate in the middle, and on the right button
//! the item's DBusMenu rendered as a small menu card (or the
//! item's own ContextMenu call when it exports no menu).
//!
//! Items that register before the shell starts are missed
//! until they restart; that is the standard watcher caveat,
//! not a bug in the making.

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box, Button, GestureClick, Image, Label, Orientation,
    Separator,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";

const WATCHER_XML: &str = r#"<node>
  <interface name="org.kde.StatusNotifierWatcher">
    <method name="RegisterStatusNotifierItem">
      <arg name="service" type="s" direction="in"/>
    </method>
    <method name="RegisterStatusNotifierHost">
      <arg name="service" type="s" direction="in"/>
    </method>
    <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
    <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
    <property name="ProtocolVersion" type="i" access="read"/>
    <signal name="StatusNotifierItemRegistered">
      <arg type="s"/>
    </signal>
    <signal name="StatusNotifierItemUnregistered">
      <arg type="s"/>
    </signal>
    <signal name="StatusNotifierHostRegistered"/>
  </interface>
</node>"#;

pub struct Tray {
    pub button: Button,
    pub window: ApplicationWindow,
}

struct Item {
    key: String,
    service: String,
    path: String,
    proxy: gio::DBusProxy,
    /// Held for the item's lifetime: dropping the item
    /// unsubscribes its change signals.
    _sub: gio::SignalSubscription,
}

struct Shared {
    conn: gio::DBusConnection,
    items: RefCell<Vec<Item>>,
    /// The NameOwnerChanged subscription that drops items
    /// whose owner left the bus, held for the watcher's
    /// lifetime.
    watch_sub: RefCell<Option<gio::SignalSubscription>>,
    flow: gtk4::FlowBox,
    button: Button,
    window: ApplicationWindow,
    menu_window: ApplicationWindow,
    menu_box: Box,
    flyout_pose: crate::anim::PoseWidget,
    menu_pose: crate::anim::PoseWidget,
    flyout_backdrop: Box,
    flyout_spacer: Box,
    menu_backdrop: Box,
    menu_spacer: Box,
    anim: Rc<crate::anim::PanelAnim>,
    /// Set once the flyout has been laid out for real;
    /// align_cards trusts allocated widths from then
    /// on instead of flow-box measures.
    real_widths: Cell<bool>,
    bar_window: ApplicationWindow,
}

/// Sit the flyout and the menu directly above the chevron
/// button: their right edge takes the button's right edge
/// instead of the screen's. The button's bounds are read
/// against the bar window at open time, when the bar is laid
/// out and the button is visible.
fn align_cards(shared: &Shared) {
    // Seat both cards against the bar's current
    // edge first (the tray lives in the end zone,
    // so its cards hug that corner, like the
    // battery and clock popovers); the centring on
    // the chevron below only applies while the bar
    // runs horizontally.
    {
        use crate::barcfg::BarPos as P;
        let pos = crate::barcfg::get().position;
        for (window, backdrop, spacer, pose) in [
            (
                &shared.window,
                &shared.flyout_backdrop,
                &shared.flyout_spacer,
                &shared.flyout_pose,
            ),
            (
                &shared.menu_window,
                &shared.menu_backdrop,
                &shared.menu_spacer,
                &shared.menu_pose,
            ),
        ] {
            // Re-anchor the card-sized windows to
            // the bar's edge, like the bar popovers
            // do: the anchors set at build time are
            // the bottom bar's, and without this a
            // vertical bar's flyout stayed glued to
            // the bottom-right corner. The tray
            // lives in the end zone, so horizontal
            // bars anchor end and vertical ones
            // anchor bottom, where the seat margin
            // below is measured from.
            let (h_edge, v_edge) = match pos {
                P::Bottom | P::Top => (Edge::Right, if pos == P::Top { Edge::Top } else { Edge::Bottom }),
                P::Left => (Edge::Left, Edge::Bottom),
                P::Right => (Edge::Right, Edge::Bottom),
            };
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                window.set_anchor(edge, edge == h_edge || edge == v_edge);
            }
            match pos {
                P::Top => backdrop.reorder_child_after(spacer, Some(pose)),
                _ => backdrop.reorder_child_after(pose, Some(spacer)),
            }
            let (ax, ay) = match pos {
                P::Bottom => (0.7, 1.0),
                P::Top => (0.7, 0.0),
                P::Left => (0.0, 0.85),
                P::Right => (1.0, 0.85),
            };
            pose.set_anchor(ax, ay);
            match pos {
                P::Top => {
                    pose.set_margin_top(10);
                    pose.set_margin_bottom(0);
                }
                _ => {
                    pose.set_margin_bottom(10);
                    pose.set_margin_top(0);
                }
            }
            match pos {
                P::Left => {
                    pose.set_halign(gtk4::Align::Start);
                    pose.set_margin_start(12);
                    pose.set_margin_end(0);
                }
                P::Right => {
                    pose.set_halign(gtk4::Align::End);
                    pose.set_margin_end(12);
                    pose.set_margin_start(0);
                }
                _ => {
                    pose.set_halign(gtk4::Align::End);
                    pose.set_margin_start(0);
                }
            }
        }
        if pos.vertical() {
            // Centre each card on the chevron along
            // the vertical axis, the same seat the
            // battery and clock popovers take: the
            // bottom margin that puts the card's
            // middle over the button's middle,
            // clamped to the output. The button's
            // bounds are in the bar window's frame;
            // the margin is in the monitor's, so
            // the centre is shifted by the bar
            // window's own offset first.
            let Some(bounds) = shared.button.compute_bounds(&shared.bar_window)
            else {
                return;
            };
            let Some(monitor) = shared.window.monitor() else {
                return;
            };
            let geo = monitor.geometry();
            let off =
                crate::panels::bar_axis_offset(&shared.bar_window, &geo, false);
            let center = off as f32 + bounds.y() + bounds.height() / 2.0;
            for pose in [&shared.flyout_pose, &shared.menu_pose] {
                let card_h = if shared.real_widths.get() && pose.height() > 0 {
                    pose.height()
                } else {
                    pose.measure(gtk4::Orientation::Vertical, -1).1
                };
                if card_h <= 0 {
                    continue;
                }
                let margin =
                    (geo.height() as f32 - (center + card_h as f32 / 2.0))
                        .round() as i32;
                let margin =
                    margin.clamp(8, (geo.height() - card_h - 8).max(8));
                pose.set_margin_bottom(margin);
                pose.set_margin_top(0);
            }
            return;
        }
    }
    let Some(bounds) = shared.button.compute_bounds(&shared.bar_window) else {
        return;
    };
    let win_w = shared.bar_window.width();
    if win_w <= 0 {
        return;
    }
    // Centre each card on the chevron: the end margin
    // is whatever puts the card's middle over the
    // button's middle, clamped to the screen. The
    // button's bounds are in the bar window's frame;
    // the margin is in the monitor's, and the two
    // only agree when the bar spans the output, so
    // the centre is shifted by the bar window's own
    // offset on the output first.
    let Some(monitor) = shared.window.monitor() else {
        return;
    };
    let geo = monitor.geometry();
    let off = crate::panels::bar_axis_offset(&shared.bar_window, &geo, true);
    let center = off as f32 + bounds.x() + bounds.width() / 2.0;
    for pose in [&shared.flyout_pose, &shared.menu_pose] {
        // The caller passes the width to trust: a
        // pre-show measure of the flow box is unstable
        // (its natural width swings while items settle),
        // so the map-time correction below re-runs this
        // with the real allocated width.
        let card_w = if shared.real_widths.get() {
            pose.width()
        } else {
            pose.measure(gtk4::Orientation::Horizontal, -1).1
        };
        if card_w <= 0 {
            continue;
        }
        let margin = (geo.width() as f32 - (center + card_w as f32 / 2.0)).round() as i32;
        let margin = margin.clamp(8, (geo.width() - card_w - 8).max(8));
        pose.set_margin_end(margin);
    }
}

fn item_title(proxy: &gio::DBusProxy, service: &str) -> String {
    for prop in ["Title", "Id"] {
        if let Some(v) = proxy.cached_property(prop) {
            if let Some(s) = v.get::<String>() {
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    service.to_string()
}

/// One tray icon as a widget: the themed icon when the item
/// names one, else its pixmap (ARGB wire bytes reordered to
/// the RGBA a pixbuf wants), else a question mark.
/// Recolour an RGBA buffer into the theme's icon colour:
/// alpha is kept, and each pixel's luminance shades the
/// tint, so a colourful brand mark (Steam's blue disc and
/// white arm) becomes a dark mark on a light bar and a
/// light one on a dark bar, with its internal contrast
/// intact instead of a flat silhouette.
fn tint_rgba(rgba: &mut [u8]) {
    let tint = crate::theme::load_theme().icon;
    for px in rgba.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let lum = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
        let shade = 0.30 + 0.70 * lum;
        px[0] = (tint.0 as f32 * shade).round() as u8;
        px[1] = (tint.1 as f32 * shade).round() as u8;
        px[2] = (tint.2 as f32 * shade).round() as u8;
    }
}

/// A named tray icon, rasterised and tinted like the
/// pixmap path. Symbolic names already follow the theme
/// through GTK, so they keep the plain themed rendering.
fn tinted_named_icon(name: &str) -> Option<gtk4::Widget> {
    if name.ends_with("-symbolic") {
        return None;
    }
    let theme = crate::icon_theme();
    let paintable = theme.lookup_icon(
        name,
        &[],
        48,
        1,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    let file = paintable.file()?;
    let path = file.path()?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 48, 48, true).ok()?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    if w <= 0 || h <= 0 || !pixbuf.has_alpha() {
        return None;
    }
    let stride = pixbuf.rowstride() as usize;
    let pixels = pixbuf.read_pixel_bytes();
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        let start = y * stride;
        rgba.extend_from_slice(&pixels[start..start + (w * 4) as usize]);
    }
    tint_rgba(&mut rgba);
    let out = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from(&rgba),
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        w,
        h,
        w * 4,
    );
    let texture = gtk4::gdk::Texture::for_pixbuf(&out);
    let img = Image::from_paintable(Some(&texture));
    img.set_pixel_size(22);
    Some(img.upcast())
}

fn item_icon(proxy: &gio::DBusProxy) -> gtk4::Widget {
    if let Some(v) = proxy.cached_property("IconName") {
        if let Some(name) = v.get::<String>() {
            if !name.is_empty() {
                if let Some(widget) = tinted_named_icon(&name) {
                    return widget;
                }
                let img = Image::from_icon_name(&name);
                img.set_pixel_size(22);
                return img.upcast();
            }
        }
    }
    if let Some(v) = proxy.cached_property("IconPixmap") {
        if let Some(maps) = v.get::<Vec<(i32, i32, Vec<u8>)>>() {
            let mut sorted: Vec<&(i32, i32, Vec<u8>)> = maps.iter().collect();
            sorted.sort_by_key(|(w, _, _)| {
                if *w <= 32 { 1000 + *w } else { 1000 - *w }
            });
            if let Some((w, h, argb)) = sorted.last() {
                let (w, h) = (*w, *h);
                if w > 0 && h > 0 && argb.len() >= (w * h * 4) as usize {
                    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                    for px in argb.chunks_exact(4) {
                        rgba.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
                    }
                    tint_rgba(&mut rgba);
                    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
                        &glib::Bytes::from(&rgba),
                        gtk4::gdk_pixbuf::Colorspace::Rgb,
                        true,
                        8,
                        w,
                        h,
                        w * 4,
                    );
                    let texture = gtk4::gdk::Texture::for_pixbuf(&pixbuf);
                    let img = Image::from_paintable(Some(&texture));
                    img.set_pixel_size(22);
                    return img.upcast();
                }
            }
        }
    }
    let img = Image::from_icon_name("dialog-question-symbolic");
    img.set_pixel_size(22);
    img.upcast()
}

fn call_item(proxy: &gio::DBusProxy, method: &str, params: Option<&glib::Variant>) {
    proxy.call(
        method,
        params,
        gio::DBusCallFlags::NONE,
        800,
        Option::<&gio::Cancellable>::None,
        |_| {},
    );
}

fn rebuild(shared: &Rc<Shared>) {
    while let Some(child) = shared.flow.first_child() {
        shared.flow.remove(&child);
    }
    for item in shared.items.borrow().iter() {
        let btn = Button::new();
        btn.add_css_class("tray-icon-btn");
        btn.set_size_request(40, 40);
        btn.set_focusable(false);
        btn.set_child(Some(&item_icon(&item.proxy)));
        btn.set_tooltip_text(Some(&item_title(&item.proxy, &item.service)));
        let proxy = item.proxy.clone();
        let anim = shared.anim.clone();
        btn.connect_clicked(move |_| {
            call_item(&proxy, "Activate", Some(&(0i32, 0i32).to_variant()));
            anim.hide();
        });
        // Right button: the item's DBusMenu when it exports
        // one, its own ContextMenu call otherwise.
        let right = GestureClick::new();
        right.set_button(3);
        let shared_r = shared.clone();
        let service = item.service.clone();
        let proxy_r = item.proxy.clone();
        right.connect_pressed(move |_, _, _, _| {
            let menu_path = proxy_r
                .cached_property("Menu")
                .and_then(|v| v.get::<String>())
                .unwrap_or_default();
            if menu_path.len() > 1 {
                open_item_menu(&shared_r, &service, &menu_path);
            } else {
                call_item(&proxy_r, "ContextMenu", Some(&(0i32, 0i32).to_variant()));
                shared_r.anim.hide();
            }
        });
        btn.add_controller(right);
        let middle = GestureClick::new();
        middle.set_button(2);
        let proxy_m = item.proxy.clone();
        let anim_m = shared.anim.clone();
        middle.connect_pressed(move |_, _, _, _| {
            call_item(&proxy_m, "SecondaryActivate", Some(&(0i32, 0i32).to_variant()));
            anim_m.hide();
        });
        btn.add_controller(middle);
        shared.flow.insert(&btn, -1);
    }
    TRAY_VIS.with(|slot| {
        *slot.borrow_mut() = Some((shared.button.clone(), !shared.items.borrow().is_empty()));
    });
    refresh_visibility();
}

// ---------- DBusMenu ----------

struct MenuNode {
    id: i32,
    label: String,
    icon: String,
    enabled: bool,
    separator: bool,
    children: Vec<MenuNode>,
}

fn parse_menu_node(v: &glib::Variant) -> Option<MenuNode> {
    let (id, props, children) =
        v.get::<(i32, HashMap<String, glib::Variant>, Vec<glib::Variant>)>()?;
    let text = |k: &str| props.get(k).and_then(|p| p.get::<String>());
    let flag = |k: &str, dflt: bool| props.get(k).and_then(|p| p.get::<bool>()).unwrap_or(dflt);
    if !flag("visible", true) {
        return None;
    }
    Some(MenuNode {
        id,
        label: text("label").unwrap_or_default(),
        icon: text("icon-name").unwrap_or_default(),
        enabled: flag("enabled", true),
        separator: text("type").as_deref() == Some("separator"),
        children: children.iter().filter_map(parse_menu_node).collect(),
    })
}

fn menu_rows(
    shared: &Rc<Shared>,
    menu_proxy: &gio::DBusProxy,
    nodes: &[MenuNode],
    depth: u32,
    out: &mut Vec<gtk4::Widget>,
) {
    for node in nodes {
        if node.separator {
            let sep = Separator::new(Orientation::Horizontal);
            sep.add_css_class("tray-menu-sep");
            out.push(sep.upcast());
            continue;
        }
        let row = Button::new();
        row.add_css_class("tray-menu-row");
        row.set_focusable(false);
        row.set_sensitive(node.enabled);
        let content = Box::new(Orientation::Horizontal, 8);
        content.set_margin_start((depth * 14) as i32);
        if !node.icon.is_empty() {
            let img = Image::from_icon_name(&node.icon);
            img.set_pixel_size(16);
            content.append(&img);
        }
        let label = Label::new(Some(&node.label.replace('_', "")));
        label.set_halign(gtk4::Align::Start);
        content.append(&label);
        row.set_child(Some(&content));
        let proxy = menu_proxy.clone();
        let window = shared.menu_window.clone();
        let id = node.id;
        row.connect_clicked(move |_| {
            let params = (id, "clicked".to_string(), glib::Variant::from(0i32), 0u32).to_variant();
            proxy.call(
                "Event",
                Some(&params),
                gio::DBusCallFlags::NONE,
                800,
                Option::<&gio::Cancellable>::None,
                |_| {},
            );
            window.set_visible(false);
        });
        out.push(row.upcast());
        if depth < 2 {
            menu_rows(shared, menu_proxy, &node.children, depth + 1, out);
        }
    }
}

fn open_item_menu(shared: &Rc<Shared>, service: &str, menu_path: &str) {
    align_cards(shared);
    let Ok(proxy) = gio::DBusProxy::new_sync(
        &shared.conn,
        gio::DBusProxyFlags::NONE,
        None,
        Some(service),
        menu_path,
        MENU_IFACE,
        Option::<&gio::Cancellable>::None,
    ) else {
        return;
    };
    let names: Vec<String> = Vec::new();
    let reply = proxy.call_sync(
        "GetLayout",
        Some(&(0i32, -1i32, names).to_variant()),
        gio::DBusCallFlags::NONE,
        800,
        Option::<&gio::Cancellable>::None,
    );
    let Ok(reply) = reply else { return };
    let Some((_, layout)) =
        reply.get::<(u32, (i32, HashMap<String, glib::Variant>, Vec<glib::Variant>))>()
    else {
        return;
    };
    let root = MenuNode {
        id: layout.0,
        label: String::new(),
        icon: String::new(),
        enabled: true,
        separator: false,
        children: layout.2.iter().filter_map(parse_menu_node).collect(),
    };
    while let Some(child) = shared.menu_box.first_child() {
        shared.menu_box.remove(&child);
    }
    let mut rows: Vec<gtk4::Widget> = Vec::new();
    menu_rows(shared, &proxy, &root.children, 0, &mut rows);
    if rows.is_empty() {
        return;
    }
    for row in rows {
        shared.menu_box.append(&row);
    }
    shared.anim.hide();
    shared.menu_window.set_visible(true);
}

// ---------- popup windows ----------

/// A card-sized window with one card in the bottom-right
/// corner: the same key-focus-loss and Escape behaviour
/// as the shell's other panels. Returns the window
/// and the box that holds the card's content.
fn popup_window(
    app: &Application,
    namespace: &str,
) -> (
    ApplicationWindow,
    Box,
    Box,
    Box,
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
    // half rate.
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::OnDemand);
    let backdrop = Box::new(Orientation::Vertical, 0);
    let spacer = Box::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    backdrop.append(&spacer);
    let card = Box::new(Orientation::Vertical, 0);
    card.add_css_class("tray-card");
    // The open/close pose wraps the card (see
    // crate::anim); alignment and margins live on the
    // wrapper, the card fills it.
    let pose = crate::anim::PoseWidget::new(&card);
    pose.set_anchor(0.7, 1.0);
    pose.set_halign(gtk4::Align::End);
    pose.set_margin_end(12);
    pose.set_margin_bottom(10);
    backdrop.append(&pose);
    window.set_child(Some(&backdrop));
    // The flyout's animated hide is registered by
    // build_tray once its animator exists; the menu
    // window never registers one and keeps the plain
    // hide.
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
        // the window closes when it loses key focus,
        // which is what a press anywhere else causes.
        // (Focus is grabbed on show, above.)
        let hide = hide.clone();
        window.connect_notify_local(Some("is-active"), move |win, _| {
            if !win.is_active() {
                hide();
            }
        });
    }
    crate::panels::track_window("tray", &window);
    window.set_visible(false);
    (window, card, backdrop, spacer, pose, hide_slot)
}

// ---------- the watcher ----------

fn start_watcher(shared: &Rc<Shared>) {
    let node = match gio::DBusNodeInfo::for_xml(WATCHER_XML) {
        Ok(n) => n,
        Err(_) => return,
    };
    let Some(interface) = node.lookup_interface(WATCHER_IFACE) else {
        return;
    };
    let conn = shared.conn.clone();
    let shared_c = shared.clone();
    let registered = conn
        .register_object(WATCHER_PATH, &interface)
        .method_call(
            move |conn: gio::DBusConnection,
                  sender: Option<&str>,
                  _path: &str,
                  iface: Option<&str>,
                  method: &str,
                  params: glib::Variant,
                  invocation: gio::DBusMethodInvocation| {
                if iface == Some("org.freedesktop.DBus.Properties") {
                    match method {
                        "Get" => {
                            let Some((_, prop)) = params.get::<(String, String)>() else {
                                return;
                            };
                            let value: Option<glib::Variant> = match prop.as_str() {
                                "RegisteredStatusNotifierItems" => {
                                    let keys: Vec<String> = shared_c
                                        .items
                                        .borrow()
                                        .iter()
                                        .map(|i| i.key.clone())
                                        .collect();
                                    Some(keys.to_variant())
                                }
                                "IsStatusNotifierHostRegistered" => Some(true.to_variant()),
                                "ProtocolVersion" => Some(0i32.to_variant()),
                                _ => None,
                            };
                            match value {
                                Some(v) => {
                                    invocation.return_value(Some(&(v,).to_variant()))
                                }
                                None => invocation.return_dbus_error(
                                    "org.freedesktop.DBus.Error.InvalidArgs",
                                    "Unknown property",
                                ),
                            }
                        }
                        "GetAll" => {
                            let mut all: HashMap<String, glib::Variant> = HashMap::new();
                            let keys: Vec<String> = shared_c
                                .items
                                .borrow()
                                .iter()
                                .map(|i| i.key.clone())
                                .collect();
                            all.insert(
                                "RegisteredStatusNotifierItems".into(),
                                keys.to_variant(),
                            );
                            all.insert(
                                "IsStatusNotifierHostRegistered".into(),
                                true.to_variant(),
                            );
                            all.insert("ProtocolVersion".into(), 0i32.to_variant());
                            invocation.return_value(Some(&(all,).to_variant()));
                        }
                        _ => invocation.return_dbus_error(
                            "org.freedesktop.DBus.Error.UnknownMethod",
                            "Unknown method",
                        ),
                    }
                    return;
                }
                match method {
                    "RegisterStatusNotifierItem" => {
                        let Some((arg,)) = params.get::<(String,)>() else {
                            return;
                        };
                        let (service, path) = if arg.starts_with('/') {
                            (sender.unwrap_or("").to_string(), arg.clone())
                        } else {
                            (arg.clone(), "/StatusNotifierItem".to_string())
                        };
                        let key = format!("{service}{path}");
                        if !shared_c.items.borrow().iter().any(|i| i.key == key) {
                            let shared_a = shared_c.clone();
                            let conn_a = conn.clone();
                            let service_a = service.clone();
                            let path_a = path.clone();
                            let key_a = key.clone();
                            gio::DBusProxy::new(
                                &conn,
                                gio::DBusProxyFlags::NONE,
                                None,
                                Some(&service),
                                &path,
                                ITEM_IFACE,
                                Option::<&gio::Cancellable>::None,
                                move |res| {
                                    let Ok(proxy) = res else { return };
                                    let conn = conn_a;
                                    let shared_c = shared_a;
                                    let service = service_a;
                                    let path = path_a;
                                    let key = key_a;
                                // Item change signals arrive
                                // through the connection: the
                                // proxy's own g-signal hook wants
                                // Send + Sync callbacks, which an
                                // Rc-capturing closure is not.
                                let shared_p = shared_c.clone();
                                let sub = conn.subscribe_to_signal(
                                    Some(&service),
                                    Some(ITEM_IFACE),
                                    None,
                                    Some(&path),
                                    None,
                                    gio::DBusSignalFlags::NONE,
                                    move |sig| {
                                        if matches!(
                                            sig.signal_name,
                                            "NewIcon"
                                                | "NewAttentionIcon"
                                                | "NewOverlayIcon"
                                                | "NewStatus"
                                                | "NewTitle"
                                        ) {
                                            rebuild(&shared_p);
                                        }
                                    },
                                );
                                shared_c.items.borrow_mut().push(Item {
                                    key: key.clone(),
                                    service,
                                    path,
                                    proxy,
                                    _sub: sub,
                                });
                                let _ = conn.emit_signal(
                                    None,
                                    WATCHER_PATH,
                                    WATCHER_IFACE,
                                    "StatusNotifierItemRegistered",
                                    Some(&(key,).to_variant()),
                                );
                                rebuild(&shared_c);
                                },
                            );
                        }
                        invocation.return_value(None);
                    }
                    "RegisterStatusNotifierHost" => {
                        let _ = conn.emit_signal(
                            None,
                            WATCHER_PATH,
                            WATCHER_IFACE,
                            "StatusNotifierHostRegistered",
                            None,
                        );
                        invocation.return_value(None);
                    }
                    _ => invocation.return_dbus_error(
                        "org.freedesktop.DBus.Error.UnknownMethod",
                        "Unknown method",
                    ),
                }
            },
        )
        .build();
    if registered.is_err() {
        return;
    }
    let reply = conn.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        Some(&(WATCHER_NAME.to_string(), 0u32).to_variant()),
        Some(glib::VariantTy::new("(u)").unwrap()),
        gio::DBusCallFlags::NONE,
        -1,
        Option::<&gio::Cancellable>::None,
    );
    if !matches!(reply, Ok(v) if v.get::<(u32,)>() == Some((1,))) {
        eprintln!("jml-shell: another StatusNotifierWatcher already owns the name");
    }
    // Drop items whose owner vanished from the bus.
    let shared_n = shared.clone();
    *shared.watch_sub.borrow_mut() = Some(conn.subscribe_to_signal(
        None,
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        None,
        gio::DBusSignalFlags::NONE,
        move |sig| {
            let params = sig.parameters;
            let conn = sig.connection;
            let Some((name, _old, new)) = params.get::<(String, String, String)>() else {
                return;
            };
            if new.is_empty() {
                let gone: Vec<String> = {
                    let mut items = shared_n.items.borrow_mut();
                    let before = items.len();
                    let keys: Vec<String> = items
                        .iter()
                        .filter(|i| i.service == name)
                        .map(|i| i.key.clone())
                        .collect();
                    items.retain(|i| i.service != name);
                    if items.len() == before {
                        return;
                    }
                    keys
                };
                for key in gone {
                    let _ = conn.emit_signal(
                        None,
                        WATCHER_PATH,
                        WATCHER_IFACE,
                        "StatusNotifierItemUnregistered",
                        Some(&(key,).to_variant()),
                    );
                }
                rebuild(&shared_n);
            }
        },
    ));
}

thread_local! {
    static TRAY_SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// Rebuild the tray icons under the current theme; the
/// bar calls this on every palette regeneration so the
/// tinted marks follow light and dark mode at once.
pub fn refresh_icons() {
    apply_position();
    TRAY_SHARED.with(|slot| {
        if let Some(shared) = slot.borrow().as_ref() {
            rebuild(shared);
        }
    });
}

thread_local! {
    /// (chevron button, has items), refreshed by every
    /// tray rebuild so the Bar page's tray toggle can
    /// re-derive the button's visibility on demand.
    static TRAY_VIS: RefCell<Option<(Button, bool)>> = const { RefCell::new(None) };
}

/// Re-derive the chevron's visibility: items present
/// AND the Bar page's tray toggle on.
pub fn refresh_visibility() {
    TRAY_VIS.with(|slot| {
        if let Some((btn, has_items)) = slot.borrow().as_ref() {
            btn.set_visible(*has_items && crate::barcfg::get().show_tray);
        }
    });
}

thread_local! {
    static CHEVRON: RefCell<Option<Image>> = const { RefCell::new(None) };
}

/// The tray chevron's direction is locked to the
/// bar's edge: Left always aims right, Right always
/// aims left, Bottom up, Top down. It never flips
/// when the flyout opens or closes.
fn chevron_name() -> &'static str {
    use crate::barcfg::BarPos;
    match crate::barcfg::get().position {
        BarPos::Bottom => "tray-chevron-up",
        BarPos::Top => "tray-chevron-down",
        BarPos::Left => "tray-chevron-right",
        BarPos::Right => "tray-chevron-left",
    }
}

/// Point the tray chevron out of the bar's edge:
/// the flyout opens away from the bar, so the
/// chevron aims where the panel will appear.
pub fn apply_position() {
    let name = chevron_name();
    CHEVRON.with(|slot| {
        if let Some(img) = slot.borrow().as_ref() {
            if let Some(tex) =
                crate::control_center::glyph(name, crate::theme::load_theme().icon)
            {
                img.set_paintable(Some(&tex));
            }
        }
    });
}

pub fn build_tray(app: &Application, bar_window: &ApplicationWindow) -> Tray {
    let button = Button::new();
    button.add_css_class("flat-btn");
    button.add_css_class("cluster-btn");
    button.add_css_class("side-chip");
    button.set_size_request(-1, 34);
    let chevron = crate::control_center::glyph_image(
        chevron_name(),
        crate::theme::load_theme().icon,
        28,
    );
    // Not registered as a dynamic icon: that registry
    // re-bakes a fixed glyph name on theme refresh,
    // which would stomp the locked direction back to
    // up. Theme changes reach the chevron through
    // refresh_icons -> apply_position instead.
    CHEVRON.with(|slot| *slot.borrow_mut() = Some(chevron.clone()));
    button.set_child(Some(&chevron));
    button.set_tooltip_text(Some("Show hidden icons"));
    button.set_visible(false);

    let (window, card, flyout_backdrop, flyout_spacer, flyout_pose, flyout_slot) =
        popup_window(app, "jml-shell-tray");
    let flow = gtk4::FlowBox::new();
    flow.set_max_children_per_line(4);
    flow.set_min_children_per_line(1);
    flow.set_selection_mode(gtk4::SelectionMode::None);
    flow.set_column_spacing(2);
    flow.set_row_spacing(2);
    card.append(&flow);

    let (menu_window, menu_card, menu_backdrop, menu_spacer, menu_pose, _) =
        popup_window(app, "jml-shell-tray-menu");
    let menu_box = Box::new(Orientation::Vertical, 2);
    menu_card.append(&menu_box);

    let anim = crate::anim::PanelAnim::new(window.clone(), {
        let pose = flyout_pose.clone();
        move |e| pose.set_anim(e)
    });
    *flyout_slot.borrow_mut() = Some({
        let a = anim.clone();
        Rc::new(move || a.hide()) as Rc<dyn Fn()>
    });

    let conn = gio::bus_get_sync(gio::BusType::Session, Option::<&gio::Cancellable>::None)
        .expect("session bus available");
    let shared = Rc::new(Shared {
        conn,
        items: RefCell::new(Vec::new()),
        watch_sub: RefCell::new(None),
        flow,
        button: button.clone(),
        window: window.clone(),
        menu_window: menu_window.clone(),
        menu_box,
        flyout_pose,
        menu_pose,
        flyout_backdrop,
        flyout_spacer,
        menu_backdrop,
        menu_spacer,
        anim: anim.clone(),
        real_widths: Cell::new(false),
        bar_window: bar_window.clone(),
    });
    TRAY_SHARED.with(|slot| *slot.borrow_mut() = Some(shared.clone()));
    crate::panels::register("tray", {
        let anim = anim.clone();
        let menu = menu_window.clone();
        Rc::new(move || {
            anim.hide();
            menu.set_visible(false);
        })
    });
    {
        let shared_t = shared.clone();
        button.connect_clicked(move |_| {
            if !shared_t.anim.is_open() {
                align_cards(&shared_t);
                crate::panels::close_others("tray");
            }
            shared_t.anim.toggle();
        });
    }
    {
        let btn = button.clone();
        window.connect_notify_local(Some("visible"), move |w, _| {
            if w.is_visible() {
                btn.add_css_class("cc-open");
            } else {
                btn.remove_css_class("cc-open");
            }
        });
    }
    {
        // Once the flyout has been mapped and laid out,
        // re-run the alignment with the real allocated
        // widths (the pre-show flow-box measure is
        // unstable) and trust those from then on. The
        // correction lands in the animation's first
        // frames, while the card is still mostly
        // transparent.
        let shared_m = shared.clone();
        window.connect_map(move |_| {
            let shared_i = shared_m.clone();
            glib::idle_add_local_once(move || {
                shared_i.real_widths.set(true);
                align_cards(&shared_i);
            });
        });
    }
    start_watcher(&shared);
    Tray { button, window }
}
