// The start menu: a wide two-zone panel in the shell's own
// family styling. A lighter rail rides attached to the left
// of the main body — the logo, the section nav, and the
// account chip at the bottom — separated from the body by
// its own background colour, never a hairline. The Search
// Files and Apps sections are wired; About opens the
// Settings window at its About page. The body carries
// the search pill over
// either the home page (Recent files from GtkRecentManager,
// then Quick Access places) or the fuzzy app results while
// typing. No power or lock actions; those live in the
// Control Center.

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, Entry, Grid, Image, Label, Orientation,
    RecentManager, ScrolledWindow, Stack, StackTransitionType,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::apps::{AppEntry, State, note_launch, note_search_launch};
use crate::bar::tasks::task_icon;

pub struct StartMenu {
    pub window: ApplicationWindow,
    /// Animated open/close, shared by the start button
    /// and the IPC handler.
    pub toggle: Rc<dyn Fn()>,
    /// Animated close, for the panels registry.
    pub hide: Rc<dyn Fn()>,
}

thread_local! {
    /// The one animated hide, registered by
    /// build_start_menu; every in-menu close path (Esc,
    /// outside click, launching an app, copying a
    /// clipboard entry) funnels through request_hide so
    /// they all animate the same way.
    static HIDE_FN: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

pub(crate) fn request_hide() {
    HIDE_FN.with(|f| {
        if let Some(hide) = f.borrow().as_ref() {
            hide();
        }
    });
}

/// Whether any popover parented inside the window
/// (a row menu, a clipboard menu) is currently up.
/// Popovers sit in the widget tree as children of
/// their anchors, so the tree is walked rather than
/// tracked per call site.
fn popover_open(window: &ApplicationWindow) -> bool {
    fn walk(widget: &gtk4::Widget) -> bool {
        if let Some(pop) = widget.downcast_ref::<gtk4::Popover>() {
            if pop.is_visible() {
                return true;
            }
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            if walk(&c) {
                return true;
            }
            child = c.next_sibling();
        }
        false
    }
    walk(&window.clone().upcast::<gtk4::Widget>())
}

/// The start menu's pages, switched by the rail.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SmPage {
    Search,
    Files,
    Apps,
    Clipboard,
}

struct Ui {
    window: ApplicationWindow,
    state: Rc<RefCell<State>>,
    stack: Stack,
    files: Rc<files::FilesPage>,
    apps: Rc<apps::AppsPage>,
    on_pins_changed: Rc<dyn Fn()>,
    clip: Rc<clipboard::ClipboardPage>,
    page: RefCell<SmPage>,
    nav_search_btn: Button,
    nav_search_img: Image,
    nav_files_btn: Button,
    nav_files_img: Image,
    nav_apps_btn: Button,
    nav_apps_img: Image,
    nav_clip_btn: Button,
    nav_clip_img: Image,
    recent: GtkBox,
    results: GtkBox,
    results_now: RefCell<Vec<Rc<AppEntry>>>,
    selected: std::cell::Cell<usize>,
    search: Entry,
    card_bg: crate::squircle::SquircleBackdrop,
    backdrop: GtkBox,
    backdrop_spacer: GtkBox,
    backdrop_tail: GtkBox,
}

fn clear(box_: &GtkBox) {
    while let Some(child) = box_.first_child() {
        box_.remove(&child);
    }
}

fn set_nav_state(btn: &Button, img: &Image, name: &str, on: bool) {
    if on {
        btn.add_css_class("sm-nav-active");
    } else {
        btn.remove_css_class("sm-nav-active");
    }
    // Every rail glyph keeps the same full tint in both
    // states (one treatment for all the menu's icons), so
    // only the row's background marks the current page.
    // Re-asking here also keeps the rail fresh across
    // palette moves, because set_page runs on every open.
    let tex = crate::assets::asset_texture(name);
    if let Some(tex) = tex {
        img.set_paintable(Some(&tex));
    }
}

/// Switch the start menu's body between the Search pages
/// (home / app results) and the Files page, keeping the
/// rail's active row in step. Switching to Files reloads
/// the current folder; switching back re-applies whatever
/// the search entry currently holds.
fn set_page(ui: &Rc<Ui>, page: SmPage) {
    *ui.page.borrow_mut() = page;
    set_nav_state(
        &ui.nav_search_btn,
        &ui.nav_search_img,
        "sm-search",
        page == SmPage::Search,
    );
    set_nav_state(
        &ui.nav_files_btn,
        &ui.nav_files_img,
        "sm-files",
        page == SmPage::Files,
    );
    set_nav_state(
        &ui.nav_apps_btn,
        &ui.nav_apps_img,
        "sm-apps",
        page == SmPage::Apps,
    );
    set_nav_state(
        &ui.nav_clip_btn,
        &ui.nav_clip_img,
        "sm-clipboard",
        page == SmPage::Clipboard,
    );
    match page {
        SmPage::Search => {
            ui.search.set_placeholder_text(Some("Search anything..."));
            let text = ui.search.text().to_string();
            if text.trim().is_empty() {
                ui.stack.set_visible_child_name("home");
            } else {
                rebuild_results(ui, &text);
                ui.stack.set_visible_child_name("results");
            }
        }
        SmPage::Files => {
            ui.search.set_placeholder_text(Some("Search in files..."));
            ui.stack.set_visible_child_name("files");
            ui.files.reload();
        }
        SmPage::Apps => {
            ui.search.set_placeholder_text(Some("Search apps..."));
            ui.stack.set_visible_child_name("apps");
            let launch_cb: Rc<dyn Fn(Rc<AppEntry>)> = {
                let u = ui.clone();
                Rc::new(move |e: Rc<AppEntry>| launch(&u, &e))
            };
            ui.apps.reload(
                &shown_apps(&ui.state),
                &ui.state,
                &launch_cb,
                &ui.on_pins_changed,
            );
        }
        SmPage::Clipboard => {
            ui.search.set_placeholder_text(Some("Search clipboard..."));
            ui.stack.set_visible_child_name("clipboard");
            ui.clip.reload();
        }
    }
}

fn launch(ui: &Rc<Ui>, entry: &AppEntry) {
    note_launch(&ui.state, &entry.id);
    // The search frecency records the query this launch came
    // from (empty on the browse pages, AppProvider-style).
    note_search_launch(&ui.state, &entry.id, &ui.search.text());
    let files: &[gio::File] = &[];
    let _ = entry
        .info
        .launch(files, Option::<&gio::AppLaunchContext>::None);
    request_hide();
}

/// The row label's Pango markup with the matched characters
/// in the palette accent, the way the Quickshell launcher's
/// rich() paints them.
fn highlight_markup(name: &str, positions: &[usize]) -> String {
    let accent = crate::theme::accent_hex();
    let pos: HashSet<usize> = positions.iter().copied().collect();
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        let esc = match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            _ => c.to_string(),
        };
        if pos.contains(&i) {
            out.push_str(&format!("<span foreground=\"{accent}\" weight=\"bold\" background=\"{accent}33\">{esc}</span>"));
        } else {
            out.push_str(&esc);
        }
    }
    out
}

/// One app row: the bar's monochrome icon and the app name.
fn app_row(ui: &Rc<Ui>, entry: &Rc<AppEntry>) -> Button {
    app_row_inner(ui, entry, None)
}

/// A search-result row, with the matched name characters
/// highlighted when the name itself matched.
fn app_row_marked(ui: &Rc<Ui>, entry: &Rc<AppEntry>, positions: &[usize]) -> Button {
    app_row_inner(ui, entry, Some(positions))
}

fn app_row_inner(ui: &Rc<Ui>, entry: &Rc<AppEntry>, highlight: Option<&[usize]>) -> Button {
    let btn = Button::new();
    btn.add_css_class("sm-row");
    btn.set_focusable(false);
    btn.set_size_request(-1, 44);
    let theme = gdk_display_theme();
    let img = task_icon(&ui.state, &theme, &entry.id, Some(entry));
    img.set_pixel_size(24);
    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.set_margin_start(10);
    row.set_margin_end(10);
    row.append(&img);
    let label = Label::new(None);
    match highlight {
        Some(pos) if !pos.is_empty() => label.set_markup(&highlight_markup(&entry.name, pos)),
        _ => label.set_text(&entry.name),
    }
    label.add_css_class("sm-row-label");
    label.set_halign(gtk4::Align::Start);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    row.append(&label);
    btn.set_child(Some(&row));
    let ui2 = ui.clone();
    let e = entry.clone();
    btn.connect_clicked(move |_| launch(&ui2, &e));
    btn
}

fn gdk_display_theme() -> gtk4::IconTheme {
    let display = gtk4::gdk::Display::default().expect("display available");
    gtk4::IconTheme::for_display(&display)
}

fn shown_apps(state: &Rc<RefCell<State>>) -> Vec<Rc<AppEntry>> {
    let st = state.borrow();
    st.db
        .by_id
        .values()
        .filter(|e| e.info.should_show())
        .cloned()
        .collect()
}

fn special_dir(dir: glib::UserDirectory, fallback: &str) -> PathBuf {
    glib::user_special_dir(dir).unwrap_or_else(|| glib::home_dir().join(fallback))
}

fn rebuild_results(ui: &Rc<Ui>, query: &str) {
    let history = ui.state.borrow().search_history.clone();
    let hits =
        crate::search::search_apps(&shown_apps(&ui.state), query, &history, crate::unix_now());
    clear(&ui.results);
    ui.selected.set(0);
    for (i, hit) in hits.iter().enumerate() {
        let row = app_row_marked(ui, &hit.entry, &hit.name_positions);
        if i == 0 {
            row.add_css_class("sm-row-selected");
        }
        ui.results.append(&row);
    }
    *ui.results_now.borrow_mut() = hits.iter().map(|h| h.entry.clone()).collect();
}

/// "2h ago" style relative time for a unix timestamp, the
/// mock's Recent subtitles.
fn rel_time(then: i64) -> String {
    let diff = (crate::unix_now() - then).max(0);
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

thread_local! {
    /// mtime (unix seconds) of recently-used.xbel as
    /// of the last rebuild; the list only changes
    /// when that file does, and re-statting every
    /// entry on every open was pure cost.
    static RECENT_STAMP: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

fn rebuild_recent(ui: &Rc<Ui>) {
    let xbel = gtk4::glib::home_dir().join(".local/share/recently-used.xbel");
    let stamp = std::fs::metadata(&xbel)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if stamp != 0 && RECENT_STAMP.with(|s| s.get()) == stamp {
        return;
    }
    RECENT_STAMP.with(|s| s.set(stamp));
    clear(&ui.recent);
    let mgr = RecentManager::default();
    let mut items: Vec<gtk4::RecentInfo> = mgr
        .items()
        .into_iter()
        .filter(|i| i.exists() && i.uri().starts_with("file://"))
        .collect();
    items.sort_by(|a, b| b.visited().to_unix().cmp(&a.visited().to_unix()));
    items.truncate(5);
    if items.is_empty() {
        let empty = Label::new(Some("No recent files"));
        empty.add_css_class("sm-recent-sub");
        empty.set_halign(gtk4::Align::Start);
        empty.set_margin_start(10);
        empty.set_margin_top(8);
        ui.recent.append(&empty);
        return;
    }
    for info in &items {
        let btn = Button::new();
        btn.add_css_class("sm-row");
        btn.set_focusable(false);
        btn.set_size_request(-1, 50);
        let row = GtkBox::new(Orientation::Horizontal, 12);
        row.set_margin_start(10);
        row.set_margin_end(10);
        let icon = info
            .gicon()
            .or_else(|| Some(gio::content_type_get_icon(&info.mime_type())));
        let img = match icon {
            Some(icon) => crate::assets::app_icon_image(&icon, 28),
            None => {
                let img = Image::from_icon_name("text-x-generic-symbolic");
                img.set_pixel_size(28);
                img
            }
        };
        img.set_valign(gtk4::Align::Center);
        row.append(&img);
        let texts = GtkBox::new(Orientation::Vertical, 1);
        texts.set_valign(gtk4::Align::Center);
        let name = Label::new(Some(&info.display_name()));
        name.add_css_class("sm-recent-name");
        name.set_halign(gtk4::Align::Start);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        texts.append(&name);
        let file = gio::File::for_uri(&info.uri());
        let folder = file
            .parent()
            .and_then(|p| p.basename())
            .map(|b| b.to_string_lossy().into_owned())
            .unwrap_or_default();
        let when = rel_time(info.visited().to_unix());
        let sub_text = if folder.is_empty() {
            when.clone()
        } else if when.is_empty() {
            folder.clone()
        } else {
            format!("{folder} • {when}")
        };
        let sub = Label::new(Some(&sub_text));
        sub.add_css_class("sm-recent-sub");
        sub.set_halign(gtk4::Align::Start);
        sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        texts.append(&sub);
        row.append(&texts);
        btn.set_child(Some(&row));
        let window = ui.window.clone();
        let uri = info.uri().to_string();
        btn.connect_clicked(move |_| {
            let _ =
                gio::AppInfo::launch_default_for_uri(&uri, Option::<&gio::AppLaunchContext>::None);
            request_hide();
        });
        ui.recent.append(&btn);
    }
}

/// The account identity as the system itself reports it: the
/// real name from the passwd GECOS field (falling back to the
/// login name when no name is set, as glib does), the initials
/// derived from it, and the account picture when one exists
/// (~/.face or the AccountsService icon). Nothing is hardcoded;
/// set the name or picture at the system level and the menu
/// follows, like GNOME's does.
fn user_identity() -> (String, String, Option<PathBuf>) {
    // Read /etc/passwd directly: glib's real_name() answers
    // "Unknown" for an empty GECOS instead of falling back to
    // the login name.
    let (login, gecos) = passwd_entry();
    let name = if gecos.trim().is_empty() {
        login.clone()
    } else {
        gecos
    };
    let words: Vec<&str> = name.split_whitespace().collect();
    let initials = match words.as_slice() {
        [first, second, ..] => format!(
            "{}{}",
            first.chars().next().unwrap_or('?').to_uppercase(),
            second.chars().next().unwrap_or('?').to_uppercase()
        ),
        [only] => only
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
        [] => "?".to_string(),
    };
    let username = login;
    let face = [
        glib::home_dir().join(".face"),
        glib::home_dir().join(".face.icon"),
        PathBuf::from(format!("/var/lib/AccountsService/icons/{username}")),
    ]
    .into_iter()
    .find(|p| p.is_file());
    (name, initials, face)
}

/// (login name, GECOS full name) for the current uid from
/// /etc/passwd; both empty when the entry cannot be found.
fn passwd_entry() -> (String, String) {
    let uid = unsafe { libc::getuid() };
    let Ok(text) = std::fs::read_to_string("/etc/passwd") else {
        return (String::new(), String::new());
    };
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 5 && fields[2].parse::<u32>().ok() == Some(uid) {
            let gecos = fields[4].split(',').next().unwrap_or("").to_string();
            return (fields[0].to_string(), gecos);
        }
    }
    (String::new(), String::new())
}

/// The account picture as a round texture, centre-cropped to a
/// square first so it fills the avatar circle without distortion.
fn round_face_texture(path: &PathBuf, size: i32) -> Option<gtk4::gdk::Texture> {
    // Bounded decode: an account photo can be a multi-
    // megapixel shot, and only size*size of it is ever shown.
    let pixbuf =
        gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, size * 4, size * 4, true).ok()?;
    let side = pixbuf.width().min(pixbuf.height());
    let cropped = pixbuf.new_subpixbuf(
        (pixbuf.width() - side) / 2,
        (pixbuf.height() - side) / 2,
        side,
        side,
    );
    let scaled = cropped.scale_simple(size, size, gtk4::gdk_pixbuf::InterpType::Bilinear)?;
    let surface =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, size, size).ok()?;
    let ctx = gtk4::cairo::Context::new(&surface).ok()?;
    let c = size as f64 / 2.0;
    ctx.arc(c, c, c, 0.0, 2.0 * std::f64::consts::PI);
    ctx.clip();
    ctx.set_source_pixbuf(&scaled, 0.0, 0.0);
    ctx.paint().ok()?;
    drop(ctx);
    let stride = surface.stride() as usize;
    let data = surface.take_data().ok()?;
    Some(
        gtk4::gdk::MemoryTexture::new(
            size,
            size,
            gtk4::gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &glib::Bytes::from_owned(data.to_vec()),
            stride,
        )
        .upcast(),
    )
}

fn open_path(path: PathBuf) {
    // Directories go to the file manager by name:
    // xdg-open follows the inode/directory default,
    // which kitty claims on some systems, and Quick
    // Access places opened a terminal instead.
    if path.is_dir() {
        for fm in ["nautilus", "dolphin", "thunar", "nemo", "pcmanfm"] {
            if Command::new(fm).arg(&path).spawn().is_ok() {
                return;
            }
        }
    }
    let _ = Command::new("xdg-open").arg(path).spawn();
}

/// The active wallpaper path. The shell's own engine records
/// it in state.json and that record wins; the Quickshell
/// wallpaper service's state file (the by-shell dir whose
/// state was written most recently) is only the first-run
/// seed. None when no state exists or the file is gone, in
/// which case the picture panel hides.
pub(crate) fn wallpaper_path() -> Option<PathBuf> {
    if let Ok(text) = std::fs::read_to_string(crate::state_json_path()) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(raw) = value.get("wallpaper").and_then(|w| w.as_str()) {
                let p = PathBuf::from(raw);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let dir = glib::home_dir().join(".local/state/quickshell/by-shell");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path().join("wallpaper-state.json"))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort_by_key(|p| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    });
    for path in candidates.iter().rev() {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(active) = value.get("activePath").and_then(|a| a.as_str()) {
            let p = PathBuf::from(active);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// The theme's muted text colour as a glyph tint, for the
/// rail's inactive rows and the search pill: the bundled
/// glyphs bake their colour into the texture, so the muted
/// state is a second bake, not a CSS colour.
fn muted_tint() -> (f32, f32, f32) {
    let m = crate::theme::load_theme().text_muted;
    (m.0 as f32, m.1 as f32, m.2 as f32)
}

/// One bundled start-menu glyph as an image: the full icon
/// tint, or the muted tint for inactive and decorative seats.
fn glyph_img(name: &str, size: i32, muted: bool) -> Image {
    let img = Image::new();
    img.set_pixel_size(size);
    let tex = if muted {
        crate::assets::asset_texture_tinted(name, muted_tint())
    } else {
        crate::assets::asset_texture(name)
    };
    if let Some(tex) = tex {
        img.set_paintable(Some(&tex));
    }
    img
}

/// One rail nav row, returned with its icon so callers can
/// move the active state between rows. Search, Files, Apps
/// and Settings are wired; About opens Settings at its
/// About page.
fn nav_row(icon: &str, label: &str, active: bool) -> (Button, Image) {
    let btn = Button::new();
    btn.add_css_class("sm-nav");
    if active {
        btn.add_css_class("sm-nav-active");
    }
    btn.set_focusable(false);
    btn.set_size_request(-1, 40);
    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.set_margin_start(12);
    row.set_margin_end(12);
    let img = glyph_img(icon, 20, false);
    row.append(&img);
    let l = Label::new(Some(label));
    l.add_css_class("sm-nav-label");
    l.set_halign(gtk4::Align::Start);
    row.append(&l);
    btn.set_child(Some(&row));
    (btn, img)
}

/// One Quick Access card: place icon and name, arrow at the
/// right, opening the folder in the file manager.
fn qa_row(ui: &Rc<Ui>, icon: &str, label: &str, path: PathBuf) -> (Button, Image) {
    let btn = Button::new();
    btn.add_css_class("sm-qarow");
    btn.set_focusable(false);
    btn.set_size_request(-1, 46);
    btn.set_hexpand(true);
    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.set_margin_start(14);
    row.set_margin_end(14);
    let img = glyph_img(icon, 20, false);
    img.set_valign(gtk4::Align::Center);
    row.append(&img);
    let l = Label::new(Some(label));
    l.add_css_class("sm-row-label");
    l.set_halign(gtk4::Align::Start);
    l.set_valign(gtk4::Align::Center);
    row.append(&l);
    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);
    let arrow =
        crate::control_center::glyph_image("right-arrow", crate::theme::load_theme().icon, 15);
    crate::control_center::register_dynamic_icon(&arrow, "right-arrow");
    arrow.set_valign(gtk4::Align::Center);
    row.append(&arrow);
    btn.set_child(Some(&row));
    let window = ui.window.clone();
    btn.connect_clicked(move |_| {
        open_path(path.clone());
        request_hide();
    });
    (btn, img)
}

mod apps;
mod clipboard;
pub(crate) mod cover_picture;

mod files;

/// Seat the menu card on the start button: the card
/// centres on the button along the bar's long axis
/// (clamped to the output's edges, so at the bar's
/// left end it hugs the wall), hugs the bar's side,
/// and pops from the button's spot. The seat is read
/// from the button's live allocation, so every bar
/// position and mode — an island's moving left end
/// included — lands the card on the button.
fn place_sm(ui: &Rc<Ui>) {
    use crate::barcfg::BarPos as P;
    let win = &ui.window;
    // Fullscreen backdrop, same as the Control Center:
    // the transparent area around the card catches
    // outside presses itself.
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        win.set_anchor(edge, true);
    }
    let card = &ui.card_bg;
    let pos = crate::barcfg::get().position;
    let seat = crate::bar::start_button_seat();
    match pos {
        P::Bottom | P::Top => {
            let bottom = pos == P::Bottom;
            ui.backdrop_spacer.set_vexpand(bottom);
            ui.backdrop_spacer.set_size_request(-1, -1);
            ui.backdrop_tail.set_vexpand(!bottom);
            card.set_margin_top(if bottom { 0 } else { 10 });
            card.set_margin_bottom(if bottom { 10 } else { 0 });
            card.set_margin_end(0);
            match seat {
                Some((cx, _, geo_w, _)) => {
                    let nat = card.measure(gtk4::Orientation::Horizontal, -1).1;
                    let margin = (cx - nat / 2).clamp(8, (geo_w - nat - 8).max(8));
                    let frac = ((cx - margin) as f32 / nat.max(1) as f32).clamp(0.0, 1.0);
                    card.set_halign(gtk4::Align::Start);
                    card.set_margin_start(margin);
                    card.set_anchor(frac, if bottom { 1.0 } else { 0.0 });
                }
                None => {
                    card.set_halign(gtk4::Align::Center);
                    card.set_margin_start(0);
                    card.set_anchor(0.5, if bottom { 1.0 } else { 0.0 });
                }
            }
        }
        P::Left | P::Right => {
            let left = pos == P::Left;
            card.set_halign(if left {
                gtk4::Align::Start
            } else {
                gtk4::Align::End
            });
            card.set_margin_start(if left { 12 } else { 0 });
            card.set_margin_end(if left { 0 } else { 12 });
            card.set_margin_top(0);
            card.set_margin_bottom(0);
            match seat {
                Some((_, cy, _, geo_h)) => {
                    let nat = card.measure(gtk4::Orientation::Vertical, -1).1
                        + card.margin_top()
                        + card.margin_bottom();
                    let top = (cy - nat / 2).clamp(8, (geo_h - nat - 8).max(8));
                    let frac = ((cy - top) as f32 / nat.max(1) as f32).clamp(0.0, 1.0);
                    ui.backdrop_spacer.set_vexpand(false);
                    ui.backdrop_spacer.set_size_request(-1, top);
                    ui.backdrop_tail.set_vexpand(true);
                    card.set_anchor(if left { 0.0 } else { 1.0 }, frac);
                }
                None => {
                    ui.backdrop_spacer.set_vexpand(true);
                    ui.backdrop_spacer.set_size_request(-1, -1);
                    ui.backdrop_tail.set_vexpand(true);
                    card.set_anchor(if left { 0.0 } else { 1.0 }, 0.5);
                }
            }
        }
    }
}

pub fn build_start_menu(
    app: &Application,
    state: &Rc<RefCell<State>>,
    on_pins_changed: Rc<dyn Fn()>,
) -> StartMenu {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Start Menu")
        .build();
    window.add_css_class("sm-window");
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-start-menu"));
    window.set_layer(Layer::Top);
    // The window hugs the card (place_sm seats it
    // against the bar's edge on every bar position):
    // a fullscreen surface costs a full-output frame
    // per animation tick, which pushed the big panels'
    // close past the vsync edge into half rate, while
    // a card-sized surface stays inside one interval
    // at any refresh rate. Outside presses close the
    // menu through key-focus loss (see the is-active
    // watcher below).
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
    window.set_keyboard_mode(KeyboardMode::OnDemand);

    // Bundled-glyph images whose baked tints the open refresh
    // re-asks, so a palette move recolours them like the rail
    // logo: (image, asset name, muted bake).
    let mut glyph_refresh: Vec<(Image, &'static str, bool)> = Vec::new();

    // ---------- rail ----------
    let rail = GtkBox::new(Orientation::Vertical, 0);
    rail.add_css_class("sm-rail");
    rail.set_size_request(200, -1);
    let rail_in = GtkBox::new(Orientation::Vertical, 0);
    rail_in.set_margin_start(16);
    rail_in.set_margin_end(16);
    rail_in.set_margin_top(24);
    rail_in.set_margin_bottom(18);
    rail_in.set_vexpand(true);
    rail.append(&rail_in);

    // The rail's logo is the start mark; it re-asks for
    // its texture on every open (see the refresh
    // below), so a palette move recolours it just like
    // the bar's start button.
    let logo = Image::new();
    logo.set_pixel_size(36);
    logo.set_halign(gtk4::Align::Start);
    logo.set_margin_start(6);
    if let Some(tex) = crate::assets::start_icon_texture() {
        logo.set_paintable(Some(&tex));
    }
    rail_in.append(&logo);
    let nav = GtkBox::new(Orientation::Vertical, 4);
    nav.set_margin_top(30);
    let (search_nav, search_nav_img) = nav_row("sm-search", "Search", true);
    nav.append(&search_nav);
    let (files_nav, files_nav_img) = nav_row("sm-files", "Files", false);
    nav.append(&files_nav);
    let (apps_nav, apps_nav_img) = nav_row("sm-apps", "Apps", false);
    nav.append(&apps_nav);
    let (clip_nav, clip_nav_img) = nav_row("sm-clipboard", "Clipboard", false);
    nav.append(&clip_nav);
    let (settings_row, settings_img) = nav_row("sm-settings", "Settings", false);
    glyph_refresh.push((settings_img, "sm-settings", false));
    {
        let window = window.clone();
        settings_row.connect_clicked(move |_| {
            request_hide();
            crate::settings::open_settings();
        });
    }
    nav.append(&settings_row);
    let (about_row, about_img) = nav_row("sm-about", "About", false);
    glyph_refresh.push((about_img, "sm-about", false));
    {
        let window = window.clone();
        about_row.connect_clicked(move |_| {
            request_hide();
            crate::settings::open_settings_at("about");
        });
    }
    nav.append(&about_row);
    rail_in.append(&nav);
    let rail_spacer = GtkBox::new(Orientation::Vertical, 0);
    rail_spacer.set_vexpand(true);
    rail_in.append(&rail_spacer);

    // The account chip: picture or initials, the name, and the
    // online dot, like the mock's rail foot.
    let chip = GtkBox::new(Orientation::Horizontal, 9);
    chip.set_margin_start(6);
    let (real_name, initials, face) = user_identity();
    if let Some(texture) = face.and_then(|p| round_face_texture(&p, 68)) {
        let avatar = Image::from_paintable(Some(&texture));
        avatar.set_pixel_size(30);
        avatar.set_valign(gtk4::Align::Center);
        chip.append(&avatar);
    } else {
        let avatar = Label::new(Some(&initials));
        avatar.add_css_class("sm-avatar");
        avatar.add_css_class("sm-avatar-label");
        avatar.set_size_request(30, 30);
        avatar.set_valign(gtk4::Align::Center);
        chip.append(&avatar);
    }
    let username = Label::new(Some(&real_name));
    username.add_css_class("sm-username");
    username.set_valign(gtk4::Align::Center);
    chip.append(&username);
    rail_in.append(&chip);

    // ---------- body: search + pages ----------
    let search = Entry::new();
    search.add_css_class("sm-search");
    search.set_placeholder_text(Some("Search anything..."));
    search.set_hexpand(true);
    let search_icon = glyph_img("sm-search", 18, true);
    glyph_refresh.push((search_icon.clone(), "sm-search", true));
    search_icon.set_margin_start(16);
    search_icon.set_margin_end(10);
    let pill = GtkBox::new(Orientation::Horizontal, 0);
    pill.add_css_class("sm-searchpill");
    pill.set_size_request(-1, 46);
    pill.append(&search_icon);
    pill.append(&search);

    // Home page: Recent, then Quick Access.
    let home = GtkBox::new(Orientation::Vertical, 0);
    let recent_head = GtkBox::new(Orientation::Horizontal, 0);
    recent_head.set_margin_top(20);
    let recent_title = Label::new(Some("Recent"));
    recent_title.add_css_class("sm-h");
    recent_head.append(&recent_title);
    let head_spacer = GtkBox::new(Orientation::Horizontal, 0);
    head_spacer.set_hexpand(true);
    recent_head.append(&head_spacer);
    let clear_btn = Button::new();
    clear_btn.add_css_class("sm-clear");
    clear_btn.set_focusable(false);
    let clear_row = GtkBox::new(Orientation::Horizontal, 6);
    let clear_label = Label::new(Some("Clear all"));
    clear_label.add_css_class("sm-clear-label");
    clear_row.append(&clear_label);
    let trash = glyph_img("sm-trash", 13, true);
    glyph_refresh.push((trash.clone(), "sm-trash", true));
    clear_row.append(&trash);
    clear_btn.set_child(Some(&clear_row));
    recent_head.append(&clear_btn);
    home.append(&recent_head);

    let recent = GtkBox::new(Orientation::Vertical, 3);
    recent.set_margin_top(8);
    home.append(&recent);

    let qa_title = Label::new(Some("Quick Access"));
    qa_title.add_css_class("sm-h");
    qa_title.set_halign(gtk4::Align::Start);
    qa_title.set_margin_top(18);
    home.append(&qa_title);
    // A homogeneous grid, not stacked rows of buttons: in a
    // box each row splits its width by its own contents'
    // natural sizes, so the seam between the two columns
    // wandered from row to row. Homogeneous columns force
    // one straight seam.
    let qa_grid = Grid::new();
    qa_grid.set_column_spacing(8);
    qa_grid.set_row_spacing(8);
    qa_grid.set_column_homogeneous(true);
    qa_grid.set_margin_top(10);
    home.append(&qa_grid);

    // Results page: the fuzzy app search.
    let results = GtkBox::new(Orientation::Vertical, 0);
    let results_scroll = ScrolledWindow::new();
    results_scroll.add_css_class("qs-scroll");
    results_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    results_scroll.set_propagate_natural_width(false);
    results_scroll.set_child(Some(&results));

    // Files page: a bounded one-level browser (see files.rs
    // for the caps that keep it small). Built now, loaded
    // only when the page is first switched to.
    let files_page = files::FilesPage::new(
        window.clone(),
        {
            let entry = search.clone();
            Rc::new(move || entry.set_text(""))
        },
        {
            let entry = search.clone();
            Rc::new(move || {
                entry.grab_focus();
            })
        },
    );

    // Apps page: category sections with icon grids, rebuilt
    // from the app index each time it opens (see apps.rs).
    let apps_page = apps::AppsPage::new();

    // Clipboard page: the shell's clipboard history (see
    // clipboard.rs). Copying an entry closes the menu.
    let clip_page = clipboard::ClipboardPage::new(Rc::new(move || request_hide()));

    let stack = Stack::new();
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(120);
    stack.set_vexpand(true);
    stack.set_margin_top(2);
    stack.add_named(&home, Some("home"));
    stack.add_named(&results_scroll, Some("results"));
    stack.add_named(&files_page.root, Some("files"));
    stack.add_named(&apps_page.root, Some("apps"));
    stack.add_named(&clip_page.root, Some("clipboard"));

    let center = GtkBox::new(Orientation::Vertical, 0);
    center.set_hexpand(true);
    center.set_margin_start(26);
    center.set_margin_end(26);
    center.set_margin_top(22);
    center.set_margin_bottom(22);
    center.append(&pill);
    center.append(&stack);

    // ---------- panel ----------
    let panel = GtkBox::new(Orientation::Horizontal, 0);
    panel.add_css_class("sm-panel");
    panel.set_size_request(750, 613);
    panel.append(&rail);
    panel.append(&center);

    // The card's silhouette is a superellipse
    // (continuous) corner, painted by the backdrop
    // widget under the panel — see squircle.rs.
    let card_bg = crate::squircle::SquircleBackdrop::new(&panel, 36.0);
    card_bg.set_colors(&crate::theme::load_theme());
    card_bg.set_margin_bottom(10);
    card_bg.set_halign(gtk4::Align::Center);
    let backdrop = GtkBox::new(Orientation::Vertical, 0);
    let backdrop_spacer = GtkBox::new(Orientation::Vertical, 0);
    backdrop_spacer.set_vexpand(true);
    backdrop.append(&backdrop_spacer);
    backdrop.append(&card_bg);
    // A second, normally-collapsed spacer under the
    // card: place_sm expands it to move the card to
    // the top or the vertical middle when the bar
    // stands elsewhere.
    let backdrop_tail = GtkBox::new(Orientation::Vertical, 0);
    backdrop.append(&backdrop_tail);
    window.set_child(Some(&backdrop));
    {
        // Outside press: the fullscreen backdrop catches
        // it directly. A press inside the card's bounds
        // is the menu's own business.
        let card2 = card_bg.clone();
        let backdrop2 = backdrop.clone();
        let press = gtk4::GestureClick::new();
        press.set_button(gtk4::gdk::BUTTON_PRIMARY);
        press.connect_pressed(move |_, _, x, y| {
            let inside = card2.compute_bounds(&backdrop2).is_some_and(|b| {
                x >= b.x() as f64
                    && x <= (b.x() + b.width()) as f64
                    && y >= b.y() as f64
                    && y <= (b.y() + b.height()) as f64
            });
            if !inside {
                request_hide();
            }
        });
        backdrop.add_controller(press);
    }

    let ui = Rc::new(Ui {
        window: window.clone(),
        state: state.clone(),
        stack,
        files: files_page,
        apps: apps_page,
        on_pins_changed,
        clip: clip_page,
        nav_clip_btn: clip_nav,
        nav_clip_img: clip_nav_img,
        page: RefCell::new(SmPage::Search),
        nav_search_btn: search_nav,
        nav_search_img: search_nav_img,
        nav_files_btn: files_nav,
        nav_files_img: files_nav_img,
        nav_apps_btn: apps_nav,
        nav_apps_img: apps_nav_img,
        recent,
        results,
        results_now: RefCell::new(Vec::new()),
        selected: std::cell::Cell::new(0),
        search: search.clone(),
        card_bg,
        backdrop,
        backdrop_spacer,
        backdrop_tail,
    });

    // Quick Access rows, two to a line: the XDG user dirs.
    {
        let places: Vec<(&str, &str, PathBuf)> = vec![
            ("qa-home", "Home", glib::home_dir()),
            (
                "qa-documents",
                "Documents",
                special_dir(glib::UserDirectory::Documents, "Documents"),
            ),
            (
                "qa-downloads",
                "Downloads",
                special_dir(glib::UserDirectory::Downloads, "Downloads"),
            ),
            (
                "qa-pictures",
                "Pictures",
                special_dir(glib::UserDirectory::Pictures, "Pictures"),
            ),
            (
                "qa-music",
                "Music",
                special_dir(glib::UserDirectory::Music, "Music"),
            ),
            (
                "qa-videos",
                "Videos",
                special_dir(glib::UserDirectory::Videos, "Videos"),
            ),
        ];
        for (i, (icon, label, path)) in places.iter().enumerate() {
            let (row_btn, row_img) = qa_row(&ui, icon, label, path.clone());
            glyph_refresh.push((row_img, *icon, false));
            qa_grid.attach(&row_btn, (i % 2) as i32, (i / 2) as i32, 1, 1);
        }
    }

    // ---------- behaviour ----------
    {
        let ui2 = ui.clone();
        ui.nav_search_btn
            .connect_clicked(move |_| set_page(&ui2, SmPage::Search));
    }
    {
        let ui2 = ui.clone();
        ui.nav_files_btn
            .connect_clicked(move |_| set_page(&ui2, SmPage::Files));
    }
    {
        let ui2 = ui.clone();
        ui.nav_apps_btn
            .connect_clicked(move |_| set_page(&ui2, SmPage::Apps));
    }
    {
        let ui2 = ui.clone();
        ui.nav_clip_btn
            .connect_clicked(move |_| set_page(&ui2, SmPage::Clipboard));
    }
    {
        let ui2 = ui.clone();
        clear_btn.connect_clicked(move |_| {
            let _ = RecentManager::default().purge_items();
            rebuild_recent(&ui2);
        });
    }
    {
        let ui2 = ui.clone();
        search.connect_changed(move |entry| {
            let text = entry.text().to_string();
            let page = *ui2.page.borrow();
            if page == SmPage::Clipboard {
                ui2.clip.set_query(&text);
                return;
            }
            if page == SmPage::Files {
                ui2.files.set_query(&text);
                return;
            }
            if text.trim().is_empty() {
                match page {
                    SmPage::Apps => ui2.stack.set_visible_child_name("apps"),
                    _ => ui2.stack.set_visible_child_name("home"),
                }
            } else {
                rebuild_results(&ui2, &text);
                ui2.stack.set_visible_child_name("results");
            }
        });
    }
    {
        let ui2 = ui.clone();
        search.connect_activate(move |_| {
            if *ui2.page.borrow() == SmPage::Clipboard {
                ui2.clip.open_first();
                return;
            }
            if *ui2.page.borrow() == SmPage::Files {
                ui2.files.open_first();
                return;
            }
            let picked = ui2.results_now.borrow().get(ui2.selected.get()).cloned();
            if let Some(entry) = picked {
                launch(&ui2, &entry);
            }
        });
    }
    {
        let ui2 = ui.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Down || key == gtk4::gdk::Key::Up {
                let count = ui2.results_now.borrow().len();
                if count > 0 {
                    let cur = ui2.selected.get();
                    let next = if key == gtk4::gdk::Key::Down {
                        (cur + 1).min(count - 1)
                    } else {
                        cur.saturating_sub(1)
                    };
                    ui2.selected.set(next);
                    let mut child = ui2.results.first_child();
                    let mut i = 0usize;
                    while let Some(row) = child {
                        if i == next {
                            row.add_css_class("sm-row-selected");
                        } else {
                            row.remove_css_class("sm-row-selected");
                        }
                        child = row.next_sibling();
                        i += 1;
                    }
                }
                return glib::Propagation::Stop;
            }
            if key == gtk4::gdk::Key::Escape {
                if !ui2.search.text().is_empty() {
                    ui2.search.set_text("");
                } else {
                    request_hide();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
    let refresh_ui = ui.clone();
    let logo_refresh = logo.clone();
    let glyph_refresh = Rc::new(glyph_refresh);
    let refresh = Rc::new(move || {
        if let Some(tex) = crate::assets::start_icon_texture() {
            logo_refresh.set_paintable(Some(&tex));
        }
        for (img, name, muted) in glyph_refresh.iter() {
            let tex = if *muted {
                crate::assets::asset_texture_tinted(name, muted_tint())
            } else {
                crate::assets::asset_texture(name)
            };
            if let Some(tex) = tex {
                img.set_paintable(Some(&tex));
            }
        }
        refresh_ui.search.set_text("");
        set_page(&refresh_ui, SmPage::Search);
        refresh_ui.stack.set_visible_child_name("home");
        refresh_ui.card_bg.set_colors(&crate::theme::load_theme());
        let entry = refresh_ui.search.clone();
        glib::idle_add_local_once(move || {
            entry.grab_focus();
        });
    });
    // The heavy half of the open refresh, run after
    // the entrance lands (see the toggle): the Recent
    // list stats every recent file on disk, and doing it
    // before the first animation frame stalled the
    // menu's opening into visible stutter.
    let refresh_heavy: Rc<dyn Fn()> = {
        let ui_h = ui.clone();
        Rc::new(move || {
            rebuild_recent(&ui_h);
        })
    };

    // The history can change while the menu sits open on
    // its page (a copy lands from another app); refresh
    // the list when it does.
    if let Some(rx) = crate::clipboard::changes() {
        let ui2 = ui.clone();
        glib::MainContext::default().spawn_local(async move {
            while rx.recv().await.is_ok() {
                if ui2.window.is_visible() && *ui2.page.borrow() == SmPage::Clipboard {
                    ui2.clip.reload();
                }
            }
        });
    }

    // The animation controller, and with it the shared
    // toggle/hide every caller uses.
    let refresh: Rc<dyn Fn()> = refresh;
    let anim = crate::anim::PanelAnim::new(window.clone(), {
        let card = ui.card_bg.clone();
        move |e| card.set_anim(e)
    });
    HIDE_FN.with(|f| {
        let a = anim.clone();
        *f.borrow_mut() = Some(Rc::new(move || a.hide()) as Rc<dyn Fn()>);
    });
    {
        let heavy = refresh_heavy.clone();
        anim.set_on_settled(move |open| {
            if open {
                heavy();
            }
        });
    }
    let toggle: Rc<dyn Fn()> = {
        let a = anim.clone();
        let refresh = refresh.clone();
        let ui_t = ui.clone();
        Rc::new(move || {
            if a.is_open() {
                a.hide();
            } else {
                place_sm(&ui_t);
                crate::panels::close_others("start-menu");
                refresh();
                a.show();
            }
        })
    };
    let hide: Rc<dyn Fn()> = {
        let a = anim.clone();
        Rc::new(move || a.hide())
    };

    StartMenu {
        window,
        toggle,
        hide,
    }
}
