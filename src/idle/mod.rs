//! The shell's own idle daemon, replacing hypridle: one small
//! thread on its own Wayland connection speaking
//! ext-idle-notify-v1, the same protocol hypridle uses. Three
//! stages mirror the old hypridle listeners: dim the screen,
//! lock, then suspend. Their timeouts live in state.json
//! (idle_dim, idle_lock, idle_suspend, in seconds, zero turns
//! a stage off) together with the Caffeine switch
//! (idle_caffeine), so the Settings page and the Control
//! Center tile write the same state the thread reads, and
//! changes apply within a few seconds with no config file
//! and no daemon restart. Caffeine alone is not restored:
//! start() forces the stored switch back off, so it lasts
//! for one session only. Locking before sleep stays with
//! the logind watcher in the lock module; this thread only
//! handles idle time.

use std::os::fd::{AsFd, AsRawFd};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
};

const STAGE_DIM: u32 = 0;
const STAGE_LOCK: u32 = 1;
const STAGE_SUSPEND: u32 = 2;

/// The stage timeouts and the Caffeine switch, with the
/// values Sahrul's hypridle ran with as the defaults.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Cfg {
    dim: u32,
    lock: u32,
    suspend: u32,
    caffeine: bool,
}

fn load_cfg() -> Cfg {
    let mut cfg = Cfg {
        dim: 150,
        lock: 300,
        suspend: 600,
        caffeine: false,
    };
    if let Ok(text) = std::fs::read_to_string(crate::state_json_path()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            let secs = |key: &str, cur: u32| v[key].as_u64().map(|n| n as u32).unwrap_or(cur);
            cfg.dim = secs("idle_dim", cfg.dim);
            cfg.lock = secs("idle_lock", cfg.lock);
            cfg.suspend = secs("idle_suspend", cfg.suspend);
            cfg.caffeine = v["idle_caffeine"].as_bool().unwrap_or(cfg.caffeine);
        }
    }
    cfg
}

/// Caffeine is a per-session switch: it never survives a
/// shell start. The stored flag is forced back off here,
/// before the idle thread's first read, so a shell that
/// starts at boot always begins with the idle stages armed
/// no matter how the previous session ended.
fn reset_caffeine_for_session() {
    let path = crate::state_json_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    if value["idle_caffeine"].as_bool() == Some(true) {
        value["idle_caffeine"] = serde_json::json!(false);
        let _ = std::fs::write(&path, value.to_string());
    }
}

fn spawn(program: &str, args: &[&str]) {
    let _ = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

struct IdleState {
    notifier: Option<ExtIdleNotifierV1>,
    seat: Option<wl_seat::WlSeat>,
    active: Vec<ExtIdleNotificationV1>,
    applied: Option<Cfg>,
    dimmed: bool,
}

fn on_idle(state: &mut IdleState, stage: u32) {
    match stage {
        STAGE_DIM => {
            if !state.dimmed {
                state.dimmed = true;
                spawn("brightnessctl", &["-s", "set", "10"]);
            }
        }
        STAGE_LOCK => crate::lock::spawn_lock(),
        STAGE_SUSPEND => spawn("systemctl", &["suspend"]),
        _ => {}
    }
}

fn on_resumed(state: &mut IdleState, stage: u32) {
    if stage == STAGE_DIM && state.dimmed {
        state.dimmed = false;
        spawn("brightnessctl", &["-r"]);
    }
}

/// Rebuild the registered notifications whenever the stored
/// configuration changes. Recreating them restarts their idle
/// clocks, which is why this only runs on an actual change;
/// the loop wakes every few seconds to look.
fn reconcile(state: &mut IdleState, qh: &QueueHandle<IdleState>) {
    let cfg = load_cfg();
    if state.applied == Some(cfg) {
        return;
    }
    let (Some(notifier), Some(seat)) = (&state.notifier, &state.seat) else {
        return;
    };
    state.applied = Some(cfg);
    for n in state.active.drain(..) {
        n.destroy();
    }
    if cfg.caffeine {
        if state.dimmed {
            state.dimmed = false;
            spawn("brightnessctl", &["-r"]);
        }
        return;
    }
    for (stage, secs) in [
        (STAGE_DIM, cfg.dim),
        (STAGE_LOCK, cfg.lock),
        (STAGE_SUSPEND, cfg.suspend),
    ] {
        if secs > 0 {
            let n = notifier.get_idle_notification(secs * 1000, seat, qh, stage);
            state.active.push(n);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for IdleState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_seat" => {
                    state.seat = Some(
                        registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ()),
                    );
                }
                "ext_idle_notifier_v1" => {
                    state.notifier = Some(
                        registry.bind::<ExtIdleNotifierV1, _, _>(name, version.min(2), qh, ()),
                    );
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for IdleState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for IdleState {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, u32> for IdleState {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        stage: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => on_idle(state, *stage),
            ext_idle_notification_v1::Event::Resumed => on_resumed(state, *stage),
            _ => {}
        }
    }
}

/// Start the idle thread. Every failure path simply ends the
/// thread: the shell keeps running, only idle handling is
/// lost, and hypridle remains installed as the fallback.
pub(crate) fn start() {
    reset_caffeine_for_session();
    std::thread::spawn(|| {
        let Ok(conn) = Connection::connect_to_env() else {
            return;
        };
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let mut state = IdleState {
            notifier: None,
            seat: None,
            active: Vec::new(),
            applied: None,
            dimmed: false,
        };
        let _registry = conn.display().get_registry(&qh, ());
        if queue.roundtrip(&mut state).is_err() {
            return;
        }
        if state.notifier.is_none() || state.seat.is_none() {
            eprintln!("jml-shell idle: ext-idle-notify is not available");
            return;
        }
        loop {
            if queue.dispatch_pending(&mut state).is_err() {
                break;
            }
            reconcile(&mut state, &qh);
            if conn.flush().is_err() {
                break;
            }
            let Some(guard) = queue.prepare_read() else {
                continue;
            };
            let mut fds = [libc::pollfd {
                fd: conn.as_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            }];
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 1, 5000) };
            if n > 0 && fds[0].revents & libc::POLLIN != 0 {
                if guard.read().is_err() {
                    break;
                }
            } else {
                drop(guard);
            }
        }
    });
}
