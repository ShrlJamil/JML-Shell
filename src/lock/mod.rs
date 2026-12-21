//! Built-in session lock, run as `jml-shell --lock`.
//!
//! A separate short-lived process from the same binary. It speaks
//! ext-session-lock-v1 directly over wayland-client, renders with
//! cairo and pango into wl_shm buffers, and checks the password
//! against PAM on a worker thread so the render loop never blocks.
//! While the session is unlocked none of this runs: no surface, no
//! timer and no thread exists until a lock is actually requested.
//!
//! The background is the active wallpaper, dimmed without blur.
//! The primary output (eDP-1 when present) carries the full UI:
//! a sign-in section on the left (avatar, username, password
//! pill) and the clock on the right, with a bottom bar holding
//! the layout indicator and the clickable power actions. Every
//! other output shows only the dimmed wallpaper. If this process dies while locked the
//! compositor keeps the session locked, so the code path here is
//! deliberately small and isolated from the rest of the shell.

use std::ffi::CString;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pangocairo::cairo::{Context as CairoContext, Format, ImageSurface};
use wayland_client::{
    delegate_noop,
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{self, Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1},
};
use xkbcommon::xkb;

/// PAM service whose stack performs the password check. This is
/// the "login" service on purpose: it exists on every system,
/// and its auth stack is exactly what /etc/pam.d/hyprlock used
/// to include, so the check behaves the same without depending
/// on the hyprlock package being installed. Depending on that
/// file was a lockout trap on a bare Hyprland install, where
/// PAM would fall back to the "other" service and deny every
/// password. A dedicated jml-shell service can replace this
/// later without code changes beyond this constant.
const PAM_SERVICE: &str = "login";
/// Black overlay strength over the wallpaper.
const DIM_ALPHA: f64 = 0.52;

/// The lockscreen's own preferences, read from state.json
/// when the lock process starts: the Settings Lock Screen
/// page writes them, and because the process is spawned
/// per lock, the next lock simply picks the new values up.
#[derive(Clone, Copy)]
struct LockPrefs {
    dim_alpha: f64,
    show_avatar: bool,
    show_power: bool,
    hour12: bool,
}

fn load_prefs() -> LockPrefs {
    let mut prefs = LockPrefs {
        dim_alpha: DIM_ALPHA,
        show_avatar: true,
        show_power: true,
        hour12: false,
    };
    if let Ok(text) = std::fs::read_to_string(crate::state_json_path()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(n) = v["lock_dim"].as_u64() {
                prefs.dim_alpha = (n.min(100) as f64) / 100.0;
            }
            if let Some(b) = v["lock_show_avatar"].as_bool() {
                prefs.show_avatar = b;
            }
            if let Some(b) = v["lock_show_power"].as_bool() {
                prefs.show_power = b;
            }
            if let Some(b) = v["lock_12h"].as_bool() {
                prefs.hour12 = b;
            }
        }
    }
    prefs
}
const MAX_PASSWORD: usize = 128;
/// How long the failure feedback (red ring, message, shake) lasts.
const FAIL_FEEDBACK: Duration = Duration::from_millis(1500);
const SHAKE_SPAN: Duration = Duration::from_millis(380);
/// How long a password mark takes to pop and rotate in.
const PW_POP_SPAN: Duration = Duration::from_millis(180);

/// The three small power actions offered as clickable buttons in
/// the corner of the primary output. They run unauthenticated by
/// the user's explicit choice, on par with the physical power
/// button. JML_LOCK_POWER_DRYRUN turns a click into a log line
/// for rig testing.
#[derive(Clone, Copy, PartialEq)]
enum PowerBtn {
    Suspend,
    Restart,
    Shutdown,
}

/// Everything clickable on the primary output: the three power
/// segments in the bottom bar and the pill's submit arrow.
/// Rectangles for hit testing are recorded by the draw itself,
/// so what is tested is exactly what was painted last.
#[derive(Clone, Copy, PartialEq)]
enum HoverTarget {
    Power(PowerBtn),
    Submit,
}

type HitArea = (HoverTarget, f64, f64, f64, f64);

impl PowerBtn {
    fn label(self) -> &'static str {
        match self {
            PowerBtn::Suspend => "Suspend",
            PowerBtn::Restart => "Restart",
            PowerBtn::Shutdown => "Shutdown",
        }
    }

    fn argv(self) -> (&'static str, &'static [&'static str]) {
        match self {
            PowerBtn::Suspend => ("systemctl", &["suspend"]),
            PowerBtn::Restart => ("systemctl", &["reboot"]),
            PowerBtn::Shutdown => ("systemctl", &["poweroff"]),
        }
    }
}

fn run_power(btn: PowerBtn) {
    let (prog, args) = btn.argv();
    if std::env::var_os("JML_LOCK_POWER_DRYRUN").is_some() {
        eprintln!("[lock] power dry-run: {prog} {args:?}");
        return;
    }
    let _ = std::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[derive(Clone, Copy, PartialEq)]
enum AuthState {
    Idle,
    Checking,
    Failed(Instant),
}

#[derive(Clone)]
struct UiSnapshot {
    time: String,
    date: String,
    username: String,
    initial: String,
    layout: String,
    hover: Option<HoverTarget>,
    pw_len: usize,
    pw_ages: Vec<f64>,
    auth: AuthState,
    caps_on: bool,
    shake_dx: f64,
}

struct Slot {
    _pool: WlShmPool,
    _fd: OwnedFd,
    buffer: WlBuffer,
    map: *mut u8,
    len: usize,
    w: i32,
    h: i32,
    busy: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.buffer.destroy();
        unsafe {
            libc::munmap(self.map as *mut libc::c_void, self.len);
        }
    }
}

struct Output {
    registry_name: u32,
    wl: WlOutput,
    name: String,
    geom: (i32, i32),
    alive: bool,
    surface: Option<WlSurface>,
    lock_surface: Option<ExtSessionLockSurfaceV1>,
    size: (i32, i32),
    slots: [Option<Slot>; 2],
    rendered_version: u64,
    rendered_size: (i32, i32),
}

impl Output {
    fn new(registry_name: u32, wl: WlOutput) -> Self {
        Self {
            registry_name,
            wl,
            name: String::new(),
            geom: (0, 0),
            alive: true,
            surface: None,
            lock_surface: None,
            size: (0, 0),
            slots: [None, None],
            rendered_version: 0,
            rendered_size: (0, 0),
        }
    }
    fn is_primary(&self, first_alive: bool) -> bool {
        self.name == "eDP-1" || (self.geom == (0, 0) && first_alive)
    }
}

#[derive(Clone, Copy)]
struct BufRef {
    out: usize,
    slot: usize,
}

struct Repeat {
    code: u32,
    next: Instant,
}

struct State {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    seat: Option<WlSeat>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    cursor_shape: Option<WpCursorShapeManagerV1>,
    cursor_device: Option<WpCursorShapeDeviceV1>,
    pointer_hover: Option<HoverTarget>,
    hit_areas: Vec<HitArea>,
    glyphs: LockGlyphs,
    prefs: LockPrefs,
    pointer_primary: bool,
    layout_name: String,
    xkb_keymap: Option<xkb::Keymap>,
    lock_manager: Option<ExtSessionLockManagerV1>,
    lock_obj: Option<ExtSessionLockV1>,
    locked: bool,
    should_exit: bool,
    exit_code: i32,
    outputs: Vec<Output>,
    xkb_ctx: xkb::Context,
    xkb_state: Option<xkb::State>,
    caps_on: bool,
    password: String,
    pw_born: Vec<Instant>,
    auth: AuthState,
    auth_tx: Sender<bool>,
    auth_rx: Receiver<bool>,
    username: String,
    repeat: Option<Repeat>,
    repeat_delay: Duration,
    repeat_interval: Duration,
    version: u64,
    last_clock: (String, String),
    wallpaper: Option<(ImageSurface, i32, i32)>,
    avatar: Option<(ImageSurface, i32, i32)>,
}

impl State {
    fn bump(&mut self) {
        self.version += 1;
    }
    fn snapshot(&self) -> UiSnapshot {
        let shake_dx = match self.auth {
            AuthState::Failed(t) => {
                let el = t.elapsed();
                if el < SHAKE_SPAN {
                    let p = el.as_secs_f64() / SHAKE_SPAN.as_secs_f64();
                    (el.as_secs_f64() * 55.0).sin() * 9.0 * (1.0 - p)
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };
        UiSnapshot {
            time: self.last_clock.0.clone(),
            date: self.last_clock.1.clone(),
            username: self.username.clone(),
            layout: self.layout_name.clone(),
            hover: self.pointer_hover,
            initial: self
                .username
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default(),
            pw_len: self.password.chars().count(),
            pw_ages: self
                .pw_born
                .iter()
                .map(|t| t.elapsed().as_secs_f64())
                .collect(),
            auth: self.auth,
            caps_on: self.caps_on,
            shake_dx,
        }
    }
    fn shaking(&self) -> bool {
        matches!(self.auth, AuthState::Failed(t) if t.elapsed() < SHAKE_SPAN)
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn dbg(start: Instant, what: &str) {
    if std::env::var_os("JML_LOCK_DEBUG").is_some() {
        eprintln!("jml-lock +{}ms {what}", start.elapsed().as_millis());
    }
}

pub fn run() -> ! {
    let boot = Instant::now();
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("jml-shell --lock: no Wayland connection: {e}");
            std::process::exit(1);
        }
    };
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    let _registry = conn.display().get_registry(&qh, ());

    let (auth_tx, auth_rx) = channel::<bool>();
    let prefs = load_prefs();
    let mut state = State {
        compositor: None,
        shm: None,
        seat: None,
        keyboard: None,
        pointer: None,
        cursor_shape: None,
        cursor_device: None,
        pointer_hover: None,
        hit_areas: Vec::new(),
        glyphs: LockGlyphs::empty(),
        prefs,
        pointer_primary: false,
        layout_name: String::new(),
        xkb_keymap: None,
        lock_manager: None,
        lock_obj: None,
        locked: false,
        should_exit: false,
        exit_code: 0,
        outputs: Vec::new(),
        xkb_ctx: xkb::Context::new(0),
        xkb_state: None,
        caps_on: false,
        password: String::new(),
        pw_born: Vec::new(),
        auth: AuthState::Idle,
        auth_tx,
        auth_rx,
        username: username(),
        repeat: None,
        repeat_delay: Duration::from_millis(600),
        repeat_interval: Duration::from_millis(40),
        version: 1,
        last_clock: clock_strings(prefs.hour12),
        wallpaper: None,
        avatar: None,
    };

    dbg(boot, "globals terkumpul");
    if queue.roundtrip(&mut state).is_err() {
        eprintln!("jml-shell --lock: registry roundtrip failed");
        std::process::exit(1);
    }
    // Decode the wallpaper before locking so the first frame is
    // already complete.
    state.wallpaper = load_wallpaper();
    state.avatar = load_avatar();
    state.glyphs = LockGlyphs::load();
    dbg(boot, "wallpaper siap");

    let Some(manager) = state.lock_manager.clone() else {
        eprintln!("jml-shell --lock: ext-session-lock is not available");
        std::process::exit(1);
    };
    if state.compositor.is_none() || state.shm.is_none() {
        eprintln!("jml-shell --lock: compositor or shm missing");
        std::process::exit(1);
    }
    state.lock_obj = Some(manager.lock(&qh, ()));
    // Create the lock surfaces right away instead of waiting for
    // the Locked event: the compositor confirms the lock only once
    // a surface has presented, so waiting for Locked first stalls
    // into its crashed-lockscreen fallback. The surfaces stay
    // uncommitted until their configure arrives.
    for idx in 0..state.outputs.len() {
        ensure_lock_surface(&mut state, &qh, idx);
    }
    dbg(boot, "lock() terkirim");

    loop {
        if queue.dispatch_pending(&mut state).is_err() {
            break;
        }
        state.poll_auth();
        state.poll_repeat();
        state.poll_clock();
        state.render_all(&qh);
        if conn.flush().is_err() {
            break;
        }
        if state.should_exit {
            break;
        }
        let timeout = state.next_timeout();
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut fds = [libc::pollfd {
            fd: conn.as_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        let ms = timeout
            .map(|d| d.as_millis().min(i32::MAX as u128) as i32)
            .unwrap_or(-1);
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 1, ms) };
        if n > 0 && fds[0].revents & libc::POLLIN != 0 {
            if guard.read().is_err() {
                break;
            }
        } else {
            drop(guard);
        }
    }
    std::process::exit(state.exit_code);
}

impl State {
    fn poll_auth(&mut self) {
        while let Ok(ok) = self.auth_rx.try_recv() {
            if ok {
                if let Some(lock) = &self.lock_obj {
                    lock.unlock_and_destroy();
                }
                self.should_exit = true;
                self.exit_code = 0;
            } else {
                self.auth = AuthState::Failed(Instant::now());
                self.password.clear();
                self.pw_born.clear();
                self.repeat = None;
                self.bump();
            }
        }
        if matches!(self.auth, AuthState::Failed(t) if t.elapsed() >= FAIL_FEEDBACK) {
            self.auth = AuthState::Idle;
            self.bump();
        }
    }

    fn poll_repeat(&mut self) {
        let Some(mut rep) = self.repeat.take() else {
            return;
        };
        if Instant::now() < rep.next {
            self.repeat = Some(rep);
            return;
        }
        if self.auth != AuthState::Idle {
            return;
        }
        if apply_key(self, rep.code, true) {
            rep.next = Instant::now() + self.repeat_interval;
            self.repeat = Some(rep);
        }
    }

    fn poll_clock(&mut self) {
        let now = clock_strings(self.prefs.hour12);
        if now != self.last_clock {
            self.last_clock = now;
            self.bump();
        }
    }

    fn next_timeout(&self) -> Option<Duration> {
        let mut best: Option<Duration> = None;
        let mut consider = |d: Duration, best: &mut Option<Duration>| {
            if best.map(|b| d < b).unwrap_or(true) {
                *best = Some(d);
            }
        };
        // Wake at the next minute boundary for the clock.
        if let Some(dt) = gtk4::glib::DateTime::now_local().ok() {
            let into_minute = Duration::from_secs(dt.seconds() as u64 % 60)
                + Duration::from_micros(dt.microsecond() as u64);
            consider(Duration::from_secs(60) - into_minute + Duration::from_millis(30), &mut best);
        }
        if self.auth == AuthState::Checking {
            consider(Duration::from_millis(60), &mut best);
        }
        if self.shaking() {
            consider(Duration::from_millis(16), &mut best);
        }
        if self
            .pw_born
            .iter()
            .any(|t| t.elapsed() < PW_POP_SPAN)
        {
            consider(Duration::from_millis(16), &mut best);
        }
        if matches!(self.auth, AuthState::Failed(t) if t.elapsed() < FAIL_FEEDBACK) {
            if let AuthState::Failed(t) = self.auth {
                consider(FAIL_FEEDBACK.saturating_sub(t.elapsed()), &mut best);
            }
        }
        if let Some(rep) = &self.repeat {
            consider(rep.next.saturating_duration_since(Instant::now()), &mut best);
        }
        best
    }
}

// ---------------------------------------------------------------------------
// Authentication (PAM on a worker thread)
// ---------------------------------------------------------------------------

fn username() -> String {
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if !pw.is_null() {
            if let Ok(s) = std::ffi::CStr::from_ptr((*pw).pw_name).to_str() {
                return s.to_owned();
            }
        }
    }
    std::env::var("USER").unwrap_or_else(|_| "user".to_string())
}

struct PasswordConversation {
    user: String,
    pass: String,
}

impl pam_client::ConversationHandler for PasswordConversation {
    fn prompt_echo_on(
        &mut self,
        _prompt: &std::ffi::CStr,
    ) -> Result<CString, pam_client::ErrorCode> {
        CString::new(self.user.clone()).map_err(|_| pam_client::ErrorCode::CONV_ERR)
    }
    fn prompt_echo_off(
        &mut self,
        _prompt: &std::ffi::CStr,
    ) -> Result<CString, pam_client::ErrorCode> {
        CString::new(self.pass.clone()).map_err(|_| pam_client::ErrorCode::CONV_ERR)
    }
    fn text_info(&mut self, _msg: &std::ffi::CStr) {}
    fn error_msg(&mut self, _msg: &std::ffi::CStr) {}
}

fn pam_authenticate(user: &str, pass: &str) -> bool {
    let conv = PasswordConversation {
        user: user.to_string(),
        pass: pass.to_string(),
    };
    let mut ctx = match pam_client::Context::new(PAM_SERVICE, Some(user), conv) {
        Ok(c) => c,
        Err(_) => return false,
    };
    ctx.authenticate(pam_client::Flag::NONE).is_ok()
}

fn submit_auth(state: &mut State) {
    if state.auth != AuthState::Idle || state.password.is_empty() {
        return;
    }
    state.auth = AuthState::Checking;
    state.repeat = None;
    state.bump();
    let tx = state.auth_tx.clone();
    let user = state.username.clone();
    let pass = state.password.clone();
    std::thread::spawn(move || {
        let ok = pam_authenticate(&user, &pass);
        let _ = tx.send(ok);
    });
}

// ---------------------------------------------------------------------------
// Keyboard input
// ---------------------------------------------------------------------------

const KEY_RETURN: u32 = 0xff0d;
const KEY_KP_ENTER: u32 = 0xff8d;
const KEY_BACKSPACE: u32 = 0xff08;
const KEY_ESCAPE: u32 = 0xff1b;

/// Applies one key press (real or repeated) to the password field.
/// Returns true when the key may auto-repeat.
fn apply_key(state: &mut State, code: u32, from_repeat: bool) -> bool {
    if state.auth != AuthState::Idle {
        return false;
    }
    let Some(xkb_state) = &state.xkb_state else {
        return false;
    };
    let kc = xkb::Keycode::from(code);
    let sym: u32 = xkb_state.key_get_one_sym(kc).into();
    match sym {
        KEY_RETURN | KEY_KP_ENTER => {
            if !from_repeat {
                submit_auth(state);
            }
            false
        }
        KEY_BACKSPACE => {
            state.pw_born.pop();
            if state.password.pop().is_some() {
                state.bump();
            }
            true
        }
        KEY_ESCAPE => {
            if !state.password.is_empty() {
                state.password.clear();
                state.pw_born.clear();
                state.bump();
            }
            false
        }
        _ => {
            let ctrl = xkb_state.mod_name_is_active("Control", xkb::STATE_MODS_EFFECTIVE);
            if ctrl && (sym == 0x75 || sym == 0x55) {
                // Ctrl+U clears the field, the usual lockscreen habit.
                if !state.password.is_empty() {
                    state.password.clear();
                state.pw_born.clear();
                    state.bump();
                }
                return false;
            }
            let text = xkb_state.key_get_utf8(kc);
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if !c.is_control() && state.password.chars().count() < MAX_PASSWORD {
                    state.password.push(c);
                    state.pw_born.push(Instant::now());
                    state.bump();
                    return true;
                }
            }
            false
        }
    }
}

fn primary_output(state: &State) -> Option<&Output> {
    let any_named = state.outputs.iter().any(|o| o.name == "eDP-1" && o.alive);
    state.outputs.iter().find(|o| {
        o.alive && (o.name == "eDP-1" || (!any_named && o.geom == (0, 0)))
    })
}

fn update_hover(state: &mut State, x: f64, y: f64) {
    let next = if state.pointer_primary {
        state.hit_areas.iter().find_map(|(target, hx, hy, hw, hh)| {
            (x >= *hx && x <= hx + hw && y >= *hy && y <= hy + hh)
                .then_some(*target)
        })
    } else {
        None
    };
    if next != state.pointer_hover {
        state.pointer_hover = next;
        state.bump();
    }
}

/// The layout name shown in the corner pill comes from the
/// keymap the compositor sent, following the effective group.
/// In Wayland a client cannot switch layouts itself, so this is
/// an indicator, never a switcher.
fn refresh_layout(state: &mut State) {
    let name = (|| {
        let xs = state.xkb_state.as_ref()?;
        let km = state.xkb_keymap.as_ref()?;
        let eff = xs.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        Some(km.layout_get_name(eff).to_string())
    })()
    .unwrap_or_default();
    if state.layout_name != name {
        state.layout_name = name;
        state.bump();
    }
}

fn refresh_caps(state: &mut State) {
    let Some(xkb_state) = &state.xkb_state else {
        return;
    };
    let on = xkb_state.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_EFFECTIVE);
    if on != state.caps_on {
        state.caps_on = on;
        state.bump();
    }
}

// ---------------------------------------------------------------------------
// Wayland dispatch
// ---------------------------------------------------------------------------

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore ExtSessionLockManagerV1);

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => {
                if std::env::var_os("JML_LOCK_DEBUG").is_some() {
                    eprintln!("jml-lock global: {interface} v{version}");
                }
                match interface.as_str() {
                "wl_compositor" => {
                    state.compositor =
                        Some(registry.bind::<WlCompositor, _, _>(name, version.min(6), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind::<WlShm, _, _>(name, 1, qh, ()));
                }
                "wl_seat" => {
                    state.seat = Some(registry.bind::<WlSeat, _, _>(name, version.min(5), qh, ()));
                }
                "wl_output" => {
                    let idx = state.outputs.len();
                    let wl = registry.bind::<WlOutput, _, _>(name, version.min(4), qh, idx);
                    state.outputs.push(Output::new(name, wl));
                    if state.lock_obj.is_some() {
                        ensure_lock_surface(state, qh, idx);
                    }
                }
                "wp_cursor_shape_manager_v1" => {
                    state.cursor_shape = Some(
                        registry.bind::<WpCursorShapeManagerV1, _, _>(name, version.min(1), qh, ()),
                    );
                }
                "ext_session_lock_manager_v1" => {
                    state.lock_manager = Some(
                        registry.bind::<ExtSessionLockManagerV1, _, _>(name, version, qh, ()),
                    );
                }
                _ => {}
                }
            },
            wl_registry::Event::GlobalRemove { name } => {
                for out in &mut state.outputs {
                    if out.registry_name == name {
                        out.alive = false;
                        out.lock_surface = None;
                        out.surface = None;
                        out.slots = [None, None];
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _proxy: &WlOutput,
        event: wl_output::Event,
        data: &usize,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(out) = state.outputs.get_mut(*data) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => out.name = name,
            wl_output::Event::Geometry { x, y, .. } => out.geom = (x, y),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            if let WEnum::Value(caps) = capabilities {
                if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                    state.keyboard = Some(seat.get_keyboard(qh, ()));
                }
                if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &WlKeyboard,
        event: wl_keyboard::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                if format == WEnum::Value(wl_keyboard::KeymapFormat::XkbV1) {
                    // The fd path maps the keymap exactly as the
                    // compositor sent it; the string path proved
                    // flaky (repeated parse errors in testing).
                    let keymap = unsafe {
                        xkb::Keymap::new_from_fd(
                            &state.xkb_ctx,
                            fd,
                            size as usize,
                            xkb::KEYMAP_FORMAT_TEXT_V1,
                            0,
                        )
                    };
                    match keymap {
                        Ok(Some(keymap)) => {
                            state.xkb_state = Some(xkb::State::new(&keymap));
                            state.xkb_keymap = Some(keymap);
                            refresh_caps(state);
                            refresh_layout(state);
                        }
                        _ => eprintln!("jml-shell --lock: keymap parse failed"),
                    }
                }
            }
            wl_keyboard::Event::Key { key, state: key_state, .. } => {
                let code = key + 8;
                let pressed = key_state == WEnum::Value(wl_keyboard::KeyState::Pressed);
                if let Some(xs) = &mut state.xkb_state {
                    xs.update_key(
                        xkb::Keycode::from(code),
                        if pressed {
                            xkb::KeyDirection::Down
                        } else {
                            xkb::KeyDirection::Up
                        },
                    );
                }
                if pressed {
                    if state.auth == AuthState::Idle {
                        let repeatable = apply_key(state, code, false);
                        state.repeat = if repeatable {
                            Some(Repeat {
                                code,
                                next: Instant::now() + state.repeat_delay,
                            })
                        } else {
                            None
                        };
                    }
                } else if state.repeat.as_ref().map(|r| r.code) == Some(code) {
                    state.repeat = None;
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(xs) = &mut state.xkb_state {
                    xs.update_mask(
                        mods_depressed,
                        mods_latched,
                        mods_locked,
                        0,
                        0,
                        group,
                    );
                }
                refresh_caps(state);
                refresh_layout(state);
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                if rate <= 0 {
                    state.repeat_delay = Duration::from_millis(u64::MAX / 2);
                    state.repeat_interval = Duration::from_millis(u64::MAX / 2);
                } else {
                    state.repeat_delay = Duration::from_millis(delay.max(0) as u64);
                    state.repeat_interval =
                        Duration::from_millis((1000 / rate.max(1)).max(1) as u64);
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                state.repeat = None;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.pointer_primary = primary_output(state)
                    .and_then(|o| o.surface.as_ref())
                    == Some(&surface);
                if state.cursor_device.is_none() {
                    if let (Some(mgr), Some(ptr)) =
                        (&state.cursor_shape, &state.pointer)
                    {
                        state.cursor_device = Some(mgr.get_pointer(ptr, qh, ()));
                    }
                }
                if let Some(dev) = &state.cursor_device {
                    dev.set_shape(serial, Shape::Default);
                }
                update_hover(state, surface_x, surface_y);
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                update_hover(state, surface_x, surface_y);
            }
            wl_pointer::Event::Leave { .. } => {
                state.pointer_primary = false;
                if state.pointer_hover.take().is_some() {
                    state.bump();
                }
            }
            wl_pointer::Event::Button {
                button,
                state: btn_state,
                ..
            } => {
                if button == 0x110
                    && btn_state == WEnum::Value(wl_pointer::ButtonState::Pressed)
                {
                    match state.pointer_hover {
                        Some(HoverTarget::Power(btn)) => run_power(btn),
                        Some(HoverTarget::Submit) => submit_auth(state),
                        None => {}
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WpCursorShapeManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &WpCursorShapeManagerV1,
        _: wp_cursor_shape_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WpCursorShapeDeviceV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &WpCursorShapeDeviceV1,
        _: wp_cursor_shape_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtSessionLockV1, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => {
                state.locked = true;
                if std::env::var_os("JML_LOCK_DEBUG").is_some() {
                    eprintln!("jml-lock event Locked diterima");
                }
                for idx in 0..state.outputs.len() {
                    ensure_lock_surface(state, qh, idx);
                }
            }
            ext_session_lock_v1::Event::Finished => {
                // The compositor ended the lock (or refused it, for
                // example because another client already holds it).
                state.should_exit = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        proxy: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        data: &usize,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                proxy.ack_configure(serial);
                if std::env::var_os("JML_LOCK_DEBUG").is_some() {
                    eprintln!("jml-lock configure {width}x{height}");
                }
                if let Some(out) = state.outputs.get_mut(*data) {
                    out.size = (width as i32, height as i32);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, BufRef> for State {
    fn event(
        state: &mut Self,
        _proxy: &WlBuffer,
        event: wayland_client::protocol::wl_buffer::Event,
        data: &BufRef,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if matches!(event, wayland_client::protocol::wl_buffer::Event::Release) {
            if let Some(out) = state.outputs.get_mut(data.out) {
                if let Some(slot) = &mut out.slots[data.slot] {
                    slot.busy = false;
                }
            }
        }
    }
}

fn ensure_lock_surface(state: &mut State, qh: &QueueHandle<State>, idx: usize) {
    let (Some(compositor), Some(lock)) = (&state.compositor, &state.lock_obj) else {
        return;
    };
    let Some(out) = state.outputs.get_mut(idx) else {
        return;
    };
    if !out.alive || out.lock_surface.is_some() {
        return;
    }
    let surface = compositor.create_surface(qh, ());
    let lock_surface = lock.get_lock_surface(&surface, &out.wl, qh, idx);
    // No initial commit here: unlike xdg-shell, a lock surface
    // must never be committed with a null buffer once configured
    // (the compositor raises the null_buffer protocol error and
    // drops the client). The first commit happens in render,
    // after configure + ack, with a real buffer attached.
    out.surface = Some(surface);
    out.lock_surface = Some(lock_surface);
    out.rendered_version = 0;
    out.rendered_size = (0, 0);
}

// ---------------------------------------------------------------------------
// Wallpaper
// ---------------------------------------------------------------------------

/// The account avatar from the standard ~/.face location (with
/// ~/.face.icon as the alternate spelling). Absent file means the
/// UI falls back to an initial letter, never to a broken image.
/// The bundled asset glyphs this UI shares with the shell's
/// power menu, rendered once from their SVG bytes into cairo
/// surfaces. Only their alpha is used: at draw time they are
/// painted as white masks, the same trick the shell uses to
/// tint them.
#[derive(Clone)]
struct LockGlyphs {
    lock: Option<(ImageSurface, i32, i32)>,
    suspend: Option<(ImageSurface, i32, i32)>,
    restart: Option<(ImageSurface, i32, i32)>,
    shutdown: Option<(ImageSurface, i32, i32)>,
}

impl LockGlyphs {
    fn empty() -> Self {
        Self {
            lock: None,
            suspend: None,
            restart: None,
            shutdown: None,
        }
    }

    fn load() -> Self {
        Self {
            lock: load_glyph("lock"),
            suspend: load_glyph("moon"),
            restart: load_glyph("reboot"),
            shutdown: load_glyph("power"),
        }
    }
}

fn load_glyph(name: &str) -> Option<(ImageSurface, i32, i32)> {
    let bytes = crate::control_center::glyph_bytes(name)?;
    let stream = gtk4::gio::MemoryInputStream::from_bytes(
        &gtk4::glib::Bytes::from_static(bytes),
    );
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        96,
        96,
        true,
        Option::<&gtk4::gio::Cancellable>::None,
    )
    .ok()?;
    let pixbuf = if pixbuf.has_alpha() {
        pixbuf
    } else {
        pixbuf.add_alpha(false, 0, 0, 0).ok()?
    };
    pixbuf_to_surface(&pixbuf)
}

/// One password progress mark: the start menu icon's centre
/// sparkle, a solid concave star, drawn with the given point
/// count at the given rotation. The waist ratio matches the
/// original mark, so four, six, and eight points read as one
/// family at one size.
fn draw_pw_mark(
    cr: &CairoContext,
    cx: f64,
    cy: f64,
    size: f64,
    points: usize,
    rot: f64,
    color: (f64, f64, f64),
    alpha: f64,
) {
    if size <= 0.5 {
        return;
    }
    let outer = size / 2.0;
    let waist = outer * 0.30;
    cr.set_source_rgba(color.0, color.1, color.2, 0.95 * alpha);
    for k in 0..points * 2 {
        let a = rot - std::f64::consts::FRAC_PI_2
            + k as f64 * std::f64::consts::PI / points as f64;
        let r = if k % 2 == 0 { outer } else { waist };
        let (x, y) = (cx + a.cos() * r, cy + a.sin() * r);
        if k == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    cr.close_path();
    let _ = cr.fill();
}

/// Paints one bundled glyph as a white mask centred on (cx, cy)
/// at the given optical size.
fn paint_glyph(
    cr: &CairoContext,
    glyph: &Option<(ImageSurface, i32, i32)>,
    cx: f64,
    cy: f64,
    size: f64,
    alpha: f64,
) {
    let Some((img, iw, ih)) = glyph else {
        return;
    };
    let scale = size / (*iw as f64).max(*ih as f64);
    cr.save();
    cr.translate(
        cx - *iw as f64 * scale / 2.0,
        cy - *ih as f64 * scale / 2.0,
    );
    cr.scale(scale, scale);
    cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
    let _ = cr.mask_surface(img, 0.0, 0.0);
    cr.restore();
}

fn load_avatar() -> Option<(ImageSurface, i32, i32)> {
    let home = std::env::var_os("HOME")?;
    for name in [".face", ".face.icon"] {
        let path = std::path::Path::new(&home).join(name);
        if let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file(&path) {
            return pixbuf_to_surface(&pixbuf);
        }
    }
    None
}

fn load_wallpaper() -> Option<(ImageSurface, i32, i32)> {
    let path = crate::wallpaper::saved_path().or_else(crate::start_menu::wallpaper_path)?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file(&path).ok()?;
    pixbuf_to_surface(&pixbuf)
}

fn pixbuf_to_surface(
    pixbuf: &gtk4::gdk_pixbuf::Pixbuf,
) -> Option<(ImageSurface, i32, i32)> {
    let (iw, ih) = (pixbuf.width(), pixbuf.height());
    let bytes = pixbuf.read_pixel_bytes();
    let src: &[u8] = &bytes;
    let src_stride = pixbuf.rowstride() as usize;
    let channels = if pixbuf.has_alpha() { 4 } else { 3 };
    let mut surface = ImageSurface::create(Format::ARgb32, iw, ih).ok()?;
    let stride = surface.stride() as usize;
    {
        let mut data = surface.data().ok()?;
        for y in 0..ih as usize {
            for x in 0..iw as usize {
                let s0 = y * src_stride + x * channels;
                let d0 = y * stride + x * 4;
                // Pixbuf stores RGB(A); cairo ARgb32 in memory is
                // B, G, R, A on little-endian. Wallpapers are
                // opaque, so premultiplication is a no-op here.
                data[d0] = src[s0 + 2];
                data[d0 + 1] = src[s0 + 1];
                data[d0 + 2] = src[s0];
                data[d0 + 3] = if channels == 4 { src[s0 + 3] } else { 255 };
            }
        }
    }
    surface.flush();
    Some((surface, iw, ih))
}

fn clock_strings(hour12: bool) -> (String, String) {
    let Ok(dt) = gtk4::glib::DateTime::now_local() else {
        return (String::new(), String::new());
    };
    let time = if hour12 {
        let h = dt
            .format("%I:%M")
            .map(|g| g.as_str().to_string())
            .unwrap_or_default();
        let ap = dt
            .format("%p")
            .map(|g| g.as_str().to_string())
            .unwrap_or_default();
        format!("{h} {ap}")
    } else {
        dt.format("%H:%M")
            .map(|g| g.as_str().to_string())
            .unwrap_or_default()
    };
    let date = dt
        .format("%a, %b %-d, %Y")
        .map(|g| g.as_str().to_string())
        .unwrap_or_default();
    (time, date)
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn make_slot(
    shm: &WlShm,
    qh: &QueueHandle<State>,
    out_idx: usize,
    slot_idx: usize,
    w: i32,
    h: i32,
) -> Option<Slot> {
    let stride = w * 4;
    let len = (stride * h) as usize;
    let name = CString::new("jml-lock").ok()?;
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    if unsafe { libc::ftruncate(fd, len as libc::off_t) } != 0 {
        unsafe { libc::close(fd) };
        return None;
    }
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if map == libc::MAP_FAILED {
        unsafe { libc::close(fd) };
        return None;
    }
    let owned: OwnedFd = unsafe { OwnedFd::from_raw_fd(fd) };
    let pool = shm.create_pool(owned.as_fd(), len as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        w,
        h,
        stride,
        wl_shm::Format::Argb8888,
        qh,
        BufRef {
            out: out_idx,
            slot: slot_idx,
        },
    );
    Some(Slot {
        _pool: pool,
        _fd: owned,
        buffer,
        map: map as *mut u8,
        len,
        w,
        h,
        busy: false,
    })
}

impl State {
    fn render_all(&mut self, qh: &QueueHandle<State>) {
        let prefs = self.prefs;
        // Not gated on the Locked event: presenting the first
        // buffer is what makes the compositor confirm the lock.
        // render_output skips surfaces that are not configured yet.
        // The primary output is eDP-1 when present, else the first
        // output at the layout origin, else simply the first one.
        let any_named = self.outputs.iter().any(|o| o.name == "eDP-1" && o.alive);
        let primary_idx = self
            .outputs
            .iter()
            .position(|o| o.alive && (o.name == "eDP-1" || (!any_named && o.geom == (0, 0))))
            .or_else(|| self.outputs.iter().position(|o| o.alive));
        let snap = self.snapshot();
        let wallpaper = self.wallpaper.clone();
        let avatar = self.avatar.clone();
        let glyphs = self.glyphs.clone();
        let mut hit = std::mem::take(&mut self.hit_areas);
        for idx in 0..self.outputs.len() {
            let primary = Some(idx) == primary_idx;
            render_output(self, qh, idx, primary, &snap, &wallpaper, &avatar, &glyphs, prefs, &mut hit);
        }
        self.hit_areas = hit;
        if self.shaking()
            || self
                .pw_born
                .iter()
                .any(|t| t.elapsed() < PW_POP_SPAN)
        {
            // The shake and the password pop animate
            // continuously; force the next loop iteration to
            // redraw by keeping the version ahead.
            self.bump();
        }
    }
}

fn render_output(
    state: &mut State,
    qh: &QueueHandle<State>,
    idx: usize,
    primary: bool,
    snap: &UiSnapshot,
    wallpaper: &Option<(ImageSurface, i32, i32)>,
    avatar: &Option<(ImageSurface, i32, i32)>,
    glyphs: &LockGlyphs,
    prefs: LockPrefs,
    hit: &mut Vec<HitArea>,
) {
    let Some(shm) = state.shm.clone() else {
        return;
    };
    let version = state.version;
    let Some(out) = state.outputs.get_mut(idx) else {
        return;
    };
    if !out.alive || out.lock_surface.is_none() || out.surface.is_none() {
        return;
    }
    let (w, h) = out.size;
    if w <= 0 || h <= 0 {
        return;
    }
    let resized = out.rendered_size != (w, h);
    if !resized && out.rendered_version == version {
        return;
    }
    if resized {
        out.slots = [None, None];
        out.rendered_size = (w, h);
    }
    let slot_idx = if out.slots[0].as_ref().map(|s| !s.busy).unwrap_or(true) {
        0
    } else if out.slots[1].as_ref().map(|s| !s.busy).unwrap_or(true) {
        1
    } else {
        return; // both buffers still held by the compositor
    };
    if out.slots[slot_idx].is_none() {
        out.slots[slot_idx] = make_slot(&shm, qh, idx, slot_idx, w, h);
        if out.slots[slot_idx].is_none() {
            return;
        }
    }
    let slot = out.slots[slot_idx].as_mut().unwrap();
    let drawn = draw_into(slot, primary, snap, wallpaper, avatar, glyphs, prefs, hit);
    if !drawn {
        return;
    }
    slot.busy = true;
    if std::env::var_os("JML_LOCK_DEBUG").is_some() && out.rendered_version == 0 {
        eprintln!("jml-lock frame pertama ter-commit");
    }
    let surface = out.surface.as_ref().unwrap();
    surface.attach(Some(&slot.buffer), 0, 0);
    surface.damage_buffer(0, 0, w, h);
    surface.commit();
    out.rendered_version = version;
}

fn draw_into(
    slot: &mut Slot,
    primary: bool,
    snap: &UiSnapshot,
    wallpaper: &Option<(ImageSurface, i32, i32)>,
    avatar: &Option<(ImageSurface, i32, i32)>,
    glyphs: &LockGlyphs,
    prefs: LockPrefs,
    hit: &mut Vec<HitArea>,
) -> bool {
    let (w, h) = (slot.w, slot.h);
    let stride = w * 4;
    let surface = unsafe {
        ImageSurface::create_for_data_unsafe(slot.map, Format::ARgb32, w, h, stride)
    };
    let Ok(surface) = surface else {
        return false;
    };
    let Ok(cr) = CairoContext::new(&surface) else {
        return false;
    };
    let (fw, fh) = (w as f64, h as f64);

    // Background: the active wallpaper cover-fitted, or a plain
    // dark fill when no wallpaper could be decoded.
    match wallpaper {
        Some((wp, iw, ih)) => {
            let scale = (fw / *iw as f64).max(fh / *ih as f64);
            cr.save();
            cr.scale(scale, scale);
            let _ = cr.set_source_surface(
                wp,
                (fw / scale - *iw as f64) / 2.0,
                (fh / scale - *ih as f64) / 2.0,
            );
            let _ = cr.paint();
            cr.restore();
        }
        None => {
            cr.set_source_rgb(0.03, 0.04, 0.07);
            let _ = cr.paint();
        }
    }
    // Dim, no blur (locked design decision).
    cr.set_source_rgba(0.0, 0.0, 0.0, prefs.dim_alpha);
    let _ = cr.paint();

    if primary {
        draw_ui(&cr, fw, fh, snap, avatar, glyphs, prefs, hit);
    }
    surface.flush();
    true
}

fn text_width(cr: &CairoContext, text: &str, font: &str) -> f64 {
    let layout = pangocairo::functions::create_layout(cr);
    let desc = pangocairo::pango::FontDescription::from_string(font);
    layout.set_font_description(Some(&desc));
    layout.set_text(text);
    layout.size().0 as f64 / pangocairo::pango::SCALE as f64
}

/// Left-aligned single line of text, vertically centred on cy.
fn draw_left(
    cr: &CairoContext,
    text: &str,
    font: &str,
    x: f64,
    cy: f64,
    rgba: (f64, f64, f64, f64),
) {
    let layout = pangocairo::functions::create_layout(cr);
    let desc = pangocairo::pango::FontDescription::from_string(font);
    layout.set_font_description(Some(&desc));
    layout.set_text(text);
    let (_, ph) = layout.size();
    let scale = pangocairo::pango::SCALE as f64;
    cr.move_to(x, cy - ph as f64 / scale / 2.0);
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    pangocairo::functions::show_layout(cr, &layout);
}

/// A small keyboard outline for the layout segment of the bar.
fn draw_keyboard_glyph(cr: &CairoContext, cx: f64, cy: f64) {
    use std::f64::consts::PI;
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
    cr.set_line_width(1.3);
    rounded_rect(cr, cx - 10.0, cy - 7.0, 20.0, 14.0, 3.0);
    let _ = cr.stroke();
    for row in 0..2 {
        for col in 0..4 {
            cr.arc(
                cx - 6.0 + col as f64 * 4.0,
                cy - 2.6 + row as f64 * 4.2,
                0.95,
                0.0,
                2.0 * PI,
            );
            let _ = cr.fill();
        }
    }
    rounded_rect(cr, cx - 4.5, cy + 3.4, 9.0, 1.7, 0.85);
    let _ = cr.fill();
}

fn draw_ui(
    cr: &CairoContext,
    w: f64,
    h: f64,
    snap: &UiSnapshot,
    avatar: &Option<(ImageSurface, i32, i32)>,
    glyphs: &LockGlyphs,
    prefs: LockPrefs,
    hit: &mut Vec<HitArea>,
) {
    hit.clear();

    // Two sections side by side with open space between them and
    // no separator line: the sign-in section on the left and the
    // clock on the right. A frosted bar along the bottom carries
    // the layout indicator and the three power actions.
    let field_cx = w * 0.30;
    let clock_cx = w * 0.70;

    // ---- Sign-in section (shaken as one block on failure) ----
    cr.save();
    cr.translate(snap.shake_dx, 0.0);

    let avatar_r = (h * 0.058).clamp(30.0, 58.0);
    let avatar_cy = h * 0.40;
    let username_cy = avatar_cy + avatar_r + 34.0;
    if prefs.show_avatar {
    match avatar {
        Some((img, iw, ih)) => {
            let d = avatar_r * 2.0;
            let scale = (d / *iw as f64).max(d / *ih as f64);
            cr.save();
            cr.arc(field_cx, avatar_cy, avatar_r, 0.0, std::f64::consts::TAU);
            cr.clip();
            cr.scale(scale, scale);
            let _ = cr.set_source_surface(
                img,
                field_cx / scale - *iw as f64 / 2.0,
                avatar_cy / scale - *ih as f64 / 2.0,
            );
            let _ = cr.paint();
            cr.restore();
            cr.arc(field_cx, avatar_cy, avatar_r - 0.75, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
        }
        None => {
            cr.arc(field_cx, avatar_cy, avatar_r, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(0.14, 0.18, 0.26, 0.92);
            let _ = cr.fill();
            draw_centered(
                cr,
                &snap.initial,
                &format!("Roboto Bold {:.0}", avatar_r * 0.95),
                field_cx,
                avatar_cy,
                (1.0, 1.0, 1.0, 0.92),
            );
        }
    }
    draw_centered(
        cr,
        &snap.username,
        "Roboto Medium 19",
        field_cx,
        username_cy,
        (1.0, 1.0, 1.0, 0.95),
    );
    }

    // Password pill: frosted fill, a padlock at the left, a row
    // of progress marks left-aligned after it, and a circular
    // submit arrow at the right end.
    let pill_w = (w * 0.30).clamp(300.0, 430.0);
    let pill_h = 58.0;
    let pill_x = field_cx - pill_w / 2.0;
    let pill_y = if prefs.show_avatar {
        username_cy + 28.0
    } else {
        avatar_cy + 16.0
    };
    let pill_cy = pill_y + pill_h / 2.0;
    rounded_rect(cr, pill_x, pill_y, pill_w, pill_h, pill_h / 2.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
    let _ = cr.fill_preserve();
    let (ring, lw) = match snap.auth {
        AuthState::Failed(_) => ((0.96, 0.40, 0.40, 0.95), 1.8),
        AuthState::Checking => ((0.45, 0.68, 1.0, 0.95), 1.8),
        AuthState::Idle => ((1.0, 1.0, 1.0, 0.35), 1.2),
    };
    cr.set_source_rgba(ring.0, ring.1, ring.2, ring.3);
    cr.set_line_width(lw);
    let _ = cr.stroke();

    paint_glyph(cr, &glyphs.lock, pill_x + 27.0, pill_cy, 19.0, 0.92);
    let content_x = pill_x + 48.0;

    // Password progress as a row of sparkles: the four-point
    // star from the start menu icon, one shape at one size,
    // varied only by resting orientation in rotation, upright,
    // thirty degrees, sixty degrees. No empty hint slots.
    // Each mark pops in with a
    // slight overshoot. Past the
    // cap the row stays full, so the exact length of a
    // longer password is never displayed. During the failure
    // feedback the marks turn red together with the pill ring.
    const PW_SLOTS: usize = 12;
    let filled = snap.pw_len.min(PW_SLOTS);
    let submit_r = pill_h / 2.0 - 7.0;
    let submit_cx = pill_x + pill_w - pill_h / 2.0;
    let avail = (submit_cx - submit_r - 12.0) - content_x;
    let pitch = (avail / PW_SLOTS as f64).min(21.0);
    let mark = pitch * 0.92;
    let (mr, mg, mb) = match snap.auth {
        AuthState::Failed(_) => (1.0, 0.45, 0.45),
        _ => (1.0, 1.0, 1.0),
    };
    for i in 0..filled {
        let cx = content_x + i as f64 * pitch + pitch / 2.0;
        let age = snap.pw_ages.get(i).copied().unwrap_or(1.0);
        let p = (age / PW_POP_SPAN.as_secs_f64()).clamp(0.0, 1.0);
        // A quick pop with a slight overshoot, no rotation:
        // every animation frame redraws the whole lock
        // surface in software, so the span stays short.
        let back = 2.2;
        let q = p - 1.0;
        let scale = (1.0 + (back + 1.0) * q * q * q + back * q * q).max(0.0);
        let rot = [0.0_f64, 30.0, 60.0][i % 3].to_radians();
        draw_pw_mark(
            cr,
            cx,
            pill_cy,
            mark * scale,
            4,
            rot,
            (mr, mg, mb),
            0.35 + 0.65 * p,
        );
    }
    // Caret resting after the last mark.
    if filled < PW_SLOTS && snap.auth != AuthState::Checking {
        let caret_x = content_x + filled as f64 * pitch + pitch / 2.0;
        rounded_rect(cr, caret_x - 1.1, pill_cy - mark * 0.42, 2.2, mark * 0.84, 1.1);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.6);
        let _ = cr.fill();
    }

    // Submit arrow at the pill's right end.
    let submit_hovered = snap.hover == Some(HoverTarget::Submit);
    cr.arc(submit_cx, pill_cy, submit_r, 0.0, std::f64::consts::TAU);
    cr.set_source_rgba(1.0, 1.0, 1.0, if submit_hovered { 1.0 } else { 0.88 });
    let _ = cr.fill();
    cr.set_source_rgba(0.07, 0.13, 0.24, 0.95);
    cr.set_line_width(2.4);
    cr.set_line_cap(pangocairo::cairo::LineCap::Round);
    cr.move_to(submit_cx - 7.0, pill_cy);
    cr.line_to(submit_cx + 7.0, pill_cy);
    let _ = cr.stroke();
    cr.move_to(submit_cx + 1.5, pill_cy - 5.5);
    cr.line_to(submit_cx + 7.0, pill_cy);
    cr.line_to(submit_cx + 1.5, pill_cy + 5.5);
    let _ = cr.stroke();
    hit.push((
        HoverTarget::Submit,
        submit_cx - submit_r,
        pill_cy - submit_r,
        submit_r * 2.0,
        submit_r * 2.0,
    ));

    // Status line under the pill.
    let (status, color) = match snap.auth {
        AuthState::Failed(_) => (
            Some("Incorrect password"),
            (1.0, 0.58, 0.58, 0.95),
        ),
        AuthState::Checking => (Some("Verifying..."), (1.0, 1.0, 1.0, 0.65)),
        AuthState::Idle => {
            if snap.caps_on {
                (Some("Caps Lock is on"), (1.0, 1.0, 1.0, 0.65))
            } else {
                (None, (0.0, 0.0, 0.0, 0.0))
            }
        }
    };
    if let Some(text) = status {
        draw_centered(
            cr,
            text,
            "Roboto 14",
            field_cx,
            pill_y + pill_h + 30.0,
            color,
        );
    }
    cr.restore();

    // ---- Clock section ----
    let clock_size = (h * 0.17).clamp(64.0, 190.0);
    let clock_cy = h * 0.45;
    let clock_font = format!("Roboto Bold {clock_size:.0}");
    match snap.time.split_once(' ') {
        // 12-hour format: the AM or PM suffix rides
        // smaller, sitting on the digits' baseline.
        Some((main, suffix)) => {
            let suffix_size = clock_size * 0.30;
            let suffix_font = format!("Roboto Bold {suffix_size:.0}");
            let main_w = text_width(cr, main, &clock_font);
            let total = main_w + 12.0 + text_width(cr, suffix, &suffix_font);
            let x0 = clock_cx - total / 2.0;
            draw_left(cr, main, &clock_font, x0, clock_cy, (1.0, 1.0, 1.0, 1.0));
            draw_left(
                cr,
                suffix,
                &suffix_font,
                x0 + main_w + 12.0,
                clock_cy + clock_size * 0.32,
                (1.0, 1.0, 1.0, 1.0),
            );
        }
        None => {
            draw_centered(cr, &snap.time, &clock_font, clock_cx, clock_cy, (1.0, 1.0, 1.0, 1.0));
        }
    }
    let date_size = (clock_size * 0.19).clamp(13.0, 32.0);
    let date_cy = clock_cy + clock_size / 2.0 + 18.0 + date_size / 2.0;
    draw_centered(
        cr,
        &snap.date,
        &format!("Roboto {date_size:.0}"),
        clock_cx,
        date_cy,
        (1.0, 1.0, 1.0, 0.78),
    );

    // ---- Bottom bar: layout indicator and power actions ----
    let font = "Roboto 14";
    let kb_text = if snap.layout.is_empty() {
        "Keyboard".to_string()
    } else {
        snap.layout.clone()
    };
    let mut segs: Vec<(Option<PowerBtn>, f64)> = Vec::new();
    segs.push((None, 20.0 + 9.0 + text_width(cr, &kb_text, font)));
    if prefs.show_power {
        for btn in [PowerBtn::Suspend, PowerBtn::Restart, PowerBtn::Shutdown] {
            segs.push((Some(btn), 27.0 + text_width(cr, btn.label(), font)));
        }
    }
    let gap = 36.0;
    let pad = 26.0;
    let bar_h = 52.0;
    let bar_cy = h * 0.85;
    let total: f64 = segs.iter().map(|(_, sw)| sw).sum::<f64>()
        + gap * (segs.len() - 1) as f64
        + pad * 2.0;
    let bar_x = (w - total) / 2.0;
    let bar_y = bar_cy - bar_h / 2.0;
    rounded_rect(cr, bar_x, bar_y, total, bar_h, bar_h / 2.0);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.13);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    let mut x = bar_x + pad;
    for (kind, seg_w) in &segs {
        match kind {
            None => {
                draw_keyboard_glyph(cr, x + 10.0, bar_cy);
                draw_left(
                    cr,
                    &kb_text,
                    font,
                    x + 29.0,
                    bar_cy,
                    (1.0, 1.0, 1.0, 0.92),
                );
            }
            Some(btn) => {
                if snap.hover == Some(HoverTarget::Power(*btn)) {
                    rounded_rect(
                        cr,
                        x - 13.0,
                        bar_y + 7.0,
                        seg_w + 26.0,
                        bar_h - 14.0,
                        (bar_h - 14.0) / 2.0,
                    );
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
                    let _ = cr.fill();
                }
                let glyph = match btn {
                    PowerBtn::Suspend => &glyphs.suspend,
                    PowerBtn::Restart => &glyphs.restart,
                    PowerBtn::Shutdown => &glyphs.shutdown,
                };
                paint_glyph(cr, glyph, x + 9.0, bar_cy, 18.0, 0.95);
                draw_left(
                    cr,
                    btn.label(),
                    font,
                    x + 27.0,
                    bar_cy,
                    (1.0, 1.0, 1.0, 0.95),
                );
                hit.push((
                    HoverTarget::Power(*btn),
                    x - 13.0,
                    bar_y + 5.0,
                    seg_w + 26.0,
                    bar_h - 10.0,
                ));
            }
        }
        x += seg_w + gap;
    }
}

fn rounded_rect(cr: &CairoContext, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let tau = std::f64::consts::TAU;
    cr.new_path();
    cr.arc(x + w - r, y + r, r, -tau / 4.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, tau / 4.0);
    cr.arc(x + r, y + h - r, r, tau / 4.0, tau / 2.0);
    cr.arc(x + r, y + r, r, tau / 2.0, tau * 0.75);
    cr.close_path();
}

fn draw_centered(
    cr: &CairoContext,
    text: &str,
    font: &str,
    cx: f64,
    cy: f64,
    rgba: (f64, f64, f64, f64),
) {
    let layout = pangocairo::functions::create_layout(cr);
    let desc = pangocairo::pango::FontDescription::from_string(font);
    layout.set_font_description(Some(&desc));
    layout.set_text(text);
    let (pw, ph) = layout.size();
    let scale = pangocairo::pango::SCALE as f64;
    cr.move_to(cx - pw as f64 / scale / 2.0, cy - ph as f64 / scale / 2.0);
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    pangocairo::functions::show_layout(cr, &layout);
}

// ---------------------------------------------------------------------------
// Triggers, called from the main shell process
// ---------------------------------------------------------------------------

/// Starts the lock process from the main shell (power menu, IPC
/// command, logind watcher). A second lock is never started
/// while one is already running, and bursts inside three seconds
/// collapse into one, because a logind Lock signal and a menu
/// click can race. The child gets its own process group so it
/// survives the shell itself dying, which is the whole point of
/// locking from a separate process.
pub(crate) fn spawn_lock() {
    use std::os::unix::process::CommandExt as _;
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        *last = Some(Instant::now());
    }
    if lock_process_running() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let spawned = std::process::Command::new(exe)
        .arg("--lock")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn();
    if let Ok(mut child) = spawned {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn lock_process_running() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(comm) = std::fs::read_to_string(format!("/proc/{s}/comm")) else {
            continue;
        };
        if comm.trim() != "jml-shell" {
            continue;
        }
        if let Ok(cmd) = std::fs::read_to_string(format!("/proc/{s}/cmdline")) {
            if cmd.split('\0').any(|a| a == "--lock") {
                return true;
            }
        }
    }
    false
}

/// Watches logind from the main shell process: a Lock signal on
/// this session (loginctl lock-session, or any tool asking
/// logind to lock) and PrepareForSleep (so the session is locked
/// before it suspends) both start the lock process. Runs on its
/// own thread with its own main context. Every failure path
/// simply gives up: the power menu and IPC triggers keep working
/// without it.
/// The Settings Lock Screen switch for locking ahead of
/// sleep; read at signal time so a flip applies to the
/// next suspend without touching the watcher.
fn lock_before_sleep() -> bool {
    std::fs::read_to_string(crate::state_json_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["lock_before_sleep"].as_bool())
        .unwrap_or(true)
}

pub(crate) fn watch_logind() {
    std::thread::spawn(move || {
        use gtk4::gio;
        use gtk4::glib;
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let Ok(conn) = gio::bus_get_sync(
                gio::BusType::System,
                Option::<&gio::Cancellable>::None,
            ) else {
                return;
            };
            let Some(session_path) = logind_session_path(&conn) else {
                return;
            };
            let _lock_sub = conn.subscribe_to_signal(
                Some("org.freedesktop.login1"),
                Some("org.freedesktop.login1.Session"),
                Some("Lock"),
                Some(&session_path),
                None,
                gio::DBusSignalFlags::NONE,
                |_| spawn_lock(),
            );
            let _sleep_sub = conn.subscribe_to_signal(
                Some("org.freedesktop.login1"),
                Some("org.freedesktop.login1.Manager"),
                Some("PrepareForSleep"),
                Some("/org/freedesktop/login1"),
                None,
                gio::DBusSignalFlags::NONE,
                |sig| {
                    if sig.parameters.child_get::<bool>(0) {
                        if lock_before_sleep() {
                            spawn_lock();
                        }
                    } else {
                        // The wake half of hypridle's old
                        // after_sleep_cmd: screens back on.
                        crate::cmd_spawn("hyprctl", &["dispatch", "dpms", "on"]);
                    }
                },
            );
            let main_loop = glib::MainLoop::new(Some(&ctx), false);
            main_loop.run();
        });
    });
}

fn logind_session_path(conn: &gtk4::gio::DBusConnection) -> Option<String> {
    use gtk4::gio;
    use gtk4::glib;
    let session_id = std::env::var("XDG_SESSION_ID").ok()?;
    let reply = conn
        .call_sync(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "GetSession",
            Some(&glib::Variant::from(&(session_id,))),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            Option::<&gio::Cancellable>::None,
        )
        .ok()?;
    let child = reply.child_get::<glib::Variant>(0);
    child.str().map(str::to_string)
}
