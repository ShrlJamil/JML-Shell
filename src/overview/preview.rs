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
        let (tw, th) = (tex.width() as f32, tex.height() as f32);
        if tw <= 0.0 || th <= 0.0 {
            return;
        }
        let scale = (w / tw).min(h / th);
        let (dw, dh) = (tw * scale, th * scale);
        let rect = gtk4::graphene::Rect::new((w - dw) / 2.0, (h - dh) / 2.0, dw, dh);
        let r = self.radius.get();
        let corner = gtk4::graphene::Size::new(r, r);
        let rounded = gtk4::gsk::RoundedRect::new(rect, corner, corner, corner, corner);
        snapshot.push_rounded_clip(&rounded);
        snapshot.append_texture(&tex, &rect);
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
        *obj.imp().texture.borrow_mut() = Some(texture.clone());
        obj
    }
}
