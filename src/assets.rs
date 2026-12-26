//! Shared icon and texture helpers: the bundled
//! SVG assets (OSD and status glyphs, the start
//! mark) rendered to textures, tinted variants
//! that follow the active theme, and icon-theme
//! lookups for app entries. Everything is rendered
//! once and handed around as textures, never
//! re-decoded per frame.

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;

/// The start button's icon: the user's own JMLSHELL mark
/// (white tiles, accent star), rendered from the shipped SVG
/// at 4x so it stays crisp at button size.
/// The start mark, Sahrul's own design, recoloured to
/// the current theme on every call: the tiles take the
/// mode's foreground pole, white on dark and black on
/// light, so the mark reads on the bar either way, and
/// the star takes the secondary role, the wallpaper's
/// second colour family. Callers that stay on screen register a
/// refresh; the start menu re-asks on every open.
pub(crate) fn start_icon_texture() -> Option<gdk::Texture> {
    start_icon_texture_inner(None)
}

/// Which of the start mark's four tiles a workspace
/// lights, in reading order (top-left, top-right,
/// bottom-left, bottom-right). The pattern is
/// continuous: it repeats every four workspaces
/// without restarting at each decade, so workspace
/// 11 and 21 continue the sequence (11 lights the
/// bottom-left tile, 21 the top-left) instead of
/// jumping back to the first tile.
pub(crate) fn workspace_tile(workspace: i32) -> usize {
    (workspace - 1).rem_euclid(4) as usize
}

/// Which group of four a workspace falls in, for
/// the star's hue: workspaces 1-4 group 0, 5-8
/// group 1, 9-12 group 2, 13-16 group 3, then it
/// wraps. Continuous like the tile pattern.
pub(crate) fn workspace_group(workspace: i32) -> usize {
    ((workspace - 1).div_euclid(4)).rem_euclid(4) as usize
}

/// The star's colour for a workspace group, derived
/// from the secondary role so it follows the wallpaper
/// palette: the hue steps 45 degrees per group in
/// OKLCH, lightness and chroma held, so the star
/// walks to neighbouring hues (accent, then toward
/// yellow, then green) without deepening or fading.
/// Group 0 is the accent itself.
pub(crate) fn star_hue(accent: crate::theme::Rgb, group: usize) -> crate::theme::Rgb {
    if group == 0 {
        return accent;
    }
    let mut oklch = crate::palette::color::rgb_to_oklch(accent);
    oklch.h = (oklch.h + 45.0 * group as f32).rem_euclid(360.0);
    crate::palette::color::oklch_to_rgb(oklch)
}

/// The start button's icon as a workspace indicator:
/// no tile is dimmed. The active workspace's tile
/// carries the secondary role and moves with the
/// continuous pattern, the other three stay at full
/// tile strength, and the star (the larger mark
/// of the revised icon) steps its hue per group
/// of four, so it carries the group while the tile
/// carries the position.
pub(crate) fn start_icon_workspace_texture(workspace: i32) -> Option<gdk::Texture> {
    start_icon_texture_inner(Some(workspace))
}

fn start_icon_texture_inner(workspace: Option<i32>) -> Option<gdk::Texture> {
    let raw: &[u8] = include_bytes!("../assets/start-icon.svg");
    let theme = crate::theme::load_theme();
    let tiles = if theme.dark { "#FFFFFF" } else { "#000000" };
    let mut svg = String::from_utf8_lossy(raw).into_owned();
    let mut star = theme.roles.secondary.css();
    if let Some(ws) = workspace {
        let active = workspace_tile(ws);
        star = star_hue(theme.roles.secondary, workspace_group(ws)).css();
        // The SVG's paths run top-left, bottom-left,
        // bottom-right, top-right; their reading-order
        // positions are 0, 2, 3, 1. Each tile's class
        // is swapped for an inline fill (which wins
        // over the stylesheet): the active tile takes
        // secondary, the rest the plain tile tone.
        for (class, pos) in [("cls-1", 0usize), ("cls-2", 2), ("cls-2", 3), ("cls-2", 1)] {
            let fill = if pos == active {
                theme.roles.secondary.css()
            } else {
                tiles.to_string()
            };
            let style = format!("style=\"fill:{fill}\"");
            svg = svg.replacen(&format!("class=\"{class}\""), &style, 1);
        }
    }
    let svg = svg.replace("#FFFFFF", tiles).replace("#F68E66", &star);
    let stream =
        gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        96,
        96,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

/// The battery fill's warning tone, if any: yellow at
/// 30% and under, red at 20% and under, and only while
/// discharging — charging stays the plain theme tone
/// at every level, so the warnings mean a draining
/// battery and nothing else.
pub(crate) fn battery_fill_tone(percent: i32, charging: bool) -> Option<&'static str> {
    if charging || percent > 30 {
        None
    } else if percent <= 20 {
        Some("#ff453a")
    } else {
        Some("#ffd60a")
    }
}

/// The bar's battery icon, redesigned quieter:
/// one outline pill (line 0.09h) whose fill sweeps
/// solid to the charge level flush with the outline
/// itself, no gap or inset, the unfilled remainder
/// transparent so the pill shows through instead of
/// a muted bed. The percentage stays inside in two
/// tones, cut out of the fill where it has reached
/// the digits and in the text tone where it has
/// not. No plug; the positive terminal at the right
/// is a thick rounded bar (0.16h thick, 0.44h long,
/// 0.10h clear of the body) while discharging and
/// turns into a small solid bolt while charging, in
/// the same reserved slot so the cluster never
/// shifts. Fill
/// white by default, yellow at discharge 30 or
/// below, red at 20 or below, charging always
/// white; the outline keeps the text tone even
/// when low. Body 1.5h, terminal slot 0.375h, digits
/// 0.76h so even 100 nearly fills the body.
/// Rendered at 4x the 30x16 logical size. The mark
/// stays horizontal on a vertical bar too: at 30px
/// wide it fits the column without widening it, and
/// the percentage stays readable instead of turning
/// sideways with the bar.
pub(crate) fn battery_texture(
    percent: i32,
    charging: bool,
) -> Option<gdk::Texture> {
    let theme = crate::theme::load_theme();
    let fg = theme.icon.css();
    let tone = battery_fill_tone(percent, charging);
    let fill = tone.unwrap_or(&fg);
    let (body, slot) = (150.0f32, 37.5f32);
    let width = body + slot;
    let pct = percent.clamp(0, 100);
    let fill_w = body * pct as f32 / 100.0;
    let cx = body / 2.0;
    let label = pct.to_string();
    let (font_size, squeeze) = (76, String::new());
    let text = |colour: &str, clip: &str| {
        format!(
            "<text x='{cx:.1}' y='52'{squeeze} clip-path='url(#{clip})'              font-family='Inter' font-size='{font_size}' font-weight='600'              style='font-feature-settings:\"tnum\"'              text-anchor='middle' dominant-baseline='central'              fill='{colour}'>{label}</text>"
        )
    };
    let terminal = if charging {
        format!(
            "<polygon points='{:.1},16 {:.1},56 {:.1},56 {:.1},84 {:.1},44 {:.1},44' fill='{fg}'/>",
            body + 24.0, body + 6.0, body + 16.0, body + 10.0, body + 30.0, body + 18.0
        )
    } else {
        // Positive terminal bar, the larger draft:
        // 0.16h thick, 0.44h long, fully rounded ends,
        // 0.10h clear of the body, centred vertically.
        format!(
            "<rect x='{:.1}' y='28' width='16' height='44' rx='8' fill='{fg}'/>",
            body + 10.0
        )
    };
    let inner = format!(
        "<defs>         <clipPath id='pill'><rect width='{body:.1}' height='100' rx='32'/></clipPath>         <clipPath id='filled'><rect width='{fill_w:.1}' height='100'/></clipPath>         <clipPath id='unfilled'><rect x='{fill_w:.1}' width='{:.1}' height='100'/></clipPath>         <mask id='digits' maskUnits='userSpaceOnUse' x='0' y='0'          width='{width:.1}' height='100'>         <rect width='{width:.1}' height='100' fill='white'/>         {}</mask></defs>         <rect width='{fill_w:.1}' height='100' clip-path='url(#pill)'          mask='url(#digits)' fill='{fill}'/>         <rect x='4.5' y='4.5' width='{:.1}' height='91' rx='27.5'          fill='none' stroke='{fg}' stroke-width='9'/>         {}{terminal}",
        body - fill_w,
        text("#000000", "filled"),
        body - 9.0,
        text(fg.as_str(), "unfilled"),
    );
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {width:.1} 100'>{inner}</svg>"
    );
    let (rw, rh) = (120, 64);
    let stream =
        gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        rw,
        rh,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

/// The volume mark, redesigned to sit beside the
/// battery: a solid speaker of the same mass as the
/// battery's plug, every corner rounded (radius
/// 0.10h, no sharp points), and thick round-capped
/// wave arcs (stroke 0.11h) at radii 0.30h and
/// 0.54h from (0.61h, 0.5h), spanning -52 to 52
/// degrees. Level 0 is mute (a round-capped cross),
/// 1 one arc, 2 two arcs with the outer dimmed, 3
/// both arcs solid — the existing off/low/medium/
/// high bands. The canvas is a fixed 1.22h wide for
/// every state, so the pill never shifts as the
/// level moves. Geometry follows the approved draft
/// (make_volume_a.py) with the arcs pulled a touch
/// closer to the speaker; rendered as a generated
/// SVG at 4x the 22x18 logical size, like the
/// battery.
pub(crate) fn volume_texture(
    level: u8,
    tint: Option<crate::theme::Rgb>,
) -> Option<gdk::Texture> {
    let fg = tint
        .unwrap_or_else(|| crate::theme::load_theme().icon)
        .css();
    // Speaker outline in height units (h = 100),
    // every corner rounded with a quadratic of
    // radius 10, exactly as the draft rounds it.
    let pts: [(f32, f32); 6] = [
        (0.0, 34.0),
        (30.0, 34.0),
        (64.0, 6.0),
        (64.0, 94.0),
        (30.0, 66.0),
        (0.0, 66.0),
    ];
    let r = 10.0f32;
    let mut path = String::new();
    for i in 0..pts.len() {
        let p = pts[i];
        let a = pts[(i + pts.len() - 1) % pts.len()];
        let b = pts[(i + 1) % pts.len()];
        let unit = |u: (f32, f32), v: (f32, f32)| {
            let (dx, dy) = (v.0 - u.0, v.1 - u.1);
            let l = (dx * dx + dy * dy).sqrt();
            (dx / l, dy / l)
        };
        let ua = unit(p, a);
        let ub = unit(p, b);
        let p1 = (p.0 + ua.0 * r, p.1 + ua.1 * r);
        let p2 = (p.0 + ub.0 * r, p.1 + ub.1 * r);
        if i == 0 {
            path += &format!("M {:.1} {:.1} ", p1.0, p1.1);
        } else {
            path += &format!("L {:.1} {:.1} ", p1.0, p1.1);
        }
        path += &format!("Q {:.1} {:.1} {:.1} {:.1} ", p.0, p.1, p2.0, p2.1);
    }
    path += "Z";
    let arc = |radius: f32, opacity: f32| {
        let a = 52.0f32.to_radians();
        let (x0, y0) = (61.0 + radius * a.cos(), 50.0 - radius * a.sin());
        let (x1, y1) = (61.0 + radius * a.cos(), 50.0 + radius * a.sin());
        format!(
            "<path d='M {x0:.1} {y0:.1} A {radius:.1} {radius:.1} 0 0 1 {x1:.1} {y1:.1}'              fill='none' stroke='{fg}' stroke-width='11'              stroke-linecap='round' opacity='{opacity}'/>"
        )
    };
    let waves = match level {
        0 => format!(
            "<path d='M 71 34 L 105 66 M 105 34 L 71 66' fill='none'              stroke='{fg}' stroke-width='11' stroke-linecap='round'/>"
        ),
        1 => arc(30.0, 1.0),
        2 => format!("{}{}", arc(30.0, 1.0), arc(54.0, 0.35)),
        _ => format!("{}{}", arc(30.0, 1.0), arc(54.0, 1.0)),
    };
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 122 100'>         <path d='{path}' fill='{fg}'/>{waves}</svg>"
    );
    let stream =
        gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        88,
        72,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

/// The Wi-Fi states the shell distinguishes, in the
/// same bands the bundled glyph set used: signal
/// excellent/good/ok/weak/none while connected,
/// offline for radio on but no connection, and
/// disabled for radio off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WifiState {
    Excellent,
    Good,
    Ok,
    Weak,
    None,
    Offline,
    Disabled,
}

/// How many of the three arcs burn solid per state;
/// the rest stay dimmed so the ladder's ceiling is
/// always visible. Ok and weak share one arc, as
/// they did in the glyph set this replaces.
fn wifi_lit_arcs(state: WifiState) -> usize {
    match state {
        WifiState::Excellent => 3,
        WifiState::Good => 2,
        WifiState::Ok | WifiState::Weak => 1,
        WifiState::None | WifiState::Offline | WifiState::Disabled => 0,
    }
}

/// The Wi-Fi mark, variant A of the redesign: three
/// thick round-capped arcs (stroke 0.13h, radii
/// 0.24h/0.46h/0.68h from (0.60h, 0.86h), spanning
/// -136.25 to -43.75 degrees, the ends trimmed a
/// little per side so the mark is not too wide)
/// over a solid dot, the same
/// arc language as the volume waves beside it.
/// Lit arcs take the caller's tint (the theme's icon
/// colour by default); the arcs past the signal
/// level dim to a third. Offline keeps every arc
/// dim and adds the small crossed badge at the
/// lower right the old glyph carried; disabled
/// dims the same arcs under one diagonal slash, so
/// the two never read alike and neither dims twice.
/// The canvas is a fixed 1.20h wide for every
/// state, so the pill never shifts as the signal
/// moves. Geometry follows the approved draft
/// (make_wifi.py wifi_a) with the arc ends cut;
/// rendered as a generated SVG at 4x the 23x19
/// logical size, like the volume and the battery.
pub(crate) fn wifi_texture(
    state: WifiState,
    tint: Option<crate::theme::Rgb>,
) -> Option<gdk::Texture> {
    let fg = tint
        .unwrap_or_else(|| crate::theme::load_theme().icon)
        .css();
    let lit = wifi_lit_arcs(state);
    let mut body = String::new();
    for (i, radius) in [24.0f32, 46.0, 68.0].iter().enumerate() {
        let a = 43.75f32.to_radians();
        let (dx, dy) = (radius * a.cos(), radius * a.sin());
        let opacity = if i < lit { 1.0 } else { 0.32 };
        body += &format!(
            "<path d='M {:.1} {:.1} A {radius:.1} {radius:.1} 0 0 1 {:.1} {:.1}' \
             fill='none' stroke='{fg}' stroke-width='13' \
             stroke-linecap='round' opacity='{opacity}'/>",
            60.0 - dx,
            86.0 - dy,
            60.0 + dx,
            86.0 - dy,
        );
    }
    let dot_opacity = match state {
        WifiState::Offline | WifiState::Disabled => 0.32,
        _ => 1.0,
    };
    body += &format!(
        "<circle cx='60' cy='86' r='10' fill='{fg}' opacity='{dot_opacity}'/>"
    );
    match state {
        WifiState::Disabled => {
            body += &format!(
                "<path d='M 10 92 L 110 8' fill='none' stroke='{fg}' \
                 stroke-width='13' stroke-linecap='round'/>"
            );
        }
        WifiState::Offline => {
            // The crossed badge: a solid disc with the
            // cross masked out of it, so the pill shows
            // through the X like the battery's digits.
            body += &format!(
                "<mask id='wifi-badge' maskUnits='userSpaceOnUse' x='0' y='0' \
                 width='120' height='100'>\
                 <rect width='120' height='100' fill='white'/>\
                 <path d='M 92 72 L 104 84 M 104 72 L 92 84' fill='none' \
                 stroke='black' stroke-width='7' stroke-linecap='round'/></mask>\
                 <circle cx='98' cy='78' r='17' fill='{fg}' \
                 mask='url(#wifi-badge)'/>"
            );
        }
        _ => {}
    }
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 120 100'>{body}</svg>"
    );
    let stream =
        gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        92,
        76,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

/// The caffeine mug, the old cup filled solid:
/// no saucer, no steam, the body 0.80h by 0.74h
/// with both lower corners curved, the right curve
/// flowing into a smaller handle set below the rim
/// whose roots run into the body so the join has
/// no break or gap. Handle stroke 0.13h, the same
/// line as the Wi-Fi arcs beside it. Canvas
/// 1.18h wide; tint follows the caller.
pub(crate) fn caffeine_texture(
    tint: Option<crate::theme::Rgb>,
) -> Option<gdk::Texture> {
    let fg = tint
        .unwrap_or_else(|| crate::theme::load_theme().icon)
        .css();
    // Square canvas, like every other glyph, so the
    // bar and the CC tile size it by the same rule.
    // The mark is the approved mug scaled by 100/118:
    // at the bar's 20px that keeps its content exactly
    // the size it had on the old 118-wide canvas, and
    // the tile's 36px brings its content to the
    // neighbours' height. Its mass centre sits on
    // the canvas centre, which is where the bar row's
    // optical centre (mic, battery) falls. Body
    // x 3..83, y 13..87,
    // radius 20.7; handle arc centre (90.4, 40.5),
    // radius 21, roots at x 65 inside the body;
    // handle top edge (centre - radius - half stroke)
    // sits flush with the body top at y 13, never
    // above it.
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'>         <g transform='translate(-1.23 9.93) scale(0.84746)'>         <path d='M 65 19.5 L 90.4 19.5 A 21 21 0 0 1 90.4 61.5 L 65 61.5'          fill='none' stroke='{fg}' stroke-width='13'/>         <path d='M 3 13 L 83 13 L 83 66.3 A 20.7 20.7 0 0 1 62.3 87          L 23.7 87 A 20.7 20.7 0 0 1 3 66.3 Z' fill='{fg}'/></g></svg>"
    );
    let stream =
        gtk4::gio::MemoryInputStream::from_bytes(&gtk4::glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        400,
        400,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

/// An app icon's texture: the icon theme's own colours,
/// or blended toward the theme's accent when the Icons
/// page's tint is on. (The colours were faded toward grey
/// for a while; the user asked for the icons as they are.)
pub(crate) fn icon_texture(theme: &gtk4::IconTheme, icon: &gio::Icon) -> Option<gdk::Texture> {
    let paintable = theme.lookup_by_gicon(
        icon,
        64,
        1,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    let path = paintable.file()?.path()?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 64, 64, true).ok()?;
    let pixbuf = if app_icon_tint() {
        tint_pixbuf(&pixbuf)
    } else {
        pixbuf
    };
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

/// Whether the Icons page's accent tint for app
/// icons is on, read from the shell's state file.
pub(crate) fn app_icon_tint() -> bool {
    let path = glib::home_dir().join(".config/jml-shell/state.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["icons_tint_accent"].as_bool())
        .unwrap_or(false)
}

/// Blend a pixbuf toward the theme's accent seed,
/// alpha untouched: every app icon keeps its shape
/// and picks up the accent's hue.
fn tint_pixbuf(pixbuf: &gtk4::gdk_pixbuf::Pixbuf) -> gtk4::gdk_pixbuf::Pixbuf {
    let seed = crate::theme::load_theme().seed;
    let accent = [seed.0 as u32, seed.1 as u32, seed.2 as u32];
    let w = pixbuf.width();
    let h = pixbuf.height();
    let n = pixbuf.n_channels() as usize;
    let stride = pixbuf.rowstride() as usize;
    let src = unsafe { pixbuf.pixels() };
    let mut out = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let o = y * stride + x * n;
            for (c, slot) in out[o..o + n].iter_mut().enumerate() {
                *slot = if c < 3 {
                    ((src[o + c] as u32 * 62 + accent[c] * 38) / 100) as u8
                } else {
                    src[o + c]
                };
            }
        }
    }
    gtk4::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(out),
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        pixbuf.has_alpha(),
        8,
        w,
        h,
        stride as i32,
    )
}

/// An app icon as a widget at a display size: the
/// theme's live gicon rendering normally, the tinted
/// bake when the tint is on, so the bar, the start
/// menu and the overview agree.
pub(crate) fn app_icon_image(icon: &impl glib::object::IsA<gio::Icon>, size: i32) -> gtk4::Image {
    use glib::object::Cast as _;
    let icon: &gio::Icon = icon.upcast_ref();
    if app_icon_tint() {
        if let Some(tex) = icon_texture(&crate::icon_theme(), icon) {
            let img = gtk4::Image::from_paintable(Some(&tex));
            img.set_pixel_size(size);
            return img;
        }
    }
    let img = gtk4::Image::from_gicon(icon);
    img.set_pixel_size(size);
    img
}

/// One tinted glyph texture from the bundled Quickshell assets.
/// The colour the shell's glyphs are tinted with: the
/// theme's own icon colour, so the microphone, battery,
/// Bluetooth, volume, Wi-Fi and indicator glyphs follow
/// the wallpaper and the light/dark mode like the rest
/// of the bar, instead of sitting at a fixed near-white
/// the way they did when this was a constant.
pub(crate) fn glyph_tint() -> (f32, f32, f32) {
    let icon = crate::theme::load_theme().icon;
    (icon.0 as f32, icon.1 as f32, icon.2 as f32)
}

/// The pair of theme colours every tinted texture on
/// the bar depends on: the icon colour for the plain
/// glyphs, the seed for the accent set. When it moves,
/// baked texture maps are stale and their owners
/// rebuild them.
pub(crate) fn tint_key() -> (crate::theme::Rgb, crate::theme::Rgb) {
    let t = crate::theme::load_theme();
    (t.icon, t.seed)
}

pub(crate) fn asset_texture(name: &str) -> Option<gdk::Texture> {
    asset_texture_tinted(name, glyph_tint())
}

/// A theme symbolic icon (the Wi-Fi set) rasterised and
/// tinted like the bundled glyphs: left to the icon
/// theme it would be coloured by the GTK theme, not by
/// this shell's palette, so the shape comes from the
/// theme and the colour from the palette, the same
/// bargain the bundled sets get.
pub(crate) fn symbolic_texture(name: &str, tint: (f32, f32, f32)) -> Option<gdk::Texture> {
    let theme = crate::icon_theme();
    let paintable = theme.lookup_icon(
        name,
        &[],
        64,
        1,
        gtk4::TextDirection::None,
        gtk4::IconLookupFlags::empty(),
    );
    let path = paintable.file()?.path()?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 64, 64, true).ok()?;
    let pixbuf = if pixbuf.has_alpha() {
        pixbuf
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()?
    };
    tint_texture(&pixbuf, tint)
}

pub(crate) fn asset_texture_tinted(name: &str, tint: (f32, f32, f32)) -> Option<gdk::Texture> {
    tint_texture(&asset_pixbuf(name, 64)?, tint)
}

/// A glyph texture fitted by its painted content into a
/// common square: the bundled sets pad their canvases
/// differently, so equal pixel sizes still draw at different
/// optical sizes. The glyph is trimmed to its alpha bounding
/// box and scaled to fit the square, centred, so a row of
/// glyphs from mixed sets reads at one uniform size.
pub(crate) fn asset_texture_fitted(name: &str) -> Option<gdk::Texture> {
    const RENDER: i32 = 96;
    const BOX: i32 = 40;
    // The painted content fits in FIT, not the whole canvas:
    // the built-in glyphs (Wi-Fi, Bluetooth, volume) leave air
    // around themselves in their own canvases, and a glyph
    // fitted edge to edge reads visibly larger than they do.
    const FIT: i32 = 32;
    // The coffee cup is wide and low, so fitted by
    // its width it lands short next to the cluster
    // glyphs, and its thin saucer leaves its weight
    // high in the box: its fit runs larger, for a
    // 14.5 px showing height against the Wi-Fi's
    // 15.5, and its content sits a step lower, which
    // puts it on the row's centre line by eye.
    let (fit, dy) = if name == "coffee" {
        (34.4, 2)
    } else {
        (FIT as f64, 0)
    };
    let pixbuf = asset_pixbuf(name, RENDER)?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    let src = unsafe { pixbuf.pixels() };
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if src[y as usize * rowstride + x as usize * channels + 3] >= 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < 0 {
        return None;
    }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    let cropped = pixbuf.new_subpixbuf(x0, y0, bw, bh);
    let scale = (fit / bw as f64).min(fit / bh as f64);
    let sw = ((bw as f64 * scale).round() as i32).max(1);
    let sh = ((bh as f64 * scale).round() as i32).max(1);
    let scaled = cropped.scale_simple(sw, sh, gtk4::gdk_pixbuf::InterpType::Bilinear)?;
    let canvas =
        gtk4::gdk_pixbuf::Pixbuf::new(gtk4::gdk_pixbuf::Colorspace::Rgb, true, 8, BOX, BOX)?;
    canvas.fill(0);
    scaled.copy_area(0, 0, sw, sh, &canvas, (BOX - sw) / 2, (BOX - sh) / 2 + dy);
    tint_texture(&canvas, glyph_tint())
}

pub(crate) fn asset_bytes(name: &str) -> Option<&'static [u8]> {
    let bytes: &[u8] = match name {
        "notif" => include_bytes!("../assets/notification.wav"),
        "notif-critical" => include_bytes!("../assets/notification-critical.wav"),
        "bluetooth-off" => include_bytes!("../assets/bluetooth-off-svgrepo-com.svg"),
        "bluetooth-on" => include_bytes!("../assets/bluetooth-on-svgrepo-com.svg"),
        "bluetooth-signal" => include_bytes!("../assets/bluetooth-signal-svgrepo-com.svg"),
        "bluetooth-connect" => include_bytes!("../assets/bluetooth-connect-svgrepo-com.svg"),
        "set-connected" => include_bytes!("../assets/link-connect-connection-seo-svgrepo-com.svg"),
        "bar-upload" => include_bytes!("../assets/upload-folder-svgrepo-com.svg"),
        "volume-off" => include_bytes!("../assets/volume-off-svgrepo-com.svg"),
        "volume-low" => include_bytes!("../assets/volume-low-svgrepo-com.svg"),
        "volume-medium" => include_bytes!("../assets/volume-medium-svgrepo-com.svg"),
        "volume-high" => include_bytes!("../assets/volume-high-svgrepo-com.svg"),
        "brightness-low" => include_bytes!("../assets/brightness-low-svgrepo-com.svg"),
        "brightness-medium" => include_bytes!("../assets/brightness-medium-svgrepo-com.svg"),
        "brightness-high" => include_bytes!("../assets/brightness-high-svgrepo-com.svg"),
        "battery-0" => include_bytes!("../assets/battery-0-svgrepo-com.svg"),
        "battery-1" => include_bytes!("../assets/battery-1-svgrepo-com.svg"),
        "battery-2" => include_bytes!("../assets/battery-2-svgrepo-com.svg"),
        "battery-3" => include_bytes!("../assets/battery-3-svgrepo-com.svg"),
        "battery-4" => include_bytes!("../assets/battery-4-svgrepo-com.svg"),
        "battery-5" => include_bytes!("../assets/battery-5-svgrepo-com.svg"),
        "battery-6" => include_bytes!("../assets/battery-6-svgrepo-com.svg"),
        "battery-7" => include_bytes!("../assets/battery-7-svgrepo-com.svg"),
        "battery-8" => include_bytes!("../assets/battery-8-svgrepo-com.svg"),
        "battery-9" => include_bytes!("../assets/battery-9-svgrepo-com.svg"),
        "battery-full" => include_bytes!("../assets/battery-full-svgrepo-com.svg"),
        "battery-charge" => include_bytes!("../assets/battery-charge-svgrepo-com.svg"),
        "moon" => include_bytes!("../assets/moon.svg"),
        "sun" => include_bytes!("../assets/sun.svg"),
        "wifi-excellent" => include_bytes!("../assets/wifi-excellent.svg"),
        "wifi-good" => include_bytes!("../assets/wifi-good.svg"),
        "wifi-ok" => include_bytes!("../assets/wifi-ok.svg"),
        "wifi-weak" => include_bytes!("../assets/wifi-weak.svg"),
        "wifi-none" => include_bytes!("../assets/wifi-none.svg"),
        "wifi-offline" => include_bytes!("../assets/wifi-offline.svg"),
        "wifi-disabled" => include_bytes!("../assets/wifi-disabled.svg"),
        "coffee" => include_bytes!("../assets/coffee-svgrepo-com.svg"),
        "moon" => include_bytes!("../assets/moon-svgrepo-com.svg"),
        "bell-off" => include_bytes!("../assets/bell-off-svgrepo-com.svg"),
        "display-mode" => include_bytes!("../assets/display-mode.svg"),
        "mic-on" => include_bytes!("../assets/mic-on.svg"),
        "mic-off" => include_bytes!("../assets/mic-off.svg"),
        "sm-search" => include_bytes!("../assets/search-alt-svgrepo-com.svg"),
        "sm-files" => include_bytes!("../assets/folder-alt-svgrepo-com.svg"),
        "sm-apps" => include_bytes!("../assets/apps-svgrepo-com.svg"),
        "sm-clipboard" => include_bytes!("../assets/clipboard-text-svgrepo-com.svg"),
        "sm-trash" => include_bytes!("../assets/trash-svgrepo-com.svg"),
        "sm-settings" => include_bytes!("../assets/settings-1-svgrepo-com.svg"),
        "sm-about" => include_bytes!("../assets/about-filled-svgrepo-com.svg"),
        "qa-home" => include_bytes!("../assets/home-svgrepo-com.svg"),
        "qa-documents" => include_bytes!("../assets/documents-svgrepo-com.svg"),
        "qa-downloads" => include_bytes!("../assets/download-svgrepo-com.svg"),
        "qa-pictures" => include_bytes!("../assets/camera-alt-1-svgrepo-com.svg"),
        "qa-music" => include_bytes!("../assets/music-svgrepo-com.svg"),
        "qa-videos" => include_bytes!("../assets/video-svgrepo-com.svg"),
        "set-quick" => include_bytes!("../assets/settings-quick.svg"),
        "set-appearance" => include_bytes!("../assets/settings-appearance.svg"),
        "set-bar" => include_bytes!("../assets/settings-bar.svg"),
        "set-icons" => include_bytes!("../assets/settings-icons.svg"),
        "set-media" => include_bytes!("../assets/settings-media.svg"),
        "set-clock" => include_bytes!("../assets/settings-clock.svg"),
        "set-lock" => include_bytes!("../assets/lock-svgrepo-com.svg"),
        "picker" => include_bytes!("../assets/picker-svgrepo-com.svg"),
        "download" => include_bytes!("../assets/download-svgrepo-com.svg"),
        "system-reboot" => include_bytes!("../assets/system-reboot-svgrepo-com.svg"),
        "weather-night" => include_bytes!("../assets/weather-clear-night.svg"),
        _ => return None,
    };
    Some(bytes)
}

pub(crate) fn asset_pixbuf(name: &str, size: i32) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    let bytes = asset_bytes(name)?;
    let stream = gtk4::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(bytes));
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        size,
        size,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    if pixbuf.has_alpha() {
        Some(pixbuf)
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()
    }
}

pub(crate) fn tint_texture(
    pixbuf: &gtk4::gdk_pixbuf::Pixbuf,
    tint: (f32, f32, f32),
) -> Option<gdk::Texture> {
    // The svgrepo glyphs are black silhouettes; the QML shell tinted
    // them with a ColorOverlay, here the tint is baked into the pixels.
    let width = pixbuf.width();
    let height = pixbuf.height();
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    // Safety: the pixbuf outlives the slice, which is only read.
    let src = unsafe { pixbuf.pixels() };
    let (tr, tg, tb) = tint;
    let mut out = vec![0u8; rowstride * height as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = y * rowstride + x * channels;
            out[i] = tr as u8;
            out[i + 1] = tg as u8;
            out[i + 2] = tb as u8;
            out[i + 3] = src[i + 3];
        }
    }
    let processed = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(out),
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width,
        height,
        rowstride as i32,
    );
    Some(gdk::Texture::for_pixbuf(&processed))
}

#[cfg(test)]
mod tests {
    use super::{
        battery_fill_tone, star_hue, wifi_lit_arcs, workspace_group, workspace_tile,
        WifiState,
    };

    #[test]
    fn workspace_tiles_repeat_every_four() {
        // Reading order, continuous across tens: workspace
        // 11, 21, ... continue the sequence instead of
        // restarting at the first tile.
        assert_eq!(workspace_tile(1), 0);
        assert_eq!(workspace_tile(2), 1);
        assert_eq!(workspace_tile(3), 2);
        assert_eq!(workspace_tile(4), 3);
        assert_eq!(workspace_tile(5), 0);
        assert_eq!(workspace_tile(10), 1);
        assert_eq!(workspace_tile(11), 2);
        assert_eq!(workspace_tile(12), 3);
        assert_eq!(workspace_tile(14), 1);
        assert_eq!(workspace_tile(15), 2);
        assert_eq!(workspace_tile(18), 1);
        assert_eq!(workspace_tile(20), 3);
        assert_eq!(workspace_tile(21), 0);
    }

    #[test]
    fn workspace_groups_step_hue_every_four() {
        assert_eq!(workspace_group(1), 0);
        assert_eq!(workspace_group(4), 0);
        assert_eq!(workspace_group(5), 1);
        assert_eq!(workspace_group(8), 1);
        assert_eq!(workspace_group(9), 2);
        assert_eq!(workspace_group(12), 2);
        assert_eq!(workspace_group(13), 3);
        assert_eq!(workspace_group(16), 3);
        assert_eq!(workspace_group(17), 0);
        assert_eq!(workspace_group(21), 1);
        // The star's hue steps 45 degrees per group in
        // OKLCH at fixed lightness and chroma: group 0
        // is the accent itself, later groups walk to
        // neighbouring hues without deepening.
        let accent = crate::theme::Rgb(246, 142, 102);
        assert_eq!(star_hue(accent, 0), accent);
        let base = crate::palette::color::rgb_to_oklch(accent);
        for group in 1..4 {
            let stepped = crate::palette::color::rgb_to_oklch(star_hue(accent, group));
            let delta = (stepped.h - base.h).rem_euclid(360.0);
            assert!(
                (delta - 45.0 * group as f32).abs() < 2.0,
                "group {group} hue delta {delta}"
            );
            assert!(
                (stepped.l - base.l).abs() < 0.02,
                "group {group} lightness {} vs {}",
                stepped.l,
                base.l
            );
        }
    }

    #[test]
    fn wifi_arc_ladder() {
        assert_eq!(wifi_lit_arcs(WifiState::Excellent), 3);
        assert_eq!(wifi_lit_arcs(WifiState::Good), 2);
        assert_eq!(wifi_lit_arcs(WifiState::Ok), 1);
        assert_eq!(wifi_lit_arcs(WifiState::Weak), 1);
        assert_eq!(wifi_lit_arcs(WifiState::None), 0);
        assert_eq!(wifi_lit_arcs(WifiState::Offline), 0);
        assert_eq!(wifi_lit_arcs(WifiState::Disabled), 0);
    }

    #[test]
    fn battery_tones_warn_only_while_discharging() {
        assert_eq!(battery_fill_tone(100, false), None);
        assert_eq!(battery_fill_tone(31, false), None);
        assert_eq!(battery_fill_tone(30, false), Some("#ffd60a"));
        assert_eq!(battery_fill_tone(21, false), Some("#ffd60a"));
        assert_eq!(battery_fill_tone(20, false), Some("#ff453a"));
        assert_eq!(battery_fill_tone(0, false), Some("#ff453a"));
        assert_eq!(battery_fill_tone(30, true), None);
        assert_eq!(battery_fill_tone(18, true), None);
    }
}
