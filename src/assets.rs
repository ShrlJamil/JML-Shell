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
        .replace("#F68E66", &theme.seed.css());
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

/// The same glyph tinted with the palette accent, for states
/// that ask for attention (battery charging or critically low,
/// the QML colour for both).
pub(crate) fn asset_texture_accent(name: &str) -> Option<gdk::Texture> {
    let hex = crate::theme::accent_hex();
    let channel = |i: usize| {
        hex.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .unwrap_or(246) as f32
    };
    let tint = if hex.len() == 7 && hex.starts_with('#') {
        (channel(1), channel(3), channel(5))
    } else {
        (246.0, 142.0, 102.0)
    };
    asset_texture_tinted(name, tint)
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
    let scale = (FIT as f64 / bw as f64).min(FIT as f64 / bh as f64);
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
    scaled.copy_area(0, 0, sw, sh, &canvas, (BOX - sw) / 2, (BOX - sh) / 2);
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
        "coffee" => include_bytes!("../assets/coffee-svgrepo-com.svg"),
        "moon" => include_bytes!("../assets/moon-svgrepo-com.svg"),
        "bell-off" => include_bytes!("../assets/bell-off-svgrepo-com.svg"),
        "display-mode" => include_bytes!("../assets/display-mode.svg"),
        "mic-on" => include_bytes!("../assets/mic-on.svg"),
        "mic-off" => include_bytes!("../assets/mic-off.svg"),
        "sm-search" => include_bytes!("../assets/search-svgrepo-com.svg"),
        "sm-files" => include_bytes!("../assets/folder-open-svgrepo-com.svg"),
        "sm-apps" => include_bytes!("../assets/app-store-add-svgrepo-com.svg"),
        "sm-clipboard" => include_bytes!("../assets/clipboard-svgrepo-com.svg"),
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