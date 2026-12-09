    use gtk4::gdk;
    use gtk4::glib;
    use gtk4::graphene;
    use gtk4::gsk;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::{Cell, RefCell};

    use crate::theme::Rgb;

    const KNOB_W: f64 = 5.0;
    const KNOB_INSET: f64 = 6.5;
    const GAP: f64 = 4.0;
    const TRACK_H: f64 = 26.0;

    thread_local! {
        /// Every live scale, so a theme change can
        /// recolour them all at once: the colours are
        /// baked into the snapshot, so a CSS reload
        /// alone leaves sliders wearing the palette
        /// they were built with.
        static LIVE_SCALES: RefCell<Vec<glib::WeakRef<QsScale>>> =
            const { RefCell::new(Vec::new()) };
    }

    /// Recolour every live scale from the current
    /// theme. Runs on every theme change; dead entries
    /// are pruned as they are met.
    pub(crate) fn refresh_all_colors() {
        let t = crate::theme::load_theme();
        LIVE_SCALES.with(|list| {
            list.borrow_mut().retain(|weak| match weak.upgrade() {
                Some(scale) => {
                    scale.set_colors(t.panel_surface, t.active);
                    true
                }
                None => false,
            });
        });
    }

    pub struct QsScaleInner {
        pub value: Cell<f64>,
        pub surface: Cell<gdk::RGBA>,
        pub active: Cell<gdk::RGBA>,
        pub on_changed: RefCell<Option<Box<dyn Fn(&QsScale)>>>,
        pub on_drag_end: RefCell<Option<Box<dyn Fn(&QsScale)>>>,
        pub scroll_enabled: Cell<bool>,
    }

    impl Default for QsScaleInner {
        fn default() -> Self {
            let black = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            Self {
                value: Cell::new(0.0),
                surface: Cell::new(black),
                active: Cell::new(black),
                on_changed: RefCell::new(None),
                on_drag_end: RefCell::new(None),
                scroll_enabled: Cell::new(true),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for QsScaleInner {
        const NAME: &'static str = "JmlQsScale";
        type Type = QsScale;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for QsScaleInner {}

    impl WidgetImpl for QsScaleInner {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Vertical => (32, 32, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let w = obj.width() as f64;
            if w <= 0.0 {
                return;
            }
            let f = (self.value.get() / 100.0).clamp(0.0, 1.0);
            let knob_left = KNOB_INSET + f * (w - 2.0 * KNOB_INSET - KNOB_W);
            let track_y = (obj.height() as f64 - TRACK_H) / 2.0;
            // Trough.
            fill_rounded(
                snapshot,
                &graphene::Rect::new(0.0, track_y as f32, w as f32, TRACK_H as f32),
                [13.0, 13.0, 13.0, 13.0],
                &self.surface.get(),
            );
            // Fill: the track's left cap, flat on the right,
            // always ending GAP before the knob.
            if f > 0.0 {
                let fill_w = knob_left - GAP;
                if fill_w > 0.5 {
                    let r = 13.0f64.min(fill_w * 0.5) as f32;
                    fill_rounded(
                        snapshot,
                        &graphene::Rect::new(
                            0.0,
                            track_y as f32,
                            fill_w as f32,
                            TRACK_H as f32,
                        ),
                        [r, 0.0, 0.0, r],
                        &self.active.get(),
                    );
                }
            }
            // Knob: the 5x32 bar, centred on the track.
            fill_rounded(
                snapshot,
                &graphene::Rect::new(
                    knob_left as f32,
                    0.0,
                    KNOB_W as f32,
                    obj.height() as f32,
                ),
                [2.5, 2.5, 2.5, 2.5],
                &self.active.get(),
            );
        }
    }

    fn fill_rounded(
        snapshot: &gtk4::Snapshot,
        rect: &graphene::Rect,
        corners: [f32; 4],
        color: &gdk::RGBA,
    ) {
        let rounded = gsk::RoundedRect::new(
            *rect,
            graphene::Size::new(corners[0], corners[0]),
            graphene::Size::new(corners[1], corners[1]),
            graphene::Size::new(corners[2], corners[2]),
            graphene::Size::new(corners[3], corners[3]),
        );
        snapshot.push_rounded_clip(&rounded);
        snapshot.append_color(color, rect);
        snapshot.pop();
    }

    glib::wrapper! {
        pub struct QsScale(ObjectSubclass<QsScaleInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl QsScale {
        pub fn new() -> Self {
            let obj: Self = glib::Object::new();
            obj.set_focusable(false);
            LIVE_SCALES.with(|list| list.borrow_mut().push(obj.downgrade()));
            let drag = gtk4::GestureDrag::new();
            drag.connect_drag_begin(|gesture, x, _| {
                // Claim the sequence: the panel's own swipe
                // gesture rides on an ancestor and would
                // otherwise turn the page mid-drag (the stock
                // scale's internal gesture claimed it the same
                // way, which is why this only showed up with a
                // hand-rolled slider).
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(w) = gesture
                    .widget()
                    .and_then(|w| w.downcast_ref::<QsScale>().cloned())
                {
                    w.set_from_x(x);
                }
            });
            drag.connect_drag_update(|gesture, offset_x, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                if let Some(w) = gesture
                    .widget()
                    .and_then(|w| w.downcast_ref::<QsScale>().cloned())
                {
                    if let Some((start_x, _)) = gesture.start_point() {
                        w.set_from_x(start_x + offset_x);
                    }
                }
            });
            drag.connect_drag_end(|gesture, _, _| {
                if let Some(w) = gesture
                    .widget()
                    .and_then(|w| w.downcast_ref::<QsScale>().cloned())
                {
                    w.emit_drag_end();
                }
            });
            obj.add_controller(drag);
            let scroll = gtk4::EventControllerScroll::new(
                gtk4::EventControllerScrollFlags::VERTICAL,
            );
            scroll.connect_scroll(|ctrl, _dx, dy| {
                if let Some(w) = ctrl
                    .widget()
                    .and_then(|w| w.downcast_ref::<QsScale>().cloned())
                {
                    if !w.imp().scroll_enabled.get() {
                        // Wheel passes through to the page:
                        // the value only moves by dragging.
                        return gtk4::glib::Propagation::Proceed;
                    }
                    let step = if dy < 0.0 { 5.0 } else { -5.0 };
                    w.set_value(w.value() + step);
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            });
            obj.add_controller(scroll);
            obj
        }

        fn set_from_x(&self, x: f64) {
            let w = self.width() as f64;
            if w <= 0.0 {
                return;
            }
            let travel = w - 2.0 * KNOB_INSET - KNOB_W;
            let f = ((x - KNOB_INSET - KNOB_W / 2.0) / travel).clamp(0.0, 1.0);
            self.set_value(f * 100.0);
        }

        pub fn set_colors(&self, surface: Rgb, active: Rgb) {
            let to_rgba = |c: Rgb| {
                gdk::RGBA::new(
                    c.0 as f32 / 255.0,
                    c.1 as f32 / 255.0,
                    c.2 as f32 / 255.0,
                    1.0,
                )
            };
            let imp = self.imp();
            let (s, a) = (to_rgba(surface), to_rgba(active));
            if imp.surface.get() != s || imp.active.get() != a {
                imp.surface.set(s);
                imp.active.set(a);
                self.queue_draw();
            }
        }

        pub fn value(&self) -> f64 {
            self.imp().value.get()
        }

        pub fn set_value(&self, v: f64) {
            let v = v.clamp(0.0, 100.0);
            let imp = self.imp();
            if (imp.value.get() - v).abs() < f64::EPSILON {
                return;
            }
            imp.value.set(v);
            self.queue_draw();
            if let Some(f) = imp.on_changed.borrow().as_ref() {
                f(self);
            }
        }

        fn emit_drag_end(&self) {
            if let Some(f) = self.imp().on_drag_end.borrow().as_ref() {
                f(self);
            }
        }

        /// Fires once when a pointer drag finishes (not
        /// for scroll steps or programmatic sets), so
        /// consumers can commit on release instead of
        /// applying on every motion tick.
        /// Whether the mouse wheel may step the value
        /// (default: yes). Pages that sit in a scrolled
        /// view turn this off so wheeling over a slider
        /// scrolls the page instead of the value.
        pub fn set_scroll_enabled(&self, enabled: bool) {
            self.imp().scroll_enabled.set(enabled);
        }

        pub fn connect_drag_end<F: Fn(&Self) + 'static>(&self, f: F) {
            *self.imp().on_drag_end.borrow_mut() = Some(Box::new(f));
        }

        pub fn connect_value_changed<F: Fn(&Self) + 'static>(&self, f: F) {
            *self.imp().on_changed.borrow_mut() = Some(Box::new(f));
        }
    }
