//! The shell's Settings: a real Hyprland window owned by
//! the shell process. Unlike every other surface in this
//! crate it is NOT a layer-shell surface: it is a plain
//! GtkWindow on its own GtkApplication id, so Hyprland
//! manages it like any app window (bar entry, focus,
//! move, resize, window rules), while it stays part of the
//! shell — same process, same state files, opened from the
//! Control Center gear, the start menu rail, or
//! `jml-shell --settings`.
//!
//! The layout follows the start menu's family: a navigation
//! rail rides attached to the left of the content body, two
//! panels in one rounded card. Each page lives in its own
//! file; Appearance and About are real, the rest are
//! placeholders in the rail until their turn comes.

use gtk4::prelude::*;
use gtk4::{
    Application, Box as GtkBox, Button, CssProvider, Image, Label, Orientation,
    ScrolledWindow, SearchEntry, Stack, StackTransitionType, Window,
};
use std::cell::RefCell;
use std::rc::Rc;

use crate::theme::{load_theme, theme_css};

mod about;
mod appearance;
mod bar;
mod display;
mod lock;
mod icons;
mod sound;
mod clock;
mod connected;
mod quick;
mod contain_picture;

const SETTINGS_APP_ID: &str = "dev.sahruljamil.JMLShell.Settings";

thread_local! {
    static SETTINGS_APP: RefCell<Option<Application>> =
        const { RefCell::new(None) };
    static SETTINGS_WIN: RefCell<Option<Window>> =
        const { RefCell::new(None) };
    /// The open window's page switcher, so open_settings_at
    /// can navigate a window that is already open.
    static SETTINGS_SHOW: RefCell<Option<Rc<dyn Fn(&str)>>> =
        const { RefCell::new(None) };
    /// The page a not-yet-built window should land on.
    static SETTINGS_PENDING: RefCell<Option<&'static str>> =
        const { RefCell::new(None) };
    /// The window carries its own theme provider (the global
    /// one belongs to the Control Center), so a colour-scheme
    /// flip from the Appearance page can reload it here.
    static SETTINGS_PROVIDER: RefCell<Option<CssProvider>> =
        const { RefCell::new(None) };
}

struct Page {
    id: &'static str,
    icon: &'static str,
    title: &'static str,
}

const PAGES: &[Page] = &[
    Page { id: "quick-settings", icon: "set-quick", title: "Quick Settings" },
    Page { id: "appearance", icon: "set-appearance", title: "Appearance" },
    Page { id: "display", icon: "display-mode", title: "Display" },
    Page { id: "bar", icon: "set-bar", title: "Bar" },
    Page { id: "sound", icon: "set-media", title: "Sound" },
    Page { id: "icons", icon: "set-icons", title: "Icons" },
    Page { id: "clock-date", icon: "set-clock", title: "Clock & Date" },
    Page { id: "lock-screen", icon: "set-lock", title: "Lock Screen" },
    Page { id: "connected-device", icon: "set-connected", title: "Connected device" },
    Page { id: "about", icon: "sm-about", title: "About" },
];

/// Open the Settings window at a given page, or raise the
/// one already open and navigate it there. The start menu's
/// About row lands here directly, at Sahrul's request.
pub fn open_settings_at(id: &'static str) {
    let existing = SETTINGS_WIN.with(|slot| slot.borrow().clone());
    if let Some(win) = existing {
        SETTINGS_SHOW.with(|slot| {
            if let Some(show) = slot.borrow().as_ref() {
                show(id);
            }
        });
        refresh_glyphs();
        win.present();
        return;
    }
    SETTINGS_PENDING.with(|slot| *slot.borrow_mut() = Some(id));
    open_settings();
}

/// Open the Settings window, or raise the one already open.
pub fn open_settings() {
    let existing = SETTINGS_WIN.with(|slot| slot.borrow().clone());
    if let Some(win) = existing {
        refresh_glyphs();
        win.present();
        return;
    }
    let app = SETTINGS_APP.with(|slot| {
        if let Some(app) = slot.borrow().clone() {
            return app;
        }
        let app = Application::builder()
            .application_id(SETTINGS_APP_ID)
            .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
            .build();
        let _ = app.register(None::<&gtk4::gio::Cancellable>);
        *slot.borrow_mut() = Some(app.clone());
        app
    });
    let win = build_window(&app);
    SETTINGS_WIN.with(|slot| *slot.borrow_mut() = Some(win.clone()));
    win.present();
}

/// Reload this window's theme provider from a fresh palette
/// read. Called after the Appearance page flips the colour
/// scheme and the palette has had a moment to regenerate.
pub(crate) fn reload_theme() {
    SETTINGS_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            provider.load_from_data(&theme_css(&load_theme()));
        }
    });
    refresh_glyphs();
    appearance::refresh_seeds();
}

/// A modal child of the Settings window, for flows
/// that take over for a moment (the wallpaper
/// eyedropper): same application, so the same window
/// class and Hyprland rule size it like its parent,
/// and the shared theme provider so it matches.
pub(crate) fn modal_window(parent: &Window, title: &str) -> Window {
    let app = SETTINGS_APP.with(|slot| slot.borrow().clone());
    let mut builder = Window::builder()
        .title(title)
        .default_width(parent.width())
        .default_height(parent.height())
        .decorated(false)
        .modal(true)
        .transient_for(parent);
    if let Some(app) = app.as_ref() {
        builder = builder.application(app);
    }
    let window = builder.build();
    window.add_css_class("set-window");
    SETTINGS_PROVIDER.with(|slot| {
        if let Some(provider) = slot.borrow().as_ref() {
            window
                .style_context()
                .add_provider(provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    });
    window
}

fn scrolled(child: &impl IsA<gtk4::Widget>) -> ScrolledWindow {
    let sw = ScrolledWindow::new();
    sw.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    sw.set_child(Some(child));
    sw.set_vexpand(true);
    sw
}

/// The theme's muted text colour as a glyph tint, matching
/// the colour the CSS used to give the muted theme icons.
fn muted_tint() -> (f32, f32, f32) {
    let m = crate::theme::load_theme().text_muted;
    (m.0 as f32, m.1 as f32, m.2 as f32)
}

/// One settings glyph: the bundled asset of that name when
/// one exists, baked in the seat's colour (the plain icon
/// colour, or muted where the CSS muted the theme icon),
/// and the icon theme's glyph otherwise, so seats without a
/// bundled glyph keep their theme icon. The CSS class stays
/// on either way; it colours the fallback and is inert on a
/// baked paintable.
/// Re-tint a Theme Mode segment icon for its state.
/// The active segment sits on the filled accent pill,
/// so its icon takes the same dark on_active colour
/// as its label; the inactive segment keeps the
/// plain icon tint.
fn set_seg_icon(img: &Image, asset: &str, active: bool) {
    let tex = if active {
        let c = crate::theme::load_theme().on_active;
        crate::assets::asset_texture_tinted(asset, (c.0 as f32, c.1 as f32, c.2 as f32))
    } else {
        crate::assets::asset_texture(asset)
    };
    if let Some(tex) = tex {
        img.set_paintable(Some(&tex));
    }
}

thread_local! {
    /// Every baked glyph image in the Settings window, with
    /// the asset and bake it came from, so a palette move can
    /// re-bake them all instead of leaving the colours of
    /// whenever the window was built.
    static GLYPH_REGISTRY: RefCell<Vec<(Image, String, bool)>> =
        const { RefCell::new(Vec::new()) };
}

/// Re-bake every registered glyph at the current palette.
/// Called when the window is presented and whenever the
/// theme provider reloads, so the icons follow wallpaper
/// and light/dark moves in real time like the CSS does.
pub(crate) fn refresh_glyphs() {
    GLYPH_REGISTRY.with(|slot| {
        for (img, asset, muted) in slot.borrow().iter() {
            let tex = if *muted {
                crate::assets::asset_texture_tinted(asset, muted_tint())
            } else {
                crate::assets::asset_texture(asset)
            };
            if let Some(tex) = tex {
                img.set_paintable(Some(&tex));
            }
        }
    });
}

pub(super) fn glyph_icon(asset: &str, fallback: &str, size: i32, muted: bool) -> Image {
    let img = Image::new();
    img.set_pixel_size(size);
    let tex = if muted {
        crate::assets::asset_texture_tinted(asset, muted_tint())
    } else {
        crate::assets::asset_texture(asset)
    };
    match tex {
        Some(tex) => {
            img.set_paintable(Some(&tex));
            GLYPH_REGISTRY.with(|slot| {
                slot.borrow_mut()
                    .push((img.clone(), asset.to_string(), muted));
            });
        }
        None => img.set_icon_name(Some(fallback)),
    }
    img
}

fn nav_row(page: &Page) -> Button {
    let btn = Button::new();
    btn.add_css_class("set-nav");
    btn.set_size_request(-1, 40);
    let row = GtkBox::new(Orientation::Horizontal, 10);
    row.set_margin_start(12);
    row.set_margin_end(12);
    let img = glyph_icon(page.icon, page.icon, 18, false);
    img.add_css_class("set-nav-icon");
    row.append(&img);
    let label = Label::new(Some(page.title));
    label.add_css_class("set-nav-label");
    label.set_halign(gtk4::Align::Start);
    row.append(&label);
    btn.set_child(Some(&row));
    btn
}

fn placeholder(page: &Page) -> GtkBox {
    let b = GtkBox::new(Orientation::Vertical, 8);
    b.set_halign(gtk4::Align::Center);
    b.set_valign(gtk4::Align::Center);
    let img = glyph_icon(page.icon, page.icon, 44, true);
    img.add_css_class("set-empty-icon");
    b.append(&img);
    let name = Label::new(Some(page.title));
    name.add_css_class("set-section");
    b.append(&name);
    let sub = Label::new(Some("This page is not built yet"));
    sub.add_css_class("set-row-label");
    b.append(&sub);
    b
}

fn build_window(app: &Application) -> Window {
    let window = Window::builder()
        .application(app)
        .title("JML-Shell Settings")
        .default_width(1000)
        .default_height(650)
        .decorated(false)
        .build();
    window.add_css_class("set-window");
    window.set_size_request(840, 540);

    let provider = CssProvider::new();
    provider.load_from_data(&theme_css(&load_theme()));
    window
        .style_context()
        .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
    SETTINGS_PROVIDER.with(|slot| *slot.borrow_mut() = Some(provider));

    // ---------- body ----------
    let body = GtkBox::new(Orientation::Vertical, 0);
    body.add_css_class("set-body");
    body.set_hexpand(true);

    let header = GtkBox::new(Orientation::Horizontal, 0);
    header.set_margin_start(22);
    header.set_margin_end(14);
    header.set_margin_top(18);
    header.set_margin_bottom(12);
    let title = Label::new(Some("Appearance"));
    title.add_css_class("set-title");
    title.set_halign(gtk4::Align::Start);
    title.set_valign(gtk4::Align::Center);
    header.append(&title);
    let header_spacer = GtkBox::new(Orientation::Horizontal, 0);
    header_spacer.set_hexpand(true);
    header.append(&header_spacer);
    let close_btn = Button::new();
    close_btn.add_css_class("set-closebtn");
    close_btn.set_size_request(30, 30);
    let close_img = Image::from_icon_name("window-close-symbolic");
    close_img.set_pixel_size(15);
    close_btn.set_child(Some(&close_img));
    header.append(&close_btn);
    body.append(&header);

    let stack = Stack::new();
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(120);
    stack.set_vexpand(true);
    body.append(&stack);

    // ---------- rail ----------
    let rail = GtkBox::new(Orientation::Vertical, 0);
    rail.add_css_class("set-rail");
    rail.set_size_request(248, -1);
    let rail_in = GtkBox::new(Orientation::Vertical, 0);
    rail_in.set_margin_start(14);
    rail_in.set_margin_end(14);
    rail_in.set_margin_top(18);
    rail_in.set_margin_bottom(14);
    rail_in.set_vexpand(true);
    rail.append(&rail_in);

    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Search settings"));
    search.add_css_class("set-search");
    rail_in.append(&search);

    let nav = GtkBox::new(Orientation::Vertical, 4);
    nav.set_margin_top(16);
    rail_in.append(&nav);
    let rail_spacer = GtkBox::new(Orientation::Vertical, 0);
    rail_spacer.set_vexpand(true);
    rail_in.append(&rail_spacer);

    // ---------- pages + nav wiring ----------
    let nav_buttons: Rc<RefCell<Vec<(&'static str, Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let show_page: Rc<dyn Fn(&str)> = {
        let stack = stack.clone();
        let title = title.clone();
        let nav_buttons = nav_buttons.clone();
        Rc::new(move |id: &str| {
            stack.set_visible_child_name(id);
            for page in PAGES {
                if page.id == id {
                    title.set_text(page.title);
                }
            }
            for (pid, btn) in nav_buttons.borrow().iter() {
                if *pid == id {
                    btn.add_css_class("set-nav-active");
                } else {
                    btn.remove_css_class("set-nav-active");
                }
            }
        })
    };

    for page in PAGES {
        match page.id {
            "appearance" => {
                stack.add_named(&scrolled(&appearance::build()), Some(page.id))
            }
            "bar" => stack.add_named(&scrolled(&bar::build()), Some(page.id)),
            "display" => stack.add_named(&scrolled(&display::build()), Some(page.id)),
            "about" => stack.add_named(&scrolled(&about::build()), Some(page.id)),
            "lock-screen" => stack.add_named(&scrolled(&lock::build()), Some(page.id)),
            "icons" => stack.add_named(&scrolled(&icons::build()), Some(page.id)),
            "sound" => stack.add_named(&scrolled(&sound::build()), Some(page.id)),
            "clock-date" => stack.add_named(&scrolled(&clock::build()), Some(page.id)),
            "quick-settings" => stack.add_named(&scrolled(&quick::build()), Some(page.id)),
            "connected-device" => {
                stack.add_named(&scrolled(&connected::build()), Some(page.id))
            }
            _ => stack.add_named(&placeholder(page), Some(page.id)),
        };
        let btn = nav_row(page);
        {
            let show_page = show_page.clone();
            let id = page.id;
            btn.connect_clicked(move |_| show_page(id));
        }
        if page.id == "about" {
            rail_in.append(&btn);
        } else {
            nav.append(&btn);
        }
        nav_buttons.borrow_mut().push((page.id, btn));
    }
    SETTINGS_SHOW.with(|slot| *slot.borrow_mut() = Some(show_page.clone()));
    let initial = SETTINGS_PENDING
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or("appearance");
    show_page(initial);

    search.connect_search_changed({
        let nav_buttons = nav_buttons.clone();
        move |entry| {
            let query = entry.text().to_string().to_lowercase();
            for (pid, btn) in nav_buttons.borrow().iter() {
                let page = PAGES.iter().find(|p| p.id == *pid);
                let hit = query.is_empty()
                    || page
                        .map(|p| p.title.to_lowercase().contains(&query))
                        .unwrap_or(false);
                btn.set_visible(hit);
            }
        }
    });

    {
        let window = window.clone();
        close_btn.connect_clicked(move |_| window.close());
    }
    window.connect_close_request(|_| {
        SETTINGS_WIN.with(|slot| *slot.borrow_mut() = None);
        SETTINGS_SHOW.with(|slot| *slot.borrow_mut() = None);
        gtk4::glib::Propagation::Proceed
    });

    let root = GtkBox::new(Orientation::Horizontal, 0);
    root.append(&rail);
    root.append(&body);
    // No rounded clip of our own: this is a real window, so
    // its corners belong to the compositor (Hyprland's
    // decoration rounding), not to the shell.
    window.set_child(Some(&root));
    window
}
