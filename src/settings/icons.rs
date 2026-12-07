//! The Icons settings page: an icon pack picker for
//! app icons only, plus the accent tint switch.
//! Picking a pack sets the GTK icon theme for this
//! process at once, so the bar's task icons re-render
//! from the new pack with no restart, and persists
//! the choice the way the rest of the desktop reads
//! it: the gsettings key and both GTK settings.ini
//! files. The tint switch blends app icons toward
//! the theme's accent colour wherever the shell
//! renders them itself. The shell's own bundled SVG
//! glyphs are not affected by this page.

use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, DropDown, Image, Label, ListItem, Orientation,
    SignalListItemFactory, StringList, StringObject, Switch,
};
use std::path::PathBuf;
use std::rc::Rc;

struct Pack {
    id: String,
    name: String,
    dirs: Vec<String>,
    root: PathBuf,
}

fn section_label(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("set-section");
    l.set_halign(gtk4::Align::Start);
    l
}

fn card() -> GtkBox {
    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.add_css_class("set-card");
    let inner = GtkBox::new(Orientation::Vertical, 10);
    inner.set_margin_start(14);
    inner.set_margin_end(14);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    outer.append(&inner);
    outer
}

fn card_inner(outer: &GtkBox) -> GtkBox {
    outer
        .first_child()
        .and_then(|c| c.downcast::<GtkBox>().ok())
        .expect("card inner")
}

fn state_file() -> PathBuf {
    gtk4::glib::home_dir().join(".config/jml-shell/state.json")
}

fn get_bool(key: &str, default: bool) -> bool {
    std::fs::read_to_string(state_file())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get(key).and_then(|x| x.as_bool()))
        .unwrap_or(default)
}

fn write_key(key: &str, value: serde_json::Value) {
    let path = state_file();
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    root[key] = value;
    if let Ok(text) = serde_json::to_string_pretty(&root) {
        let _ = std::fs::write(&path, text);
    }
}

/// One settings row: a label on the left, a switch
/// on the right, the switch firing on every flip.
fn switch_row(
    title: &str,
    initial: bool,
    on_change: Rc<dyn Fn(bool)>,
) -> (GtkBox, Switch) {
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let label = Label::new(Some(title));
    label.set_halign(gtk4::Align::Start);
    label.set_valign(gtk4::Align::Center);
    label.set_hexpand(true);
    row.append(&label);
    let sw = Switch::new();
    sw.set_active(initial);
    sw.set_valign(gtk4::Align::Center);
    sw.connect_state_set(move |_, state| {
        on_change(state);
        gtk4::glib::Propagation::Proceed
    });
    row.append(&sw);
    (row, sw)
}

/// Read one installed theme: its index.theme must
/// carry an [Icon Theme] section with a name and an
/// icon directory list, which is what separates an
/// icon pack from a cursor theme sharing the folder.
fn parse_pack(dir: &PathBuf, id: &str) -> Option<Pack> {
    let text = std::fs::read_to_string(dir.join("index.theme")).ok()?;
    let mut name = None;
    let mut dirs: Vec<String> = Vec::new();
    let mut in_theme = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_theme = line == "[Icon Theme]";
            continue;
        }
        if !in_theme {
            continue;
        }
        if let Some(v) = line.strip_prefix("Name=") {
            name = Some(v.trim().to_string());
        }
        if let Some(v) = line.strip_prefix("Directories=") {
            dirs = v
                .split(',')
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty())
                .collect();
        }
    }
    Some(Pack {
        id: id.to_string(),
        name: name?,
        dirs,
        root: dir.clone(),
    })
}

/// Every installed pack, user folders first so a
/// personal copy wins over the system one of the
/// same name.
fn list_packs() -> Vec<Pack> {
    let home = gtk4::glib::home_dir();
    let roots = [
        home.join(".local/share/icons"),
        home.join(".icons"),
        PathBuf::from("/usr/share/icons"),
    ];
    let mut packs: Vec<Pack> = Vec::new();
    for root in &roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(id) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if id == "default" || packs.iter().any(|p| p.id == id) {
                continue;
            }
            if let Some(pack) = parse_pack(&path, id) {
                if !pack.dirs.is_empty() {
                    packs.push(pack);
                }
            }
        }
    }
    packs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    packs
}

/// One sample icon out of the pack's own files, the
/// largest rendering available, so the page can show
/// the pack's style before it is applied.
fn preview_texture(pack: &Pack, icon: &str) -> Option<gtk4::gdk::Texture> {
    let mut best: Option<(i32, PathBuf)> = None;
    for d in &pack.dirs {
        let score = if d.starts_with("scalable") {
            4096
        } else {
            d.split('x')
                .next()
                .and_then(|n| n.parse::<i32>().ok())
                .unwrap_or(0)
        };
        for ext in ["svg", "png"] {
            let f = pack.root.join(d).join(format!("{icon}.{ext}"));
            if f.exists() && best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, f));
            }
        }
    }
    let (_, file) = best?;
    let pixbuf = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&file, 24, 24, true).ok()?;
    Some(gtk4::gdk::Texture::for_pixbuf(&pixbuf))
}

pub(crate) fn current_pack() -> String {
    crate::cmd_out(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "icon-theme"],
    )
    .map(|s| s.trim().trim_matches('\'').to_string())
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "Adwaita".to_string())
}

fn write_ini_theme(file: &std::path::Path, id: &str) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    let mut done = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("gtk-icon-theme-name=") {
                done = true;
                format!("gtk-icon-theme-name={id}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if !done {
        match out.iter().position(|l| l.trim() == "[Settings]") {
            Some(pos) => out.insert(pos + 1, format!("gtk-icon-theme-name={id}")),
            None => return,
        }
    }
    let _ = std::fs::write(file, out.join("\n") + "\n");
}

/// The pack list as (id, display name) pairs,
/// for the Quick Settings summary row.
pub(crate) fn pack_choices() -> Vec<(String, String)> {
    list_packs()
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect()
}

/// Switch the pack: this process first, so the
/// shell's own app icons move at once, then the
/// persistent stores the rest of the desktop reads.
pub(crate) fn apply_pack(id: &str) {
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_icon_theme_name(Some(id));
    }
    crate::cmd_spawn(
        "gsettings",
        &["set", "org.gnome.desktop.interface", "icon-theme", id],
    );
    let config = gtk4::glib::home_dir().join(".config");
    write_ini_theme(&config.join("gtk-4.0/settings.ini"), id);
    write_ini_theme(&config.join("gtk-3.0/settings.ini"), id);
    crate::bar::refresh_app_icons();
}

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    // The pack picker: one dropdown, its check mark
    // on the active pack inside the list, and the
    // chosen pack's sample icons beside it.
    let packs = Rc::new(list_packs());
    let current = current_pack();
    let selected = packs.iter().position(|p| p.id == current).unwrap_or(0);

    let pack_card = card();
    let inner = card_inner(&pack_card);
    inner.append(&section_label("Icon Pack"));
    let row = GtkBox::new(Orientation::Horizontal, 12);
    let lab = Label::new(Some("Pack"));
    lab.set_halign(gtk4::Align::Start);
    lab.set_valign(gtk4::Align::Center);
    row.append(&lab);
    let previews = GtkBox::new(Orientation::Horizontal, 8);
    previews.set_hexpand(true);
    previews.set_halign(gtk4::Align::End);
    previews.set_valign(gtk4::Align::Center);
    let mut preview_imgs: Vec<Image> = Vec::new();
    for _ in 0..3 {
        let img = Image::new();
        img.set_pixel_size(24);
        previews.append(&img);
        preview_imgs.push(img);
    }
    row.append(&previews);
    let names: Vec<&str> = packs.iter().map(|p| p.name.as_str()).collect();
    let dd = DropDown::new(
        Some(StringList::new(&names)),
        Option::<gtk4::Expression>::None,
    );
    dd.add_css_class("set-dropdown");
    dd.set_selected(selected as u32);
    // The popup's rows carry a check on the active
    // pack: the stock dropdown list draws none, so
    // the rows come from a small factory of our own.
    // Binds run again every time the popup opens, so
    // the check always lands on the current pack.
    let factory = SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<ListItem>().expect("list item");
        let row = GtkBox::new(Orientation::Horizontal, 8);
        let check = Label::new(Some("\u{2713}"));
        check.set_width_chars(2);
        let name = Label::new(None);
        name.set_halign(gtk4::Align::Start);
        row.append(&check);
        row.append(&name);
        item.set_child(Some(&row));
    });
    {
        let dd_ref = dd.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<ListItem>().expect("list item");
            let (Some(obj), Some(row)) = (item.item(), item.child()) else {
                return;
            };
            let Some(text) = obj.downcast_ref::<StringObject>().map(|o| o.string())
            else {
                return;
            };
            let Some(row) = row.downcast_ref::<GtkBox>() else {
                return;
            };
            let active = dd_ref
                .selected_item()
                .and_then(|o| o.downcast::<StringObject>().ok())
                .map(|o| o.string() == text)
                .unwrap_or(false);
            let mut child = row.first_child();
            if let Some(c) = child.take() {
                if let Some(l) = c.downcast_ref::<Label>() {
                    l.set_opacity(if active { 1.0 } else { 0.0 });
                }
                child = c.next_sibling();
            }
            if let Some(c) = child {
                if let Some(l) = c.downcast_ref::<Label>() {
                    l.set_text(&text);
                }
            }
        });
    }
    dd.set_list_factory(Some(&factory));
    row.append(&dd);
    inner.append(&row);
    page.append(&pack_card);

    let refresh_previews = {
        let packs = packs.clone();
        let imgs = preview_imgs.clone();
        Rc::new(move |idx: usize| {
            let Some(pack) = packs.get(idx) else {
                return;
            };
            for (img, icon) in imgs
                .iter()
                .zip(["folder", "firefox", "utilities-terminal"])
            {
                img.set_paintable(preview_texture(pack, icon).as_ref());
            }
        })
    };
    refresh_previews(selected);
    {
        let packs = packs.clone();
        let refresh = refresh_previews.clone();
        dd.connect_selected_notify(move |d| {
            let idx = d.selected() as usize;
            if let Some(pack) = packs.get(idx) {
                apply_pack(&pack.id);
            }
            refresh(idx);
        });
    }

    // The accent tint for app icons.
    let tint_card = card();
    let tint_inner = card_inner(&tint_card);
    tint_inner.append(&section_label("Icon Tint"));
    let (tint_row, _) = switch_row(
        "Accent tint",
        get_bool("icons_tint_accent", false),
        Rc::new(|on| {
            write_key("icons_tint_accent", serde_json::json!(on));
            crate::bar::refresh_app_icons();
        }),
    );
    tint_inner.append(&tint_row);
    let note = Label::new(Some(
        "App icons in the bar, the start menu and the overview take on the theme's accent colour.",
    ));
    note.add_css_class("set-card-sub");
    note.set_halign(gtk4::Align::Start);
    note.set_wrap(true);
    tint_inner.append(&note);
    page.append(&tint_card);
    page
}
