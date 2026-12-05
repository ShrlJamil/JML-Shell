//! The centred task group: pinned launchers and
//! running windows as one row of buttons, rebuilt
//! from the shared state whenever Hyprland reports
//! a window change. A button's right-click menu
//! pins, unpins, opens a new window or closes the
//! app's windows; while that menu is open a
//! rebuild is deferred so the menu's anchor is
//! never destroyed under it.

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, Button, GestureClick, Image, Label, Orientation, Popover, Separator,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::apps::{note_launch, save_pins, AppDb, AppEntry, State};
use crate::assets::icon_texture;
use crate::hypr::{self, Client, HyprEvent};

/// The group a window belongs to: its app's desktop id when the class
/// resolves to an installed app, else the lowercased class itself.
fn group_key(db: &AppDb, class: &str) -> String {
    let lower = class.to_lowercase();
    db.by_class
        .get(&lower)
        .map(|entry| entry.id.clone())
        .unwrap_or(lower)
}

/// One row of a task button's right-click menu.
fn menu_item(pop: &Popover, label: &str, f: impl Fn() + 'static) -> Button {
    let btn = Button::new();
    btn.add_css_class("qs-popbtn");
    btn.set_focusable(false);
    let l = Label::new(Some(label));
    l.set_halign(gtk4::Align::Start);
    l.set_max_width_chars(52);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    btn.set_child(Some(&l));
    let pop_ref = pop.clone();
    btn.connect_clicked(move |_| {
        pop_ref.popdown();
        f();
    });
    btn
}

/// The right-click menu for one task button: the app's windows
/// (click one to focus it), Launch when the app is not running,
/// pin or unpin, and close-all for a running app. The frame is a
/// bar-local class (the Control Center's qs-pop frame would paint
/// its palette brown around the menu); the rows reuse qs-popbtn.
pub(crate) fn task_menu(
    anchor: &Button,
    state: &Rc<RefCell<State>>,
    tasks: &GtkBox,
    key: &str,
    entry: Option<Rc<AppEntry>>,
    windows: Vec<(String, String)>,
    pinned: bool,
) {
    let pop = Popover::new();
    pop.set_has_arrow(false);
    pop.set_position(gtk4::PositionType::Top);
    pop.add_css_class("task-menu");
    let content = GtkBox::new(Orientation::Vertical, 2);
    content.set_size_request(180, -1);

    let mut any_above = false;
    if windows.is_empty() {
        if let Some(app) = &entry {
            let launch = app.clone();
            let launch_state = state.clone();
            let item = menu_item(&pop, "Launch", move || {
                note_launch(&launch_state, &launch.id);
                let files: &[gio::File] = &[];
                let _ = launch
                    .info
                    .launch(files, Option::<&gio::AppLaunchContext>::None);
            });
            content.append(&item);
            any_above = true;
        }
    } else {
        for (address, window_title) in &windows {
            let address = address.clone();
            let item = menu_item(&pop, window_title, move || {
                hypr::focus_window(&address);
            });
            content.append(&item);
        }
        any_above = true;
    }
    if any_above {
        let sep = Separator::new(Orientation::Horizontal);
        sep.set_margin_top(3);
        sep.set_margin_bottom(3);
        content.append(&sep);
    }

    // New window for a running app: relaunch it. Multi-window
    // apps open a fresh window; single-instance apps (Telegram)
    // just raise the window they already have.
    if !windows.is_empty() {
        if let Some(app) = &entry {
            let launch = app.clone();
            let launch_state = state.clone();
            let item = menu_item(&pop, "New window", move || {
                note_launch(&launch_state, &launch.id);
                let files: &[gio::File] = &[];
                let _ = launch
                    .info
                    .launch(files, Option::<&gio::AppLaunchContext>::None);
            });
            content.append(&item);
        }
    }

    let pin_state = state.clone();
    let pin_tasks = tasks.clone();
    let pin_key = key.to_string();
    let pin_item = menu_item(
        &pop,
        if pinned {
            "Unpin from taskbar"
        } else {
            "Pin to taskbar"
        },
        move || {
            {
                let mut st = pin_state.borrow_mut();
                if st.pins.contains(&pin_key) {
                    st.pins.retain(|p| p != &pin_key);
                } else {
                    st.pins.push(pin_key.clone());
                }
                save_pins(&st.pins);
            }
            refresh(&pin_state, &pin_tasks);
        },
    );
    content.append(&pin_item);

    if !windows.is_empty() {
        let addresses: Vec<String> = windows.iter().map(|(a, _)| a.clone()).collect();
        let close_item = menu_item(&pop, "Close all windows", move || {
            for address in &addresses {
                hypr::close_window(address);
            }
        });
        content.append(&close_item);
    }

    state.borrow_mut().menu_open = true;
    let close_state = state.clone();
    let close_tasks = tasks.clone();
    pop.connect_unmap(move |_| {
        let flush = {
            let mut st = close_state.borrow_mut();
            st.menu_open = false;
            std::mem::take(&mut st.pending_refresh)
        };
        if flush {
            refresh(&close_state, &close_tasks);
        }
    });

    pop.set_child(Some(&content));
    pop.set_parent(anchor);
    pop.popup();
}

/// Re-read the window list, rebuild the task buttons, and update
/// the top bar's window-class label.
pub(crate) fn refresh(state: &Rc<RefCell<State>>, tasks: &GtkBox) {
    {
        let mut st = state.borrow_mut();
        if st.menu_open {
            st.pending_refresh = true;
            return;
        }
    }
    let clients = hypr::query_clients();

    // (group key, entry if known, windows) in display order: pins in
    // config order first, then running unpinned apps first-seen.
    let mut entries: Vec<(String, Option<Rc<AppEntry>>, Vec<Client>)> = Vec::new();
    {
        let mut st = state.borrow_mut();
        st.clients = clients;

        let mut groups: HashMap<String, Vec<Client>> = HashMap::new();
        for client in &st.clients {
            groups
                .entry(group_key(&st.db, &client.class))
                .or_default()
                .push(client.clone());
        }

        // Maintain first-seen order over unpinned groups only; pinned
        // groups take their order from the config instead.
        let live_unpinned: Vec<String> = groups
            .keys()
            .filter(|key| !st.pins.contains(*key))
            .cloned()
            .collect();
        for key in &live_unpinned {
            if !st.order.contains(key) {
                st.order.push(key.clone());
            }
        }
        st.order.retain(|key| live_unpinned.contains(key));

        // The active window may have closed; drop a stale highlight.
        if !st.clients.iter().any(|c| c.address == st.active_address) {
            st.active_address.clear();
        }

        for pin in &st.pins {
            let entry = st.db.by_id.get(pin).cloned();
            let windows = groups.remove(pin).unwrap_or_default();
            entries.push((pin.clone(), entry, windows));
        }
        let order = st.order.clone();
        for key in order {
            let Some(windows) = groups.remove(&key) else {
                continue;
            };
            let entry = st.db.by_id.get(&key).cloned();
            entries.push((key, entry, windows));
        }
    }

    while let Some(child) = tasks.first_child() {
        tasks.remove(&child);
    }

    let theme = gtk4::IconTheme::for_display(&tasks.display());
    for (key, entry, mut windows) in entries {
        windows.sort_by_key(|c| c.focus_history);
        let running = !windows.is_empty();
        let active_address = state.borrow().active_address.clone();
        let is_active = running && windows.iter().any(|c| c.address == active_address);

        let image = task_icon(state, &theme, &key, entry.as_deref());
        image.set_pixel_size(crate::barcfg::get().icon_size);

        let dot = GtkBox::new(Orientation::Horizontal, 0);
        dot.add_css_class("dot");
        if is_active {
            dot.add_css_class("dot-focus");
            dot.set_size_request(14, 4);
        } else if running {
            dot.add_css_class("dot-run");
            dot.set_size_request(5, 4);
        } else {
            dot.set_size_request(5, 4);
        }
        dot.set_halign(gtk4::Align::Center);

        let content = GtkBox::new(Orientation::Vertical, 2);
        content.append(&image);
        content.append(&dot);

        let button = Button::new();
        button.add_css_class("task-button");
        button.set_child(Some(&content));
        button.set_focusable(false);
        let tooltip = match (entry.as_ref(), windows.first()) {
            (_, Some(window)) => window.title.clone(),
            (Some(app), None) => app.name.clone(),
            (None, None) => key.clone(),
        };
        button.set_tooltip_text(Some(&tooltip));

        let addresses: Vec<String> = windows.iter().map(|c| c.address.clone()).collect();
        let state_click = state.clone();
        let launch = entry.clone();
        button.connect_clicked(move |_| {
            if addresses.is_empty() {
                // Pinned and not running: launch it.
                if let Some(app) = &launch {
                    note_launch(&state_click, &app.id);
                    let files: &[gio::File] = &[];
                    let _ = app
                        .info
                        .launch(files, Option::<&gio::AppLaunchContext>::None);
                }
                return;
            }
            // Noctalia's rule: one window focuses it, several cycle
            // to the window after the focused one.
            let active = state_click.borrow().active_address.clone();
            let target = match addresses.iter().position(|a| a == &active) {
                Some(pos) if addresses.len() > 1 => {
                    addresses[(pos + 1) % addresses.len()].clone()
                }
                _ => addresses[0].clone(),
            };
            hypr::focus_window(&target);
        });

        // Right-click opens the app's menu (windows, pin, close).
        let gesture = GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        let menu_state = state.clone();
        let menu_tasks = tasks.clone();
        let menu_key = key.clone();
        let menu_entry = entry.clone();
        let menu_windows: Vec<(String, String)> = windows
            .iter()
            .map(|c| (c.address.clone(), c.title.clone()))
            .collect();
        let menu_pinned = state.borrow().pins.contains(&key);
        gesture.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(btn) = g
                .widget()
                .and_then(|w| w.downcast::<Button>().ok())
            {
                task_menu(
                    &btn,
                    &menu_state,
                    &menu_tasks,
                    &menu_key,
                    menu_entry.clone(),
                    menu_windows.clone(),
                    menu_pinned,
                );
            }
        });
        button.add_controller(gesture);

        tasks.append(&button);
    }

    // The active window's class is no longer displayed here:
    // it moves to the planned two-row widget at the bar's left
    // end (workspace indicator above, window title below).
}

/// "kitty" -> "Kitty"; leaves the rest of the string untouched.
fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => {
            first.to_uppercase().collect::<String>() + chars.as_str()
        }
        None => String::new(),
    }
}

/// The icon for one task button: the app's own icon in its
/// original colours, cached per group key. Falls back to the
/// themed icon untouched when the file behind it cannot be
/// reached (e.g. a resource icon with no file behind it).
pub(crate) fn task_icon(
    state: &Rc<RefCell<State>>,
    theme: &gtk4::IconTheme,
    key: &str,
    entry: Option<&AppEntry>,
) -> Image {
    if let Some(texture) = state.borrow().icon_textures.borrow().get(key) {
        return Image::from_paintable(Some(texture));
    }
    let icon = entry.map(|app| app.icon.clone()).or_else(|| {
        theme
            .has_icon(key)
            .then(|| gio::ThemedIcon::new(key).upcast::<gio::Icon>())
    });
    if let Some(icon) = icon {
        if let Some(texture) = icon_texture(theme, &icon) {
            state
                .borrow()
                .icon_textures
                .borrow_mut()
                .insert(key.to_string(), texture.clone());
            return Image::from_paintable(Some(&texture));
        }
        return Image::from_gicon(&icon);
    }
    Image::from_icon_name("application-x-executable")
}