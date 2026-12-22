//! The start menu's Clipboard page: the shell's own
//! clipboard history (see src/clipboard), shown as a
//! simple list. Clicking an entry copies it back and
//! closes the menu; the per-row menu pins or deletes.
//! Image entries show a thumbnail decoded at page-open
//! time from the stored file, bounded like every other
//! decode in the shell; text entries show their first
//! line. The list is rebuilt from a snapshot whenever
//! the page is shown, the query changes, or the service
//! reports a change while the page is up — there is no
//! standing model to keep in memory.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Image, Label, Orientation, ScrolledWindow};
use std::cell::RefCell;
use std::rc::Rc;

use crate::clipboard::{self, ClipData, ClipEntry};
use crate::control_center::rounded_clip::RoundedClipWidget;

use super::cover_picture::CoverPicture;

pub struct ClipboardPage {
    pub root: GtkBox,
    list: GtkBox,
    query: RefCell<String>,
    shown: RefCell<Vec<ClipEntry>>,
    on_copy: Rc<dyn Fn()>,
}

fn human_bytes(n: u32) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{} KB", n / 1024)
    } else {
        format!("{n} B")
    }
}

impl ClipboardPage {
    pub fn new(on_copy: Rc<dyn Fn()>) -> Rc<Self> {
        let root = GtkBox::new(Orientation::Vertical, 0);

        let header = GtkBox::new(Orientation::Horizontal, 0);
        header.set_margin_top(20);
        let title = Label::new(Some("Clipboard history"));
        title.add_css_class("sm-h");
        header.append(&title);
        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);
        let clear_btn = Button::new();
        clear_btn.add_css_class("sm-clear");
        clear_btn.set_focusable(false);
        let clear_label = Label::new(Some("Clear all"));
        clear_label.add_css_class("sm-clear-label");
        clear_btn.set_child(Some(&clear_label));
        header.append(&clear_btn);
        root.append(&header);

        let list = GtkBox::new(Orientation::Vertical, 3);
        list.set_margin_top(8);
        let scroll = ScrolledWindow::new();
        scroll.add_css_class("qs-scroll");
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_propagate_natural_width(false);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&list));
        root.append(&scroll);

        let page = Rc::new(Self {
            root,
            list,
            query: RefCell::new(String::new()),
            shown: RefCell::new(Vec::new()),
            on_copy,
        });
        {
            let page2 = page.clone();
            clear_btn.connect_clicked(move |_| {
                clipboard::clear();
                page2.reload();
            });
        }
        page
    }

    pub fn reload(self: &Rc<Self>) {
        self.rebuild();
    }

    pub fn set_query(self: &Rc<Self>, query: &str) {
        *self.query.borrow_mut() = query.trim().to_lowercase();
        self.rebuild();
    }

    /// Enter in the search entry: copy the first visible
    /// entry, like the app results do.
    pub fn open_first(self: &Rc<Self>) {
        if let Some(entry) = self.shown.borrow().first().cloned() {
            self.copy(&entry);
        }
    }

    fn copy(self: &Rc<Self>, entry: &ClipEntry) {
        clipboard::copy_back(entry.id);
        (self.on_copy)();
    }

    fn rebuild(self: &Rc<Self>) {
        let query = self.query.borrow().clone();
        let all = clipboard::snapshot();
        let shown: Vec<ClipEntry> = all
            .into_iter()
            .filter(|e| {
                if query.is_empty() {
                    return true;
                }
                match &e.data {
                    ClipData::Text(text) => text.to_lowercase().contains(&query),
                    ClipData::Image { .. } => "image".contains(&query) || query.contains("image"),
                }
            })
            .collect();
        *self.shown.borrow_mut() = shown.clone();

        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        if shown.is_empty() {
            let empty = Label::new(Some(if query.is_empty() {
                "Nothing copied yet. Text and images you copy will appear here."
            } else {
                "No matches in your clipboard history."
            }));
            empty.add_css_class("sm-recent-sub");
            empty.set_halign(gtk4::Align::Start);
            empty.set_margin_start(10);
            empty.set_margin_top(8);
            empty.set_wrap(true);
            self.list.append(&empty);
            return;
        }
        for entry in &shown {
            self.list.append(&self.row(entry));
        }
    }

    fn row(self: &Rc<Self>, entry: &ClipEntry) -> GtkBox {
        let row = GtkBox::new(Orientation::Horizontal, 10);
        row.add_css_class("sm-cliprow");
        row.set_size_request(-1, 54);

        match &entry.data {
            ClipData::Text(_) => {
                let img = Image::from_icon_name("edit-paste-symbolic");
                img.set_pixel_size(20);
                img.add_css_class("qs-ic-muted");
                img.set_size_request(56, -1);
                img.set_valign(gtk4::Align::Center);
                row.append(&img);
            }
            ClipData::Image { file, .. } => {
                let pic = CoverPicture::new();
                pic.set_fixed_width(56);
                pic.set_size_request(56, 38);
                pic.set_wallpaper(&clipboard::data_dir().join(file));
                let clip = RoundedClipWidget::new_with_radius(&pic, 6.0);
                clip.set_valign(gtk4::Align::Center);
                row.append(&clip);
            }
        }

        let texts = GtkBox::new(Orientation::Vertical, 1);
        texts.set_valign(gtk4::Align::Center);
        texts.set_hexpand(true);
        let name = Label::new(Some(&entry.preview()));
        name.add_css_class("sm-recent-name");
        name.set_halign(gtk4::Align::Start);
        name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        texts.append(&name);
        let when = super::rel_time(entry.ts);
        let detail = match &entry.data {
            ClipData::Text(text) => {
                format!("{when} · {} characters", text.chars().count())
            }
            ClipData::Image { bytes, .. } => format!("{when} · {}", human_bytes(*bytes)),
        };
        let detail = if entry.pinned {
            format!("Pinned · {detail}")
        } else {
            detail
        };
        let sub = Label::new(Some(&detail));
        sub.add_css_class("sm-recent-sub");
        sub.set_halign(gtk4::Align::Start);
        sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        texts.append(&sub);
        row.append(&texts);

        let more = Button::new();
        more.add_css_class("sm-clipmore");
        more.set_size_request(28, 28);
        more.set_valign(gtk4::Align::Center);
        more.set_focusable(false);
        let more_img = Image::from_icon_name("view-more-symbolic");
        more_img.set_pixel_size(16);
        more_img.add_css_class("qs-ic-muted");
        more.set_child(Some(&more_img));
        {
            let page = self.clone();
            let entry = entry.clone();
            more.connect_clicked(move |btn| {
                let id = entry.id;
                let pinned = entry.pinned;
                let p1 = page.clone();
                let p2 = page.clone();
                let p3 = page.clone();
                let e1 = entry.clone();
                let mut items: Vec<(String, Rc<dyn Fn()>)> = vec![
                        (
                            "Copy".to_string(),
                            Rc::new(move || p1.copy(&e1)) as Rc<dyn Fn()>,
                        ),
                        (
                            if pinned { "Unpin" } else { "Pin" }.to_string(),
                            Rc::new(move || {
                                clipboard::set_pinned(id, !pinned);
                                p2.reload();
                            }) as Rc<dyn Fn()>,
                        ),
                        (
                            "Delete".to_string(),
                            Rc::new(move || {
                                clipboard::delete(id);
                                p3.reload();
                            }) as Rc<dyn Fn()>,
                        ),
                ];
                if let Some(device) = crate::hyprconnect::connected_device() {
                    let entry = entry.clone();
                    items.insert(
                        1,
                        (
                            format!("Send clipboard to {}", device.name),
                            Rc::new(move || match &entry.data {
                                ClipData::Text(text) => {
                                    crate::hyprconnect::send_clipboard_with_feedback(
                                        device.clone(),
                                        text.clone(),
                                    );
                                }
                                ClipData::Image { file, .. } => {
                                    crate::hyprconnect::send_file_with_feedback(
                                        device.clone(),
                                        clipboard::data_dir().join(file),
                                    );
                                }
                            }) as Rc<dyn Fn()>,
                        ),
                    );
                }
                crate::control_center::pop_menu(btn, items);
            });
        }
        row.append(&more);

        // The whole row copies on click; the more button
        // claims its own presses, like the Control
        // Center's rows.
        {
            let page = self.clone();
            let entry = entry.clone();
            let click = gtk4::GestureClick::new();
            click.set_button(gtk4::gdk::BUTTON_PRIMARY);
            click.connect_released(move |_, _, _, _| page.copy(&entry));
            row.add_controller(click);
        }
        // Hover lift, the Control Center's pattern.
        {
            let motion = gtk4::EventControllerMotion::new();
            let target = row.clone();
            motion.connect_enter(move |_, _, _| target.add_css_class("hovered"));
            let target = row.clone();
            motion.connect_leave(move |_| target.remove_css_class("hovered"));
            row.add_controller(motion);
        }
        row
    }
}
