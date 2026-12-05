//! CavaService: the realtime audio spectrum.
//!
//! A faithful port of the Quickshell CavaService: the
//! system `cava` binary runs with a generated config
//! (26 mono bars, ascii 0..100, 30 fps, autosens with
//! light monstercat smoothing) and streams one
//! "v;v;...;" line per frame on stdout; each line
//! becomes `bars`, magnitudes 0..1.
//!
//! Lifecycle mirrors the original: the capture only
//! runs while a consumer wants the spectrum (the
//! media service asks while something is playing).
//! Silence still produces all-zero frames, so
//! consumers simply retract; a dead or stalled cava
//! yields an empty vec, the signal to fall back to a
//! resting baseline.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const BAR_COUNT: usize = 26;

/// The exact spawn line the Quickshell service used:
/// mktemp a config, write it, exec cava on it.
const SPAWN_CMD: &str = "CFG=$(mktemp) || exit 1; \
printf '%s\\n' \
'[general]' 'framerate = 30' 'bars = 26' \
'[smoothing]' 'autosens = 1' 'integral = 70' 'monstercat = 1' 'waves = 0' 'gravity = 100' \
'[output]' 'method = raw' 'raw_target = /dev/stdout' \
'data_format = ascii' 'ascii_max_range = 100' 'channels = mono' \
> \"$CFG\"; \
exec cava -p \"$CFG\"";

struct Shared {
    bars: Mutex<Vec<f32>>,
    last_frame: Mutex<Option<Instant>>,
    child: Mutex<Option<Child>>,
    wanted: AtomicBool,
}

fn shared() -> &'static Arc<Shared> {
    static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
    SHARED.get_or_init(|| {
        Arc::new(Shared {
            bars: Mutex::new(Vec::new()),
            last_frame: Mutex::new(None),
            child: Mutex::new(None),
            wanted: AtomicBool::new(false),
        })
    })
}

fn parse_line(line: &str) -> Vec<f32> {
    let mut out = Vec::with_capacity(BAR_COUNT);
    for part in line.split(';') {
        let s = part.trim();
        if s.is_empty() {
            continue;
        }
        let v: f32 = s.parse().unwrap_or(0.0);
        let v = if v.is_finite() && v > 0.0 { v } else { 0.0 };
        out.push((v / 100.0).min(1.0));
    }
    out
}

fn spawn_cava(sh: &Arc<Shared>) {
    let mut slot = sh.child.lock().unwrap();
    if let Some(child) = slot.as_mut() {
        if child.try_wait().map(|s| s.is_none()).unwrap_or(false) {
            return; // already running
        }
        *slot = None;
    }
    let mut cmd = Command::new("bash");
    cmd.arg("-c").arg(SPAWN_CMD);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return,
    };
    let stdout = child.stdout.take();
    *slot = Some(child);
    drop(slot);
    let Some(stdout) = stdout else { return };
    let sh = sh.clone();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if line.is_empty() {
                continue;
            }
            let bars = parse_line(&line);
            if bars.is_empty() {
                continue;
            }
            *sh.bars.lock().unwrap() = bars;
            *sh.last_frame.lock().unwrap() = Some(Instant::now());
        }
        // Stream ended: cava is gone.
        *sh.bars.lock().unwrap() = Vec::new();
        *sh.last_frame.lock().unwrap() = None;
    });
}

fn stop_cava(sh: &Arc<Shared>) {
    let mut slot = sh.child.lock().unwrap();
    if let Some(mut child) = slot.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(slot);
    *sh.bars.lock().unwrap() = Vec::new();
    *sh.last_frame.lock().unwrap() = None;
}

/// Ask for the spectrum (true) or release it (false).
/// The media service drives this from the playback
/// state, exactly as shell.qml drove the original.
pub fn set_wanted(wanted: bool) {
    let sh = shared();
    sh.wanted.store(wanted, Ordering::Relaxed);
    if wanted {
        spawn_cava(sh);
    } else {
        stop_cava(sh);
    }
}

/// Keep a wanted cava alive across a crash: respawn
/// when the process died while still wanted. Called
/// from the media UI's slow tick.
pub fn reconcile() {
    let sh = shared();
    if !sh.wanted.load(Ordering::Relaxed) {
        return;
    }
    let dead = {
        let mut slot = sh.child.lock().unwrap();
        match slot.as_mut() {
            None => true,
            Some(child) => match child.try_wait() {
                Ok(Some(_)) => {
                    *slot = None;
                    true
                }
                Ok(None) => false,
                Err(_) => {
                    *slot = None;
                    true
                }
            },
        }
    };
    if dead {
        spawn_cava(sh);
    }
}

/// The newest frame, magnitudes 0..1 (BAR_COUNT
/// entries). Empty when cava is not producing or its
/// last frame is over a second old.
pub fn bars() -> Vec<f32> {
    let sh = shared();
    let fresh = sh
        .last_frame
        .lock()
        .unwrap()
        .map(|t| t.elapsed() < Duration::from_secs(1))
        .unwrap_or(false);
    if !fresh {
        return Vec::new();
    }
    sh.bars.lock().unwrap().clone()
}
