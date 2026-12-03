//! OKLab and OKLCH colour math for the palette generator:
//! conversions to and from sRGB, gamut mapping, and tonal
//! palettes (one hue and chroma swept across lightness tones).
//! OKLCH is the working space because its lightness tracks
//! perceived lightness closely enough that a fixed tone table
//! produces even-looking themes for any seed colour, and the
//! conversions are a handful of matrix multiplies.

use crate::theme::Rgb;

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn srgb_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r = srgb_to_linear(r);
    let g = srgb_to_linear(g);
    let b = srgb_to_linear(b);
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    (
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    )
}

fn oklab_to_linear(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (l, m, s) = (l_.powi(3), m_.powi(3), s_.powi(3));
    (
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    )
}

/// A colour in OKLCH: lightness 0..1 (the Material "tone" is
/// this times 100), chroma roughly 0..0.37, hue in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Oklch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

/// sRGB to OKLab, for code that needs to average colours
/// (averaging in OKLab stays perceptually sane).
pub(crate) fn rgb_to_oklab(color: Rgb) -> (f32, f32, f32) {
    srgb_to_oklab(
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    )
}

/// OKLab to sRGB, clamping channels. For cluster centroids,
/// which sit inside the gamut by construction.
pub(crate) fn oklab_to_rgb(l: f32, a: f32, b: f32) -> Rgb {
    let (r, g, bl) = oklab_to_linear(l, a, b);
    Rgb::from_unit(linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(bl))
}

pub(crate) fn rgb_to_oklch(color: Rgb) -> Oklch {
    let (l, a, b) = srgb_to_oklab(
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    );
    let chroma = (a * a + b * b).sqrt();
    let hue = if chroma < 1e-6 {
        0.0
    } else {
        b.atan2(a).to_degrees().rem_euclid(360.0)
    };
    Oklch {
        l,
        c: chroma,
        h: hue,
    }
}

fn in_gamut(l: f32, a: f32, b: f32) -> bool {
    let (r, g, bl) = oklab_to_linear(l, a, b);
    [r, g, bl]
        .iter()
        .all(|v| (-0.0001..=1.0001).contains(v))
}

/// OKLCH to sRGB, gamut-mapped by reducing chroma at a fixed
/// lightness and hue until the colour fits, so a tonal palette
/// never clips a channel into a different hue.
pub(crate) fn oklch_to_rgb(color: Oklch) -> Rgb {
    let hr = color.h.to_radians();
    let (sin, cos) = hr.sin_cos();
    let mut chroma = color.c.max(0.0);
    if !in_gamut(color.l, chroma * cos, chroma * sin) {
        let (mut lo, mut hi) = (0.0f32, chroma);
        for _ in 0..20 {
            let mid = (lo + hi) / 2.0;
            if in_gamut(color.l, mid * cos, mid * sin) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        chroma = lo;
    }
    let (r, g, b) = oklab_to_linear(color.l, chroma * cos, chroma * sin);
    Rgb::from_unit(linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b))
}

/// One hue and chroma swept across tones, the building block
/// every scheme palette is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TonalPalette {
    pub h: f32,
    pub c: f32,
}

impl TonalPalette {
    pub(crate) fn new(h: f32, c: f32) -> TonalPalette {
        TonalPalette {
            h: h.rem_euclid(360.0),
            c,
        }
    }

    /// The palette's colour at a Material tone (0..100).
    pub(crate) fn at(self, tone: f32) -> Rgb {
        oklch_to_rgb(Oklch {
            l: (tone / 100.0).clamp(0.0, 1.0),
            c: self.c,
            h: self.h,
        })
    }

    pub(crate) fn with_chroma(self, scale: f32) -> TonalPalette {
        TonalPalette {
            h: self.h,
            c: self.c * scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_is_stable() {
        for color in [
            Rgb(246, 142, 102),
            Rgb(24, 25, 23),
            Rgb(97, 140, 242),
            Rgb(255, 255, 255),
            Rgb(0, 0, 0),
            Rgb(180, 40, 90),
        ] {
            let back = oklch_to_rgb(rgb_to_oklch(color));
            assert!(
                (back.0 as i32 - color.0 as i32).abs() <= 2
                    && (back.1 as i32 - color.1 as i32).abs() <= 2
                    && (back.2 as i32 - color.2 as i32).abs() <= 2,
                "roundtrip drifted: {color:?} -> {back:?}"
            );
        }
    }

    #[test]
    fn known_hues() {
        let red = rgb_to_oklch(Rgb(255, 0, 0));
        assert!((red.h - 29.0).abs() < 3.0, "red hue {}", red.h);
        let white = rgb_to_oklch(Rgb(255, 255, 255));
        assert!(white.l > 0.99 && white.c < 0.01);
    }

    #[test]
    fn tonal_palette_is_monotonic() {
        let palette = TonalPalette::new(260.0, 0.12);
        let mut last = -1.0f32;
        for tone in (0..=100).step_by(10) {
            let l = rgb_to_oklch(palette.at(tone as f32)).l;
            assert!(l >= last, "tone {tone} went backwards");
            last = l;
        }
    }
}
