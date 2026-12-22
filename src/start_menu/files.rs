//! The start menu's Files page: a small semi file manager,
//! redesigned after a reference mock Sahrul approved on
//! 2026-12-04: a breadcrumb path with a list/grid view
//! toggle, large place cards, and a Name / Type / Modified
//! table whose headers sort. (The mock's right-hand preview
//! pane was explicitly out of scope.)
//!
//! The safety rules from the first version stand unchanged,
//! because they are what keep this from ever repeating the
//! Quickshell launcher's file-mode freeze (a recursive fd
//! index of ~29k paths held in memory and rescored from
//! zero on every keystroke):
//! - One folder level at a time. A folder's entries are
//!   loaded when it is opened and dropped when another one
//!   replaces them. Nothing is indexed recursively and
//!   nothing is kept between folders.
//! - Enumeration stops at MAX_SCAN entries, hidden files
//!   are skipped, and search only ever filters the current
//!   folder's already-loaded entries, debounced, with the
//!   displayed matches capped at MAX_RESULTS.
//! - No thumbnails, ever. Icons come from the icon theme
//!   by content type, resolved once per entry at load time;
//!   row binding does no I/O at all.
//! - Both views are GtkListView / GtkGridView over one
//!   ListStore, so rows are recycled: only the visible
//!   handful exist as widgets, however large the folder is.

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::variant::ToVariant;
use gtk4::prelude::*;
use gtk4::{
    ApplicationWindow, Box as GtkBox, Button, GridView, Image, Label, ListItem,
    ListView, MenuButton, Orientation, PolicyType, ScrolledWindow,
    SignalListItemFactory, SingleSelection, Stack, StackTransitionType,
    StringObject,
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

const MAX_SCAN: usize = 1000;
const MAX_RESULTS: usize = 50;
const DEBOUNCE_MS: u64 = 120;
const TYPE_W: i32 = 104;
const MOD_W: i32 = 122;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    List,
    Grid,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortKey {
    Name,
    Type,
    Modified,
}

struct FileEntry {
    path: PathBuf,
    name: String,
    name_lower: String,
    type_label: String,
    is_dir: bool,
    modified: Option<SystemTime>,
}

/// What row binding needs, precomputed at load so binding a
/// (recycled) row never touches the filesystem.
#[derive(Clone)]
struct RowMeta {
    icon_name: String,
    type_label: String,
    modified_label: String,
}

pub struct FilesPage {
    pub root: GtkBox,
    window: ApplicationWindow,
    clear_search: Rc<dyn Fn()>,
    store: gio::ListStore,
    list_sel: SingleSelection,
    grid_sel: SingleSelection,
    current: RefCell<PathBuf>,
    entries: RefCell<Vec<FileEntry>>,
    meta: Rc<RefCell<HashMap<PathBuf, RowMeta>>>,
    truncated: Cell<bool>,
    query: RefCell<String>,
    query_gen: Cell<u64>,
    view: Cell<ViewMode>,
    sort_key: Cell<SortKey>,
    sort_asc: Cell<bool>,
    crumbs: GtkBox,
    table_card: GtkBox,
    views: Stack,
    list_scroll: ScrolledWindow,
    grid_scroll: ScrolledWindow,
    empty_label: Label,
    places: Vec<(PathBuf, Button)>,
    sort_headers: Vec<(SortKey, Button, Label)>,
    view_list_btn: Button,
    view_grid_btn: Button,
}

fn places() -> Vec<(&'static str, &'static str, PathBuf)> {
    vec![
        ("user-home", "Home", glib::home_dir()),
        (
            "folder-documents",
            "Documents",
            super::special_dir(glib::UserDirectory::Documents, "Documents"),
        ),
        (
            "folder-download",
            "Downloads",
            super::special_dir(glib::UserDirectory::Downloads, "Downloads"),
        ),
        (
            "folder-pictures",
            "Pictures",
            super::special_dir(glib::UserDirectory::Pictures, "Pictures"),
        ),
        (
            "folder-music",
            "Music",
            super::special_dir(glib::UserDirectory::Music, "Music"),
        ),
        (
            "folder-videos",
            "Videos",
            super::special_dir(glib::UserDirectory::Videos, "Videos"),
        ),
    ]
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "Today, 18:26" / "Yesterday, 21:15" / "Dec 1, 2026",
/// the reference mock's Modified formats.
fn modified_label(m: Option<SystemTime>) -> String {
    let Some(m) = m else { return String::new() };
    let Ok(secs) = m.duration_since(SystemTime::UNIX_EPOCH) else {
        return String::new();
    };
    let Ok(dt) = glib::DateTime::from_unix_local(secs.as_secs() as i64) else {
        return String::new();
    };
    let now = glib::DateTime::now_local().expect("local time");
    let hm = format!("{:02}:{:02}", dt.hour(), dt.minute());
    let same_day = |a: &glib::DateTime, b: &glib::DateTime| {
        a.year() == b.year() && a.day_of_year() == b.day_of_year()
    };
    let yesterday = now.add_days(-1);
    if same_day(&dt, &now) {
        format!("Today, {hm}")
    } else if yesterday.map(|y| same_day(&dt, &y)).unwrap_or(false) {
        format!("Yesterday, {hm}")
    } else {
        format!(
            "{} {}, {}",
            MONTHS[(dt.month() - 1) as usize],
            dt.day_of_month(),
            dt.year()
        )
    }
}

/// The type column's text and the theme icon name for one
/// entry, from its content type. Directories are "Folder".
fn type_and_icon(path: &PathBuf, is_dir: bool) -> (String, String) {
    if is_dir {
        return ("Folder".to_string(), "folder".to_string());
    }
    let (ct, _) = gio::content_type_guess(Some(path.as_path()), None::<&[u8]>);
    if ct.is_empty() {
        return ("File".to_string(), "text-x-generic".to_string());
    }
    let ct: &str = &ct;
    let label = {
        let desc = gio::content_type_get_description(&ct);
        if desc.is_empty() {
            match path.extension().and_then(|e| e.to_str()) {
                Some(ext) => format!("{} File", ext.to_uppercase()),
                None => "File".to_string(),
            }
        } else {
            desc.to_string()
        }
    };
    let icon = gio::content_type_get_icon(&ct);
    let icon_name = icon
        .downcast_ref::<gio::ThemedIcon>()
        .and_then(|t| t.names().into_iter().next())
        .map(|n| n.to_string())
        .unwrap_or_else(|| "text-x-generic".to_string());
    (label, icon_name)
}

fn clear_box(box_: &GtkBox) {
    while let Some(child) = box_.first_child() {
        box_.remove(&child);
    }
}

impl FilesPage {
    pub fn new(
        window: ApplicationWindow,
        clear_search: Rc<dyn Fn()>,
        focus_search: Rc<dyn Fn()>,
    ) -> Rc<FilesPage> {
        let store = gio::ListStore::new::<StringObject>();
        let meta: Rc<RefCell<HashMap<PathBuf, RowMeta>>> =
            Rc::new(RefCell::new(HashMap::new()));

        // ----- breadcrumb + view toggle -----
        let crumbs = GtkBox::new(Orientation::Horizontal, 2);
        crumbs.set_halign(gtk4::Align::Start);
        crumbs.set_valign(gtk4::Align::Center);
        crumbs.set_hexpand(true);

        let view_list_btn = Button::new();
        view_list_btn.add_css_class("sm-viewbtn");
        view_list_btn.add_css_class("sm-viewbtn-active");
        view_list_btn.set_focusable(false);
        let vl_img = Image::from_icon_name("view-list-symbolic");
        vl_img.set_pixel_size(15);
        view_list_btn.set_child(Some(&vl_img));
        let view_grid_btn = Button::new();
        view_grid_btn.add_css_class("sm-viewbtn");
        view_grid_btn.set_focusable(false);
        let vg_img = Image::from_icon_name("view-grid-symbolic");
        vg_img.set_pixel_size(15);
        view_grid_btn.set_child(Some(&vg_img));
        let toggle = GtkBox::new(Orientation::Horizontal, 2);
        toggle.add_css_class("sm-viewtoggle");
        toggle.set_valign(gtk4::Align::Center);
        toggle.append(&view_list_btn);
        toggle.append(&view_grid_btn);

        let head_row = GtkBox::new(Orientation::Horizontal, 8);
        head_row.set_margin_top(14);
        head_row.append(&crumbs);
        head_row.append(&toggle);

        // ----- place cards -----
        let cards = GtkBox::new(Orientation::Horizontal, 8);
        // Sahrul wants every place card the same width.
        cards.set_homogeneous(true);
        cards.set_margin_top(12);
        let mut place_buttons: Vec<(PathBuf, Button)> = Vec::new();
        for (icon, label, path) in places() {
            let btn = Button::new();
            btn.add_css_class("sm-placecard");
            btn.set_focusable(false);
            btn.set_hexpand(true);
            let col = GtkBox::new(Orientation::Vertical, 6);
            let img = Image::from_icon_name(icon);
            img.set_pixel_size(26);
            img.set_halign(gtk4::Align::Center);
            col.append(&img);
            let l = Label::new(Some(label));
            l.add_css_class("sm-placecard-label");
            l.set_halign(gtk4::Align::Center);
            col.append(&l);
            btn.set_child(Some(&col));
            btn.set_hexpand(true);
            cards.append(&btn);
            place_buttons.push((path, btn));
        }

        // ----- column headers -----
        let mut sort_headers: Vec<(SortKey, Button, Label)> = Vec::new();
        let header = GtkBox::new(Orientation::Horizontal, 0);
        header.set_margin_bottom(2);
        for (key, title, width) in [
            (SortKey::Name, "Name", -1),
            (SortKey::Type, "Type", TYPE_W),
            (SortKey::Modified, "Modified", MOD_W),
        ] {
            let btn = Button::new();
            btn.add_css_class("sm-colhead");
            btn.set_focusable(false);
            if width > 0 {
                btn.set_width_request(width);
            } else {
                btn.set_hexpand(true);
            }
            let row = GtkBox::new(Orientation::Horizontal, 5);
            if key == SortKey::Name {
                row.set_margin_start(36);
            }
            let title_label = Label::new(Some(title));
            title_label.set_valign(gtk4::Align::Center);
            row.append(&title_label);
            let arrow = Label::new(None);
            arrow.add_css_class("sm-colarrow");
            arrow.set_valign(gtk4::Align::Center);
            row.append(&arrow);
            btn.set_child(Some(&row));
            header.append(&btn);
            sort_headers.push((key, btn, arrow));
        }
        // Space the rows' ••• button occupies, so the
        // Modified header lines up with its column.
        let header_spacer = GtkBox::new(Orientation::Horizontal, 0);
        header_spacer.set_width_request(34);
        header.append(&header_spacer);

        // ----- list view -----
        let list_factory = SignalListItemFactory::new();
        {
            list_factory.connect_setup(move |_, item| {
                let Some(item) = item.downcast_ref::<ListItem>() else {
                    return;
                };
                let row = GtkBox::new(Orientation::Horizontal, 10);
                row.add_css_class("sm-filerow");
                let img = Image::new();
                img.set_pixel_size(20);
                img.set_valign(gtk4::Align::Center);
                row.append(&img);
                let name = Label::new(None);
                name.add_css_class("sm-filename");
                name.set_halign(gtk4::Align::Start);
                name.set_valign(gtk4::Align::Center);
                name.set_hexpand(true);
                name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                row.append(&name);
                let type_label = Label::new(None);
                type_label.add_css_class("sm-filetype");
                type_label.set_halign(gtk4::Align::Start);
                type_label.set_valign(gtk4::Align::Center);
                type_label.set_width_request(TYPE_W);
                type_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                row.append(&type_label);
                let mod_label = Label::new(None);
                mod_label.add_css_class("sm-filemod");
                mod_label.set_halign(gtk4::Align::Start);
                mod_label.set_valign(gtk4::Align::Center);
                mod_label.set_width_request(MOD_W);
                mod_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                row.append(&mod_label);
                let menu_btn = MenuButton::new();
                menu_btn.add_css_class("sm-rowmenu");
                menu_btn.set_icon_name("view-more-horizontal-symbolic");
                menu_btn.set_focusable(false);
                menu_btn.set_valign(gtk4::Align::Center);
                row.append(&menu_btn);
                // A hairline under each row, inset past the
                // icon and short of the right edge: a real
                // widget, so the indents are exact. It is the
                // separator Sahrul asked for, kept at a low
                // alpha so it reads premium, not cheap.
                let sep = GtkBox::new(Orientation::Horizontal, 0);
                sep.add_css_class("sm-filesep");
                let outer = GtkBox::new(Orientation::Vertical, 0);
                outer.append(&row);
                outer.append(&sep);
                item.set_child(Some(&outer));
            });
        }
        {
            let meta = meta.clone();
            list_factory.connect_bind(move |_, item| {
                let Some(item) = item.downcast_ref::<ListItem>() else {
                    return;
                };
                let Some(obj) = item.item() else { return };
                let Some(text) = obj.downcast_ref::<StringObject>() else {
                    return;
                };
                let path = PathBuf::from(text.string().as_str());
                let Some(outer) = item.child() else { return };
                let Some(row) = outer.first_child() else {
                    return;
                };
                let Some(row) = row.downcast_ref::<GtkBox>() else {
                    return;
                };
                let (icon_name, type_text, mod_text) = match meta.borrow().get(&path) {
                    Some(m) => (
                        m.icon_name.clone(),
                        m.type_label.clone(),
                        m.modified_label.clone(),
                    ),
                    None => ("text-x-generic".to_string(), String::new(), String::new()),
                };
                let mut child = row.first_child();
                let mut set_img = |w: Option<gtk4::Widget>| -> Option<gtk4::Widget> {
                    let w = w?;
                    if let Some(img) = w.downcast_ref::<Image>() {
                        img.set_icon_name(Some(&icon_name));
                    }
                    w.next_sibling()
                };
                child = set_img(child);
                if let Some(w) = &child {
                    if let Some(l) = w.downcast_ref::<Label>() {
                        let fallback = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        l.set_text(&fallback);
                    }
                    child = w.next_sibling();
                }
                if let Some(w) = &child {
                    if let Some(l) = w.downcast_ref::<Label>() {
                        l.set_text(&type_text);
                    }
                    child = w.next_sibling();
                }
                if let Some(w) = &child {
                    if let Some(l) = w.downcast_ref::<Label>() {
                        l.set_text(&mod_text);
                    }
                    child = w.next_sibling();
                }
                if let Some(w) = &child {
                    if let Some(mb) = w.downcast_ref::<MenuButton>() {
                        let menu = gio::Menu::new();
                        let target = path.to_string_lossy().into_owned().to_variant();
                        let open_item = gio::MenuItem::new(Some("Open"), None);
                        open_item
                            .set_action_and_target_value(Some("files.open"), Some(&target));
                        menu.append_item(&open_item);
                        let fm_item =
                            gio::MenuItem::new(Some("Open in File Manager"), None);
                        fm_item.set_action_and_target_value(
                            Some("files.reveal"),
                            Some(&target),
                        );
                        menu.append_item(&fm_item);
                        if path.is_file() {
                            if let Some(device) = crate::hyprconnect::connected_device() {
                            let send_item = gio::MenuItem::new(
                                Some(&format!("Send to {}", device.name)),
                                None,
                            );
                            send_item.set_action_and_target_value(
                                Some("files.sendto"),
                                Some(&target),
                            );
                            menu.append_item(&send_item);
                            }
                        }
                        mb.set_menu_model(Some(&menu));
                    }
                }
            });
        }
        let list_sel = SingleSelection::new(Some(store.clone()));
        list_sel.set_autoselect(false);
        list_sel.set_can_unselect(true);
        let list = ListView::new(Some(list_sel.clone()), Some(list_factory));
        list.add_css_class("sm-fileview");
        list.set_vexpand(true);

        let list_scroll = ScrolledWindow::new();
        list_scroll.add_css_class("qs-scroll");
        list_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        list_scroll.set_propagate_natural_width(false);
        list_scroll.set_child(Some(&list));
        list_scroll.set_vexpand(true);

        // ----- grid view -----
        let grid_factory = SignalListItemFactory::new();
        grid_factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<ListItem>() else {
                return;
            };
            let cell = GtkBox::new(Orientation::Vertical, 4);
            cell.add_css_class("sm-gridcell");
            cell.set_width_request(80);
            let img = Image::new();
            img.set_pixel_size(38);
            img.set_halign(gtk4::Align::Center);
            cell.append(&img);
            let name = Label::new(None);
            name.add_css_class("sm-gridname");
            name.set_halign(gtk4::Align::Center);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.set_max_width_chars(12);
            cell.append(&name);
            item.set_child(Some(&cell));
        });
        {
            let meta = meta.clone();
            grid_factory.connect_bind(move |_, item| {
                let Some(item) = item.downcast_ref::<ListItem>() else {
                    return;
                };
                let Some(obj) = item.item() else { return };
                let Some(text) = obj.downcast_ref::<StringObject>() else {
                    return;
                };
                let path = PathBuf::from(text.string().as_str());
                let Some(cell) = item.child() else { return };
                let Some(cell) = cell.downcast_ref::<GtkBox>() else {
                    return;
                };
                let icon_name = meta
                    .borrow()
                    .get(&path)
                    .map(|m| m.icon_name.clone())
                    .unwrap_or_else(|| "text-x-generic".to_string());
                if let Some(w) = cell.first_child() {
                    if let Some(img) = w.downcast_ref::<Image>() {
                        img.set_icon_name(Some(&icon_name));
                    }
                    if let Some(n) = w.next_sibling() {
                        if let Some(l) = n.downcast_ref::<Label>() {
                            let fallback = path
                                .file_name()
                                .map(|x| x.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            l.set_text(&fallback);
                        }
                    }
                }
            });
        }
        let grid_sel = SingleSelection::new(Some(store.clone()));
        grid_sel.set_autoselect(false);
        grid_sel.set_can_unselect(true);
        let grid = GridView::new(Some(grid_sel.clone()), Some(grid_factory));
        grid.add_css_class("sm-gridview");
        grid.set_min_columns(4);
        grid.set_max_columns(6);
        grid.set_vexpand(true);

        let grid_scroll = ScrolledWindow::new();
        grid_scroll.add_css_class("qs-scroll");
        grid_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        grid_scroll.set_propagate_natural_width(false);
        grid_scroll.set_child(Some(&grid));
        grid_scroll.set_vexpand(true);

        let views = Stack::new();
        views.set_transition_type(StackTransitionType::Crossfade);
        views.set_transition_duration(100);
        views.set_vexpand(true);
        views.add_named(&list_scroll, Some("list"));
        views.add_named(&grid_scroll, Some("grid"));

        let empty_label = Label::new(Some("This folder is empty."));
        empty_label.add_css_class("sm-fileempty");
        empty_label.set_valign(gtk4::Align::Center);
        empty_label.set_vexpand(true);
        empty_label.set_visible(false);

        // The table sits on two nested cards, as drawn on
        // Sahrul's annotated reference: an outer raised card
        // carries the column headers, and an inner recessed
        // card behind the rows themselves.
        let table_inner = GtkBox::new(Orientation::Vertical, 0);
        table_inner.add_css_class("sm-filetable-inner");
        table_inner.append(&views);
        let table_card = GtkBox::new(Orientation::Vertical, 0);
        table_card.add_css_class("sm-filetable");
        table_card.set_margin_top(12);
        table_card.append(&header);
        table_card.append(&table_inner);

        let root = GtkBox::new(Orientation::Vertical, 0);
        root.append(&head_row);
        root.append(&cards);
        root.append(&table_card);
        root.append(&empty_label);

        let page = Rc::new(FilesPage {
            root,
            window,
            clear_search,
            store,
            list_sel,
            grid_sel,
            current: RefCell::new(glib::home_dir()),
            entries: RefCell::new(Vec::new()),
            meta,
            truncated: Cell::new(false),
            query: RefCell::new(String::new()),
            query_gen: Cell::new(0),
            view: Cell::new(ViewMode::List),
            sort_key: Cell::new(SortKey::Name),
            sort_asc: Cell::new(true),
            crumbs,
            table_card: table_card.clone(),
            views,
            list_scroll,
            grid_scroll,
            empty_label,
            places: place_buttons,
            sort_headers,
            view_list_btn,
            view_grid_btn,
        });

        // Row actions for the ••• menu, addressed by the
        // entry's path as the action target.
        {
            let group = gio::SimpleActionGroup::new();
            let open = gio::SimpleAction::new("open", Some(glib::VariantTy::STRING));
            {
                let page2 = page.clone();
                open.connect_activate(move |_, target| {
                    if let Some(p) = target.and_then(|v| v.str()) {
                        page2.open_entry(PathBuf::from(p));
                    }
                });
            }
            group.add_action(&open);
            let reveal = gio::SimpleAction::new("reveal", Some(glib::VariantTy::STRING));
            {
                let page2 = page.clone();
                reveal.connect_activate(move |_, target| {
                    if let Some(p) = target.and_then(|v| v.str()) {
                        page2.reveal(PathBuf::from(p));
                    }
                });
            }
            group.add_action(&reveal);
            let sendto =
                gio::SimpleAction::new("sendto", Some(glib::VariantTy::STRING));
            sendto.connect_activate(move |_, target| {
                if let Some(p) = target.and_then(|v| v.str()) {
                    if let Some(device) = crate::hyprconnect::connected_device() {
                        crate::hyprconnect::send_file_with_feedback(
                            device,
                            std::path::PathBuf::from(p),
                        );
                    }
                }
            });
            group.add_action(&sendto);
            page.root.insert_action_group("files", Some(&group));
        }

        {
            let page2 = page.clone();
            list.connect_activate(move |view, position| {
                let Some(model) = view.model() else { return };
                let Some(obj) = model.item(position) else { return };
                let Some(text) = obj.downcast_ref::<StringObject>() else {
                    return;
                };
                page2.open_entry(PathBuf::from(text.string().as_str()));
            });
        }
        {
            let page2 = page.clone();
            grid.connect_activate(move |view, position| {
                let Some(model) = view.model() else { return };
                let Some(obj) = model.item(position) else { return };
                let Some(text) = obj.downcast_ref::<StringObject>() else {
                    return;
                };
                page2.open_entry(PathBuf::from(text.string().as_str()));
            });
        }
        // Clicking a row hands the keyboard back to the
        // search entry, so typing keeps filtering.
        for view_widget in [list.upcast::<gtk4::Widget>(), grid.upcast::<gtk4::Widget>()] {
            let gesture = gtk4::GestureClick::new();
            gesture.set_button(gtk4::gdk::BUTTON_PRIMARY);
            gesture.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let focus = focus_search.clone();
            gesture.connect_pressed(move |_, _, _, _| focus());
            view_widget.add_controller(gesture);
        }
        for (path, btn) in &page.places {
            let page2 = page.clone();
            let target = path.clone();
            btn.connect_clicked(move |_| page2.navigate(target.clone()));
        }
        for (key, btn, _) in &page.sort_headers {
            let page2 = page.clone();
            let key = *key;
            btn.connect_clicked(move |_| page2.toggle_sort(key));
        }
        {
            let page2 = page.clone();
            page.view_list_btn
                .connect_clicked(move |_| page2.set_view(ViewMode::List));
        }
        {
            let page2 = page.clone();
            page.view_grid_btn
                .connect_clicked(move |_| page2.set_view(ViewMode::Grid));
        }

        page
    }

    /// Re-read the current folder (the page was switched to,
    /// or the menu wants the listing fresh).
    pub fn reload(self: &Rc<Self>) {
        self.load_current();
    }

    /// The shared search entry changed while this page is
    /// showing. Debounced: only the last query in a burst of
    /// keystrokes is ever applied, and applying it only ever
    /// filters the current folder's loaded entries.
    pub fn set_query(self: &Rc<Self>, query: &str) {
        *self.query.borrow_mut() = query.trim().to_string();
        let generation = self.query_gen.get() + 1;
        self.query_gen.set(generation);
        let page = self.clone();
        glib::timeout_add_local_once(
            std::time::Duration::from_millis(DEBOUNCE_MS),
            move || {
                if page.query_gen.get() == generation {
                    page.refill();
                }
            },
        );
    }

    /// Enter pressed in the search entry: open the selected
    /// entry, or the first one when nothing is selected.
    pub fn open_first(self: &Rc<Self>) {
        let sel = match self.view.get() {
            ViewMode::List => &self.list_sel,
            ViewMode::Grid => &self.grid_sel,
        };
        let position = sel.selected();
        if position != gtk4::INVALID_LIST_POSITION {
            if let Some(obj) = self.store.item(position) {
                if let Some(text) = obj.downcast_ref::<StringObject>() {
                    self.open_entry(PathBuf::from(text.string().as_str()));
                    return;
                }
            }
        }
        if let Some(obj) = self.store.item(0) {
            if let Some(text) = obj.downcast_ref::<StringObject>() {
                self.open_entry(PathBuf::from(text.string().as_str()));
            }
        }
    }

    fn set_view(&self, mode: ViewMode) {
        self.view.set(mode);
        self.views.set_visible_child_name(match mode {
            ViewMode::List => "list",
            ViewMode::Grid => "grid",
        });
        if mode == ViewMode::List {
            self.view_list_btn.add_css_class("sm-viewbtn-active");
            self.view_grid_btn.remove_css_class("sm-viewbtn-active");
        } else {
            self.view_grid_btn.add_css_class("sm-viewbtn-active");
            self.view_list_btn.remove_css_class("sm-viewbtn-active");
        }
    }

    fn toggle_sort(&self, key: SortKey) {
        if self.sort_key.get() == key {
            self.sort_asc.set(!self.sort_asc.get());
        } else {
            self.sort_key.set(key);
            // Newest first is the useful default for Modified;
            // the text columns start ascending.
            self.sort_asc.set(key != SortKey::Modified);
        }
        self.refresh_sort_header();
        self.refill();
    }

    fn refresh_sort_header(&self) {
        for (key, btn, arrow) in &self.sort_headers {
            if *key == self.sort_key.get() {
                btn.add_css_class("sm-colhead-active");
                arrow.set_text(if self.sort_asc.get() { "↑" } else { "↓" });
            } else {
                btn.remove_css_class("sm-colhead-active");
                arrow.set_text("");
            }
        }
    }

    fn navigate(self: &Rc<Self>, path: PathBuf) {
        *self.current.borrow_mut() = path;
        // A fresh folder starts unfiltered; clearing the
        // shared entry afterwards keeps the two in sync (its
        // change handler calls set_query(""), a no-op refill
        // by then).
        *self.query.borrow_mut() = String::new();
        self.query_gen.set(self.query_gen.get() + 1);
        self.load_current();
        (self.clear_search)();
    }

    fn open_entry(self: &Rc<Self>, path: PathBuf) {
        let is_dir = self
            .entries
            .borrow()
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.is_dir)
            .unwrap_or_else(|| path.is_dir());
        if is_dir {
            self.navigate(path);
        } else {
            super::open_path(path);
            self.window.set_visible(false);
        }
    }

    /// Open the entry (or, for a file, its containing
    /// folder) in the system file manager.
    fn reveal(&self, path: PathBuf) {
        if path.is_dir() {
            super::open_path(path);
        } else if let Some(parent) = path.parent() {
            super::open_path(parent.to_path_buf());
        }
        self.window.set_visible(false);
    }

    fn load_current(self: &Rc<Self>) {
        let dir = self.current.borrow().clone();
        let mut entries: Vec<FileEntry> = Vec::new();
        let mut meta = HashMap::new();
        let mut truncated = false;
        if let Ok(read) = std::fs::read_dir(&dir) {
            for item in read {
                if entries.len() >= MAX_SCAN {
                    truncated = true;
                    break;
                }
                let Ok(item) = item else { continue };
                let name = item.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let path = item.path();
                let md = item.metadata().ok();
                let is_dir = md.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let modified = md.and_then(|m| m.modified().ok());
                let (type_label, icon_name) = type_and_icon(&path, is_dir);
                meta.insert(
                    path.clone(),
                    RowMeta {
                        icon_name,
                        type_label: type_label.clone(),
                        modified_label: modified_label(modified),
                    },
                );
                entries.push(FileEntry {
                    name_lower: name.to_lowercase(),
                    path,
                    name,
                    type_label,
                    is_dir,
                    modified,
                });
            }
        }
        self.truncated.set(truncated);
        *self.entries.borrow_mut() = entries;
        *self.meta.borrow_mut() = meta;

        self.rebuild_crumbs();
        self.refresh_sort_header();

        // Highlight the place this folder belongs to (the
        // longest matching place wins).
        let mut best: Option<usize> = None;
        let mut best_len = 0usize;
        for (i, (place, _)) in self.places.iter().enumerate() {
            if dir.starts_with(place) && place.as_os_str().len() >= best_len {
                best = Some(i);
                best_len = place.as_os_str().len();
            }
        }
        for (i, (_, btn)) in self.places.iter().enumerate() {
            if Some(i) == best {
                btn.add_css_class("sm-placecard-active");
            } else {
                btn.remove_css_class("sm-placecard-active");
            }
        }

        self.list_scroll.vadjustment().set_value(0.0);
        self.grid_scroll.vadjustment().set_value(0.0);
        self.refill();
    }

    fn rebuild_crumbs(self: &Rc<Self>) {
        clear_box(&self.crumbs);
        let dir = self.current.borrow().clone();
        let home = glib::home_dir();
        // (label, target, is the home segment)
        let mut segments: Vec<(String, PathBuf, bool)> = Vec::new();
        if let Ok(rest) = dir.strip_prefix(&home) {
            segments.push(("Home".to_string(), home.clone(), true));
            let mut acc = home.clone();
            for part in rest.components() {
                acc.push(part.as_os_str());
                segments.push((
                    part.as_os_str().to_string_lossy().into_owned(),
                    acc.clone(),
                    false,
                ));
            }
        } else {
            segments.push(("/".to_string(), PathBuf::from("/"), false));
            let mut acc = PathBuf::from("/");
            for part in dir.components() {
                if let std::path::Component::Normal(os) = part {
                    acc.push(os);
                    segments.push((os.to_string_lossy().into_owned(), acc.clone(), false));
                }
            }
        }
        let last = segments.len().saturating_sub(1);
        for (i, (label, target, is_home)) in segments.into_iter().enumerate() {
            if i > 0 {
                let sep = Label::new(Some("›"));
                sep.add_css_class("sm-crumbsep");
                sep.set_valign(gtk4::Align::Center);
                self.crumbs.append(&sep);
            }
            let btn = Button::new();
            btn.add_css_class("sm-crumb");
            if i == last {
                btn.add_css_class("sm-crumb-current");
            }
            btn.set_focusable(false);
            if is_home {
                let row = GtkBox::new(Orientation::Horizontal, 5);
                let img = Image::from_icon_name("user-home-symbolic");
                img.set_pixel_size(13);
                img.set_valign(gtk4::Align::Center);
                row.append(&img);
                let l = Label::new(Some(&label));
                l.set_valign(gtk4::Align::Center);
                row.append(&l);
                btn.set_child(Some(&row));
            } else {
                btn.set_label(&label);
            }
            let page = self.clone();
            btn.connect_clicked(move |_| page.navigate(target.clone()));
            self.crumbs.append(&btn);
        }
    }

    fn refill(&self) {
        let query = self.query.borrow().clone();
        let entries = self.entries.borrow();
        let mut shown: Vec<&FileEntry> = Vec::new();
        if query.is_empty() {
            shown = entries.iter().collect();
        } else {
            let mut scored: Vec<(i32, &FileEntry)> = entries
                .iter()
                .filter_map(|e| {
                    crate::search::fuzzy_score(&query, &e.name).map(|(s, _)| (s, e))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
            scored.truncate(MAX_RESULTS);
            shown = scored.into_iter().map(|(_, e)| e).collect();
        }
        if query.is_empty() {
            let key = self.sort_key.get();
            let asc = self.sort_asc.get();
            shown.sort_by(|a, b| {
                match (a.is_dir, b.is_dir) {
                    (true, false) => return Ordering::Less,
                    (false, true) => return Ordering::Greater,
                    _ => {}
                }
                let ord = match key {
                    SortKey::Name => a.name_lower.cmp(&b.name_lower),
                    SortKey::Type => a
                        .type_label
                        .cmp(&b.type_label)
                        .then_with(|| a.name_lower.cmp(&b.name_lower)),
                    SortKey::Modified => a
                        .modified
                        .cmp(&b.modified)
                        .then_with(|| a.name_lower.cmp(&b.name_lower)),
                };
                if asc {
                    ord
                } else {
                    ord.reverse()
                }
            });
        }
        self.store.remove_all();
        for entry in &shown {
            self.store
                .append(&StringObject::new(entry.path.to_string_lossy().as_ref()));
        }
        let empty = shown.is_empty();
        self.empty_label.set_text(if query.is_empty() {
            "This folder is empty."
        } else {
            "No files match your search."
        });
        self.empty_label.set_visible(empty);
        self.table_card.set_visible(!empty);
    }
}
