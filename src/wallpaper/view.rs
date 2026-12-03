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
