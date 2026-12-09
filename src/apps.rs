//! The application database and the shell's
//! per-app bookkeeping: the installed desktop
//! entries indexed by id and window class, the
//! pins, and the launch frecency (counts plus the
//! query-bucketed search history) that feed the
//! the bar, the start menu and the search ranking.
//! Persisted merged into the shared state.json.

use gtk4::gdk;
use gtk4::glib;
use gtk4::gio;
use gtk4::prelude::*;
use crate::hypr::Client;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub(crate) fn load_launch_counts() -> HashMap<String, u64> {
    let Ok(text) = std::fs::read_to_string(crate::state_json_path()) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return HashMap::new();
    };
    value["launch_counts"]
        .as_object()
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, n)| n.as_u64().map(|n| (k.clone(), n)))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn save_launch_counts(counts: &HashMap<String, u64>) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the Control Center's keys.
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::json!({}));
    value["launch_counts"] = serde_json::json!(counts);
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&path, text);
    }
}

/// Record one launch of an app through the shell (task button,
/// task menu, start menu) for the start menu's frequent list.
pub(crate) fn note_launch(state: &Rc<RefCell<State>>, id: &str) {
    let counts = {
        let mut st = state.borrow_mut();
        *st.launch_counts.entry(id.to_string()).or_insert(0) += 1;
        st.launch_counts.clone()
    };
    save_launch_counts(&counts);
}

/// One app's record in one history bucket: how much it was
/// launched (with decay applied at record time, capped like
/// AppProvider's recordLaunch) and when it last happened.
#[derive(Clone, Copy)]
pub(crate) struct LaunchRec {
    pub amount: f64,
    pub last: i64,
}

/// Query bucket -> desktop id -> record. The "*" bucket holds
/// launches made with an empty query; other buckets are keyed
/// by the normalised query the app was launched from. Mirrors
/// the Quickshell launcher's history shape.
pub(crate) type SearchHistory = HashMap<String, HashMap<String, LaunchRec>>;

pub(crate) fn load_search_history(counts: &HashMap<String, u64>) -> SearchHistory {
    let text = std::fs::read_to_string(crate::state_json_path()).unwrap_or_default();
    let value = serde_json::from_str::<serde_json::Value>(&text).unwrap_or(serde_json::json!({}));
    if let Some(buckets) = value["search_history"].as_object() {
        let mut history = SearchHistory::new();
        for (bucket, apps) in buckets {
            let mut map = HashMap::new();
            if let Some(apps) = apps.as_object() {
                for (id, rec) in apps {
                    if let (Some(amount), Some(last)) =
                        (rec["amount"].as_f64(), rec["last"].as_i64())
                    {
                        map.insert(id.clone(), LaunchRec { amount, last });
                    }
                }
            }
            history.insert(bucket.clone(), map);
        }
        return history;
    }
    // First run with the new engine: migrate the flat launch
    // counts into the global bucket, as AppProvider's history
    // migration does, so the frecency starts warm.
    let mut history = SearchHistory::new();
    if !counts.is_empty() {
        let now = crate::unix_now();
        history.insert(
            "*".to_string(),
            counts
                .iter()
                .map(|(id, n)| {
                    (
                        id.clone(),
                        LaunchRec {
                            amount: *n as f64,
                            last: now,
                        },
                    )
                })
                .collect(),
        );
    }
    history
}

pub(crate) fn save_search_history(history: &SearchHistory) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the Control Center's keys.
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::json!({}));
    let buckets: serde_json::Map<String, serde_json::Value> = history
        .iter()
        .map(|(bucket, apps)| {
            let apps: serde_json::Map<String, serde_json::Value> = apps
                .iter()
                .map(|(id, rec)| {
                    (
                        id.clone(),
                        serde_json::json!({ "amount": rec.amount, "last": rec.last }),
                    )
                })
                .collect();
            (bucket.clone(), serde_json::Value::Object(apps))
        })
        .collect();
    value["search_history"] = serde_json::Value::Object(buckets);
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&path, text);
    }
}

/// Record one launch through the start menu for the search
/// frecency: AppProvider's recordLaunch, with the query the app
/// was launched from as the bucket (empty query -> "*").
pub(crate) fn note_search_launch(state: &Rc<RefCell<State>>, id: &str, query: &str) {
    let now = crate::unix_now();
    let snapshot = {
        let mut st = state.borrow_mut();
        let q = query.trim().to_lowercase();
        let bucket_key = if q.is_empty() { "*".to_string() } else { q };
        let bucket = st.search_history.entry(bucket_key).or_default();
        match bucket.get_mut(id) {
            Some(rec) => {
                let days = ((now - rec.last).max(0) as f64) / 86_400.0;
                let decayed = rec.amount * 0.5f64.powf(days / crate::search::HALF_LIFE_DAYS);
                rec.amount = (decayed + 1.0).min(crate::search::CAP_AMOUNT);
                rec.last = now;
            }
            None => {
                bucket.insert(
                    id.to_string(),
                    LaunchRec {
                        amount: 1.0,
                        last: now,
                    },
                );
            }
        }
        st.search_history.clone()
    };
    save_search_history(&snapshot);
}

pub(crate) struct AppEntry {
    /// Desktop-file basename without ".desktop", lowercased.
    pub(crate) id: String,
    pub(crate) name: String,
    /// The desktop file's GenericName, Exec and Keywords, read
    /// by desktop_fields; the search engine scores against them.
    pub(crate) generic_name: String,
    pub(crate) exec_string: String,
    pub(crate) keywords: Vec<String>,
    /// The desktop file's Categories, for the start menu's
    /// Apps page grouping.
    pub(crate) categories: Vec<String>,
    pub(crate) icon: gio::Icon,
    pub(crate) info: gio::AppInfo,
}

#[derive(Default)]
pub(crate) struct AppDb {
    /// Desktop id -> entry.
    pub(crate) by_id: HashMap<String, Rc<AppEntry>>,
    /// Any matchable window-class key (desktop id or StartupWMClass,
    /// lowercased) -> entry.
    pub(crate) by_class: HashMap<String, Rc<AppEntry>>,
}

#[derive(Default)]
pub(crate) struct State {
    /// Group keys of running unpinned apps in first-seen order; the
    /// task area follows this order so buttons never jump around when
    /// focus changes.
    pub(crate) order: Vec<String>,
    pub(crate) clients: Vec<Client>,
    pub(crate) active_address: String,
    pub(crate) db: AppDb,
    /// Pinned desktop ids, in config order.
    pub(crate) pins: Vec<String>,
    /// Group key -> app icon texture, rendered once per app.
    pub(crate) icon_textures: RefCell<HashMap<String, gdk::Texture>>,
    /// A task button's right-click menu is open; refresh() defers
    /// while it is, because rebuilding would destroy the menu's
    /// anchor button under it.
    pub(crate) menu_open: bool,
    /// A refresh was deferred while a menu was open; flush it when
    /// the menu closes.
    pub(crate) pending_refresh: bool,
    /// Desktop id -> how often the app was launched through the
    /// shell. Feeds the start menu's frequent list; persisted
    /// merged into ~/.config/jml-shell/state.json.
    pub(crate) launch_counts: HashMap<String, u64>,
    /// Frecency history for the start menu's search, in the
    /// Quickshell launcher's bucketed shape; persisted merged
    /// into state.json next to the launch counts.
    pub(crate) search_history: SearchHistory,
}

/// Index the installed desktop files. A window's class is matched to
/// an app by the desktop-file basename or by the file's
/// StartupWMClass (VS Code's class is "Code" while its file is
/// com.microsoft.VSCode.desktop; without this the pin and the window
/// would never meet).
pub(crate) fn collect_apps() -> AppDb {
    let mut db = AppDb::default();
    for info in gio::AppInfo::all() {
        let Some(id_full) = info.id() else { continue };
        let file_name = id_full.rsplit('/').next().unwrap_or(&id_full).to_string();
        // Strip exactly one ".desktop" suffix: trim_end_matches would
        // also eat the ".desktop" inside org.telegram.desktop.desktop.
        let base = file_name
            .strip_suffix(".desktop")
            .unwrap_or(&file_name)
            .to_lowercase();
        let Some(icon) = info.icon() else { continue };
        if db.by_id.contains_key(&base) {
            continue;
        }
        let fields = desktop_fields(&file_name);
        let entry = Rc::new(AppEntry {
            id: base.clone(),
            name: info.name().to_string(),
            generic_name: fields.generic_name,
            exec_string: fields.exec_string,
            keywords: fields.keywords,
            categories: fields.categories,
            icon,
            info,
        });
        db.by_class.insert(base.clone(), entry.clone());
        if let Some(wm) = fields.wm_class {
            db.by_class.entry(wm.to_lowercase()).or_insert_with(|| entry.clone());
        }
        db.by_id.insert(base, entry);
    }
    db
}

/// The desktop-file fields the shell reads itself (gio's
/// AppInfo does not surface them): StartupWMClass for window
/// matching, and GenericName, Exec and Keywords for the search
/// engine. Only the first section ([Desktop Entry]) is read,
/// so Desktop Action entries cannot leak their own Exec lines
/// in. The first readable file in the usual applications
/// directories wins, matching desktop-file shadowing.
#[derive(Default)]
pub(crate) struct DesktopFields {
    pub(crate) wm_class: Option<String>,
    pub(crate) generic_name: String,
    pub(crate) exec_string: String,
    pub(crate) keywords: Vec<String>,
    pub(crate) categories: Vec<String>,
}

pub(crate) fn desktop_fields(file_name: &str) -> DesktopFields {
    let mut dirs = vec![
        std::path::PathBuf::from("/usr/share/applications"),
        std::path::PathBuf::from("/usr/local/share/applications"),
        std::path::PathBuf::from("/var/lib/flatpak/exports/share/applications"),
    ];
    if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        dirs.insert(0, std::path::PathBuf::from(data).join("applications"));
    } else if let Some(home) = std::env::var_os("HOME") {
        dirs.insert(
            0,
            std::path::PathBuf::from(home).join(".local/share/applications"),
        );
    }
    let mut fields = DesktopFields::default();
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join(file_name)) else {
            continue;
        };
        let mut seen_section = false;
        let mut in_first = false;
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                if seen_section {
                    break;
                }
                seen_section = true;
                in_first = t == "[Desktop Entry]";
                continue;
            }
            if !in_first {
                continue;
            }
            if let Some(value) = t.strip_prefix("StartupWMClass=") {
                fields.wm_class = Some(value.trim().to_string());
            } else if let Some(value) = t.strip_prefix("GenericName=") {
                fields.generic_name = value.trim().to_string();
            } else if let Some(value) = t.strip_prefix("Exec=") {
                if fields.exec_string.is_empty() {
                    fields.exec_string = value.trim().to_string();
                }
            } else if let Some(value) = t.strip_prefix("Keywords=") {
                fields.keywords = value
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            } else if let Some(value) = t.strip_prefix("Categories=") {
                fields.categories = value
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
        return fields;
    }
    fields
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ShellConfig {
    pub(crate) pinned: Vec<String>,
}

/// Persist the pinned set to ~/.config/jml-shell/config.json, the
/// file load_pins reads at startup.
pub(crate) fn save_pins(pins: &[String]) {
    let path = glib::user_config_dir()
        .join("jml-shell")
        .join("config.json");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&ShellConfig {
        pinned: pins.to_vec(),
    }) {
        let _ = std::fs::write(&path, text);
    }
}

/// Pinned apps come from ~/.config/jml-shell/config.json. On first
/// run the file is created with the everyday apps that are actually
/// installed, so it can be edited by hand from then on.
pub(crate) fn load_pins(db: &AppDb) -> Vec<String> {
    let path = glib::user_config_dir()
        .join("jml-shell")
        .join("config.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(cfg) = serde_json::from_str::<ShellConfig>(&text) {
            return cfg
                .pinned
                .iter()
                .map(|id| {
                    let raw = id.to_lowercase();
                    if db.by_id.contains_key(&raw) {
                        raw
                    } else {
                        raw.strip_suffix(".desktop")
                            .unwrap_or(&raw)
                            .to_string()
                    }
                })
                .collect();
        }
    }
    let defaults = [
        "firefox",
        "kitty",
        "com.microsoft.vscode",
        "org.gnome.nautilus",
        "org.telegram.desktop",
    ];
    let mut pins: Vec<String> = Vec::new();
    for id in defaults {
        if db.by_id.contains_key(id) {
            pins.push(id.to_string());
        }
    }
    save_pins(&pins);
    pins
}