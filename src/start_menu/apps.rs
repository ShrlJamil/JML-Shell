//! The start menu's Apps page: every shown application,
//! grouped by the categories its own desktop file declares
//! (the freedesktop taxonomy), one stacked section per group
//! with an icon grid — the layout Sahrul picked on
//! 2026-12-04 after comparing it against a category rail
//! and an alphabetical list with filter chips. An app lands
//! in exactly one group: the first group in GROUPS whose
//! category set intersects the app's, so multi-category
//! entries (VS Code declares Development, Utility and
//! TextEditor at once) never appear twice.
//!
//! No new scanning happens here: the entries come from the
//! shell's existing app index, categories and all, and the
//! sections are rebuilt from memory each time the page
//! opens, so installs and removals show up without a shell
//! restart and nothing is held between opens but widgets.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, Button, FlowBox, Image, Label, Orientation, ScrolledWindow,
};

use crate::apps::AppEntry;

/// Group name -> the freedesktop categories that belong to
/// it, in priority order: the first group an app matches is
/// its home. TextEditor sits in Utilities on purpose, so a
/// plain editor lands there while VS Code still reaches
/// Development through its Development and IDE categories.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "Development",
        &[
            "Development",
            "IDE",
            "Debugger",
            "Profiling",
            "RevisionControl",
            "ProjectManagement",
            "GUIDesigner",
            "Building",
            "Translation",
        ],
    ),
    (
        "Office",
        &[
            "Office",
            "WordProcessor",
            "Spreadsheet",
            "Presentation",
            "Finance",
            "Dictionary",
            "Chart",
            "FlowChart",
            "Calendar",
            "ContactManagement",
        ],
    ),
    (
        "Graphics",
        &[
            "Graphics",
            "Photography",
            "VectorGraphics",
            "RasterGraphics",
            "3DGraphics",
            "Scanning",
            "Publishing",
            "Viewer",
        ],
    ),
    (
        "Multimedia",
        &[
            "AudioVideo",
            "Audio",
            "Video",
            "Player",
            "Recorder",
            "Music",
            "Midi",
            "Mixer",
            "Sequencer",
            "Tuner",
            "TV",
        ],
    ),
    (
        "Games",
        &[
            "Game",
            "ActionGame",
            "AdventureGame",
            "ArcadeGame",
            "BoardGame",
            "BlocksGame",
            "CardGame",
            "KidsGame",
            "LogicGame",
            "RolePlaying",
            "Simulation",
            "SportsGame",
            "StrategyGame",
        ],
    ),
    (
        "Internet",
        &[
            "Network",
            "Email",
            "Chat",
            "InstantMessaging",
            "FileTransfer",
            "WebBrowser",
            "News",
            "RemoteAccess",
            "Telephony",
            "P2P",
            "IRCClient",
        ],
    ),
    (
        "System",
        &[
            "System",
            "Settings",
            "HardwareSettings",
            "DesktopSettings",
            "Monitor",
            "Security",
            "TerminalEmulator",
            "Emulator",
            "Accessibility",
        ],
    ),
    (
        "Utilities",
        &[
            "Utility",
            "TextEditor",
            "Calculator",
            "Clock",
            "Archiving",
            "Compression",
            "FileManager",
            "FileTools",
        ],
    ),
];

fn group_of(entry: &AppEntry) -> &'static str {
    for (name, cats) in GROUPS {
        if entry.categories.iter().any(|c| cats.contains(&c.as_str())) {
            return name;
        }
    }
    "Others"
}

pub struct AppsPage {
    pub root: ScrolledWindow,
    content: GtkBox,
}

impl AppsPage {
    pub fn new() -> Rc<Self> {
        let content = GtkBox::new(Orientation::Vertical, 0);
        content.set_margin_bottom(6);
        let root = ScrolledWindow::new();
        root.add_css_class("qs-scroll");
        root.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        root.set_child(Some(&content));
        Rc::new(Self { root, content })
    }

    /// Rebuild the sections from the current app index.
    pub fn reload(&self, apps: &[Rc<AppEntry>], on_launch: &Rc<dyn Fn(Rc<AppEntry>)>) {
        while let Some(child) = self.content.first_child() {
            self.content.remove(&child);
        }
        let mut by_group: Vec<(&'static str, Vec<Rc<AppEntry>>)> =
            GROUPS.iter().map(|(n, _)| (*n, Vec::new())).collect();
        by_group.push(("Others", Vec::new()));
        for e in apps {
            let g = group_of(e);
            if let Some(slot) = by_group.iter_mut().find(|(n, _)| *n == g) {
                slot.1.push(e.clone());
            }
        }
        let mut first = true;
        for (name, mut entries) in by_group {
            if entries.is_empty() {
                continue;
            }
            entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            let head = GtkBox::new(Orientation::Horizontal, 8);
            head.set_margin_top(if first { 14 } else { 22 });
            first = false;
            let title = Label::new(Some(name));
            title.add_css_class("sm-h");
            head.append(&title);
            let count = Label::new(Some(&entries.len().to_string()));
            count.add_css_class("sm-appcount");
            count.set_valign(gtk4::Align::Center);
            head.append(&count);
            self.content.append(&head);

            let flow = FlowBox::new();
            flow.set_selection_mode(gtk4::SelectionMode::None);
            flow.set_homogeneous(true);
            flow.set_max_children_per_line(5);
            flow.set_min_children_per_line(5);
            flow.set_column_spacing(6);
            flow.set_row_spacing(6);
            flow.set_margin_top(10);
            for entry in &entries {
                flow.insert(&tile(entry, on_launch), -1);
            }
            self.content.append(&flow);
        }
    }
}

fn tile(entry: &Rc<AppEntry>, on_launch: &Rc<dyn Fn(Rc<AppEntry>)>) -> Button {
    let btn = Button::new();
    btn.add_css_class("sm-apptile");
    btn.set_focusable(false);
    btn.set_tooltip_text(Some(&entry.name));
    let vbox = GtkBox::new(Orientation::Vertical, 6);
    let img = Image::from_gicon(&entry.icon);
    img.set_pixel_size(36);
    vbox.append(&img);
    let label = Label::new(Some(&entry.name));
    label.add_css_class("sm-apptile-label");
    label.set_wrap(true);
    label.set_lines(2);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_justify(gtk4::Justification::Center);
    label.set_max_width_chars(11);
    vbox.append(&label);
    btn.set_child(Some(&vbox));
    let cb = on_launch.clone();
    let e = entry.clone();
    btn.connect_clicked(move |_| cb(e.clone()));
    btn
}
