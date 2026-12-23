//! The Connected device page: HyprConnect inside Settings.
//! Three states, read from the daemon's control socket
//! while the page is open — not installed (install here,
//! with progress), installed and running (pair a phone),
//! and connected (the phone, Ring, Unpair). The full
//! feature set stays in the HyprConnect app; this page is
//! the light front door, laid out in the About page's card
//! family.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Image, Label, Orientation, ProgressBar};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::hyprconnect::{self, Device};

struct Page {
    content: GtkBox,
    installing: Cell<bool>,
    signature: RefCell<String>,
}

fn heading(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("set-section");
    l.set_halign(gtk4::Align::Start);
    l
}

fn body(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("set-row-label");
    l.set_halign(gtk4::Align::Start);
    l.set_wrap(true);
    l
}

fn action_button(label: &str) -> Button {
    let btn = Button::with_label(label);
    btn.add_css_class("set-action");
    btn.set_halign(gtk4::Align::Start);
    btn
}

fn primary_button(label: &str) -> Button {
    let btn = Button::with_label(label);
    btn.add_css_class("set-primary");
    btn.set_halign(gtk4::Align::Start);
    btn
}

/// A card in the About family: raised surface, 16px
/// radius, inner margins.
fn card() -> (GtkBox, GtkBox) {
    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.add_css_class("set-card");
    outer.set_valign(gtk4::Align::Start);
    let inner = GtkBox::new(Orientation::Vertical, 10);
    inner.set_margin_start(18);
    inner.set_margin_end(18);
    inner.set_margin_top(16);
    inner.set_margin_bottom(16);
    outer.append(&inner);
    (outer, inner)
}

/// The hero row every state shares: a round icon well, a
/// title, and a quiet subtitle, with an optional status
/// dot riding the title.
fn hero(icon: &str, title: &str, subtitle: &str, connected: bool) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 14);
    let well = GtkBox::new(Orientation::Vertical, 0);
    well.add_css_class("set-hero-well");
    well.set_size_request(52, 52);
    well.set_valign(gtk4::Align::Center);
    let img = super::glyph_icon(icon, "phone-symbolic", 26, false);
    img.set_halign(gtk4::Align::Center);
    img.set_valign(gtk4::Align::Center);
    img.set_vexpand(true);
    well.append(&img);
    row.append(&well);

    let texts = GtkBox::new(Orientation::Vertical, 2);
    texts.set_valign(gtk4::Align::Center);
    texts.set_hexpand(true);
    let title_row = GtkBox::new(Orientation::Horizontal, 8);
    let name = Label::new(Some(title));
    name.add_css_class("set-hero-title");
    name.set_halign(gtk4::Align::Start);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title_row.append(&name);
    if connected {
        let dot = GtkBox::new(Orientation::Horizontal, 0);
        dot.add_css_class("set-status-dot");
        dot.set_size_request(9, 9);
        dot.set_valign(gtk4::Align::Center);
        title_row.append(&dot);
    }
    texts.append(&title_row);
    let sub = Label::new(Some(subtitle));
    sub.add_css_class("set-card-sub");
    sub.set_halign(gtk4::Align::Start);
    sub.set_wrap(true);
    texts.append(&sub);
    row.append(&texts);
    row
}

impl Page {
    fn clear(&self) {
        while let Some(child) = self.content.first_child() {
            self.content.remove(&child);
        }
    }

    fn refresh(self: &Rc<Self>) {
        if self.installing.get() {
            return;
        }
        let devices = hyprconnect::devices();
        let signature = match &devices {
            None => {
                if hyprconnect::installed() {
                    "installed-stopped".to_string()
                } else {
                    "not-installed".to_string()
                }
            }
            Some(list) => list
                .iter()
                .map(|d| {
                    format!(
                        "{}:{}:{}:{}:{}:{}:{:?}",
                        d.id, d.connected, d.paired, d.available, d.pending_in,
                        d.pending_out, d.battery
                    )
                })
                .collect::<Vec<_>>()
                .join("|"),
        };
        if *self.signature.borrow() == signature {
            return;
        }
        *self.signature.borrow_mut() = signature;
        self.clear();
        match devices {
            None if !hyprconnect::installed() => self.show_install(),
            None => self.show_stopped(),
            Some(list) => self.show_devices(&list),
        }
    }

    fn show_install(self: &Rc<Self>) {
        let (outer, inner) = card();
        inner.append(&hero(
            "set-connected",
            "Connect your phone",
            "HyprConnect links this desktop with your phone: clipboard, \
             files and notifications in sync.",
            false,
        ));
        let install = primary_button("Install HyprConnect");
        let progress = ProgressBar::new();
        progress.set_show_text(true);
        progress.set_visible(false);
        let status = body("");
        status.set_visible(false);
        {
            let page = self.clone();
            let progress = progress.clone();
            let status = status.clone();
            install.connect_clicked(move |btn| {
                btn.set_sensitive(false);
                page.installing.set(true);
                progress.set_visible(true);
                progress.set_fraction(0.0);
                status.set_visible(true);
                status.set_text("Starting…");
                let (tx, rx) = async_channel::unbounded::<(f64, String)>();
                std::thread::spawn(move || {
                    let result = hyprconnect::install(|fraction, message| {
                        let _ = tx.send_blocking((fraction, message.to_string()));
                    });
                    let _ = tx.send_blocking(match result {
                        Ok(()) => (1.0, "done".to_string()),
                        Err(e) => (-1.0, e),
                    });
                });
                let page = page.clone();
                let progress = progress.clone();
                let status = status.clone();
                let btn = btn.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Ok((fraction, message)) = rx.recv().await {
                        if fraction < 0.0 {
                            status.set_text(&message);
                            progress.set_visible(false);
                            btn.set_sensitive(true);
                            page.installing.set(false);
                            *page.signature.borrow_mut() = String::new();
                            page.refresh();
                            return;
                        }
                        if message == "done" {
                            page.installing.set(false);
                            *page.signature.borrow_mut() = String::new();
                            // Give the daemon a moment to come up.
                            glib::timeout_add_seconds_local(2, move || {
                                page.refresh();
                                glib::ControlFlow::Break
                            });
                            return;
                        }
                        progress.set_fraction(fraction);
                        status.set_text(&message);
                    }
                });
            });
        }
        inner.append(&install);
        inner.append(&progress);
        inner.append(&status);
        self.content.append(&outer);
        self.content.append(&body(
            "The download happens here in Settings and is verified \
             against the release checksum before anything is installed.",
        ));
    }

    fn show_stopped(self: &Rc<Self>) {
        let (outer, inner) = card();
        inner.append(&hero(
            "bluetooth-off",
            "HyprConnect is not running",
            "It is installed, but its daemon is not answering.",
            false,
        ));
        let start = primary_button("Start HyprConnect");
        {
            let page = self.clone();
            start.connect_clicked(move |_| {
                hyprconnect::start_daemon();
                *page.signature.borrow_mut() = String::new();
                let page = page.clone();
                glib::timeout_add_seconds_local(2, move || {
                    page.refresh();
                    glib::ControlFlow::Break
                });
            });
        }
        inner.append(&start);
        self.content.append(&outer);
    }

    fn show_devices(self: &Rc<Self>, list: &[Device]) {
        if let Some(device) = list.iter().find(|d| d.paired && d.connected) {
            let (outer, inner) = card();
            let row = GtkBox::new(Orientation::Horizontal, 14);
            let well = GtkBox::new(Orientation::Vertical, 0);
            well.add_css_class("set-hero-well");
            well.set_size_request(52, 52);
            well.set_valign(gtk4::Align::Center);
            let img = super::glyph_icon("set-connected", "phone-symbolic", 26, false);
            img.set_halign(gtk4::Align::Center);
            img.set_valign(gtk4::Align::Center);
            img.set_vexpand(true);
            well.append(&img);
            row.append(&well);

            let title_row = GtkBox::new(Orientation::Horizontal, 8);
            title_row.set_valign(gtk4::Align::Center);
            let name = Label::new(Some(&device.name));
            name.add_css_class("set-hero-title");
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title_row.append(&name);
            if let Some(battery) = device.battery {
                let badge = Label::new(Some(&format!(
                    "{battery}%{}",
                    if device.charging { " charging" } else { "" }
                )));
                badge.add_css_class("set-battery-badge");
                badge.set_valign(gtk4::Align::Center);
                title_row.append(&badge);
            }
            row.append(&title_row);

            let spacer = GtkBox::new(Orientation::Horizontal, 0);
            spacer.set_hexpand(true);
            row.append(&spacer);

            let ring = action_button("Ring phone");
            ring.set_valign(gtk4::Align::Center);
            {
                let id = device.id.clone();
                ring.connect_clicked(move |_| {
                    hyprconnect::command(json!({"cmd": "ring", "deviceId": id}));
                });
            }
            row.append(&ring);
            let unpair = action_button("Unpair");
            unpair.set_valign(gtk4::Align::Center);
            {
                let page = self.clone();
                let id = device.id.clone();
                let armed = Rc::new(Cell::new(false));
                unpair.connect_clicked(move |btn| {
                    if armed.get() {
                        hyprconnect::command(json!({"cmd": "unpair", "deviceId": id}));
                        *page.signature.borrow_mut() = String::new();
                        page.refresh();
                    } else {
                        armed.set(true);
                        btn.set_label("Tap again to unpair");
                    }
                });
            }
            row.append(&unpair);
            inner.append(&row);
            self.content.append(&outer);
            return;
        }

        let (outer, inner) = card();
        inner.append(&hero(
            "set-connected",
            "Pair your phone",
            "HyprConnect is running on this desktop. Install the app \
             on your phone, keep both on the same Wi-Fi, then pair below.",
            false,
        ));
        let qr_row = GtkBox::new(Orientation::Horizontal, 16);
        {
            let frame = GtkBox::new(Orientation::Vertical, 0);
            frame.add_css_class("set-qr-frame");
            let bytes = gtk4::glib::Bytes::from_static(hyprconnect::apk_qr_png());
            let img = gtk4::gdk::Texture::from_bytes(&bytes)
                .map(|tex| Image::from_paintable(Some(&tex)))
                .unwrap_or_else(|_| Image::new());
            img.set_pixel_size(148);
            img.set_margin_start(8);
            img.set_margin_end(8);
            img.set_margin_top(8);
            img.set_margin_bottom(8);
            frame.append(&img);
            qr_row.append(&frame);
        }
        let qr_texts = GtkBox::new(Orientation::Vertical, 4);
        qr_texts.set_valign(gtk4::Align::Center);
        let scan = Label::new(Some("Scan to get the Android app"));
        scan.add_css_class("set-row-value");
        scan.set_halign(gtk4::Align::Start);
        qr_texts.append(&scan);
        let url = Label::new(Some(hyprconnect::APK_URL));
        url.add_css_class("set-card-sub");
        url.set_halign(gtk4::Align::Start);
        url.set_wrap(true);
        url.set_selectable(true);
        qr_texts.append(&url);
        qr_row.append(&qr_texts);
        inner.append(&qr_row);
        self.content.append(&outer);

        self.content.append(&heading("Phones on this network"));
        let visible: Vec<&Device> = list
            .iter()
            .filter(|d| d.available && d.dtype != "desktop")
            .collect();
        if visible.is_empty() {
            self.content
                .append(&body("Looking for phones on this network…"));
        }
        for device in visible {
            let (outer, inner) = card();
            inner.set_spacing(0);
            let row = GtkBox::new(Orientation::Horizontal, 12);
            let well = GtkBox::new(Orientation::Vertical, 0);
            well.add_css_class("set-hero-well");
            well.set_size_request(40, 40);
            well.set_valign(gtk4::Align::Center);
            let img = super::glyph_icon("set-connected", "phone-symbolic", 20, false);
            img.set_halign(gtk4::Align::Center);
            img.set_valign(gtk4::Align::Center);
            img.set_vexpand(true);
            well.append(&img);
            row.append(&well);
            let texts = GtkBox::new(Orientation::Vertical, 1);
            texts.set_valign(gtk4::Align::Center);
            texts.set_hexpand(true);
            let name = Label::new(Some(&device.name));
            name.add_css_class("set-row-value");
            name.set_halign(gtk4::Align::Start);
            texts.append(&name);
            let sub_text = if device.pending_in {
                "Wants to pair with this desktop"
            } else if device.pending_out {
                "Waiting for your phone…"
            } else if device.paired {
                "Paired, not connected"
            } else {
                "Not paired yet"
            };
            let sub = Label::new(Some(sub_text));
            sub.add_css_class("set-card-sub");
            sub.set_halign(gtk4::Align::Start);
            texts.append(&sub);
            row.append(&texts);
            if device.pending_in {
                let accept = primary_button("Accept");
                {
                    let page = self.clone();
                    let id = device.id.clone();
                    accept.connect_clicked(move |_| {
                        hyprconnect::command(json!({"cmd": "accept", "deviceId": id}));
                        *page.signature.borrow_mut() = String::new();
                        page.refresh();
                    });
                }
                row.append(&accept);
                let reject = action_button("Reject");
                {
                    let page = self.clone();
                    let id = device.id.clone();
                    reject.connect_clicked(move |_| {
                        hyprconnect::command(json!({"cmd": "reject", "deviceId": id}));
                        *page.signature.borrow_mut() = String::new();
                        page.refresh();
                    });
                }
                row.append(&reject);
            } else if !device.pending_out && !device.paired {
                let pair = primary_button("Pair");
                {
                    let page = self.clone();
                    let id = device.id.clone();
                    pair.connect_clicked(move |_| {
                        hyprconnect::command(json!({"cmd": "pair", "deviceId": id}));
                        *page.signature.borrow_mut() = String::new();
                        page.refresh();
                    });
                }
                row.append(&pair);
            }
            inner.append(&row);
            self.content.append(&outer);
        }
    }
}

pub fn build() -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 0);
    let content = GtkBox::new(Orientation::Vertical, 14);
    content.set_margin_start(20);
    content.set_margin_end(28);
    content.set_margin_top(14);
    content.set_margin_bottom(26);
    content.set_valign(gtk4::Align::Start);
    root.append(&content);
    let page = Rc::new(Page {
        content,
        installing: Cell::new(false),
        signature: RefCell::new(String::new()),
    });
    page.refresh();
    {
        let page = page.clone();
        glib::timeout_add_seconds_local(2, move || {
            if page.content.is_mapped() {
                page.refresh();
            }
            glib::ControlFlow::Continue
        });
    }
    root
}
