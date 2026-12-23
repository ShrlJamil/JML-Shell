//! Over-the-air update checks. A background thread asks the
//! GitHub releases feed for the newest published release a few
//! times a day, remembers the finding merged into state.json, and
//! raises one notification per new version, pointing at the
//! Settings About page. That page reads the same state to show
//! the running version next to the newest one, and runs the
//! in-app update (see the update submodule) when one exists.
//!
//! The check shells out to curl like the shell's other outside
//! reads, and the version comparison is a small hand-rolled
//! semantic version compare, so the feature adds no dependency.

pub(crate) mod update;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RELEASES_LATEST: &str =
    "https://github.com/ShrlJamil/JML-Shell/releases/latest";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);

/// The version this build reports, as a tag. Release builds made
/// by the workflow carry their tag in the JML_VERSION environment
/// variable at compile time. Anything else, a local build or a
/// manual test build, falls back to the crate version.
pub(crate) fn current_version() -> String {
    match option_env!("JML_VERSION") {
        Some(tag) if tag.starts_with('v') => tag.to_string(),
        _ => format!("v{}", env!("CARGO_PKG_VERSION")),
    }
}

/// A parsed semantic version: the three numbers and the
/// prerelease identifiers, empty for a plain release.
struct Version {
    nums: [u64; 3],
    pre: Vec<String>,
}

fn parse_version(tag: &str) -> Option<Version> {
    let text = tag.strip_prefix('v').unwrap_or(tag);
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut parts = core.split('.');
    let mut nums = [0u64; 3];
    for slot in nums.iter_mut() {
        *slot = parts.next()?.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        Some(pre) => pre.split('.').map(|s| s.to_string()).collect(),
        None => Vec::new(),
    };
    Some(Version { nums, pre })
}

/// True when `latest` is a strictly newer version than `current`.
/// An unparseable pair falls back to plain inequality, which is
/// the safe answer for the tag shapes this project publishes.
pub(crate) fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(new), Some(old)) = (parse_version(latest), parse_version(current)) else {
        return latest != current;
    };
    if new.nums != old.nums {
        return new.nums > old.nums;
    }
    // Same numbers: a plain release is newer than any prerelease.
    if new.pre.is_empty() || old.pre.is_empty() {
        return new.pre.is_empty() && !old.pre.is_empty();
    }
    // Both prereleases of the same numbers: compare identifier by
    // identifier, numbers numerically and below words, and a
    // longer list above its own prefix.
    for (a, b) in new.pre.iter().zip(old.pre.iter()) {
        if a == b {
            continue;
        }
        return match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(x), Ok(y)) => x > y,
            (Ok(_), Err(_)) => false,
            (Err(_), Ok(_)) => true,
            (Err(_), Err(_)) => a > b,
        };
    }
    new.pre.len() > old.pre.len()
}

/// What the last check found, as the About page presents it.
pub(crate) struct UpdateInfo {
    pub latest_tag: Option<String>,
    pub asset_url: Option<String>,
    pub update_available: bool,
}

pub(crate) fn update_info() -> UpdateInfo {
    let state = load_state();
    let update_available = match &state.latest_tag {
        Some(tag) => is_newer(tag, &current_version()),
        None => false,
    };
    UpdateInfo {
        latest_tag: state.latest_tag,
        asset_url: state.asset_url,
        update_available,
    }
}

struct OtaState {
    latest_tag: Option<String>,
    asset_url: Option<String>,
    notified_tag: Option<String>,
}

fn load_state() -> OtaState {
    let text = std::fs::read_to_string(crate::state_json_path()).unwrap_or_default();
    let value = serde_json::from_str::<serde_json::Value>(&text).unwrap_or(serde_json::json!({}));
    OtaState {
        latest_tag: value["ota_latest_tag"].as_str().map(str::to_string),
        asset_url: value["ota_asset_url"].as_str().map(str::to_string),
        notified_tag: value["ota_notified_tag"].as_str().map(str::to_string),
    }
}

fn save_check(tag: &str, asset_url: Option<&str>, notified_tag: Option<&str>) {
    let path = crate::state_json_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the other features' keys.
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::json!({}));
    value["ota_latest_tag"] = serde_json::json!(tag);
    if let Some(asset) = asset_url {
        value["ota_asset_url"] = serde_json::json!(asset);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    value["ota_checked_at"] = serde_json::json!(now);
    if let Some(notified) = notified_tag {
        value["ota_notified_tag"] = serde_json::json!(notified);
    }
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&path, text);
    }
}

/// The newest release tag, read from the redirect the
/// releases/latest page answers with. That page is not
/// rate limited the way the GitHub API is, and one HEAD
/// request is all the check costs. The tarball address
/// is built from the tag by the updater.
fn fetch_latest() -> Option<(String, Option<String>)> {
    let out = std::process::Command::new("curl")
        .args([
            "-fsSI",
            "--max-time",
            "20",
            "-H",
            "User-Agent: JML-Shell",
            RELEASES_LATEST,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(loc) = line.to_ascii_lowercase().strip_prefix("location:") {
            let tag = loc.trim().rsplit('/').next()?.to_string();
            if tag.starts_with('v') {
                return Some((tag, None));
            }
        }
    }
    None
}

/// Run one check right now, for the Settings button.
pub(crate) fn check_now() {
    std::thread::spawn(check_once);
}

fn check_once() {
    let Some((tag, asset_url)) = fetch_latest() else {
        return;
    };
    let state = load_state();
    let mut notified = None;
    if is_newer(&tag, &current_version()) && state.notified_tag.as_deref() != Some(tag.as_str()) {
        crate::cmd_spawn(
            "notify-send",
            &[
                "-a",
                "JML Shell",
                "Update available",
                &format!("JML Shell {tag} is available. Open Settings, About to update."),
            ],
        );
        notified = Some(tag.as_str());
    }
    save_check(&tag, asset_url.as_deref(), notified);
}

/// Start the checker thread: a first check half a minute
/// after the shell starts, then one check every half hour.
/// Each check is a single HEAD request, so the cost stays
/// negligible while a new release surfaces the same hour.
pub(crate) fn start() {
    std::thread::spawn(|| {
        std::thread::sleep(FIRST_CHECK_DELAY);
        loop {
            check_once();
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn release_beats_its_prereleases() {
        assert!(is_newer("v0.1.0", "v0.1.0-beta.2"));
        assert!(!is_newer("v0.1.0-beta.2", "v0.1.0"));
        assert!(!is_newer("v0.1.0", "v0.1.0"));
    }

    #[test]
    fn prereleases_order_numerically() {
        assert!(is_newer("v0.1.0-beta.2", "v0.1.0-beta.1"));
        assert!(is_newer("v0.1.0-beta.10", "v0.1.0-beta.2"));
        assert!(!is_newer("v0.1.0-beta.1", "v0.1.0-beta.2"));
    }

    #[test]
    fn numbers_dominate() {
        assert!(is_newer("v0.2.0-beta.1", "v0.1.0"));
        assert!(!is_newer("v0.1.9", "v0.2.0"));
    }
}
