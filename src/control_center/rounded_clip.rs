    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct RoundedClip {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub radius: std::cell::Cell<f32>,
        pub ring: RefCell<Option<(f32, gtk4::gdk::RGBA)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RoundedClip {
        const NAME: &'static str = "JmlRoundedClip";
        type Type = RoundedClipWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for RoundedClip {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow().as_ref() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RoundedClip {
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
            let rect = gtk4::graphene::Rect::new(
                0.0,
                0.0,
                obj.width() as f32,
                obj.height() as f32,
            );
            let r = self.radius.get();
            let corner = gtk4::graphene::Size::new(r, r);
            let rounded =
                gtk4::gsk::RoundedRect::new(rect, corner, corner, corner, corner);
            snapshot.push_rounded_clip(&rounded);
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            snapshot.pop();
            // The ring goes on last, over the image: a
            // border on the widget would sit beside the
            // child, and a shadow on an ancestor under
            // it, so neither can frame a picture that
            // fills its parent edge to edge.
            if let Some((w, color)) = *self.ring.borrow() {
                snapshot.append_border(
                    &rounded,
                    &[w, w, w, w],
                    &[color, color, color, color],
                );
            }
        }
    }

    glib::wrapper! {
        pub struct RoundedClipWidget(ObjectSubclass<RoundedClip>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl RoundedClipWidget {
        pub fn new(child: &impl glib::object::IsA<gtk4::Widget>) -> Self {
            Self::new_with_radius(child, 36.0)
        }

        /// Paint a ring of this width and colour over
        /// the child's outer edge, in the clip's rounded
        /// shape; None clears it.
        pub fn set_ring(&self, ring: Option<(f32, gtk4::gdk::RGBA)>) {
            *self.imp().ring.borrow_mut() = ring;
            self.queue_draw();
        }

        pub fn new_with_radius(
            child: &impl glib::object::IsA<gtk4::Widget>,
            radius: f32,
        ) -> Self {
            let obj: Self = glib::Object::new();
            obj.imp().radius.set(radius);
            let widget = child.as_ref().clone();
            widget.set_parent(&obj);
            *obj.imp().child.borrow_mut() = Some(widget.upcast::<gtk4::Widget>());
            obj
        }
    }
