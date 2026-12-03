//! The Appearance page: a wallpaper picker over the
//! shell's own wallpaper engine, the dark and light mode
//! cards (the same mechanism as the Control Center's Dark
//! Mode tile), and the current accent, which follows the
//! wallpaper palette on its own until the shell grows its
//! own colour generator.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, CssProvider, Grid, Image, Label, Orientation};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::control_center::rounded_clip::RoundedClipWidget;
use crate::start_menu::cover_picture::CoverPicture;

fn section_label(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("set-section");
    l.set_halign(gtk4::Align::Start);
    l
}

/// The thumbnail cache path for one wallpaper, keyed by
/// its modification time so a replaced file re-renders.
fn thumb_path(src: &Path) -> PathBuf {
    let cache = gtk4::glib::user_cache_dir()
        .join("jml-shell")
        .join("wp-thumbs");
    let stamp = std::fs::metadata(src)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "wallpaper".to_string());
    cache.join(format!("{stem}-{stamp}.png"))
}

/// The wallpaper grid's shared state: the loaded items
/// and the column count the current width calls for.
struct GridState {
    items: Vec<(String, PathBuf, PathBuf)>,
    cols: i32,
}

/// How many wallpaper columns fit a holder of this width.
/// Cards keep a sane minimum and stretch to fill their
/// column, so the grid fills the body at any window width
/// instead of stranding the content.
fn grid_cols_for_width(width: i32) -> i32 {
    (width / 186).clamp(2, 5)
}

fn build_grid(holder: &GtkBox, state: &Rc<RefCell<GridState>>) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
    let (items, cols) = {
        let st = state.borrow();
        (st.items.clone(), st.cols)
    };
    if items.is_empty() {
        let empty = Label::new(Some("No wallpapers in ~/Pictures/Wallpapers"));
        empty.add_css_class("set-row-label");
        empty.set_halign(gtk4::Align::Start);
        holder.append(&empty);
        return;
    }
    let active = crate::start_menu::wallpaper_path();
    let grid = Grid::new();
    grid.set_column_homogeneous(true);
    grid.set_column_spacing(10);
    grid.set_row_spacing(10);
    let buttons: Rc<RefCell<Vec<Button>>> = Rc::new(RefCell::new(Vec::new()));
    for (i, (name, path, thumb)) in items.into_iter().enumerate() {
        let pic = CoverPicture::new();
        pic.set_fixed_width(160);
        pic.set_size_request(-1, 92);
        pic.set_hexpand(true);
        pic.set_wallpaper(&thumb);
        let clip = RoundedClipWidget::new_with_radius(&pic, 10.0);
        clip.set_hexpand(true);
        let inner = GtkBox::new(Orientation::Vertical, 6);
        inner.append(&clip);
        let name_label = Label::new(Some(&name));
        name_label.add_css_class("set-wp-name");
        name_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        inner.append(&name_label);
        let btn = Button::new();
        btn.add_css_class("set-wp-card");
        if active.as_deref() == Some(path.as_path()) {
            btn.add_css_class("set-wp-active");
        }
        btn.set_child(Some(&inner));
        {
            let buttons = buttons.clone();
            let path = path.clone();
            btn.connect_clicked(move |me| {
                crate::wallpaper::set_active(&path.to_string_lossy());
                for other in buttons.borrow().iter() {
                    other.remove_css_class("set-wp-active");
                }
                me.add_css_class("set-wp-active");
            });
        }
        buttons.borrow_mut().push(btn.clone());
        grid.attach(&btn, (i as i32) % cols, (i as i32) / cols, 1, 1);
    }
    holder.append(&grid);
}

fn load_wallpapers(holder: &GtkBox, state: &Rc<RefCell<GridState>>) {
    let (tx, rx) = async_channel::unbounded::<Vec<(String, PathBuf, PathBuf)>>();
    gtk4::gio::spawn_blocking(move || {
        let dir = gtk4::glib::home_dir()
            .join("Pictures")
            .join("Wallpapers");
        let mut items: Vec<(String, PathBuf, PathBuf)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
                    continue;
                }
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let thumb = thumb_path(&path);
                if !thumb.exists() {
                    if let Some(parent) = thumb.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Ok(pixbuf) =
                        gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(
                            &path, 336, 200, true,
                        )
                    {
                        let _ = pixbuf.savev(&thumb, "png", &[]);
                    }
                }
                items.push((name, path, thumb));
            }
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let _ = tx.send_blocking(items);
    });

    let holder = holder.clone();
    let state = state.clone();
    gtk4::glib::MainContext::default().spawn_local(async move {
        let Ok(items) = rx.recv().await else {
            return;
        };
        {
            let mut st = state.borrow_mut();
            st.items = items;
            let w = holder.width();
            if w > 100 {
                st.cols = grid_cols_for_width(w);
            }
        }
        build_grid(&holder, &state);
    });
}

fn mode_card(icon: &str, label: &str, dark: bool) -> Button {
    let btn = Button::new();
    btn.add_css_class("set-mode-card");
    btn.set_size_request(150, 84);
    let inner = GtkBox::new(Orientation::Vertical, 6);
    inner.set_halign(gtk4::Align::Center);
    inner.set_valign(gtk4::Align::Center);
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(22);
    img.add_css_class("set-mode-icon");
    inner.append(&img);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-mode-label");
    inner.append(&lab);
    btn.set_child(Some(&inner));
    let _ = dark;
    btn
}

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    page.append(&section_label("Wallpaper"));
    let holder = GtkBox::new(Orientation::Vertical, 0);
    let loading = Label::new(Some("Loading wallpapers…"));
    loading.add_css_class("set-row-label");
    loading.set_halign(gtk4::Align::Start);
    holder.append(&loading);
    page.append(&holder);
    let grid_state = Rc::new(RefCell::new(GridState {
        items: Vec::new(),
        cols: 3,
    }));
    holder.add_tick_callback({
        let state = grid_state.clone();
        move |widget, _| {
            let w = widget.width();
            if w > 100 {
                let cols = grid_cols_for_width(w);
                let stale = {
                    let st = state.borrow();
                    !st.items.is_empty() && st.cols != cols
                };
                if stale {
                    state.borrow_mut().cols = cols;
                    build_grid(widget, &state);
                }
            }
            gtk4::glib::ControlFlow::Continue
        }
    });
    load_wallpapers(&holder, &grid_state);

    page.append(&section_label("Mode"));
    let dark_now = crate::theme::load_theme().dark;
    let modes = GtkBox::new(Orientation::Horizontal, 10);
    let dark_card = mode_card("weather-clear-night", "Dark", true);
    let light_card = mode_card("weather-clear", "Light", false);
    dark_card.set_hexpand(true);
    light_card.set_hexpand(true);
    if dark_now {
        dark_card.add_css_class("set-mode-active");
    } else {
        light_card.add_css_class("set-mode-active");
    }
    {
        let light = light_card.clone();
        dark_card.connect_clicked(move |me| {
            crate::control_center::set_dark_mode(true);
            me.add_css_class("set-mode-active");
            light.remove_css_class("set-mode-active");
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(900),
                crate::settings::reload_theme,
            );
        });
    }
    {
        let dark = dark_card.clone();
        light_card.connect_clicked(move |me| {
            crate::control_center::set_dark_mode(false);
            me.add_css_class("set-mode-active");
            dark.remove_css_class("set-mode-active");
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(900),
                crate::settings::reload_theme,
            );
        });
    }
    modes.append(&dark_card);
    modes.append(&light_card);
    page.append(&modes);

    page.append(&section_label("Accent"));
    let accent_row = GtkBox::new(Orientation::Horizontal, 10);
    let hex = crate::theme::accent_hex();
    let swatch = GtkBox::new(Orientation::Horizontal, 0);
    swatch.add_css_class("set-swatch");
    swatch.set_size_request(26, 26);
    let swatch_provider = CssProvider::new();
    swatch_provider
        .load_from_data(&format!(".set-swatch {{ background-color: {hex}; }}"));
    swatch
        .style_context()
        .add_provider(&swatch_provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
    accent_row.append(&swatch);
    let hex_label = Label::new(Some(&hex));
    hex_label.add_css_class("set-row-value");
    accent_row.append(&hex_label);
    let note = Label::new(Some("Follows the wallpaper palette"));
    note.add_css_class("set-row-label");
    accent_row.append(&note);
    page.append(&accent_row);

    page
}
