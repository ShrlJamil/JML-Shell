    use gtk4::gdk;
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::RefCell;
    use std::path::Path;

    #[derive(Default)]
    pub struct CoverPictureInner {
        pub texture: RefCell<Option<gdk::Texture>>,
        /// Width the widget claims in measure. The start
        /// menu's panel wants 292; the Settings wallpaper
        /// grid asks for a thumbnail width instead.
        pub fixed_width: std::cell::Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CoverPictureInner {
        const NAME: &'static str = "JmlCoverPicture";
        type Type = CoverPicture;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CoverPictureInner {}

    impl WidgetImpl for CoverPictureInner {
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
            let scale = (w / tw).max(h / th);
            let (dw, dh) = (tw * scale, th * scale);
            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w, h);
            snapshot.push_clip(&bounds);
            snapshot.append_texture(
                &tex,
                &gtk4::graphene::Rect::new((w - dw) / 2.0, (h - dh) / 2.0, dw, dh),
            );
            snapshot.pop();
        }
    }

    glib::wrapper! {
        pub struct CoverPicture(ObjectSubclass<CoverPictureInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl CoverPicture {
        pub fn new() -> Self {
            glib::Object::new()
        }

        pub fn set_fixed_width(&self, width: i32) {
            self.imp().fixed_width.set(width);
        }

        pub fn set_wallpaper(&self, path: &Path) {
            // Decode bounded, never full-size: this widget
            // paints a few hundred logical pixels at most,
            // but the start menu keeps its texture for the
            // shell's whole life, so a 5000x5000 wallpaper
            // used to sit in memory at full size forever.
            // Four times the display width keeps the cover
            // crop sharp.
            let fw = self.imp().fixed_width.get();
            let cap = if fw > 0 { (fw * 4).max(512) } else { 1024 };
            let Ok(pixbuf) =
                gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, cap, cap, true)
            else {
                return;
            };
            *self.imp().texture.borrow_mut() = Some(gdk::Texture::for_pixbuf(&pixbuf));
            self.queue_draw();
        }
    }
