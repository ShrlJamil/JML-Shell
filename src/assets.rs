//! Shared icon and texture helpers: the bundled
//! SVG assets (OSD and status glyphs, the start
//! mark) rendered to textures, tinted variants
//! that follow the active theme, and icon-theme
//! lookups for app entries. Everything is rendered
//! once and handed around as textures, never
//! re-decoded per frame.

use gtk4::gdk;
use gtk4::glib;
use gtk4::gio;
use gtk4::prelude::*;

/// The start button's icon: the user's own JMLSHELL mark
/// (white tiles, accent star), rendered from the shipped SVG
/// at 4x so it stays crisp at button size.
/// The start mark, Sahrul's own design, recoloured to
/// the current theme on every call: the tiles take the
/// mode's foreground pole, white on dark and black on
/// light, so the mark reads on the bar either way, and
/// the star takes the palette's seed, the shell's
/// accent. Callers that stay on screen register a
/// refresh; the start menu re-asks on every open.
pub(crate) fn start_icon_texture() -> Option<gdk::Texture> {
    let raw: &[u8] = include_bytes!("../assets/start-icon.svg");
    let theme = crate::theme::load_theme();
    let tiles = if theme.dark { "#FFFFFF" } else { "#000000" };
    let svg = String::from_utf8_lossy(raw)
        .replace("#FFFFFF", tiles)
        .replace("#F68E66", &theme.tertiary.css());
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
pub(crate) fn app_icon_image(
    icon: &impl glib::object::IsA<gio::Icon>,
    size: i32,
) -> gtk4::Image {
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
    let pixbuf =
        gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 64, 64, true).ok()?;
    let pixbuf = if pixbuf.has_alpha() {
        pixbuf
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()?
    };
    tint_texture(&pixbuf, tint)
}

/// A glyph texture in two tones. The battery family
/// is drawn as an outer shell with a separate fill
/// block inside it, and the two regions can take
/// different colours: the shell keeps one tint, the
/// fill another. The split is geometric — at the
/// 64 px raster the fill and the charge bolt live
/// strictly inside the rectangle below while the
/// shell's walls and the terminal cap stay outside
/// it, with an unpainted gap on every side (measured
/// on the shipped set), so every painted pixel
/// belongs to exactly one region and the two tones
/// partition the silhouette between them.
pub(crate) fn asset_texture_two_tone(
    name: &str,
    outer: (f32, f32, f32),
    inner: (f32, f32, f32),
) -> Option<gdk::Texture> {
    let pixbuf = asset_pixbuf(name, 64)?;
    let width = pixbuf.width();
    let height = pixbuf.height();
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    // Safety: the pixbuf outlives the slice, which is only read.
    let src = unsafe { pixbuf.pixels() };
    // The fill region in 64 px space, scaled to the
    // actual raster (the loader is asked for 64, but
    // keep the geometry honest if it ever differs).
    let sx = width as f32 / 64.0;
    let sy = height as f32 / 64.0;
    let (ix0, ix1) = ((10.0 * sx) as i32, (48.0 * sx) as i32);
    let (iy0, iy1) = ((20.0 * sy) as i32, (44.0 * sy) as i32);
    let mut out = vec![0u8; rowstride * height as usize];
    for y in 0..height {
        for x in 0..width {
            let i = y as usize * rowstride + x as usize * channels;
            let (r, g, b) = if x >= ix0 && x < ix1 && y >= iy0 && y < iy1 {
                inner
            } else {
                outer
            };
            out[i] = r as u8;
            out[i + 1] = g as u8;
            out[i + 2] = b as u8;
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

/// The charge glyph (a plug beside an empty shell)
/// with a level fill painted into the shell's
/// cavity, staged like the discharge ladder: the
/// plug and the shell take the outer tint, the fill
/// takes the inner one; the caller decides the
/// tones (charging passes the plain tint for both,
/// the warning tones belong to discharging). The
/// fill rectangle is measured
/// clear of every painted pixel of the charge glyph
/// at the 64 px raster — the plug's rightmost reach
/// is x 23 and its cable sits at x 12..16, the
/// shell's left wall ends at x 23, the right wall's
/// inner edge is at x 45 — so a fill spanning
/// x 27..44 at most, in the level fills' own band
/// y 24..39, can never touch the plug or the shell.
/// Below the wall's end the shell's left side is
/// gone (the notch the plug faces), and there the
/// fill reaches left to x 19, still 3 px clear of
/// the plug's cable at x 12..16, so the lower half
/// of the cavity fills from its true left edge
/// instead of leaving the notch empty. The left
/// edge does not step between the two starts: it
/// sweeps down in a quarter arc centred where the
/// notch reach begins, echoing the plug head's own
/// rounded corner rather than cutting past it.
/// Stage widths scale the discharge ladder's
/// measured fill widths into this glyph's narrower
/// cavity.
pub(crate) fn asset_texture_charge_fill(
    stage: i32,
    outer: (f32, f32, f32),
    inner: (f32, f32, f32),
) -> Option<gdk::Texture> {
    const LEVEL_FILL_W: [i32; 11] = [0, 9, 11, 14, 17, 19, 22, 25, 27, 30, 33];
    let pixbuf = asset_pixbuf("battery-charge", 64)?;
    let width = pixbuf.width();
    let height = pixbuf.height();
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    // Safety: the pixbuf outlives the slice, which is only read.
    let src = unsafe { pixbuf.pixels() };
    let sx = width as f32 / 64.0;
    let sy = height as f32 / 64.0;
    let stage = stage.clamp(0, 10) as usize;
    let fw = ((LEVEL_FILL_W[stage] * 17 + 16) as f32 / 33.0 * sx).round() as i32;
    let (fx_top, fx_notch, fy0, fy1) = (
        (27.0 * sx) as i32,
        (19.0 * sx) as i32,
        (24.0 * sy) as i32,
        (40.0 * sy) as i32,
    );
    // The arc between the two left starts: centre at
    // (fx_notch, arc_cy), radius the starts' distance.
    let arc_cy = 26.0 * sy;
    let arc_r = (fx_top - fx_notch) as f32;
    let mut out = vec![0u8; rowstride * height as usize];
    for y in 0..height {
        for x in 0..width {
            let i = y as usize * rowstride + x as usize * channels;
            if src[i + 3] >= 8 {
                out[i] = outer.0 as u8;
                out[i + 1] = outer.1 as u8;
                out[i + 2] = outer.2 as u8;
                out[i + 3] = src[i + 3];
            } else if fw > 0 && y >= fy0 && y < fy1 {
                let dy = y as f32 - arc_cy;
                let fx0 = if dy <= 0.0 {
                    fx_top
                } else if dy >= arc_r {
                    fx_notch
                } else {
                    fx_notch + (arc_r * arc_r - dy * dy).sqrt().round() as i32
                };
                if x >= fx0 && x < fx_top + fw {
                    out[i] = inner.0 as u8;
                    out[i + 1] = inner.1 as u8;
                    out[i + 2] = inner.2 as u8;
                    out[i + 3] = 255;
                }
            }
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
    let canvas = gtk4::gdk_pixbuf::Pixbuf::new(
        gtk4::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        BOX,
        BOX,
    )?;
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

pub(crate) fn tint_texture(pixbuf: &gtk4::gdk_pixbuf::Pixbuf, tint: (f32, f32, f32)) -> Option<gdk::Texture> {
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