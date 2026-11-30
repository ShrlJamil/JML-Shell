// JML Shell — initial scaffold.
//
// A single solid bottom bar built with GTK 4 and gtk4-layer-shell:
// launcher label on the left, active-window placeholder in the middle,
// clock on the right. This exists to prove the native Rust + GTK 4 stack
// on Hyprland end to end; real features come later.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Box as GtkBox, Label, Orientation};
use gtk4_layer_shell::{Edge, Layer, LayerShell};

const APP_ID: &str = "dev.sahruljamil.JMLShell";
const BAR_HEIGHT: i32 = 44;

fn main() {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_bar);
    app.run();
}

fn build_bar(app: &Application) {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();

    // Layer-shell placement: a solid bar pinned to the bottom edge,
    // reserving its own strip of screen space.
    window.init_layer_shell();
    window.set_namespace(Some("jml-shell-bar"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Top, false);
    window.auto_exclusive_zone_enable();

    let bar = GtkBox::new(Orientation::Horizontal, 12);
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    bar.set_height_request(BAR_HEIGHT);

    let launcher = Label::new(Some("JML"));
    bar.append(&launcher);

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    bar.append(&spacer);

    let clock = Label::new(None);
    update_clock(&clock);
    bar.append(&clock);

    // The clock is the one widget that changes on a timer; everything
    // else in the shell is meant to be event-driven.
    let clock_ref = clock.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        match clock_ref.upgrade() {
            Some(label) => {
                update_clock(&label);
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        }
    });

    window.set_child(Some(&bar));
    window.present();
}

fn update_clock(label: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    let text = now.format("%H:%M").expect("format clock");
    label.set_text(&text);
}
