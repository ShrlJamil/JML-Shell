//! A picture that draws its texture contained and
//! centred, with the drawn image itself clipped to
//! rounded corners. A plain GtkPicture letterboxes
//! the same way but paints square corners, and
//! clipping the widget from outside only rounds the
//! letterbox frame, never the image inside it, so
//! the eyedropper modal draws its own.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::RefCell;

#[derive(Default)]
pub struct ContainPictureInner {
    pub texture: RefCell<Option<gtk4::gdk::Texture>>,
    pub radius: std::cell::Cell<f32>,
}

#[glib::object_subclass]
impl ObjectSubclass for ContainPictureInner {
    const NAME: &'static str = "JmlContainPicture";
    type Type = ContainPicture;
    type ParentType = gtk4::Widget;
}

impl ObjectImpl for ContainPictureInner {}

impl WidgetImpl for ContainPictureInner {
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
    pub struct ContainPicture(ObjectSubclass<ContainPictureInner>)
        @extends gtk4::Widget,
        @implements gtk4::Buildable, gtk4::ConstraintTarget;
}

impl ContainPicture {
    pub fn new(radius: f32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().radius.set(radius);
        obj
    }

    pub fn set_pixbuf(&self, pixbuf: &gtk4::gdk_pixbuf::Pixbuf) {
        *self.imp().texture.borrow_mut() =
            Some(gtk4::gdk::Texture::for_pixbuf(pixbuf));
        self.queue_draw();
    }
}
