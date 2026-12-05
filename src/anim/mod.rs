//! Panel open/close animation, shared by the start menu,
//! the Control Center, the bar popovers, and the tray
//! flyout.
//!
//! One linear progress value runs each panel: opening
//! drives it 0 to 1 over 200 ms, closing drives it back
//! over 140 ms, and the pose shown is an ease-out-quart
//! of the progress — entrances leap and settle, exits
//! retrace the same curve in a hurry. Toggling
//! mid-flight reverses the direction from the current
//! progress, so nothing ever jumps or restarts.
//!
//! The pose itself is a fade and a small rise. (The
//! start menu's card adds a whisper of scale on top —
//! it is centred on screen, where scale reads as pure
//! growth. The edge-anchored panels deliberately skip
//! it: on a card pinned to the screen's edge, any
//! scale drags its edges sideways against that edge,
//! which the eye reads as a slide.)

use gtk4::glib;
use gtk4_layer_shell::LayerShell;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

pub fn ease_out_quart(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(4)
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
            in_ms: Cell::new(200.0),
            out_ms: Cell::new(140.0),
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
        // Clamp the step to two 60 Hz frames: at a
        // dropped frame or two the animation keeps
        // real-time pace with a slightly larger step
        // instead of stretching into slow motion (the
        // one-frame clamp read as stutter on the big
        // start menu whenever a frame slipped).
        let dt_ms = (((now - last).max(0) as f32) / 1000.0).min(34.0);
        let duration = if self.dir.get() > 0 {
            self.in_ms.get()
        } else {
            self.out_ms.get()
        };
        let p = (self.progress.get() + self.dir.get() as f32 * dt_ms / duration).clamp(0.0, 1.0);
        self.progress.set(p);
        (self.apply)(ease_out_quart(p));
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
        pub rise: Cell<f32>,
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
            let posed = e < 0.999;
            if posed && w > 0.0 && h > 0.0 {
                snapshot.push_opacity(e as f64);
                // Pure vertical travel: no scale, so
                // nothing moves sideways (see the
                // module docs).
                let rise = (1.0 - e as f64) * self.rise.get() as f64;
                let transform = gtk4::gsk::Transform::new()
                    .translate(&gtk4::graphene::Point::new(0.0, rise as f32));
                snapshot.transform(Some(&transform));
            }
            if let Some(child) = self.child.borrow().as_ref() {
                obj.snapshot_child(child, snapshot);
            }
            if posed && w > 0.0 && h > 0.0 {
                // One pop for the opacity group;
                // transform() edits that group's own
                // state rather than pushing a level (a
                // second pop underflows GTK's snapshot
                // stack and aborts — proven live on the
                // start menu card).
                snapshot.pop();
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
        // widget and drives the pose down to 0.
        imp.anim.set(1.0);
        imp.rise.set(28.0);
        let widget = child.clone().upcast::<gtk4::Widget>();
        widget.set_parent(&obj);
        *imp.child.borrow_mut() = Some(widget);
        obj
    }

    pub fn set_anim(&self, e: f32) {
        self.imp().anim.set(e);
        self.queue_draw();
    }

}
