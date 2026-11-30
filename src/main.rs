// JML Shell — a product-oriented desktop shell for Hyprland.
//
// Layout follows the classic bottom bar arrangement: a menu button on
// the left, a Windows-style task area in the centre (one button per app,
// grouped windows, click to focus, click again to cycle that app's
// windows), and the clock on the right. Pinned apps will join the same
// task area later; the grouping model already treats "apps" as the unit.
//
// The bar is event-driven: Hyprland's event socket says when windows
// open, close, move, or change focus, and only then is state refreshed.
// The one-second timer exists solely for the clock label.

mod hypr;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, CenterBox, CssProvider, Image, Label,
    Orientation, ToggleButton,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use hypr::{Client, HyprEvent};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const APP_ID: &str = "dev.sahruljamil.JMLShell";
const SIDEBAR_WIDTH: i32 = 52;
const ICON_SIZE: i32 = 28;

#[derive(Default)]
struct State {
    /// App classes in first-seen order; the task area follows this order
    /// so buttons never jump around when focus changes.
    order: Vec<String>,
    clients: Vec<Client>,
    active_address: String,
    /// class (lowercase) -> icon, resolved once from installed desktop files.
    icons: HashMap<String, gio::Icon>,
}

fn main() {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_bar);
    app.run();
}

const TASK_CSS: &str = "
.task-button { background: transparent; border: none; box-shadow: none; outline: none; padding: 3px; }
.task-button:hover, .task-button:checked, .task-button:active { background: transparent; }
";

fn build_bar(app: &Application) {
    let provider = CssProvider::new();
    provider.load_from_data(TASK_CSS);
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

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

    let state = Rc::new(RefCell::new(State {
        icons: collect_app_icons(),
        ..Default::default()
    }));

    // Left: menu button (label for now; a real icon menu comes later).
    let menu_box = GtkBox::new(Orientation::Horizontal, 0);
    menu_box.append(&Label::new(Some("JML")));

    // Centre: the task area.
    let tasks = GtkBox::new(Orientation::Vertical, 4);

    // Right: clock.
    let clock = Label::new(None);
    update_clock(&clock);
    let clock_ref = clock.downgrade();
    glib::timeout_add_seconds_local(1, move || match clock_ref.upgrade() {
        Some(label) => {
            update_clock(&label);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });

    clock.set_justify(gtk4::Justification::Center);
    clock.set_halign(gtk4::Align::Center);
    menu_box.set_halign(gtk4::Align::Center);
    tasks.set_halign(gtk4::Align::Center);

    let bar = CenterBox::new();
    bar.set_orientation(Orientation::Vertical);
    bar.set_start_widget(Some(&menu_box));
    bar.set_center_widget(Some(&tasks));
    bar.set_end_widget(Some(&clock));
    bar.set_margin_top(12);
    bar.set_margin_bottom(12);
    bar.set_width_request(SIDEBAR_WIDTH);

    window.set_child(Some(&bar));
    window.present();

    // Initial population, then live updates from the event socket.
    refresh(&state, &tasks);
    let (tx, rx) = async_channel::unbounded::<HyprEvent>();
    std::thread::spawn(move || hypr::event_listener(tx));
    glib::MainContext::default().spawn_local(async move {
        while let Ok(event) = rx.recv().await {
            match event {
                HyprEvent::WindowsChanged => refresh(&state, &tasks),
                HyprEvent::ActiveChanged(address) => {
                    state.borrow_mut().active_address = address;
                    refresh(&state, &tasks);
                }
            }
        }
    });
}

/// Re-read the window list and rebuild the task buttons.
fn refresh(state: &Rc<RefCell<State>>, tasks: &GtkBox) {
    let clients = hypr::query_clients();
    {
        let mut st = state.borrow_mut();
        st.clients = clients;
        let new_classes: Vec<String> = st
            .clients
            .iter()
            .map(|c| c.class.clone())
            .filter(|class| !st.order.contains(class))
            .collect();
        st.order.extend(new_classes);
        // Forget apps that are gone entirely.
        let live: Vec<String> = st
            .order
            .iter()
            .filter(|class| st.clients.iter().any(|c| &c.class == *class))
            .cloned()
            .collect();
        st.order = live;
        // The active window may have closed; drop a stale highlight.
        if !st.clients.iter().any(|c| c.address == st.active_address) {
            st.active_address.clear();
        }
    }

    while let Some(child) = tasks.first_child() {
        tasks.remove(&child);
    }

    let theme = gtk4::IconTheme::for_display(&tasks.display());
    let st = state.borrow();
    for class in &st.order {
        let mut windows: Vec<&Client> = st.clients.iter().filter(|c| &c.class == class).collect();
        windows.sort_by_key(|c| c.focus_history);
        let is_active = windows.iter().any(|c| c.address == st.active_address);
        let tooltip = windows
            .first()
            .map(|c| c.title.clone())
            .unwrap_or_else(|| class.clone());

        let button = ToggleButton::new();
        button.add_css_class("task-button");
        button.set_child(Some(&icon_for_class(&theme, &st.icons, class)));
        button.set_tooltip_text(Some(&tooltip));
        button.set_active(is_active);
        button.set_focusable(false);

        let addresses: Vec<String> = windows.iter().map(|c| c.address.clone()).collect();
        let state_click = state.clone();
        button.connect_clicked(move |_| {
            let active = state_click.borrow().active_address.clone();
            let target = match addresses.iter().position(|a| a == &active) {
                // This app is focused and has several windows: cycle.
                Some(pos) if addresses.len() > 1 => {
                    addresses[(pos + 1) % addresses.len()].clone()
                }
                _ => addresses[0].clone(),
            };
            hypr::focus_window(&target);
        });

        tasks.append(&button);
    }
}

fn icon_for_class(
    theme: &gtk4::IconTheme,
    icons: &HashMap<String, gio::Icon>,
    class: &str,
) -> Image {
    if let Some(icon) = icons.get(&class.to_lowercase()) {
        let image = Image::from_gicon(icon);
        image.set_pixel_size(ICON_SIZE);
        return image;
    }
    for name in [class, &class.to_lowercase()] {
        if theme.has_icon(name) {
            let image = Image::from_icon_name(name);
            image.set_pixel_size(ICON_SIZE);
            return image;
        }
    }
    let image = Image::from_icon_name("application-x-executable");
    image.set_pixel_size(ICON_SIZE);
    image
}

/// Map window classes to app icons using the installed desktop files:
/// the file's basename (firefox.desktop -> "firefox") becomes the key,
/// and the icon theme is consulted by class name as a second chance.
fn collect_app_icons() -> HashMap<String, gio::Icon> {
    let mut map = HashMap::new();
    for info in gio::AppInfo::all() {
        let Some(icon) = info.icon() else { continue };
        if let Some(id) = info.id() {
            let key = id
                .trim_end_matches(".desktop")
                .rsplit('/')
                .next()
                .unwrap_or(&id)
                .to_lowercase();
            map.entry(key).or_insert_with(|| icon.clone());
        }
    }
    map
}

fn update_clock(label: &Label) {
    let now = glib::DateTime::now_local().expect("local time");
    let text = now.format("%H\n%M").expect("format clock");
    label.set_text(&text);
}
