//! Hyprland IPC: window queries and the event stream.
//!
//! Talks to Hyprland's own sockets under $XDG_RUNTIME_DIR/hypr/<sig>/:
//! `.socket.sock` answers one-shot requests (we ask for `j/clients`),
//! `.socket2.sock` streams compositor events. No polling anywhere:
//! the bar only re-reads the window list when an event says it changed.

use serde::Deserialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    pub id: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Client {
    pub address: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub mapped: bool,
    #[serde(default)]
    pub hidden: bool,
    pub workspace: Workspace,
    #[serde(default, rename = "focusHistoryID")]
    pub focus_history: i64,
    /// Top-left corner in global layout coordinates.
    #[serde(default)]
    pub at: [i32; 2],
    #[serde(default)]
    pub size: [i32; 2],
    /// Id of the monitor the window sits on (matches
    /// MonitorInfo::id).
    #[serde(default)]
    pub monitor: i64,
    #[serde(default)]
    pub floating: bool,
}

#[derive(Debug, Clone)]
pub enum HyprEvent {
    /// The window list may have changed; re-query it.
    WindowsChanged,
    /// A different window became active (address, e.g. "0x55cc...").
    ActiveChanged(String),
    /// The active workspace (or the monitor carrying it) changed.
    WorkspaceChanged,
}

fn hypr_dir() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let base = PathBuf::from(runtime).join("hypr");
    if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        let dir = base.join(sig);
        if dir.join(".socket2.sock").exists() {
            return Some(dir);
        }
    }
    // Fallback: the single instance directory that holds the event socket.
    let entries = std::fs::read_dir(&base).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if dir.join(".socket2.sock").exists() {
            return Some(dir);
        }
    }
    None
}

fn request(command: &str) -> Option<String> {
    let dir = hypr_dir()?;
    let mut stream = UnixStream::connect(dir.join(".socket.sock")).ok()?;
    stream.write_all(command.as_bytes()).ok()?;
    stream.shutdown(std::net::Shutdown::Write).ok()?;
    let mut out = String::new();
    stream.read_to_string(&mut out).ok()?;
    Some(out)
}

/// Whether the active window is fullscreen (any
/// fullscreen mode), for the bar's auto-hide poll.
pub fn active_fullscreen() -> bool {
    let Some(text) = request("j/activewindow") else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    match &v["fullscreen"] {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0) > 0,
        _ => false,
    }
}

/// All currently mapped windows, as Hyprland reports them.
/// The pointer's position in layout coordinates.
pub fn cursor_pos() -> Option<(i32, i32)> {
    let text = request("j/cursorpos")?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some((v["x"].as_i64()? as i32, v["y"].as_i64()? as i32))
}

pub fn query_clients() -> Vec<Client> {
    request("j/clients")
        .and_then(|text| serde_json::from_str::<Vec<Client>>(&text).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.mapped && !c.hidden && !c.class.is_empty())
        .collect()
}


/// One monitor as Hyprland reports it, for the Settings
/// About and Display pages.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct MonitorInfo {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(rename = "refreshRate")]
    pub refresh_rate: f64,
    pub scale: f64,
    pub focused: bool,
    #[serde(default, rename = "activeWorkspace")]
    pub active_workspace: Workspace,
}

/// All monitors Hyprland currently knows.
pub fn query_monitors() -> Vec<MonitorInfo> {
    request("j/monitors")
        .and_then(|text| serde_json::from_str::<Vec<MonitorInfo>>(&text).ok())
        .unwrap_or_default()
}

/// The compositor's version line ("Hyprland 0.57.2 built
/// from branch ..."), first line only.
pub fn version_string() -> Option<String> {
    request("version").map(|text| {
        text.lines().next().unwrap_or("").trim().to_string()
    })
}

/// Focus one window by address ("0x..."). Uses the Lua dispatcher form,
/// which is the form this Hyprland build accepts.
pub fn focus_window(address: &str) {
    let expr = format!("hl.dsp.focus({{ window = 'address:{address}' }})");
    let _ = std::process::Command::new("hyprctl")
        .args(["dispatch", &expr])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Close one window by address ("0x..."). Window dispatchers live
/// under hl.dsp.window in this Hyprland build's Lua API.
pub fn close_window(address: &str) {
    let expr = format!("hl.dsp.window.close({{ window = 'address:{address}' }})");
    let _ = std::process::Command::new("hyprctl")
        .args(["dispatch", &expr])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Hyprland spells window addresses two ways: IPC JSON carries
/// the 0x prefix ("0x5588..."), socket events do not ("5588...").
/// Normalise to the JSON form so an address compares equal
/// wherever it came from. Without this the active address from
/// an event never matches a client, and the top bar's window
/// title (and the bar focus marker) silently die after the
/// first focus change.
fn normalize_address(addr: &str) -> String {
    if addr.starts_with("0x") {
        addr.to_string()
    } else {
        format!("0x{addr}")
    }
}

/// One workspace as Hyprland reports it, for the overview:
/// which monitor carries it and how many windows it holds.
#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceInfo {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub monitor: String,
    #[serde(default)]
    pub windows: u32,
}

/// All workspaces Hyprland currently lists (empty ones the
/// compositor has already forgotten are absent).
pub fn query_workspaces() -> Vec<WorkspaceInfo> {
    request("j/workspaces")
        .and_then(|text| serde_json::from_str::<Vec<WorkspaceInfo>>(&text).ok())
        .unwrap_or_default()
}

/// Switch the view to one workspace. Uses the Lua dispatcher
/// form, which is the form this Hyprland build accepts.
pub fn switch_workspace(workspace: i64) {
    let expr = format!("hl.dsp.focus({{ workspace = {workspace} }})");
    let _ = std::process::Command::new("hyprctl")
        .args(["dispatch", &expr])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Move one window to another workspace WITHOUT following
/// it: `follow = false` is the field this build honours
/// (verified live 2026-12-04; a plain move and a
/// `silent = true` field both switch the view).
pub fn move_window_to_workspace(address: &str, workspace: i64) {
    let expr = format!(
        "hl.dsp.window.move({{ window = 'address:{address}', workspace = {workspace}, follow = false }})"
    );
    let _ = std::process::Command::new("hyprctl")
        .args(["dispatch", &expr])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Stream compositor events forever, forwarding them into `tx`.
/// Reconnects after a pause if the socket drops (e.g. Hyprland restart).
pub fn event_listener(tx: async_channel::Sender<HyprEvent>) {
    loop {
        if let Some(dir) = hypr_dir() {
            if let Ok(stream) = UnixStream::connect(dir.join(".socket2.sock")) {
                let reader = BufReader::new(stream);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    let event = if line.starts_with("activewindowv2>>") {
                        let addr = normalize_address(
                            line["activewindowv2>>".len()..].trim(),
                        );
                        HyprEvent::ActiveChanged(addr)
                    } else if line.starts_with("openwindow>>")
                        || line.starts_with("closewindow>>")
                        || line.starts_with("movewindow>>")
                        || line.starts_with("windowtitle>>")
                    {
                        HyprEvent::WindowsChanged
                    } else if line.starts_with("workspacev2>>")
                        || line.starts_with("workspace>>")
                        || line.starts_with("focusedmon>>")
                    {
                        HyprEvent::WorkspaceChanged
                    } else {
                        continue;
                    };
                    if tx.send_blocking(event).is_err() {
                        return;
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// The active workspace's id, for the bar's left-end widget.
/// Queried on demand: workspace switches are rare, and the
/// event stream says when to ask again.
pub fn active_workspace() -> i32 {
    request("j/activeworkspace")
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("id").and_then(|id| id.as_i64()).map(|id| id as i32))
        .unwrap_or(1)
}

/// The currently focused window's address, for seeding the shell's
/// state at startup (after that, activewindowv2 events keep it live).
pub fn active_address() -> String {
    request("j/activewindow")
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("address")
                .and_then(|addr| addr.as_str())
                .map(normalize_address)
        })
        .unwrap_or_default()
}
