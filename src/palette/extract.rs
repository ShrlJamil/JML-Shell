//! Seed colour extraction: reduce an image to a small set of
//! candidate colours worth building a theme from. Pixels are
//! binned into a coarse histogram, each bin is scored by how
//! much of the image it covers and how colourful it is, and
//! the winners are thinned out so no two candidates sit on
//! top of each other in hue and lightness.

use super::color::{rgb_to_oklch, Oklch};
use crate::theme::Rgb;
use std::collections::HashMap;

/// How many candidate colours the Settings palette row shows
/// at most, and so how many extraction bothers to return.
pub(crate) const MAX_CANDIDATES: usize = 8;

struct Bin {
    color: Rgb,
    oklch: Oklch,
    pop: f32,
    score: f32,
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs().rem_euclid(360.0);
    d.min(360.0 - d)
}

pub(crate) fn extract_candidates(pixels: &[(u8, u8, u8)]) -> Vec<Rgb> {
    if pixels.is_empty() {
        return Vec::new();
    }
    // 4 bits per channel: 4096 bins, each holding a pixel
    // count and channel sums for its centroid.
    let mut bins: HashMap<u16, (u64, u64, u64, u64)> = HashMap::new();
    for &(r, g, b) in pixels {
        let key = ((r as u16 >> 4) << 8) | ((g as u16 >> 4) << 4) | (b as u16 >> 4);
        let entry = bins.entry(key).or_default();
        entry.0 += 1;
        entry.1 += r as u64;
        entry.2 += g as u64;
        entry.3 += b as u64;
    }
    let total = pixels.len() as f32;
    // The bin centroids in OKLab, weighted by population:
    // the points the clustering runs over.
    let mut points: Vec<((f32, f32, f32), f32)> = bins
        .values()
        .map(|&(n, sr, sg, sb)| {
            let color = Rgb((sr / n) as u8, (sg / n) as u8, (sb / n) as u8);
            (super::color::rgb_to_oklab(color), n as f32 / total)
        })
        .filter(|(_, pop)| *pop >= 0.001)
        .collect();
    if points.is_empty() {
        return Vec::new();
    }
    points.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    // Weighted k-means in OKLab, the way Material You's
    // quantiser reduces a photo: a dozen centres settle on
    // the image's real colour masses, gradients included,
    // because every bin votes for its nearest centre with
    // its full population. Seeding is deterministic: the
    // most populous colourful bin first, then repeatedly
    // the bin farthest from the centres chosen so far.
    const K: usize = 12;
    let dist2 = |a: (f32, f32, f32), b: (f32, f32, f32)| {
        (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)
    };
    let chroma = |p: (f32, f32, f32)| (p.1 * p.1 + p.2 * p.2).sqrt();
    let mut centers: Vec<(f32, f32, f32)> = Vec::new();
    let first = points
        .iter()
        .max_by(|a, b| {
            (a.1 * (chroma(a.0) + 0.02))
                .partial_cmp(&(b.1 * (chroma(b.0) + 0.02)))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(lab, _)| *lab)
        .unwrap();
    centers.push(first);
    while centers.len() < K {
        let mut best: Option<((f32, f32, f32), f32)> = None;
        for (lab, pop) in &points {
            if *pop < 0.003 {
                continue;
            }
            let d = centers.iter().map(|c| dist2(*lab, *c)).fold(f32::MAX, f32::min);
            if d > 0.0 && best.map(|(_, bd)| d > bd).unwrap_or(true) {
                best = Some((*lab, d));
            }
        }
        match best {
            Some((lab, _)) => centers.push(lab),
            None => break,
        }
    }
    let mut masses = vec![0.0f32; centers.len()];
    for _ in 0..12 {
        let mut sums = vec![(0.0f64, 0.0f64, 0.0f64, 0.0f64); centers.len()];
        for (lab, pop) in &points {
            let nearest = centers
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    dist2(*lab, **a)
                        .partial_cmp(&dist2(*lab, **b))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i)
                .unwrap_or(0);
            let sum = &mut sums[nearest];
            sum.0 += lab.0 as f64 * *pop as f64;
            sum.1 += lab.1 as f64 * *pop as f64;
            sum.2 += lab.2 as f64 * *pop as f64;
            sum.3 += *pop as f64;
        }
        for (i, sum) in sums.iter().enumerate() {
            masses[i] = sum.3 as f32;
            if sum.3 > 0.0 {
                centers[i] = (
                    (sum.0 / sum.3) as f32,
                    (sum.1 / sum.3) as f32,
                    (sum.2 / sum.3) as f32,
                );
            }
        }
    }
    let mut scored: Vec<Bin> = centers
        .iter()
        .zip(masses.iter())
        .filter(|(_, mass)| **mass >= 0.004)
        .map(|(lab, mass)| {
            let color = super::color::oklab_to_rgb(lab.0, lab.1, lab.2);
            Bin {
                color,
                oklch: rgb_to_oklch(color),
                pop: *mass,
                score: 0.0,
            }
        })
        .collect();
    if scored.is_empty() {
        // Everything landed in one tiny centre; report the
        // single most populous bin instead of nothing.
        let (lab, _) = points[0];
        return vec![super::color::oklab_to_rgb(lab.0, lab.1, lab.2)];
    }
    // A good seed is a colour that is both present and
    // colourful, at a usable lightness. The score multiplies
    // the three so a huge dull mass (a night sky, a wall of
    // shadow) cannot outvote a smaller vivid colour the way
    // it would on population alone.
    for bin in &mut scored {
        let chroma_factor = (bin.oklch.c / 0.25).clamp(0.0, 1.0).powf(1.5) * 0.98 + 0.02;
        let tone_factor = (-((bin.oklch.l - 0.55) / 0.38).powi(2)).exp();
        bin.score = bin.pop.sqrt() * chroma_factor * tone_factor;
    }
    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let populous: Vec<&Bin> = scored
        .iter()
        .filter(|bin| bin.pop >= 0.005 && (0.10..=0.94).contains(&bin.oklch.l))
        .collect();
    let pool: Vec<&Bin> = if populous.len() >= 2 {
        populous
    } else {
        scored.iter().collect()
    };
    let mut accepted: Vec<&Bin> = Vec::new();
    for candidate in pool {
        let too_close = accepted.iter().any(|other| {
            hue_distance(other.oklch.h, candidate.oklch.h) < 14.0
                && (other.oklch.l - candidate.oklch.l).abs() < 0.13
        });
        if !too_close {
            accepted.push(candidate);
            if accepted.len() >= MAX_CANDIDATES {
                break;
            }
        }
    }
    accepted.iter().map(|bin| bin.color).collect()
}

/// Decode an image file small and extract its candidates.
/// Runs on whatever thread calls it; generation calls this
/// from a blocking worker.
pub(crate) fn candidates_from_file(path: &std::path::Path) -> Vec<Rgb> {
    let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 160, 160, true) else {
        return Vec::new();
    };
    let (width, height) = (pixbuf.width() as usize, pixbuf.height() as usize);
    let stride = pixbuf.rowstride() as usize;
    let channels = pixbuf.n_channels() as usize;
    let has_alpha = pixbuf.has_alpha();
    let bytes = unsafe { pixbuf.pixels() };
    let mut pixels = Vec::with_capacity(width * height / 4);
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let offset = y * stride + x * channels;
            if has_alpha && bytes[offset + 3] < 125 {
                continue;
            }
            pixels.push((bytes[offset], bytes[offset + 1], bytes[offset + 2]));
        }
    }
    extract_candidates(&pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominant_colour_wins() {
        let mut pixels = Vec::new();
        for _ in 0..600 {
            pixels.push((40, 80, 200));
        }
        for _ in 0..300 {
            pixels.push((60, 170, 90));
        }
        for _ in 0..100 {
            pixels.push((210, 60, 50));
        }
        let candidates = extract_candidates(&pixels);
        assert!(!candidates.is_empty());
        let first = candidates[0];
        assert!(first.2 > 150 && first.0 < 90, "first candidate {first:?}");
        assert!(candidates.len() <= MAX_CANDIDATES);
    }

    #[test]
    fn vivid_minority_beats_dull_mass() {
        // A night-sky photograph: most of the frame is dull
        // dark blue, the sunset band is the colour anyone
        // would theme from.
        let mut pixels = Vec::new();
        for _ in 0..550 {
            pixels.push((20, 25, 42));
        }
        for _ in 0..250 {
            pixels.push((100, 105, 121));
        }
        for _ in 0..200 {
            pixels.push((214, 118, 74));
        }
        let candidates = extract_candidates(&pixels);
        let first = candidates[0];
        assert!(
            first.0 > 150 && first.2 < 120,
            "seed should be the sunset colour, got {first:?} from {candidates:?}"
        );
    }

    #[test]
    fn greyscale_image_still_yields_candidates() {
        let mut pixels = Vec::new();
        for _ in 0..500 {
            pixels.push((90, 90, 90));
        }
        for _ in 0..500 {
            pixels.push((170, 170, 170));
        }
        let candidates = extract_candidates(&pixels);
        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|c| c.0 == c.1 && c.1 == c.2));
    }
}
