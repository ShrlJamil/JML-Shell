//! The About page: this machine at a glance, in the
//! reference layout — four stat cards over a software and
//! system list. Everything is read live when the window is
//! built, from /proc, /sys, GIO filesystem info and the
//! shell's own Hyprland channel, so the page never goes
//! stale while it exists.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Grid, Image, Label, LevelBar, Orientation};

fn read_trimmed(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn mem_gb() -> Option<(f64, f64, f64)> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut total = None;
    let mut avail = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("MemTotal:") {
            total = v.trim().trim_end_matches(" kB").parse::<f64>().ok();
        } else if let Some(v) = line.strip_prefix("MemAvailable:") {
            avail = v.trim().trim_end_matches(" kB").parse::<f64>().ok();
        }
    }
    let total_kb = total?;
    let used_kb = total_kb - avail?;
    let gb = 1_048_576.0;
    Some((used_kb / gb, total_kb / gb, used_kb / total_kb * 100.0))
}

fn storage_gb() -> Option<(f64, f64, f64, String)> {
    let file = gtk4::gio::File::for_path("/");
    let info = file
        .query_filesystem_info(
            "filesystem::size,filesystem::free",
            None::<&gtk4::gio::Cancellable>,
        )
        .ok()?;
    let total = info.attribute_uint64("filesystem::size") as f64;
    let free = info.attribute_uint64("filesystem::free") as f64;
    if total <= 0.0 {
        return None;
    }
    let kind = if std::path::Path::new("/sys/block/nvme0n1").exists() {
        "NVMe SSD"
    } else if let Some(rot) = read_trimmed("/sys/block/sda/queue/rotational") {
        if rot == "0" { "SSD" } else { "HDD" }
    } else {
        "Storage"
    };
    let gb = 1_000_000_000.0;
    Some((
        (total - free) / gb,
        total / gb,
        (total - free) / total * 100.0,
        kind.to_string(),
    ))
}

fn uptime_pretty() -> String {
    let secs = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| {
            t.split_whitespace()
                .next()
                .and_then(|v| v.parse::<f64>().ok())
        })
        .unwrap_or(0.0) as u64;
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let minutes = (secs % 3_600) / 60;
    fn plural(n: u64, word: &str) -> String {
        if n == 1 {
            format!("{n} {word}")
        } else {
            format!("{n} {word}s")
        }
    }
    if days > 0 {
        format!("{}, {}", plural(days, "day"), plural(hours, "hour"))
    } else if hours > 0 {
        format!("{}, {}", plural(hours, "hour"), plural(minutes, "minute"))
    } else {
        plural(minutes.max(1), "minute")
    }
}

fn os_pretty_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|l| l.starts_with("PRETTY_NAME="))
                .map(|l| {
                    l.trim_start_matches("PRETTY_NAME=")
                        .trim_matches('"')
                        .to_string()
                })
        })
        .unwrap_or_else(|| "Linux".to_string())
}

fn package_count() -> Option<usize> {
    std::fs::read_dir("/var/lib/pacman/local")
        .ok()
        .map(|entries| entries.count())
}

fn card(
    icon: &str,
    label: &str,
    pct: Option<f64>,
    value: String,
    sub: String,
    bar: Option<f64>,
) -> GtkBox {
    let b = GtkBox::new(Orientation::Vertical, 4);
    b.add_css_class("set-card");
    b.set_margin_start(0);
    let inner = GtkBox::new(Orientation::Vertical, 4);
    inner.set_margin_start(14);
    inner.set_margin_end(14);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    let head = GtkBox::new(Orientation::Horizontal, 7);
    // The DISPLAY card's glyph is bundled as display-mode;
    // the other cards keep their theme icons.
    let asset = if icon == "video-display" { "display-mode" } else { icon };
    let img = super::glyph_icon(asset, icon, 15, true);
    img.add_css_class("set-empty-icon");
    head.append(&img);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-card-label");
    lab.set_hexpand(true);
    lab.set_halign(gtk4::Align::Start);
    head.append(&lab);
    if let Some(p) = pct {
        let pct_label = Label::new(Some(&format!("{p:.0}%")));
        pct_label.add_css_class("set-pct");
        head.append(&pct_label);
    }
    inner.append(&head);
    let value_label = Label::new(Some(&value));
    value_label.add_css_class("set-card-value");
    value_label.set_halign(gtk4::Align::Start);
    value_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    inner.append(&value_label);
    let sub_label = Label::new(Some(&sub));
    sub_label.add_css_class("set-card-sub");
    sub_label.set_halign(gtk4::Align::Start);
    inner.append(&sub_label);
    if let Some(v) = bar {
        let level = LevelBar::new();
        level.add_css_class("set-level");
        level.set_min_value(0.0);
        level.set_max_value(100.0);
        level.set_value(v);
        level.set_margin_top(6);
        inner.append(&level);
    }
    b.append(&inner);
    b
}

fn row(label: &str, value: String) -> GtkBox {
    let r = GtkBox::new(Orientation::Horizontal, 0);
    r.set_margin_start(14);
    r.set_margin_end(14);
    r.set_margin_top(8);
    r.set_margin_bottom(8);
    let lab = Label::new(Some(label));
    lab.add_css_class("set-row-label");
    lab.set_size_request(190, -1);
    lab.set_halign(gtk4::Align::Start);
    lab.set_xalign(0.0);
    r.append(&lab);
    let val = Label::new(Some(&value));
    val.add_css_class("set-row-value");
    val.set_hexpand(true);
    val.set_halign(gtk4::Align::End);
    val.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    r.append(&val);
    r
}

pub fn build() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 16);
    page.set_margin_start(20);
    page.set_margin_end(28);
    page.set_margin_top(14);
    page.set_margin_bottom(26);

    let grid = Grid::new();
    grid.set_column_homogeneous(true);
    grid.set_column_spacing(12);
    grid.set_row_spacing(12);

    let (mem_value, mem_sub, mem_pct) = match mem_gb() {
        Some((used, total, pct)) => (
            format!("{total:.1} GB RAM"),
            format!("{used:.1} / {total:.1} GB used"),
            Some(pct),
        ),
        None => ("Unknown".to_string(), String::new(), None),
    };
    grid.attach(
        &card("memory", "MEMORY", mem_pct, mem_value, mem_sub, mem_pct),
        0, 0, 1, 1,
    );

    let (sto_value, sto_sub, sto_pct) = match storage_gb() {
        Some((used, total, pct, kind)) => (
            format!("{total:.0} GB {kind}"),
            format!("{used:.0} / {total:.0} GB used"),
            Some(pct),
        ),
        None => ("Unknown".to_string(), String::new(), None),
    };
    grid.attach(
        &card("drive-harddisk", "STORAGE", sto_pct, sto_value, sto_sub, sto_pct),
        1, 0, 1, 1,
    );

    let monitors = crate::hypr::query_monitors();
    let (disp_value, disp_sub) = match monitors.iter().find(|m| m.focused)
        .or_else(|| monitors.first())
    {
        Some(m) => {
            let scale = if (m.scale.fract() - 0.0).abs() < 0.005 {
                format!("{:.0}", m.scale)
            } else {
                format!("{:.2}", m.scale)
            };
            let mut sub = format!("{} · Scale {}", m.name, scale);
            if monitors.len() > 1 {
                sub += &format!(" · {} displays", monitors.len());
            }
            (
                format!("{} x {} @ {:.0} Hz", m.width, m.height, m.refresh_rate),
                sub,
            )
        }
        None => ("Unknown".to_string(), String::new()),
    };
    grid.attach(
        &card("video-display", "DISPLAY", None, disp_value, disp_sub, None),
        0, 1, 1, 1,
    );

    let product = read_trimmed("/sys/devices/virtual/dmi/id/product_name")
        .unwrap_or_else(|| "Unknown host".to_string());
    let bios = read_trimmed("/sys/devices/virtual/dmi/id/bios_version")
        .map(|v| format!("BIOS {v}"))
        .unwrap_or_default();
    grid.attach(
        &card("computer", "FIRMWARE / HOST", None, product, bios, None),
        1, 1, 1, 1,
    );
    page.append(&grid);

    let section = Label::new(Some("Software & System"));
    section.add_css_class("set-section");
    section.set_halign(gtk4::Align::Start);
    page.append(&section);

    let list = GtkBox::new(Orientation::Vertical, 0);
    list.add_css_class("set-card");
    // Inner padding so the first and last rows sit as far
    // from the card's edge as the rows sit from each other
    // (each row carries 8 px above and below its text).
    let list_in = GtkBox::new(Orientation::Vertical, 0);
    list_in.set_margin_top(14);
    list_in.set_margin_bottom(14);
    list.append(&list_in);
    list_in.append(&row("OS / Distro", os_pretty_name()));
    list_in.append(&row(
        "Kernel Version",
        read_trimmed("/proc/sys/kernel/osrelease")
            .unwrap_or_else(|| "Unknown".to_string()),
    ));
    list_in.append(&row(
        "Desktop Shell",
        format!("JML-Shell {}", crate::ota::current_version()),
    ));
    // The update checker's last finding, read from the same state
    // the checker writes: the newest published version, and, when
    // it is newer than this build, the in-app updater's icon
    // button at the end of the same row.
    let info = crate::ota::update_info();
    {
        let tag_owned = info.latest_tag.clone().unwrap_or_default();
        let tag = &tag_owned;
        let r = GtkBox::new(Orientation::Horizontal, 8);
        r.set_margin_start(14);
        r.set_margin_end(14);
        r.set_margin_top(8);
        r.set_margin_bottom(8);
        let lab = Label::new(Some("Latest Version"));
        lab.add_css_class("set-row-label");
        lab.set_size_request(190, -1);
        lab.set_halign(gtk4::Align::Start);
        lab.set_xalign(0.0);
        r.append(&lab);
        let val = Label::new(Some(if tag.is_empty() { "Unknown" } else { tag }));
        val.add_css_class("set-row-value");
        val.set_hexpand(true);
        val.set_halign(gtk4::Align::End);
        val.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        r.append(&val);
        let check_btn = Button::with_label("Check for updates");
        check_btn.add_css_class("set-browse");
        check_btn.connect_clicked(move |btn| {
            btn.set_label("Checking...");
            btn.set_sensitive(false);
            crate::ota::check_now();
            let btn2 = btn.clone();
            gtk4::glib::timeout_add_local_once(
                std::time::Duration::from_millis(2500),
                move || {
                    btn2.set_label("Check for updates");
                    btn2.set_sensitive(true);
                },
            );
        });
        r.append(&check_btn);
        list_in.append(&r);

        if info.update_available {
            use std::cell::RefCell;
            use std::rc::Rc;

            // The updater's button: an icon and a short label in
            // the settings' themed button style, riding at the
            // end of the Latest Version row, so the version value
            // sits immediately at its left and the button itself
            // only says Update. The download glyph offers the
            // update, the reboot glyph and a plain Restart apply
            // it, and the note under the row speaks only when
            // there is something to say.
            let btn = Button::new();
            btn.add_css_class("set-browse");
            let btn_box = GtkBox::new(Orientation::Horizontal, 6);
            let img = Image::new();
            img.set_pixel_size(16);
            btn_box.append(&img);
            let btn_label = Label::new(None);
            btn_box.append(&btn_label);
            btn.set_child(Some(&btn_box));
            r.append(&btn);

            let note_row = GtkBox::new(Orientation::Horizontal, 0);
            note_row.set_margin_start(14);
            note_row.set_margin_end(14);
            note_row.set_margin_bottom(8);
            let note = Label::new(None);
            note.add_css_class("set-card-sub");
            note.set_halign(gtk4::Align::Start);
            note.set_wrap(true);
            note_row.append(&note);
            list_in.append(&note_row);

            let tag = tag.clone();
            let asset = info.asset_url.clone();

            // Paint the button and the note from the shared
            // update state, once now and then twice a second
            // while this page exists.
            let paint: Rc<dyn Fn()> = {
                let btn = btn.clone();
                let img = img.clone();
                let btn_label = btn_label.clone();
                let note = note.clone();
                let note_row = note_row.clone();
                let tag = tag.clone();
                Rc::new(move || {
                    // Baked fresh on every paint so the icons
                    // follow palette moves like the rest.
                    let download_tex = crate::assets::asset_texture("download");
                    let reboot_tex = crate::assets::asset_texture("system-reboot");
                    let st = crate::ota::update::status();
                    use crate::ota::update::Phase::*;
                    let (tex, short, tooltip, sensitive, note_text) = match st.phase {
                        Idle => (
                            &download_tex,
                            "Update".to_string(),
                            format!("Update to {tag}"),
                            true,
                            String::new(),
                        ),
                        Downloading => (
                            &download_tex,
                            "Downloading...".to_string(),
                            "Downloading...".to_string(),
                            false,
                            "Downloading the update...".to_string(),
                        ),
                        Installing => (
                            &download_tex,
                            "Installing...".to_string(),
                            "Installing...".to_string(),
                            false,
                            "Installing the update...".to_string(),
                        ),
                        ReadyToRestart => (
                            &reboot_tex,
                            "Restart".to_string(),
                            "Restart to apply the update".to_string(),
                            true,
                            st.detail.clone(),
                        ),
                        Failed => (
                            &download_tex,
                            "Retry".to_string(),
                            "Try the update again".to_string(),
                            true,
                            st.detail.clone(),
                        ),
                    };
                    if let Some(t) = tex {
                        img.set_paintable(Some(t));
                    }
                    btn_label.set_text(&short);
                    btn.set_tooltip_text(Some(&tooltip));
                    btn.set_sensitive(sensitive);
                    note.set_text(&note_text);
                    note_row.set_visible(!note_text.is_empty());
                })
            };
            paint();
            btn.connect_clicked(move |_| {
                use crate::ota::update::Phase::*;
                match crate::ota::update::status().phase {
                    Idle | Failed => crate::ota::update::begin(asset.clone(), tag.clone()),
                    ReadyToRestart => crate::ota::update::restart(),
                    _ => {}
                }
            });
            let source = Rc::new(RefCell::new(Some(gtk4::glib::timeout_add_local(
                std::time::Duration::from_millis(500),
                {
                    let paint = paint.clone();
                    move || {
                        paint();
                        gtk4::glib::ControlFlow::Continue
                    }
                },
            ))));
            note_row.connect_destroy(move |_| {
                if let Some(id) = source.borrow_mut().take() {
                    id.remove();
                }
            });
        }
    }
    let compositor = crate::hypr::version_string()
        .map(|line| {
            let mut parts = line.split_whitespace();
            match (parts.next(), parts.next()) {
                (Some(name), Some(ver)) => format!("{name} {ver}"),
                _ => line,
            }
        })
        .unwrap_or_else(|| "Hyprland".to_string());
    list_in.append(&row("Compositor", compositor));
    if let Some(n) = package_count() {
        list_in.append(&row("Packages", format!("{n} (pacman)")));
    }
    list_in.append(&row("Uptime", uptime_pretty()));
    page.append(&list);

    page
}
