//! The in-app updater behind the Settings About page. It
//! downloads a release tarball, installs the new binary over
//! ~/.local/bin/jml-shell, refreshes the bundled Hyprland
//! configuration the way install.sh does (the previous one is
//! backed up first), and offers the restart that puts the new
//! binary in charge. The work runs on its own thread; progress
//! lives in a small shared status the About page polls while it
//! is open.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    Idle,
    Downloading,
    Installing,
    ReadyToRestart,
    Failed,
}

#[derive(Clone)]
pub(crate) struct Status {
    pub phase: Phase,
    pub detail: String,
}

static STATUS: Mutex<Status> = Mutex::new(Status {
    phase: Phase::Idle,
    detail: String::new(),
});

pub(crate) fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or(Status {
        phase: Phase::Failed,
        detail: "The update state is unavailable.".to_string(),
    })
}

fn set(phase: Phase, detail: impl Into<String>) {
    if let Ok(mut s) = STATUS.lock() {
        s.phase = phase;
        s.detail = detail.into();
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Start the update to `tag`. Does nothing while an update is
/// already in flight. A missing asset URL falls back to the
/// release download address the workflow's asset naming implies.
pub(crate) fn begin(asset_url: Option<String>, tag: String) {
    match status().phase {
        Phase::Downloading | Phase::Installing | Phase::ReadyToRestart => return,
        _ => {}
    }
    set(Phase::Downloading, "");
    std::thread::spawn(move || {
        if let Err(message) = run(asset_url.as_deref(), &tag) {
            set(Phase::Failed, message);
        }
    });
}

/// Restart the shell into the installed binary. The replacement
/// is spawned through a short delay so this process has released
/// its IPC socket by the time the new one binds it.
pub(crate) fn restart() {
    let Some(home) = home() else { return };
    let script = format!("sleep 1; exec {}/.local/bin/jml-shell", home.display());
    crate::cmd_spawn("sh", &["-c", &script]);
    std::process::exit(0);
}

fn run(asset_url: Option<&str>, tag: &str) -> Result<(), String> {
    let url = match asset_url {
        Some(u) if !u.is_empty() => u.to_string(),
        _ => format!(
            "https://github.com/ShrlJamil/JML-Shell/releases/download/{tag}/jml-shell-{tag}-x86_64.tar.gz"
        ),
    };
    let home = home().ok_or("The home directory is unknown.")?;
    let work = home.join(".cache/jml-shell/update");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not prepare the download folder. {e}"))?;

    let tarball = work.join("package.tar.gz");
    let out = std::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "600", "-o"])
        .arg(&tarball)
        .arg(&url)
        .output()
        .map_err(|e| format!("Could not start the download. {e}"))?;
    if !out.status.success() {
        return Err("The download failed. Check the connection and try again.".to_string());
    }

    let out = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(&work)
        .output()
        .map_err(|e| format!("Could not unpack the update. {e}"))?;
    if !out.status.success() {
        return Err("The downloaded package could not be unpacked.".to_string());
    }

    // The tarball holds one package folder with the binary at its
    // top level.
    let pkg = std::fs::read_dir(&work)
        .map_err(|e| format!("Could not read the update package. {e}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_dir() && p.join("jml-shell").is_file())
        .ok_or("The downloaded package has no jml-shell binary.")?;

    set(Phase::Installing, "");

    // The binary: install next to the target, then rename over
    // it, so a running shell keeps its old inode until it exits.
    let bin_dir = home.join(".local/bin");
    std::fs::create_dir_all(&bin_dir).map_err(|e| format!("Could not create ~/.local/bin. {e}"))?;
    let staged = bin_dir.join("jml-shell.new");
    std::fs::copy(pkg.join("jml-shell"), &staged)
        .map_err(|e| format!("Could not install the new binary. {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&staged, bin_dir.join("jml-shell"))
        .map_err(|e| format!("Could not install the new binary. {e}"))?;

    // The configuration, when the package carries the bundle:
    // back the current one up, then replace it, like install.sh.
    let mut detail = format!("JML Shell {tag} is installed.");
    let bundle = pkg.join("hypr");
    if bundle.is_dir() {
        let config_dir = home.join(".config/hypr");
        if config_dir.is_dir() {
            let stamp = std::process::Command::new("date")
                .arg("+%Y%m%d-%H%M%S")
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "backup".to_string());
            let backup = home.join(format!(".config/hypr.bak-{stamp}"));
            copy_dir(&config_dir, &backup)
                .map_err(|e| format!("Could not back up the Hyprland configuration. {e}"))?;
            std::fs::remove_dir_all(&config_dir)
                .map_err(|e| format!("Could not replace the Hyprland configuration. {e}"))?;
            detail = format!("{detail} Your previous configuration is backed up in {}.", backup.display());
            copy_dir(&bundle, &config_dir)
                .map_err(|e| format!("Could not install the bundled configuration. {e}"))?;
            // The saved display layout is the user's
            // arrangement, not part of the bundle: carry it
            // over the replacement, like install.sh does.
            let layout = backup.join("monitors.lua");
            if layout.is_file() {
                let _ = std::fs::copy(&layout, config_dir.join("monitors.lua"));
            }
        } else {
            copy_dir(&bundle, &config_dir)
                .map_err(|e| format!("Could not install the bundled configuration. {e}"))?;
        }
    }

    // Seed the terminal stack files the package carries
    // when they are missing, so an update from an older
    // release gains them; existing files are the user's
    // and are never overwritten here (install.sh asks).
    for (src, dst) in [
        ("kitty/kitty.conf", ".config/kitty/kitty.conf"),
        ("kitty/colors.conf", ".config/kitty/colors.conf"),
        ("kitty/search.py", ".config/kitty/search.py"),
        ("fish/config.fish", ".config/fish/config.fish"),
        ("starship.toml", ".config/starship.toml"),
    ] {
        let from = pkg.join(src);
        let to = home.join(dst);
        if from.is_file() && !to.exists() {
            if let Some(parent) = to.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::copy(&from, &to);
        }
    }
    // The bundled wallpaper, seeded the same way, with the
    // state pointing at it only when nothing is chosen yet.
    let wallpaper_src = pkg.join("wallpaper.jpg");
    let wallpaper_dst = home.join(".local/share/jml-shell/wallpaper.jpg");
    if wallpaper_src.is_file() && !wallpaper_dst.exists() {
        if let Some(parent) = wallpaper_dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::copy(&wallpaper_src, &wallpaper_dst);
    }

    let _ = std::fs::remove_dir_all(&work);
    set(Phase::ReadyToRestart, detail);
    Ok(())
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}
