// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Current form: a slim left sidebar holding the menu label at the top
// and the clock at the bottom. The task area (open-app buttons in the
// middle) was removed at the owner's request; it lives in git history
// (commit d79037a) if it is ever wanted back. With no window data to
// track, the shell needs no Hyprland IPC at all: the one-second timer
// exists solely for the clock label.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Box as GtkBox, CenterBox, Label, Orientation};
use gtk4_layer_shell::{Edge, Layer, LayerShell};

const APP_ID: &str = "dev.sahruljamil.JMLShell";
const SIDEBAR_WIDTH: i32 = 52;

fn main() {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_sidebar);
    app.run();
}

fn build_sidebar(app: &Application) {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell")
        .build();

    window.init_layer_shell();
    window.set_namespace(Some("jml-shell-sidebar"));
    window.set_layer(Layer::Top);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Right, false);
    window.auto_exclusive_zone_enable();

    let menu_box = GtkBox::new(Orientation::Horizontal, 0);
    menu_box.set_halign(gtk4::Align::Center);
    menu_box.append(&Label::new(Some("JML")));

    let clock = Label::new(None);
    clock.set_justify(gtk4::Justification::Center);
    clock.set_halign(gtk4::Align::Center);
    update_clock(&clock);
    let clock_ref = clock.downgrade();
    glib::timeout_add_seconds_local(1, move || match clock_ref.upgrade() {
        Some(label) => {
            update_clock(&label);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Vertical);
    bar.set_start_widget(Some(&menu_box));
    bar.set_end_widget(Some(&clock));
    bar.set_margin_top(12);
    bar.set_margin_bottom(12);
    bar.set_width_request(SIDEBAR_WIDTH);

    window.set_child(Some(&bar));
    window.present();
}

fn update_clock(label: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    let text = now.format("%H\n%M").expect("format clock");
    label.set_text(&text);
}
