//! The colour styles: Material You's scheme families
//! (Tonal Spot, Vibrant, Expressive, Fidelity, Content,
//! Monochrome) expressed as hue and chroma rules over tonal
//! palettes, plus the fixed tone table that maps palettes
//! onto this shell's Theme. The tone table is the shell's
//! own: panels sit at lifted tones in dark mode so floating
//! surfaces read clearly over the wallpaper, and the active
//! colour is a light pastel with dark text in both modes,
//! matching the look the shell already ships.

use super::color::{rgb_to_oklch, TonalPalette};
use crate::theme::{Palettes, Rgb, Roles, Theme};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Style {
    TonalSpot,
    Vibrant,
    Expressive,
    Fidelity,
    Content,
    Monochrome,
}

impl Style {
    pub(crate) const ALL: [Style; 6] = [
        Style::TonalSpot,
        Style::Vibrant,
        Style::Expressive,
        Style::Fidelity,
        Style::Content,
        Style::Monochrome,
    ];

    pub(crate) fn from_id(id: &str) -> Style {
        match id {
            "vibrant" => Style::Vibrant,
            "expressive" => Style::Expressive,
            "fidelity" => Style::Fidelity,
            "content" => Style::Content,
            "monochrome" => Style::Monochrome,
            _ => Style::TonalSpot,
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Style::TonalSpot => "tonal_spot",
            Style::Vibrant => "vibrant",
            Style::Expressive => "expressive",
            Style::Fidelity => "fidelity",
            Style::Content => "content",
            Style::Monochrome => "monochrome",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Style::TonalSpot => "Tonal Spot",
            Style::Vibrant => "Vibrant",
            Style::Expressive => "Expressive",
            Style::Fidelity => "Fidelity",
            Style::Content => "Content",
            Style::Monochrome => "Monochrome",
        }
    }
}

/// The six tonal palettes a style produces from one seed.
/// `surface` is derived from the primary palette at reduced
/// chroma: this shell's panels are visibly tinted by the
/// seed rather than near-grey.
pub(crate) struct Scheme {
    pub primary: TonalPalette,
    pub secondary: TonalPalette,
    pub tertiary: TonalPalette,
    pub neutral: TonalPalette,
    pub neutral_variant: TonalPalette,
    pub surface: TonalPalette,
    pub error: TonalPalette,
}

/// The error palette is semantic, not decorative: a fixed
/// red hue (OKLCH 25, the standard error red) at a chroma
/// floor no accent style goes below, so an error never
/// reads as "the wallpaper's red secondary". A red
/// secondary keeps its own seed hue and the style's accent
/// chroma (capped well under the error floor in the muted
/// styles); error is always the hotter, more orange red.
/// Even Monochrome keeps it: dynamic colour off must not
/// grey out a destructive action.
const ERROR_HUE: f32 = 25.0;

fn error_palette(style: Style) -> TonalPalette {
    let chroma = match style {
        Style::Vibrant => 0.20,
        Style::Expressive => 0.19,
        _ => 0.17,
    };
    TonalPalette::new(ERROR_HUE, chroma)
}

/// Which accent family a seed feeds; the style's chroma
/// rule differs per family so secondary and tertiary keep
/// their identity without shouting over primary.
#[derive(Clone, Copy, PartialEq)]
enum Accent {
    Primary,
    Secondary,
    Tertiary,
}

/// The chroma a style gives one accent seed. Primary keeps
/// the exact values the shell has always shipped; the
/// secondary and tertiary rules are the same shape scaled
/// to their rank, applied to the seed's own hue (the seeds
/// are real wallpaper colours now, so no hue rotation).
/// Fidelity and Content honour the seed's own chroma.
fn accent_chroma(style: Style, accent: Accent, seed_chroma: f32) -> f32 {
    use Accent::*;
    match (style, accent) {
        (Style::TonalSpot, Primary) => 0.105,
        (Style::TonalSpot, Secondary) => 0.085,
        (Style::TonalSpot, Tertiary) => 0.095,
        (Style::Vibrant, Primary) => 0.20,
        (Style::Vibrant, Secondary) => 0.17,
        (Style::Vibrant, Tertiary) => 0.19,
        (Style::Expressive, Primary) => 0.135,
        (Style::Expressive, Secondary) => 0.125,
        (Style::Expressive, Tertiary) => 0.14,
        (Style::Fidelity, Primary) => seed_chroma,
        (Style::Fidelity, Secondary) => seed_chroma * 0.95,
        (Style::Fidelity, Tertiary) => seed_chroma,
        (Style::Content, Primary) => seed_chroma.min(0.17),
        (Style::Content, Secondary) => seed_chroma.min(0.15),
        (Style::Content, Tertiary) => seed_chroma.min(0.16),
        (Style::Monochrome, _) => 0.0,
    }
}

/// The palettes a style builds from the three seeds.
/// Primary, neutral, neutral variant and surface derive
/// from the primary seed exactly as the single-seed scheme
/// always did, so the shell's surfaces cannot shift;
/// secondary and tertiary palettes take their own seeds'
/// hues. A fallback seed (the scheme derivation recorded
/// by phase 1) simply feeds its hue back in, which lands
/// close to the old derived palette.
pub(crate) fn palettes_for(style: Style, seeds: (Rgb, Rgb, Rgb)) -> Scheme {
    let base = scheme_for(style, seeds.0);
    let accent = |seed: Rgb, kind: Accent| {
        let source = rgb_to_oklch(seed);
        TonalPalette::new(source.h, accent_chroma(style, kind, source.c))
    };
    Scheme {
        secondary: accent(seeds.1, Accent::Secondary),
        tertiary: accent(seeds.2, Accent::Tertiary),
        error: error_palette(style),
        ..base
    }
}

/// The full role set for a scheme in one mode, at the
/// standard Material tone table. Surface roles come from
/// the neutral palette at Material tones; the shell's own
/// panels keep their lifted tones in `theme_from` and do
/// not wear these yet.
pub(crate) fn roles_for(scheme: &Scheme, dark: bool) -> Roles {
    let (accent, on_accent, container, on_container) = if dark {
        (80.0, 20.0, 30.0, 90.0)
    } else {
        (40.0, 100.0, 90.0, 30.0)
    };
    let family = |palette: &TonalPalette| {
        (
            palette.at(accent),
            palette.at(on_accent),
            palette.at(container),
            palette.at(on_container),
        )
    };
    let (primary, on_primary, primary_container, on_primary_container) =
        family(&scheme.primary);
    let (secondary, on_secondary, secondary_container, on_secondary_container) =
        family(&scheme.secondary);
    let (tertiary, on_tertiary, tertiary_container, on_tertiary_container) =
        family(&scheme.tertiary);
    let (error, on_error, error_container, on_error_container) = family(&scheme.error);
    let neutral = &scheme.neutral;
    let variant = &scheme.neutral_variant;
    let (bg, on_bg, surf_variant, on_surf_variant, outline, outline_variant) = if dark {
        (6.0, 90.0, 30.0, 80.0, 60.0, 30.0)
    } else {
        (98.0, 10.0, 90.0, 30.0, 50.0, 80.0)
    };
    let (dim, bright, lowest, low, mid, high, highest) = if dark {
        (6.0, 24.0, 4.0, 10.0, 12.0, 17.0, 22.0)
    } else {
        (87.0, 98.0, 100.0, 96.0, 94.0, 92.0, 90.0)
    };
    let (inverse, inverse_on, inverse_primary) = if dark {
        (90.0, 20.0, 40.0)
    } else {
        (20.0, 95.0, 80.0)
    };
    Roles {
        primary,
        on_primary,
        primary_container,
        on_primary_container,
        secondary,
        on_secondary,
        secondary_container,
        on_secondary_container,
        tertiary,
        on_tertiary,
        tertiary_container,
        on_tertiary_container,
        error,
        on_error,
        error_container,
        on_error_container,
        background: neutral.at(bg),
        on_background: neutral.at(on_bg),
        surface: neutral.at(bg),
        on_surface: neutral.at(on_bg),
        surface_variant: variant.at(surf_variant),
        on_surface_variant: variant.at(on_surf_variant),
        surface_dim: neutral.at(dim),
        surface_bright: neutral.at(bright),
        surface_container_lowest: neutral.at(lowest),
        surface_container_low: neutral.at(low),
        surface_container: neutral.at(mid),
        surface_container_high: neutral.at(high),
        surface_container_highest: neutral.at(highest),
        outline: variant.at(outline),
        outline_variant: variant.at(outline_variant),
        inverse_surface: neutral.at(inverse),
        inverse_on_surface: neutral.at(inverse_on),
        inverse_primary: scheme.primary.at(inverse_primary),
        scrim: neutral.at(0.0),
        shadow: neutral.at(0.0),
    }
}

pub(crate) fn scheme_for(style: Style, seed: Rgb) -> Scheme {
    let source = rgb_to_oklch(seed);
    let (h, sc) = (source.h, source.c);
    let tp = TonalPalette::new;
    let (primary, secondary, tertiary, neutral, neutral_variant) = match style {
        Style::TonalSpot => (
            tp(h, 0.105),
            tp(h, 0.048),
            tp(h + 60.0, 0.068),
            tp(h, 0.013),
            tp(h, 0.023),
        ),
        Style::Vibrant => (
            tp(h, 0.20),
            tp(h, 0.15),
            tp(h + 45.0, 0.18),
            tp(h, 0.034),
            tp(h, 0.05),
        ),
        Style::Expressive => (
            tp(h, 0.135),
            tp(h + 35.0, 0.105),
            tp(h + 75.0, 0.125),
            tp(h + 12.0, 0.02),
            tp(h + 12.0, 0.032),
        ),
        Style::Fidelity => (
            tp(h, sc),
            tp(h, sc * 0.85),
            tp(h, sc),
            tp(h, (sc * 0.3).min(0.05)),
            tp(h, (sc * 0.4).min(0.065)),
        ),
        Style::Content => (
            tp(h, sc.min(0.17)),
            tp(h, sc.min(0.13)),
            tp(h, sc.min(0.15)),
            tp(h, 0.02),
            tp(h, 0.032),
        ),
        Style::Monochrome => (
            tp(h, 0.0),
            tp(h, 0.0),
            tp(h, 0.0),
            tp(h, 0.0),
            tp(h, 0.0),
        ),
    };
    Scheme {
        primary,
        secondary,
        tertiary,
        neutral,
        neutral_variant,
        surface: primary.with_chroma(0.7),
        error: error_palette(style),
    }
}

pub(crate) fn ladder(palette: TonalPalette) -> [Rgb; 11] {
    let mut tones = [Rgb(0, 0, 0); 11];
    for (i, tone) in tones.iter_mut().enumerate() {
        *tone = palette.at(i as f32 * 10.0);
    }
    tones
}

/// Map a scheme onto the shell's Theme at the fixed tones
/// the shell's surfaces are designed around.
pub(crate) fn theme_from(scheme: &Scheme, dark: bool, font: String, seed: Rgb) -> Theme {
    let surface = &scheme.surface;
    let primary = &scheme.primary;
    let variant = &scheme.neutral_variant;
    let text_palette = TonalPalette::new(variant.h, variant.c.min(0.025));
    let muted_palette = TonalPalette::new(variant.h, variant.c.min(0.03));
    let (panel_bg, panel_surface, panel_raised, sunken, text_tone, muted_tone, icon) = if dark {
        (36.0, 41.0, 46.0, 29.0, 94.0, 68.0, primary.with_chroma(0.7).at(88.0))
    } else {
        (93.0, 96.0, 99.0, 88.0, 12.0, 40.0, primary.at(34.0))
    };
    Theme {
        dark,
        font,
        seed,
        panel_bg: surface.at(panel_bg),
        panel_surface: surface.at(panel_surface),
        panel_raised: surface.at(panel_raised),
        sunken: surface.at(sunken),
        active: primary.at(80.0),
        active_hover: primary.at(74.0),
        on_active: primary.at(14.0),
        text: text_palette.at(text_tone),
        text_muted: muted_palette.at(muted_tone),
        icon,
        secondary: scheme.secondary.at(if dark { 85.0 } else { 45.0 }),
        tertiary: scheme.tertiary.at(if dark { 85.0 } else { 45.0 }),
        hover_rgba: if dark {
            "rgba(255,255,255,0.05)".to_string()
        } else {
            "rgba(0,0,0,0.05)".to_string()
        },
        roles: roles_for(scheme, dark),
        seeds: [seed, seed, seed],
        seed_from_wallpaper: [true, false, false],
        candidates: Vec::new(),
        palettes: Palettes {
            primary: ladder(scheme.primary),
            secondary: ladder(scheme.secondary),
            tertiary: ladder(scheme.tertiary),
            neutral: ladder(scheme.neutral),
            neutral_variant: ladder(scheme.neutral_variant),
            error: ladder(scheme.error),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::color::rgb_to_oklch;

    #[test]
    fn monochrome_theme_is_grey() {
        let scheme = scheme_for(Style::Monochrome, Rgb(200, 90, 40));
        let theme = theme_from(&scheme, true, "Inter".to_string(), Rgb(200, 90, 40));
        for color in [theme.panel_bg, theme.active, theme.text] {
            assert!(
                color.0 == color.1 && color.1 == color.2,
                "not grey: {color:?}"
            );
        }
    }

    #[test]
    fn dark_panels_are_darker_than_light_panels() {
        let scheme = scheme_for(Style::TonalSpot, Rgb(246, 142, 102));
        let dark = theme_from(&scheme, true, "Inter".to_string(), Rgb(246, 142, 102));
        let light = theme_from(&scheme, false, "Inter".to_string(), Rgb(246, 142, 102));
        assert!(rgb_to_oklch(dark.panel_bg).l < rgb_to_oklch(light.panel_bg).l);
        assert!(rgb_to_oklch(dark.text).l > rgb_to_oklch(light.text).l);
    }

    #[test]
    fn style_ids_roundtrip() {
        for style in Style::ALL {
            assert_eq!(Style::from_id(style.id()), style);
        }
    }
    fn luminance(color: Rgb) -> f32 {
        let channel = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(color.0) + 0.7152 * channel(color.1) + 0.0722 * channel(color.2)
    }

    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let (hi, lo) = (luminance(a).max(luminance(b)), luminance(a).min(luminance(b)));
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn on_roles_contrast_in_both_modes() {
        // The blue primary + red secondary of the active
        // wallpaper, a green/purple/orange set, and a
        // monochrome fallback set, across every style.
        let seed_sets = [
            (Rgb(0x29, 0x69, 0xa7), Rgb(0xbe, 0x51, 0x56), Rgb(0x3f, 0x7e, 0xbd)),
            (Rgb(0x59, 0x80, 0x4b), Rgb(0x83, 0x4f, 0x91), Rgb(0xbd, 0x6b, 0x4c)),
            (Rgb(0x36, 0x38, 0x56), Rgb(0x75, 0x78, 0x95), Rgb(0x74, 0x77, 0x99)),
        ];
        for style in Style::ALL {
            for seeds in seed_sets {
                let scheme = palettes_for(style, seeds);
                for dark in [true, false] {
                    let r = roles_for(&scheme, dark);
                    for (name, fg, bg) in [
                        ("on_primary", r.on_primary, r.primary),
                        ("on_primary_container", r.on_primary_container, r.primary_container),
                        ("on_secondary", r.on_secondary, r.secondary),
                        ("on_secondary_container", r.on_secondary_container, r.secondary_container),
                        ("on_tertiary", r.on_tertiary, r.tertiary),
                        ("on_tertiary_container", r.on_tertiary_container, r.tertiary_container),
                        ("on_error", r.on_error, r.error),
                        ("on_error_container", r.on_error_container, r.error_container),
                        ("on_background", r.on_background, r.background),
                        ("on_surface", r.on_surface, r.surface),
                        ("on_surface_variant", r.on_surface_variant, r.surface_variant),
                        ("inverse_on_surface", r.inverse_on_surface, r.inverse_surface),
                    ] {
                        assert!(
                            contrast(fg, bg) >= 4.5,
                            "{style:?} dark={dark} {name} contrast {:.2}",
                            contrast(fg, bg)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn error_stays_distinct_from_a_red_secondary() {
        let seeds = (Rgb(0x29, 0x69, 0xa7), Rgb(0xbe, 0x51, 0x56), Rgb(0x3f, 0x7e, 0xbd));
        for style in Style::ALL {
            let scheme = palettes_for(style, seeds);
            assert!((scheme.error.h - ERROR_HUE).abs() < 0.01);
            assert!(scheme.error.c >= 0.17, "{style:?} error chroma {}", scheme.error.c);
            assert!(
                scheme.error.c > scheme.secondary.c,
                "{style:?} error must run hotter than the red secondary"
            );
            // The secondary keeps the wallpaper red's hue.
            let seed_h = rgb_to_oklch(seeds.1).h;
            assert!((scheme.secondary.h - seed_h).abs() < 0.01);
        }
    }

    #[test]
    fn styles_shape_secondary_and_tertiary_chroma() {
        let seeds = (Rgb(0x29, 0x69, 0xa7), Rgb(0xbe, 0x51, 0x56), Rgb(0x3f, 0x7e, 0xbd));
        let tonal = palettes_for(Style::TonalSpot, seeds);
        let vibrant = palettes_for(Style::Vibrant, seeds);
        assert!(vibrant.secondary.c > tonal.secondary.c);
        assert!(vibrant.tertiary.c > tonal.tertiary.c);
        let mono = palettes_for(Style::Monochrome, seeds);
        assert_eq!(mono.secondary.c, 0.0);
        assert_eq!(mono.tertiary.c, 0.0);
        assert!(mono.error.c >= 0.17, "error survives monochrome");
        // Primary and surface derivation never move.
        let base = scheme_for(Style::TonalSpot, seeds.0);
        assert_eq!(tonal.primary.h, base.primary.h);
        assert_eq!(tonal.primary.c, base.primary.c);
        assert_eq!(tonal.surface.c, base.surface.c);
        assert_eq!(tonal.neutral.c, base.neutral.c);
    }
}
