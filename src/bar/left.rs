//! The bar's window-title column beside the start
//! button: the focused window's app name over its
//! title, the two text lines the old left widget
//! carried. The workspace number badge that used
//! to sit beside them is gone — the start button's
//! tiles and star are the workspace indicator now.
//! On a vertical bar the column hides
//! (apply_bar_settings owns that), as it did
//! before.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label, Orientation};
use std::cell::RefCell;
use std::rc::Rc;

use crate::apps::State;

/// The two-line column: app name over window title.
#[derive(Clone)]
pub(crate) struct TitleColumn {
    pub(crate) column: GtkBox,
    app: Label,
    title: Label,
}

pub(crate) fn build_title_column() -> TitleColumn {
    let column = GtkBox::new(Orientation::Vertical, 0);
    column.set_valign(gtk4::Align::Center);
    let app = Label::new(Some(""));
    app.add_css_class("ws-name");
    app.set_halign(gtk4::Align::Start);
    app.set_visible(false);
    let title = Label::new(Some("Desktop"));
    title.add_css_class("win-title-sm");
    title.add_css_class("ws-desktop");
    title.set_halign(gtk4::Align::Start);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(30);
    column.append(&app);
    column.append(&title);
    TitleColumn { column, app, title }
}

/// The display name for a window class: the desktop
/// entry's name when the class is known (the same
/// index the task buttons use), otherwise the raw
/// class prettified — last dotted segment,
/// capitalised ("org.gnome.Nautilus" → "Nautilus",
/// "firefox" → "Firefox").
fn app_name(state: &State, class: &str) -> String {
    if let Some(entry) = state.db.by_class.get(&class.to_lowercase()) {
        return entry.name.clone();
    }
    let seg = class.rsplit('.').next().unwrap_or(class);
    let mut chars = seg.chars();
    match chars.next() {
        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
        None => class.to_string(),
    }
}

/// Refresh the column from live state: the focused
/// window's app name and title. An empty workspace
/// shows a lone "Desktop" at the clock's weight so
/// the fallback does not read as a lesser line; a
/// focused window with no title keeps its app name
/// over a plain-weight "Desktop". (Orientation only
/// decides whether the column is visible at all;
/// apply_bar_settings owns that.)
pub(crate) fn update_title(state: &Rc<RefCell<State>>, left: &TitleColumn) {
    let st = state.borrow();
    let client = st.clients.iter().find(|c| c.address == st.active_address);
    match client {
        Some(c) => {
            left.app.set_text(&app_name(&st, &c.class));
            left.app.set_visible(true);
            left.title.remove_css_class("ws-desktop");
            if c.title.is_empty() {
                left.title.set_text("Desktop");
            } else {
                left.title.set_text(&c.title);
            }
        }
        None => {
            left.app.set_visible(false);
            left.title.add_css_class("ws-desktop");
            left.title.set_text("Desktop");
        }
    }
}
