// The start menu: a Windows 7-shaped panel in the shell's own
// family styling, the Control Center's mirror image at the bar's
// left end. Left column: the most-used apps as plain rows, an
// All apps expander that swaps the column for the full
// alphabetical list, and the search box at the bottom. Right
// column: a raised card with the user's head and place links
// (Home, Documents, and friends). No pinned grid, and no power
// or lock actions; those live in the Control Center.
//
// The frequent list is ordered by what the shell itself knows:
// running apps first, then the launch counts the shell records
// in state.json, then alphabetical. It personalises as apps are
// launched through the taskbar, the task menus, and this menu.

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, Entry, Image, Label, Orientation,
    ScrolledWindow, Stack, StackTransitionType,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::{group_key, note_launch, note_search_launch, task_icon, AppEntry, State};

pub struct StartMenu {
    pub window: ApplicationWindow,
    /// Rebuild the frequent list, reset to the main page, clear
    /// the search, and focus the search entry. Called on open.
    pub refresh: Rc<dyn Fn()>,
}

struct Ui {
    window: ApplicationWindow,
    state: Rc<RefCell<State>>,
    stack: Stack,
    frequent: GtkBox,
    results: GtkBox,
    results_now: RefCell<Vec<Rc<AppEntry>>>,
    toggle: Button,
    toggle_label: Label,
    toggle_icon: Image,
    search: Entry,
    page: RefCell<&'static str>,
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

fn frequent_apps(state: &Rc<RefCell<State>>) -> Vec<Rc<AppEntry>> {
    let mut apps = shown_apps(state);
    let (running, counts) = {
        let st = state.borrow();
        (
            st.clients
                .iter()
                .map(|c| group_key(&st.db, &c.class))
                .collect::<HashSet<String>>(),
            st.launch_counts.clone(),
        )
    };
    apps.sort_by(|a, b| {
        let ra = running.contains(&a.id);
        let rb = running.contains(&b.id);
        rb.cmp(&ra)
            .then_with(|| {
                counts
                    .get(&b.id)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&counts.get(&a.id).copied().unwrap_or(0))
            })
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    apps.truncate(7);
    apps
}

fn special_dir(dir: glib::UserDirectory, fallback: &str) -> PathBuf {
    glib::user_special_dir(dir).unwrap_or_else(|| glib::home_dir().join(fallback))
}

fn rebuild_frequent(ui: &Rc<Ui>) {
    clear(&ui.frequent);
    for entry in frequent_apps(&ui.state) {
        ui.frequent.append(&app_row(ui, &entry));
    }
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

fn show_page(ui: &Rc<Ui>, page: &'static str) {
    let current = *ui.page.borrow();
    if current != page {
        ui.stack.set_transition_type(if page == "main" {
            StackTransitionType::SlideRight
        } else {
            StackTransitionType::SlideLeft
        });
        ui.stack.set_visible_child_name(page);
        *ui.page.borrow_mut() = page;
    }
    // The bottom button flips between All apps and Back, and is
    // hidden while search results are showing.
    ui.toggle.set_visible(page != "results");
    if page == "all" {
        ui.toggle_label.set_text("Back");
        ui.toggle_icon
            .set_icon_name(Some("go-previous-symbolic"));
    } else {
        ui.toggle_label.set_text("All apps");
        ui.toggle_icon.set_icon_name(Some("go-next-symbolic"));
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

fn place_row(ui: &Rc<Ui>, label: &str, action: Rc<dyn Fn()>) -> Button {
    let btn = Button::new();
    btn.add_css_class("sm-row");
    btn.set_focusable(false);
    btn.set_size_request(-1, 37);
    let l = Label::new(Some(label));
    l.add_css_class("sm-row-label");
    l.set_halign(gtk4::Align::Start);
    l.set_margin_start(10);
    btn.set_child(Some(&l));
    let window = ui.window.clone();
    btn.connect_clicked(move |_| {
        action();
        window.set_visible(false);
    });
    btn
}

fn open_path(path: PathBuf) {
    let _ = Command::new("xdg-open").arg(path).spawn();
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
    // outside the card closes the menu (the card keeps its
    // bottom-left place inside it).
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Top, true);
    window.set_keyboard_mode(KeyboardMode::OnDemand);

    // ---------- left column ----------
    let stack = Stack::new();
    stack.set_transition_duration(200);
    stack.set_vexpand(true);

    let frequent = GtkBox::new(Orientation::Vertical, 0);
    stack.add_named(&frequent, Some("main"));

    let all_box = GtkBox::new(Orientation::Vertical, 0);
    let all_scroll = ScrolledWindow::new();
    all_scroll.add_css_class("qs-scroll");
    all_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    all_scroll.set_child(Some(&all_box));
    stack.add_named(&all_scroll, Some("all"));

    let results = GtkBox::new(Orientation::Vertical, 0);
    let results_scroll = ScrolledWindow::new();
    results_scroll.add_css_class("qs-scroll");
    results_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    results_scroll.set_child(Some(&results));
    stack.add_named(&results_scroll, Some("results"));

    let toggle = Button::new();
    toggle.add_css_class("sm-row");
    toggle.set_focusable(false);
    toggle.set_size_request(-1, 40);
    let toggle_row = GtkBox::new(Orientation::Horizontal, 10);
    toggle_row.set_margin_start(10);
    toggle_row.set_margin_end(10);
    let grid_img = Image::from_icon_name("view-app-grid-symbolic");
    grid_img.set_pixel_size(18);
    grid_img.add_css_class("qs-ic-muted");
    toggle_row.append(&grid_img);
    let toggle_label = Label::new(Some("All apps"));
    toggle_label.add_css_class("sm-allapps-label");
    toggle_row.append(&toggle_label);
    let toggle_spacer = GtkBox::new(Orientation::Horizontal, 0);
    toggle_spacer.set_hexpand(true);
    toggle_row.append(&toggle_spacer);
    let toggle_icon = Image::from_icon_name("go-next-symbolic");
    toggle_icon.set_pixel_size(16);
    toggle_icon.add_css_class("qs-ic-muted");
    toggle_row.append(&toggle_icon);
    toggle.set_child(Some(&toggle_row));

    let search = Entry::new();
    search.add_css_class("sm-search");
    search.set_placeholder_text(Some("Search apps"));
    search.set_margin_top(10);

    let leftcol = GtkBox::new(Orientation::Vertical, 0);
    leftcol.set_hexpand(true);
    leftcol.set_margin_start(16);
    leftcol.set_margin_top(16);
    leftcol.set_margin_bottom(16);
    leftcol.append(&stack);
    leftcol.append(&toggle);
    leftcol.append(&search);

    // ---------- right card ----------
    let card = GtkBox::new(Orientation::Vertical, 0);
    card.add_css_class("sm-card");
    card.set_size_request(204, -1);
    card.set_margin_end(16);
    card.set_margin_top(16);
    card.set_margin_bottom(16);
    card.set_margin_start(14);

    let userhead = GtkBox::new(Orientation::Horizontal, 10);
    userhead.set_margin_start(10);
    userhead.set_margin_end(10);
    userhead.set_margin_top(12);
    userhead.set_margin_bottom(10);
    let (real_name, initials, face) = user_identity();
    if let Some(texture) = face.and_then(|p| round_face_texture(&p, 68)) {
        let avatar = Image::from_paintable(Some(&texture));
        avatar.set_pixel_size(34);
        avatar.set_valign(gtk4::Align::Center);
        userhead.append(&avatar);
    } else {
        // The avatar is a single label carrying both classes: a
        // box wrapper would inherit the label's expand flags and
        // stretch.
        let avatar = Label::new(Some(&initials));
        avatar.add_css_class("sm-avatar");
        avatar.add_css_class("sm-avatar-label");
        avatar.set_size_request(34, 34);
        avatar.set_valign(gtk4::Align::Center);
        userhead.append(&avatar);
    }
    let username = Label::new(Some(&real_name));
    username.add_css_class("sm-username");
    username.set_valign(gtk4::Align::Center);
    userhead.append(&username);
    card.append(&userhead);

    // ---------- panel ----------
    let panel = GtkBox::new(Orientation::Horizontal, 0);
    panel.add_css_class("sm-panel");
    panel.set_size_request(540, 520);
    panel.append(&leftcol);
    panel.append(&card);

    let clip = crate::cc::rounded_clip::RoundedClipWidget::new_with_radius(&panel, 28.0);
    clip.set_margin_bottom(10);
    // Centred over the bar's middle, where the start button
    // now lives; it used to hug the left end with it.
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
        frequent,
        results,
        results_now: RefCell::new(Vec::new()),
        toggle: toggle.clone(),
        toggle_label,
        toggle_icon,
        search: search.clone(),
        page: RefCell::new("main"),
    });

    // The full alphabetical list is built once; the app set does
    // not change while the shell runs.
    {
        let mut apps = shown_apps(state);
        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        for entry in &apps {
            all_box.append(&app_row(&ui, entry));
        }
    }

    // Places: the XDG user dirs, opened in the file manager.
    let places: Vec<(&str, Rc<dyn Fn()>)> = vec![
        ("Home", Rc::new(move || open_path(glib::home_dir())) as Rc<dyn Fn()>),
        (
            "Documents",
            Rc::new(move || open_path(special_dir(glib::UserDirectory::Documents, "Documents"))),
        ),
        (
            "Downloads",
            Rc::new(move || open_path(special_dir(glib::UserDirectory::Downloads, "Downloads"))),
        ),
        (
            "Pictures",
            Rc::new(move || open_path(special_dir(glib::UserDirectory::Pictures, "Pictures"))),
        ),
        (
            "Music",
            Rc::new(move || open_path(special_dir(glib::UserDirectory::Music, "Music"))),
        ),
        (
            "Videos",
            Rc::new(move || open_path(special_dir(glib::UserDirectory::Videos, "Videos"))),
        ),
        (
            "Settings",
            Rc::new(move || {
                let _ = Command::new("gnome-control-center").spawn();
            }) as Rc<dyn Fn()>,
        ),
    ];
    for (label, action) in places {
        card.append(&place_row(&ui, label, action));
    }
    // Absorb the card's leftover height at the bottom, so the
    // user head and the place rows keep their natural sizes.
    let card_spacer = GtkBox::new(Orientation::Vertical, 0);
    card_spacer.set_vexpand(true);
    card.append(&card_spacer);

    // ---------- behaviour ----------
    {
        let ui2 = ui.clone();
        toggle.connect_clicked(move |_| {
            if *ui2.page.borrow() == "all" {
                show_page(&ui2, "main");
            } else {
                show_page(&ui2, "all");
            }
        });
    }
    {
        let ui2 = ui.clone();
        search.connect_changed(move |entry| {
            let text = entry.text().to_string();
            if text.trim().is_empty() {
                if *ui2.page.borrow() == "results" {
                    show_page(&ui2, "main");
                }
            } else {
                rebuild_results(&ui2, &text);
                show_page(&ui2, "results");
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
                if *ui2.page.borrow() == "results" {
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

    let refresh_ui = ui.clone();
    let refresh = Rc::new(move || {
        rebuild_frequent(&refresh_ui);
        refresh_ui.search.set_text("");
        show_page(&refresh_ui, "main");
        let entry = refresh_ui.search.clone();
        glib::idle_add_local_once(move || {
            entry.grab_focus();
        });
    });

    StartMenu { window, refresh }
}
