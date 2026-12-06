//! Continuous corners — the superellipse ("squircle")
//! shape behind the start menu's card and greeting
//! picture.
//!
//! A CSS border-radius is a circular arc: it meets the
//! straight edge with matching direction but a jump in
//! curvature (G1). A superellipse corner with exponent
//! 4 has zero curvature where it meets the edge and
//! swells smoothly in between (G2-style), which is the
//! shape Apple ships as its "continuous" corner. GTK
//! has no path-shaped clip, so the places that use
//! it paint through cairo, which clips to any path:
//! the start menu's card paints its own flat backdrop
//! (panel colour plus the rail's glass) under its
//! content, its greeting picture paints its image and
//! legibility shade through the same clip, and the
//! Control Center's card (SquircleCard below) paints
//! one flat colour the same way.

use gtk4::cairo;
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::Path;

use crate::theme::{Rgb, Theme};

/// Superellipse exponent. 2 is a circle; 4 is the
/// classic squircle.
const EXPONENT: f64 = 4.0;
const CORNER_STEPS: usize = 24;

fn spow(v: f64) -> f64 {
    v.signum() * v.abs().powf(2.0 / EXPONENT)
}

/// Append a superellipse-cornered rectangle to the
/// cairo path (not yet filled or clipped).
pub fn path(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        cr.rectangle(x, y, w, h);
        return;
    }
    let corners = [
        (x + w - r, y + r, -std::f64::consts::FRAC_PI_2, 0.0),
        (
            x + w - r,
            y + h - r,
            0.0,
            std::f64::consts::FRAC_PI_2,
        ),
        (
            x + r,
            y + h - r,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        ),
        (
            x + r,
            y + r,
            std::f64::consts::PI,
            3.0 * std::f64::consts::FRAC_PI_2,
        ),
    ];
    cr.move_to(x + r, y);
    for (cx, cy, a0, a1) in corners {
        for i in 1..=CORNER_STEPS {
            let t = a0 + (a1 - a0) * (i as f64 / CORNER_STEPS as f64);
            cr.line_to(cx + r * spow(t.cos()), cy + r * spow(t.sin()));
        }
    }
    cr.close_path();
}

fn set_rgb(cr: &cairo::Context, c: Rgb, alpha: f64) {
    cr.set_source_rgba(
        c.0 as f64 / 255.0,
        c.1 as f64 / 255.0,
        c.2 as f64 / 255.0,
        alpha,
    );
}

// ---------- the card backdrop ----------

mod backdrop_inner {
    use super::*;

    #[derive(Default)]
    pub struct SquircleBackdropInner {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub radius: Cell<f32>,
        pub bg: Cell<Option<Rgb>>,
        pub rail: Cell<Option<Rgb>>,
        /// The open/close animation's visual factor:
        /// 0 is the hidden pose (faded, sunk, slightly
        /// shrunk), 1 is at rest. Driven by the start
        /// menu's MenuAnim.
        pub anim: Cell<f32>,
        /// Where the pop pose scales from, as a
        /// fraction of the card: set by the start
        /// menu per bar position.
        pub anchor: Cell<(f32, f32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SquircleBackdropInner {
        const NAME: &'static str = "JmlSquircleBackdrop";
        type Type = SquircleBackdrop;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SquircleBackdropInner {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SquircleBackdropInner {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            match self.child.borrow().as_ref() {
                Some(child) => child.measure(orientation, for_size),
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f64, obj.height() as f64);
            // The open/close pose wraps everything the
            // card paints: the shared pop from
            // crate::anim — a scale about the bottom
            // centre, bracketed by save / restore so no
            // offscreen group is involved (see the anim
            // module docs for why).
            let e = self.anim.get();
            let posed = e < 0.999 && w > 0.0 && h > 0.0;
            if posed {
                snapshot.save();
                let a = self.anchor.get();
                snapshot.transform(Some(&crate::anim::pop_transform(
                    w,
                    h,
                    e as f64,
                    (a.0 as f64, a.1 as f64),
                )));
            }
            if w > 0.0 && h > 0.0 {
                if let (Some(bg), Some(rail)) = (self.bg.get(), self.rail.get()) {
                    // The rail's width comes from the
                    // child's own layout: the panel's
                    // first child is the rail.
                    let rail_w = obj
                        .first_child()
                        .and_then(|panel| panel.first_child())
                        .map(|rail| rail.width() as f64)
                        .unwrap_or(0.0);
                    let bounds =
                        gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
                    let cr = snapshot.append_cairo(&bounds);
                    path(&cr, 0.0, 0.0, w, h, self.radius.get() as f64);
                    cr.clip();
                    // The rail's glass keeps its old
                    // compositing: 90% surface straight
                    // over the (transparent) window, so
                    // the desktop still breathes through
                    // it exactly as the CSS version did.
                    set_rgb(&cr, rail, 0.90);
                    cr.rectangle(0.0, 0.0, rail_w, h);
                    let _ = cr.fill();
                    set_rgb(&cr, bg, 1.0);
                    cr.rectangle(rail_w, 0.0, w - rail_w, h);
                    let _ = cr.fill();
                }
            }
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            if posed {
                // Matches the save() above; restore()
                // only unwinds the transform state, it
                // does not touch the node stack.
                snapshot.restore();
            }
        }
    }

    glib::wrapper! {
        pub struct SquircleBackdrop(ObjectSubclass<SquircleBackdropInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl SquircleBackdrop {
        pub fn new(child: &impl IsA<gtk4::Widget>, radius: f32) -> Self {
            let obj: Self = glib::Object::new();
            obj.imp().radius.set(radius);
            obj.imp().anchor.set((0.5, 1.0));
            let widget = child.as_ref().clone();
            widget.set_parent(&obj);
            *obj.imp().child.borrow_mut() = Some(widget.upcast::<gtk4::Widget>());
            obj
        }

        pub fn set_anim(&self, e: f32) {
            self.imp().anim.set(e);
            self.queue_draw();
        }

        pub fn set_anchor(&self, x: f32, y: f32) {
            self.imp().anchor.set((x, y));
        }

        pub fn set_colors(&self, theme: &Theme) {
            self.imp().bg.set(Some(theme.panel_bg));
            self.imp().rail.set(Some(theme.panel_surface));
            self.queue_draw();
        }
    }
}

pub use backdrop_inner::SquircleBackdrop;

// ---------- the greeting picture ----------

mod picture_inner {
    use super::*;

    #[derive(Default)]
    pub struct SquirclePictureInner {
        pub surface: RefCell<Option<cairo::ImageSurface>>,
        pub fixed_width: Cell<i32>,
        pub radius: Cell<f32>,
        /// (path, mtime) of the wallpaper the surface was
        /// decoded from, so reopening the menu can skip
        /// the decode when nothing changed — decoding the
        /// full-size wallpaper cost ~390 ms on every open
        /// before this cache existed.
        pub loaded: RefCell<Option<(std::path::PathBuf, std::time::SystemTime)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SquirclePictureInner {
        const NAME: &'static str = "JmlSquirclePicture";
        type Type = SquirclePicture;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SquirclePictureInner {}

    impl WidgetImpl for SquirclePictureInner {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => {
                    let w = self.fixed_width.get();
                    let w = if w > 0 { w } else { 292 };
                    (w, w, -1, -1)
                }
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f64, obj.height() as f64);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let Some(surface) = self.surface.borrow().clone() else {
                return;
            };
            let (iw, ih) = (surface.width() as f64, surface.height() as f64);
            if iw <= 0.0 || ih <= 0.0 {
                return;
            }
            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
            let cr = snapshot.append_cairo(&bounds);
            path(&cr, 0.0, 0.0, w, h, self.radius.get() as f64);
            cr.clip();
            // Cover-fit, the CoverPicture math.
            let s = (w / iw).max(h / ih);
            cr.translate((w - iw * s) / 2.0, (h - ih * s) / 2.0);
            cr.scale(s, s);
            let _ = cr.set_source_surface(&surface, 0.0, 0.0);
            let _ = cr.paint();
            // The legibility shade, same numbers the
            // .sm-shade gradient used.
            cr.identity_matrix();
            let gradient = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
            gradient.add_color_stop_rgba(0.45, 0.0, 0.0, 0.0, 0.0);
            gradient.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.55);
            let _ = cr.set_source(&gradient);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();
        }
    }

    glib::wrapper! {
        pub struct SquirclePicture(ObjectSubclass<SquirclePictureInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl SquirclePicture {
        pub fn new(radius: f32) -> Self {
            let obj: Self = glib::Object::new();
            obj.imp().radius.set(radius);
            obj
        }

        pub fn set_fixed_width(&self, width: i32) {
            self.imp().fixed_width.set(width);
        }

        /// Load a wallpaper, decoding at a bounded size
        /// (the same cap discipline as CoverPicture) and
        /// converting once to a cairo surface.
        pub fn set_wallpaper(&self, path: &Path) {
            let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
            if let (Some(mt), Some((loaded_path, loaded_mt))) = (
                mtime,
                self.imp().loaded.borrow().as_ref(),
            ) {
                if loaded_path == path
                    && *loaded_mt == mt
                    && self.imp().surface.borrow().is_some()
                {
                    return;
                }
            }
            let fw = self.imp().fixed_width.get();
            let cap = if fw > 0 { (fw * 4).max(512) } else { 1024 };
            let surface = Pixbuf::from_file_at_scale(path, cap, cap, true)
                .ok()
                .and_then(|pb| surface_from_pixbuf(&pb));
            if surface.is_some() {
                *self.imp().loaded.borrow_mut() =
                    mtime.map(|mt| (path.to_path_buf(), mt));
            }
            *self.imp().surface.borrow_mut() = surface;
            self.queue_draw();
        }
    }

    /// Pixbuf pixels are RGB(A); cairo's ARGB32 in
    /// memory is B, G, R, A. Repack once at load.
    fn surface_from_pixbuf(pb: &Pixbuf) -> Option<cairo::ImageSurface> {
        let (w, h) = (pb.width(), pb.height());
        if w <= 0 || h <= 0 {
            return None;
        }
        let bytes = pb.read_pixel_bytes();
        let src: &[u8] = &bytes;
        let channels = pb.n_channels() as usize;
        let src_stride = pb.rowstride() as usize;
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
        let stride = surface.stride() as usize;
        {
            let mut data = surface.data().ok()?;
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let s = y * src_stride + x * channels;
                    let d = y * stride + x * 4;
                    if s + 2 >= src.len() || d + 3 >= data.len() {
                        continue;
                    }
                    data[d] = src[s + 2];
                    data[d + 1] = src[s + 1];
                    data[d + 2] = src[s];
                    data[d + 3] = if channels == 4 { src[s + 3] } else { 255 };
                }
            }
        }
        surface.flush();
        Some(surface)
    }
}

pub use picture_inner::SquirclePicture;


// ---------- a single-colour card ----------

mod card_inner {
    use super::*;

    #[derive(Default)]
    pub struct SquircleCardInner {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub radius: Cell<f32>,
        pub bg: Cell<Option<Rgb>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SquircleCardInner {
        const NAME: &'static str = "JmlSquircleCard";
        type Type = SquircleCard;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SquircleCardInner {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SquircleCardInner {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            match self.child.borrow().as_ref() {
                Some(child) => child.measure(orientation, for_size),
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f64, obj.height() as f64);
            if w > 0.0 && h > 0.0 {
                if let Some(bg) = self.bg.get() {
                    let bounds =
                        gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
                    let cr = snapshot.append_cairo(&bounds);
                    path(&cr, 0.0, 0.0, w, h, self.radius.get() as f64);
                    set_rgb(&cr, bg, 1.0);
                    let _ = cr.fill();
                }
            }
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
        }
    }

    glib::wrapper! {
        pub struct SquircleCard(ObjectSubclass<SquircleCardInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl SquircleCard {
        pub fn new(child: &impl IsA<gtk4::Widget>, radius: f32) -> Self {
            let obj: Self = glib::Object::new();
            obj.imp().radius.set(radius);
            let widget = child.as_ref().clone();
            widget.set_parent(&obj);
            *obj.imp().child.borrow_mut() = Some(widget.upcast::<gtk4::Widget>());
            obj
        }

        pub fn set_color(&self, color: Rgb) {
            self.imp().bg.set(Some(color));
            self.queue_draw();
        }
    }
}

pub use card_inner::SquircleCard;
