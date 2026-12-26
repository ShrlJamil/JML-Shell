//! MediaService: MPRIS, ported from the Quickshell
//! original.
//!
//! Discovers every org.mpris.MediaPlayer2.* player on
//! the session bus, follows the daemon's
//! NameOwnerChanged for arrivals and departures, and
//! keeps each player's Player properties current via
//! PropertiesChanged. The active player is the one
//! Playing, else the most recently updated Paused one
//! — the same pick the original made. While anything
//! is Playing, the service asks CavaService for the
//! spectrum (see crate::cava), exactly as shell.qml
//! drove the QML singleton.
//!
//! The UI half (bar chip + player popover) lives
//! further down this file; the service is usable on
//! its own through `active()`, `changes()` and the
//! transport functions.

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

impl Playback {
    fn rank(self) -> u8 {
        match self {
            Playback::Playing => 2,
            Playback::Paused => 1,
            Playback::Stopped => 0,
        }
    }
}

#[derive(Clone)]
pub struct PlayerInfo {
    pub bus_name: String,
    pub app: String,
    pub status: Playback,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub length_us: i64,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    pos_anchor_us: i64,
    pos_at: Instant,
    rate: f64,
    updated: u64,
}

impl PlayerInfo {
    fn new(bus_name: &str) -> Self {
        PlayerInfo {
            bus_name: bus_name.to_string(),
            app: String::new(),
            status: Playback::Stopped,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: String::new(),
            length_us: 0,
            can_play: false,
            can_pause: false,
            can_next: false,
            can_prev: false,
            can_seek: false,
            pos_anchor_us: 0,
            pos_at: Instant::now(),
            rate: 1.0,
            updated: 0,
        }
    }

    /// The playback position right now: the last
    /// reported anchor, advanced by wall time while
    /// Playing.
    pub fn position_us(&self) -> i64 {
        if self.status == Playback::Playing {
            let elapsed = self.pos_at.elapsed().as_micros() as i64;
            (self.pos_anchor_us + (elapsed as f64 * self.rate) as i64)
                .clamp(0, self.length_us.max(0))
        } else {
            self.pos_anchor_us
        }
    }

    pub fn has_media(&self) -> bool {
        !self.title.is_empty() || self.length_us > 0
    }
}

struct Service {
    conn: gio::DBusConnection,
    players: RefCell<HashMap<String, PlayerInfo>>,
    seq: Cell<u64>,
    cava_wanted: Cell<bool>,
    // One channel per subscriber: async_channel is
    // multi-producer multi-consumer with each message
    // going to exactly ONE receiver, so sharing a
    // single receiver between the bar chip and the
    // popover starved whichever lost the race (the
    // popover's icon went stale that way).
    subscribers: RefCell<Vec<async_channel::Sender<()>>>,
    /// The NameOwnerChanged subscription that watches for
    /// players arriving and leaving, held for the service's
    /// lifetime.
    name_sub: RefCell<Option<gio::SignalSubscription>>,
    /// Each tracked player's own signal subscriptions,
    /// keyed by bus name and dropped with the player.
    player_subs: RefCell<HashMap<String, Vec<gio::SignalSubscription>>>,
}

thread_local! {
    static SERVICE: RefCell<Option<Rc<Service>>> = const { RefCell::new(None) };
}

fn with_service<R>(f: impl FnOnce(&Rc<Service>) -> R) -> Option<R> {
    SERVICE.with(|slot| slot.borrow().as_ref().map(f))
}

fn notify(svc: &Service) {
    svc.subscribers
        .borrow_mut()
        .retain(|tx| tx.try_send(()).is_ok());
    // Drive CavaService off the aggregate state.
    let any_playing = svc
        .players
        .borrow()
        .values()
        .any(|p| p.status == Playback::Playing);
    if any_playing != svc.cava_wanted.get() {
        svc.cava_wanted.set(any_playing);
        crate::cava::set_wanted(any_playing);
    }
}

/// Start the service (idempotent): enumerate the
/// players already on the bus and subscribe to
/// arrivals, departures and property changes.
pub fn start() {
    let already = SERVICE.with(|slot| slot.borrow().is_some());
    if already {
        return;
    }
    let Ok(conn) = gio::bus_get_sync(
        gio::BusType::Session,
        Option::<&gio::Cancellable>::None,
    ) else {
        return;
    };
    let svc = Rc::new(Service {
        conn,
        players: RefCell::new(HashMap::new()),
        seq: Cell::new(0),
        cava_wanted: Cell::new(false),
        subscribers: RefCell::new(Vec::new()),
        name_sub: RefCell::new(None),
        player_subs: RefCell::new(HashMap::new()),
    });
    SERVICE.with(|slot| *slot.borrow_mut() = Some(svc.clone()));

    // Arrivals and departures.
    {
        let svc_c = svc.clone();
        *svc.name_sub.borrow_mut() = Some(svc.conn.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            None,
            gio::DBusSignalFlags::NONE,
            move |sig| {
                let params = sig.parameters;
                let Some((name, _old, new)) = params.get::<(String, String, String)>() else {
                    return;
                };
                if !name.starts_with(MPRIS_PREFIX)
                    || name == "org.mpris.MediaPlayer2.playerctld"
                {
                    // playerctld is a proxy mirroring
                    // whichever player is active; tracking
                    // it too duplicates that player and
                    // its Identity lags behind switches
                    // (the popover kept saying Rustify
                    // while Spotify was playing).
                    return;
                }
                if new.is_empty() {
                    svc_c.players.borrow_mut().remove(&name);
                    svc_c.player_subs.borrow_mut().remove(&name);
                    notify(&svc_c);
                } else {
                    track_player(&svc_c, sig.connection.clone(), &name);
                }
            },
        ));
    }
    // Whoever is already here.
    if let Ok(reply) = svc.conn.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListNames",
        None,
        None,
        gio::DBusCallFlags::NONE,
        3000,
        Option::<&gio::Cancellable>::None,
    ) {
        if let Some((names,)) = reply.get::<(Vec<String>,)>() {
            for name in names {
                if name.starts_with(MPRIS_PREFIX)
                    && name != "org.mpris.MediaPlayer2.playerctld"
                {
                    track_player(&svc, svc.conn.clone(), &name);
                }
            }
        }
    }
    notify(&svc);
}

/// Register one player: read its properties now and
/// follow its PropertiesChanged from here on.
fn track_player(svc: &Rc<Service>, conn: gio::DBusConnection, name: &str) {
    if svc.players.borrow().contains_key(name) {
        refresh_player(svc, name);
        return;
    }
    svc.players
        .borrow_mut()
        .insert(name.to_string(), PlayerInfo::new(name));
    let mut subs: Vec<gio::SignalSubscription> = Vec::new();
    {
        let svc_c = svc.clone();
        let name_c = name.to_string();
        subs.push(conn.subscribe_to_signal(
            Some(name),
            Some(PROPS_IFACE),
            Some("PropertiesChanged"),
            Some(PLAYER_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |sig| {
                let params = sig.parameters;
                // (interface, changed a{sv}, invalidated as)
                let Some(iface) = params.child_value(0).get::<String>() else {
                    return;
                };
                if iface != PLAYER_IFACE {
                    return;
                }
                let changed = params.child_value(1);
                svc_c.seq.set(svc_c.seq.get() + 1);
                let seq = svc_c.seq.get();
                let mut players = svc_c.players.borrow_mut();
                if let Some(info) = players.get_mut(&name_c) {
                    apply_player_props(info, &changed, seq);
                }
                drop(players);
                notify(&svc_c);
            },
        ));
    }
    {
        let svc_c = svc.clone();
        let name_c = name.to_string();
        subs.push(conn.subscribe_to_signal(
            Some(name),
            Some(PLAYER_IFACE),
            Some("Seeked"),
            Some(PLAYER_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |sig| {
                let params = sig.parameters;
                let Some((pos,)) = params.get::<(i64,)>() else {
                    return;
                };
                let mut players = svc_c.players.borrow_mut();
                if let Some(info) = players.get_mut(&name_c) {
                    info.pos_anchor_us = pos;
                    info.pos_at = Instant::now();
                }
                drop(players);
                notify(&svc_c);
            },
        ));
    }
    svc.player_subs.borrow_mut().insert(name.to_string(), subs);
    refresh_player(svc, name);
    // Identity comes from the root interface.
    if let Ok(reply) = svc.conn.call_sync(
        Some(name),
        PLAYER_PATH,
        PROPS_IFACE,
        "GetAll",
        Some(&(ROOT_IFACE.to_string(),).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        3000,
        Option::<&gio::Cancellable>::None,
    ) {
        let dict = reply.child_value(0);
        let identity = dict_get(&dict, "Identity")
            .and_then(|v| v.get::<String>());
        let mut players = svc.players.borrow_mut();
        if let Some(info) = players.get_mut(name) {
            info.app = identity.unwrap_or_else(|| fallback_app_name(name));
            if info.app.is_empty() {
                info.app = fallback_app_name(name);
            }
        }
    }
    notify(svc);
}


/// Look a key up in an a{sv} dict variant (the
/// value comes back unwrapped).
fn dict_get(dict: &glib::Variant, key: &str) -> Option<glib::Variant> {
    glib::VariantDict::new(Some(dict)).lookup_value(key, None)
}

fn fallback_app_name(bus_name: &str) -> String {
    let tail = bus_name.strip_prefix(MPRIS_PREFIX).unwrap_or(bus_name);
    let first = tail.split('.').next().unwrap_or(tail);
    let mut chars = first.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => first.to_string(),
    }
}

/// Pull the full Player property set for one player.
fn refresh_player(svc: &Rc<Service>, name: &str) {
    let Ok(reply) = svc.conn.call_sync(
        Some(name),
        PLAYER_PATH,
        PROPS_IFACE,
        "GetAll",
        Some(&(PLAYER_IFACE.to_string(),).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        3000,
        Option::<&gio::Cancellable>::None,
    ) else {
        return;
    };
    let dict = reply.child_value(0);
    svc.seq.set(svc.seq.get() + 1);
    let seq = svc.seq.get();
    let mut players = svc.players.borrow_mut();
    if let Some(info) = players.get_mut(name) {
        apply_player_props(info, &dict, seq);
    }
    drop(players);
    notify(svc);
}

/// Apply an a{sv} of Player properties (a full GetAll
/// result or a PropertiesChanged delta) to a player.
fn apply_player_props(info: &mut PlayerInfo, dict: &glib::Variant, seq: u64) {
    let mut touched = false;
    if let Some(v) = dict_get(&dict, "PlaybackStatus") {
        if let Some(s) = v.get::<String>() {
            info.status = match s.as_str() {
                "Playing" => Playback::Playing,
                "Paused" => Playback::Paused,
                _ => Playback::Stopped,
            };
            touched = true;
        }
    }
    // Metadata before Position, so a Position from
    // the same property set always lands after any
    // track-change anchor reset.
    if let Some(meta) = dict_get(&dict, "Metadata") {
        apply_metadata(info, &meta);
        touched = true;
    }
    if let Some(v) = dict_get(&dict, "Rate") {
        if let Some(r) = v.get::<f64>() {
            info.rate = if r > 0.0 { r } else { 1.0 };
        }
    }
    if let Some(v) = dict_get(&dict, "Position") {
        if let Some(p) = v.get::<i64>() {
            info.pos_anchor_us = p;
            info.pos_at = Instant::now();
        }
    }
    if let Some(v) = dict_get(&dict, "CanPlay") {
        info.can_play = v.get::<bool>().unwrap_or(info.can_play);
    }
    if let Some(v) = dict_get(&dict, "CanPause") {
        info.can_pause = v.get::<bool>().unwrap_or(info.can_pause);
    }
    if let Some(v) = dict_get(&dict, "CanGoNext") {
        info.can_next = v.get::<bool>().unwrap_or(info.can_next);
    }
    if let Some(v) = dict_get(&dict, "CanGoPrevious") {
        info.can_prev = v.get::<bool>().unwrap_or(info.can_prev);
    }
    if let Some(v) = dict_get(&dict, "CanSeek") {
        info.can_seek = v.get::<bool>().unwrap_or(info.can_seek);
    }
    if touched {
        info.updated = seq;
    }
}

fn apply_metadata(info: &mut PlayerInfo, meta: &glib::Variant) {
    // The position anchor resets only when the track
    // itself changes; a metadata delta for the same
    // track must not throw away a Position applied
    // from the same property set.
    let prev_title = info.title.clone();
    let prev_length = info.length_us;
    info.title = dict_get(&meta, "xesam:title")
        .and_then(|v| v.get::<String>())
        .unwrap_or_default();
    info.artist = dict_get(&meta, "xesam:artist")
        .map(|v| {
            let mut parts = Vec::new();
            for i in 0..v.n_children() {
                if let Some(s) = v.child_value(i).get::<String>() {
                    parts.push(s);
                }
            }
            parts.join(", ")
        })
        .unwrap_or_default();
    info.album = dict_get(&meta, "xesam:album")
        .and_then(|v| v.get::<String>())
        .unwrap_or_default();
    info.art_url = dict_get(&meta, "mpris:artUrl")
        .and_then(|v| v.get::<String>())
        .unwrap_or_default();
    info.length_us = dict_get(&meta, "mpris:length")
        .and_then(|v| v.get::<i64>())
        .unwrap_or(0);
    if !prev_title.is_empty()
        && (info.title != prev_title || info.length_us != prev_length)
    {
        info.pos_anchor_us = 0;
        info.pos_at = Instant::now();
    }
}

/// The player the UI speaks for: Playing first, then
/// the most recently updated Paused/Stopped one with
/// media.
pub fn active() -> Option<PlayerInfo> {
    with_service(|svc| {
        let players = svc.players.borrow();
        players
            .values()
            .filter(|p| p.has_media())
            .max_by_key(|p| (p.status.rank(), p.updated))
            .cloned()
    })
    .flatten()
}

/// All known players with media (for future pickers).
pub fn players() -> Vec<PlayerInfo> {
    with_service(|svc| {
        svc.players
            .borrow()
            .values()
            .filter(|p| p.has_media())
            .cloned()
            .collect()
    })
    .unwrap_or_default()
}

thread_local! {
    /// The bar chip's parts, so the Bar page's media
    /// toggle can refresh the chip from outside.
    static CHIP_PARTS: RefCell<Option<Rc<ChipParts>>> = const { RefCell::new(None) };
}

/// Re-run the chip refresh (the Bar page's media
/// visibility toggle pokes this).
pub fn poke_chip_refresh() {
    CHIP_PARTS.with(|slot| {
        if let Some(parts) = slot.borrow().as_ref() {
            refresh_chip(parts);
        }
    });
}

/// A fresh subscription that fires whenever any
/// player's state changes. Each caller gets its own
/// channel (see the Service note on subscribers).
pub fn changes() -> Option<async_channel::Receiver<()>> {
    with_service(|svc| {
        let (tx, rx) = async_channel::unbounded::<()>();
        svc.subscribers.borrow_mut().push(tx);
        rx
    })
}

fn call_active(method: &str, params: Option<&glib::Variant>) {
    let Some(info) = active() else { return };
    with_service(|svc| {
        let _ = svc.conn.call_sync(
            Some(&info.bus_name),
            PLAYER_PATH,
            PLAYER_IFACE,
            method,
            params,
            None,
            gio::DBusCallFlags::NONE,
            2000,
            Option::<&gio::Cancellable>::None,
        );
    });
}

pub fn play_pause() {
    call_active("PlayPause", None);
}

pub fn next() {
    call_active("Next", None);
}

pub fn previous() {
    call_active("Previous", None);
}

/// Seek to an absolute position using the relative
/// Seek method (no object-path variant needed).
pub fn seek_to(position_us: i64) {
    let Some(info) = active() else { return };
    if !info.can_seek {
        return;
    }
    let offset = position_us - info.position_us();
    if offset != 0 {
        call_active("Seek", Some(&(offset,).to_variant()));
    }
}

// ---------- UI: bar chip + player popover ----------

use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Image, Label,
    Orientation,
};
use std::path::PathBuf;
use gtk4_layer_shell::LayerShell as _;
use std::time::Duration;

const CHIP_VIZ_BARS: usize = 3;
/// Width of the chip title's viewport: the chip's
/// length cap. Longer titles run as a marquee
/// inside it instead of stretching the chip.
const TITLE_VIEW_W: i32 = 112;

fn fmt_time(us: i64) -> String {
    if us <= 0 {
        return "0:00".to_string();
    }
    let s = us / 1_000_000;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let r = s % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, r)
    } else {
        format!("{}:{:02}", m, r)
    }
}

/// Draw spectrum bars (rounded tops, accent colour)
/// into a cairo context. With no live cava data every
/// bar sits at the 2px baseline — the Quickshell
/// services' resting look.
/// The chip title in its fixed viewport: a title
/// that fits stands still, a longer one runs as an
/// endless marquee (Sahrul's call), repeating after
/// a gap and clipped at the viewport's edges, at
/// 42 px/s. White, matching the old label's CSS.
/// Drawn through a real Pango layout, NOT cairo's
/// toy text: the toy API has no font fallback, so
/// Japanese titles came out as tofu boxes while
/// every GtkLabel (Pango) on the bar rendered them
/// fine.
fn draw_title_marquee(
    area: &DrawingArea,
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    text: &str,
    start: std::time::Instant,
) {
    if text.is_empty() {
        return;
    }
    cr.save().ok();
    cr.rectangle(0.0, 0.0, w, h);
    cr.clip();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    let layout = area.create_pango_layout(Some(text));
    let (tw, th) = layout.pixel_size();
    let (tw, y) = (tw as f64, (h - th as f64) / 2.0);
    pangocairo::functions::update_layout(cr, &layout);
    if tw <= w {
        cr.move_to(0.0, y);
        pangocairo::functions::show_layout(cr, &layout);
    } else {
        let cycle = tw + 44.0;
        let off = (start.elapsed().as_secs_f64() * 42.0) % cycle;
        for k in 0..2 {
            cr.move_to(-off + k as f64 * cycle, y);
            pangocairo::functions::show_layout(cr, &layout);
        }
    }
    cr.restore().ok();
}

fn draw_bars(cr: &gtk4::cairo::Context, w: f64, h: f64, count: usize, c: crate::theme::Rgb) {
    let (r, g, b) = (
        c.0 as f64 / 255.0,
        c.1 as f64 / 255.0,
        c.2 as f64 / 255.0,
    );
    cr.set_source_rgb(r, g, b);
    let data = crate::cava::bars();
    let gap = 2.0;
    let bw = ((w - gap * (count as f64 - 1.0)) / count as f64).max(1.0);
    for i in 0..count {
        let v = if data.is_empty() {
            0.0
        } else if count == 3 {
            // Low / mid / high taps: each bar averages
            // its third of the spectrum, the way the
            // Quickshell MediaPreview read CavaService.
            let third = data.len() / 3;
            let start = i * third;
            let end = if i == 2 { data.len() } else { start + third };
            let slice = &data[start..end.max(start + 1).min(data.len())];
            slice.iter().sum::<f32>() / slice.len() as f32
        } else {
            let idx = (i * data.len() / count).min(data.len() - 1);
            data[idx]
        };
        // A little gain on the spectrum before it
        // is drawn (Sahrul's call): the third-band
        // averages sit low, so the bars barely moved
        // on quiet passages. 1.4x, clamped at full.
        let v = (v * 1.4).min(1.0);
        // Mirrored around the strip's middle: the
        // bar grows both ways from the centre line,
        // so no edge of it sits still as a floor the
        // way the bottom-anchored bars did.
        let bh = (2.0 + v as f64 * (h - 3.0)).min(h);
        let x = i as f64 * (bw + gap);
        let y = (h - bh) / 2.0;
        let rad = (bw / 2.0).min(bh / 2.0);
        cr.new_sub_path();
        cr.arc(x + rad, y + rad, rad, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
        cr.arc(
            x + bw - rad,
            y + rad,
            rad,
            3.0 * std::f64::consts::FRAC_PI_2,
            0.0,
        );
        cr.arc(
            x + bw - rad,
            y + bh - rad,
            rad,
            0.0,
            std::f64::consts::FRAC_PI_2,
        );
        cr.arc(
            x + rad,
            y + bh - rad,
            rad,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        );
        cr.close_path();
        let _ = cr.fill();
    }
}

/// Placeholder cover for a track with no artwork:
/// the themed raised surface with a music note in
/// the muted icon tone, drawn into the same slot
/// (and corner radius) real art occupies, so the
/// chip and the popover keep their shape whether
/// or not the player ships a cover.
fn draw_art_placeholder(cr: &gtk4::cairo::Context, w: f64, h: f64) {
    let t = crate::palette::current_theme();
    let set = |c: crate::theme::Rgb, a: f64| {
        cr.set_source_rgba(
            c.0 as f64 / 255.0,
            c.1 as f64 / 255.0,
            c.2 as f64 / 255.0,
            a,
        );
    };
    set(t.panel_raised, 1.0);
    let _ = cr.paint();
    // Two eighth notes: heads, stems, and the beam
    // joining them, sized off the slot so the chip
    // (28px) and the popover (72px) share the art.
    let u = w.min(h);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let head_rx = u * 0.11;
    let head_ry = u * 0.082;
    let stem_h = u * 0.34;
    let gap = u * 0.30;
    let x1 = cx - gap / 2.0;
    let x2 = cx + gap / 2.0;
    let head_y = cy + stem_h / 2.0;
    set(t.icon, 0.85);
    for x in [x1, x2] {
        cr.save().ok();
        cr.translate(x, head_y);
        cr.rotate(-0.35);
        cr.scale(head_rx, head_ry);
        cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
        cr.restore().ok();
        let _ = cr.fill();
    }
    cr.set_line_width((u * 0.045).max(1.2));
    for x in [x1, x2] {
        cr.move_to(x + head_rx * 0.92, head_y - head_ry * 0.4);
        cr.line_to(x + head_rx * 0.92, head_y - stem_h);
    }
    let _ = cr.stroke();
    // Beam across the stem tops, slanted like the
    // note pair it joins.
    cr.move_to(x1 + head_rx * 0.92, head_y - stem_h);
    cr.line_to(x2 + head_rx * 0.92, head_y - stem_h - u * 0.06);
    cr.line_to(x2 + head_rx * 0.92, head_y - stem_h - u * 0.06 + u * 0.09);
    cr.line_to(x1 + head_rx * 0.92, head_y - stem_h + u * 0.09);
    cr.close_path();
    let _ = cr.fill();
}

struct ChipParts {
    row: GtkBox,
    button: Button,
    title_area: DrawingArea,
    title_text: Rc<RefCell<String>>,
    title_start: Rc<Cell<std::time::Instant>>,
    viz: DrawingArea,
    playing: Rc<Cell<bool>>,
    card: crate::squircle::SquircleCard,
    art_area: DrawingArea,
    art_tex: Rc<RefCell<Option<gtk4::gdk_pixbuf::Pixbuf>>>,
    art_seen: Rc<RefCell<String>>,
}

fn refresh_chip(parts: &ChipParts) {
    parts.card.set_color(crate::palette::current_theme().sunken);
    let info = active();
    match &info {
        Some(p) => {
            parts.button.set_visible(crate::barcfg::get().show_media);
            let text = if p.title.is_empty() {
                p.app.clone()
            } else {
                p.title.clone()
            };
            if *parts.title_text.borrow() != text {
                *parts.title_text.borrow_mut() = text;
                // A new title restarts the marquee
                // from its beginning.
                parts.title_start.set(std::time::Instant::now());
                parts.title_area.queue_draw();
            }
            parts.playing.set(p.status == Playback::Playing);
            // Cover art follows the track: load on
            // change; a track with none keeps the
            // slot and draws the placeholder.
            if *parts.art_seen.borrow() != p.art_url
                || (parts.art_tex.borrow().is_none() && !p.art_url.is_empty())
            {
                parts.art_seen.borrow_mut().clone_from(&p.art_url);
                let tex = art_pixbuf(&p.art_url, 128);
                parts.art_area.set_visible(true);
                *parts.art_tex.borrow_mut() = tex;
                parts.art_area.queue_draw();
            }
            // Placeholder colours follow the theme even
            // when the track itself did not change.
            parts.art_area.queue_draw();
            parts.title_area.queue_draw();
        }
        None => {
            parts.button.set_visible(false);
            parts.playing.set(false);
        }
    }
}

/// The bar chip: mini spectrum + track title, sitting
/// between the workspace widget and the centred apps
/// (the placement Sahrul specified). Hidden while no
/// player exists. Clicking toggles the player popover.
/// Reflow the bar chip for the bar's orientation:
/// on a vertical bar the art and the spectrum stack
/// and the title (which lives in the player popover)
/// hides, so the chip fits the bar's narrow width.
pub fn apply_orientation() {
    let vertical = crate::barcfg::get().vertical();
    CHIP_PARTS.with(|slot| {
        let Some(parts) = slot.borrow().as_ref().cloned() else {
            return;
        };
        parts.row.set_orientation(if vertical {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        });
        parts.title_area.set_visible(!vertical);
        // The horizontal chip stands as tall as the
        // start button beside it (30px mark + 8px
        // padding above and below = 46), with the
        // art grown to fill it; the vertical chip
        // keeps its old 34 request and 28px art, so
        // its width on the narrow bar is unchanged.
        parts
            .button
            .set_size_request(-1, if vertical { 34 } else { 46 });
        let art = if vertical { 28 } else { 38 };
        parts.art_area.set_size_request(art, art);
        // A taller strip gives the mirrored bars a
        // longer throw; both orientations now have
        // the height for the 24px strip.
        parts.viz.set_size_request(18, 24);
        if vertical {
            // Side margins 6+6 around the 28px art
            // make the card 40 wide, the same width
            // the other buttons' backgrounds span on
            // a vertical bar.
            parts.row.set_margin_start(6);
            parts.row.set_margin_end(6);
            parts.row.set_margin_top(6);
            parts.row.set_margin_bottom(6);
        } else {
            parts.row.set_margin_start(6);
            parts.row.set_margin_end(10);
            // 38px art + 4px above and below fills
            // the start button's 46px exactly.
            parts.row.set_margin_top(4);
            parts.row.set_margin_bottom(4);
        }
    });
}

pub fn build_bar_chip(app: &Application, bar: &ApplicationWindow) -> Button {
    let button = Button::new();
    button.add_css_class("flat-btn");
    button.add_css_class("media-chip-btn");
    button.set_valign(gtk4::Align::Center);
    button.set_visible(false);
    button.set_cursor_from_name(Some("pointer"));
    // As tall as the start button it sits beside
    // (30px mark + 8px padding above and below);
    // apply_orientation restores the old 34 on a
    // vertical bar.
    button.set_size_request(-1, 46);
    // Island layout, left to right: cover art, the
    // title, then the 3-bar spectrum on the right —
    // even 8px spacing between the three items.
    // 38px art + 4px margins above and below fills
    // the start button's 46px.
    let row = GtkBox::new(Orientation::Horizontal, 8);
    row.set_margin_start(6);
    row.set_margin_end(10);
    row.set_margin_top(4);
    row.set_margin_bottom(4);
    let art_tex: Rc<RefCell<Option<gtk4::gdk_pixbuf::Pixbuf>>> = Rc::new(RefCell::new(None));
    let art_area = DrawingArea::new();
    art_area.set_size_request(38, 38);
    art_area.set_valign(gtk4::Align::Center);
    {
        let tex_c = art_tex.clone();
        art_area.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            crate::squircle::path(cr, 0.5, 0.5, w - 1.0, h - 1.0, w * 0.25);
            cr.clip();
            if let Some(pb) = tex_c.borrow().as_ref() {
                let (pw, ph) = (pb.width() as f64, pb.height() as f64);
                let s = (w / pw).max(h / ph);
                let (nw, nh) = (pw * s, ph * s);
                cr.save().ok();
                cr.translate((w - nw) / 2.0, (h - nh) / 2.0);
                cr.scale(s, s);
                cr.set_source_pixbuf(pb, 0.0, 0.0);
                cr.paint().ok();
                cr.restore().ok();
            } else {
                draw_art_placeholder(cr, w, h);
            }
        });
    }
    row.append(&art_area);
    // The title is drawn in a fixed-width viewport:
    // it is the chip's only variable-length part, so
    // the viewport is the chip's length cap, and a
    // title too long for it runs as an endless
    // marquee instead of stretching the chip.
    let title_text: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let title_start = Rc::new(Cell::new(std::time::Instant::now()));
    let title_area = DrawingArea::new();
    title_area.set_size_request(TITLE_VIEW_W, 26);
    title_area.set_valign(gtk4::Align::Center);
    {
        let text_c = title_text.clone();
        let start_c = title_start.clone();
        title_area.set_draw_func(move |area, cr, w, h| {
            draw_title_marquee(area, cr, w as f64, h as f64, &text_c.borrow(), start_c.get())
        });
    }
    row.append(&title_area);
    let viz = DrawingArea::new();
    viz.set_size_request(18, 24);
    viz.set_valign(gtk4::Align::Center);
    viz.set_draw_func(|_, cr, w, h| {
        draw_bars(cr, w as f64, h as f64, CHIP_VIZ_BARS, crate::theme::Rgb(255, 255, 255))
    });
    row.append(&viz);
    // The island: a black G2 (superellipse) background
    // card behind the content — Sahrul asked for a
    // Dynamic-Island-style background in black, with
    // the shell's usual G2 corners, not a full pill.
    let card = crate::squircle::SquircleCard::new(&row, 10.0);
    card.set_color(crate::palette::current_theme().sunken);
    button.set_child(Some(&card));

    let parts = Rc::new(ChipParts {
        viz: viz.clone(),
        row: row.clone(),
        button: button.clone(),
        title_area: title_area.clone(),
        title_text,
        title_start,
        playing: Rc::new(Cell::new(false)),
        card,
        art_area,
        art_tex,
        art_seen: Rc::new(RefCell::new(String::new())),
    });
    CHIP_PARTS.with(|slot| *slot.borrow_mut() = Some(parts.clone()));
    refresh_chip(&parts);

    // Live refresh on service changes.
    if let Some(rx) = changes() {
        let parts_c = parts.clone();
        glib::spawn_future_local(async move {
            while rx.recv().await.is_ok() {
                refresh_chip(&parts_c);
            }
        });
    }
    // Slow tick: cava crash recovery + missed-signal
    // insurance.
    {
        let parts_c = parts.clone();
        glib::timeout_add_seconds_local(1, move || {
            crate::cava::reconcile();
            refresh_chip(&parts_c);
            glib::ControlFlow::Continue
        });
    }
    // Marquee tick: redraw the title viewport on its
    // own frame clock while the chip is on screen, so
    // the scroll redraws at the display's refresh rate
    // (a fixed 33 ms timer here before capped it at
    // ~30 fps whatever the display ran). Cheap — one
    // clipped text pass — and the draw itself stands
    // still when the title fits.
    let marquee_running = Rc::new(Cell::new(false));
    {
        let area_c = title_area.clone();
        let running = marquee_running.clone();
        title_area.connect_map(move |_| {
            if running.get() {
                return;
            }
            running.set(true);
            let area_c = area_c.clone();
            let running = running.clone();
            area_c.add_tick_callback(move |area, _| {
                if !area.is_mapped() {
                    running.set(false);
                    return glib::ControlFlow::Break;
                }
                area.queue_draw();
                glib::ControlFlow::Continue
            });
        });
    }
    // Spectrum tick, only while the chip is on screen.
    let viz_running = Rc::new(Cell::new(false));
    {
        let viz_c = viz.clone();
        let playing = parts.playing.clone();
        let running = viz_running.clone();
        viz.connect_map(move |_| {
            if running.get() {
                return;
            }
            running.set(true);
            let viz_c = viz_c.clone();
            let playing = playing.clone();
            let running = running.clone();
            glib::timeout_add_local(Duration::from_millis(33), move || {
                if !viz_c.is_mapped() {
                    running.set(false);
                    return glib::ControlFlow::Break;
                }
                if playing.get() {
                    viz_c.queue_draw();
                }
                glib::ControlFlow::Continue
            });
        });
    }
    {
        let app_c = app.clone();
        let bar_c = bar.clone();
        button.connect_clicked(move |btn| {
            toggle_popover(&app_c, btn, &bar_c);
        });
    }
    button
}

// ---------- the player popover ----------

struct PopUi {
    window: ApplicationWindow,
    anim: Rc<crate::anim::PanelAnim>,
    pose: crate::anim::PoseWidget,
    backdrop: GtkBox,
    spacer: GtkBox,
    /// The card's centred seat over the chip,
    /// frozen per bar layout: the layout key (bar
    /// position and monitor geometry) and the
    /// margin it earned. See media_seat.
    seat: Cell<Option<((u8, (i32, i32, i32, i32), i32, i32), i32)>>,
    /// The card itself, kept for its fixed width:
    /// the seat math reads the width the card will
    /// actually be allocated from its size request.
    card: GtkBox,
    app_label: Label,
    title: Label,
    artist: Label,
    art_box: GtkBox,
    art_area: DrawingArea,
    art_tex: Rc<RefCell<Option<gtk4::gdk_pixbuf::Pixbuf>>>,
    art_seen: Rc<RefCell<String>>,
    scale: crate::control_center::qs_scale::QsScale,
    cur_label: Label,
    len_label: Label,
    play_image: Image,
    prev_btn: Button,
    play_btn: Button,
    next_btn: Button,
    open_flag: Rc<Cell<bool>>,
    last_scrub: Rc<Cell<Option<Instant>>>,
    setting_scale: Rc<Cell<bool>>,
}

thread_local! {
    static POP: RefCell<Option<Rc<PopUi>>> = const { RefCell::new(None) };
}

fn art_file_path(url: &str) -> Option<PathBuf> {
    let raw = url.strip_prefix("file://")?;
    let raw = raw.strip_prefix("localhost").unwrap_or(raw);
    // Minimal percent-decoding for file URLs.
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8_lossy(&out).into_owned()))
}

thread_local! {
    /// Last download attempt per remote art URL, so a
    /// failing or in-flight fetch is not restarted on
    /// every refresh tick.
    static ART_ATTEMPTS: RefCell<HashMap<String, Instant>> =
        RefCell::new(HashMap::new());
}

/// The disk cache file for one remote artwork URL.
fn art_cache_path(url: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    glib::user_cache_dir()
        .join("jml-shell")
        .join("art")
        .join(format!("{:016x}", hasher.finish()))
}

/// Cover art for one track, decoded bounded to
/// `size`. Local files load in place; http(s) art
/// (Spotify and Rustify both hand out https URLs,
/// which used to fall through to the placeholder)
/// downloads once via curl into the disk cache and
/// the chip/popover refresh when it lands; data:
/// URLs decode inline. None while a download is
/// still in flight or the URL is unusable.
fn art_pixbuf(url: &str, size: i32) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    if let Some(path) = art_file_path(url) {
        return gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true).ok();
    }
    if let Some(data) = url.strip_prefix("data:") {
        let (_, b64) = data.split_once(";base64,")?;
        let bytes = glib::base64_decode(b64.trim());
        let loader = gtk4::gdk_pixbuf::PixbufLoader::new();
        loader.set_size(size, size);
        loader.write(&bytes).ok()?;
        loader.close().ok()?;
        return loader.pixbuf();
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let cached = art_cache_path(url);
    if cached.exists() {
        if let Ok(pb) =
            gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&cached, size, size, true)
        {
            return Some(pb);
        }
        // A corrupt cache entry (truncated download)
        // must not stick forever.
        let _ = std::fs::remove_file(&cached);
    }
    let fresh = ART_ATTEMPTS.with(|slot| {
        let mut attempts = slot.borrow_mut();
        match attempts.get(url) {
            Some(at) if at.elapsed() < Duration::from_secs(60) => false,
            _ => {
                attempts.insert(url.to_string(), Instant::now());
                true
            }
        }
    });
    if fresh {
        let url_c = url.to_string();
        let (tx, rx) = async_channel::bounded::<()>(1);
        std::thread::spawn(move || {
            let dest = art_cache_path(&url_c);
            if let Some(dir) = dest.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = dest.with_extension("part");
            let ok = std::process::Command::new("curl")
                .args([
                    "-fsSL",
                    "--max-time",
                    "15",
                    "-H",
                    "User-Agent: JML-Shell",
                    "-o",
                ])
                .arg(&tmp)
                .arg(&url_c)
                .status()
                .map(|st| st.success())
                .unwrap_or(false);
            if ok {
                let _ = std::fs::rename(&tmp, &dest);
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
            let _ = tx.send_blocking(());
        });
        glib::MainContext::default().spawn_local(async move {
            let _ = rx.recv().await;
            poke_chip_refresh();
            POP.with(|slot| {
                if let Some(ui) = slot.borrow().as_ref() {
                    if ui.open_flag.get() {
                        refresh_pop(ui);
                    }
                }
            });
        });
    }
    None
}

fn refresh_pop(ui: &PopUi) {
    let Some(info) = active() else {
        ui.anim.hide();
        return;
    };
    if ui.app_label.text() != info.app {
        ui.app_label.set_text(&info.app);
    }
    let title = if info.title.is_empty() {
        "Unknown title".to_string()
    } else {
        info.title.clone()
    };
    if ui.title.text() != title {
        ui.title.set_text(&title);
    }
    let artist = if !info.artist.is_empty() {
        info.artist.clone()
    } else {
        info.album.clone()
    };
    if ui.artist.text() != artist {
        ui.artist.set_text(&artist);
    }
    // Art, decoded bounded, swapped only on change.
    if *ui.art_seen.borrow() != info.art_url
        || (ui.art_tex.borrow().is_none() && !info.art_url.is_empty())
    {
        *ui.art_seen.borrow_mut() = info.art_url.clone();
        let tex = art_pixbuf(&info.art_url, 288);
        *ui.art_tex.borrow_mut() = tex;
        ui.art_box.set_visible(true);
        ui.art_area.queue_draw();
    }
    let icon = if info.status == Playback::Playing {
        "media-playback-pause-symbolic"
    } else {
        "media-playback-start-symbolic"
    };
    ui.play_image.set_icon_name(Some(icon));
    ui.prev_btn.set_sensitive(info.can_prev);
    ui.next_btn.set_sensitive(info.can_next);
    ui.play_btn.set_sensitive(info.can_play || info.can_pause);
    refresh_progress(ui, &info);
}

fn refresh_progress(ui: &PopUi, info: &PlayerInfo) {
    let frac = if info.length_us > 0 {
        (info.position_us() as f64 / info.length_us as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scrubbing = ui
        .last_scrub
        .get()
        .map(|t| t.elapsed() < Duration::from_millis(700))
        .unwrap_or(false);
    // QsScale speaks percent (0..100), like the
    // Control Center sliders it was built for.
    let pct = frac * 100.0;
    if !scrubbing && (ui.scale.value() - pct).abs() > 0.1 {
        // QsScale reports programmatic sets through
        // the same value-changed hook as user drags;
        // the guard keeps the progress refresh from
        // seeking against itself.
        ui.setting_scale.set(true);
        ui.scale.set_value(pct);
        ui.setting_scale.set(false);
    }
    ui.cur_label.set_text(&fmt_time(info.position_us()));
    ui.len_label.set_text(&fmt_time(info.length_us));
}

fn build_popover(app: &Application) -> Rc<PopUi> {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();
    window.add_css_class("cc-window");
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some("jml-media-pop"));
    window.set_layer(gtk4_layer_shell::Layer::Top);
    // The window hugs the card: a fullscreen surface
    // costs a full-output frame per animation tick,
    // which pushed the big panels' animations into
    // half rate.
    window.set_anchor(gtk4_layer_shell::Edge::Left, true);
    window.set_anchor(gtk4_layer_shell::Edge::Bottom, true);
    window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::OnDemand);
    let backdrop = GtkBox::new(Orientation::Vertical, 0);
    let spacer = GtkBox::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    backdrop.append(&spacer);
    let card = GtkBox::new(Orientation::Vertical, 10);
    card.add_css_class("pop-card");
    card.set_size_request(348, -1);
    card.set_margin_start(14);
    card.set_margin_end(14);
    card.set_margin_top(12);
    card.set_margin_bottom(12);
    let pose = crate::anim::PoseWidget::new(&card);
    pose.set_anchor(0.25, 1.0);
    pose.set_halign(gtk4::Align::Start);
    pose.set_margin_start(12);
    pose.set_margin_bottom(10);
    backdrop.append(&pose);
    window.set_child(Some(&backdrop));

    // Header: which app is playing.
    let app_label = Label::new(None);
    app_label.add_css_class("media-app");
    app_label.set_xalign(0.0);
    card.append(&app_label);

    // Art + title / artist.
    let head = GtkBox::new(Orientation::Horizontal, 12);
    let art_box = GtkBox::new(Orientation::Horizontal, 0);
    let art_tex: Rc<RefCell<Option<gtk4::gdk_pixbuf::Pixbuf>>> =
        Rc::new(RefCell::new(None));
    let art_area = DrawingArea::new();
    art_area.set_size_request(72, 72);
    {
        let tex_c = art_tex.clone();
        art_area.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            // Rounded clip, then cover-paint the
            // texture centred (a custom draw because a
            // GtkPicture's natural size fights the
            // fixed 72px slot).
            let r = 12.0;
            cr.new_sub_path();
            cr.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
            cr.arc(w - r, h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
            cr.arc(r, h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
            cr.arc(r, r, r, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
            cr.close_path();
            cr.clip();
            if let Some(pb) = tex_c.borrow().as_ref() {
                let (tw, th) = (pb.width() as f64, pb.height() as f64);
                if tw > 0.0 && th > 0.0 {
                    let scale = (w / tw).max(h / th);
                    let dx = (w - tw * scale) / 2.0;
                    let dy = (h - th * scale) / 2.0;
                    cr.translate(dx, dy);
                    cr.scale(scale, scale);
                    cr.set_source_pixbuf(pb, 0.0, 0.0);
                    let _ = cr.paint();
                } else {
                    draw_art_placeholder(cr, w, h);
                }
            } else {
                draw_art_placeholder(cr, w, h);
            }
        });
    }
    art_box.append(&art_area);
    head.append(&art_box);
    let meta = GtkBox::new(Orientation::Vertical, 3);
    meta.set_valign(gtk4::Align::Center);
    let title = Label::new(None);
    title.add_css_class("media-title");
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_wrap_mode(gtk4::pango::WrapMode::Char);
    title.set_lines(2);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    meta.append(&title);
    let artist = Label::new(None);
    artist.add_css_class("media-dim");
    artist.set_xalign(0.0);
    artist.set_wrap(true);
    artist.set_wrap_mode(gtk4::pango::WrapMode::Char);
    artist.set_lines(2);
    artist.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    meta.append(&artist);
    head.append(&meta);
    card.append(&head);

    // Progress: scale + time labels.
    let scale = crate::control_center::qs_scale::QsScale::new();
    {
        let t = crate::palette::current_theme();
        scale.set_colors(t.panel_surface, t.active);
    }
    card.append(&scale);
    let times = GtkBox::new(Orientation::Horizontal, 0);
    let cur_label = Label::new(Some("0:00"));
    cur_label.add_css_class("media-time");
    cur_label.set_xalign(0.0);
    times.append(&cur_label);
    let times_spacer = GtkBox::new(Orientation::Horizontal, 0);
    times_spacer.set_hexpand(true);
    times.append(&times_spacer);
    let len_label = Label::new(Some("0:00"));
    len_label.add_css_class("media-time");
    len_label.set_xalign(1.0);
    times.append(&len_label);
    card.append(&times);

    // Transport controls.
    let controls = GtkBox::new(Orientation::Horizontal, 14);
    controls.set_halign(gtk4::Align::Center);
    let prev_btn = Button::new();
    prev_btn.add_css_class("flat-btn");
    let prev_img = Image::from_icon_name("media-skip-backward-symbolic");
    prev_img.set_pixel_size(20);
    prev_btn.set_child(Some(&prev_img));
    prev_btn.connect_clicked(|_| previous());
    controls.append(&prev_btn);
    let play_btn = Button::new();
    play_btn.add_css_class("flat-btn");
    let play_image = Image::from_icon_name("media-playback-start-symbolic");
    play_image.set_pixel_size(26);
    play_btn.set_child(Some(&play_image));
    play_btn.connect_clicked(|_| play_pause());
    controls.append(&play_btn);
    let next_btn = Button::new();
    next_btn.add_css_class("flat-btn");
    let next_img = Image::from_icon_name("media-skip-forward-symbolic");
    next_img.set_pixel_size(20);
    next_btn.set_child(Some(&next_img));
    next_btn.connect_clicked(|_| next());
    controls.append(&next_btn);
    card.append(&controls);

    let anim = crate::anim::PanelAnim::new(window.clone(), {
        let pose_c = pose.clone();
        move |e| pose_c.set_anim(e)
    });
    let open_flag = Rc::new(Cell::new(false));
    {
        let flag = open_flag.clone();
        window.connect_notify_local(Some("visible"), move |win, _| {
            flag.set(win.is_visible());
        });
    }
    {
        let anim_c = anim.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                anim_c.hide();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
    {
        // The window hugs the card, so no backdrop is
        // left to catch outside presses; the popover
        // closes when it loses key focus, which is
        // what a press anywhere else causes. (The
        // backdrop gesture this replaces had to live
        // on the backdrop rather than the window or it
        // claimed the sequence before the card's own
        // controls ever saw it; with no gesture at
        // all, the controls see their presses first.)
        let anim_c = anim.clone();
        window.connect_notify_local(Some("is-active"), move |win, _| {
            if !win.is_active() {
                anim_c.hide();
            }
        });
    }

    let ui = Rc::new(PopUi {
        window,
        anim,
        pose,
        backdrop,
        spacer,
        seat: Cell::new(None),
        card,
        app_label,
        title,
        artist,
        art_box,
        art_area,
        art_tex,
        art_seen: Rc::new(RefCell::new(String::new())),
        scale,
        cur_label,
        len_label,
        play_image,
        prev_btn,
        play_btn,
        next_btn,
        open_flag,
        last_scrub: Rc::new(Cell::new(None)),
        setting_scale: Rc::new(Cell::new(false)),
    });

    // Scrubbing: debounce the seek until the value
    // settles (QsScale reports continuously).
    {
        let ui_c = ui.clone();
        ui.scale.connect_value_changed(move |scale| {
            if !ui_c.open_flag.get() || ui_c.setting_scale.get() {
                return;
            }
            ui_c.last_scrub.set(Some(Instant::now()));
            let frac = scale.value() / 100.0;
            let ui_d = ui_c.clone();
            glib::timeout_add_local_once(Duration::from_millis(180), move || {
                let settled = ui_d
                    .last_scrub
                    .get()
                    .map(|t| t.elapsed() >= Duration::from_millis(170))
                    .unwrap_or(false);
                if settled {
                    if let Some(info) = active() {
                        if info.length_us > 0 {
                            seek_to((frac * info.length_us as f64) as i64);
                        }
                    }
                }
            });
        });
    }
    // While open: live refresh on changes + a 500ms
    // progress tick + the spectrum redraw tick.
    if let Some(rx) = changes() {
        let ui_c = ui.clone();
        glib::spawn_future_local(async move {
            while rx.recv().await.is_ok() {
                if ui_c.open_flag.get() {
                    refresh_pop(&ui_c);
                }
            }
        });
    }
    {
        let ui_c = ui.clone();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            if ui_c.open_flag.get() {
                refresh_pop(&ui_c);
            }
            glib::ControlFlow::Continue
        });
    }
    {
        let hide: Rc<dyn Fn()> = {
            let ui_h = ui.clone();
            Rc::new(move || ui_h.anim.hide())
        };
        crate::panels::register("media", hide);
        crate::panels::track_window("media", &ui.window);
    }
    ui
}

/// The media card's centred seat over the chip,
/// frozen per bar layout like the battery
/// popover's: the chip's live spot wanders as
/// track titles change its width, so a seat
/// recomputed at every open lands in a different
/// place each time. Frozen, the card sits centred
/// on the chip as it rests in the settled bar and
/// never moves between clicks; a bar move or a
/// monitor change earns one recompute. Returns
/// the margin on the bar's long axis (start for
/// horizontal bars, top for vertical ones).
fn media_seat(
    ui: &PopUi,
    anchor: &impl gtk4::prelude::IsA<gtk4::Widget>,
    bar: &ApplicationWindow,
) -> Option<i32> {
    use crate::barcfg::BarPos as P;
    let pos = crate::barcfg::get().position;
    let geo = ui.window.monitor()?.geometry();
    let (off, dim) = match pos {
        P::Bottom | P::Top => {
            (crate::panels::bar_axis_offset(bar, &geo, true), bar.width())
        }
        P::Left | P::Right => {
            (crate::panels::bar_axis_offset(bar, &geo, false), bar.height())
        }
    };
    let key = (
        match pos {
            P::Bottom => 0u8,
            P::Top => 1,
            P::Left => 2,
            P::Right => 3,
        },
        (geo.x(), geo.y(), geo.width(), geo.height()),
        off,
        dim,
    );
    if let Some((k, margin)) = ui.seat.get() {
        if k == key {
            return Some(margin);
        }
    }
    let bounds = anchor.compute_bounds(bar)?;
    let margin = match pos {
        P::Bottom | P::Top => {
            let win_w = bar.width();
            // The card is fixed-width by design, so
            // the pose's allocated width is the
            // card's size request plus its margins.
            // The pose's measured natural runs wider
            // (the title label reports its full
            // text), which put the card off centre
            // by the excess.
            let (req_w, _) = ui.card.size_request();
            let card_w = req_w + ui.card.margin_start() + ui.card.margin_end();
            if win_w <= 0 || card_w <= 0 {
                return None;
            }
            let center = off as f32 + bounds.x() + bounds.width() / 2.0;
            ((center - card_w as f32 / 2.0).round() as i32)
                .clamp(8, (geo.width() - card_w - 8).max(8))
        }
        P::Left | P::Right => {
            let win_h = bar.height();
            let card_h = ui.pose.measure(Orientation::Vertical, -1).1;
            if win_h <= 0 || card_h <= 0 {
                return None;
            }
            let center = off as f32 + bounds.y() + bounds.height() / 2.0;
            ((center - card_h as f32 / 2.0).round() as i32)
                .clamp(8, (geo.height() - card_h - 8).max(8))
        }
    };
    ui.seat.set(Some((key, margin)));
    Some(margin)
}

/// Toggle the player popover, centred over the bar
/// chip that summoned it.
pub fn toggle_popover(
    app: &Application,
    anchor: &impl gtk4::prelude::IsA<gtk4::Widget>,
    bar: &ApplicationWindow,
) {
    let ui = POP.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(build_popover(app));
        }
        slot.as_ref().unwrap().clone()
    });
    if ui.anim.is_open() {
        ui.anim.hide();
        return;
    }
    if active().is_none() {
        return;
    }
    crate::panels::close_others("media");
    refresh_pop(&ui);
    // Seat the card against the bar's current edge:
    // the chip lives in the start zone, so the card
    // hugs that side, centred on the chip along the
    // bar's long axis.
    {
        use crate::barcfg::BarPos as P;
        use gtk4_layer_shell::{Edge, LayerShell};
        let pos = crate::barcfg::get().position;
        // Re-anchor the card-sized window to the
        // bar's edge on every open, like the bar
        // popovers do: the anchors set at build time
        // are the bottom bar's, and without this a
        // vertical bar's card stayed glued to the
        // bottom of the screen whatever seat margin
        // it was given. The chip lives in the start
        // zone, so horizontal bars anchor start and
        // vertical ones anchor top, where the seat
        // margin is measured from.
        let (h_edge, v_edge) = match pos {
            P::Bottom => (Edge::Left, Edge::Bottom),
            P::Top | P::Left => (Edge::Left, Edge::Top),
            P::Right => (Edge::Right, Edge::Top),
        };
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            ui.window.set_anchor(edge, edge == h_edge || edge == v_edge);
        }
        match pos {
            P::Top => ui.backdrop.reorder_child_after(&ui.spacer, Some(&ui.pose)),
            _ => ui.backdrop.reorder_child_after(&ui.pose, Some(&ui.spacer)),
        }
        ui.spacer.set_vexpand(!pos.vertical());
        match pos {
            P::Bottom | P::Top => {
                ui.pose.set_halign(gtk4::Align::Start);
                ui.pose.set_margin_end(0);
                ui.pose.set_margin_top(0);
                if pos == P::Top {
                    ui.pose.set_margin_top(10);
                    ui.pose.set_margin_bottom(0);
                    ui.pose.set_anchor(0.5, 0.0);
                } else {
                    ui.pose.set_margin_bottom(10);
                    ui.pose.set_margin_top(0);
                    ui.pose.set_anchor(0.5, 1.0);
                }
                // Centre the card over the chip, on
                // the frozen seat (media_seat), so it
                // lands in the same place at every
                // open.
                if let Some(margin) = media_seat(&ui, anchor, bar) {
                    ui.pose.set_margin_start(margin);
                }
            }
            P::Left | P::Right => {
                let left = pos == P::Left;
                ui.pose.set_halign(if left {
                    gtk4::Align::Start
                } else {
                    gtk4::Align::End
                });
                ui.pose.set_margin_start(if left { 12 } else { 0 });
                ui.pose.set_margin_end(if left { 0 } else { 12 });
                ui.pose.set_margin_bottom(0);
                ui.pose.set_anchor(if left { 0.0 } else { 1.0 }, 0.5);
                // Centre the card over the chip, on
                // the frozen seat (media_seat), so it
                // lands in the same place at every
                // open.
                if let Some(margin) = media_seat(&ui, anchor, bar) {
                    ui.pose.set_margin_top(margin);
                }
            }
        }
    }
    {
        let t = crate::palette::current_theme();
        ui.scale.set_colors(t.panel_surface, t.active);
    }
    ui.anim.show();
}
