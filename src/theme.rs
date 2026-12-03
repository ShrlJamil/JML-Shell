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

pub(crate) fn theme_css(t: &Theme) -> String {
    format!(
        "
.qs-panel {{ background-color: {panel_bg}; border-radius: 24px; color: {text}; font-family: '{font}'; }}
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
.sm-panel {{ background-color: transparent; border-radius: 24px; color: {text}; font-family: '{font}'; }}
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
.set-wp-card {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 10px; padding: 0; }}
.set-wp-card:hover {{ background-color: transparent; box-shadow: inset 0 0 0 2px {hover}; }}
.set-wp-active, .set-wp-active:hover {{ background-color: transparent; box-shadow: inset 0 0 0 2px {active}; }}
.set-wp-name {{ font-size: 11px; color: {muted}; }}
.set-mode-emblem {{ background-color: {sunken}; border-radius: 999px; }}
.set-seg {{ background-color: {sunken}; border-radius: 999px; padding: 4px; }}
.set-seg-btn {{ background-image: none; background-color: transparent; border: none; box-shadow: none; border-radius: 999px; padding: 6px 16px; color: {text}; font-size: 13px; font-weight: 600; }}
.set-seg-btn:hover {{ background-color: {hover}; }}
.set-seg-active, .set-seg-active:hover {{ background-color: {active}; color: {on_active}; }}
switch {{ background-color: {sunken}; border: none; box-shadow: none; }}
switch:checked {{ background-color: {active}; }}
switch slider {{ background-color: {muted}; border: none; box-shadow: none; }}
switch:checked slider {{ background-color: {on_active}; }}
.set-swatch {{ border-radius: 8px; }}
.set-pal-circle {{ background-image: none; border: none; box-shadow: none; border-radius: 999px; padding: 0; min-width: 30px; min-height: 30px; }}
.set-pal-circle:hover {{ box-shadow: 0 0 0 2px {hover}; }}
.set-pal-active, .set-pal-active:hover {{ box-shadow: 0 0 0 2px {panel_bg}, 0 0 0 5px {active}; }}
.set-browse {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 10px; padding: 6px 14px; font-size: 12.5px; font-weight: 600; }}
.set-browse:hover {{ background-color: {surface}; }}
.set-dropdown > button {{ background-image: none; background-color: {sunken}; color: {text}; border: none; box-shadow: none; border-radius: 10px; padding: 7px 10px; font-size: 13px; }}
.set-dropdown popover {{ background-color: transparent; }}
.set-dropdown popover > contents {{ background-color: {raised}; color: {text}; border: none; border-radius: 12px; box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35); }}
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
