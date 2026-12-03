//! The shell's theme: the palette read from the wallust-generated palette.json, the colour math that
//! derives the full set from it (the old Quickshell Theme.qml formulas), and the stylesheet every
//! themed surface shares. Kept apart from any one feature so the bar, the Control Center and the
//! start menu all drink from the same well.

#[derive(Clone, Copy, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn css(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
    pub fn from_unit(r: f32, g: f32, b: f32) -> Rgb {
        Rgb(
            (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (b.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

fn parse_hex(s: &str) -> Option<(f32, f32, f32)> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&s[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&s[4..6], 16).ok()? as f32 / 255.0;
    Some((r, g, b))
}

/// RGB -> HSL with hue in 0..1, or -1 for achromatic colours
/// (matching Qt's hslHue convention Theme.qml relies on).
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (-1.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgb {
    let h = h.rem_euclid(1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h * 6.0) as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgb::from_unit(r + m, g + m, b + m)
}

#[derive(Clone)]
pub(crate) struct Theme {
    pub(crate) dark: bool,
    pub(crate) font: String,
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

/// The palette accent as a hex string, for the one place that
/// needs a literal colour instead of a CSS variable: the Pango
/// markup highlighting matched characters in the start menu's
/// search results. Same source and fallback as load_theme.
pub(crate) fn accent_hex() -> String {
    let palette = read_json(&std::path::PathBuf::from(format!(
        "{}/.config/quickshell/palette.json",
        home()
    )))
    .unwrap_or(serde_json::Value::Null);
    palette["accent"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "#618cf2".to_string())
}

pub(crate) fn load_theme() -> Theme {
    let palette = read_json(&std::path::PathBuf::from(format!(
        "{}/.config/quickshell/palette.json",
        home()
    )))
    .unwrap_or(serde_json::Value::Null);
    let prefs = prefs_path()
        .and_then(|p| read_json(&p))
        .unwrap_or(serde_json::Value::Null);

    let dark = prefs["appearance"]["darkMode"].as_bool().unwrap_or(true);
    let font = prefs["typography"]["fontFamily"]
        .as_str()
        .unwrap_or("Inter")
        .to_string();

    let bg = palette["background"]
        .as_str()
        .and_then(parse_hex)
        .unwrap_or((0.09, 0.09, 0.10));
    let accent = palette["accent"]
        .as_str()
        .and_then(parse_hex)
        .unwrap_or((0.38, 0.55, 0.95));

    let (bg_h, _bg_s, bg_l) = rgb_to_hsl(bg.0, bg.1, bg.2);
    let (ac_h, ac_s, _ac_l) = rgb_to_hsl(accent.0, accent.1, accent.2);
    let seed_hue = if ac_h >= 0.0 {
        ac_h
    } else if bg_h >= 0.0 {
        bg_h
    } else {
        0.62
    };
    let seed_sat = ac_s;
    let neutral_sat = (seed_sat * 0.55).clamp(0.22, 0.42);
    let base_l = if dark {
        bg_l.clamp(0.09, 0.15)
    } else {
        (1.0 - bg_l).clamp(0.86, 0.90)
    };
    let text_sat = neutral_sat.min(0.25);
    let active_sat = if seed_sat < 0.05 {
        0.05
    } else {
        (seed_sat * 0.9).clamp(0.40, 0.85)
    };
    let panel_sat = if seed_sat < 0.05 {
        neutral_sat
    } else {
        (seed_sat * 0.7).clamp(0.24, 0.50)
    };
    let panel_hue = if seed_sat < 0.05 {
        seed_hue
    } else {
        let deg = seed_hue * 360.0;
        if deg < 175.0 || deg > 215.0 {
            seed_hue
        } else {
            (deg + (210.0 - deg).clamp(0.0, 9.0)) / 360.0
        }
    };
    let panel_tone = |l: f32| -> Rgb {
        let l = if dark {
            l
        } else {
            base_l + (l - base_l) * 0.55
        };
        hsl_to_rgb(panel_hue, panel_sat, l)
    };

    let icon = if dark {
        // Theme.tint(accent, 0.65): mix toward white.
        Rgb::from_unit(
            accent.0 + (1.0 - accent.0) * 0.65,
            accent.1 + (1.0 - accent.1) * 0.65,
            accent.2 + (1.0 - accent.2) * 0.65,
        )
    } else {
        hsl_to_rgb(seed_hue, active_sat.min(0.6), 0.30)
    };

    Theme {
        dark,
        font,
        panel_bg: panel_tone(base_l + 0.130),
        panel_surface: panel_tone(base_l + 0.175),
        panel_raised: panel_tone(base_l + 0.215),
        sunken: hsl_to_rgb(
            panel_hue,
            panel_sat * 0.85,
            base_l + if dark { 0.095 } else { 0.037 },
        ),
        active: hsl_to_rgb(seed_hue, active_sat, 0.80),
        active_hover: hsl_to_rgb(seed_hue, active_sat, 0.76),
        on_active: hsl_to_rgb(seed_hue, active_sat.min(0.55), 0.12),
        text: hsl_to_rgb(seed_hue, text_sat, if dark { 0.92 } else { 0.13 }),
        text_muted: hsl_to_rgb(seed_hue, text_sat, if dark { 0.66 } else { 0.42 }),
        icon,
        hover_rgba: if dark {
            "rgba(255,255,255,0.05)".to_string()
        } else {
            "rgba(0,0,0,0.05)".to_string()
        },
    }
}

pub(crate) fn theme_css(t: &Theme) -> String {
    format!(
        "
.qs-panel {{ background-color: {panel_bg}; border-radius: 36px; color: {text}; font-family: '{font}'; }}
.qs-uptime {{ font-size: 13px; font-weight: 500; color: {muted}; }}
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
.qs-hint {{ font-size: 11px; color: {muted}; }}
.qs-notif {{ background-color: {sunken}; border-radius: 18px; }}
.qs-notif .qs-hsub, .qs-notif .qs-csub {{ min-height: 17px; }}
.qs-x {{ font-size: 15px; color: {muted}; }}
.qs-dot {{ background-image: none; background-color: {muted}; opacity: 0.45; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-dot.on {{ background-color: {active}; opacity: 1; }}
.qs-row {{ background-color: {sunken}; border-radius: 14px; padding: 0 12px; }}
.qs-row.qs-hover {{ background-color: {surface}; }}
.qs-row-name {{ font-size: 13px; color: {text}; }}
.qs-row-sub {{ font-size: 11px; color: {muted}; }}
.qs-back {{ background-image: none; background-color: {sunken}; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-back:hover {{ background-color: {surface}; }}
.qs-menubtn {{ background: transparent; border: none; box-shadow: none; border-radius: 999px; padding: 0; }}
.qs-menubtn:hover {{ background-color: {hover}; }}
.qs-pop {{ background-color: {raised}; border-radius: 10px; padding: 6px; }}
.qs-popbtn {{ background: transparent; border: none; box-shadow: none; border-radius: 6px; padding: 7px 12px; font-size: 12px; color: {text}; }}
.qs-popbtn:hover {{ background-color: {hover}; }}
.qs-entry {{ background-color: {surface}; color: {text}; border: none; box-shadow: none; border-radius: 8px; min-height: 34px; padding: 0 10px; font-size: 12px; }}
.qs-smallbtn {{ background-image: none; background-color: {surface}; color: {text}; border: none; box-shadow: none; border-radius: 8px; padding: 7px 14px; font-size: 12px; }}
.qs-smallbtn:hover {{ background-color: {raised}; }}
.qs-smallbtn.accent {{ background-color: {active}; color: {on_active}; }}
.qs-powerbtn {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 14px; padding: 0 14px; font-size: 13px; }}
.qs-powerbtn.holding {{ background-color: #b3392e; color: #ffffff; transition: background-color 1s linear; }}
.qs-ic {{ color: {icon}; }}
.qs-ic-on {{ color: {on_active}; }}
.qs-ic-muted {{ color: {muted}; }}
.qs-ic-text {{ color: {text}; }}

.qs-scroll scrollbar.vertical {{ background: transparent; border: none; }}
.qs-scroll scrollbar.vertical slider {{ min-width: 6px; border-radius: 3px; background-color: {hover}; border: none; }}
.sm-panel {{ background-color: transparent; border-radius: 32px; color: {text}; font-family: '{font}'; }}
.sm-body {{ background-color: {panel_bg}; }}
.sm-rail {{ background-color: {surface_a90}; }}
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
.sm-avatar {{ background-color: {active}; border-radius: 999px; }}
.sm-avatar-label {{ font-size: 13px; font-weight: 700; color: {on_active}; }}
.sm-username {{ font-size: 13.5px; font-weight: 700; color: {text}; }}
.sm-greet {{ font-size: 17px; font-weight: 700; color: #ffffff; text-shadow: 0 1px 8px rgba(0,0,0,0.45); }}
.sm-greetdate {{ font-size: 12.5px; color: rgba(255,255,255,0.88); text-shadow: 0 1px 6px rgba(0,0,0,0.45); }}
.sm-greetclock {{ font-size: 42px; font-weight: 700; color: #ffffff; text-shadow: 0 1px 10px rgba(0,0,0,0.45); }}
.sm-shade {{ background-image: linear-gradient(to bottom, rgba(0,0,0,0) 45%, rgba(0,0,0,0.55)); }}
.set-window {{ background-color: {panel_bg}; color: {text}; font-family: '{font}'; }}
.set-rail {{ background-color: {surface_a90}; }}
.set-body {{ background-color: {panel_bg}; }}
.set-title {{ font-size: 16px; font-weight: 700; color: {text}; }}
.set-closebtn {{ background-image: none; background-color: {sunken}; border: none; box-shadow: none; border-radius: 999px; padding: 0; color: {icon}; }}
.set-closebtn:hover {{ background-color: {surface}; }}
.set-search {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 10px; min-height: 38px; padding: 0 10px; font-size: 13px; }}
.set-search:focus, .set-search:focus-within {{ outline: none; box-shadow: none; }}
.set-nav {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 12px; padding: 0; }}
.set-nav:hover {{ background-color: {hover}; }}
.set-nav-active, .set-nav-active:hover {{ background-color: {raised}; }}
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
.set-wp-card {{ background-image: none; background-color: {surface}; border: none; box-shadow: none; border-radius: 14px; padding: 8px; }}
.set-wp-card:hover {{ background-color: {raised}; }}
.set-wp-active, .set-wp-active:hover {{ background-color: {surface}; box-shadow: inset 0 0 0 2px {active}; }}
.set-wp-name {{ font-size: 11px; color: {muted}; }}
.set-mode-card {{ background-image: none; background-color: {surface}; border: none; box-shadow: none; border-radius: 14px; padding: 0; }}
.set-mode-card:hover {{ background-color: {raised}; }}
.set-mode-active, .set-mode-active:hover {{ background-color: {active}; }}
.set-mode-label {{ font-size: 13px; font-weight: 600; color: {text}; }}
.set-mode-active .set-mode-label {{ color: {on_active}; }}
.set-mode-icon {{ color: {icon}; }}
.set-mode-active .set-mode-icon {{ color: {on_active}; }}
.set-swatch {{ border-radius: 8px; }}
.set-empty-icon {{ color: {muted}; }}
",
        panel_bg = t.panel_bg.css(),
        surface_a90 = format!(
            "rgba({},{},{},0.90)",
            t.panel_surface.0, t.panel_surface.1, t.panel_surface.2
        ),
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
        font = t.font,
    )
}
