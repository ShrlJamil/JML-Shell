//! Color templates for applications outside the shell, in the
//! spirit of wallust. The shell generates a palette from the
//! wallpaper for its own surfaces; this module sends the same
//! colors elsewhere. A template is a plain text file with
//! {{ placeholder }} colors, kept in ~/.config/jml-shell/
//! templates/, and ~/.config/jml-shell/templates.toml maps
//! templates to the target files they render to. Every palette
//! regeneration re-renders every entry. The base configuration
//! ships with two entries active, kitty and starship, so the
//! terminal and the prompt follow the wallpaper out of the box;
//! delete an entry to stop writing that target.

use std::collections::HashMap;
use std::path::PathBuf;

/// The base configuration as it shipped before the kitty and
/// starship entries existed: instructions only, nothing active.
/// Kept so start() can recognise an untouched copy on disk and
/// upgrade it to the current base exactly once. A configuration
/// the user edited never matches this text and is left alone.
const OLD_BASE_CONFIG: &str = "\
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
# Available colors, as #rrggbb values. The shell captures
# three seeds from the wallpaper (primary, secondary,
# tertiary) and builds a full role set from them, so a
# template can wear more than one family of the image:
#
# Shell surfaces:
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
# Roles (Material names; on_X is text drawn on X, and
# X_container is a softer fill of the same family):
#   primary, on_primary, primary_container,
#   on_primary_container, and the same four each for
#   secondary, tertiary and error; on_background,
#   on_surface, surface_variant, on_surface_variant,
#   surface_dim, surface_bright, surface_container_lowest,
#   surface_container_low, surface_container,
#   surface_container_high, surface_container_highest,
#   outline, outline_variant, inverse_surface,
#   inverse_on_surface, inverse_primary, scrim, shadow.
#   The Material background and surface roles are spelled
#   {{ role_background }} and {{ role_surface }} here,
#   because the plain names above are the shell's own
#   panel colors and keep their meaning.
#
# Tonal ladders: {{ primary_40 }} is the primary palette
# at tone 40. The palettes are primary, secondary,
# tertiary, neutral, neutral_variant and error, tones
# 0, 10, ... 100.
#
# Seeds and raw candidates:
#   {{ seed_primary }}    the three captured seeds, also
#   {{ seed_secondary }}  seed_tertiary
#   {{ candidate0 }}      raw extracted colors, best
#                         first, through candidate7
#
# Terminal: {{ color0 }} through {{ color15 }} are the
# sixteen ANSI colors generated from the seed, and
# {{ terminal_background }} is black in dark mode,
# white in light.
#
# Filters chain after a pipe, wallust style:
#   {{ secondary | alpha(0.5) }}        rgba() output
#   {{ primary | lighten(0.1) }}        lightness +0.1
#   {{ primary | darken(0.1) }}         lightness -0.1
#   {{ primary | saturate(0.5) }}       chroma x1.5;
#                         saturate(-1) is fully grey
#   {{ primary | hue(30) }}             hue rotated 30deg
#   {{ primary | rgb }}                 rgb(r, g, b)
#   {{ primary | hsl }}                 hsl(h, s%, l%)
#   {{ primary | hex }}                 #rrggbb (default)
# Amounts above 1 read as percents: alpha(50) is half.
#
# Mode: {{ mode }} renders dark or light, and blocks
# pick a side:
#   {{#if dark}}...{{else}}...{{/if}}
#   {{#if light}}...{{/if}}
#
# An unknown placeholder or filter is left exactly as
# written, so your application's own {{ }} syntax and
# typos survive instead of breaking the target file.
#
# The two entries below ship active so kitty and starship
# follow the wallpaper out of the box. Their templates live in
# the templates folder; edit them to change what is written,
# or delete an entry to stop writing that target. An entry may
# also name a hook command, run after its target is written.

[[templates]]
template = \"kitty-colors.conf\"
target = \"~/.config/kitty/colors.conf\"
hook = \"kitty @ --to unix:/tmp/kitty set-colors --all ~/.config/kitty/colors.conf 2>/dev/null || true\"

[[templates]]
template = \"starship.toml\"
target = \"~/.config/starship.toml\"
#
# Optional ready-made templates ship in the templates folder,
# inactive. To enable one, uncomment its entry. Enabling an
# entry means the shell rewrites that target file on every
# palette change, so only enable a target you are happy for
# the shell to own; comment the entry again to stop.
#
# Hyprland border and shadow colors. After enabling, read
# them from your config, for example:
#   local colors = require(\"colors-from-shell\")
#   -- colors.active_border, colors.inactive_border,
#   -- colors.shadow, colors.secondary, ...
# [[templates]]
# template = \"hypr-colors.lua\"
# target = \"~/.config/hypr/colors-from-shell.lua\"
# hook = \"hyprctl reload\"
#
# GTK 4 / libadwaita named colors. This target replaces
# your whole gtk.css, so merge anything of your own into
# the template first.
# [[templates]]
# template = \"gtk4.css\"
# target = \"~/.config/gtk-4.0/gtk.css\"
#
# btop theme. After enabling, set color_theme = \"jml\"
# in ~/.config/btop/btop.conf.
# [[templates]]
# template = \"btop.theme\"
# target = \"~/.config/btop/themes/jml.theme\"
#
# hyprlock colors. After enabling, add to hyprlock.conf:
#   source = ~/.config/hypr/hyprlock-colors.conf
# and use $jml_primary, $jml_secondary and friends.
# [[templates]]
# template = \"hyprlock-colors.conf\"
# target = \"~/.config/hypr/hyprlock-colors.conf\"
";

/// Default template for kitty, seeded into the templates folder
/// on first run. The bundled kitty.conf includes the rendered
/// colors.conf, and the entry's hook reloads running windows.
const KITTY_TEMPLATE: &str = "\
# Generated by JML Shell from your wallpaper palette.
# Edit the template in ~/.config/jml-shell/templates/ instead.

foreground {{ foreground }}
background {{ terminal_background }}
cursor {{ active }}
cursor_text_color {{ on_accent }}
selection_foreground {{ on_accent }}
selection_background {{ active }}
url_color {{ accent }}
active_tab_foreground {{ on_accent }}
active_tab_background {{ active }}
inactive_tab_foreground {{ muted }}
inactive_tab_background {{ surface }}
tab_bar_background {{ terminal_background }}

color0 {{ color0 }}
color1 {{ color1 }}
color2 {{ color2 }}
color3 {{ color3 }}
color4 {{ color4 }}
color5 {{ color5 }}
color6 {{ color6 }}
color7 {{ color7 }}
color8 {{ color8 }}
color9 {{ color9 }}
color10 {{ color10 }}
color11 {{ color11 }}
color12 {{ color12 }}
color13 {{ color13 }}
color14 {{ color14 }}
color15 {{ color15 }}
";

/// The kitty template as first seeded, before the terminal
/// background went neutral black/white. Kept so start() can
/// upgrade an untouched seeded copy exactly once, the same
/// exact-match rule as the old base configuration.
const OLD_KITTY_TEMPLATE: &str = "\
# Generated by JML Shell from your wallpaper palette.
# Edit the template in ~/.config/jml-shell/templates/ instead.

foreground {{ foreground }}
background {{ background }}
cursor {{ active }}
cursor_text_color {{ on_accent }}
selection_foreground {{ on_accent }}
selection_background {{ active }}
url_color {{ accent }}
active_tab_foreground {{ on_accent }}
active_tab_background {{ active }}
inactive_tab_foreground {{ muted }}
inactive_tab_background {{ surface }}
tab_bar_background {{ background }}

color0 {{ color0 }}
color1 {{ color1 }}
color2 {{ color2 }}
color3 {{ color3 }}
color4 {{ color4 }}
color5 {{ color5 }}
color6 {{ color6 }}
color7 {{ color7 }}
color8 {{ color8 }}
color9 {{ color9 }}
color10 {{ color10 }}
color11 {{ color11 }}
color12 {{ color12 }}
color13 {{ color13 }}
color14 {{ color14 }}
color15 {{ color15 }}
";

/// Default template for starship, seeded into the templates
/// folder on first run. The whole prompt configuration renders
/// from this template, so edit the template, not the rendered
/// ~/.config/starship.toml.
const STARSHIP_TEMPLATE: &str = "\
# Generated by JML Shell from your wallpaper palette.
# Edit the template in ~/.config/jml-shell/templates/ instead.
\"$schema\" = 'https://starship.rs/config-schema.json'

format = \"\"\"
$username\\
$hostname\\
$directory\\
$git_branch\\
$git_state\\
$git_status\\
$cmd_duration\\
$line_break\\
$python\\
$character\"\"\"

palette = \"jml\"

[palettes.jml]
background = \"{{ background }}\"
accent = \"{{ accent }}\"
active = \"{{ active }}\"
icon = \"{{ icon }}\"
muted = \"{{ muted }}\"
foreground = \"{{ foreground }}\"

black = \"{{ color0 }}\"
red = \"{{ color1 }}\"
green = \"{{ color2 }}\"
yellow = \"{{ color3 }}\"
blue = \"{{ color4 }}\"
purple = \"{{ color5 }}\"
cyan = \"{{ color6 }}\"
white = \"{{ color7 }}\"

bright-black = \"{{ color8 }}\"
bright-red = \"{{ color9 }}\"
bright-green = \"{{ color10 }}\"
bright-yellow = \"{{ color11 }}\"
bright-blue = \"{{ color12 }}\"
bright-purple = \"{{ color13 }}\"
bright-cyan = \"{{ color14 }}\"
bright-white = \"{{ color15 }}\"

[directory]
style = \"active\"

[character]
success_symbol = \"[❯](accent)\"
error_symbol = \"[❯](bright-red)\"
vimcmd_symbol = \"[❮](bright-green)\"

[git_branch]
format = \"[$branch]($style)\"
style = \"muted\"

[git_status]
format = \"[[(*$conflicted$untracked$modified$staged$renamed$deleted)](218) ($ahead_behind$stashed)]($style)\"
style = \"accent\"
conflicted = \"\"
untracked = \"\"
modified = \"\"
staged = \"\"
renamed = \"\"
deleted = \"\"
stashed = \"≡\"

[git_state]
format = '\\([$state( $progress_current/$progress_total)]($style)\\) '
style = \"muted\"

[cmd_duration]
format = \"[$duration]($style) \"
style = \"bright-yellow\"

[python]
format = \"[$virtualenv]($style) \"
style = \"muted\"
detect_extensions = []
detect_files = []
";


/// Optional ready-made templates, seeded into the templates
/// folder inactive: no entry in the base configuration points
/// at them until the user uncomments one, so an existing
/// setup never changes under its owner. Each renders with the
/// phase 3 tokens, so secondary and tertiary wear the second
/// and third families of the wallpaper, not just the accent.
const HYPR_TEMPLATE: &str = "\
-- Generated by JML Shell from your wallpaper palette.
-- Edit the template in ~/.config/jml-shell/templates/ instead.
-- Read from your Hyprland config with:
--   local colors = require(\"colors-from-shell\")

return {
\tactive_border = \"{{ primary }}\",
\tinactive_border = \"{{ neutral_40 }}\",
\tshadow = \"{{ shadow }}\",

\tprimary = \"{{ primary }}\",
\ton_primary = \"{{ on_primary }}\",
\tsecondary = \"{{ secondary }}\",
\ton_secondary = \"{{ on_secondary }}\",
\ttertiary = \"{{ tertiary }}\",
\ton_tertiary = \"{{ on_tertiary }}\",
\terror = \"{{ error }}\",

\tbg = \"{{ role_background }}\",
\tfg = \"{{ on_background }}\",
\tsurface = \"{{ role_surface }}\",
\toutline = \"{{ outline }}\",
}
";

const GTK4_TEMPLATE: &str = "\
/* Generated by JML Shell from your wallpaper palette.
   Edit the template in ~/.config/jml-shell/templates/ instead. */

@define-color accent_color {{ primary }};
@define-color accent_bg_color {{ primary_container }};
@define-color accent_fg_color {{ on_primary_container }};
@define-color destructive_color {{ error }};
@define-color destructive_bg_color {{ error_container }};
@define-color destructive_fg_color {{ on_error_container }};
@define-color success_color {{ tertiary }};
@define-color success_bg_color {{ tertiary_container }};
@define-color success_fg_color {{ on_tertiary_container }};
@define-color warning_color {{ secondary }};
@define-color warning_bg_color {{ secondary_container }};
@define-color warning_fg_color {{ on_secondary_container }};

@define-color window_bg_color {{ role_background }};
@define-color window_fg_color {{ on_background }};
@define-color view_bg_color {{ role_surface }};
@define-color view_fg_color {{ on_surface }};
@define-color headerbar_bg_color {{ surface_container }};
@define-color headerbar_fg_color {{ on_surface }};
@define-color card_bg_color {{ surface_container_low }};
@define-color card_fg_color {{ on_surface }};
@define-color popover_bg_color {{ surface_container_high }};
@define-color popover_fg_color {{ on_surface }};
@define-color dialog_bg_color {{ surface_container_high }};
@define-color dialog_fg_color {{ on_surface }};
@define-color sidebar_bg_color {{ surface_container_low }};
@define-color sidebar_fg_color {{ on_surface_variant }};
@define-color borders {{ outline_variant }};

/* The captured families, for your own rules below. */
@define-color jml_primary {{ seed_primary }};
@define-color jml_secondary {{ seed_secondary }};
@define-color jml_tertiary {{ seed_tertiary }};
";

const BTOP_TEMPLATE: &str = "\
# Generated by JML Shell from your wallpaper palette.
# Edit the template in ~/.config/jml-shell/templates/ instead.
# Enable with color_theme = \"jml\" in btop.conf.

theme[main_bg]=\"{{ role_background }}\"
theme[main_fg]=\"{{ on_background }}\"
theme[title]=\"{{ primary }}\"
theme[hi_fg]=\"{{ secondary }}\"
theme[selected_bg]=\"{{ primary_container }}\"
theme[selected_fg]=\"{{ on_primary_container }}\"
theme[inactive_fg]=\"{{ outline }}\"
theme[graph_text]=\"{{ on_surface_variant }}\"
theme[meter_bg]=\"{{ surface_container_high }}\"
theme[proc_misc]=\"{{ tertiary }}\"
theme[cpu_box]=\"{{ primary }}\"
theme[mem_box]=\"{{ secondary }}\"
theme[net_box]=\"{{ tertiary }}\"
theme[proc_box]=\"{{ primary }}\"
theme[div_line]=\"{{ outline_variant }}\"
theme[temp_start]=\"{{ tertiary }}\"
theme[temp_mid]=\"{{ secondary }}\"
theme[temp_end]=\"{{ error }}\"
theme[cpu_start]=\"{{ primary_60 }}\"
theme[cpu_mid]=\"{{ primary }}\"
theme[cpu_end]=\"{{ secondary }}\"
theme[free_start]=\"{{ tertiary_60 }}\"
theme[free_mid]=\"{{ tertiary }}\"
theme[free_end]=\"{{ primary }}\"
theme[cached_start]=\"{{ secondary_60 }}\"
theme[cached_mid]=\"{{ secondary }}\"
theme[cached_end]=\"{{ primary }}\"
theme[available_start]=\"{{ primary_60 }}\"
theme[available_mid]=\"{{ primary }}\"
theme[available_end]=\"{{ tertiary }}\"
theme[used_start]=\"{{ secondary_60 }}\"
theme[used_mid]=\"{{ secondary }}\"
theme[used_end]=\"{{ error }}\"
theme[download_start]=\"{{ tertiary_60 }}\"
theme[download_mid]=\"{{ tertiary }}\"
theme[download_end]=\"{{ primary }}\"
theme[upload_start]=\"{{ secondary_60 }}\"
theme[upload_mid]=\"{{ secondary }}\"
theme[upload_end]=\"{{ primary }}\"
theme[process_start]=\"{{ primary_60 }}\"
theme[process_mid]=\"{{ primary }}\"
theme[process_end]=\"{{ secondary }}\"
";

const HYPRLOCK_TEMPLATE: &str = "\
# Generated by JML Shell from your wallpaper palette.
# Edit the template in ~/.config/jml-shell/templates/ instead.
# Source this file from hyprlock.conf and use the variables.

$jml_primary = {{ primary | rgb }}
$jml_on_primary = {{ on_primary | rgb }}
$jml_secondary = {{ secondary | rgb }}
$jml_on_secondary = {{ on_secondary | rgb }}
$jml_tertiary = {{ tertiary | rgb }}
$jml_error = {{ error | rgb }}
$jml_background = {{ role_background | rgb }}
$jml_on_background = {{ on_background | rgb }}
$jml_surface = {{ role_surface | rgb }}
$jml_outline = {{ outline | rgb }}
";

/// Every template seeded into the templates folder: the two
/// active defaults plus the optional ready-made ones.
const SEEDED_TEMPLATES: &[(&str, &str)] = &[
    ("kitty-colors.conf", KITTY_TEMPLATE),
    ("starship.toml", STARSHIP_TEMPLATE),
    ("hypr-colors.lua", HYPR_TEMPLATE),
    ("gtk4.css", GTK4_TEMPLATE),
    ("btop.theme", BTOP_TEMPLATE),
    ("hyprlock-colors.conf", HYPRLOCK_TEMPLATE),
];

/// Write any missing seeded template into `dir`. A file that
/// already exists is the user's, edited or not, and is never
/// overwritten.
fn seed_templates(dir: &std::path::Path) {
    for (name, body) in SEEDED_TEMPLATES {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(&path, body);
        }
    }
}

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

/// First run: lay down the base configuration with the kitty
/// and starship entries active, seed their templates, then
/// render once with the current theme. An untouched copy of
/// the old instructions-only base is upgraded in place; a
/// configuration the user edited is never touched. Template
/// files are only written when missing, so edits to them
/// survive.
pub(crate) fn start() {
    let cfg = config_path();
    let _ = std::fs::create_dir_all(templates_dir());
    match std::fs::read_to_string(&cfg) {
        Err(_) => {
            let _ = std::fs::write(&cfg, BASE_CONFIG);
        }
        Ok(text) if text == OLD_BASE_CONFIG => {
            let _ = std::fs::write(&cfg, BASE_CONFIG);
        }
        Ok(_) => {}
    }
    seed_templates(&templates_dir());
    // Upgrade an untouched copy of the first seeded kitty
    // template; an edited one never matches and stays.
    let kitty_template = templates_dir().join("kitty-colors.conf");
    if let Ok(text) = std::fs::read_to_string(&kitty_template) {
        if text == OLD_KITTY_TEMPLATE {
            let _ = std::fs::write(&kitty_template, KITTY_TEMPLATE);
        }
    }
    ensure_kitty_include();
    apply();
}

/// Make sure kitty actually reads the generated colors.
/// A kitty.conf kept from before JML Shell (matugen's
/// themes/Colors.conf, kitty's own current-theme.conf)
/// never includes colors.conf, so the palette renders
/// into a file nothing reads. Known theme includes are
/// swapped for ours; otherwise ours is appended. The
/// original is backed up once beside it.
fn ensure_kitty_include() {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = PathBuf::from(format!("{home}/.config/kitty/kitty.conf"));
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    if text.lines().any(|l| l.trim() == "include colors.conf") {
        return;
    }
    let backup = path.with_extension("conf.jml-bak");
    if !backup.exists() {
        let _ = std::fs::write(&backup, &text);
    }
    let mut out = String::new();
    let mut swapped = false;
    for line in text.lines() {
        let t = line.trim();
        if t == "include themes/Colors.conf" || t == "include current-theme.conf" {
            if !swapped {
                out.push_str("include colors.conf\n");
                swapped = true;
            }
            continue;
        }
        if t == "# BEGIN_KITTY_THEME" || t == "# END_KITTY_THEME" {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if !swapped {
        out.push_str("\n# JML Shell color scheme\ninclude colors.conf\n");
    }
    let _ = std::fs::write(&path, out);
}

/// Every template token for a theme, by name. Insertion
/// order is the compatibility rule: roles first, then the
/// shell's own surface names overwrite the two collisions
/// (background, surface) with exactly the values they have
/// always rendered, while the Material roles stay reachable
/// as role_background and role_surface.
fn colors(t: &crate::theme::Theme) -> HashMap<String, crate::theme::Rgb> {
    let mut m: HashMap<String, crate::theme::Rgb> = HashMap::new();
    for (name, value) in t.roles.entries() {
        m.insert(name.to_string(), value);
    }
    m.insert("role_background".to_string(), t.roles.background);
    m.insert("role_surface".to_string(), t.roles.surface);
    for (palette, tones) in t.palettes.entries() {
        for (i, value) in tones.iter().enumerate() {
            m.insert(format!("{palette}_{}", i * 10), *value);
        }
    }
    for (name, value) in [
        ("seed_primary", t.seeds[0]),
        ("seed_secondary", t.seeds[1]),
        ("seed_tertiary", t.seeds[2]),
    ] {
        m.insert(name.to_string(), value);
    }
    for (i, value) in t.candidates.iter().take(8).enumerate() {
        m.insert(format!("candidate{i}"), *value);
    }
    // The eleven original placeholders, values unchanged.
    m.insert("background".to_string(), t.panel_bg);
    m.insert("surface".to_string(), t.panel_surface);
    m.insert("raised".to_string(), t.panel_raised);
    m.insert("sunken".to_string(), t.sunken);
    m.insert("foreground".to_string(), t.text);
    m.insert("muted".to_string(), t.text_muted);
    m.insert("accent".to_string(), t.seed);
    m.insert("active".to_string(), t.active);
    m.insert("on_accent".to_string(), t.on_active);
    m.insert("hover".to_string(), t.active_hover);
    m.insert("icon".to_string(), t.icon);
    // The terminal background stays neutral black or
    // white with the mode, never a palette tint: text
    // contrast in a terminal outranks cohesion.
    m.insert(
        "terminal_background".to_string(),
        if t.dark {
            crate::theme::Rgb(0, 0, 0)
        } else {
            crate::theme::Rgb(255, 255, 255)
        },
    );
    for (name, value) in ansi_palette(t) {
        if let Some(color) = crate::theme::Rgb::from_hex(&value) {
            m.insert(name.to_string(), color);
        }
    }
    m
}

/// The sixteen ANSI terminal colors, generated from the same
/// seed as the rest of the palette. The six chromatic hues keep
/// their standard anchors so red still reads as red in a
/// terminal, rotated a little toward the seed hue so the set
/// belongs to the wallpaper; chroma follows the seed, clamped
/// to a range that stays readable, and lightness flips with
/// the mode. Black, white, and their brights come from the
/// theme's own neutrals.
fn ansi_palette(t: &crate::theme::Theme) -> [(&'static str, String); 16] {
    use crate::palette::color::{oklch_to_rgb, rgb_to_oklch, Oklch};
    let seed = rgb_to_oklch(t.seed);
    let chroma = seed.c.clamp(0.09, 0.16);
    let (normal_l, bright_l) = if t.dark {
        (0.72, 0.82)
    } else {
        (0.58, 0.48)
    };
    let chromatic = |anchor: f32, lightness: f32, chroma: f32| {
        // Shortest arc from the anchor hue to the seed hue,
        // travelled only partway and capped, for harmony
        // without losing the hue's identity.
        let mut delta = (seed.h - anchor) % 360.0;
        if delta > 180.0 {
            delta -= 360.0;
        } else if delta < -180.0 {
            delta += 360.0;
        }
        let hue = anchor + (delta * 0.18).clamp(-18.0, 18.0);
        oklch_to_rgb(Oklch {
            l: lightness,
            c: chroma,
            h: hue,
        })
        .css()
    };
    // Red, green, yellow, blue, magenta, cyan anchors in
    // OKLCH hue degrees.
    let anchors = [27.0, 145.0, 100.0, 262.0, 328.0, 195.0];
    let normal: Vec<String> = anchors
        .iter()
        .map(|&h| chromatic(h, normal_l, chroma))
        .collect();
    let bright: Vec<String> = anchors
        .iter()
        .map(|&h| chromatic(h, bright_l, chroma * 0.92))
        .collect();
    let (black, white, bright_black, bright_white) = if t.dark {
        (
            t.sunken.css(),
            t.text.css(),
            t.text_muted.css(),
            t.text.css(),
        )
    } else {
        (
            t.text.css(),
            t.panel_surface.css(),
            t.text_muted.css(),
            t.panel_bg.css(),
        )
    };
    [
        ("color0", black),
        ("color1", normal[0].clone()),
        ("color2", normal[1].clone()),
        ("color3", normal[2].clone()),
        ("color4", normal[3].clone()),
        ("color5", normal[4].clone()),
        ("color6", normal[5].clone()),
        ("color7", white),
        ("color8", bright_black),
        ("color9", bright[0].clone()),
        ("color10", bright[1].clone()),
        ("color11", bright[2].clone()),
        ("color12", bright[3].clone()),
        ("color13", bright[4].clone()),
        ("color14", bright[5].clone()),
        ("color15", bright_white),
    ]
}

/// A colour mid-filter-chain: RGB plus the alpha a filter
/// may have set. Output is hex while fully opaque and
/// rgba() once translucent, unless a format filter says
/// otherwise.
#[derive(Clone, Copy)]
struct Filtered {
    color: crate::theme::Rgb,
    alpha: f32,
}

fn amount(arg: &str) -> Option<f32> {
    let value: f32 = arg.trim().parse().ok()?;
    // Above one reads as a percent, wallust style, except
    // for hue rotation which is handled by its caller.
    Some(if value > 1.0 { value / 100.0 } else { value })
}

/// Apply one filter; None for an unknown filter or a bad
/// argument, which leaves the whole placeholder untouched.
fn apply_filter(value: Filtered, filter: &str) -> Option<Result<Filtered, String>> {
    use crate::palette::color::{oklch_to_rgb, rgb_to_oklch, Oklch};
    let filter = filter.trim();
    let (name, arg) = match filter.split_once('(') {
        Some((name, rest)) => (name.trim(), Some(rest.strip_suffix(')')?)),
        None => (filter, None),
    };
    let oklch = rgb_to_oklch(value.color);
    let shifted = |l: f32, c: f32, h: f32| Filtered {
        color: oklch_to_rgb(Oklch { l, c, h }),
        alpha: value.alpha,
    };
    let out = match name {
        "alpha" => Filtered {
            alpha: amount(arg?)?.clamp(0.0, 1.0),
            ..value
        },
        "lighten" => shifted((oklch.l + amount(arg?)?).clamp(0.0, 1.0), oklch.c, oklch.h),
        "darken" => shifted((oklch.l - amount(arg?)?).clamp(0.0, 1.0), oklch.c, oklch.h),
        // saturate(-1) lands on zero chroma: fully grey.
        "saturate" => shifted(oklch.l, (oklch.c * (1.0 + amount(arg?)?)).max(0.0), oklch.h),
        "hue" | "hue_shift" => {
            let degrees: f32 = arg?.trim().parse().ok()?;
            shifted(oklch.l, oklch.c, oklch.h + degrees)
        }
        "hex" => return Some(Ok(value)),
        "rgb" => {
            let c = value.color;
            return Some(Err(format!("rgb({}, {}, {})", c.0, c.1, c.2)));
        }
        "rgba" => {
            let c = value.color;
            return Some(Err(format!(
                "rgba({}, {}, {}, {})",
                c.0,
                c.1,
                c.2,
                trim_alpha(value.alpha)
            )));
        }
        "hsl" | "hsla" => {
            let (h, sat, light) = rgb_to_hsl(value.color);
            return Some(Err(if name == "hsl" {
                format!("hsl({h:.0}, {sat:.0}%, {light:.0}%)")
            } else {
                format!(
                    "hsla({h:.0}, {sat:.0}%, {light:.0}%, {})",
                    trim_alpha(value.alpha)
                )
            }));
        }
        _ => return None,
    };
    Some(Ok(out))
}

fn trim_alpha(alpha: f32) -> String {
    let text = format!("{alpha:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn rgb_to_hsl(color: crate::theme::Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let light = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, light * 100.0);
    }
    let delta = max - min;
    let sat = if light > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let hue = if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    (hue.rem_euclid(360.0), sat * 100.0, light * 100.0)
}

/// Resolve one placeholder body (name plus filter chain).
/// None leaves the placeholder exactly as written.
fn resolve(
    body: &str,
    colors: &HashMap<String, crate::theme::Rgb>,
    dark: bool,
) -> Option<String> {
    let mut parts = body.split('|');
    let name = parts.next()?.trim();
    if name == "mode" {
        return if parts.next().is_none() {
            Some(if dark { "dark" } else { "light" }.to_string())
        } else {
            None
        };
    }
    let mut value = Filtered {
        color: *colors.get(name)?,
        alpha: 1.0,
    };
    let mut parts = parts.peekable();
    while let Some(filter) = parts.next() {
        match apply_filter(value, filter)? {
            Ok(next) => value = next,
            // A format filter ends the chain with text; any
            // filter after it makes the placeholder unknown.
            Err(text) => {
                return if parts.peek().is_none() {
                    Some(text)
                } else {
                    None
                }
            }
        }
    }
    Some(if value.alpha >= 1.0 {
        value.color.css()
    } else {
        let c = value.color;
        format!(
            "rgba({}, {}, {}, {})",
            c.0,
            c.1,
            c.2,
            trim_alpha(value.alpha)
        )
    })
}

/// Pick the dark or light side of {{#if dark}} blocks.
/// Unknown conditions and unbalanced blocks are left
/// exactly as written.
fn render_conditionals(text: &str, dark: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let Some(start) = rest.find("{{#if ") else {
            out.push_str(rest);
            return out;
        };
        let after = &rest[start + 6..];
        let Some(close) = after.find("}}") else {
            out.push_str(rest);
            return out;
        };
        let condition = after[..close].trim();
        if condition != "dark" && condition != "light" {
            out.push_str(&rest[..start + 6 + close + 2]);
            rest = &after[close + 2..];
            continue;
        }
        // Find the matching else/endif at this depth.
        let body = &after[close + 2..];
        let mut depth = 1usize;
        let mut scan = 0usize;
        let mut else_at: Option<(usize, usize)> = None;
        let mut end_at: Option<(usize, usize)> = None;
        while let Some(rel) = body[scan..].find("{{") {
            let at = scan + rel;
            let Some(tag_end) = body[at..].find("}}") else { break };
            let tag = body[at + 2..at + tag_end].trim();
            match tag {
                "#if dark" | "#if light" => depth += 1,
                "else" if depth == 1 && else_at.is_none() => {
                    else_at = Some((at, at + tag_end + 2));
                }
                "/if" => {
                    depth -= 1;
                    if depth == 0 {
                        end_at = Some((at, at + tag_end + 2));
                        break;
                    }
                }
                _ => {}
            }
            scan = at + tag_end + 2;
        }
        let Some((end_start, end_stop)) = end_at else {
            // Unbalanced: leave the rest untouched.
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..start]);
        let take_first = (condition == "dark") == dark;
        let chosen = match (take_first, else_at) {
            (true, Some((else_start, _))) => &body[..else_start],
            (true, None) => &body[..end_start],
            (false, Some((_, else_stop))) => &body[else_stop..end_start],
            (false, None) => "",
        };
        out.push_str(&render_conditionals(chosen, dark));
        rest = &body[end_stop..];
    }
}

/// Substitute the known placeholders. An unknown
/// {{ name }} or filter chain is left exactly as written,
/// so literal double braces in a target application's own
/// syntax survive the render.
fn render(
    text: &str,
    colors: &HashMap<String, crate::theme::Rgb>,
    dark: bool,
) -> String {
    let text = render_conditionals(text, dark);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                match resolve(after[..end].trim(), colors, dark) {
                    Some(value) => out.push_str(&value),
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
        let theme = crate::theme::load_theme();
        let colors = colors(&theme);
        for entry in &config.templates {
            let src = templates_dir().join(&entry.template);
            let Ok(template) = std::fs::read_to_string(&src) else {
                continue;
            };
            let rendered = render(&template, &colors, theme.dark);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Rgb;

    fn theme(dark: bool) -> crate::theme::Theme {
        crate::theme::Theme {
            dark,
            font: String::new(),
            seed: Rgb(166, 214, 84),
            panel_bg: Rgb(22, 25, 28),
            panel_surface: Rgb(32, 36, 40),
            panel_raised: Rgb(42, 47, 52),
            sunken: Rgb(16, 18, 20),
            active: Rgb(166, 214, 84),
            active_hover: Rgb(180, 224, 100),
            on_active: Rgb(20, 26, 10),
            text: Rgb(232, 236, 230),
            text_muted: Rgb(150, 156, 150),
            icon: Rgb(200, 205, 200),
            secondary: Rgb(150, 190, 120),
            tertiary: Rgb(120, 170, 210),
            hover_rgba: String::new(),
            roles: crate::theme::Roles {
                secondary: Rgb(190, 81, 86),
                background: Rgb(0, 1, 5),
                surface: Rgb(0, 1, 5),
                ..crate::theme::Roles::default()
            },
            seeds: [Rgb(41, 105, 167), Rgb(190, 81, 86), Rgb(63, 126, 189)],
            seed_from_wallpaper: [true, true, false],
            candidates: vec![Rgb(41, 105, 167), Rgb(190, 81, 86)],
            palettes: crate::theme::Palettes::default(),
        }
    }

    #[test]
    fn ansi_palette_is_sixteen_hex_colors() {
        for dark in [true, false] {
            let palette = ansi_palette(&theme(dark));
            assert_eq!(palette.len(), 16);
            for (i, (name, value)) in palette.iter().enumerate() {
                assert_eq!(*name, format!("color{i}"));
                assert_eq!(value.len(), 7, "{name} = {value}");
                assert!(value.starts_with('#'), "{name} = {value}");
            }
        }
    }

    #[test]
    fn ansi_red_stays_red_and_green_stays_green() {
        use crate::palette::color::rgb_to_oklch;
        let palette = ansi_palette(&theme(true));
        let hue = |hex: &str| {
            rgb_to_oklch(Rgb::from_hex(hex).expect("hex")).h
        };
        let red = hue(&palette[1].1);
        let green = hue(&palette[2].1);
        assert!((0.0..60.0).contains(&red), "red hue {red}");
        assert!((110.0..180.0).contains(&green), "green hue {green}");
    }

    #[test]
    fn default_templates_render_without_leftovers() {
        for dark in [true, false] {
            let colors = colors(&theme(dark));
            for (_, template) in SEEDED_TEMPLATES {
                let rendered = render(template, &colors, dark);
                assert!(!rendered.contains("{{"), "leftover in:\n{rendered}");
            }
        }
    }

    #[test]
    fn optional_templates_are_inactive_in_the_base_config() {
        // The ready-made templates ship seeded but with their
        // entries commented out, so nothing new is written to
        // a user's applications until they opt in.
        let config: Config = toml::from_str(BASE_CONFIG).expect("base config parses");
        let active: Vec<&str> = config
            .templates
            .iter()
            .map(|e| e.template.as_str())
            .collect();
        assert_eq!(active, ["kitty-colors.conf", "starship.toml"]);
        for name in [
            "hypr-colors.lua",
            "gtk4.css",
            "btop.theme",
            "hyprlock-colors.conf",
        ] {
            assert!(
                SEEDED_TEMPLATES.iter().any(|(n, _)| *n == name),
                "{name} seeded"
            );
        }
    }

    #[test]
    fn seeding_never_overwrites_a_user_template() {
        let dir = std::env::temp_dir().join(format!(
            "jml-seed-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("gtk4.css"), "/* mine */").expect("user file");
        seed_templates(&dir);
        assert_eq!(
            std::fs::read_to_string(dir.join("gtk4.css")).expect("read back"),
            "/* mine */"
        );
        for (name, _) in SEEDED_TEMPLATES {
            assert!(dir.join(name).exists(), "{name} seeded");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_placeholders_keep_their_values() {
        let t = theme(true);
        let colors = colors(&t);
        // background/surface are the shell panels, not the
        // Material roles of the same name.
        assert_eq!(render("{{ background }}", &colors, true), t.panel_bg.css());
        assert_eq!(render("{{ surface }}", &colors, true), t.panel_surface.css());
        assert_eq!(render("{{ accent }}", &colors, true), t.seed.css());
        assert_eq!(render("{{ role_background }}", &colors, true), "#000105");
        assert_eq!(render("{{ terminal_background }}", &colors, true), "#000000");
        let light = super::colors(&theme(false));
        assert_eq!(render("{{ terminal_background }}", &light, false), "#ffffff");
    }

    #[test]
    fn role_seed_candidate_and_ladder_tokens() {
        let colors = colors(&theme(true));
        assert_eq!(render("{{ secondary }}", &colors, true), "#be5156");
        assert_eq!(render("{{ seed_secondary }}", &colors, true), "#be5156");
        assert_eq!(render("{{ candidate1 }}", &colors, true), "#be5156");
        assert_eq!(render("{{ candidate7 }}", &colors, true), "{{ candidate7 }}");
        assert!(render("{{ secondary_40 }}", &colors, true).starts_with('#'));
        assert!(render("{{ neutral_variant_100 }}", &colors, true).starts_with('#'));
        assert_eq!(render("{{ mode }}", &colors, true), "dark");
        assert_eq!(render("{{ mode }}", &colors, false), "light");
    }

    #[test]
    fn filters_chain_and_formats() {
        let colors = colors(&theme(true));
        assert_eq!(
            render("{{ secondary | alpha(0.5) }}", &colors, true),
            "rgba(190, 81, 86, 0.5)"
        );
        assert_eq!(
            render("{{ secondary | alpha(50) | rgba }}", &colors, true),
            "rgba(190, 81, 86, 0.5)"
        );
        assert_eq!(
            render("{{ secondary | rgb }}", &colors, true),
            "rgb(190, 81, 86)"
        );
        assert!(render("{{ secondary | hsl }}", &colors, true).starts_with("hsl("));
        let grey = render("{{ secondary | saturate(-1) }}", &colors, true);
        let c = Rgb::from_hex(&grey).expect("hex");
        assert!(c.0.abs_diff(c.1) <= 1 && c.1.abs_diff(c.2) <= 1, "{grey}");
        let lighter = render("{{ secondary | lighten(0.2) }}", &colors, true);
        let darker = render("{{ secondary | darken(0.2) }}", &colors, true);
        assert_ne!(lighter, darker);
        let shifted = render("{{ secondary | hue(120) | alpha(0.25) }}", &colors, true);
        assert!(shifted.starts_with("rgba(") && shifted.ends_with("0.25)"), "{shifted}");
    }

    #[test]
    fn unknown_placeholders_and_filters_survive() {
        let colors = colors(&theme(true));
        for text in [
            "{{ nosuch }}",
            "{{ secondary | blur(2) }}",
            "{{ secondary | alpha(nope) }}",
            "{{ secondary | rgb | alpha(0.5) }}",
            "{{#if sepia}}x{{/if}}",
            "{{#if dark}}unbalanced",
        ] {
            assert_eq!(render(text, &colors, true), text, "{text}");
        }
    }

    #[test]
    fn mode_blocks_pick_a_side() {
        let colors = colors(&theme(true));
        let text = "{{#if dark}}D{{ secondary }}{{else}}L{{/if}}";
        assert_eq!(render(text, &colors, true), "D#be5156");
        assert_eq!(render(text, &colors, false), "L");
        let nested = "{{#if light}}a{{#if dark}}b{{/if}}c{{else}}d{{/if}}";
        assert_eq!(render(nested, &colors, true), "d");
        assert_eq!(render(nested, &colors, false), "ac");
    }

}
