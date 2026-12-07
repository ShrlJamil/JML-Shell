//! Color templates for applications outside the shell, in the
//! spirit of wallust. The shell generates a palette from the
//! wallpaper for its own surfaces; this module sends the same
//! colors elsewhere. A template is a plain text file with
//! {{ placeholder }} colors, kept in ~/.config/jml-shell/
//! templates/, and ~/.config/jml-shell/templates.toml maps
//! templates to the target files they render to. Every palette
//! regeneration re-renders every entry. The base configuration
//! ships empty, instructions only, so nothing is written
//! anywhere until the user adds an entry.

use std::collections::HashMap;
use std::path::PathBuf;

const BASE_CONFIG: &str = "\
# JML Shell color templates
#
# The shell generates a color palette from your wallpaper. With
# templates you can send those colors to other applications,
# the way wallust does: write a template file in the templates
# folder next to this file, then add one [[templates]] entry
# per target below.
#
# A template is a plain text file with color placeholders in
# double braces. Whenever the palette changes (a new wallpaper,
# a mode flip, a new accent), every entry is rendered again
# and written to its target.
#
# Available colors, as #rrggbb values:
#
#   {{ background }}    the bar and panel background
#   {{ surface }}       panel surfaces
#   {{ raised }}        raised surfaces inside panels
#   {{ sunken }}        sunken wells and fields
#   {{ foreground }}    primary text
#   {{ muted }}         secondary text
#   {{ accent }}        the palette seed, your chosen accent
#   {{ active }}        the resolved active color
#   {{ on_accent }}     text on top of the active color
#   {{ hover }}         the active color, hovered
#   {{ icon }}          the glyph color
#
# Example: a template named \"hypr-colors.lua\" in templates/
# holding
#
#   return { active = \"{{ accent }}\" }
#
# becomes active with the entry
#
#   [[templates]]
#   template = \"hypr-colors.lua\"
#   target = \"~/.config/hypr/colors-from-shell.lua\"
#
# An entry may also name a hook command, run after its target
# is written:
#
#   hook = \"hyprctl reload\"
";

#[derive(serde::Deserialize)]
struct Config {
    #[serde(default)]
    templates: Vec<Entry>,
}

#[derive(serde::Deserialize)]
struct Entry {
    template: String,
    target: String,
    hook: Option<String>,
}

fn dir() -> PathBuf {
    crate::state_json_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default()
}

fn config_path() -> PathBuf {
    dir().join("templates.toml")
}

fn templates_dir() -> PathBuf {
    dir().join("templates")
}

/// First run: lay down the empty, instructions-only base
/// configuration and the templates folder, then render once
/// with the current theme.
pub(crate) fn start() {
    let cfg = config_path();
    if !cfg.exists() {
        let _ = std::fs::create_dir_all(templates_dir());
        let _ = std::fs::write(&cfg, BASE_CONFIG);
    }
    apply();
}

fn colors() -> HashMap<&'static str, String> {
    let t = crate::theme::load_theme();
    let mut m = HashMap::new();
    m.insert("background", t.panel_bg.css());
    m.insert("surface", t.panel_surface.css());
    m.insert("raised", t.panel_raised.css());
    m.insert("sunken", t.sunken.css());
    m.insert("foreground", t.text.css());
    m.insert("muted", t.text_muted.css());
    m.insert("accent", t.seed.css());
    m.insert("active", t.active.css());
    m.insert("on_accent", t.on_active.css());
    m.insert("hover", t.active_hover.css());
    m.insert("icon", t.icon.css());
    m
}

/// Substitute the known placeholders. An unknown {{ name }} is
/// left exactly as written, so literal double braces in a
/// target application's own syntax survive the render.
fn render(text: &str, colors: &HashMap<&str, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let name = after[..end].trim();
                match colors.get(name) {
                    Some(value) => out.push_str(value),
                    None => {
                        out.push_str("{{");
                        out.push_str(&after[..end]);
                        out.push_str("}}");
                    }
                }
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        PathBuf::from(crate::theme::home()).join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// Render every configured template with the current theme.
/// Runs on its own thread: file writes and hooks never belong
/// on the UI thread, and a broken entry must never disturb the
/// shell, so failures are simply skipped.
pub(crate) fn apply() {
    std::thread::spawn(|| {
        let Ok(text) = std::fs::read_to_string(config_path()) else {
            return;
        };
        let Ok(config) = toml::from_str::<Config>(&text) else {
            return;
        };
        if config.templates.is_empty() {
            return;
        }
        let colors = colors();
        for entry in &config.templates {
            let src = templates_dir().join(&entry.template);
            let Ok(template) = std::fs::read_to_string(&src) else {
                continue;
            };
            let rendered = render(&template, &colors);
            let target = expand_home(&entry.target);
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            // Write beside the target, then rename over it, so a
            // reader never catches a half-written file.
            let tmp = target.with_extension("jml-tmp");
            if std::fs::write(&tmp, rendered).is_ok() {
                let _ = std::fs::rename(&tmp, &target);
                if let Some(hook) = &entry.hook {
                    crate::cmd_spawn("sh", &["-c", hook]);
                }
            }
        }
    });
}
