//! Panel open/close animation, shared by the start menu,
//! the Control Center, the bar popovers, and the tray
//! flyout.
//!
//! One linear progress value runs each panel: opening
//! drives it 0 to 1 over 120 ms, closing drives it back
//! over 90 ms, and the pose shown is an ease-out cubic
//! of the progress. Toggling mid-flight reverses the
//! direction from the current progress, so nothing ever
//! jumps or restarts. The tick callback rides the
//! window's frame clock, so the frame rate is whatever
//! the display's refresh rate is.
//!
//! The pose is a pop: the card scales from 0.92 to 1
//! about an anchor point on its bottom edge, so it
//! grows out of the bar — the start menu from the
//! bottom centre, the right-hand panels from near
//! their buttons. No fade: a fade forces the whole
//! panel into an offscreen group every frame, which
//! measured at half the frame rate on this machine's
//! GL renderer. (Two earlier poses are retired: the
//! fade-and-rise, whose eased steps popped even at
//! full frame rate, and a clipped full-height slide,
//! which read as the card being cut in mid-air.)

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

pub fn ease_out_cubic(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}

/// The pop pose shared by both pose widgets: the scale
/// for pose factor `e`, and the transform that scales
/// about the anchor point (fractions of the widget's
/// own size, so (0.5, 1.0) is the bottom centre). At
/// rest (e = 1) the caller skips the pose entirely.
pub fn pop_scale(e: f64) -> f64 {
    0.92 + 0.08 * e
}

pub fn pop_transform(w: f64, h: f64, e: f64, anchor: (f64, f64)) -> gtk4::gsk::Transform {
    let s = pop_scale(e);
    let (ax, ay) = (anchor.0 * w, anchor.1 * h);
    gtk4::gsk::Transform::new()
        .translate(&gtk4::graphene::Point::new(ax as f32, ay as f32))
        .scale(s as f32, s as f32)
        .translate(&gtk4::graphene::Point::new(-(ax as f32), -(ay as f32)))
}

// ---------- the animator ----------

pub struct PanelAnim {
    window: gtk4::ApplicationWindow,
    apply: Rc<dyn Fn(f32)>,
    progress: Cell<f32>,
    dir: Cell<i8>,
    open: Cell<bool>,
    ticking: Cell<bool>,
    last_us: Cell<i64>,
    in_ms: Cell<f32>,
    out_ms: Cell<f32>,
    on_settled: std::cell::RefCell<Option<Rc<dyn Fn(bool)>>>,
}

impl PanelAnim {
    /// `apply` receives the eased pose factor (0 hidden,
    /// 1 at rest) whenever it changes. The window is
    /// assumed hidden at birth; the pose starts at 0.
    pub fn new(window: gtk4::ApplicationWindow, apply: impl Fn(f32) + 'static) -> Rc<Self> {
        let anim = Rc::new(Self {
            window,
            apply: Rc::new(apply),
            progress: Cell::new(0.0),
            dir: Cell::new(0),
            open: Cell::new(false),
            ticking: Cell::new(false),
            last_us: Cell::new(0),
            in_ms: Cell::new(120.0),
            out_ms: Cell::new(90.0),
            on_settled: std::cell::RefCell::new(None),
        });
        (anim.apply)(0.0);
        anim
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// Register a callback fired once each time an
    /// open or close run lands (progress reaches 1 or
    /// 0); the argument is the settled state. Heavy
    /// follow-up work belongs here rather than on a
    /// timer, so it can never land mid-flight when
    /// frames slip and the run stretches.
    pub fn set_on_settled(&self, f: impl Fn(bool) + 'static) {
        *self.on_settled.borrow_mut() = Some(Rc::new(f));
    }

    pub fn show(self: &Rc<Self>) {
        if self.open.get() {
            return;
        }
        self.open.set(true);
        self.window.set_visible(true);
        self.dir.set(1);
        self.kick();
    }

    pub fn hide(self: &Rc<Self>) {
        if !self.open.get() {
            return;
        }
        self.open.set(false);
        self.dir.set(-1);
        self.kick();
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.open.get() {
            self.hide();
        } else {
            self.show();
        }
    }

    fn kick(self: &Rc<Self>) {
        if self.ticking.get() {
            return;
        }
        self.ticking.set(true);
        self.last_us.set(0);
        let anim = self.clone();
        self.window
            .add_tick_callback(move |_, clock| anim.on_tick(clock));
    }

    fn on_tick(self: &Rc<Self>, clock: &gtk4::gdk::FrameClock) -> glib::ControlFlow {
        let now = clock.frame_time();
        let last = self.last_us.get();
        self.last_us.set(now);
        if last == 0 {
            return glib::ControlFlow::Continue;
        }
        // Clamp the step to just over one 60 Hz frame:
        // a stall (the first frame after a panel maps
        // is the usual one) must stretch the run a
        // little instead of converting into a leap —
        // with the old two-frame clamp a 50 ms stall
        // became a single jump of half the fade, which
        // the eye read as a pop even at full frame rate.
        let dt_ms = (((now - last).max(0) as f32) / 1000.0).min(20.0);
        let duration = if self.dir.get() > 0 {
            self.in_ms.get()
        } else {
            self.out_ms.get()
        };
        let p = (self.progress.get() + self.dir.get() as f32 * dt_ms / duration).clamp(0.0, 1.0);
        self.progress.set(p);
        (self.apply)(ease_out_cubic(p));
        let done = (self.dir.get() > 0 && p >= 1.0) || (self.dir.get() < 0 && p <= 0.0);
        if done {
            self.dir.set(0);
            self.ticking.set(false);
            if !self.open.get() {
                self.window.set_visible(false);
            }
            if let Some(f) = self.on_settled.borrow().as_ref() {
                f(self.open.get());
            }
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }
}

// ---------- the pose wrapper ----------

mod pose_inner {
    use super::*;

    #[derive(Default)]
    pub struct PoseWidgetInner {
        pub child: RefCell<Option<gtk4::Widget>>,
        pub anim: Cell<f32>,
        pub anchor: Cell<(f32, f32)>,
    }

    use std::cell::RefCell;

    #[glib::object_subclass]
    impl ObjectSubclass for PoseWidgetInner {
        const NAME: &'static str = "JmlPoseWidget";
        type Type = super::PoseWidget;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }

    impl ObjectImpl for PoseWidgetInner {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for PoseWidgetInner {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f64, obj.height() as f64);
            let e = self.anim.get();
            let posed = e < 0.999 && w > 0.0 && h > 0.0;
            if posed {
                // The pop (see the module docs): save /
                // transform / restore brackets the scale
                // around the child only — no node is
                // pushed, so there is no offscreen pass,
                // unlike the retired opacity group. (This
                // gtk4 binding has no push_transform.)
                let (fx, fy) = self.anchor.get();
                snapshot.save();
                snapshot.transform(Some(&super::pop_transform(
                    w,
                    h,
                    e as f64,
                    (fx as f64, fy as f64),
                )));
            }
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            if posed {
                snapshot.restore();
            }
        }
    }

}

glib::wrapper! {
    pub struct PoseWidget(ObjectSubclass<pose_inner::PoseWidgetInner>)
        @extends gtk4::Widget,
        @implements gtk4::Buildable, gtk4::ConstraintTarget;
}

impl PoseWidget {
    pub fn new(child: &impl IsA<gtk4::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        // At rest until a PanelAnim adopts the
        // widget and drives the pose down to 0. The
        // anchor defaults to the bottom centre; panels
        // pinned to a corner move it towards their
        // button with set_anchor.
        imp.anim.set(1.0);
        imp.anchor.set((0.5, 1.0));
        let widget = child.clone().upcast::<gtk4::Widget>();
        widget.set_parent(&obj);
        *imp.child.borrow_mut() = Some(widget);
        obj
    }

    pub fn set_anim(&self, e: f32) {
        self.imp().anim.set(e);
        self.queue_draw();
    }

    /// Where the pop grows from, as fractions of the
    /// widget's own size: (0.5, 1.0) is the bottom
    /// centre, (1.0, 1.0) the bottom-right corner.
    pub fn set_anchor(&self, x: f32, y: f32) {
        self.imp().anchor.set((x, y));
    }

}
