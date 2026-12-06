//! The bar's left widget: the active workspace's
//! number as a small keycap badge, with the focused
//! window's app name over its title beside it. On a
//! vertical bar only the badge shows, so the widget
//! keeps the same face in both orientations.
//!
//! The badge is drawn, not labelled: a top-lit
//! vertical gradient fills a squircle and the number
//! is punched through it as a cutout, so the digit
//! shows whatever sits behind the badge. Its tone
//! follows the workspace's state — a calm tonal fill
//! while the workspace is empty, a solid high-
//! contrast fill once a window is active — which on
//! a vertical bar is the only glanceable sign of
//! whether the workspace holds anything.

use gtk4::cairo;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, DrawingArea, Label, Orientation};
use std::cell::RefCell;
use std::rc::Rc;

use crate::apps::State;
use crate::hypr;
use crate::theme::Rgb;

/// The bar's left-end widget: a drawn number badge
/// plus a two-line column (app name over window
/// title). The badge's (number, has-window) state is
/// shared with its draw function.
#[derive(Clone)]
pub(crate) struct LeftWidget {
    pub(crate) widget: GtkBox,
    pub(crate) badge: DrawingArea,
    pub(crate) badge_state: Rc<RefCell<(String, bool)>>,
    pub(crate) column: GtkBox,
    pub(crate) app: Label,
    pub(crate) title: Label,
}

fn unit(c: Rgb) -> (f64, f64, f64) {
    (
        c.0 as f64 / 255.0,
        c.1 as f64 / 255.0,
        c.2 as f64 / 255.0,
    )
}

fn mix_unit(a: Rgb, b: Rgb, t: f32) -> (f64, f64, f64) {
    let t = t as f64;
    (
        a.0 as f64 / 255.0 * (1.0 - t) + b.0 as f64 / 255.0 * t,
        a.1 as f64 / 255.0 * (1.0 - t) + b.1 as f64 / 255.0 * t,
        a.2 as f64 / 255.0 * (1.0 - t) + b.2 as f64 / 255.0 * t,
    )
}

pub(crate) fn build_left_widget() -> LeftWidget {
    let widget = GtkBox::new(Orientation::Horizontal, 8);
    widget.set_valign(gtk4::Align::Center);

    let badge_state: Rc<RefCell<(String, bool)>> =
        Rc::new(RefCell::new(("1".to_string(), false)));
    let badge = DrawingArea::new();
    badge.set_content_width(28);
    badge.set_content_height(28);
    badge.set_valign(gtk4::Align::Center);
    let draw_state = badge_state.clone();
    badge.set_draw_func(move |_, cr, w, h| {
        let (text, filled) = draw_state.borrow().clone();
        let theme = crate::theme::load_theme();
        let (w, h) = (w as f64, h as f64);
        // Top-lit keycap fill: a whisper of a vertical
        // gradient, lighter at the top edge. The empty
        // state keeps the same shape at a calm tonal
        // alpha; the active state goes solid.
        let grad = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        if filled {
            let top = mix_unit(theme.active, Rgb(255, 255, 255), 0.30);
            let bot = unit(theme.active);
            grad.add_color_stop_rgb(0.0, top.0, top.1, top.2);
            grad.add_color_stop_rgb(1.0, bot.0, bot.1, bot.2);
        } else {
            let c = unit(theme.active);
            grad.add_color_stop_rgba(0.0, c.0, c.1, c.2, 0.45);
            grad.add_color_stop_rgba(1.0, c.0, c.1, c.2, 0.32);
        }
        crate::squircle::path(cr, 0.5, 0.5, w - 1.0, h - 1.0, 8.0);
        cr.set_source(&grad).ok();
        cr.fill().ok();
        // The cutout: the digit is erased from the
        // fill, not printed on it, so it takes the
        // colour of whatever the badge sits on.
        cr.set_operator(cairo::Operator::Clear);
        cr.select_font_face(
            "Roboto",
            cairo::FontSlant::Normal,
            cairo::FontWeight::Bold,
        );
        cr.set_font_size(14.0);
        if let Ok(te) = cr.text_extents(&text) {
            cr.move_to(
                (w - te.width()) / 2.0 - te.x_bearing(),
                (h - te.height()) / 2.0 - te.y_bearing(),
            );
            cr.show_text(&text).ok();
        }
        cr.set_operator(cairo::Operator::Over);
    });

    let column = GtkBox::new(Orientation::Vertical, 0);
    column.set_valign(gtk4::Align::Center);
    let app = Label::new(Some(""));
    app.add_css_class("ws-name");
    app.set_halign(gtk4::Align::Start);
    let title = Label::new(Some("Desktop"));
    title.add_css_class("win-title-sm");
    title.set_halign(gtk4::Align::Start);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(30);
    column.append(&app);
    column.append(&title);
    widget.append(&badge);
    widget.append(&column);
    LeftWidget {
        widget,
        badge,
        badge_state,
        column,
        app,
        title,
    }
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

/// Refresh the left widget from live state: the badge
/// takes the fresh workspace number and the tone of
/// whether a window is active, the column takes the
/// focused window's app name and title. An empty
/// workspace shows the badge beside a lone "Desktop",
/// set at the clock's weight so the fallback does not
/// read as a lesser line. (Orientation only decides
/// whether the column is visible at all;
/// apply_bar_settings owns that.)
pub(crate) fn update_left(state: &Rc<RefCell<State>>, left: &LeftWidget) {
    let n = hypr::active_workspace();
    let st = state.borrow();
    let client = st.clients.iter().find(|c| c.address == st.active_address);
    {
        let mut bs = left.badge_state.borrow_mut();
        let new = (n.to_string(), client.is_some());
        if *bs != new {
            *bs = new;
            left.badge.queue_draw();
        }
    }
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
