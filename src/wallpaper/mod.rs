//! The shell's own wallpaper engine: one background-layer
//! surface per monitor, driven over the shell's IPC socket
//! (`jml-shell --wallpaper <path>`), with a crossfade between
//! images. The current path is kept in state.json so the
//! desktop comes back after a restart.
//!
//! The shape follows the daemon-plus-client split of
//! awww/swww, folded into the shell process itself: the shell
//! is the daemon (it never exits and already owns a command
//! socket), and the re-invoked binary is the client. No
//! external wallpaper program is involved, per the shell's
//! no-dependencies philosophy. Like awww, only the image path
//! is kept long-term; pixels are decoded on demand and scaled
//! once to cover the largest connected output, and every
//! output's view cover-crops that one texture when painting.

use gtk4::gdk;
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{Application, ApplicationWindow};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

/// Pixel data ferried back from the decode worker: plain
/// bytes, safe to cross the thread boundary a Pixbuf cannot.
struct DecodedImage {
    data: Vec<u8>,
    width: i32,
    height: i32,
    rowstride: i32,
    has_alpha: bool,
}

/// Crossfade length when the image changes at runtime. The
/// startup restore does not fade.
const FADE_MS: u128 = 900;
/// Never build a texture wider than this, however large the
/// source image is; the outputs are 1920 px wide today.
const MAX_TEXTURE_W: i32 = 2560;

// ---------- the fading picture widget ----------

mod view;

use view::WallpaperView;

// ---------- state ----------

pub(crate) fn saved_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(crate::state_json_path()).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&text).ok()?;
    let raw = value.get("wallpaper")?.as_str()?;
    let path = PathBuf::from(raw);
    path.is_file().then_some(path)
}

fn save_path(path: &Path) {
    let state = crate::state_json_path();
    if let Some(parent) = state.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Merge: state.json is shared with the shell's other keys.
    let mut value = std::fs::read_to_string(&state)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or(serde_json::json!({}));
    value["wallpaper"] = serde_json::json!(path.to_string_lossy());
    if let Ok(text) = serde_json::to_string(&value) {
        let _ = std::fs::write(&state, text);
    }
}

// ---------- the engine ----------

pub struct WallpaperEngine {
    views: RefCell<Vec<(String, ApplicationWindow, WallpaperView)>>,
    current_path: RefCell<Option<PathBuf>>,
    /// Bumped on every set; a decode that finishes after a
    /// newer set started is dropped.
    load_gen: Cell<u64>,
}

thread_local! {
    /// The running engine, kept so other parts of the shell
    /// (the Settings Appearance page) can ask for a wallpaper
    /// change without threading the handle through every
    /// builder.
    static ACTIVE_ENGINE: RefCell<Option<Rc<WallpaperEngine>>> =
        const { RefCell::new(None) };
}

/// Ask the running shell's wallpaper engine to show `path`.
/// A no-op before the engine exists.
pub fn set_active(path: &str) {
    ACTIVE_ENGINE.with(|slot| {
        if let Some(engine) = slot.borrow().as_ref() {
            engine.set(path);
        }
    });
}

impl WallpaperEngine {
    pub fn init(app: &Application) -> Rc<Self> {
        let engine = Rc::new(Self {
            views: RefCell::new(Vec::new()),
            current_path: RefCell::new(None),
            load_gen: Cell::new(0),
        });
        ACTIVE_ENGINE.with(|slot| {
            *slot.borrow_mut() = Some(engine.clone());
        });
        engine.sync_outputs(app);
        // Outputs come and go (the dock, a monitor waking):
        // keep the surface set in step with the display.
        if let Some(display) = gdk::Display::default() {
            let monitors = display.monitors();
            let weak = Rc::downgrade(&engine);
            let app = app.clone();
            monitors.connect_items_changed(move |_, _, _, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.sync_outputs(&app);
                    engine.reapply_current();
                }
            });
        }
        engine
    }

    /// Create or destroy per-output windows so they match the
    /// monitors the display currently reports.
    fn sync_outputs(&self, app: &Application) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let mut wanted: Vec<(String, gdk::Monitor)> = Vec::new();
        for item in display.monitors().iter::<gdk::Monitor>() {
            if let Ok(monitor) = item {
                let name = monitor
                    .connector()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                wanted.push((name, monitor));
            }
        }
        let mut views = self.views.borrow_mut();
        // Destroy, never just drop: the application
        // keeps its windows alive on its own list, so
        // a wallpaper window whose reference left this
        // Vec without destroy() stayed mapped forever
        // — mirror experiments piled four fullscreen
        // surfaces onto one output that way, each
        // holding ~18 MB of surface buffers plus its
        // last texture.
        views.retain(|(name, window, _)| {
            let keep = wanted.iter().any(|(w, _)| w == name);
            if !keep {
                window.destroy();
            }
            keep
        });
        for (name, monitor) in &wanted {
            if views.iter().any(|(n, _, _)| n == name) {
                continue;
            }
            let window = ApplicationWindow::builder().application(app).build();
            window.init_layer_shell();
            window.set_namespace(Some("jml-shell-wallpaper"));
            window.set_layer(Layer::Background);
            window.set_monitor(Some(monitor));
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                window.set_anchor(edge, true);
            }
            window.set_exclusive_zone(-1);
            window.set_keyboard_mode(KeyboardMode::None);
            let view = WallpaperView::new();
            window.set_child(Some(&view));
            // The desktop belongs to the windows above; the
            // wallpaper itself takes no pointer input at all.
            window.connect_map(move |win| {
                if let Some(surface) = win.surface() {
                    surface.set_input_region(Some(&gtk4::cairo::Region::create()));
                }
            });
            window.present();
            views.push((name.clone(), window, view));
        }
    }

    /// After an outputs change, put the current image back on
    /// the new surfaces without a fade.
    fn reapply_current(self: &Rc<Self>) {
        if let Some(path) = self.current_path.borrow().clone() {
            self.load(path, true);
        }
    }

    /// The largest output's physical size: the one texture
    /// every view cover-crops from.
    fn target_size(&self) -> (i32, i32) {
        let mut target = (1920, 1200);
        if let Some(display) = gdk::Display::default() {
            for item in display.monitors().iter::<gdk::Monitor>() {
                if let Ok(monitor) = item {
                    let geo = monitor.geometry();
                    let scale = monitor.scale_factor();
                    let size = (geo.width() * scale, geo.height() * scale);
                    if size.0 * size.1 > target.0 * target.1 {
                        target = size;
                    }
                }
            }
        }
        target
    }

    /// Decode and scale off the main thread, then crossfade
    /// (or swap instantly) on every output.
    fn load(self: &Rc<Self>, path: PathBuf, instant: bool) {
        let generation = self.load_gen.get() + 1;
        self.load_gen.set(generation);
        let (tw, th) = self.target_size();
        let engine = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let decode_path = path.clone();
            // A Pixbuf may not cross threads in this binding,
            // so the worker hands back plain pixel data and
            // the Pixbuf is rebuilt on the main thread.
            let decoded = gio::spawn_blocking(move || -> Option<DecodedImage> {
                // Decode at scale, never full-size: a
                // 5000x5000 wallpaper used to cost a 100 MB
                // pixbuf (plus its scaled copy) on every
                // set. A thumbnail probe yields the aspect;
                // the box below is built so the loader's
                // fit-inside lands on exactly the cover
                // dimensions the old decode-then-scale
                // produced (both box ratios equal the cover
                // scale), and loaders scale while decoding,
                // so the peak is the final image's size.
                let probe = Pixbuf::from_file_at_scale(&decode_path, 256, 256, true).ok()?;
                let aspect = probe.width().max(1) as f64 / probe.height().max(1) as f64;
                let mut bw = ((tw as f64).max(th as f64 * aspect)).ceil() as i32;
                let mut bh = ((th as f64).max(tw as f64 / aspect)).ceil() as i32;
                if bw > MAX_TEXTURE_W {
                    bh = (bh as f64 * MAX_TEXTURE_W as f64 / bw as f64).round() as i32;
                    bw = MAX_TEXTURE_W;
                }
                let scaled =
                    Pixbuf::from_file_at_scale(&decode_path, bw.max(1), bh.max(1), true).ok()?;
                Some(DecodedImage {
                    // SAFETY: the pixbuf is alive, owned by
                    // this closure, and not mutated while the
                    // copy out of its pixels happens.
                    data: unsafe { scaled.pixels() }.to_vec(),
                    width: scaled.width(),
                    height: scaled.height(),
                    rowstride: scaled.rowstride(),
                    has_alpha: scaled.has_alpha(),
                })
            })
            .await
            .ok()
            .flatten();
            if engine.load_gen.get() != generation {
                return; // a newer set superseded this decode
            }
            let Some(decoded) = decoded else {
                eprintln!("jml-shell: cannot decode wallpaper {}", path.display());
                return;
            };
            let pixbuf = Pixbuf::from_bytes(
                &glib::Bytes::from(&decoded.data),
                Colorspace::Rgb,
                decoded.has_alpha,
                8,
                decoded.width,
                decoded.height,
                decoded.rowstride,
            );
            let texture = gdk::Texture::for_pixbuf(&pixbuf);
            for (_, _, view) in engine.views.borrow().iter() {
                view.set_image(texture.clone(), instant);
            }
            *engine.current_path.borrow_mut() = Some(path.clone());
            if !instant {
                save_path(&path);
            }
            crate::trim_heap();
        });
    }

    /// Show the saved wallpaper (or, the first time, the one
    /// the previous setup left behind) without a fade.
    pub fn restore(self: &Rc<Self>) {
        let path = saved_path().or_else(crate::start_menu::wallpaper_path);
        if let Some(path) = path {
            *self.current_path.borrow_mut() = Some(path.clone());
            save_path(&path);
            self.load(path, true);
        }
    }

    /// The runtime set: `jml-shell --wallpaper <path>` landed
    /// here over the IPC socket.
    pub fn set(self: &Rc<Self>, path: &str) {
        let path = PathBuf::from(path.trim());
        if !path.is_file() {
            eprintln!("jml-shell: wallpaper not found: {}", path.display());
            return;
        }
        // Record the choice now, not when the decode
        // lands: the palette generator keys its cache off
        // this path, and a state that lags the request
        // makes it validate against the previous wallpaper.
        save_path(&path);
        self.load(path.clone(), false);
        // A new wallpaper means a new palette: the
        // generator re-extracts and re-themes the shell
        // around it.
        crate::palette::regenerate_async_for(path);
    }
}
