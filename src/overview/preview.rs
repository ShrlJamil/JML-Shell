//! A window preview that draws a captured texture
//! contained and centred inside a fixed-size box, its
//! corners rounded. A plain GtkPicture reports the
//! texture's own pixel size as its natural size, which
//! tore the overview apart: a 640px-wide capture inside
//! a 176px miniature stretched the whole strip. This
//! widget measures exactly the size it was built with
//! and letterboxes the capture inside it, the same
//! drawing approach as the settings eyedropper's
//! ContainPicture.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub struct PreviewViewInner {
    pub texture: RefCell<Option<gtk4::gdk::Texture>>,
    /// The capture this one replaces, drawn underneath
    /// while the new one fades in over it, so a window
    /// whose shape just changed crossfades into its new
    /// proportions instead of popping.
    pub prev: RefCell<Option<gtk4::gdk::Texture>>,
    /// Fade progress, 0..1; 1 means settled.
    pub fade: Cell<f32>,
    /// Frame-clock time the current fade started, in
    /// microseconds; 0 until the first tick lands.
    pub fade_start: Cell<i64>,
    pub radius: Cell<f32>,
    pub fixed: Cell<(i32, i32)>,
}

#[glib::object_subclass]
impl ObjectSubclass for PreviewViewInner {
    const NAME: &'static str = "JmlOverviewPreview";
    type Type = PreviewView;
    type ParentType = gtk4::Widget;
}

impl ObjectImpl for PreviewViewInner {}

impl WidgetImpl for PreviewViewInner {
    fn measure(
        &self,
        orientation: gtk4::Orientation,
        _for_size: i32,
    ) -> (i32, i32, i32, i32) {
        let (w, h) = self.fixed.get();
        let size = if orientation == gtk4::Orientation::Horizontal {
            w
        } else {
            h
        };
        (size, size, -1, -1)
    }

    fn snapshot(&self, snapshot: &gtk4::Snapshot) {
        let obj = self.obj();
        let (w, h) = (obj.width() as f32, obj.height() as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let Some(tex) = self.texture.borrow().clone() else {
            return;
        };
        fn contain_rect(tex: &gtk4::gdk::Texture, w: f32, h: f32) -> gtk4::graphene::Rect {
            let (tw, th) = (tex.width() as f32, tex.height() as f32);
            let scale = (w / tw).min(h / th);
            let (dw, dh) = (tw * scale, th * scale);
            gtk4::graphene::Rect::new((w - dw) / 2.0, (h - dh) / 2.0, dw, dh)
        }
        let r = self.radius.get();
        let corner = gtk4::graphene::Size::new(r, r);
        let clip_of = |rect: gtk4::graphene::Rect| {
            gtk4::gsk::RoundedRect::new(rect, corner, corner, corner, corner)
        };
        let progress = self.fade.get();
        snapshot.push_rounded_clip(&clip_of(contain_rect(&tex, w, h)));
        if let Some(prev) = self.prev.borrow().clone() {
            snapshot.append_texture(&prev, &contain_rect(&prev, w, h));
        }
        if progress < 1.0 {
            snapshot.push_opacity(progress as f64);
        }
        snapshot.append_texture(&tex, &contain_rect(&tex, w, h));
        if progress < 1.0 {
            snapshot.pop();
        }
        snapshot.pop();
    }
}

glib::wrapper! {
    pub struct PreviewView(ObjectSubclass<PreviewViewInner>)
        @extends gtk4::Widget,
        @implements gtk4::Buildable, gtk4::ConstraintTarget;
}

impl PreviewView {
    pub fn new(texture: &gtk4::gdk::Texture, width: i32, height: i32, radius: f32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().radius.set(radius);
        obj.imp().fixed.set((width.max(1), height.max(1)));
        obj.imp().fade.set(1.0);
        *obj.imp().texture.borrow_mut() = Some(texture.clone());
        obj
    }

    /// A preview whose texture fades in: over the
    /// previous capture when there is one, out of the
    /// dark canvas when there is not. The fade runs on
    /// elapsed frame-clock time, about 150 ms end to
    /// end at any refresh rate.
    pub fn new_fading(
        prev: Option<&gtk4::gdk::Texture>,
        texture: &gtk4::gdk::Texture,
        width: i32,
        height: i32,
        radius: f32,
    ) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().radius.set(radius);
        obj.imp().fixed.set((width.max(1), height.max(1)));
        obj.imp().fade.set(0.0);
        *obj.imp().prev.borrow_mut() = prev.cloned();
        *obj.imp().texture.borrow_mut() = Some(texture.clone());
        obj.add_tick_callback(|w, clock| {
            let now = clock.frame_time();
            let start = w.imp().fade_start.get();
            if start == 0 {
                w.imp().fade_start.set(now);
                w.queue_draw();
                return glib::ControlFlow::Continue;
            }
            let p = ((now - start) as f32 / 1000.0) / 150.0;
            if p >= 1.0 {
                w.imp().fade.set(1.0);
                w.queue_draw();
                return glib::ControlFlow::Break;
            }
            w.imp().fade.set(p);
            w.queue_draw();
            glib::ControlFlow::Continue
        });
        obj
    }
}
