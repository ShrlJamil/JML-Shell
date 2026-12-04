//! Real window previews for the overview, captured through
//! Hyprland's own toplevel export protocol
//! (hyprland-toplevel-export-v1) on a dedicated Wayland
//! connection owned by a worker thread.
//!
//! The GTK main thread never touches this connection: it
//! hands over a list of (address, class, title) targets and
//! gets back RGBA pixel blocks, which it turns into
//! textures. Matching compositor windows to foreign
//! toplevel handles goes by app id and title, the only
//! identity the protocol exposes; two windows of the same
//! app with the same title are interchangeable here, since
//! their previews would be the thing being told apart.
//!
//! Everything is snapshot-on-demand: a connection is opened
//! for one batch, every frame is awaited under one shared
//! deadline, and the connection is dropped. A closed
//! overview captures nothing.

use std::collections::HashMap;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_registry, wl_shm, wl_shm::WlShm, wl_shm_pool::WlShmPool};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols_hyprland::toplevel_export::v1::client::hyprland_toplevel_export_frame_v1::{
    self, Flags, HyprlandToplevelExportFrameV1,
};
use wayland_protocols_hyprland::toplevel_export::v1::client::hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1;
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self, ZwlrForeignToplevelManagerV1,
};

pub struct Target {
    pub key: String,
    pub class: String,
    pub title: String,
}

pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    /// RGBA8, tightly packed, top row first.
    pub rgba: Vec<u8>,
}

// ---------- shared memory ----------

struct ShmMap {
    ptr: *mut u8,
    len: usize,
}

impl ShmMap {
    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for ShmMap {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}

fn create_shm(size: usize) -> Option<(OwnedFd, ShmMap)> {
    let fd = unsafe {
        libc::memfd_create(
            b"jml-overview\0".as_ptr() as *const libc::c_char,
            libc::MFD_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    if unsafe { libc::ftruncate(fd, size as libc::off_t) } < 0 {
        unsafe { libc::close(fd) };
        return None;
    }
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        unsafe { libc::close(fd) };
        return None;
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    Some((owned, ShmMap { ptr: ptr as *mut u8, len: size }))
}

// ---------- capture state ----------

struct HandleInfo {
    app_id: String,
    title: String,
    closed: bool,
    used: bool,
    proxy: ZwlrForeignToplevelHandleV1,
}

#[derive(PartialEq)]
enum FrameStatus {
    Waiting,
    CopySent,
    Done,
    Failed,
}

struct FrameWork {
    key: String,
    shm_params: Option<(u32, u32, u32, u32)>, // format, width, height, stride
    y_invert: bool,
    status: FrameStatus,
    map: Option<ShmMap>,
    _fd: Option<OwnedFd>,
    _pool: Option<WlShmPool>,
    _buffer: Option<WlBuffer>,
    image: Option<CapturedImage>,
}

#[derive(Default)]
struct State {
    shm: Option<WlShm>,
    manager: Option<HyprlandToplevelExportManagerV1>,
    toplevel_manager: Option<ZwlrForeignToplevelManagerV1>,
    handles: HashMap<ObjectId, HandleInfo>,
    frames: HashMap<ObjectId, FrameWork>,
}

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore HyprlandToplevelExportManagerV1);

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "hyprland_toplevel_export_manager_v1" => {
                    state.manager = Some(registry.bind(name, version.min(2), qh, ()));
                }
                "zwlr_foreign_toplevel_manager_v1" => {
                    state.toplevel_manager =
                        Some(registry.bind(name, version.min(3), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.handles.insert(
                toplevel.id(),
                HandleInfo {
                    app_id: String::new(),
                    title: String::new(),
                    closed: false,
                    used: false,
                    proxy: toplevel,
                },
            );
        }
    }

    wayland_client::event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        0 => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let Some(info) = state.handles.get_mut(&proxy.id()) else {
            return;
        };
        match event {
            Event::Title { title } => info.title = title,
            Event::AppId { app_id } => info.app_id = app_id,
            Event::Closed => info.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<HyprlandToplevelExportFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        frame: &HyprlandToplevelExportFrameV1,
        event: hyprland_toplevel_export_frame_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use hyprland_toplevel_export_frame_v1::Event;
        let id = frame.id();
        match event {
            Event::Buffer { format, width, height, stride } => {
                if let Some(work) = state.frames.get_mut(&id) {
                    let format_u32: u32 = format.into();
                    work.shm_params = Some((format_u32, width, height, stride));
                }
            }
            Event::Flags { flags } => {
                if let Some(work) = state.frames.get_mut(&id) {
                    if let WEnum::Value(f) = flags {
                        work.y_invert = f.contains(Flags::YInvert);
                    }
                }
            }
            Event::BufferDone => {
                let Some(params) = state.frames.get(&id).and_then(|w| w.shm_params) else {
                    if let Some(work) = state.frames.get_mut(&id) {
                        work.status = FrameStatus::Failed;
                    }
                    return;
                };
                let (format, width, height, stride) = params;
                let size = (stride * height) as usize;
                let Some(shm) = state.shm.clone() else {
                    if let Some(work) = state.frames.get_mut(&id) {
                        work.status = FrameStatus::Failed;
                    }
                    return;
                };
                let Some((fd, map)) = create_shm(size) else {
                    if let Some(work) = state.frames.get_mut(&id) {
                        work.status = FrameStatus::Failed;
                    }
                    return;
                };
                let pool = shm.create_pool(fd.as_fd(), size as i32, qh, ());
                let format_enum = match format {
                    0 => wl_shm::Format::Argb8888,
                    1 => wl_shm::Format::Xrgb8888,
                    0x3432_4241 => wl_shm::Format::Abgr8888,
                    0x3432_4258 => wl_shm::Format::Xbgr8888,
                    _ => {
                        if let Some(work) = state.frames.get_mut(&id) {
                            work.status = FrameStatus::Failed;
                        }
                        return;
                    }
                };
                let buffer = pool.create_buffer(
                    0,
                    width as i32,
                    height as i32,
                    stride as i32,
                    format_enum,
                    qh,
                    (),
                );
                frame.copy(&buffer, 0);
                if let Some(work) = state.frames.get_mut(&id) {
                    work.map = Some(map);
                    work._fd = Some(fd);
                    work._pool = Some(pool);
                    work._buffer = Some(buffer);
                    work.status = FrameStatus::CopySent;
                }
            }
            Event::Ready { .. } => {
                if let Some(work) = state.frames.get_mut(&id) {
                    if let (Some(params), Some(map)) = (work.shm_params, work.map.as_ref()) {
                        let (format, width, height, stride) = params;
                        work.image = convert(format, width, height, stride, map.as_slice(), work.y_invert);
                    }
                    work.status = if work.image.is_some() {
                        FrameStatus::Done
                    } else {
                        FrameStatus::Failed
                    };
                }
            }
            Event::Failed => {
                if let Some(work) = state.frames.get_mut(&id) {
                    work.status = FrameStatus::Failed;
                }
            }
            _ => {}
        }
    }
}

// ---------- pixel conversion ----------

fn convert(
    format: u32,
    width: u32,
    height: u32,
    stride: u32,
    data: &[u8],
    y_invert: bool,
) -> Option<CapturedImage> {
    const ARGB8888: u32 = 0;
    const XRGB8888: u32 = 1;
    const ABGR8888: u32 = 0x3432_4241;
    const XBGR8888: u32 = 0x3432_4258;
    let swap = match format {
        ARGB8888 | XRGB8888 => true,
        ABGR8888 | XBGR8888 => false,
        _ => return None,
    };
    let force_alpha = matches!(format, XRGB8888 | XBGR8888);
    let (w, h) = (width as usize, height as usize);
    if data.len() < (stride as usize) * h {
        return None;
    }
    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        let src_row = if y_invert { h - 1 - row } else { row };
        let src = &data[src_row * stride as usize..];
        let dst = &mut out[row * w * 4..];
        for x in 0..w {
            let s = &src[x * 4..x * 4 + 4];
            let d = &mut dst[x * 4..x * 4 + 4];
            if swap {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
            } else {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
            }
            d[3] = if force_alpha { 255 } else { s[3] };
        }
    }
    Some(CapturedImage { width, height, rgba: out })
}

// ---------- the batch ----------

/// Capture every target that can be matched to a toplevel.
/// Runs on a worker thread; returns what it managed to get.
pub fn capture_all(targets: Vec<Target>) -> Vec<(String, CapturedImage)> {
    let Ok(conn) = Connection::connect_to_env() else {
        return Vec::new();
    };
    let display = conn.display();
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    let mut state = State::default();
    let _registry = display.get_registry(&qh, ());
    // Globals first, then the toplevel list and the handles'
    // own identity events need their own rounds to settle.
    for _ in 0..3 {
        if queue.roundtrip(&mut state).is_err() {
            return Vec::new();
        }
    }
    let (Some(manager), true) = (state.manager.clone(), state.shm.is_some()) else {
        return Vec::new();
    };

    for target in &targets {
        let handle = state
            .handles
            .values_mut()
            .find(|h| !h.closed && !h.used && h.app_id == target.class && h.title == target.title)
            .map(|h| {
                h.used = true;
                h.proxy.clone()
            });
        let Some(handle) = handle else { continue };
        let frame = manager.capture_toplevel_with_wlr_toplevel_handle(0, &handle, &qh, ());
        state.frames.insert(
            frame.id(),
            FrameWork {
                key: target.key.clone(),
                shm_params: None,
                y_invert: false,
                status: FrameStatus::Waiting,
                map: None,
                _fd: None,
                _pool: None,
                _buffer: None,
                image: None,
            },
        );
    }
    if state.frames.is_empty() {
        return Vec::new();
    }

    // No timed dispatch in this wayland-client version:
    // roundtrips are the wait. Each one blocks until the
    // compositor answers a sync, processing every frame
    // event that arrived meanwhile; the deadline bounds the
    // whole batch.
    let deadline = Instant::now() + Duration::from_millis(1800);
    loop {
        let pending = state
            .frames
            .values()
            .any(|f| matches!(f.status, FrameStatus::Waiting | FrameStatus::CopySent));
        if !pending || Instant::now() > deadline {
            break;
        }
        if queue.roundtrip(&mut state).is_err() {
            break;
        }
    }

    let mut out = Vec::new();
    for work in state.frames.into_values() {
        if let Some(image) = work.image {
            out.push((work.key, image));
        }
    }
    out
}
