// The start menu's search engine: a port of the Quickshell
// launcher's AppProvider scoring (modules/services/
// AppProvider.qml in the user's Quickshell config), constants
// and all. A greedy subsequence scorer with prefix, word
// boundary and acronym bonuses; field scores with penalties
// (name full, exec -150, generic name -300, keywords -450,
// floored at 10); and a frecency boost from the launch history
// that only lifts near-ties (within 5% of the top score) by at
// most 10%, with a 21-day half-life on launch amounts.

use std::rc::Rc;

use crate::apps::{AppEntry, LaunchRec, SearchHistory};

// Scoring constants, AppProvider.qml's own values.
const CHAR_SCORE: i32 = 10;
const PREFIX_BONUS: i32 = 450;
const BOUNDARY_BONUS: i32 = 150;
const ACRONYM_BONUS: i32 = 300;
const EXEC_PENALTY: i32 = 150;
const GENERIC_PENALTY: i32 = 300;
const KEYWORD_PENALTY: i32 = 450;
const MIN_FIELD_SCORE: i32 = 10;

// Frecency constants, AppProvider.qml's own values. The record
// side (main.rs's note_search_launch) uses the same two.
pub(crate) const HALF_LIFE_DAYS: f64 = 21.0;
pub(crate) const CAP_AMOUNT: f64 = 10.0;
const BOOST_TOLERANCE: f64 = 0.05;
const MAX_RELATIVE_BOOST: f64 = 0.10;
const USAGE_SATURATION: f64 = 5.0;

fn is_separator(c: char) -> bool {
    matches!(c, ' ' | '-' | '_' | '.' | '/')
}

/// The acronym AppProvider builds: the uppercased first letters
/// of each word, where a word starts at the string's start,
/// after a non-alphanumeric character, or at a lower-to-upper
/// case transition.
fn acronym(target: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = target.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        let word_start = if i == 0 {
            true
        } else {
            let prev = chars[i - 1];
            !prev.is_ascii_alphanumeric()
                || (prev.is_ascii_lowercase() && c.is_ascii_uppercase())
        };
        if word_start && c.is_ascii_alphanumeric() {
            out.extend(c.to_uppercase());
        }
    }
    out
}

/// AppProvider's score(): greedily match the query as a
/// subsequence of the target, 10 points per matched character,
/// minus the gaps between consecutive matches and the first
/// match's position, plus the prefix, word-boundary and acronym
/// bonuses. Returns None when the query is not a subsequence
/// (AppProvider's -1), else the score and the matched character
/// positions in the target.
pub fn fuzzy_score(query: &str, target: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = target.to_lowercase().chars().collect();
    let mut qi = 0usize;
    let mut last_pos: i64 = -1;
    let mut first_pos: i64 = -1;
    let mut score: i32 = 0;
    let mut positions: Vec<usize> = Vec::new();
    for (ti, tc) in t.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        if *tc == q[qi] {
            score += CHAR_SCORE;
            if last_pos >= 0 {
                score -= (ti as i64 - last_pos - 1) as i32;
            }
            if first_pos < 0 {
                first_pos = ti as i64;
            }
            last_pos = ti as i64;
            positions.push(ti);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    score -= first_pos as i32;
    if t.len() >= q.len() && t[..q.len()] == q[..] {
        score += PREFIX_BONUS;
    }
    if first_pos == 0 || is_separator(t[(first_pos - 1) as usize]) {
        score += BOUNDARY_BONUS;
    }
    let acr: Vec<char> = acronym(target).to_lowercase().chars().collect();
    if acr.len() >= q.len() && acr[..q.len()] == q[..] {
        score += ACRONYM_BONUS;
    }
    Some((score, positions))
}

pub struct AppMatch {
    /// The best field score (AppProvider's appScore result).
    pub fuzzy: i32,
    /// Matched character positions in the app's name, from the
    /// name's own match, for highlighting; empty when the name
    /// itself did not match.
    pub name_positions: Vec<usize>,
}

/// AppProvider's appScore(): the best score across the app's
/// fields, with each non-name field's penalty applied and a
/// floor of MIN_FIELD_SCORE. None when no field scores above 0.
pub fn app_match(entry: &AppEntry, q: &str) -> Option<AppMatch> {
    fn consider(raw: Option<(i32, Vec<usize>)>, penalty: i32, best: &mut i32) {
        if let Some((s, _)) = raw {
            if s >= 0 {
                let cand = if penalty == 0 {
                    s
                } else {
                    (s - penalty).max(MIN_FIELD_SCORE)
                };
                if cand > *best {
                    *best = cand;
                }
            }
        }
    }
    let name_r = fuzzy_score(q, &entry.name);
    let mut best: i32 = -1;
    consider(name_r.clone(), 0, &mut best);
    consider(fuzzy_score(q, &entry.generic_name), GENERIC_PENALTY, &mut best);
    consider(fuzzy_score(q, &entry.exec_string), EXEC_PENALTY, &mut best);
    for kw in &entry.keywords {
        consider(fuzzy_score(q, kw), KEYWORD_PENALTY, &mut best);
    }
    if best <= 0 {
        return None;
    }
    let name_positions = match name_r {
        Some((s, pos)) if s > 0 => pos,
        _ => Vec::new(),
    };
    Some(AppMatch {
        fuzzy: best,
        name_positions,
    })
}

/// AppProvider's usageBoost(): the frecency lift for one app.
/// History lives in per-query buckets plus a global "*" bucket;
/// amounts decay with a 21-day half-life, buckets whose keys are
/// prefix-related to the query share their records (weighted by
/// the length difference), and the boost only applies when the
/// app's fuzzy score is within BOOST_TOLERANCE of the top score.
pub fn usage_boost(
    history: &SearchHistory,
    id: &str,
    q: &str,
    fuzzy: i32,
    top_fuzzy: i32,
    now: i64,
) -> f64 {
    if q.is_empty() || fuzzy <= 0 || top_fuzzy <= 0 {
        return 0.0;
    }
    let gap = (top_fuzzy - fuzzy) as f64 / top_fuzzy as f64;
    if gap > BOOST_TOLERANCE {
        return 0.0;
    }
    let decayed = |rec: &LaunchRec| -> f64 {
        let days = ((now - rec.last).max(0) as f64) / 86_400.0;
        rec.amount * 0.5f64.powf(days / HALF_LIFE_DAYS)
    };
    let mut best = 0.0f64;
    let mut related: Vec<(&String, usize)> = history
        .keys()
        .filter(|k| k.as_str() != "*")
        .filter(|k| k.starts_with(q) || q.starts_with(k.as_str()))
        .map(|k| (k, k.chars().count().abs_diff(q.chars().count())))
        .collect();
    related.sort_by_key(|(_, delta)| *delta);
    for (key, delta) in related {
        if let Some(rec) = history.get(key).and_then(|b| b.get(id)) {
            let eff = decayed(rec) / (delta + 1) as f64;
            if eff > best {
                best = eff;
            }
        }
    }
    if let Some(rec) = history.get("*").and_then(|b| b.get(id)) {
        let eff = decayed(rec);
        if eff > best {
            best = eff;
        }
    }
    if best <= 0.0 {
        return 0.0;
    }
    let factor = MAX_RELATIVE_BOOST * (best / USAGE_SATURATION).min(1.0);
    fuzzy as f64 * factor
}

pub struct SearchHit {
    pub entry: Rc<AppEntry>,
    pub name_positions: Vec<usize>,
    pub total: f64,
}

/// AppProvider's refilter() for the apps mode: score every app,
/// add the frecency boost, and order by exact name match first,
/// then total score, then the original enumeration order.
pub fn search_apps(
    apps: &[Rc<AppEntry>],
    query: &str,
    history: &SearchHistory,
    now: i64,
) -> Vec<SearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &Rc<AppEntry>, AppMatch)> = Vec::new();
    let mut top_fuzzy = 0;
    for (i, e) in apps.iter().enumerate() {
        if let Some(m) = app_match(e, &q) {
            if m.fuzzy > top_fuzzy {
                top_fuzzy = m.fuzzy;
            }
            scored.push((i, e, m));
        }
    }
    let mut hits: Vec<(usize, bool, SearchHit)> = scored
        .into_iter()
        .map(|(i, e, m)| {
            let boost = usage_boost(history, &e.id, &q, m.fuzzy, top_fuzzy, now);
            let exact = e.name.trim().to_lowercase() == q;
            (
                i,
                exact,
                SearchHit {
                    entry: e.clone(),
                    name_positions: m.name_positions,
                    total: m.fuzzy as f64 + boost,
                },
            )
        })
        .collect();
    hits.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| {
                b.2.total
                    .partial_cmp(&a.2.total)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.0.cmp(&b.0))
    });
    hits.into_iter().map(|(_, _, h)| h).collect()
}
