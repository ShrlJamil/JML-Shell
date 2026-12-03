//! The Appearance page, second version: everything the
//! shell's own palette generator offers, in one page. A
//! paged wallpaper strip with a Browse button for images
//! outside the usual folder, and a tall preview of the
//! selected wallpaper on the right with its title under
//! it. Below the strip: the Dynamic Color switch and the
//! Material color styles, the active wallpaper's own
//! palette as pickable swatches plus an eyedropper
//! that samples the wallpaper itself, and the dark and
//! light mode cards. Picks are
//! remembered per wallpaper by the generator, so coming
//! back to a wallpaper brings its accent back with it.

use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, Button, CssProvider, DropDown,
    FileChooserAction, FileChooserNative, FileFilter, Image, Label,
    Orientation, ResponseType, StringList, Switch, Window,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::control_center::rounded_clip::RoundedClipWidget;
use crate::palette::Style;
use crate::start_menu::cover_picture::CoverPicture;
use crate::theme::Rgb;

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

/// Render the cached thumbnail for one image if it is not
/// on disk yet, and hand back its path. Blocking: call it
/// off the main thread.
fn ensure_thumb(src: &Path) -> PathBuf {
    let thumb = thumb_path(src);
    if !thumb.exists() {
        if let Some(parent) = thumb.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(pixbuf) =
            gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(src, 336, 200, true)
        {
            let _ = pixbuf.savev(&thumb, "png", &[]);
        }
    }
    thumb
}

/// A display title from a file name: the stem with its
/// separators turned into spaces.
fn pretty_title(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    stem.replace(['-', '_'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One wallpaper in the strip: display name, image path,
/// thumbnail path.
type Item = (String, PathBuf, PathBuf);

struct ApState {
    items: Vec<Item>,
    page: usize,
    page_size: usize,
    active: Option<PathBuf>,
    candidates: Vec<Rgb>,
    /// The effective seed's css, for the palette ring.
    seed: String,
    dynamic: bool,
}

/// The eyedropper panel's sampling state: the active
/// wallpaper decoded once at a bounded size, shared by
/// the hover readout and the click that commits a pick.
struct PickState {
    pixbuf: RefCell<Option<gtk4::gdk_pixbuf::Pixbuf>>,
}

/// A wallpaper decoded off the main thread, carried
/// back as plain bytes: a Pixbuf itself is not Send,
/// so it is rebuilt from these on the main thread,
/// the same pattern the wallpaper engine uses.
struct DecodedPick {
    data: Vec<u8>,
    width: i32,
    height: i32,
    rowstride: i32,
    has_alpha: bool,
}

struct Ui {
    state: Rc<RefCell<ApState>>,
    strip: GtkBox,
    prev_btn: Button,
    next_btn: Button,
    preview_pic: CoverPicture,
    preview_title: Label,
    preview_path: Label,
    palette_row: GtkBox,
    palette_card: GtkBox,
    style_dropdown: DropDown,
    pick_panel: GtkBox,
    pick_pic: gtk4::Picture,
    pick_state: Rc<PickState>,
    pick_hex: Label,
    pick_swatch_provider: CssProvider,
}

/// How many strip cards fit a holder of this width: one
/// card slot is a 108 px image plus its spacing, and the
/// usual window width lands on three across.
fn page_size_for_width(width: i32) -> usize {
    ((width + 10) / 118).clamp(1, 5) as usize
}

fn build_strip(ui: &Rc<Ui>) {
    while let Some(child) = ui.strip.first_child() {
        ui.strip.remove(&child);
    }
    let (items, page, page_size, active) = {
        let st = ui.state.borrow();
        (st.items.clone(), st.page, st.page_size, st.active.clone())
    };
    if items.is_empty() {
        let empty = Label::new(Some("Loading wallpapers…"));
        empty.add_css_class("set-row-label");
        empty.set_halign(gtk4::Align::Start);
        ui.strip.append(&empty);
        ui.prev_btn.set_sensitive(false);
        ui.next_btn.set_sensitive(false);
        return;
    }
    let pages = items.len().div_ceil(page_size);
    let page = page.min(pages - 1);
    if page != ui.state.borrow().page {
        ui.state.borrow_mut().page = page;
    }
    ui.prev_btn.set_sensitive(page > 0);
    ui.next_btn.set_sensitive(page + 1 < pages);
    for (_, path, thumb) in items
        .into_iter()
        .skip(page * page_size)
        .take(page_size)
    {
        let pic = CoverPicture::new();
        pic.set_fixed_width(108);
        pic.set_size_request(-1, 62);
        pic.set_wallpaper(&thumb);
        let clip = RoundedClipWidget::new_with_radius(&pic, 10.0);
        clip.set_halign(gtk4::Align::Center);
        clip.set_valign(gtk4::Align::Center);
        let btn = Button::new();
        btn.add_css_class("set-wp-card");
        btn.set_hexpand(true);
        if active.as_deref() == Some(path.as_path()) {
            btn.add_css_class("set-wp-active");
        }
        btn.set_child(Some(&clip));
        {
            let ui = ui.clone();
            btn.connect_clicked(move |_| select_wallpaper(&ui, &path));
        }
        ui.strip.append(&btn);
    }
}

fn build_palette(ui: &Rc<Ui>) {
    while let Some(child) = ui.palette_row.first_child() {
        ui.palette_row.remove(&child);
    }
    let (candidates, seed) = {
        let st = ui.state.borrow();
        (st.candidates.clone(), st.seed.clone())
    };
    if candidates.is_empty() {
        let note = Label::new(Some("No colors extracted from this wallpaper"));
        note.add_css_class("set-card-sub");
        note.set_halign(gtk4::Align::Start);
        ui.palette_row.append(&note);
    }
    for cand in candidates {
        let css = cand.css();
        let btn = Button::new();
        btn.add_css_class("set-pal-circle");
        btn.set_size_request(30, 30);
        btn.set_tooltip_text(Some(&css));
        let provider = CssProvider::new();
        provider.load_from_data(&format!(
            ".set-pal-circle {{ background-color: {css}; }}"
        ));
        btn.style_context()
            .add_provider(&provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
        if css == seed {
            btn.add_css_class("set-pal-active");
        }
        {
            let ui = ui.clone();
            btn.connect_clicked(move |_| {
                crate::palette::set_seed_for_current(cand);
                ui.state.borrow_mut().seed = cand.css();
                build_palette(&ui);
            });
        }
        ui.palette_row.append(&btn);
    }
    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    ui.palette_row.append(&spacer);
    let pick = Button::new();
    pick.add_css_class("set-closebtn");
    pick.set_size_request(30, 30);
    pick.set_tooltip_text(Some("Pick a color from the wallpaper"));
    let pick_img = Image::from_icon_name("color-picker");
    pick_img.set_pixel_size(15);
    pick.set_child(Some(&pick_img));
    {
        let ui = ui.clone();
        pick.connect_clicked(move |_| open_picker(&ui));
    }
    ui.palette_row.append(&pick);
}

/// Extract the active wallpaper's candidates off the main
/// thread and rebuild the palette row when they land. The
/// effective seed is re-read at completion time, when a
/// regeneration triggered by the wallpaper switch has had
/// its moment to land.
fn refresh_palette(ui: &Rc<Ui>) {
    let Some(path) = ui.state.borrow().active.clone() else {
        return;
    };
    let (tx, rx) = async_channel::unbounded::<Vec<Rgb>>();
    gtk4::gio::spawn_blocking(move || {
        let _ = tx.send_blocking(crate::palette::candidates_for(&path));
    });
    let ui = ui.clone();
    gtk4::glib::MainContext::default().spawn_local(async move {
        let Ok(cands) = rx.recv().await else {
            return;
        };
        {
            let mut st = ui.state.borrow_mut();
            st.candidates = cands;
            st.seed = crate::theme::load_theme().seed.css();
        }
        build_palette(&ui);
    });
}

/// Point the preview at a wallpaper: its thumbnail in the
/// tall panel, its cleaned-up file name under it.
fn refresh_preview(ui: &Rc<Ui>, path: &Path, thumb: &Path) {
    ui.preview_pic.set_wallpaper(thumb);
    ui.preview_title.set_text(&pretty_title(path));
    ui.preview_path.set_text(&folder_caption(path));
}

/// The folder a wallpaper lives in, with the home
/// directory shortened to a tilde.
fn folder_caption(path: &Path) -> String {
    let Some(dir) = path.parent() else {
        return String::new();
    };
    let dir = dir.to_string_lossy();
    let home = gtk4::glib::home_dir();
    let home = home.to_string_lossy();
    match dir.strip_prefix(home.as_ref()) {
        Some(rest) if !rest.is_empty() => format!("~{rest}"),
        _ => dir.into_owned(),
    }
}

/// Make a wallpaper the active one: the engine switches
/// (and the palette regenerates behind it), the strip
/// ring, the preview and the palette row follow.
fn select_wallpaper(ui: &Rc<Ui>, path: &Path) {
    crate::wallpaper::set_active(&path.to_string_lossy());
    let thumb = {
        let mut st = ui.state.borrow_mut();
        st.active = Some(path.to_path_buf());
        st.items
            .iter()
            .find(|(_, p, _)| p == path)
            .map(|(_, _, t)| t.clone())
    };
    build_strip(ui);
    if let Some(thumb) = thumb {
        refresh_preview(ui, path, &thumb);
    }
    refresh_palette(ui);
}

/// Load the wallpaper folder (plus the active wallpaper
/// when it lives elsewhere) with its thumbnails, off the
/// main thread, then build the strip and point the page
/// at the page holding the active wallpaper.
fn load_wallpapers(ui: &Rc<Ui>) {
    let active = ui.state.borrow().active.clone();
    let (tx, rx) = async_channel::unbounded::<Vec<Item>>();
    gtk4::gio::spawn_blocking(move || {
        let dir = gtk4::glib::home_dir()
            .join("Pictures")
            .join("Wallpapers");
        let mut items: Vec<Item> = Vec::new();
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
                let thumb = ensure_thumb(&path);
                items.push((name, path, thumb));
            }
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(active) = &active {
            if active.is_file() && !items.iter().any(|(_, p, _)| p == active) {
                let name = active
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let thumb = ensure_thumb(active);
                items.insert(0, (name, active.clone(), thumb));
            }
        }
        let _ = tx.send_blocking(items);
    });

    let ui = ui.clone();
    gtk4::glib::MainContext::default().spawn_local(async move {
        let Ok(items) = rx.recv().await else {
            return;
        };
        let active_thumb = {
            let mut st = ui.state.borrow_mut();
            st.items = items;
            if let Some(active) = &st.active {
                if let Some(idx) =
                    st.items.iter().position(|(_, p, _)| p == active)
                {
                    st.page = idx / st.page_size.max(1);
                }
                st.items
                    .iter()
                    .find(|(_, p, _)| Some(p) == st.active.as_ref())
                    .map(|(_, _, t)| t.clone())
            } else {
                None
            }
        };
        build_strip(&ui);
        if let (Some(active), Some(thumb)) =
            (ui.state.borrow().active.clone(), active_thumb)
        {
            refresh_preview(&ui, &active, &thumb);
        }
    });
}

/// Browse for an image outside the wallpaper folder and
/// make it the wallpaper: it joins the strip at the front
/// so the pick stays visible and selectable.
fn browse_wallpaper(ui: &Rc<Ui>, btn: &Button) {
    let parent = btn
        .root()
        .and_then(|root| root.downcast::<Window>().ok());
    let dialog = FileChooserNative::new(
        Some("Choose a wallpaper"),
        parent.as_ref(),
        FileChooserAction::Open,
        Some("Open"),
        Some("Cancel"),
    );
    dialog.set_modal(true);
    let filter = FileFilter::new();
    filter.add_pixbuf_formats();
    filter.set_name(Some("Images"));
    dialog.add_filter(&filter);
    dialog.set_filter(&filter);
    let ui = ui.clone();
    dialog.connect_response(move |dlg, response| {
        if response == ResponseType::Accept {
            let Some(file) = dlg.file() else {
                return;
            };
            let Some(path) = file.path() else {
                return;
            };
            if ui.state.borrow().items.iter().any(|(_, p, _)| *p == path) {
                let idx = ui
                    .state
                    .borrow()
                    .items
                    .iter()
                    .position(|(_, p, _)| *p == path)
                    .unwrap_or(0);
                let size = ui.state.borrow().page_size.max(1);
                ui.state.borrow_mut().page = idx / size;
                select_wallpaper(&ui, &path);
                return;
            }
            let (tx, rx) = async_channel::unbounded::<PathBuf>();
            {
                let path = path.clone();
                gtk4::gio::spawn_blocking(move || {
                    let _ = tx.send_blocking(ensure_thumb(&path));
                });
            }
            let ui = ui.clone();
            gtk4::glib::MainContext::default().spawn_local(async move {
                let Ok(thumb) = rx.recv().await else {
                    return;
                };
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                {
                    let mut st = ui.state.borrow_mut();
                    st.items.insert(0, (name, path.clone(), thumb));
                    st.page = 0;
                }
                select_wallpaper(&ui, &path);
            });
        }
    });
    dialog.show();
}

/// The colour under a point of the eyedropper picture,
/// averaged over a small neighbourhood so one noisy
/// pixel never becomes the accent. None when the point
/// falls in the letterbox: the picture draws the image
/// contained and centred, and the mapping follows it.
fn sample_at(
    pixbuf: &gtk4::gdk_pixbuf::Pixbuf,
    w: i32,
    h: i32,
    x: f64,
    y: f64,
) -> Option<Rgb> {
    let (iw, ih) = (pixbuf.width(), pixbuf.height());
    if iw == 0 || ih == 0 || w <= 0 || h <= 0 {
        return None;
    }
    let scale = (w as f64 / iw as f64).min(h as f64 / ih as f64);
    let (dw, dh) = (iw as f64 * scale, ih as f64 * scale);
    let (dx, dy) = ((w as f64 - dw) / 2.0, (h as f64 - dh) / 2.0);
    if x < dx || x >= dx + dw || y < dy || y >= dy + dh {
        return None;
    }
    let px = ((x - dx) / scale) as i32;
    let py = ((y - dy) / scale) as i32;
    let stride = pixbuf.rowstride() as usize;
    let channels = pixbuf.n_channels() as usize;
    let bytes = unsafe { pixbuf.pixels() };
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for oy in -2..=2i32 {
        for ox in -2..=2i32 {
            let (sx, sy) = (px + ox, py + oy);
            if sx < 0 || sy < 0 || sx >= iw || sy >= ih {
                continue;
            }
            let off = sy as usize * stride + sx as usize * channels;
            r += bytes[off] as u32;
            g += bytes[off + 1] as u32;
            b += bytes[off + 2] as u32;
            n += 1;
        }
    }
    (n > 0).then(|| Rgb((r / n) as u8, (g / n) as u8, (b / n) as u8))
}

fn set_pick_swatch(ui: &Rc<Ui>, color: Rgb) {
    ui.pick_swatch_provider.load_from_data(&format!(
        ".set-pick-swatch {{ background-color: {}; }}",
        color.css()
    ));
}

/// Open the eyedropper panel over the page: the active
/// wallpaper decoded at a bounded size, the readout
/// seeded with the current accent, the panel shown
/// once the decode lands.
fn open_picker(ui: &Rc<Ui>) {
    let Some(path) = ui.state.borrow().active.clone() else {
        return;
    };
    let seed = ui.state.borrow().seed.clone();
    ui.pick_hex.set_text(&seed);
    if let Some(rgb) = Rgb::from_hex(&seed) {
        set_pick_swatch(ui, rgb);
    }
    let (tx, rx) = async_channel::unbounded::<Option<DecodedPick>>();
    gtk4::gio::spawn_blocking(move || {
        let decoded = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 1600, 1600, true)
            .ok()
            .map(|pb| DecodedPick {
                // SAFETY: the pixbuf is alive, owned by
                // this closure, and not mutated while its
                // pixels are copied out.
                data: unsafe { pb.pixels() }.to_vec(),
                width: pb.width(),
                height: pb.height(),
                rowstride: pb.rowstride(),
                has_alpha: pb.has_alpha(),
            });
        let _ = tx.send_blocking(decoded);
    });
    let ui = ui.clone();
    gtk4::glib::spawn_future_local(async move {
        if let Ok(Some(decoded)) = rx.recv().await {
            let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_bytes(
                &gtk4::glib::Bytes::from(&decoded.data),
                gtk4::gdk_pixbuf::Colorspace::Rgb,
                decoded.has_alpha,
                8,
                decoded.width,
                decoded.height,
                decoded.rowstride,
            );
            ui.pick_pic.set_pixbuf(Some(&pixbuf));
            *ui.pick_state.pixbuf.borrow_mut() = Some(pixbuf);
            ui.pick_panel.set_visible(true);
            ui.pick_panel.grab_focus();
        }
    });
}

fn seg_button(icon: &str, label: &str) -> Button {
    let btn = Button::new();
    btn.add_css_class("set-seg-btn");
    let row = GtkBox::new(Orientation::Horizontal, 7);
    row.set_halign(gtk4::Align::Center);
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(14);
    row.append(&img);
    let lab = Label::new(Some(label));
    row.append(&lab);
    btn.set_child(Some(&row));
    btn
}

fn arrow_button(icon: &str) -> Button {
    let btn = Button::new();
    btn.add_css_class("set-closebtn");
    btn.set_size_request(30, 30);
    btn.set_valign(gtk4::Align::Center);
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(15);
    btn.set_child(Some(&img));
    btn
}

pub fn build() -> gtk4::Overlay {
    let (dynamic, style_now, dark_now) = crate::palette::controls();
    let active = crate::start_menu::wallpaper_path();

    let page = GtkBox::new(Orientation::Vertical, 0);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    let split = GtkBox::new(Orientation::Horizontal, 18);
    page.append(&split);

    // ---------- left column ----------
    let left = GtkBox::new(Orientation::Vertical, 14);
    left.set_hexpand(true);
    split.append(&left);

    let wp_card = GtkBox::new(Orientation::Vertical, 0);
    wp_card.add_css_class("set-card");
    let wp_in = GtkBox::new(Orientation::Vertical, 10);
    wp_in.set_margin_start(14);
    wp_in.set_margin_end(14);
    wp_in.set_margin_top(12);
    wp_in.set_margin_bottom(12);
    let strip_row = GtkBox::new(Orientation::Horizontal, 8);
    let prev_btn = arrow_button("go-previous-symbolic");
    let next_btn = arrow_button("go-next-symbolic");
    let strip = GtkBox::new(Orientation::Horizontal, 10);
    strip.set_homogeneous(true);
    strip.set_hexpand(true);
    strip_row.append(&prev_btn);
    strip_row.append(&strip);
    strip_row.append(&next_btn);
    wp_in.append(&section_label("Wallpaper"));
    wp_in.append(&strip_row);
    let browse_row = GtkBox::new(Orientation::Horizontal, 0);
    let browse_spacer = GtkBox::new(Orientation::Horizontal, 0);
    browse_spacer.set_hexpand(true);
    browse_row.append(&browse_spacer);
    let browse_btn = Button::with_label("Browse");
    browse_btn.add_css_class("set-browse");
    browse_row.append(&browse_btn);
    wp_in.append(&browse_row);
    wp_card.append(&wp_in);
    left.append(&wp_card);

    let dyn_card = GtkBox::new(Orientation::Vertical, 0);
    dyn_card.add_css_class("set-card");
    let dyn_in = GtkBox::new(Orientation::Vertical, 10);
    dyn_in.set_margin_start(14);
    dyn_in.set_margin_end(14);
    dyn_in.set_margin_top(12);
    dyn_in.set_margin_bottom(12);
    let dyn_row = GtkBox::new(Orientation::Horizontal, 10);
    let dyn_text = GtkBox::new(Orientation::Vertical, 2);
    let dyn_label = Label::new(Some("Dynamic Color"));
    dyn_label.add_css_class("set-section");
    dyn_label.set_halign(gtk4::Align::Start);
    dyn_text.append(&dyn_label);
    dyn_row.append(&dyn_text);
    let dyn_spacer = GtkBox::new(Orientation::Horizontal, 0);
    dyn_spacer.set_hexpand(true);
    dyn_row.append(&dyn_spacer);
    let dyn_switch = Switch::new();
    dyn_switch.set_valign(gtk4::Align::Center);
    dyn_switch.set_active(dynamic);
    dyn_row.append(&dyn_switch);
    dyn_in.append(&dyn_row);
    let style_row = GtkBox::new(Orientation::Horizontal, 10);
    let style_label = Label::new(Some("Color Style"));
    style_label.add_css_class("set-row-value");
    style_label.set_valign(gtk4::Align::Center);
    style_row.append(&style_label);
    let style_spacer = GtkBox::new(Orientation::Horizontal, 0);
    style_spacer.set_hexpand(true);
    style_row.append(&style_spacer);
    let labels: Vec<&str> = Style::ALL.iter().map(|s| s.label()).collect();
    let model = StringList::new(&labels);
    let style_dropdown = DropDown::new(Some(model), None::<gtk4::Expression>);
    style_dropdown.add_css_class("set-dropdown");
    style_dropdown.set_selected(
        Style::ALL.iter().position(|s| *s == style_now).unwrap_or(0) as u32,
    );
    style_dropdown.set_sensitive(dynamic);
    style_row.append(&style_dropdown);
    dyn_in.append(&style_row);
    dyn_card.append(&dyn_in);
    left.append(&dyn_card);

    let palette_card = GtkBox::new(Orientation::Vertical, 0);
    palette_card.add_css_class("set-card");
    let palette_in = GtkBox::new(Orientation::Vertical, 10);
    palette_in.set_margin_start(14);
    palette_in.set_margin_end(14);
    palette_in.set_margin_top(12);
    palette_in.set_margin_bottom(12);
    palette_in.append(&section_label("Wallpaper Palette"));
    let palette_row = GtkBox::new(Orientation::Horizontal, 10);
    palette_in.append(&palette_row);
    palette_card.append(&palette_in);
    palette_card.set_sensitive(dynamic);
    left.append(&palette_card);

    let theme_card = GtkBox::new(Orientation::Vertical, 0);
    theme_card.add_css_class("set-card");
    let mode_in = GtkBox::new(Orientation::Horizontal, 10);
    mode_in.set_margin_start(14);
    mode_in.set_margin_end(14);
    mode_in.set_margin_top(12);
    mode_in.set_margin_bottom(12);
    let emblem = GtkBox::new(Orientation::Horizontal, 0);
    emblem.add_css_class("set-mode-emblem");
    emblem.set_size_request(32, 32);
    emblem.set_valign(gtk4::Align::Center);
    // Pinned non-expanding: a child's expand flag would
    // otherwise propagate up and stretch the emblem
    // into a wide pill.
    emblem.set_hexpand(false);
    emblem.set_vexpand(false);
    let emblem_img = Image::from_icon_name("weather-clear-night");
    emblem_img.set_pixel_size(16);
    emblem_img.add_css_class("set-nav-icon");
    emblem_img.set_halign(gtk4::Align::Center);
    emblem_img.set_valign(gtk4::Align::Center);
    // The image must fill the emblem box, or the box
    // packs it at its natural 16 px on the left and the
    // glyph hugs the emblem's edge instead of centring.
    emblem_img.set_hexpand(true);
    emblem_img.set_vexpand(true);
    emblem.append(&emblem_img);
    mode_in.append(&emblem);
    let mode_title = section_label("Theme Mode");
    mode_title.set_valign(gtk4::Align::Center);
    mode_in.append(&mode_title);
    let mode_spacer = GtkBox::new(Orientation::Horizontal, 0);
    mode_spacer.set_hexpand(true);
    mode_in.append(&mode_spacer);
    let seg = GtkBox::new(Orientation::Horizontal, 4);
    seg.add_css_class("set-seg");
    seg.set_valign(gtk4::Align::Center);
    let dark_seg = seg_button("weather-clear-night", "Dark");
    let light_seg = seg_button("weather-clear", "Light");
    if dark_now {
        dark_seg.add_css_class("set-seg-active");
    } else {
        light_seg.add_css_class("set-seg-active");
    }
    seg.append(&dark_seg);
    seg.append(&light_seg);
    mode_in.append(&seg);
    theme_card.append(&mode_in);
    left.append(&theme_card);

    // The column is as tall as the preview beside it; the
    // surplus belongs here, in empty page space, not
    // stretched into the cards (a GtkBox shares leftover
    // height between its children when none expands).
    let left_spacer = GtkBox::new(Orientation::Vertical, 0);
    left_spacer.set_vexpand(true);
    left.append(&left_spacer);

    // ---------- right column: the preview ----------
    let right = GtkBox::new(Orientation::Vertical, 10);
    let preview_pic = CoverPicture::new();
    preview_pic.set_fixed_width(232);
    preview_pic.set_size_request(232, 400);
    preview_pic.set_vexpand(true);
    let preview_clip = RoundedClipWidget::new_with_radius(&preview_pic, 16.0);
    preview_clip.set_vexpand(true);
    right.append(&preview_clip);
    let preview_title = Label::new(Some(""));
    preview_title.add_css_class("set-preview-title");
    preview_title.set_halign(gtk4::Align::Center);
    preview_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    preview_title.set_max_width_chars(30);
    right.append(&preview_title);
    let path_row = GtkBox::new(Orientation::Horizontal, 6);
    path_row.set_halign(gtk4::Align::Center);
    let folder_img = Image::from_icon_name("folder");
    folder_img.set_pixel_size(14);
    folder_img.add_css_class("set-nav-icon");
    path_row.append(&folder_img);
    let preview_path = Label::new(Some(""));
    preview_path.add_css_class("set-card-sub");
    preview_path.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    preview_path.set_max_width_chars(32);
    path_row.append(&preview_path);
    right.append(&path_row);
    split.append(&right);

    // ---------- eyedropper panel (overlays the page) ----------
    let pick_panel = GtkBox::new(Orientation::Vertical, 0);
    pick_panel.add_css_class("set-pick-panel");
    pick_panel.set_focusable(true);
    pick_panel.set_visible(false);
    let pick_header = GtkBox::new(Orientation::Horizontal, 10);
    pick_header.set_margin_start(16);
    pick_header.set_margin_end(16);
    pick_header.set_margin_top(12);
    pick_header.set_margin_bottom(4);
    pick_header.append(&section_label("Pick a color from the wallpaper"));
    let pick_spacer = GtkBox::new(Orientation::Horizontal, 0);
    pick_spacer.set_hexpand(true);
    pick_header.append(&pick_spacer);
    let pick_swatch = GtkBox::new(Orientation::Horizontal, 0);
    pick_swatch.add_css_class("set-pick-swatch");
    pick_swatch.set_size_request(18, 18);
    pick_swatch.set_valign(gtk4::Align::Center);
    let pick_swatch_provider = CssProvider::new();
    pick_swatch
        .style_context()
        .add_provider(&pick_swatch_provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
    pick_header.append(&pick_swatch);
    let pick_hex = Label::new(Some(""));
    pick_hex.add_css_class("set-hex");
    pick_hex.set_valign(gtk4::Align::Center);
    pick_header.append(&pick_hex);
    let pick_close = Button::new();
    pick_close.add_css_class("set-closebtn");
    pick_close.set_size_request(30, 30);
    pick_close.set_valign(gtk4::Align::Center);
    let pick_close_img = Image::from_icon_name("window-close-symbolic");
    pick_close_img.set_pixel_size(13);
    pick_close.set_child(Some(&pick_close_img));
    pick_header.append(&pick_close);
    pick_panel.append(&pick_header);
    let pick_pic = gtk4::Picture::new();
    pick_pic.set_hexpand(true);
    pick_pic.set_vexpand(true);
    pick_pic.set_margin_start(16);
    pick_pic.set_margin_end(16);
    pick_pic.set_margin_top(8);
    pick_pic.set_margin_bottom(16);
    if let Some(cursor) = gtk4::gdk::Cursor::from_name("color-picker", None)
        .or_else(|| gtk4::gdk::Cursor::from_name("crosshair", None))
    {
        pick_pic.set_cursor(Some(&cursor));
    }
    pick_panel.append(&pick_pic);
    let pick_state = Rc::new(PickState {
        pixbuf: RefCell::new(None),
    });

    // ---------- shared state + wiring ----------
    let ui = Rc::new(Ui {
        state: Rc::new(RefCell::new(ApState {
            items: Vec::new(),
            page: 0,
            page_size: 2,
            active: active.clone(),
            candidates: Vec::new(),
            seed: crate::theme::load_theme().seed.css(),
            dynamic,
        })),
        strip: strip.clone(),
        prev_btn: prev_btn.clone(),
        next_btn: next_btn.clone(),
        preview_pic,
        preview_title,
        preview_path,
        palette_row,
        palette_card: palette_card.clone(),
        style_dropdown: style_dropdown.clone(),
        pick_panel: pick_panel.clone(),
        pick_pic,
        pick_state,
        pick_hex,
        pick_swatch_provider,
    });

    if let Some(active) = &active {
        ui.preview_title.set_text(&pretty_title(active));
        ui.preview_path.set_text(&folder_caption(active));
    }

    {
        let ui = ui.clone();
        browse_btn.connect_clicked(move |btn| browse_wallpaper(&ui, btn));
    }
    {
        let panel = ui.pick_panel.clone();
        pick_close.connect_clicked(move |_| panel.set_visible(false));
    }
    {
        let ui2 = ui.clone();
        let click = gtk4::GestureClick::new();
        click.set_button(1);
        click.connect_pressed(move |_, _, x, y| {
            let picked = {
                let pb = ui2.pick_state.pixbuf.borrow();
                pb.as_ref().and_then(|pb| {
                    sample_at(pb, ui2.pick_pic.width(), ui2.pick_pic.height(), x, y)
                })
            };
            if let Some(rgb) = picked {
                crate::palette::set_seed_for_current(rgb);
                ui2.state.borrow_mut().seed = rgb.css();
                build_palette(&ui2);
                ui2.pick_panel.set_visible(false);
            }
        });
        ui.pick_pic.add_controller(click);
    }
    {
        let ui2 = ui.clone();
        let motion = gtk4::EventControllerMotion::new();
        motion.connect_motion(move |_, x, y| {
            let hovered = {
                let pb = ui2.pick_state.pixbuf.borrow();
                pb.as_ref().and_then(|pb| {
                    sample_at(pb, ui2.pick_pic.width(), ui2.pick_pic.height(), x, y)
                })
            };
            if let Some(rgb) = hovered {
                ui2.pick_hex.set_text(&rgb.css());
                set_pick_swatch(&ui2, rgb);
            }
        });
        ui.pick_pic.add_controller(motion);
    }
    {
        let panel = ui.pick_panel.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                panel.set_visible(false);
                gtk4::glib::Propagation::Stop
            } else {
                gtk4::glib::Propagation::Proceed
            }
        });
        ui.pick_panel.add_controller(keys);
    }
    {
        let ui = ui.clone();
        prev_btn.connect_clicked(move |_| {
            let mut st = ui.state.borrow_mut();
            if st.page > 0 {
                st.page -= 1;
                drop(st);
                build_strip(&ui);
            }
        });
    }
    {
        let ui = ui.clone();
        next_btn.connect_clicked(move |_| {
            let mut st = ui.state.borrow_mut();
            let pages = st.items.len().div_ceil(st.page_size.max(1));
            if st.page + 1 < pages {
                st.page += 1;
                drop(st);
                build_strip(&ui);
            }
        });
    }
    strip.add_tick_callback({
        let ui = ui.clone();
        move |widget, _| {
            let w = widget.width();
            if w > 100 {
                let size = page_size_for_width(w);
                let stale = {
                    let st = ui.state.borrow();
                    !st.items.is_empty() && st.page_size != size
                };
                if stale {
                    {
                        let mut st = ui.state.borrow_mut();
                        // Keep the first visible wallpaper in
                        // view across the size change: the page
                        // number alone means a different slice
                        // at a different page size.
                        let anchor = st.page * st.page_size;
                        st.page_size = size;
                        st.page = anchor / size.max(1);
                    }
                    build_strip(&ui);
                }
            }
            gtk4::glib::ControlFlow::Continue
        }
    });
    {
        let ui = ui.clone();
        dyn_switch.connect_active_notify(move |sw| {
            let on = sw.is_active();
            crate::palette::set_dynamic(on);
            ui.state.borrow_mut().dynamic = on;
            ui.style_dropdown.set_sensitive(on);
            ui.palette_card.set_sensitive(on);
        });
    }
    {
        let ui = ui.clone();
        style_dropdown.connect_selected_notify(move |dd| {
            let idx = dd.selected() as usize;
            if let Some(style) = Style::ALL.get(idx) {
                crate::palette::set_style(*style);
                let _ = &ui;
            }
        });
    }
    {
        let light = light_seg.clone();
        dark_seg.connect_clicked(move |me| {
            crate::control_center::set_dark_mode(true);
            me.add_css_class("set-seg-active");
            light.remove_css_class("set-seg-active");
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(900),
                crate::settings::reload_theme,
            );
        });
    }
    {
        let dark = dark_seg.clone();
        light_seg.connect_clicked(move |me| {
            crate::control_center::set_dark_mode(false);
            me.add_css_class("set-seg-active");
            dark.remove_css_class("set-seg-active");
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(900),
                crate::settings::reload_theme,
            );
        });
    }

    load_wallpapers(&ui);
    refresh_palette(&ui);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_child(Some(&page));
    scroll.set_vexpand(true);
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&scroll));
    overlay.add_overlay(&pick_panel);
    overlay
}
