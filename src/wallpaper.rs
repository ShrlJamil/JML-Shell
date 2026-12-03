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
use gtk4::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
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

mod view {
    use super::*;

    #[derive(Default)]
    pub struct WallpaperViewInner {
        pub current: RefCell<Option<gdk::Texture>>,
        pub previous: RefCell<Option<gdk::Texture>>,
        /// 0.0 shows only the previous image, 1.0 only the
        /// current one; anything between is mid-fade.
        pub fade: Cell<f32>,
        pub fading: Cell<bool>,
        pub fade_start: Cell<Option<Instant>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WallpaperViewInner {
        const NAME: &'static str = "JmlWallpaperView";
        type Type = WallpaperView;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for WallpaperViewInner {}

    fn paint_cover(snapshot: &gtk4::Snapshot, tex: &gdk::Texture, w: f32, h: f32) {
        let (tw, th) = (tex.width() as f32, tex.height() as f32);
        if tw <= 0.0 || th <= 0.0 {
            return;
        }
        let scale = (w / tw).max(h / th);
        let (dw, dh) = (tw * scale, th * scale);
        snapshot.append_texture(
            tex,
            &gtk4::graphene::Rect::new((w - dw) / 2.0, (h - dh) / 2.0, dw, dh),
        );
    }

    impl WidgetImpl for WallpaperViewInner {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w, h);
            // The fill colour under everything: what an output
            // shows before the first image lands.
            snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, 1.0), &bounds);
            snapshot.push_clip(&bounds);
            let fade = self.fade.get();
            if fade < 1.0 {
                if let Some(prev) = self.previous.borrow().clone() {
                    paint_cover(snapshot, &prev, w, h);
                }
            }
            if let Some(cur) = self.current.borrow().clone() {
                if fade < 1.0 && self.previous.borrow().is_some() {
                    snapshot.push_opacity(fade as f64);
                    paint_cover(snapshot, &cur, w, h);
                    snapshot.pop();
                } else {
                    paint_cover(snapshot, &cur, w, h);
                }
            }
            snapshot.pop();
        }
    }

    glib::wrapper! {
        pub struct WallpaperView(ObjectSubclass<WallpaperViewInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl WallpaperView {
        pub fn new() -> Self {
            let obj: Self = glib::Object::new();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.imp().fade.set(1.0);
            obj
        }

        /// Show a new texture. With `instant`, swap without a
        /// fade (the startup restore); otherwise crossfade
        /// from whatever is on screen now.
        pub fn set_image(&self, tex: gdk::Texture, instant: bool) {
            let imp = self.imp();
            if instant {
                *imp.previous.borrow_mut() = None;
                *imp.current.borrow_mut() = Some(tex);
                imp.fade.set(1.0);
                imp.fading.set(false);
                self.queue_draw();
                return;
            }
            let old = imp.current.borrow_mut().take();
            *imp.previous.borrow_mut() = old;
            *imp.current.borrow_mut() = Some(tex);
            imp.fade.set(0.0);
            imp.fade_start.set(Some(Instant::now()));
            self.queue_draw();
            if imp.fading.get() {
                return;
            }
            imp.fading.set(true);
            self.add_tick_callback(|view, _clock| {
                let imp = view.imp();
                let Some(start) = imp.fade_start.get() else {
                    imp.fading.set(false);
                    return glib::ControlFlow::Break;
                };
                let t = (start.elapsed().as_millis() as f32 / FADE_MS as f32).clamp(0.0, 1.0);
                // Smoothstep: gentle at both ends of the fade.
                imp.fade.set(t * t * (3.0 - 2.0 * t));
                view.queue_draw();
                if t >= 1.0 {
                    *imp.previous.borrow_mut() = None;
                    imp.fading.set(false);
                    view.queue_draw();
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }
    }
}

use view::WallpaperView;

// ---------- state ----------

fn saved_path() -> Option<PathBuf> {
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

impl WallpaperEngine {
    pub fn init(app: &Application) -> Rc<Self> {
        let engine = Rc::new(Self {
            views: RefCell::new(Vec::new()),
            current_path: RefCell::new(None),
            load_gen: Cell::new(0),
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
        views.retain(|(name, _, _)| wanted.iter().any(|(w, _)| w == name));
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
                let src = Pixbuf::from_file(&decode_path).ok()?;
                let (iw, ih) = (src.width(), src.height());
                if iw <= 0 || ih <= 0 {
                    return None;
                }
                let scale = ((tw as f64 / iw as f64).max(th as f64 / ih as f64)).min(1.0);
                let mut nw = (iw as f64 * scale).ceil() as i32;
                let mut nh = (ih as f64 * scale).ceil() as i32;
                if nw > MAX_TEXTURE_W {
                    nh = (nh as f64 * MAX_TEXTURE_W as f64 / nw as f64).round() as i32;
                    nw = MAX_TEXTURE_W;
                }
                let scaled = if nw == iw && nh == ih {
                    src
                } else {
                    src.scale_simple(nw.max(1), nh.max(1), InterpType::Hyper)?
                };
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
        });
    }

    /// Show the saved wallpaper (or, the first time, the one
    /// the previous setup left behind) without a fade.
    pub fn restore(self: &Rc<Self>) {
        let path = saved_path().or_else(crate::menu::wallpaper_path);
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
        self.load(path, false);
    }

    pub fn current(&self) -> Option<PathBuf> {
        self.current_path.borrow().clone().or_else(saved_path)
    }
}
