//! The shell's theme: the Theme struct the palette
//! generator produces, and the stylesheet every themed
//! surface shares. Kept apart from any one feature so the
//! bar, the Control Center and the start menu all drink
//! from the same well.

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn css(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    pub(crate) fn from_hex(s: &str) -> Option<Rgb> {
        let s = s.strip_prefix('#')?;
        if s.len() != 6 {
            return None;
        }
        Some(Rgb(
            u8::from_str_radix(&s[0..2], 16).ok()?,
            u8::from_str_radix(&s[2..4], 16).ok()?,
            u8::from_str_radix(&s[4..6], 16).ok()?,
        ))
    }
    pub fn from_unit(r: f32, g: f32, b: f32) -> Rgb {
        Rgb(
            (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (b.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

#[derive(Clone)]
pub(crate) struct Theme {
    pub(crate) dark: bool,
    pub(crate) font: String,
    pub(crate) seed: Rgb,
    pub(crate) panel_bg: Rgb,
    pub(crate) panel_surface: Rgb,
    pub(crate) panel_raised: Rgb,
    pub(crate) sunken: Rgb,
    pub(crate) active: Rgb,
    pub(crate) active_hover: Rgb,
    pub(crate) on_active: Rgb,
    pub(crate) text: Rgb,
    pub(crate) text_muted: Rgb,
    pub(crate) icon: Rgb,
    pub(crate) secondary: Rgb,
    pub(crate) tertiary: Rgb,
    pub(crate) hover_rgba: String,
}

pub(crate) fn home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

pub(crate) fn read_json(path: &std::path::Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// The Quickshell preferences file lives under
/// ~/.local/state/quickshell/by-shell/<hash>/preferences.json.
pub(crate) fn prefs_path() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(format!("{}/.local/state/quickshell/by-shell", home()));
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let candidate = entry.path().join("preferences.json");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// The theme's seed colour as a hex string, for the one
/// place that needs a literal colour instead of a CSS
/// variable: the Pango markup highlighting matched
/// characters in the start menu's search results.
pub(crate) fn accent_hex() -> String {
    crate::palette::current_theme().seed.css()
}

/// The shell's current theme, from the palette generator:
/// its cache when current, a fresh generation otherwise.
pub(crate) fn load_theme() -> Theme {
    crate::palette::current_theme()
}

/// The shell-wide transparency preference: one
/// switch in state.json ("transparency_enabled").
/// It belongs to the sidebar zones only: the start
/// menu's left rail, the Settings rail, and the
/// Control Center's rail, whose paint reads its
/// alpha through zone_alpha(). Panel backgrounds
/// proper always stay opaque.
pub(crate) fn transparency_enabled() -> bool {
    read_json(&crate::state_json_path())
        .and_then(|root| root["transparency_enabled"].as_bool())
        .unwrap_or(false)
}

pub(crate) fn set_transparency_enabled(on: bool) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the shell's
    // other keys.
    let mut root = read_json(&path).unwrap_or_else(|| serde_json::json!({}));
    root["transparency_enabled"] = serde_json::json!(on);
    if let Ok(text) = serde_json::to_string(&root) {
        let _ = std::fs::write(&path, text);
    }
}

/// The alpha the shared panel background paints
/// with: fully opaque normally, eased when the
/// transparency switch is on. A fixed step for
/// now; a slider can drive this later without
/// touching the paint sites.
/// The alpha the sidebar zones paint at: glass
/// (90% surface over whatever sits behind the
/// panel) while the transparency switch is on,
/// fully opaque while it is off.
pub(crate) fn zone_alpha() -> f64 {
    // The left rail carries the surface material;
    // panel bodies stay solid.
    surface_mode().panel_alpha()
}

/// The surface material: how panel backgrounds meet
/// what sits behind them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SurfaceMode {
    Opaque,
    Transparent,
    Frosted,
    Blur,
}

impl SurfaceMode {
    pub(crate) const ALL: [SurfaceMode; 4] = [
        SurfaceMode::Opaque,
        SurfaceMode::Transparent,
        SurfaceMode::Frosted,
        SurfaceMode::Blur,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            SurfaceMode::Opaque => "Opaque",
            SurfaceMode::Transparent => "Transparent",
            SurfaceMode::Frosted => "Frosted",
            SurfaceMode::Blur => "Blur",
        }
    }
    fn key(self) -> &'static str {
        match self {
            SurfaceMode::Opaque => "opaque",
            SurfaceMode::Transparent => "transparent",
            SurfaceMode::Frosted => "frosted",
            SurfaceMode::Blur => "blur",
        }
    }
    /// Panel background alpha for this material.
    /// The Transparency slider drives it: 0 is solid,
    /// 100 is fully see-through. Opaque ignores it.
    pub(crate) fn panel_alpha(self) -> f64 {
        match self {
            SurfaceMode::Opaque => 1.0,
            _ => 1.0 - surface_transparency() / 100.0,
        }
    }
    /// Hyprland blur variant for this material, when
    /// the compositor blurs behind the panels.
    pub(crate) fn blur_variant(self) -> Option<i32> {
        match self {
            SurfaceMode::Frosted => Some(1),
            SurfaceMode::Blur => Some(0),
            _ => None,
        }
    }
}

/// Whether this Hyprland has blur variants at all.
/// They landed in 0.57; below that only the plain
/// kawase blur exists, so Frosted hides.
pub(crate) fn blur_variants_available() -> bool {
    let Some(line) = crate::hypr::version_string() else {
        return false;
    };
    let mut parts = line
        .split_whitespace()
        .nth(1)
        .unwrap_or("")
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok());
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    major > 0 || minor >= 57
}

/// The surface modes this Hyprland can actually do.
pub(crate) fn available_surface_modes() -> Vec<SurfaceMode> {
    if blur_variants_available() {
        SurfaceMode::ALL.to_vec()
    } else {
        vec![
            SurfaceMode::Opaque,
            SurfaceMode::Transparent,
            SurfaceMode::Blur,
        ]
    }
}

pub(crate) fn surface_mode() -> SurfaceMode {
    let key = read_json(&crate::state_json_path())
        .and_then(|root| root["surface_mode"].as_str().map(str::to_string));
    match key.as_deref() {
        Some("transparent") => SurfaceMode::Transparent,
        Some("frosted") => SurfaceMode::Frosted,
        Some("blur") => SurfaceMode::Blur,
        Some("opaque") => SurfaceMode::Opaque,
        _ if transparency_enabled() => SurfaceMode::Transparent,
        _ => SurfaceMode::Opaque,
    }
}

/// The Transparency slider value, 0..=100.
pub(crate) fn surface_transparency() -> f64 {
    read_json(&crate::state_json_path())
        .and_then(|v| v.get("surface_transparency").and_then(|t| t.as_f64()))
        .unwrap_or(70.0)
        .clamp(0.0, 100.0)
}

pub(crate) fn set_surface_transparency(value: f64) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut root = read_json(&path).unwrap_or_else(|| serde_json::json!({}));
    root["surface_transparency"] = serde_json::json!(value.clamp(0.0, 100.0));
    if let Ok(text) = serde_json::to_string(&root) {
        let _ = std::fs::write(&path, text);
    }
}

pub(crate) fn set_surface_mode(mode: SurfaceMode) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut root = read_json(&path).unwrap_or_else(|| serde_json::json!({}));
    root["surface_mode"] = serde_json::json!(mode.key());
    if let Ok(text) = serde_json::to_string(&root) {
        let _ = std::fs::write(&path, text);
    }
    apply_surface_mode(mode);
}

/// Ask Hyprland to blur behind the shell surfaces
/// for the frosted materials, with the variant that
/// gives each its character. Runtime rules only:
/// the user's own config is never touched.
pub(crate) fn apply_surface_mode(mode: SurfaceMode) {
    let lua = match mode.blur_variant() {
        Some(variant) => format!(
            "hl.config({{decoration={{blur={{enabled=true, variant={variant}}}}}}});              hl.layer_rule({{name='jml-shell-blur', match={{namespace='^jml-.*$'}}, blur=true, ignore_alpha=0.05}});              hl.window_rule({{name='jml-shell-no-window-blur', match={{class='.*'}}, no_blur=true}})"
        ),
        None => "hl.layer_rule({name='jml-shell-blur', match={namespace='^jml-.*$'}, blur=false}); hl.window_rule({name='jml-shell-no-window-blur', match={class='.*'}, no_blur=false})"
            .to_string(),
    };
    let _ = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

pub(crate) fn theme_css(t: &Theme) -> String {
    format!(
        "
.qs-panel {{ background-color: transparent; border-radius: 24px; color: {text}; font-family: '{font}'; }}
.pop-card {{ background-color: {panel_bg}; border-radius: 16px; color: {text}; font-family: '{font}'; padding: 16px; }}
.pop-big {{ font-size: 26px; font-weight: 700; color: {text}; }}
.pop-status {{ font-size: 12px; font-weight: 600; color: {muted}; }}
.pop-date {{ font-size: 12px; color: {muted}; }}
.pop-row-label {{ font-size: 12px; color: {muted}; }}
.pop-row-value {{ font-size: 12px; font-weight: 600; color: {text}; }}
.pop-bar {{ min-height: 6px; }}
.pop-bar trough {{ background-color: {sunken}; border-radius: 999px; min-height: 6px; }}
.pop-bar progress {{ background-color: {active}; border-radius: 999px; min-height: 6px; }}
.pop-cal-title {{ font-size: 13px; font-weight: 700; color: {text}; }}
.pop-dow {{ font-size: 10px; font-weight: 700; color: {muted}; }}
.pop-day {{ font-size: 12px; font-weight: 500; color: {text}; border-radius: 999px; }}
.pop-day.dim {{ color: {muted}; }}
.pop-day.today {{ background-color: {active}; color: {on_active}; font-weight: 700; }}
.qs-uptime {{ font-size: 13px; font-weight: 700; color: {muted}; }}
.qs-iconbtn {{ background-image: none; background-color: {sunken}; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-iconbtn:hover {{ background-color: {surface}; }}
.qs-card {{ background-color: {sunken}; border-radius: 26px; }}
.qs-card24 {{ background-color: {sunken}; border-radius: 24px; }}
.qs-hero {{ border-radius: 18px; }}
.qs-hero.qs-hover {{ background-color: {surface}; }}
.qs-circle {{ background-image: none; background-color: {hover}; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-circle.on {{ background-color: {active}; }}
.qs-ghost {{ background: transparent; border: none; box-shadow: none; padding: 0; }}
.qs-ghost:hover {{ background: transparent; }}
.qs-htitle {{ font-size: 14px; font-weight: 700; color: {text}; }}
.qs-hsub {{ font-size: 11px; color: {muted}; }}
.qs-ctitle {{ font-size: 13px; font-weight: 700; color: {text}; }}
.qs-csub {{ font-size: 11px; color: {muted}; }}
.qs-slabel {{ font-size: 13px; font-weight: 700; color: {text}; }}
.qs-svalue {{ font-size: 12px; font-weight: 700; color: {muted}; }}
.qs-tile {{ background-image: none; background-color: {sunken}; border: none; box-shadow: none; border-radius: 22px; padding: 0; }}
.qs-tile:hover {{ background-color: {surface}; }}
.qs-tile.on {{ background-color: {active}; }}
.qs-tile.on:hover {{ background-color: {active_hover}; }}
.qs-tile-label {{ font-size: 11px; font-weight: 500; color: {text}; }}
.qs-tile.on .qs-tile-label {{ color: {on_active}; }}
.qs-ptitle {{ font-size: 16px; font-weight: 600; color: {text}; }}
button.media-chip-btn {{ background-color: {sunken}; }}
button.media-chip-btn:hover {{ background-color: {surface}; }}
button.media-chip-btn:active {{ background-color: {surface}; }}
.qs-hint {{ font-size: 11px; color: {muted}; }}
.qs-notif {{ background-color: {sunken}; border-radius: 18px; border-top: 1px solid rgba(255,255,255,0.20); box-shadow: 0 1px 4px rgba(0,0,0,0.07), 0 4px 12px rgba(0,0,0,0.06), 0 10px 28px rgba(0,0,0,0.05); }}
.qs-banner {{ max-width: 368px; }}
.batt-window {{ background: transparent; }}
.batt-card {{ background-color: {surface}; border-radius: 28px; padding: 28px 28px 24px; }}
.batt-disc {{ background-color: {sunken}; border-radius: 999px; }}
.batt-title {{ font-size: 17px; font-weight: 700; color: {text}; }}
.batt-body {{ font-size: 13px; color: {muted}; }}
.batt-btn {{ background-image: none; background-color: {active}; color: {on_active}; border: none; box-shadow: none; border-radius: 999px; padding: 10px 26px; font-size: 13px; font-weight: 600; }}
.batt-btn:hover {{ background-color: {active_hover}; }}
.qs-notif .qs-hsub, .qs-notif .qs-csub {{ min-height: 17px; }}
.qs-x {{ font-size: 15px; color: {muted}; }}
.qs-dot {{ background-image: none; background-color: {muted}; opacity: 0.45; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-dot.on {{ background-color: {active}; opacity: 1; }}
.cc-nav {{ background: transparent; background-image: none; border: none; box-shadow: none; border-radius: 14px; padding: 0; min-width: 44px; min-height: 44px; }}
.cc-nav.on {{ background-color: {active}; }}
.cc-badge {{ background-color: #ff453a; border-radius: 999px; }}
.qs-row {{ background-color: {sunken}; border-radius: 14px; padding: 0 12px; }}
.qs-row.qs-hover {{ background-color: {surface}; }}
.qs-row-name {{ font-size: 13px; color: {text}; }}
.qs-row-sub {{ font-size: 11px; color: {muted}; }}
.qs-back {{ background-image: none; background-color: {sunken}; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-back:hover {{ background-color: {surface}; }}
.qs-menubtn {{ background: transparent; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-menubtn:hover {{ background-color: {hover}; }}
.qs-pop {{ background: transparent; box-shadow: none; }}
.qs-pop > contents {{ background-color: {raised}; color: {text}; border-radius: 12px; border: 1px solid {sep}; padding: 6px; box-shadow: 0 1px 4px rgba(0,0,0,0.07), 0 4px 12px rgba(0,0,0,0.06), 0 10px 28px rgba(0,0,0,0.05); }}
.qs-pop > arrow {{ background-color: {raised}; border: 1px solid {sep}; }}
.qs-popbtn {{ background: transparent; border: none; box-shadow: none; border-radius: 6px; padding: 7px 12px; font-size: 12px; color: {text}; }}
.qs-popbtn:hover {{ background-color: {hover}; }}
.qs-entry {{ background-color: {surface}; color: {text}; border: none; box-shadow: none; border-radius: 8px; min-height: 34px; padding: 0 10px; font-size: 12px; }}
.qs-smallbtn {{ background-image: none; background-color: {surface}; color: {text}; border: none; box-shadow: none; border-radius: 8px; padding: 7px 14px; font-size: 12px; min-height: 0; }}
.qs-smallbtn:hover {{ background-color: {raised}; }}
.qs-reply-entry {{ background-image: none; background-color: {surface}; color: {text}; border: none; box-shadow: none; border-radius: 8px; padding: 6px 10px; font-size: 12px; min-height: 0; }}
.qs-reply-entry:focus {{ background-color: {raised}; }}
.qs-smallbtn.accent {{ background-color: {active}; color: {on_active}; }}
.media-app {{ font-size: 10.5px; font-weight: 700; letter-spacing: 1px; opacity: 0.55; }}
.media-title {{ font-size: 14px; font-weight: 600; }}
.media-dim {{ font-size: 12px; opacity: 0.65; }}
.media-time {{ font-size: 10.5px; opacity: 0.65; }}
.media-chip-title {{ color: #FFFFFF; }}
.qs-powerbtn {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 14px; padding: 0 14px; font-size: 13px; }}
.qs-powerbtn.holding {{ background-color: #b3392e; color: #ffffff; transition: background-color 1s linear; }}
.qs-powerkey {{ font-size: 12px; font-weight: 600; color: {muted}; }}
.qs-ic {{ color: {icon}; }}
.qs-ic-on {{ color: {on_active}; }}
.qs-ic-muted {{ color: {muted}; }}
.qs-ic-text {{ color: {text}; }}

.qs-scroll scrollbar.vertical {{ background: transparent; border: none; }}
.qs-scroll scrollbar.vertical slider {{ min-width: 6px; border-radius: 3px; background-color: {hover}; border: none; }}
.sm-panel {{ background-color: transparent; border-radius: 24px; color: {text}; font-family: '{font}'; }}
.sm-body {{ background-color: transparent; }}
.sm-rail {{ background-color: transparent; }}
.sm-nav {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 12px; padding: 0; }}
.sm-nav:hover {{ background-color: {hover}; }}
.sm-nav-active, .sm-nav-active:hover {{ background-color: {raised}; }}
.sm-nav-label {{ font-size: 13.5px; font-weight: 600; color: {text}; }}
.sm-row {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 10px; padding: 0; }}
.sm-row:hover {{ background-color: {surface}; }}
.sm-row-label {{ font-size: 13px; color: {text}; }}
.sm-recent-name {{ font-size: 13.5px; font-weight: 600; color: {text}; }}
.sm-recent-sub {{ font-size: 11.5px; color: {muted}; }}
.sm-h {{ font-size: 13px; font-weight: 700; color: {text}; }}
.sm-clear {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 8px; padding: 2px 4px; }}
.sm-clear:hover {{ background-color: {hover}; }}
.sm-clear-label {{ font-size: 12px; color: {muted}; }}
.sm-searchpill {{ background-color: {surface}; border-radius: 999px; }}
.sm-search {{ background-image: none; background-color: transparent; color: {text}; border: none; box-shadow: none; min-height: 46px; padding: 0 16px 0 0; font-size: 14px; }}
.sm-search:focus, .sm-search:focus-within {{ outline: none; box-shadow: none; }}
.sm-qarow {{ background-image: none; background-color: {surface}; border: none; box-shadow: none; border-radius: 14px; padding: 0; }}
.sm-qarow:hover {{ background-color: {raised}; }}
.sm-fileplace {{ background-image: none; background-color: {surface}; border: none; box-shadow: none; border-radius: 10px; padding: 6px 10px; color: {text}; font-size: 12.5px; }}
.sm-fileplace:hover {{ background-color: {raised}; }}
.sm-fileplace-active, .sm-fileplace-active:hover {{ background-color: {active}; color: {on_active}; }}
.sm-filepath {{ font-size: 12.5px; color: {muted}; }}
.sm-filecount {{ font-size: 12px; color: {muted}; }}
.sm-fileview {{ background-color: transparent; }}
.sm-filerow {{ border-radius: 8px; padding: 2px 6px; }}
.sm-cliprow {{ border-radius: 10px; padding: 4px 8px; }}
.sm-cliprow.hovered {{ background-color: {hover}; }}
.sm-clipmore {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 8px; padding: 0; min-width: 28px; min-height: 28px; }}
.sm-clipmore:hover {{ background-color: {hover}; }}
.sm-filesep {{ min-height: 1px; background-color: {sep}; margin-left: 46px; margin-right: 10px; }}
.sm-filerow:hover {{ background-color: {hover}; }}
.sm-filename {{ font-size: 13px; color: {text}; }}
.sm-fileempty {{ font-size: 13px; color: {muted}; }}
.sm-crumb {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 7px; padding: 3px 7px; font-size: 12.5px; color: {muted}; }}
.sm-crumb:hover {{ background-color: {hover}; color: {text}; }}
.sm-crumb-current {{ color: {text}; font-weight: 600; }}
.sm-crumbsep {{ color: {muted}; font-size: 12px; }}
.sm-viewtoggle {{ background-color: {surface}; border-radius: 9px; padding: 2px; }}
.sm-viewbtn {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 7px; padding: 4px 9px; color: {muted}; }}
.sm-viewbtn:hover {{ color: {text}; }}
.sm-viewbtn-active, .sm-viewbtn-active:hover {{ background-color: {raised}; color: {text}; }}
.sm-placecard {{ background-image: none; background-color: {surface}; border: 1px solid transparent; box-shadow: none; border-radius: 14px; padding: 12px 2px 10px; }}
.sm-placecard:hover {{ background-color: {raised}; }}
.sm-placecard-active, .sm-placecard-active:hover {{ background-color: {surface}; border-color: {active}; }}
.sm-placecard-label {{ font-size: 11.5px; color: {text}; }}
.sm-colhead {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 6px; padding: 3px 0; }}
.sm-colhead:hover {{ color: {text}; }}
.sm-colhead label {{ font-size: 12px; color: {muted}; }}
.sm-colhead-active label {{ color: {text}; }}
.sm-colhead .sm-colarrow {{ font-size: 11px; color: {active}; }}
.sm-filetype {{ font-size: 12px; color: {muted}; }}
.sm-filemod {{ font-size: 12px; color: {muted}; }}
.sm-fileview row {{ background-color: transparent; padding: 0; }}
.sm-fileview row:selected .sm-filerow {{ background-color: {selbg}; }}
.sm-rowmenu {{ opacity: 0; border-radius: 6px; color: {text}; }}
.sm-rowmenu > button {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 6px; padding: 1px 4px; min-height: 0; min-width: 0; }}
.sm-rowmenu:hover {{ opacity: 1; }}
.sm-rowmenu:hover > button {{ background-color: {hover}; }}
.sm-rowmenu:active, .sm-rowmenu:checked {{ opacity: 1; }}
.sm-rowmenu > button:active, .sm-rowmenu > button:checked {{ background-color: {hover}; }}
.sm-fileview row:selected .sm-rowmenu, .sm-fileview row:hover .sm-rowmenu {{ opacity: 1; }}
.sm-gridview {{ background-color: transparent; }}
.sm-gridview row {{ background-color: transparent; }}
.sm-gridcell {{ border-radius: 10px; padding: 8px 2px; }}
.sm-gridview row:selected .sm-gridcell {{ background-color: {selbg}; }}
.sm-gridname {{ font-size: 11.5px; color: {text}; }}
.sm-apptile {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 12px; padding: 10px 4px 8px; }}
.sm-apptile:hover {{ background-color: {hover}; }}
.sm-apptile-label {{ font-size: 11.5px; color: {text}; }}
.sm-appcount {{ font-size: 12px; color: {muted}; }}
.cap-card {{ background-color: {panel_bg}; border-radius: 16px; padding: 9px; }}
.cap-btn {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 12px; padding: 8px 0; min-width: 100px; color: {text}; }}
.cap-btn:hover {{ background-color: {hover}; color: {active}; }}
.cap-btn-label {{ font-size: 11px; font-weight: 600; }}
.cap-badge {{ background-color: {panel_bg}; color: {text}; border: 1px solid {active}; border-radius: 8px; padding: 4px 8px; font-size: 12px; font-weight: 600; }}
popover.menu {{ background-color: transparent; }}
popover.menu > contents {{ background-color: {raised}; color: {text}; border-radius: 12px; border: 1px solid {sep}; padding: 6px; box-shadow: 0 1px 4px rgba(0,0,0,0.07), 0 4px 12px rgba(0,0,0,0.06), 0 10px 28px rgba(0,0,0,0.05); }}
popover.menu > arrow {{ background-color: {raised}; border: 1px solid {sep}; }}
popover.menu modelbutton {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 8px; padding: 7px 12px; color: {text}; font-size: 13px; }}
popover.menu modelbutton:hover {{ background-color: {hover}; }}
popover.menu modelbutton label {{ color: {text}; }}
.sm-filetable {{ background-color: {surface}; border-radius: 14px; padding: 10px 12px 12px; }}
.sm-filetable-inner {{ background-color: {panel_bg}; border-radius: 10px; padding: 6px; }}
.sm-avatar {{ background-color: {active}; border-radius: 999px; }}
.sm-avatar-label {{ font-size: 13px; font-weight: 700; color: {on_active}; }}
.sm-username {{ font-size: 13.5px; font-weight: 700; color: {text}; }}
.sm-shade {{ background-image: linear-gradient(to bottom, rgba(0,0,0,0) 45%, rgba(0,0,0,0.55)); }}
.set-window {{ background-color: transparent; color: {text}; font-family: '{font}'; }}
.set-rail {{ background-color: {surface_zone}; {rail_backdrop} }}
window.cc-window {{ {rail_backdrop} }}
window.sm-window {{ {rail_backdrop} }}
.set-body {{ background-color: {panel_bg}; }}
.set-title {{ font-size: 16px; font-weight: 700; color: {text}; }}
.set-closebtn {{ background-image: none; background-color: {sunken}; border: none; box-shadow: none; border-radius: 999px; padding: 0; color: {icon}; }}
.set-closebtn:hover {{ background-color: {surface}; }}
.set-search {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 10px; min-height: 38px; padding: 0 10px; font-size: 13px; }}
.set-search:focus, .set-search:focus-within {{ outline: none; box-shadow: none; }}
.set-nav {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 12px; padding: 0; }}
.set-nav:hover {{ background-color: {hover}; }}
.set-nav-active, .set-nav-active:hover {{ background-color: {raised}; }}
.set-pack-on, .set-pack-on:hover {{ background-color: transparent; box-shadow: inset 0 0 0 2px {active}; }}
.set-nav-label {{ font-size: 13.5px; font-weight: 600; color: {text}; }}
.set-nav-icon {{ color: {icon}; }}
.set-section {{ font-size: 13px; font-weight: 700; color: {text}; }}
.set-card {{ background-color: {raised}; border-radius: 16px; }}
.set-card-label {{ font-size: 11px; font-weight: 700; letter-spacing: 0.6px; color: {muted}; }}
.set-card-value {{ font-size: 15px; font-weight: 700; color: {text}; }}
.set-card-sub {{ font-size: 11.5px; color: {muted}; }}
.set-pct {{ font-size: 12px; font-weight: 600; color: {muted}; }}
levelbar.set-level trough {{ min-height: 5px; border-radius: 3px; background-color: {sunken}; border: none; }}
levelbar.set-level block.filled {{ background-color: {active}; border-radius: 3px; border: none; }}
levelbar.set-level block.empty {{ background-color: transparent; border: none; }}
.set-row-label {{ font-size: 13px; color: {muted}; }}
.set-row-value {{ font-size: 13px; font-weight: 600; color: {text}; }}
.set-hero-well {{ background-color: {sunken}; border-radius: 999px; }}
.set-hero-title {{ font-size: 17px; font-weight: 700; color: {text}; }}
.set-battery-badge {{ background-color: {sunken}; color: {muted}; border-radius: 999px; padding: 2px 9px; font-size: 11.5px; font-weight: 700; }}
.set-status-dot {{ background-color: {active}; border-radius: 999px; }}
.set-qr-frame {{ background-color: #ffffff; border-radius: 14px; }}
.set-primary {{ background-image: none; background-color: {active}; border: none; box-shadow: none; border-radius: 10px; padding: 8px 18px; color: #ffffff; font-size: 13px; font-weight: 700; }}
.set-primary:hover {{ background-color: {active}; opacity: 0.88; }}
.set-primary:disabled {{ opacity: 0.5; }}
.set-action {{ background-image: none; background-color: {raised}; border: none; box-shadow: none; border-radius: 10px; padding: 8px 16px; color: {text}; font-size: 13px; font-weight: 600; }}
.set-action:hover {{ background-color: {hover}; }}
progressbar trough {{ min-height: 6px; border-radius: 3px; background-color: {sunken}; border: none; }}
progressbar progress {{ min-height: 6px; border-radius: 3px; background-color: {active}; border: none; }}
.set-wp-card {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 10px; padding: 0; }}
.set-wp-name {{ font-size: 11px; color: {muted}; }}
.set-mode-emblem {{ background-color: {sunken}; border-radius: 999px; }}
.set-mode-card {{ background-image: none; background-color: {surface}; border: none; box-shadow: none; border-radius: 14px; padding: 14px 12px 12px; }}
.set-mode-card:hover {{ background-color: {surface}; box-shadow: inset 0 0 0 2px {hover}; }}
.set-mode-card-on, .set-mode-card-on:hover {{ background-color: {surface}; box-shadow: inset 0 0 0 2px {active}; }}
.set-mini-stage {{ background-color: {selbg}; border-radius: 10px; }}
.set-mini-realbar {{ background-color: {panel_bg}; border-top-left-radius: 0px; border-top-right-radius: 0px; border-bottom-left-radius: 10px; border-bottom-right-radius: 10px; }}
.set-mini-realbar.float {{ border-radius: 7px; }}
.set-mini-realbar.island {{ border-radius: 7px; }}
.set-mini-line {{ background-color: {text}; border-radius: 2px; }}
.set-mini-line.dim {{ background-color: {text_a55}; }}
.set-mini-app {{ background-color: {text_a55}; border-radius: 2px; }}
.set-mini-app.on {{ background-color: {text}; }}
.set-mini-chip {{ background-color: {text_a55}; border-radius: 999px; }}
.set-mode-name {{ font-size: 13px; font-weight: 600; color: {text}; }}
.set-seg {{ background-color: {sunken}; border-radius: 999px; padding: 4px; }}
.set-seg-btn {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 999px; padding: 6px 16px; color: {text}; font-size: 13px; font-weight: 600; }}
.set-seg-btn:hover {{ background-color: {hover}; }}
.set-seg-active, .set-seg-active:hover {{ background-color: {active}; color: {on_active}; }}
.set-chip {{ background-color: {sunken}; border-radius: 10px; }}
switch.set-chip-switch {{ min-width: 40px; min-height: 22px; }}
switch.set-chip-switch slider {{ min-width: 16px; min-height: 16px; margin: 1px; }}
switch {{ background-color: {sunken}; border: 1px solid {hover}; box-shadow: inset 0 1px 3px rgba(0,0,0,0.35); min-width: 46px; min-height: 24px; border-radius: 999px; padding: 2px; }}
switch slider {{ min-width: 18px; min-height: 18px; border-radius: 999px; margin: 1px; box-shadow: 0 2px 6px rgba(0,0,0,0.45), inset 0 1px 0 rgba(255,255,255,0.35); }}
switch:checked {{ background-color: {active}; }}
switch slider {{ background-color: {muted}; border: none; box-shadow: none; }}
switch:checked slider {{ background-color: {on_active}; }}
.set-swatch {{ border-radius: 8px; }}
.set-pal-circle {{ background-image: none; border: none; box-shadow: none; border-radius: 999px; padding: 0; min-width: 30px; min-height: 30px; }}
.set-pal-circle:hover {{ box-shadow: 0 0 0 2px {hover}; }}
.set-pal-active, .set-pal-active:hover {{ box-shadow: 0 0 0 2px {panel_bg}, 0 0 0 5px {active}; }}
.set-browse {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 10px; padding: 6px 14px; font-size: 12.5px; font-weight: 600; }}
.set-browse:hover {{ background-color: {surface}; }}
.set-pill {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 9px; padding: 6px 13px; font-size: 12.5px; }}
.set-pill:hover {{ background-color: {hover}; }}
.set-pill-active, .set-pill-active:hover {{ background-color: {active}; color: {on_active}; font-weight: 600; }}
.set-dropdown > button {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 10px; padding: 7px 10px; font-size: 13px; }}
.set-dropdown popover {{ background-color: transparent; }}
.set-dropdown popover > contents {{ background-color: {raised}; color: {text}; border: none; border-radius: 12px; box-shadow: 0 1px 4px rgba(0,0,0,0.07), 0 4px 12px rgba(0,0,0,0.06), 0 10px 28px rgba(0,0,0,0.05); }}
.set-dropdown popover > arrow {{ background-color: {raised}; border: none; }}
.set-dropdown popover scrolledwindow {{ background-color: transparent; }}
.set-dropdown popover listview {{ background-color: transparent; color: {text}; }}
.set-dropdown popover listview > row {{ border-radius: 8px; padding: 6px 8px; color: {text}; }}
.set-dropdown popover listview > row:hover {{ background-color: {hover}; }}
.set-dropdown popover listview > row:selected {{ background-color: {active}; color: {on_active}; }}
.set-preview-title {{ font-size: 13px; font-weight: 600; color: {text}; }}
.set-pick-panel {{ background-color: {panel_bg}; }}
.set-pick-swatch {{ border-radius: 6px; background-color: {sunken}; }}
.set-hex {{ font-family: monospace; font-size: 13px; font-weight: 600; color: {text}; }}
.set-empty-icon {{ color: {muted}; }}
",
        panel_bg = t.panel_bg.css(),
        surface_zone = format!(
            "rgba({},{},{},{})",
            t.panel_surface.0,
            t.panel_surface.1,
            t.panel_surface.2,
            zone_alpha()
        ),
        rail_backdrop = if surface_mode().blur_variant().is_some() {
            "backdrop-filter: blur(12px);"
        } else {
            ""
        },
        surface = t.panel_surface.css(),
        raised = t.panel_raised.css(),
        sunken = t.sunken.css(),
        active = t.active.css(),
        active_hover = t.active_hover.css(),
        on_active = t.on_active.css(),
        text = t.text.css(),
        muted = t.text_muted.css(),
        icon = t.icon.css(),
        hover = t.hover_rgba,
        selbg = format!(
            "rgba({},{},{},0.30)",
            t.active.0, t.active.1, t.active.2
        ),
        text_a55 = format!(
            "rgba({},{},{},0.55)",
            t.text.0, t.text.1, t.text.2
        ),
        sep = format!(
            "rgba({},{},{},0.08)",
            t.text.0, t.text.1, t.text.2
        ),
        font = t.font,
    )
}