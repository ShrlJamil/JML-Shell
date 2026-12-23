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
use crate::theme::{Rgb, Theme};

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
    }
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
}
