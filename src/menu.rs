// The start menu: a wide three-zone panel in the shell's own
// family styling. A lighter rail rides attached to the left
// of the main body — the logo, the section nav, and the
// account chip at the bottom — separated from the body by
// its own background colour, never a hairline. Only the
// Search section is wired; Files, Apps, Settings and About
// are placeholders. The body carries the search pill over
// either the home page (Recent files from GtkRecentManager,
// then Quick Access places) or the fuzzy app results while
// typing, and an inset picture panel at its right edge
// showing the active wallpaper with a greeting, the date and
// a big clock. No power or lock actions; those live in the
// Control Center.

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, Entry, Grid, Image, Label,
    Orientation,
    Overlay, RecentManager, ScrolledWindow, Stack, StackTransitionType,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::{note_launch, note_search_launch, task_icon, AppEntry, State};

pub struct StartMenu {
    pub window: ApplicationWindow,
    /// Rebuild the home page, reset the search, refresh the
    /// wallpaper panel, and focus the search entry. On open.
    pub refresh: Rc<dyn Fn()>,
}

struct Ui {
    window: ApplicationWindow,
    state: Rc<RefCell<State>>,
    stack: Stack,
    recent: GtkBox,
    results: GtkBox,
    results_now: RefCell<Vec<Rc<AppEntry>>>,
    search: Entry,
    greet: Label,
    greet_date: Label,
    greet_clock: Label,
    wp_picture: cover_picture::CoverPicture,
    wp_panel: crate::cc::rounded_clip::RoundedClipWidget,
}

fn clear(box_: &GtkBox) {
    while let Some(child) = box_.first_child() {
        box_.remove(&child);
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
    ui.window.set_visible(false);
}

/// The row label's Pango markup with the matched characters
/// in the palette accent, the way the Quickshell launcher's
/// rich() paints them.
fn highlight_markup(name: &str, positions: &[usize]) -> String {
    let accent = crate::cc::accent_hex();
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
            out.push_str(&format!("<span foreground=\"{accent}\">{esc}</span>"));
        } else {
            out.push_str(&esc);
        }
    }
    out
}

/// One app row: the taskbar's monochrome icon and the app name.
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
    let hits = crate::search::search_apps(
        &shown_apps(&ui.state),
        query,
        &history,
        crate::unix_now(),
    );
    clear(&ui.results);
    for hit in &hits {
        ui.results.append(&app_row_marked(ui, &hit.entry, &hit.name_positions));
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

fn rebuild_recent(ui: &Rc<Ui>) {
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
            Some(icon) => Image::from_gicon(&icon),
            None => Image::from_icon_name("text-x-generic-symbolic"),
        };
        img.set_pixel_size(28);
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
            let _ = gio::AppInfo::launch_default_for_uri(
                &uri,
                Option::<&gio::AppLaunchContext>::None,
            );
            window.set_visible(false);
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
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let side = pixbuf.width().min(pixbuf.height());
    let cropped = pixbuf.new_subpixbuf(
        (pixbuf.width() - side) / 2,
        (pixbuf.height() - side) / 2,
        side,
        side,
    );
    let scaled = cropped.scale_simple(
        size,
        size,
        gtk4::gdk_pixbuf::InterpType::Bilinear,
    )?;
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
    Some(gtk4::gdk::MemoryTexture::new(
        size,
        size,
        gtk4::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &glib::Bytes::from_owned(data.to_vec()),
        stride,
    )
    .upcast())
}

fn open_path(path: PathBuf) {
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

/// Greeting, date and clock on the picture panel, in the
/// bar clock's English. Called on open and on a slow timer
/// while the menu is up.
fn update_greeting(ui: &Rc<Ui>) {
    let now = glib::DateTime::now_local().expect("local time");
    let greeting = match now.hour() {
        5..=10 => "Good morning!",
        11..=16 => "Good afternoon!",
        17..=21 => "Good evening!",
        _ => "Good night!",
    };
    ui.greet.set_text(greeting);
    const WD: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MO: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let wd = WD[((now.day_of_week() + 6) % 7) as usize];
    let mo = MO[(now.month() - 1) as usize];
    ui.greet_date.set_text(&format!(
        "{wd}, {mo} {}, {}",
        now.day_of_month(),
        now.year()
    ));
    ui.greet_clock
        .set_text(&format!("{:02}:{:02}", now.hour(), now.minute()));
}

/// Refresh the picture panel: a new wallpaper may have been
/// applied while the menu was closed.
fn update_wallpaper(ui: &Rc<Ui>) {
    match wallpaper_path() {
        Some(path) => {
            ui.wp_picture.set_wallpaper(&path);
            ui.wp_panel.set_visible(true);
        }
        None => {
            ui.wp_panel.set_visible(false);
        }
    }
}

/// One rail nav row. Only Search is real; the rest are
/// placeholders that take no action yet.
fn nav_row(icon: &str, label: &str, active: bool) -> Button {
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
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(20);
    if !active {
        img.add_css_class("qs-ic-muted");
    }
    row.append(&img);
    let l = Label::new(Some(label));
    l.add_css_class("sm-nav-label");
    l.set_halign(gtk4::Align::Start);
    row.append(&l);
    btn.set_child(Some(&row));
    btn
}

/// One Quick Access card: place icon and name, arrow at the
/// right, opening the folder in the file manager.
fn qa_row(ui: &Rc<Ui>, icon: &str, label: &str, path: PathBuf) -> Button {
    let btn = Button::new();
    btn.add_css_class("sm-qarow");
    btn.set_focusable(false);
    btn.set_size_request(-1, 46);
    btn.set_hexpand(true);
    let row = GtkBox::new(Orientation::Horizontal, 12);
    row.set_margin_start(14);
    row.set_margin_end(14);
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(20);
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
    let arrow = Image::from_icon_name("go-next-symbolic");
    arrow.set_pixel_size(15);
    arrow.add_css_class("qs-ic-muted");
    arrow.set_valign(gtk4::Align::Center);
    row.append(&arrow);
    btn.set_child(Some(&row));
    let window = ui.window.clone();
    btn.connect_clicked(move |_| {
        open_path(path.clone());
        window.set_visible(false);
    });
    btn
}

/// The wallpaper panel's picture, drawn cover-fit by hand.
/// A GtkPicture reports the image's own size as its natural
/// size even with can_shrink set, and the panel's box layout
/// honours that, so a 4K wallpaper blew the card up to most
/// of the screen in both axes. This widget claims a fixed
/// 292 px width and no height of its own (the row stretches
/// it), and paints the texture cover-fit under a clip.
pub(crate) mod cover_picture {
    use gtk4::gdk;
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::RefCell;
    use std::path::Path;

    #[derive(Default)]
    pub struct CoverPictureInner {
        pub texture: RefCell<Option<gdk::Texture>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CoverPictureInner {
        const NAME: &'static str = "JmlCoverPicture";
        type Type = CoverPicture;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CoverPictureInner {}

    impl WidgetImpl for CoverPictureInner {
        fn measure(
            &self,
            orientation: gtk4::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (292, 292, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let Some(tex) = self.texture.borrow().clone() else {
                return;
            };
            let (tw, th) = (tex.width() as f32, tex.height() as f32);
            if tw <= 0.0 || th <= 0.0 {
                return;
            }
            let scale = (w / tw).max(h / th);
            let (dw, dh) = (tw * scale, th * scale);
            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w, h);
            snapshot.push_clip(&bounds);
            snapshot.append_texture(
                &tex,
                &gtk4::graphene::Rect::new((w - dw) / 2.0, (h - dh) / 2.0, dw, dh),
            );
            snapshot.pop();
        }
    }

    glib::wrapper! {
        pub struct CoverPicture(ObjectSubclass<CoverPictureInner>)
            @extends gtk4::Widget,
            @implements gtk4::Buildable, gtk4::ConstraintTarget;
    }

    impl CoverPicture {
        pub fn new() -> Self {
            glib::Object::new()
        }

        pub fn set_wallpaper(&self, path: &Path) {
            let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file(path) else {
                return;
            };
            *self.imp().texture.borrow_mut() = Some(gdk::Texture::for_pixbuf(&pixbuf));
            self.queue_draw();
        }
    }
}

pub fn build_start_menu(app: &Application, state: &Rc<RefCell<State>>) -> StartMenu {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("JML Shell — Start Menu")
        .build();
    window.add_css_class("sm-window");
    window.init_layer_shell();
    crate::pin_to_primary(&window);
    window.set_namespace(Some("jml-shell-start-menu"));
    window.set_layer(Layer::Top);
    // The window covers the whole output so a click anywhere
    // outside the card closes the menu.
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Top, true);
    window.set_keyboard_mode(KeyboardMode::OnDemand);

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

    if let Some(tex) = crate::start_icon_texture() {
        let logo = Image::from_paintable(Some(&tex));
        logo.set_pixel_size(36);
        logo.set_halign(gtk4::Align::Start);
        logo.set_margin_start(6);
        rail_in.append(&logo);
    }
    let nav = GtkBox::new(Orientation::Vertical, 4);
    nav.set_margin_top(30);
    nav.append(&nav_row("system-search-symbolic", "Search", true));
    nav.append(&nav_row("folder-symbolic", "Files", false));
    nav.append(&nav_row("view-app-grid-symbolic", "Apps", false));
    nav.append(&nav_row("preferences-system-symbolic", "Settings", false));
    nav.append(&nav_row("help-about-symbolic", "About", false));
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
    let search_icon = Image::from_icon_name("system-search-symbolic");
    search_icon.set_pixel_size(18);
    search_icon.add_css_class("qs-ic-muted");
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
    let trash = Image::from_icon_name("user-trash-symbolic");
    trash.set_pixel_size(13);
    trash.add_css_class("qs-ic-muted");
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
    results_scroll.set_child(Some(&results));

    let stack = Stack::new();
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(120);
    stack.set_vexpand(true);
    stack.set_margin_top(2);
    stack.add_named(&home, Some("home"));
    stack.add_named(&results_scroll, Some("results"));

    let center = GtkBox::new(Orientation::Vertical, 0);
    center.set_hexpand(true);
    center.set_margin_start(26);
    center.set_margin_end(22);
    center.set_margin_top(22);
    center.set_margin_bottom(22);
    center.append(&pill);
    center.append(&stack);

    // ---------- body: picture panel ----------
    let wp_picture = cover_picture::CoverPicture::new();
    let shade = GtkBox::new(Orientation::Vertical, 0);
    shade.add_css_class("sm-shade");
    let greet_box = GtkBox::new(Orientation::Vertical, 2);
    greet_box.set_valign(gtk4::Align::End);
    greet_box.set_margin_start(18);
    greet_box.set_margin_end(18);
    greet_box.set_margin_bottom(18);
    let greet = Label::new(None);
    greet.add_css_class("sm-greet");
    greet.set_halign(gtk4::Align::Start);
    greet_box.append(&greet);
    let greet_date = Label::new(None);
    greet_date.add_css_class("sm-greetdate");
    greet_date.set_halign(gtk4::Align::Start);
    greet_box.append(&greet_date);
    let greet_clock = Label::new(None);
    greet_clock.add_css_class("sm-greetclock");
    greet_clock.set_halign(gtk4::Align::Start);
    greet_box.append(&greet_clock);
    let overlay = Overlay::new();
    overlay.set_child(Some(&wp_picture));
    overlay.add_overlay(&shade);
    overlay.add_overlay(&greet_box);
    overlay.set_size_request(292, -1);
    let wp_panel = crate::cc::rounded_clip::RoundedClipWidget::new_with_radius(&overlay, 20.0);
    wp_panel.set_margin_top(16);
    wp_panel.set_margin_bottom(16);
    wp_panel.set_margin_end(16);

    let body = GtkBox::new(Orientation::Horizontal, 0);
    body.add_css_class("sm-body");
    body.set_hexpand(true);
    body.append(&center);
    body.append(&wp_panel);

    // ---------- panel ----------
    let panel = GtkBox::new(Orientation::Horizontal, 0);
    panel.add_css_class("sm-panel");
    panel.set_size_request(1024, 613);
    panel.append(&rail);
    panel.append(&body);

    let clip = crate::cc::rounded_clip::RoundedClipWidget::new_with_radius(&panel, 32.0);
    clip.set_margin_bottom(10);
    clip.set_halign(gtk4::Align::Center);
    let backdrop = GtkBox::new(Orientation::Vertical, 0);
    let backdrop_spacer = GtkBox::new(Orientation::Vertical, 0);
    backdrop_spacer.set_vexpand(true);
    backdrop.append(&backdrop_spacer);
    backdrop.append(&clip);
    window.set_child(Some(&backdrop));
    {
        // A press anywhere outside the card closes the menu.
        let win = window.clone();
        let card = clip.clone();
        let base = backdrop.clone();
        let gesture = gtk4::GestureClick::new();
        gesture.set_button(gtk4::gdk::BUTTON_PRIMARY);
        gesture.connect_pressed(move |_, _, x, y| {
            let inside = card
                .compute_bounds(&base)
                .map(|b| b.contains_point(&gtk4::graphene::Point::new(x as f32, y as f32)))
                .unwrap_or(false);
            if !inside {
                win.set_visible(false);
            }
        });
        backdrop.add_controller(gesture);
    }

    let ui = Rc::new(Ui {
        window: window.clone(),
        state: state.clone(),
        stack,
        recent,
        results,
        results_now: RefCell::new(Vec::new()),
        search: search.clone(),
        greet,
        greet_date,
        greet_clock,
        wp_picture,
        wp_panel,
    });

    // Quick Access rows, two to a line: the XDG user dirs.
    {
        let places: Vec<(&str, &str, PathBuf)> = vec![
            ("user-home-symbolic", "Home", glib::home_dir()),
            (
                "folder-documents-symbolic",
                "Documents",
                special_dir(glib::UserDirectory::Documents, "Documents"),
            ),
            (
                "folder-download-symbolic",
                "Downloads",
                special_dir(glib::UserDirectory::Downloads, "Downloads"),
            ),
            (
                "folder-pictures-symbolic",
                "Pictures",
                special_dir(glib::UserDirectory::Pictures, "Pictures"),
            ),
            (
                "folder-music-symbolic",
                "Music",
                special_dir(glib::UserDirectory::Music, "Music"),
            ),
            (
                "folder-videos-symbolic",
                "Videos",
                special_dir(glib::UserDirectory::Videos, "Videos"),
            ),
        ];
        for (i, (icon, label, path)) in places.iter().enumerate() {
            qa_grid.attach(
                &qa_row(&ui, icon, label, path.clone()),
                (i % 2) as i32,
                (i / 2) as i32,
                1,
                1,
            );
        }
    }

    // ---------- behaviour ----------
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
            if text.trim().is_empty() {
                ui2.stack.set_visible_child_name("home");
            } else {
                rebuild_results(&ui2, &text);
                ui2.stack.set_visible_child_name("results");
            }
        });
    }
    {
        let ui2 = ui.clone();
        search.connect_activate(move |_| {
            let first = ui2.results_now.borrow().first().cloned();
            if let Some(entry) = first {
                launch(&ui2, &entry);
            }
        });
    }
    {
        let ui2 = ui.clone();
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                if !ui2.search.text().is_empty() {
                    ui2.search.set_text("");
                } else {
                    ui2.window.set_visible(false);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
    }
    {
        // The greeting clock stays honest while the menu sits
        // open across a minute change.
        let ui2 = ui.clone();
        glib::timeout_add_seconds_local(20, move || {
            if ui2.window.is_visible() {
                update_greeting(&ui2);
            }
            glib::ControlFlow::Continue
        });
    }

    let refresh_ui = ui.clone();
    let refresh = Rc::new(move || {
        rebuild_recent(&refresh_ui);
        refresh_ui.search.set_text("");
        refresh_ui.stack.set_visible_child_name("home");
        update_greeting(&refresh_ui);
        update_wallpaper(&refresh_ui);
        let entry = refresh_ui.search.clone();
        glib::idle_add_local_once(move || {
            entry.grab_focus();
        });
    });

    StartMenu { window, refresh }
}
