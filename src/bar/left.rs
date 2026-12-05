//! The bar's left widget: two stacked rows, the
//! active workspace's name over the focused
//! window's title, kept current from the shared
//! shell state on every Hyprland event.

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Label, Orientation};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::apps::State;
use crate::hypr;

/// The bar's left-end widget: two stacked labels, the active
/// workspace over the active window's title.
#[derive(Clone)]
pub(crate) struct LeftWidget {
    pub(crate) widget: GtkBox,
    pub(crate) workspace: Label,
    pub(crate) title: Label,
}

pub(crate) fn build_left_widget() -> LeftWidget {
    let widget = GtkBox::new(Orientation::Vertical, 0);
    widget.set_valign(gtk4::Align::Center);
    let workspace = Label::new(Some("Workspace 1"));
    workspace.add_css_class("ws-name");
    workspace.set_halign(gtk4::Align::Start);
    let title = Label::new(Some("Desktop"));
    title.add_css_class("win-title-sm");
    title.set_halign(gtk4::Align::Start);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(30);
    widget.append(&workspace);
    widget.append(&title);
    LeftWidget {
        widget,
        workspace,
        title,
    }
}

/// Refresh the left widget's two lines from live state: the
/// workspace id is queried fresh (switches are rare), the
/// title comes from the tracked active window, with "Desktop"
/// when nothing is focused.
pub(crate) fn update_left(state: &Rc<RefCell<State>>, left: &LeftWidget) {
    left.workspace
        .set_text(&format!("Workspace {}", hypr::active_workspace()));
    let st = state.borrow();
    let title = st
        .clients
        .iter()
        .find(|c| c.address == st.active_address)
        .map(|c| c.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Desktop".to_string());
    left.title.set_text(&title);
}