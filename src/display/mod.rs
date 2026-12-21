//! Display layout service: the model and the apply
//! machinery behind Settings > Display, ported from the
//! Quickshell DisplayService and kept to the same rules
//! that service proved out live:
//!
//! - The model is rebuilt from `hyprctl monitors all -j`
//!   (the only read that carries availableModes and the
//!   disabled/mirrored outputs).
//! - Geometry is judged in logical space (mode / scale,
//!   width and height swapped at 90/270 rotation), never
//!   in raw physical pixels.
//! - Apply is ONE `hyprctl eval` carrying every monitor's
//!   hl.monitor spec, so Hyprland checks the finished
//!   layout once instead of warning over a half-applied
//!   one. The mirror field is always emitted: this build
//!   keeps a previous mirror assignment when the field is
//!   omitted, and only `mirror = ""` clears it.
//! - The identical specs are then persisted to
//!   ~/.config/hypr/monitors.lua, preserving the lines of
//!   outputs that are not connected right now, because
//!   hyprland.lua re-applies that file on every start and
//!   reload.
//! - "Primary" is a preference, not a Hyprland concept:
//!   the internal panel, or one external identified by
//!   make/model/serial. The preferred output owns the
//!   layout origin (0,0); choosing a primary translates
//!   the whole arrangement so it lands there.

use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct DispMon {
    pub name: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub description: String,
    pub internal: bool,
    pub width: i32,
    pub height: i32,
    pub refresh: f64,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: i32,
    pub disabled: bool,
    /// "" when not mirroring.
    pub mirror_of: String,
    pub focused: bool,
    /// Advertised modes, "1920x1200@60.00Hz", deduplicated.
    pub modes: Vec<String>,
}

impl DispMon {
    pub fn rotated(&self) -> bool {
        self.transform == 1 || self.transform == 3
    }

    /// Size in layout coordinates.
    pub fn logical_size(&self) -> (i32, i32) {
        let (w, h) = if self.rotated() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        };
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        (
            ((w as f64 / s).round() as i32).max(1),
            ((h as f64 / s).round() as i32).max(1),
        )
    }

    pub fn logical_rect(&self) -> (i32, i32, i32, i32) {
        let (w, h) = self.logical_size();
        (self.x, self.y, w, h)
    }

    /// The "WxH@Hz" token for the spec: the advertised
    /// mode whose refresh is closest to the current one,
    /// so the spec never names a rate Hyprland cannot
    /// match (the QS modeString rule).
    pub fn mode_string(&self) -> String {
        let base = format!("{}x{}", self.width, self.height);
        let mut best = String::new();
        let mut best_delta = f64::INFINITY;
        for mode in &self.modes {
            let Some((res, hz)) = mode.split_once('@') else {
                continue;
            };
            if res != base {
                continue;
            }
            let Ok(hz) = hz.trim_end_matches("Hz").parse::<f64>() else {
                continue;
            };
            let delta = (hz - self.refresh).abs();
            if delta < best_delta {
                best_delta = delta;
                best = format!("{base}@{hz}");
            }
        }
        if !best.is_empty() && best_delta <= 1.5 {
            return best;
        }
        let hz = self.refresh;
        let hz = if (hz - hz.round()).abs() < 0.05 {
            hz.round()
        } else {
            (hz * 100.0).round() / 100.0
        };
        format!("{base}@{hz}")
    }

    /// Adopt the output's preferred mode: the first
    /// advertised mode is the EDID preferred one, the
    /// same mode Hyprland's own "preferred" token
    /// resolves to. Used when an output leaves mirror
    /// mode, where its current mode may be a leftover
    /// low mirror resolution instead of its full one.
    pub fn apply_preferred_mode(&mut self) {
        let Some(first) = self.modes.first() else {
            return;
        };
        let Some((res, hz)) = first.split_once('@') else {
            return;
        };
        let Some((w, h)) = res.split_once('x') else {
            return;
        };
        if let (Ok(w), Ok(h), Ok(hz)) = (
            w.parse::<i32>(),
            h.parse::<i32>(),
            hz.trim_end_matches("Hz").parse::<f64>(),
        ) {
            self.width = w;
            self.height = h;
            self.refresh = hz;
        }
    }

    /// One hl.monitor spec table literal, the exact text
    /// used for both the live eval and monitors.lua.
    pub fn spec_lua(&self) -> String {
        if self.disabled {
            return format!("{{ output = \"{}\", disabled = true }}", self.name);
        }
        let scale = (self.scale * 1e6).round() / 1e6;
        let mut fields = vec![
            format!("output = \"{}\"", self.name),
            format!("mode = \"{}\"", self.mode_string()),
            format!("position = \"{}x{}\"", self.x, self.y),
            format!("scale = {scale}"),
        ];
        if self.transform != 0 {
            fields.push(format!("transform = {}", self.transform));
        }
        // Always emitted: omitting the field does NOT
        // clear an existing mirror on this build. The
        // disabled field has the same trap in reverse:
        // a spec without it never re-enables an output
        // that was disabled, which left a hotplugged
        // HDMI output dark and hidden from clients
        // while Hyprland reported it as extending.
        fields.push(format!("mirror = \"{}\"", self.mirror_of));
        fields.push("disabled = false".to_string());
        format!("{{ {} }}", fields.join(", "))
    }
}

/// Rebuild the model from Hyprland's own report.
pub fn sync() -> Vec<DispMon> {
    let Some(out) = crate::cmd_out("hyprctl", &["monitors", "all", "-j"]) else {
        return Vec::new();
    };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&out) else {
        return Vec::new();
    };
    // `monitors all -j` reports mirrorOf as the source's
    // numeric ID, not its connector name - resolve it to
    // the name here, or every mirror consumer downstream
    // compares against a name that never matches (the
    // Display page's un-mirror wrote the raw ID back as
    // the mirror target and the output stayed mirrored).
    let id_to_name: Vec<(String, String)> = list
        .iter()
        .filter_map(|m| {
            let id = &m["id"];
            let id_s = id
                .as_i64()
                .map(|v| v.to_string())
                .or_else(|| id.as_str().map(|v| v.to_string()))?;
            Some((id_s, m["name"].as_str()?.to_string()))
        })
        .collect();
    let mut mons: Vec<DispMon> = list
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?.to_string();
            let mut modes: Vec<String> = Vec::new();
            if let Some(Value::Array(raw)) = m.get("availableModes") {
                for mode in raw.iter().filter_map(|v| v.as_str()) {
                    if !modes.iter().any(|x| x == mode) {
                        modes.push(mode.to_string());
                    }
                }
            }
            let mirror_raw = match &m["mirrorOf"] {
                Value::String(v) => v.clone(),
                Value::Number(v) => v.to_string(),
                _ => "none".to_string(),
            };
            Some(DispMon {
                internal: name.starts_with("eDP"),
                make: m["make"].as_str().unwrap_or_default().to_string(),
                model: m["model"].as_str().unwrap_or_default().to_string(),
                serial: m["serial"].as_str().unwrap_or_default().to_string(),
                description: m["description"].as_str().unwrap_or_default().to_string(),
                width: m["width"].as_i64().unwrap_or(0) as i32,
                height: m["height"].as_i64().unwrap_or(0) as i32,
                refresh: m["refreshRate"].as_f64().unwrap_or(60.0),
                x: m["x"].as_i64().unwrap_or(0) as i32,
                y: m["y"].as_i64().unwrap_or(0) as i32,
                scale: m["scale"].as_f64().unwrap_or(1.0),
                transform: m["transform"].as_i64().unwrap_or(0) as i32,
                disabled: m["disabled"].as_bool().unwrap_or(false),
                mirror_of: if mirror_raw == "none" || mirror_raw.is_empty() {
                    String::new()
                } else if let Some((_, n)) =
                    id_to_name.iter().find(|(id, _)| id == &mirror_raw)
                {
                    n.clone()
                } else {
                    mirror_raw.clone()
                },
                focused: m["focused"].as_bool().unwrap_or(false),
                modes,
                name,
            })
        })
        .collect();
    mons.sort_by(|a, b| a.name.cmp(&b.name));
    mons
}

/// Push the whole layout live in one eval, then persist
/// the identical specs. Every change on the Display page
/// funnels through here (the page's live-apply rule).
pub fn apply(mons: &[DispMon]) {
    if mons.is_empty() {
        return;
    }
    let calls: Vec<String> = mons
        .iter()
        .map(|m| format!("hl.monitor({})", m.spec_lua()))
        .collect();
    let lua = calls.join("; ");
    if crate::cmd_out("hyprctl", &["eval", &lua]).is_some() {
        persist(mons);
    }
}

fn monitors_lua_path() -> PathBuf {
    PathBuf::from(crate::theme::home()).join(".config/hypr/monitors.lua")
}

/// Rewrite monitors.lua with the current specs, keeping
/// the existing lines of outputs that are not connected
/// (a docked monitor's saved layout must survive being
/// unplugged), exactly the QS persistence rule.
pub fn persist(mons: &[DispMon]) {
    let path = monitors_lua_path();
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for line in existing.lines() {
        let Some(name) = output_name_of(line) else {
            continue;
        };
        if let Some(mon) = mons.iter().find(|m| m.name == name) {
            if !seen.contains(&mon.name) {
                lines.push(format!("    {},", mon.spec_lua()));
                seen.push(mon.name.clone());
            }
        } else {
            lines.push(line.to_string());
        }
    }
    for mon in mons {
        if !seen.contains(&mon.name) {
            lines.push(format!("    {},", mon.spec_lua()));
            seen.push(mon.name.clone());
        }
    }
    let text = format!("return {{\n{}\n}}\n", lines.join("\n"));
    let _ = std::fs::write(&path, text);
}

/// Extract the output name from a monitors.lua spec line.
fn output_name_of(line: &str) -> Option<String> {
    let start = line.find("output")?;
    let rest = &line[start..];
    let q1 = rest.find('"')?;
    let q2 = rest[q1 + 1..].find('"')? + q1 + 1;
    Some(rest[q1 + 1..q2].to_string())
}

// ---------- primary preference ----------

#[derive(Clone, Debug, Default)]
pub struct PrimaryPref {
    /// "internal" or "external".
    pub kind: String,
    pub connector: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub description: String,
}

pub fn primary_pref() -> PrimaryPref {
    let mut pref = PrimaryPref {
        kind: "internal".to_string(),
        ..Default::default()
    };
    if let Some(text) = std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        if let Some(d) = text.get("display") {
            if let Some(k) = d["primary_kind"].as_str() {
                pref.kind = k.to_string();
            }
            let get = |key: &str| {
                d["primary_identity"][key]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            };
            pref.connector = get("connector");
            pref.make = get("make");
            pref.model = get("model");
            pref.serial = get("serial");
            pref.description = get("description");
        }
    }
    pref
}

pub fn save_primary_pref(pref: &PrimaryPref) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or(serde_json::json!({}));
    value["display"] = serde_json::json!({
        "primary_kind": pref.kind,
        "primary_identity": {
            "connector": pref.connector,
            "make": pref.make,
            "model": pref.model,
            "serial": pref.serial,
            "description": pref.description,
        },
    });
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&path, text);
    }
}

fn matches_identity(mon: &DispMon, pref: &PrimaryPref) -> bool {
    if !pref.serial.is_empty() && mon.serial == pref.serial {
        return true;
    }
    if !pref.description.is_empty() && mon.description == pref.description {
        return true;
    }
    if !pref.make.is_empty() && mon.make == pref.make && mon.model == pref.model {
        return true;
    }
    !pref.connector.is_empty() && mon.name == pref.connector
}

/// The name of the preferred primary among the connected
/// outputs, if it is present and enabled.
pub fn preferred_primary(mons: &[DispMon]) -> Option<String> {
    let pref = primary_pref();
    if pref.kind == "external" {
        if let Some(mon) = mons.iter().find(|m| !m.disabled && matches_identity(m, &pref)) {
            return Some(mon.name.clone());
        }
    }
    mons.iter()
        .find(|m| m.internal && !m.disabled)
        .map(|m| m.name.clone())
}

/// Record `mon` as the primary preference.
pub fn set_primary_pref(mon: &DispMon) {
    let mut pref = primary_pref();
    if mon.internal {
        pref.kind = "internal".to_string();
        // Clear the recorded identity with the kind: a
        // stale external identity beside kind "internal"
        // leaves the saved preference contradicting
        // itself, and every reader resolves by kind.
        pref.connector.clear();
        pref.make.clear();
        pref.model.clear();
        pref.serial.clear();
        pref.description.clear();
    } else {
        pref.kind = "external".to_string();
        pref.connector = mon.name.clone();
        pref.make = mon.make.clone();
        pref.model = mon.model.clone();
        pref.serial = mon.serial.clone();
        pref.description = mon.description.clone();
    }
    save_primary_pref(&pref);
    // The shell's surfaces follow the primary live:
    // re-pin them all to the monitor this preference
    // now names, no restart.
    crate::repin_all();
}

/// Translate the whole arrangement so the preferred
/// primary lands on the origin. Returns true when any
/// position actually changed. A mirrored layout is left
/// alone (QS rule).
pub fn origin_to_primary(mons: &mut [DispMon]) -> bool {
    if mons.iter().any(|m| !m.mirror_of.is_empty()) {
        return false;
    }
    let Some(target_name) = preferred_primary(mons) else {
        return false;
    };
    let Some(target) = mons.iter().find(|m| m.name == target_name) else {
        return false;
    };
    let (dx, dy) = (-target.x, -target.y);
    if dx == 0 && dy == 0 {
        return false;
    }
    for mon in mons.iter_mut() {
        if !mon.disabled {
            mon.x += dx;
            mon.y += dy;
        }
    }
    true
}

/// True while any output mirrors another.
pub fn mirror_active(mons: &[DispMon]) -> bool {
    mons.iter().any(|m| !m.mirror_of.is_empty())
}

/// The mirror source: the enabled output the others
/// point at (or the preferred primary when ambiguous).
pub fn mirror_source(mons: &[DispMon]) -> Option<String> {
    for mon in mons {
        if !mon.mirror_of.is_empty() {
            return Some(mon.mirror_of.clone());
        }
    }
    preferred_primary(mons)
}
