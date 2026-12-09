//! Panel open/close animation, shared by the start menu,
//! the Control Center, the bar popovers, and the tray
//! flyout.
//!
//! One linear progress value runs each panel: opening
//! drives it 0 to 1 over 120 ms, closing drives it back
//! over 100 ms. The pose shown is a cubic of the
//! progress: ease-out opening, ease-in-out closing,
//! so a close both leaves and lands gently. Toggling mid-flight reverses the
//! direction from the current progress, so nothing ever
//! jumps or restarts. The tick callback rides the
//! window's frame clock, so the frame rate is whatever
//! the display's refresh rate is.
//!
//! The pose is a pop: the card scales from 0.85 to 1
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
//!
//! An opening run scales the live widget tree, so
//! the panel animates exactly as it looks at that
//! moment. A closing run instead scales a texture
//! of the tree, frozen on the run's first frame:
//! the freeze happens as the close begins, so the
//! frame is never stale, and scaling one texture
//! costs next to nothing next to re-snapshotting a
//! large tree - the Control Center's live tree
//! costs roughly a whole 10 ms frame at 100 Hz and
//! its closes dropped frames there, while a texture
//! close holds the rate (measured 2026-12). The
//! start menu's backdrop does the same for both
//! runs, its tree being too heavy to draw live at
//! all (see crate::squircle).

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// Generation counter for the start menu's frozen
/// content frame: bumped whenever the theme is
/// regenerated, so a texture frozen under the old
/// palette is never reused under the new one.
static FREEZE_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Drop the start menu's frozen frame. Called on
/// theme regeneration: the menu repaints in the new
/// colours, and a frozen frame would carry the old
/// ones into the next run.
pub fn invalidate_frozen() {
    FREEZE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

pub fn freeze_gen() -> u32 {
    FREEZE_GEN.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn ease_out_cubic(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}

pub fn ease_in_out_cubic(p: f32) -> f32 {
    if p < 0.5 {
        4.0 * p * p * p
    } else {
        1.0 - (-2.0 * p + 2.0).powi(3) / 2.0
    }
}

/// The pop pose shared by both pose widgets: the scale
/// for pose factor `e`, and the transform that scales
/// about the anchor point (fractions of the widget's
/// own size, so (0.5, 1.0) is the bottom centre). At
/// rest (e = 1) the caller skips the pose entirely.
pub fn pop_scale(e: f64) -> f64 {
    0.85 + 0.15 * e
}

pub fn pop_transform(w: f64, h: f64, e: f64, anchor: (f64, f64)) -> gtk4::gsk::Transform {
    let s = pop_scale(e);
    let (ax, ay) = (anchor.0 * w, anchor.1 * h);
    gtk4::gsk::Transform::new()
        .translate(&gtk4::graphene::Point::new(ax as f32, ay as f32))
        .scale(s as f32, s as f32)
        .translate(&gtk4::graphene::Point::new(-(ax as f32), -(ay as f32)))
}

/// Render a widget subtree into a texture of the
/// given size, using the host window's own renderer.
/// Used by the start menu's backdrop, which freezes
/// its content while a pop run is in flight (see
/// crate::squircle). Any failure along the way (no
/// native, no renderer, an empty render) returns
/// None; the caller then draws the live child.
pub fn render_child_texture(
    host: &gtk4::Widget,
    child: &gtk4::Widget,
    w: i32,
    h: i32,
) -> Option<gtk4::gdk::Texture> {
    let snap = gtk4::Snapshot::new();
    host.snapshot_child(child, &snap);
    let node = snap.to_node()?;
    let renderer = host.native().and_then(|n| n.renderer())?;
    Some(renderer.render_texture(
        &node,
        Some(&gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)),
    ))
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
    warm: std::cell::RefCell<Option<gtk4::TickCallbackId>>,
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
            out_ms: Cell::new(100.0),
            warm: std::cell::RefCell::new(None),
            on_settled: std::cell::RefCell::new(None),
        });
        (anim.apply)(0.0);
        anim
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// True while a show or hide run is in flight.
    pub fn is_animating(&self) -> bool {
        self.ticking.get()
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
        // Keep the window's frame clock cycling for as
        // long as the panel is open. A mapped, idle
        // window's clock stops, and a close that starts
        // from a stopped clock gets its frames delivered
        // at half rate while the clock re-syncs — the
        // warm-up below measured exactly that, a 50 ms
        // frame followed by 33 ms frames on every close.
        // The callback never queues a draw, so a tick
        // with no damage paints nothing.
        if self.warm.borrow().is_none() {
            let id = self
                .window
                .add_tick_callback(|_, _| glib::ControlFlow::Continue);
            *self.warm.borrow_mut() = Some(id);
        }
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
        // Clamp the step to just over one frame at the
        // display's own refresh interval: a stall (the
        // first frame after a panel maps is the usual
        // one) must stretch the run a little instead of
        // converting into a leap — with the old two-frame
        // clamp a 50 ms stall became a single jump of
        // half the fade, which the eye read as a pop even
        // at full frame rate. The interval comes from the
        // frame clock, so the clamp follows whatever
        // refresh rate the panel's display runs at
        // instead of assuming 60 Hz.
        let raw_us = (now - last).max(0);
        let interval_us = clock
            .current_timings()
            .map(|t| t.refresh_interval())
            .filter(|iv| *iv > 0)
            .unwrap_or(16_667);
        let cap_us = (interval_us * 3 / 2).clamp(6_000, 40_000);
        let dt_ms = (raw_us.min(cap_us) as f32) / 1000.0;
        let duration = if self.dir.get() > 0 {
            self.in_ms.get()
        } else {
            self.out_ms.get()
        };
        let p = (self.progress.get() + self.dir.get() as f32 * dt_ms / duration).clamp(0.0, 1.0);
        self.progress.set(p);
        // The curve follows the direction: an
        // opening runs ease-out (fast start, gentle
        // landing), a closing runs ease-in-out.
        // Ease-out on a closing would hand it the
        // mirror shape - the pose factor works out
        // to 1 - t^3 over the run, gentle at the
        // start and plunging at the end, so the card
        // dropped the last of its shrink in the
        // final frames and then vanished.
        let eased = if self.dir.get() > 0 {
            ease_out_cubic(p)
        } else {
            ease_in_out_cubic(p)
        };
        (self.apply)(eased);
        let done = (self.dir.get() > 0 && p >= 1.0) || (self.dir.get() < 0 && p <= 0.0);
        if done {
            self.dir.set(0);
            self.ticking.set(false);
            if !self.open.get() {
                self.window.set_visible(false);
                if let Some(id) = self.warm.borrow_mut().take() {
                    id.remove();
                }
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
        /// True while the pose is travelling towards
        /// hidden: the closing run draws close_tex
        /// instead of the live child.
        pub closing: Cell<bool>,
        pub close_tex: RefCell<Option<gtk4::gdk::Texture>>,
        pub close_key: Cell<(i32, i32)>,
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

    impl PoseWidgetInner {
        /// The closing run's texture: the child
        /// rendered once, at the size it has now, on
        /// the first posed frame of the run, through
        /// the host's own renderer - the same helper
        /// the start menu's backdrop uses.
        fn close_texture(
            &self,
            obj: &super::PoseWidget,
        ) -> Option<gtk4::gdk::Texture> {
            let (w, h) = (obj.width(), obj.height());
            if self.close_key.get() == (w, h) {
                if let Some(tex) = self.close_tex.borrow().as_ref() {
                    return Some(tex.clone());
                }
            }
            let child = self.child.borrow().as_ref()?.clone();
            let tex = super::render_child_texture(
                obj.upcast_ref::<gtk4::Widget>(),
                &child,
                w,
                h,
            )?;
            *self.close_tex.borrow_mut() = Some(tex.clone());
            self.close_key.set((w, h));
            Some(tex)
        }

    }

    impl WidgetImpl for PoseWidgetInner {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width(), obj.height());
            let e = self.anim.get();
            let posed = e < 0.999 && w > 0 && h > 0;
            if !posed {
                if let Some(child) = self.child.borrow().as_ref() {
                    obj.snapshot_child(child, snapshot);
                }
                return;
            }
            // The pop (see the module docs): save /
            // transform / restore brackets the scale.
            // (This gtk4 binding has no push_transform.)
            // Inside it, an opening run draws the live
            // child, while a closing run scales the
            // texture frozen when the close began.
            let (fx, fy) = self.anchor.get();
            snapshot.save();
            snapshot.transform(Some(&super::pop_transform(
                w as f64,
                h as f64,
                e as f64,
                (fx as f64, fy as f64),
            )));
            // On a closing run, the last third of
            // the pose also fades: the shrink stays
            // a pure pop for the first two thirds,
            // and only the end dissolves instead of
            // the card vanishing at 85% scale. The
            // same fade the start menu's backdrop
            // runs on its own closing run.
            let fade = if self.closing.get() && e < 1.0 / 3.0 {
                Some((e * 3.0) as f64)
            } else {
                None
            };
            if let Some(o) = fade {
                snapshot.push_opacity(o);
            }
            let tex = if self.closing.get() {
                self.close_texture(&obj)
            } else {
                None
            };
            match tex {
                Some(tex) => snapshot.append_texture(
                    &tex,
                    &gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32),
                ),
                None => {
                    if let Some(child) = self.child.borrow().as_ref() {
                        obj.snapshot_child(child, snapshot);
                    }
                }
            }
            if fade.is_some() {
                snapshot.pop();
            }
            snapshot.restore();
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
        let imp = self.imp();
        let prev = imp.anim.get();
        imp.anim.set(e);
        if e < prev {
            // Travelling towards hidden. A decrease
            // that starts from rest opens a closing
            // run: drop any older texture, so the
            // snapshot freezes the child as it stands
            // at this moment.
            if prev >= 0.999 {
                *imp.close_tex.borrow_mut() = None;
            }
            imp.closing.set(true);
        } else if e > prev {
            imp.closing.set(false);
        }
        if e >= 0.999 {
            // At rest again: the run and its texture
            // are over.
            *imp.close_tex.borrow_mut() = None;
            imp.closing.set(false);
        }
        self.queue_draw();
    }

    /// Where the pop grows from, as fractions of the
    /// widget's own size: (0.5, 1.0) is the bottom
    /// centre, (1.0, 1.0) the bottom-right corner.
    pub fn set_anchor(&self, x: f32, y: f32) {
        self.imp().anchor.set((x, y));
    }

}
