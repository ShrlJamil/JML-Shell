//! The shell's own colour generator, replacing wallust: it
//! extracts candidate colours from the active wallpaper,
//! builds a Material-style scheme from the chosen seed, and
//! derives the shell's whole theme from it. The generated
//! theme is cached in ~/.config/jml-shell/theme.json so
//! startup never waits on image decoding, and the Hyprland
//! colour file wallust used to write is written here too.
//!
//! Choices live in state.json next to everything else:
//! `dynamic_color` (bool), `color_style` (a Style id),
//! `dark_mode` (bool), and `seed_by_wallpaper`, a map from
//! wallpaper path to the seed the user picked for it.
//! `picked_by_wallpaper` holds the eyedropper picks per
//! wallpaper, which the palette row shows alongside the
//! extracted candidates. A
//! wallpaper with no recorded pick gets the best extracted
//! candidate; a wallpaper the user has never seen themed
//! before is the only one that starts from the automatic
//! choice.

pub(crate) mod color;
mod extract;
mod scheme;

pub(crate) use extract::candidates_from_file;
pub(crate) use scheme::{scheme_for, theme_from, Style};

use crate::theme::{home, prefs_path, read_json, Rgb, Theme};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Seed used when there is no wallpaper or it yields no
/// candidates at all: the calm blue the old theme fell back
/// to, so the shell never starts unthemed.
const DEFAULT_SEED: Rgb = Rgb(97, 140, 242);

#[derive(Clone)]
struct Settings {
    dynamic: bool,
    style: Style,
    dark: bool,
    font: String,
}

fn state_value() -> Value {
    std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn merge_state(key: &str, value: Value) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut root = state_value();
    if !root.is_object() {
        root = json!({});
    }
    root[key] = value;
    if let Ok(text) = serde_json::to_string(&root) {
        let _ = std::fs::write(&path, text);
    }
}

fn load_settings() -> Settings {
    let state = state_value();
    // The mode and font used to live in the Quickshell
    // preferences; they are the migration fallback until the
    // shell's own keys are written.
    let prefs = prefs_path()
        .and_then(|path| read_json(&path))
        .unwrap_or(Value::Null);
    Settings {
        dynamic: state["dynamic_color"].as_bool().unwrap_or(true),
        style: state["color_style"]
            .as_str()
            .map(Style::from_id)
            .unwrap_or(Style::TonalSpot),
        dark: state["dark_mode"]
            .as_bool()
            .or_else(|| prefs["appearance"]["darkMode"].as_bool())
            .unwrap_or(true),
        font: state["font_family"]
            .as_str()
            .or_else(|| prefs["typography"]["fontFamily"].as_str())
            .unwrap_or("Inter")
            .to_string(),
    }
}

/// The wallpaper the engine last set, from the shared state.
fn current_wallpaper() -> Option<PathBuf> {
    let raw = state_value()["wallpaper"].as_str()?.to_string();
    let path = PathBuf::from(raw);
    path.is_file().then_some(path)
}

fn chosen_seed(wallpaper: &Path) -> Option<Rgb> {
    let map = state_value()["seed_by_wallpaper"].clone();
    map.get(wallpaper.to_string_lossy().as_ref())
        .and_then(|value| value.as_str())
        .and_then(Rgb::from_hex)
}

// ---------- the generated-theme cache ----------

fn theme_json_path() -> PathBuf {
    PathBuf::from(format!("{}/.config/jml-shell/theme.json", home()))
}

fn theme_to_json(theme: &Theme) -> Value {
    json!({
        "dark": theme.dark,
        "font": theme.font,
        "seed": theme.seed.css(),
        "panel_bg": theme.panel_bg.css(),
        "panel_surface": theme.panel_surface.css(),
        "panel_raised": theme.panel_raised.css(),
        "sunken": theme.sunken.css(),
        "active": theme.active.css(),
        "active_hover": theme.active_hover.css(),
        "on_active": theme.on_active.css(),
        "text": theme.text.css(),
        "text_muted": theme.text_muted.css(),
        "icon": theme.icon.css(),
        "secondary": theme.secondary.css(),
        "tertiary": theme.tertiary.css(),
        "hover_rgba": theme.hover_rgba,
    })
}

fn theme_from_json(value: &Value) -> Option<Theme> {
    let hex = |key: &str| value.get(key).and_then(|v| v.as_str()).and_then(Rgb::from_hex);
    Some(Theme {
        dark: value["dark"].as_bool()?,
        font: value["font"].as_str()?.to_string(),
        seed: hex("seed")?,
        panel_bg: hex("panel_bg")?,
        panel_surface: hex("panel_surface")?,
        panel_raised: hex("panel_raised")?,
        sunken: hex("sunken")?,
        active: hex("active")?,
        active_hover: hex("active_hover")?,
        on_active: hex("on_active")?,
        text: hex("text")?,
        text_muted: hex("text_muted")?,
        icon: hex("icon")?,
        secondary: hex("secondary").unwrap_or_else(|| hex("seed").unwrap_or(Rgb(0, 0, 0))),
        tertiary: hex("tertiary").unwrap_or_else(|| hex("seed").unwrap_or(Rgb(0, 0, 0))),
        hover_rgba: value["hover_rgba"].as_str()?.to_string(),
    })
}

/// The cached theme, when it was generated for exactly the
/// current settings and wallpaper.
fn cached_theme(settings: &Settings, wallpaper: Option<&Path>) -> Option<(Theme, Vec<Rgb>)> {
    let stored = read_json(&theme_json_path())?;
    let wallpaper_matches = stored["wallpaper"].as_str()
        == wallpaper.map(|path| path.to_string_lossy().into_owned()).as_deref();
    if !wallpaper_matches
        || stored["style"].as_str() != Some(settings.style.id())
        || stored["dynamic"].as_bool() != Some(settings.dynamic)
        || stored["dark"].as_bool() != Some(settings.dark)
    {
        return None;
    }
    let theme = theme_from_json(&stored["theme"])?;
    let candidates = stored["candidates"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str().and_then(Rgb::from_hex))
                .collect()
        })
        .unwrap_or_default();
    Some((theme, candidates))
}

// ---------- generation ----------

/// Build the theme from a known seed and candidate set,
/// persist it, refresh the Hyprland colour file, and hand
/// the theme back. No image decoding happens here.
fn finish(
    settings: &Settings,
    seed: Rgb,
    candidates: &[Rgb],
    wallpaper: Option<&Path>,
) -> Theme {
    let (style, effective_seed) = if settings.dynamic {
        (settings.style, seed)
    } else {
        // Dynamic Colour off: the built-in neutral theme is
        // the Monochrome scheme, which ignores the seed.
        (Style::Monochrome, seed)
    };
    let scheme = scheme_for(style, effective_seed);
    let mut theme = theme_from(&scheme, settings.dark, settings.font.clone(), effective_seed);
    // Tertiary comes from the wallpaper itself: the
    // candidate whose hue sits farthest from the seed, so
    // a blue wallpaper with orange mountains gives an
    // orange tertiary. Falls back to the scheme tertiary
    // when no candidate is vivid and distant enough.
    if settings.dynamic {
        let seed_h = color::rgb_to_oklch(effective_seed).h;
        let mut best: Option<(f32, Rgb)> = None;
        for candidate in candidates {
            let oklch = color::rgb_to_oklch(*candidate);
            if oklch.c < 0.08 {
                continue;
            }
            let mut dist = (oklch.h - seed_h).abs() % 360.0;
            if dist > 180.0 {
                dist = 360.0 - dist;
            }
            if dist < 40.0 {
                continue;
            }
            let score = dist + oklch.c * 100.0;
            if best.map(|(b, _)| score > b).unwrap_or(true) {
                best = Some((score, *candidate));
            }
        }
        if let Some((_, pick)) = best {
            let oklch = color::rgb_to_oklch(pick);
            theme.tertiary = color::TonalPalette::new(oklch.h, oklch.c.min(0.17))
                .at(if settings.dark { 75.0 } else { 50.0 });
        }
    }
    let stored = json!({
        "version": 1,
        "wallpaper": wallpaper.map(|path| path.to_string_lossy().into_owned()),
        "style": settings.style.id(),
        "dynamic": settings.dynamic,
        "dark": settings.dark,
        "candidates": candidates.iter().map(|c| c.css()).collect::<Vec<_>>(),
        "theme": theme_to_json(&theme),
    });
    if let Ok(text) = serde_json::to_string_pretty(&stored) {
        let _ = std::fs::write(theme_json_path(), text);
    }
    write_hypr_colors(&scheme, &theme, candidates, settings.dark);
    theme
}

/// The full pipeline: decode the wallpaper, extract its
/// candidates, resolve the seed (the user's recorded pick
/// for this wallpaper wins over the automatic best), and
/// finish. Safe to call off the main thread.
pub(crate) fn generate_theme(wallpaper: Option<&Path>) -> Theme {
    let settings = load_settings();
    let (seed, candidates) = match wallpaper {
        Some(path) => {
            let candidates = candidates_from_file(path);
            let seed = chosen_seed(path)
                .or_else(|| candidates.first().copied())
                .unwrap_or(DEFAULT_SEED);
            (seed, candidates)
        }
        None => (DEFAULT_SEED, Vec::new()),
    };
    finish(&settings, seed, &candidates, wallpaper)
}

/// The theme the shell should be wearing right now: the
/// cache when it is current, a fresh generation otherwise.
pub(crate) fn current_theme() -> Theme {
    let settings = load_settings();
    let wallpaper = current_wallpaper();
    if let Some((theme, _)) = cached_theme(&settings, wallpaper.as_deref()) {
        return theme;
    }
    generate_theme(wallpaper.as_deref())
}

pub(crate) fn notify_theme_changed() {
    crate::anim::invalidate_frozen();
    crate::bar::refresh_bar_theme();
    crate::control_center::refresh_theme();
    crate::settings::reload_theme();
    crate::control_center::qs_scale::refresh_all_colors();
    crate::colorexport::apply();
}

/// Regenerate for a wallpaper that was just set, off the
/// main thread (decoding is the slow part), then repaint
/// every themed surface. The path travels with the call:
/// the engine only records the new wallpaper in the shared
/// state once its own decode lands, and the generator must
/// not race that write by reading the state back.
pub(crate) fn regenerate_async_for(path: std::path::PathBuf) {
    gtk4::glib::spawn_future_local(async move {
        let _ = gtk4::gio::spawn_blocking(move || {
            generate_theme(Some(&path));
        })
        .await;
        notify_theme_changed();
    });
}

/// Regenerate from the seed and candidates already on
/// record, with no decoding: the mode flip and the seed
/// pick both know everything they need.
fn regenerate_from_record(settings: &Settings) -> Theme {
    let wallpaper = current_wallpaper();
    if let Some((_, candidates)) = cached_theme(settings, wallpaper.as_deref()) {
        let seed = wallpaper
            .as_deref()
            .and_then(chosen_seed)
            .or_else(|| candidates.first().copied())
            .unwrap_or(DEFAULT_SEED);
        return finish(settings, seed, &candidates, wallpaper.as_deref());
    }
    generate_theme(wallpaper.as_deref())
}

// ---------- public controls ----------

/// Switch dark or light mode: record it, run the system
/// bridge script (portal colour scheme, GTK theme
/// counterpart, Kvantum), and regenerate in the new mode.
pub(crate) fn set_dark_mode(dark: bool) {
    merge_state("dark_mode", json!(dark));
    let script = format!("{}/.config/quickshell/scripts/theme-mode.sh", home());
    let _ = std::process::Command::new(script)
        .arg(if dark { "dark" } else { "light" })
        .spawn();
    let settings = load_settings();
    regenerate_from_record(&settings);
    notify_theme_changed();
}

/// The Appearance page's view of the generator's
/// switches, in one read: dynamic colour on or off, the
/// colour style, and the dark mode.
pub(crate) fn controls() -> (bool, Style, bool) {
    let settings = load_settings();
    (settings.dynamic, settings.style, settings.dark)
}

/// Turn Dynamic Colour on or off and regenerate: off
/// means the built-in neutral (Monochrome) theme.
pub(crate) fn set_dynamic(dynamic: bool) {
    merge_state("dynamic_color", json!(dynamic));
    let settings = load_settings();
    regenerate_from_record(&settings);
    notify_theme_changed();
}

/// Record a colour style pick and regenerate in it.
pub(crate) fn set_style(style: Style) {
    merge_state("color_style", json!(style.id()));
    let settings = load_settings();
    regenerate_from_record(&settings);
    notify_theme_changed();
}

/// Record a seed pick for the current wallpaper and
/// regenerate around it. The Appearance page's palette row
/// and colour picker both land here.
pub(crate) fn set_seed_for_current(seed: Rgb) {
    if let Some(wallpaper) = current_wallpaper() {
        let mut map = state_value()["seed_by_wallpaper"].clone();
        if !map.is_object() {
            map = json!({});
        }
        map[wallpaper.to_string_lossy().as_ref()] = json!(seed.css());
        merge_state("seed_by_wallpaper", map);
    }
    let settings = load_settings();
    regenerate_from_record(&settings);
    notify_theme_changed();
}

/// Record an eyedropper pick for the current
/// wallpaper, so the palette row can keep showing it
/// next to the extracted candidates. The pick itself
/// becomes the seed through set_seed_for_current,
/// which the picker calls as well; this list is only
/// the row's memory, capped at the last eight picks
/// per wallpaper so the row cannot grow without end.
pub(crate) fn add_pick_for_current(pick: Rgb) {
    let Some(wallpaper) = current_wallpaper() else {
        return;
    };
    let key = wallpaper.to_string_lossy().to_string();
    let state = state_value();
    let mut list: Vec<String> = state
        .get("picked_by_wallpaper")
        .and_then(|m| m.get(&key))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let css = pick.css();
    if list.contains(&css) {
        return;
    }
    list.push(css);
    while list.len() > 8 {
        list.remove(0);
    }
    let mut map = state.get("picked_by_wallpaper").cloned().unwrap_or(json!({}));
    if !map.is_object() {
        map = json!({});
    }
    map[key] = json!(list);
    merge_state("picked_by_wallpaper", map);
}

/// The eyedropper picks recorded for one wallpaper,
/// in the order they were picked.
pub(crate) fn picked_for(path: &Path) -> Vec<Rgb> {
    let key = path.to_string_lossy();
    state_value()
        .get("picked_by_wallpaper")
        .and_then(|m| m.get(key.as_ref()))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .filter_map(Rgb::from_hex)
                .collect()
        })
        .unwrap_or_default()
}

/// The extracted candidates for an image, for the
/// Appearance page's palette row.
pub(crate) fn candidates_for(path: &Path) -> Vec<Rgb> {
    candidates_from_file(path)
}

// ---------- the Hyprland colour file ----------

/// The colours Hyprland's config reads (window borders and
/// friends), in the same file and format the wallust
/// template produced, so a regeneration keeps the
/// compositor in step with the shell.
fn write_hypr_colors(
    scheme: &scheme::Scheme,
    theme: &Theme,
    candidates: &[Rgb],
    dark: bool,
) {
    use color::TonalPalette;
    let grey = |tone: f32| TonalPalette::new(0.0, 0.0).at(tone).css();
    let vivid = |hue: f32| TonalPalette::new(hue, 0.15).at(58.0).css();
    let nearest = |target: f32| -> String {
        let mut best: Option<(f32, Rgb)> = None;
        for candidate in candidates {
            let oklch = color::rgb_to_oklch(*candidate);
            if oklch.c < 0.05 {
                continue;
            }
            let mut delta = (oklch.h - target).abs().rem_euclid(360.0);
            if delta > 180.0 {
                delta = 360.0 - delta;
            }
            if best.map(|(d, _)| delta < d).unwrap_or(true) {
                best = Some((delta, *candidate));
            }
        }
        match best {
            Some((delta, color)) if delta < 45.0 => {
                TonalPalette::new(color::rgb_to_oklch(color).h, 0.15)
                    .at(58.0)
                    .css()
            }
            _ => vivid(target),
        }
    };
    let content = format!(
        "return {{\n\
         \tbg = \"{}\",\n\
         \tfg = \"{}\",\n\
         \n\
         \taccent = \"{}\",\n\
         \taccent_dim = \"{}\",\n\
         \n\
         border = \"{}\",\n\
         \tborder_active = \"{}\",\n\
         \n\
         \tred = \"{}\",\n\
         \tgreen = \"{}\",\n\
         \tyellow = \"{}\",\n\
         \tblue = \"{}\",\n\
         \tmagenta = \"{}\",\n\
         \tcyan = \"{}\",\n\
         \tbtn_close = \"{}\",\n\
         \tbtn_min = \"{}\",\n\
         \tbtn_max = \"{}\",\n\
         \tbar_bg = \"{}\",\n\
         \tbar_fg = \"{}\",\n\
         }}\n",
        scheme.surface.at(if dark { 10.0 } else { 97.0 }).css(),
        theme.text.css(),
        scheme.primary.at(58.0).css(),
        scheme.primary.at(45.0).css(),
        grey(24.0),
        grey(if dark { 63.0 } else { 38.0 }),
        nearest(25.0),
        nearest(145.0),
        nearest(85.0),
        nearest(260.0),
        nearest(330.0),
        nearest(195.0),
        TonalPalette::new(18.0, 0.15).at(68.0).css(),
        TonalPalette::new(45.0, 0.12).at(66.0).css(),
        TonalPalette::new(150.0, 0.13).at(66.0).css(),
        grey(if dark { 13.0 } else { 93.0 }),
        theme.text.css(),
    );
    let path = PathBuf::from(format!("{}/.config/hypr/modules/colors.lua", home()));
    let _ = std::fs::write(path, content);
}

// ---------- debugging ----------

/// `jml-shell --dump-palette <image>`: print the extracted
/// candidates and the theme every style would build from
/// them, as JSON, without starting the shell.
pub(crate) fn dump(path: &Path) {
    let candidates = candidates_from_file(path);
    let seed = candidates.first().copied().unwrap_or(DEFAULT_SEED);
    let mut styles = serde_json::Map::new();
    for style in Style::ALL {
        let scheme = scheme_for(style, seed);
        styles.insert(
            style.id().to_string(),
            json!({
                "label": style.label(),
                "dark": theme_to_json(&theme_from(&scheme, true, "Inter".to_string(), seed)),
                "light": theme_to_json(&theme_from(&scheme, false, "Inter".to_string(), seed)),
            }),
        );
    }
    let out = json!({
        "image": path.to_string_lossy(),
        "candidates": candidates.iter().map(|c| c.css()).collect::<Vec<_>>(),
        "seed": seed.css(),
        "styles": styles,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&out).unwrap_or_default()
    );
}
