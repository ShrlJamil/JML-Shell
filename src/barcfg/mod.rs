//! Bar configuration: the Settings Bar page's state,
//! persisted in state.json under the "bar" key and
//! applied live to the bar by crate::bar::apply_bar_settings.
//! Draft scope (Sahrul approved the full list on
//! 2026-12-05 and asked for a working draft first):
//! bar mode (attached / float / island), background
//! transparency with an opacity slider, bar height,
//! task icon size, per-widget visibility, and
//! auto-hide while a window is fullscreen.

use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BarMode {
    Attached,
    Float,
    Island,
}

impl BarMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            BarMode::Attached => "attached",
            BarMode::Float => "float",
            BarMode::Island => "island",
        }
    }

    fn from_str(s: &str) -> BarMode {
        match s {
            "float" => BarMode::Float,
            "island" => BarMode::Island,
            _ => BarMode::Attached,
        }
    }
}

/// Which screen edge the bar sits on. Left and
/// Right make the bar vertical: its zones stack and
/// its text items take their stacked forms.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BarPos {
    Bottom,
    Top,
    Left,
    Right,
}

impl BarPos {
    pub fn as_str(&self) -> &'static str {
        match self {
            BarPos::Bottom => "bottom",
            BarPos::Top => "top",
            BarPos::Left => "left",
            BarPos::Right => "right",
        }
    }

    fn from_str(s: &str) -> BarPos {
        match s {
            "top" => BarPos::Top,
            "left" => BarPos::Left,
            "right" => BarPos::Right,
            _ => BarPos::Bottom,
        }
    }

    /// True for the side edges, where the bar runs
    /// vertically.
    pub fn vertical(&self) -> bool {
        matches!(self, BarPos::Left | BarPos::Right)
    }
}

#[derive(Clone)]
pub struct BarCfg {
    pub mode: BarMode,
    pub position: BarPos,
    pub transparency: bool,
    /// Bar background opacity, percent (only used
    /// while transparency is on).
    pub opacity: u8,
    /// Bar height in px, 40..=56.
    pub height: i32,
    /// Task button icon size in px, 20..=36.
    pub icon_size: i32,
    pub show_workspace: bool,
    pub show_media: bool,
    pub show_tray: bool,
    pub show_mic: bool,
    pub show_battery: bool,
    pub show_clock: bool,
    pub autohide_fullscreen: bool,
}

impl Default for BarCfg {
    fn default() -> Self {
        BarCfg {
            mode: BarMode::Attached,
            position: BarPos::Bottom,
            transparency: false,
            opacity: 55,
            height: 48,
            icon_size: 30,
            show_workspace: true,
            show_media: true,
            show_tray: true,
            show_mic: true,
            show_battery: true,
            show_clock: true,
            autohide_fullscreen: false,
        }
    }
}

thread_local! {
    static CACHE: RefCell<Option<BarCfg>> = const { RefCell::new(None) };
}

fn load() -> BarCfg {
    let mut cfg = BarCfg::default();
    let Ok(text) = std::fs::read_to_string(crate::state_json_path()) else {
        return cfg;
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(&text) else {
        return cfg;
    };
    let bar = &root["bar"];
    if bar.is_null() {
        return cfg;
    }
    if let Some(s) = bar["mode"].as_str() {
        cfg.mode = BarMode::from_str(s);
    }
    if let Some(s) = bar["position"].as_str() {
        cfg.position = BarPos::from_str(s);
    }
    let bool_of = |key: &str, slot: &mut bool| {
        if let Some(v) = bar[key].as_bool() {
            *slot = v;
        }
    };
    bool_of("transparency", &mut cfg.transparency);
    bool_of("show_workspace", &mut cfg.show_workspace);
    bool_of("show_media", &mut cfg.show_media);
    bool_of("show_tray", &mut cfg.show_tray);
    bool_of("show_mic", &mut cfg.show_mic);
    bool_of("show_battery", &mut cfg.show_battery);
    bool_of("show_clock", &mut cfg.show_clock);
    bool_of("autohide_fullscreen", &mut cfg.autohide_fullscreen);
    if let Some(v) = bar["opacity"].as_u64() {
        cfg.opacity = (v as u8).clamp(15, 100);
    }
    if let Some(v) = bar["height"].as_i64() {
        cfg.height = (v as i32).clamp(40, 56);
    }
    if let Some(v) = bar["icon_size"].as_i64() {
        cfg.icon_size = (v as i32).clamp(20, 36);
    }
    cfg
}

fn save(cfg: &BarCfg) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the shell's
    // other keys (wallpaper, DND, launch counts...).
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    root["bar"] = serde_json::json!({
        "mode": cfg.mode.as_str(),
        "position": cfg.position.as_str(),
        "transparency": cfg.transparency,
        "opacity": cfg.opacity,
        "height": cfg.height,
        "icon_size": cfg.icon_size,
        "show_workspace": cfg.show_workspace,
        "show_media": cfg.show_media,
        "show_tray": cfg.show_tray,
        "show_mic": cfg.show_mic,
        "show_battery": cfg.show_battery,
        "show_clock": cfg.show_clock,
        "autohide_fullscreen": cfg.autohide_fullscreen,
    });
    let _ = std::fs::write(path, root.to_string());
}

/// The current bar configuration (loaded once, then
/// served from the cache).
pub fn get() -> BarCfg {
    CACHE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(load());
        }
        slot.as_ref().unwrap().clone()
    })
}

impl BarCfg {
    /// True while the bar stands on a side edge and
    /// its layout runs vertically.
    pub fn vertical(&self) -> bool {
        self.position.vertical()
    }
}

/// Mutate the cached configuration WITHOUT touching
/// the disk. Slider drags preview through this: a drag
/// emits dozens of changes a second, and persisting
/// each one (a full read-merge-write of state.json)
/// plus a full bar apply per change is what made the
/// Bar page's sliders stutter.
pub fn preview(f: impl FnOnce(&mut BarCfg)) {
    let mut cfg = get();
    f(&mut cfg);
    cfg.opacity = cfg.opacity.clamp(15, 100);
    cfg.height = cfg.height.clamp(40, 56);
    cfg.icon_size = cfg.icon_size.clamp(20, 36);
    CACHE.with(|slot| *slot.borrow_mut() = Some(cfg));
}

/// Persist the cached configuration (the commit half
/// of a preview sequence).
pub fn commit() {
    save(&get());
}

/// Mutate the configuration, persist it, and keep the
/// cache in step. Callers follow with
/// crate::bar::apply_bar_settings() to make it live.
pub fn update(f: impl FnOnce(&mut BarCfg)) {
    preview(f);
    commit();
}
