//! Seed colour extraction: reduce an image to a small set of
//! candidate colours worth building a theme from. Pixels are
//! binned into a coarse histogram, each bin is scored by how
//! much of the image it covers and how colourful it is, and
//! the winners are thinned out so no two candidates sit on
//! top of each other in hue and lightness.

use super::color::{rgb_to_oklch, Oklch};
use crate::theme::Rgb;
// BTreeMap, not HashMap: iteration order must be identical
// in every process, or float sum order and tie outcomes
// drift and the same wallpaper regenerates a different seed.
use std::collections::BTreeMap;

/// How many candidate colours the Settings palette row shows
/// at most, and so how many extraction bothers to return.
pub(crate) const MAX_CANDIDATES: usize = 8;

/// Detailed candidates kept for multi-seed selection. The
/// palette row still shows at most MAX_CANDIDATES; seed
/// selection looks deeper so a vivid minority colour that
/// ranks below the row's cut can still become secondary.
const MAX_DETAILED_CANDIDATES: usize = 16;

/// A candidate colour with the evidence behind it: how much
/// of the image it covers and the extraction score that
/// ranked it. Multi-seed selection needs both, the palette
/// row only needs the colour.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    pub color: Rgb,
    pub pop: f32,
    pub score: f32,
}

struct Bin {
    color: Rgb,
    oklch: Oklch,
    pop: f32,
    score: f32,
    /// From the vivid-minority scan rather than a k-means
    /// centre; exempt from the population floor below,
    /// which exists to thin dull masses, not accents.
    vivid: bool,
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs().rem_euclid(360.0);
    d.min(360.0 - d)
}

pub(crate) fn extract_candidates(pixels: &[(u8, u8, u8)]) -> Vec<Rgb> {
    extract_detailed(pixels)
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|candidate| candidate.color)
        .collect()
}

pub(crate) fn extract_detailed(pixels: &[(u8, u8, u8)]) -> Vec<Candidate> {
    if pixels.is_empty() {
        return Vec::new();
    }
    // 4 bits per channel: 4096 bins, each holding a pixel
    // count and channel sums for its centroid.
    let mut bins: BTreeMap<u16, (u64, u64, u64, u64)> = BTreeMap::new();
    for &(r, g, b) in pixels {
        let key = ((r as u16 >> 4) << 8) | ((g as u16 >> 4) << 4) | (b as u16 >> 4);
        let entry = bins.entry(key).or_default();
        entry.0 += 1;
        entry.1 += r as u64;
        entry.2 += g as u64;
        entry.3 += b as u64;
    }
    let total = pixels.len() as f32;
    // Every histogram bin as a colour with its population,
    // kept for the vivid-minority scan below: k-means
    // centres settle on colour masses and can swallow a
    // small saturated accent (red flowers under a blue sky)
    // into a neighbouring dull centre.
    let bin_colors: Vec<(Rgb, f32)> = bins
        .values()
        .map(|&(n, sr, sg, sb)| {
            (
                Rgb((sr / n) as u8, (sg / n) as u8, (sb / n) as u8),
                n as f32 / total,
            )
        })
        .collect();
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
    points.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.0.partial_cmp(&b.0.0).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.0.1.partial_cmp(&b.0.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.0.2.partial_cmp(&b.0.2).unwrap_or(std::cmp::Ordering::Equal))
    });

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
                vivid: false,
            }
        })
        .collect();
    if scored.is_empty() {
        // Everything landed in one tiny centre; report the
        // single most populous bin instead of nothing.
        let (lab, pop) = points[0];
        return vec![Candidate {
            color: super::color::oklab_to_rgb(lab.0, lab.1, lab.2),
            pop,
            score: 0.0,
        }];
    }
    // Vivid-minority candidates: saturated histogram bins
    // grouped into hue sectors, each sector's weighted
    // centroid offered as a candidate beside the k-means
    // centres. A sector only counts when its bins together
    // cover a real patch of the image, so a few stray
    // saturated pixels (a logo, compression noise) cannot
    // become a seed, and a sector already represented by a
    // centre is skipped.
    const VIVID_BIN_CHROMA: f32 = 0.10;
    const VIVID_SECTOR_MIN_POP: f32 = 0.0015;
    const VIVID_SECTOR_DEGREES: f32 = 15.0;
    let mut sectors: BTreeMap<i32, (f64, f64, f64, f64)> = BTreeMap::new();
    for (color, pop) in &bin_colors {
        let oklch = rgb_to_oklch(*color);
        if oklch.c < VIVID_BIN_CHROMA || !(0.15..=0.90).contains(&oklch.l) {
            continue;
        }
        let sector = (oklch.h / VIVID_SECTOR_DEGREES).floor() as i32;
        let lab = super::color::rgb_to_oklab(*color);
        let entry = sectors.entry(sector).or_default();
        entry.0 += lab.0 as f64 * *pop as f64;
        entry.1 += lab.1 as f64 * *pop as f64;
        entry.2 += lab.2 as f64 * *pop as f64;
        entry.3 += *pop as f64;
    }
    for (_, (sl, sa, sb, pop)) in sectors {
        if pop < VIVID_SECTOR_MIN_POP as f64 {
            continue;
        }
        let color = super::color::oklab_to_rgb(
            (sl / pop) as f32,
            (sa / pop) as f32,
            (sb / pop) as f32,
        );
        let oklch = rgb_to_oklch(color);
        // A dull centre in the same hue direction does not
        // represent a vivid sector: the centre that swallowed
        // the accent is exactly that, same hue, a fraction of
        // the chroma.
        let represented = scored.iter().any(|bin| {
            hue_distance(bin.oklch.h, oklch.h) < 14.0
                && (bin.oklch.l - oklch.l).abs() < 0.13
                && bin.oklch.c >= oklch.c * 0.65
        });
        if !represented {
            scored.push(Bin {
                color,
                oklch,
                pop: pop as f32,
                score: 0.0,
                vivid: true,
            });
        }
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
            .then_with(|| (a.color.0, a.color.1, a.color.2).cmp(&(b.color.0, b.color.1, b.color.2)))
    });
    let populous: Vec<&Bin> = scored
        .iter()
        .filter(|bin| (bin.pop >= 0.005 || bin.vivid) && (0.10..=0.94).contains(&bin.oklch.l))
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
            if accepted.len() >= MAX_DETAILED_CANDIDATES {
                break;
            }
        }
    }
    accepted
        .iter()
        .map(|bin| Candidate {
            color: bin.color,
            pop: bin.pop,
            score: bin.score,
        })
        .collect()
}

/// Decode an image file small and extract its candidates.
/// Runs on whatever thread calls it; generation calls this
/// from a blocking worker.
pub(crate) fn candidates_from_file(path: &std::path::Path) -> Vec<Rgb> {
    detailed_from_file(path)
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|candidate| candidate.color)
        .collect()
}

pub(crate) fn detailed_from_file(path: &std::path::Path) -> Vec<Candidate> {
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
    extract_detailed(&pixels)
}


// ---------- multi-seed selection ----------

/// Below this OKLCH chroma a colour's hue is not meaningful
/// enough to anchor a seed family: greys and near-greys
/// would report an arbitrary hue and could be picked as a
/// "different" colour that is really just shadow.
pub(crate) const MIN_SEED_CHROMA: f32 = 0.08;

/// Two seeds must sit at least this far apart in hue to
/// count as different colour families. 40 degrees is past
/// neighbouring hues (blue into cyan) and into a visibly
/// separate family, the same bar the wallpaper tertiary
/// has always used.
pub(crate) const MIN_SEED_HUE_DISTANCE: f32 = 40.0;

/// How much hue distance may outweigh presence and
/// vividness when ranking a secondary or tertiary seed.
/// The candidate's extraction score (population and chroma)
/// is scaled by a factor between HUE_DISTANCE_FLOOR and 1
/// as its nearest chosen seed moves from the minimum
/// distance to opposite hue, so a far but negligible colour
/// cannot outvote a nearer colour the wallpaper actually
/// shows.
const HUE_DISTANCE_FLOOR: f32 = 0.35;

/// Tertiary must clear a higher bar from both chosen seeds:
/// it is the third colour family, and at the secondary bar
/// a near-primary hue (cyan beside blue) can still win on
/// presence alone and pose as a third family it is not.
const MIN_TERTIARY_HUE_DISTANCE: f32 = 50.0;

/// The three seeds a wallpaper yields. Secondary and
/// tertiary record whether they came from the wallpaper
/// itself or fell back to the scheme derivation, so the
/// dump and later phases can tell captured colour from
/// invented colour.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seeds {
    pub primary: Rgb,
    pub secondary: Rgb,
    pub secondary_from_wallpaper: bool,
    pub tertiary: Rgb,
    pub tertiary_from_wallpaper: bool,
}

fn pick_seed(candidates: &[Candidate], chosen: &[Rgb], min_distance: f32) -> Option<Rgb> {
    let chosen_hues: Vec<f32> = chosen
        .iter()
        .map(|color| rgb_to_oklch(*color).h)
        .collect();
    let mut best: Option<(f32, Rgb)> = None;
    for candidate in candidates {
        let oklch = rgb_to_oklch(candidate.color);
        if oklch.c < MIN_SEED_CHROMA {
            continue;
        }
        let nearest = chosen_hues
            .iter()
            .map(|hue| hue_distance(*hue, oklch.h))
            .fold(f32::MAX, f32::min);
        if nearest < min_distance {
            continue;
        }
        let span = 180.0 - min_distance;
        let distance_factor = HUE_DISTANCE_FLOOR
            + (1.0 - HUE_DISTANCE_FLOOR)
                * ((nearest - min_distance) / span).clamp(0.0, 1.0);
        let score = candidate.score * distance_factor;
        if best.map(|(b, _)| score > b).unwrap_or(true) {
            best = Some((score, candidate.color));
        }
    }
    best.map(|(_, color)| color)
}

/// Choose secondary and tertiary seeds around a primary
/// that is already decided (the automatic best candidate
/// or the user's recorded pick, which always wins).
/// `fallback` supplies the scheme-derived secondary and
/// tertiary for wallpapers with no vivid distant colour,
/// so a monochrome wallpaper keeps exactly the derivation
/// it has today.
pub(crate) fn select_seeds(
    primary: Rgb,
    candidates: &[Candidate],
    fallback: (Rgb, Rgb),
) -> Seeds {
    let secondary = pick_seed(candidates, &[primary], MIN_SEED_HUE_DISTANCE);
    let tertiary = pick_seed(
        candidates,
        &[primary, secondary.unwrap_or(fallback.0)],
        MIN_TERTIARY_HUE_DISTANCE,
    );
    Seeds {
        primary,
        secondary: secondary.unwrap_or(fallback.0),
        secondary_from_wallpaper: secondary.is_some(),
        tertiary: tertiary.unwrap_or(fallback.1),
        tertiary_from_wallpaper: tertiary.is_some(),
    }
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

    fn candidate(color: (u8, u8, u8), pop: f32, score: f32) -> Candidate {
        Candidate {
            color: Rgb(color.0, color.1, color.2),
            pop,
            score,
        }
    }

    #[test]
    fn secondary_is_the_vivid_distant_colour() {
        // Blue primary, a nearer cyan and a red: the red is
        // the different family even at a lower raw score.
        let candidates = vec![
            candidate((40, 90, 180), 0.40, 0.30),
            candidate((40, 160, 190), 0.20, 0.20),
            candidate((200, 45, 40), 0.05, 0.14),
            candidate((240, 180, 50), 0.04, 0.08),
        ];
        let seeds = select_seeds(
            Rgb(40, 90, 180),
            &candidates,
            (Rgb(90, 110, 160), Rgb(120, 90, 160)),
        );
        assert!(seeds.secondary_from_wallpaper);
        assert_eq!(seeds.secondary, Rgb(200, 45, 40));
        assert!(seeds.tertiary_from_wallpaper);
        assert_eq!(seeds.tertiary, Rgb(240, 180, 50));
    }

    #[test]
    fn monochrome_wallpaper_falls_back_to_scheme() {
        let candidates = vec![
            candidate((90, 90, 95), 0.50, 0.10),
            candidate((150, 150, 155), 0.30, 0.08),
            candidate((60, 70, 110), 0.20, 0.15),
        ];
        let fallback = (Rgb(90, 110, 160), Rgb(120, 90, 160));
        let seeds = select_seeds(Rgb(60, 70, 110), &candidates, fallback);
        assert!(!seeds.secondary_from_wallpaper);
        assert_eq!(seeds.secondary, fallback.0);
        assert!(!seeds.tertiary_from_wallpaper);
        assert_eq!(seeds.tertiary, fallback.1);
    }

    #[test]
    fn manual_primary_is_respected() {
        // The user's pick is primary even when extraction
        // ranked another colour first, and secondary is
        // chosen around the pick, not the automatic best.
        let candidates = vec![
            candidate((40, 90, 180), 0.40, 0.30),
            candidate((200, 45, 40), 0.05, 0.12),
        ];
        let seeds = select_seeds(
            Rgb(200, 45, 40),
            &candidates,
            (Rgb(160, 90, 90), Rgb(160, 120, 90)),
        );
        assert_eq!(seeds.primary, Rgb(200, 45, 40));
        assert_eq!(seeds.secondary, Rgb(40, 90, 180));
    }

    #[test]
    fn vivid_minority_survives_extraction() {
        // A blue sky with a small saturated red patch: the
        // red must reach the detailed candidates even
        // though its mass is tiny beside the sky.
        let mut pixels = Vec::new();
        for _ in 0..4000 {
            pixels.push((45, 105, 185));
        }
        for _ in 0..3000 {
            pixels.push((235, 240, 245));
        }
        for _ in 0..160 {
            pixels.push((215, 35, 40));
        }
        let detailed = extract_detailed(&pixels);
        assert!(
            detailed
                .iter()
                .any(|c| c.color.0 > 150 && c.color.1 < 90 && c.color.2 < 90),
            "red patch missing from {detailed:?}"
        );
    }

    #[test]
    fn extraction_is_deterministic() {
        // Same pixels, reversed order: bins, sectors and
        // k-means seeding must land identically, or the same
        // wallpaper would regenerate a different theme.
        let mut pixels = Vec::new();
        for i in 0..4000u32 {
            pixels.push(((i * 37 % 200 + 30) as u8, (i * 91 % 180 + 40) as u8, (i * 53 % 220 + 20) as u8));
        }
        for _ in 0..300 {
            pixels.push((215, 35, 40));
        }
        let forward: Vec<Rgb> = extract_detailed(&pixels).iter().map(|c| c.color).collect();
        pixels.reverse();
        let reversed: Vec<Rgb> = extract_detailed(&pixels).iter().map(|c| c.color).collect();
        assert_eq!(forward, reversed);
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
