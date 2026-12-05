//! Clipboard history, recorded by the shell itself.
//!
//! A dedicated thread owns a private Wayland connection
//! and speaks wlr-data-control: every new clipboard
//! selection is read once, classified (text or image),
//! and filed into a small bounded store. Nothing is
//! decoded or indexed in the background: text lives as
//! text, images live as files on disk, and the only
//! decode anywhere is the start menu page shrinking a
//! stored image to a thumbnail while it is open. (The
//! Quickshell launcher's file search froze this machine
//! with a permanently held recursive index; this service
//! is the opposite shape — a capped list, event-driven,
//! with all heavy work deferred to display time.)
//!
//! The store holds at most MAX_ENTRIES entries, newest
//! first, deduplicated by content hash: re-copying
//! something already in the list just moves it to the
//! top. Offers that advertise a password mime type are
//! never read at all. State persists under
//! ~/.local/share/jml-shell/clipboard/ (an index.json
//! plus one file per image entry), so the history
//! survives restarts.
//!
//! Copying an entry back also goes through the listener
//! thread: it owns the data source the compositor reads
//! from, and a self-read guard in the receive loop keeps
//! our own source's Send events flowing while we read
//! (reading a foreign offer blocks this thread, and our
//! own offers are served by it).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use wayland_client::protocol::{wl_registry, wl_seat, wl_seat::WlSeat};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self, ZwlrDataControlSourceV1},
};

const MAX_ENTRIES: usize = 50;
/// Clipboard payloads larger than this are drained and
/// dropped, never stored.
const MAX_READ: usize = 16 * 1024 * 1024;
/// Stored text is capped; the preview only ever shows a
/// line or two anyway.
const MAX_TEXT: usize = 20_000;

const TEXT_MIMES: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];
const IMAGE_MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/bmp", "image/gif"];

// ---------- entries and the store ----------

#[derive(Clone)]
pub enum ClipData {
    Text(String),
    Image { file: String, mime: String, bytes: u32 },
}

#[derive(Clone)]
pub struct ClipEntry {
    pub id: u64,
    pub pinned: bool,
    pub ts: i64,
    pub hash: u64,
    pub data: ClipData,
}

impl ClipEntry {
    /// The one-line summary the page shows.
    pub fn preview(&self) -> String {
        match &self.data {
            ClipData::Text(text) => {
                let line = text
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("");
                let mut out: String = line.chars().take(90).collect();
                if line.chars().count() > 90 {
                    out.push('…');
                }
                out
            }
            ClipData::Image { .. } => "Image".to_string(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct IndexEntry {
    id: u64,
    pinned: bool,
    ts: i64,
    hash: u64,
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bytes: Option<u32>,
}

struct Store {
    dir: PathBuf,
    entries: Vec<ClipEntry>,
    next_id: u64,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

impl Store {
    fn load(dir: PathBuf) -> Store {
        let mut store = Store {
            dir,
            entries: Vec::new(),
            next_id: 1,
        };
        let Ok(text) = std::fs::read_to_string(store.dir.join("index.json")) else {
            return store;
        };
        let Ok(index) = serde_json::from_str::<Vec<IndexEntry>>(&text) else {
            return store;
        };
        for item in index {
            store.next_id = store.next_id.max(item.id + 1);
            let data = match item.kind.as_str() {
                "text" => ClipData::Text(item.text.unwrap_or_default()),
                "image" => {
                    let (Some(file), Some(mime)) = (item.file, item.mime) else {
                        continue;
                    };
                    if !store.dir.join(&file).is_file() {
                        continue;
                    }
                    ClipData::Image {
                        file,
                        mime,
                        bytes: item.bytes.unwrap_or(0),
                    }
                }
                _ => continue,
            };
            store.entries.push(ClipEntry {
                id: item.id,
                pinned: item.pinned,
                ts: item.ts,
                hash: item.hash,
                data,
            });
        }
        store
    }

    fn persist(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let index: Vec<IndexEntry> = self
            .entries
            .iter()
            .map(|e| match &e.data {
                ClipData::Text(text) => IndexEntry {
                    id: e.id,
                    pinned: e.pinned,
                    ts: e.ts,
                    hash: e.hash,
                    kind: "text".to_string(),
                    text: Some(text.clone()),
                    file: None,
                    mime: None,
                    bytes: None,
                },
                ClipData::Image { file, mime, bytes } => IndexEntry {
                    id: e.id,
                    pinned: e.pinned,
                    ts: e.ts,
                    hash: e.hash,
                    kind: "image".to_string(),
                    text: None,
                    file: Some(file.clone()),
                    mime: Some(mime.clone()),
                    bytes: Some(*bytes),
                },
            })
            .collect();
        if let Ok(text) = serde_json::to_string(&index) {
            let _ = std::fs::write(self.dir.join("index.json"), text);
        }
    }

    fn remove_file(&self, entry: &ClipEntry) {
        if let ClipData::Image { file, .. } = &entry.data {
            let _ = std::fs::remove_file(self.dir.join(file));
        }
    }

    /// File new content. Returns true when the visible
    /// list changed (a new entry, or an old one bumped).
    fn add(&mut self, data: ClipData, hash: u64) -> bool {
        if let Some(pos) = self.entries.iter().position(|e| e.hash == hash) {
            if pos == 0 {
                self.entries[0].ts = crate::unix_now();
                self.persist();
                return false;
            }
            let mut entry = self.entries.remove(pos);
            entry.ts = crate::unix_now();
            self.entries.insert(0, entry);
            self.persist();
            return true;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.entries.insert(
            0,
            ClipEntry {
                id,
                pinned: false,
                ts: crate::unix_now(),
                hash,
                data,
            },
        );
        while self.entries.len() > MAX_ENTRIES {
            let victim = self
                .entries
                .iter()
                .rposition(|e| !e.pinned)
                .unwrap_or(self.entries.len() - 1);
            let removed = self.entries.remove(victim);
            self.remove_file(&removed);
        }
        self.persist();
        true
    }

    fn add_text(&mut self, text: &str) -> bool {
        let trimmed = text.trim_end_matches('\0');
        if trimmed.trim().is_empty() {
            return false;
        }
        let stored: String = trimmed.chars().take(MAX_TEXT).collect();
        let hash = fnv1a(stored.as_bytes());
        self.add(ClipData::Text(stored), hash)
    }

    fn add_image(&mut self, bytes: &[u8], mime: &str) -> bool {
        let hash = fnv1a(bytes);
        if self.entries.iter().any(|e| e.hash == hash) {
            // Let add() do the bump; it needs a payload,
            // and the file already exists for this hash's
            // entry, so hand it that entry's data.
            let existing = self
                .entries
                .iter()
                .find(|e| e.hash == hash)
                .map(|e| e.data.clone())
                .unwrap();
            return self.add(existing, hash);
        }
        let id = self.next_id;
        let ext = match mime {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/bmp" => "bmp",
            _ => "png",
        };
        let file = format!("img-{id}.{ext}");
        let _ = std::fs::create_dir_all(&self.dir);
        if std::fs::write(self.dir.join(&file), bytes).is_err() {
            return false;
        }
        self.add(
            ClipData::Image {
                file,
                mime: mime.to_string(),
                bytes: bytes.len() as u32,
            },
            hash,
        )
    }
}

// ---------- the service handle ----------

enum Command {
    CopyBack(u64),
}

pub struct ClipboardService {
    store: Arc<Mutex<Store>>,
    changed_tx: async_channel::Sender<()>,
    changed_rx: async_channel::Receiver<()>,
    cmd_tx: mpsc::Sender<Command>,
    wake: Arc<Mutex<std::fs::File>>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Arc<ClipboardService>>> = const { RefCell::new(None) };
}

/// Where the history lives on disk (the index plus one
/// file per image entry). The start menu page reads
/// thumbnails straight from here.
pub fn data_dir() -> PathBuf {
    gtk4::glib::home_dir().join(".local/share/jml-shell/clipboard")
}

fn active() -> Option<Arc<ClipboardService>> {
    ACTIVE.with(|slot| slot.borrow().clone())
}

/// Start the listener thread and register the service.
/// Called once from the shell's startup; a compositor
/// without wlr-data-control just leaves an empty history.
pub fn start() {
    let store = Arc::new(Mutex::new(Store::load(data_dir())));
    let (changed_tx, changed_rx) = async_channel::unbounded::<()>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
    let (wake_r, wake_w) = match make_pipe() {
        Some(pair) => pair,
        None => return,
    };
    let service = Arc::new(ClipboardService {
        store: store.clone(),
        changed_tx: changed_tx.clone(),
        changed_rx,
        cmd_tx,
        wake: Arc::new(Mutex::new(wake_w)),
    });
    ACTIVE.with(|slot| *slot.borrow_mut() = Some(service));
    std::thread::Builder::new()
        .name("jml-clipboard".to_string())
        .spawn(move || {
            listener_main(store, changed_tx, cmd_rx, wake_r);
        })
        .ok();
}

fn make_pipe() -> Option<(std::fs::File, std::fs::File)> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let read = unsafe { std::fs::File::from_raw_fd(fds[0]) };
    let write = unsafe { std::fs::File::from_raw_fd(fds[1]) };
    Some((read, write))
}

fn notify_changed(tx: &async_channel::Sender<()>) {
    let _ = tx.try_send(());
}

/// A receiver that fires whenever the history changes;
/// the start menu uses it to refresh an open page.
pub fn changes() -> Option<async_channel::Receiver<()>> {
    active().map(|s| s.changed_rx.clone())
}

/// The current history, newest first.
pub fn snapshot() -> Vec<ClipEntry> {
    active()
        .map(|s| s.store.lock().unwrap().entries.clone())
        .unwrap_or_default()
}

fn send_command(s: &Arc<ClipboardService>, cmd: Command) {
    if s.cmd_tx.send(cmd).is_ok() {
        if let Ok(mut wake) = s.wake.lock() {
            let _ = wake.write_all(&[1]);
        }
    }
}

/// Put an entry back on the clipboard (and bump it to
/// the top of the history, as a fresh copy would).
pub fn copy_back(id: u64) {
    let Some(s) = active() else { return };
    {
        let mut store = s.store.lock().unwrap();
        if let Some(pos) = store.entries.iter().position(|e| e.id == id) {
            let mut entry = store.entries.remove(pos);
            entry.ts = crate::unix_now();
            store.entries.insert(0, entry);
            store.persist();
        } else {
            return;
        }
    }
    notify_changed(&s.changed_tx);
    send_command(&s, Command::CopyBack(id));
}

pub fn delete(id: u64) {
    let Some(s) = active() else { return };
    {
        let mut store = s.store.lock().unwrap();
        if let Some(pos) = store.entries.iter().position(|e| e.id == id) {
            let removed = store.entries.remove(pos);
            store.remove_file(&removed);
            store.persist();
        }
    }
    notify_changed(&s.changed_tx);
}

pub fn set_pinned(id: u64, pinned: bool) {
    let Some(s) = active() else { return };
    {
        let mut store = s.store.lock().unwrap();
        if let Some(entry) = store.entries.iter_mut().find(|e| e.id == id) {
            entry.pinned = pinned;
            store.persist();
        }
    }
    notify_changed(&s.changed_tx);
}

/// Clear the history; pinned entries stay.
pub fn clear() {
    let Some(s) = active() else { return };
    {
        let mut store = s.store.lock().unwrap();
        let removed: Vec<ClipEntry> = store.entries.drain(..).collect();
        let (pinned, gone): (Vec<ClipEntry>, Vec<ClipEntry>) =
            removed.into_iter().partition(|e| e.pinned);
        for entry in &gone {
            store.remove_file(entry);
        }
        store.entries = pinned;
        store.persist();
    }
    notify_changed(&s.changed_tx);
}

// ---------- the listener thread ----------

struct OfferInfo {
    proxy: ZwlrDataControlOfferV1,
    mimes: Vec<String>,
}

struct LState {
    manager: Option<ZwlrDataControlManagerV1>,
    seat: Option<WlSeat>,
    device: Option<ZwlrDataControlDeviceV1>,
    offers: HashMap<wayland_client::backend::ObjectId, OfferInfo>,
    pending_read: Option<ZwlrDataControlOfferV1>,
    our_source: Option<ZwlrDataControlSourceV1>,
    send_data: Vec<(String, Vec<u8>)>,
    store: Arc<Mutex<Store>>,
    changed_tx: async_channel::Sender<()>,
}

delegate_noop!(LState: ignore ZwlrDataControlManagerV1);

fn maybe_create_device(st: &mut LState, qh: &QueueHandle<LState>) {
    if st.device.is_some() {
        return;
    }
    if let (Some(manager), Some(seat)) = (&st.manager, &st.seat) {
        st.device = Some(manager.get_data_device(seat, qh, ()));
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for LState {
    fn event(
        st: &mut Self,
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
                "zwlr_data_control_manager_v1" => {
                    st.manager = Some(registry.bind::<ZwlrDataControlManagerV1, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                "wl_seat" => {
                    st.seat = Some(registry.bind::<WlSeat, _, _>(name, 1, qh, ()));
                }
                _ => {}
            }
            maybe_create_device(st, qh);
        }
    }
}

impl Dispatch<WlSeat, ()> for LState {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for LState {
    fn event(
        st: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: zwlr_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_device_v1::Event::DataOffer { id } => {
                st.offers.insert(
                    id.id(),
                    OfferInfo {
                        proxy: id,
                        mimes: Vec::new(),
                    },
                );
            }
            zwlr_data_control_device_v1::Event::Selection { id } => {
                st.pending_read = id;
            }
            zwlr_data_control_device_v1::Event::PrimarySelection { .. } => {
                // The history tracks the clipboard
                // selection only, never the primary one.
            }
            _ => {}
        }
    }

    // data_offer carries a fresh offer object; without
    // this the client panics on the first selection.
    wayland_client::event_created_child!(LState, ZwlrDataControlDeviceV1, [
        0 => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for LState {
    fn event(
        st: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: zwlr_data_control_offer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event {
            if let Some(info) = st.offers.get_mut(&offer.id()) {
                info.mimes.push(mime_type);
            }
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for LState {
    fn event(
        st: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: zwlr_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                let bytes = st
                    .send_data
                    .iter()
                    .find(|(m, _)| *m == mime_type)
                    .or_else(|| st.send_data.first())
                    .map(|(_, b)| b.clone());
                if let Some(bytes) = bytes {
                    let mut file = std::fs::File::from(fd);
                    let _ = file.write_all(&bytes);
                }
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                if st
                    .our_source
                    .as_ref()
                    .map(|s| s.id() == source.id())
                    .unwrap_or(false)
                {
                    st.our_source = None;
                    st.send_data.clear();
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

/// Read one offer's payload. The event queue keeps being
/// dispatched while the read runs: our own data source
/// can only answer its Send events from this thread, and
/// a copy-back read would otherwise deadlock against
/// itself.
fn receive(
    conn: &Connection,
    queue: &mut EventQueue<LState>,
    st: &mut LState,
    offer: &ZwlrDataControlOfferV1,
    mime: &str,
) -> Option<Vec<u8>> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return None;
    }
    let read_fd = fds[0];
    let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    offer.receive(mime.to_string(), write_fd.as_fd());
    let _ = conn.flush();
    drop(write_fd);
    let mut out = Vec::new();
    let mut oversized = false;
    let mut idle_ms = 0;
    let result = loop {
        let mut pfd = libc::pollfd {
            fd: read_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let n = unsafe { libc::poll(&mut pfd, 1, 50) };
        let _ = queue.dispatch_pending(st);
        let _ = conn.flush();
        if n > 0 && pfd.revents & (libc::POLLIN | libc::POLLHUP) != 0 {
            let mut buf = [0u8; 65536];
            let got = unsafe {
                libc::read(
                    read_fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if got == 0 {
                break if oversized { None } else { Some(out) };
            }
            if got > 0 {
                idle_ms = 0;
                if out.len() + got as usize <= MAX_READ {
                    out.extend_from_slice(&buf[..got as usize]);
                } else {
                    // Oversized: keep draining so the
                    // writer never blocks, but store
                    // nothing.
                    oversized = true;
                    out.clear();
                    out.shrink_to_fit();
                }
                continue;
            }
            if got < 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EAGAIN) {
                break None;
            }
        } else if n == 0 {
            idle_ms += 50;
            if idle_ms > 2000 {
                break if out.is_empty() { None } else { Some(out) };
            }
        } else {
            break None;
        }
    };
    unsafe { libc::close(read_fd) };
    result
}

fn read_offer(
    conn: &Connection,
    queue: &mut EventQueue<LState>,
    st: &mut LState,
    offer: &ZwlrDataControlOfferV1,
) {
    let mimes = st
        .offers
        .remove(&offer.id())
        .map(|info| info.mimes)
        .unwrap_or_default();
    // Password managers mark their offers; never read
    // those at all.
    let sensitive = mimes
        .iter()
        .any(|m| m.to_lowercase().contains("password"));
    if !sensitive {
        if let Some(mime) = TEXT_MIMES
            .iter()
            .find(|p| mimes.iter().any(|m| m == *p))
        {
            if let Some(bytes) = receive(conn, queue, st, offer, mime) {
                if let Ok(text) = String::from_utf8(bytes) {
                    let changed = st.store.lock().unwrap().add_text(&text);
                    if changed {
                        notify_changed(&st.changed_tx);
                    }
                }
            }
        } else if let Some(mime) = IMAGE_MIMES
            .iter()
            .find(|p| mimes.iter().any(|m| m == *p))
            .copied()
        {
            if let Some(bytes) = receive(conn, queue, st, offer, mime) {
                let changed = st.store.lock().unwrap().add_image(&bytes, mime);
                if changed {
                    notify_changed(&st.changed_tx);
                }
            }
        }
    }
    offer.destroy();
}

fn handle_command(st: &mut LState, qh: &QueueHandle<LState>, cmd: Command) {
    match cmd {
        Command::CopyBack(id) => {
            let Some(entry) = st
                .store
                .lock()
                .unwrap()
                .entries
                .iter()
                .find(|e| e.id == id)
                .cloned()
            else {
                return;
            };
            let Some(manager) = &st.manager else { return };
            let Some(device) = &st.device else { return };
            let source = manager.create_data_source(qh, ());
            let payload: Vec<(String, Vec<u8>)> = match &entry.data {
                ClipData::Text(text) => TEXT_MIMES
                    .iter()
                    .map(|m| (m.to_string(), text.as_bytes().to_vec()))
                    .collect(),
                ClipData::Image { file, mime, .. } => {
                    let path = st.store.lock().unwrap().dir.join(file);
                    match std::fs::read(path) {
                        Ok(bytes) => vec![(mime.clone(), bytes)],
                        Err(_) => return,
                    }
                }
            };
            for (mime, _) in &payload {
                source.offer(mime.clone());
            }
            device.set_selection(Some(&source));
            if let Some(old) = st.our_source.take() {
                old.destroy();
            }
            st.our_source = Some(source);
            st.send_data = payload;
        }
    }
}

fn listener_main(
    store: Arc<Mutex<Store>>,
    changed_tx: async_channel::Sender<()>,
    cmd_rx: mpsc::Receiver<Command>,
    wake_file: std::fs::File,
) {
    let Ok(conn) = Connection::connect_to_env() else {
        eprintln!("jml-shell: clipboard: no Wayland connection");
        return;
    };
    let mut queue = conn.new_event_queue::<LState>();
    let qh = queue.handle();
    let display = conn.display();
    let _registry = display.get_registry(&qh, ());
    let mut st = LState {
        manager: None,
        seat: None,
        device: None,
        offers: HashMap::new(),
        pending_read: None,
        our_source: None,
        send_data: Vec::new(),
        store,
        changed_tx,
    };
    if queue.roundtrip(&mut st).is_err() {
        eprintln!("jml-shell: clipboard: registry roundtrip failed");
        return;
    }
    let wake_fd = wake_file.as_fd().as_raw_fd();
    loop {
        if queue.dispatch_pending(&mut st).is_err() {
            return;
        }
        if let Some(offer) = st.pending_read.take() {
            read_offer(&conn, &mut queue, &mut st, &offer);
        }
        while let Ok(cmd) = cmd_rx.try_recv() {
            handle_command(&mut st, &qh, cmd);
        }
        if conn.flush().is_err() {
            return;
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut fds = [
            libc::pollfd {
                fd: conn.as_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if n > 0 && fds[0].revents & libc::POLLIN != 0 {
            if guard.read().is_err() {
                return;
            }
        }
        if n > 0 && fds[1].revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 64];
            unsafe {
                libc::read(wake_fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
            }
        }
    }
}
