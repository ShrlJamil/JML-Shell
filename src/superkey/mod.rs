//! Tap-Super detection, owned by the shell.
//!
//! The start menu is meant to open on a bare Super
//! tap, the way the Windows key behaves. Hyprland
//! 0.57's Lua binds turned out to never dispatch a
//! bind whose key is Super itself — verified
//! exhaustively on 2026-12-05: keysym and keycode
//! forms, press and release, all registered cleanly
//! and none ever fired, while an evdev capture showed
//! both keyboards sending textbook KEY_LEFTMETA
//! press/release pairs and Super-as-modifier combos
//! (Super+Return) working perfectly. So the shell
//! watches the keyboards itself, passively (no grab:
//! the compositor still receives every event), and
//! reports a tap when Super goes down and back up
//! alone — no other key in between, under half a
//! second. Any intervening press makes it a combo
//! and spoils the tap, so Super+Return and friends
//! behave exactly as before.
//!
//! The same watcher also reports pointer button
//! presses on a second channel. A press is not a
//! gesture; it exists so open panels can close when
//! a press lands outside them (see panels.rs),
//! including presses on surfaces that never take key
//! focus, like the wallpaper. Pointers therefore
//! join the device set beside the keyboards.
//!
//! Reading /dev/input needs the input group, which
//! the user has; if no keyboard can be opened the
//! service simply stays silent.

use std::collections::HashSet;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;
const BTN_LEFT: u16 = 0x110;
const BTN_TOUCH: u16 = 0x14a;
const EV_KEY: u16 = 0x01;
const TAP_MAX: Duration = Duration::from_millis(500);

static TAPS: OnceLock<async_channel::Receiver<()>> = OnceLock::new();

/// The tap receiver, once start() has run. The main
/// thread drains it and toggles the start menu.
pub fn taps() -> Option<async_channel::Receiver<()>> {
    TAPS.get().cloned()
}

static PRESSES: OnceLock<async_channel::Receiver<(i32, i32)>> = OnceLock::new();

/// The press receiver, once start() has run. Each press
/// carries the pointer position read in this watcher
/// thread at the moment of the press: reading it later on
/// the main thread raced the click's own effects, so a
/// press on a notification's close button was judged
/// after the card (and the panel under it) had already
/// shrunk away from the pointer. The main thread drains
/// it and closes the panels a press landed outside of
/// (see panels.rs).
pub fn presses() -> Option<async_channel::Receiver<(i32, i32)>> {
    PRESSES.get().cloned()
}

/// The device's EV_KEY capability bitmap, read with
/// EVIOCGBIT: 128 bytes cover every key and button
/// code the shell listens for.
fn key_bitmap(file: &std::fs::File) -> Option<[u8; 128]> {
    use std::os::unix::io::AsRawFd;
    // EVIOCGBIT(EV_KEY, 128 bytes of bitmap):
    // _IOC(_IOC_READ, 'E', 0x20 + EV_KEY, len).
    let len: u32 = 128;
    let req: u64 = (2 << 30) | ((b'E' as u64) << 8) | (0x20 + EV_KEY as u64) | ((len as u64) << 16);
    let mut bits = [0u8; 128];
    let rc = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            req as libc::c_ulong,
            bits.as_mut_ptr() as *mut libc::c_void,
        )
    };
    if rc < 0 {
        return None;
    }
    Some(bits)
}

fn offers(bits: &[u8; 128], code: u16) -> bool {
    bits[(code / 8) as usize] & (1 << (code % 8)) != 0
}

/// True when a device offers EV_KEY with a meta key
/// in its capability bitmap (a real keyboard, as
/// opposed to the power button or a headset jack).
fn is_keyboard(file: &std::fs::File) -> bool {
    key_bitmap(file)
        .is_some_and(|bits| [KEY_LEFTMETA, KEY_RIGHTMETA].iter().any(|&c| offers(&bits, c)))
}

/// True when a device can report a pointer press
/// (a mouse, a touchpad, a touchscreen).
fn is_pointer(file: &std::fs::File) -> bool {
    key_bitmap(file)
        .is_some_and(|bits| [BTN_LEFT, BTN_TOUCH].iter().any(|&c| offers(&bits, c)))
}

/// Every input device the watcher listens to: the
/// keyboards (for taps) and the pointers (for
/// presses).
fn open_devices() -> Vec<std::fs::File> {
    let mut out = Vec::new();
    for i in 0..32 {
        let path = format!("/dev/input/event{i}");
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
        else {
            continue;
        };
        if is_keyboard(&file) || is_pointer(&file) {
            out.push(file);
        }
    }
    out
}

fn locked() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{s}/comm")) {
            if comm.trim() == "hyprlock" {
                return true;
            }
            if comm.trim() == "jml-shell" {
                if let Ok(cmd) = std::fs::read_to_string(format!("/proc/{s}/cmdline")) {
                    if cmd.split('\0').any(|a| a == "--lock") {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InputEvent {
    sec: i64,
    usec: i64,
    kind: u16,
    code: u16,
    value: i32,
}

/// One pass over the keyboards: poll, fold every key
/// event into the gesture state, report clean taps.
/// Runs for the life of the shell; the device set is
/// rescanned whenever poll goes quiet, so a keyboard
/// plugged in later joins without a restart.
fn watch(tx: async_channel::Sender<()>, press_tx: async_channel::Sender<(i32, i32)>) {
    let mut files = open_devices();
    let mut down: HashSet<u16> = HashSet::new();
    let mut candidate: Option<Instant> = None;
    let mut spoiled = false;
    let mut bufs: Vec<Vec<u8>> = Vec::new();

    loop {
        if files.is_empty() {
            std::thread::sleep(Duration::from_secs(2));
            files = open_devices();
            bufs = files.iter().map(|_| Vec::new()).collect();
            continue;
        }
        if bufs.len() != files.len() {
            bufs = files.iter().map(|_| Vec::new()).collect();
        }
        let mut fds: Vec<libc::pollfd> = files
            .iter()
            .map(|f| {
                use std::os::unix::io::AsRawFd;
                libc::pollfd {
                    fd: f.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                }
            })
            .collect();
        let rc = unsafe {
            libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 2000)
        };
        if rc == 0 {
            // Quiet stretch: rescan for hotplugged
            // keyboards (a changed count rebuilds the
            // set; an unchanged one costs one probe).
            let now = open_devices();
            if now.len() != files.len() {
                files = now;
                bufs = files.iter().map(|_| Vec::new()).collect();
                down.clear();
                candidate = None;
            }
            continue;
        }
        if rc < 0 {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        // Devices that died since they were opened
        // (a keyboard re-enumerating under a new
        // event node is the common case) have to
        // leave the set in this pass: a dead fd makes
        // poll return instantly every time, so the
        // quiet-stretch rescan above never runs and
        // the loop would spin on the corpse.
        let mut dead: Vec<usize> = Vec::new();
        for (i, pfd) in fds.iter().enumerate() {
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                dead.push(i);
                continue;
            }
            if pfd.revents & libc::POLLIN == 0 {
                continue;
            }
            let mut chunk = [0u8; 24 * 64];
            let n = match files[i].read(&mut chunk) {
                Ok(n) if n > 0 => n,
                Ok(_) => {
                    dead.push(i);
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(_) => {
                    dead.push(i);
                    continue;
                }
            };
            bufs[i].extend_from_slice(&chunk[..n]);
            let evsize = std::mem::size_of::<InputEvent>();
            while bufs[i].len() >= evsize {
                let raw: Vec<u8> = bufs[i].drain(..evsize).collect();
                let ev: InputEvent =
                    unsafe { std::ptr::read(raw.as_ptr() as *const InputEvent) };
                if ev.kind != EV_KEY {
                    continue;
                }
                if ev.value == 1 && (ev.code == BTN_LEFT || ev.code == BTN_TOUCH) {
                    if let Some(pos) = crate::hypr::cursor_pos() {
                        let _ = press_tx.try_send(pos);
                    }
                }
                let is_meta = ev.code == KEY_LEFTMETA || ev.code == KEY_RIGHTMETA;
                match ev.value {
                    1 => {
                        if is_meta {
                            if down.is_empty() && candidate.is_none() {
                                candidate = Some(Instant::now());
                                spoiled = false;
                            } else {
                                spoiled = true;
                            }
                        } else if candidate.is_some() {
                            spoiled = true;
                        }
                        down.insert(ev.code);
                    }
                    0 => {
                        down.remove(&ev.code);
                        if is_meta {
                            if let Some(since) = candidate.take() {
                                if !spoiled && since.elapsed() <= TAP_MAX && !locked() {
                                    let _ = tx.try_send(());
                                }
                            }
                            spoiled = false;
                        }
                    }
                    _ => {}
                }
            }
        }
        if !dead.is_empty() {
            for i in dead.into_iter().rev() {
                files.remove(i);
                if i < bufs.len() {
                    bufs.remove(i);
                }
            }
            // The same reset as the rescan path: a
            // vanished keyboard may have been holding
            // keys in `down`.
            down.clear();
            candidate = None;
        }
    }
}

pub fn start() {
    let (tx, rx) = async_channel::bounded::<()>(1);
    if TAPS.set(rx).is_err() {
        return;
    }
    let (press_tx, press_rx) = async_channel::bounded::<(i32, i32)>(8);
    if PRESSES.set(press_rx).is_err() {
        return;
    }
    std::thread::Builder::new()
        .name("jml-superkey".into())
        .spawn(move || watch(tx, press_tx))
        .ok();
}
