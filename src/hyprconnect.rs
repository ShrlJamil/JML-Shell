//! HyprConnect integration: a thin client for the daemon's
//! JSON-lines control socket, plus the release installer
//! the Connected device Settings page drives. The shell
//! never runs the connection itself; it only asks the
//! daemon, so this costs nothing while unused.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    pub available: bool,
    pub pending_in: bool,
    pub pending_out: bool,
    pub battery: Option<i64>,
    pub charging: bool,
    pub dtype: String,
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn binary_path() -> PathBuf {
    home().join(".local/bin/hyprconnect")
}

pub fn installed() -> bool {
    // The release installer targets ~/.local/bin; a system
    // package would land in /usr/bin. PATH is not consulted:
    // it can point at another user's install.
    binary_path().exists()
        || std::path::Path::new("/usr/bin/hyprconnect").exists()
        || std::path::Path::new("/usr/local/bin/hyprconnect").exists()
}

fn socket_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"));
    state.join("hyprconnect/control.sock")
}

/// One request, one JSON line back. None when the daemon
/// is not reachable.
pub fn command(request: Value) -> Option<Value> {
    let mut stream = UnixStream::connect(socket_path()).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
    stream.write_all(request.to_string().as_bytes()).ok()?;
    stream.write_all(b"\n").ok()?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

pub fn devices() -> Option<Vec<Device>> {
    let reply = command(json!({"cmd": "devices"}))?;
    let list = reply["devices"].as_array()?;
    Some(
        list.iter()
            .filter_map(|d| {
                Some(Device {
                    id: d["deviceId"].as_str()?.to_string(),
                    name: d["name"].as_str().unwrap_or("Phone").to_string(),
                    connected: d["connected"].as_bool().unwrap_or(false),
                    paired: d["paired"].as_bool().unwrap_or(false),
                    available: d["available"].as_bool().unwrap_or(false),
                    pending_in: d["pendingIn"].as_bool().unwrap_or(false),
                    pending_out: d["pendingOut"].as_bool().unwrap_or(false),
                    battery: d["battery"].as_i64(),
                    charging: d["batteryCharging"].as_bool().unwrap_or(false),
                    dtype: d["type"].as_str().unwrap_or("phone").to_string(),
                })
            })
            .collect(),
    )
}

pub fn clipboard_paused() -> bool {
    command(json!({"cmd": "devices"}))
        .and_then(|v| v["clipboardPaused"].as_bool())
        .unwrap_or(false)
}

pub fn set_clipboard_paused(paused: bool) {
    command(json!({"cmd": "clipboard_pause", "paused": paused}));
}

pub fn connected_device() -> Option<Device> {
    devices()?
        .into_iter()
        .find(|d| d.paired && d.connected)
}

pub fn send_clipboard_text(device_id: &str, text: &str) -> bool {
    command(json!({"cmd": "send_clipboard", "deviceId": device_id, "text": text}))
        .and_then(|v| v["ok"].as_bool())
        .unwrap_or(false)
}

/// Fire-and-forget desktop notification. Never blocking:
/// this shell owns the notification service, so waiting on
/// notify-send would freeze the interface (the old
/// screencast bug).
pub fn notify(title: &str, body: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["-a", "HyprConnect", "-t", "4000", title, body])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Send a file and tell the user how it went. Runs on its
/// own thread so the menu never waits on the daemon.
pub fn send_file_with_feedback(device: Device, path: std::path::PathBuf) {
    std::thread::spawn(move || {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        if send_file(&device.id, &path) {
            notify(&format!("Sent to {}", device.name), &name);
        } else {
            notify(
                &format!("Could not send to {}", device.name),
                &format!("{name} was not sent. Check the connection and try again."),
            );
        }
    });
}

pub fn send_clipboard_with_feedback(device: Device, text: String) {
    std::thread::spawn(move || {
        if send_clipboard_text(&device.id, &text) {
            notify(&format!("Clipboard sent to {}", device.name), "");
        } else {
            notify(
                &format!("Could not send clipboard to {}", device.name),
                "Check the connection and try again.",
            );
        }
    });
}

pub fn send_file(device_id: &str, path: &std::path::Path) -> bool {
    command(json!({
        "cmd": "send_file",
        "deviceId": device_id,
        "path": path.to_string_lossy(),
    }))
    .and_then(|v| v["ok"].as_bool())
    .unwrap_or(false)
}

pub const APK_URL: &str =
    "https://github.com/ShrlJamil/hyprconnect/releases/latest/download/app-release.apk";

/// QR PNG for the APK download, when qrencode is around.
/// The page falls back to the plain link without it.
pub fn apk_qr_png() -> Option<PathBuf> {
    let out = std::env::temp_dir().join("jml-shell-hyprconnect-apk-qr.png");
    let status = std::process::Command::new("qrencode")
        .args(["-t", "PNG", "-s", "6", "-m", "2", "-o"])
        .arg(&out)
        .arg(APK_URL)
        .status()
        .ok()?;
    if status.success() && out.exists() {
        Some(out)
    } else {
        None
    }
}

fn curl_text(url: &str) -> Result<String, String> {
    let out = std::process::Command::new("curl")
        .args(["-fsSL", url])
        .output()
        .map_err(|e| format!("Could not start curl. {e}"))?;
    if !out.status.success() {
        return Err("The download failed. Check the connection and try again.".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Download the latest HyprConnect release tarball inside
/// Settings (progress reported as 0.0..=1.0), verify it
/// against the release SHA256SUMS, unpack it, and run its
/// installer. The installer needs no root; it places the
/// daemon in ~/.local/bin and starts the user service.
pub fn install(progress: impl Fn(f64, &str)) -> Result<(), String> {
    progress(0.02, "Looking up the latest HyprConnect release…");
    let api = curl_text("https://api.github.com/repos/ShrlJamil/hyprconnect/releases/latest")?;
    let release: Value =
        serde_json::from_str(&api).map_err(|_| "Unexpected release data.".to_string())?;
    let assets = release["assets"]
        .as_array()
        .ok_or("The release has no downloads.")?;
    let find = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"].as_str() == Some(name))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(str::to_string)
    };
    let tarball_url = find("hyprconnect-linux-x86_64.tar.gz")
        .ok_or("The release has no Linux tarball.")?;
    let sums_url = find("SHA256SUMS");

    let work = std::env::temp_dir().join("jml-shell-hyprconnect-install");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not prepare a folder. {e}"))?;
    let tarball = work.join("hyprconnect-linux-x86_64.tar.gz");

    progress(0.05, "Downloading HyprConnect…");
    download_with_progress(&tarball_url, &tarball, &progress)?;

    if let Some(sums_url) = sums_url {
        progress(0.82, "Verifying the download…");
        let sums = curl_text(&sums_url)?;
        let expected = sums
            .lines()
            .find(|l| l.contains("hyprconnect-linux-x86_64.tar.gz"))
            .and_then(|l| l.split_whitespace().next())
            .ok_or("The release checksum list has no tarball entry.")?;
        let out = std::process::Command::new("sha256sum")
            .arg(&tarball)
            .output()
            .map_err(|e| format!("Could not verify the download. {e}"))?;
        let actual = String::from_utf8_lossy(&out.stdout);
        let actual = actual.split_whitespace().next().unwrap_or("");
        if actual != expected {
            return Err("The download did not match its checksum. Nothing was installed.".into());
        }
    }

    progress(0.88, "Unpacking…");
    let status = std::process::Command::new("tar")
        .args(["-xzf"])
        .arg(&tarball)
        .arg("-C")
        .arg(&work)
        .status()
        .map_err(|e| format!("Could not unpack the download. {e}"))?;
    if !status.success() {
        return Err("The downloaded package could not be unpacked.".into());
    }
    let installer = find_installer(&work).ok_or("The package has no installer.")?;

    progress(0.94, "Installing…");
    let out = std::process::Command::new("sh")
        .arg(&installer)
        .current_dir(installer.parent().unwrap_or(&work))
        .output()
        .map_err(|e| format!("Could not run the installer. {e}"))?;
    if !out.status.success() {
        let tail = String::from_utf8_lossy(&out.stderr);
        let tail = tail.lines().last().unwrap_or("").trim().to_string();
        return Err(if tail.is_empty() {
            "The installer failed.".to_string()
        } else {
            format!("The installer failed. {tail}")
        });
    }
    progress(1.0, "Installed.");
    Ok(())
}

fn find_installer(dir: &std::path::Path) -> Option<PathBuf> {
    let direct = dir.join("install.sh");
    if direct.exists() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let candidate = entry.path().join("install.sh");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

fn download_with_progress(
    url: &str,
    dest: &std::path::Path,
    progress: &impl Fn(f64, &str),
) -> Result<(), String> {
    use std::io::Read;
    let mut child = std::process::Command::new("curl")
        .args(["-fL", "--progress-bar", "-o"])
        .arg(dest)
        .arg(url)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start the download. {e}"))?;
    if let Some(mut stderr) = child.stderr.take() {
        let mut buf = [0u8; 256];
        let mut text = String::new();
        loop {
            match stderr.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    text.push_str(&String::from_utf8_lossy(&buf[..n]));
                    // curl's bar ends each update with a percent.
                    if let Some(pct) = text
                        .rsplit(|c: char| c == '\r' || c == '\n')
                        .find_map(|part| {
                            part.trim()
                                .trim_end_matches('%')
                                .rsplit(|c: char| c.is_whitespace() || c == '#')
                                .next()
                                .and_then(|n| n.parse::<f64>().ok())
                        })
                    {
                        progress(0.05 + 0.75 * (pct / 100.0), "Downloading HyprConnect…");
                    }
                    if text.len() > 4096 {
                        text.clear();
                    }
                }
                Err(_) => break,
            }
        }
    }
    let status = child
        .wait()
        .map_err(|e| format!("The download failed. {e}"))?;
    if !status.success() {
        return Err("The download failed. Check the connection and try again.".into());
    }
    Ok(())
}

/// Start the daemon when it is installed but not running.
pub fn start_daemon() {
    let started = std::process::Command::new("systemctl")
        .args(["--user", "start", "hyprconnect.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !started {
        let _ = std::process::Command::new(binary_path())
            .arg("run")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}
