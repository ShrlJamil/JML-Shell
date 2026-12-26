//! The update greeting: after an update, the first start
//! shows a centred card with the new version and what
//! changed in it, closed by hand, once.

use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Button, Label, Orientation};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

/// What changed, per release tag. The greeting shows the
/// entry for the running version.
fn changelog(tag: &str) -> Option<&'static [&'static str]> {
    match tag {
        "v0.1.6" => Some(&[
            "The start icon is now a workspace indicator: the active tile lights up in the accent colour and the star shifts hue per workspace group.",
            "The start button sits at the corner of the bar and its panel opens above the button.",
            "Window title is back in two lines and can be turned off in Settings; the battery is always shown.",
            "New cluster icons: Wi-Fi, volume and battery redesigned in one family, with the percentage cut out of the battery fill.",
            "Volume updates in real time and counts as loud from 60 percent.",
            "Caps Lock now shows as an on-screen display instead of a bar chip.",
            "Media chip matches the start button height and loads artwork from streaming players.",
            "Fix: the Attached bar no longer shrinks when indicators come and go.",
            "Fix: the bar appears right away at boot instead of waiting on tray apps.",
            "Bluetooth in Control Center uses its proper state icons, including the crossed-out off state.",
        ]),
        "v0.1.5" => Some(&[
            "Fix: Control Center and calendar sit above their buttons again after switching bar modes.",
            "Fix: window gap in Island and Float modes is left to the compositor.",
            "Fix: blur no longer leaks across the whole screen when opening panels.",
            "Fix: Settings sidebar gets the surface effect, app tray does not.",
            "Fix: newly installed and uninstalled apps show up without restarting the shell.",
            "Fix: search highlight in the start menu is readable again.",
            "Fix: arrow keys move through start menu search results.",
        ]),
        "v0.1.4" => Some(&[
            "Windows keep the same gap from the bar in Attached, Float and Island modes.",
        ]),
        "v0.1.3" => Some(&[
            "New Surface modes in Appearance: Opaque, Transparent, Frosted and Blur, with a Transparency slider.",
            "Frosted and Blur stay on the shell only, app windows keep their own look, and your Hyprland config is untouched.",
            "Bluetooth pairing with a phone works without typing a code.",
            "Notification toasts no longer steal focus.",
            "Quick Access opens the file manager, and Send screenshot closes the panel first.",
            "Browsed wallpapers are saved into the Wallpapers folder.",
            "Softer edges and shadows on the bar and panels, and redesigned toggles.",
        ]),
        "v0.1.2" => Some(&[
            "Capture shortcuts work again, and the window selector fits the window.",
            "Control Center device card shows battery as an icon.",
            "Icons follow the theme everywhere, including the media chip.",
            "The HyprConnect APK QR is built in, no qrencode needed.",
            "Starship prompt colours follow the wallpaper.",
            "The start menu star takes the wallpaper's second colour.",
            "Updates never overwrite your Hyprland configuration.",
            "Bluetooth pairing trusts the device so it reconnects.",
        ]),
        _ => None,
    }
}

fn last_seen() -> Option<String> {
    let text = std::fs::read_to_string(crate::state_json_path()).ok()?;
    let root: serde_json::Value = serde_json::from_str(&text).ok()?;
    root["last_seen_version"].as_str().map(str::to_string)
}

fn mark_seen(tag: &str) {
    let path = crate::state_json_path();
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    root["last_seen_version"] = serde_json::json!(tag);
    if let Ok(text) = serde_json::to_string(&root) {
        let _ = std::fs::write(&path, text);
    }
}

/// Show the greeting when the running version is newer
/// than the last one seen. A first install just records
/// the version quietly.
pub(crate) fn maybe_show(app: &Application) {
    let version = crate::ota::current_version();
    match last_seen() {
        None => {
            mark_seen(&version);
            return;
        }
        Some(seen) if seen == version => return,
        Some(_) => {}
    }
    let Some(notes) = changelog(&version) else {
        mark_seen(&version);
        return;
    };

    let window = ApplicationWindow::builder()
        .application(app)
        .title("What's new")
        .build();
    window.add_css_class("greeting-window");
    window.init_layer_shell();
    window.set_namespace(Some("jml-shell-greeting"));
    window.set_layer(Layer::Overlay);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, true);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::Exclusive);

    let theme = crate::theme::load_theme();
    let title = Label::new(Some(&format!("JML-Shell {version}")));
    title.add_css_class("greeting-title");
    title.set_halign(gtk4::Align::Start);
    let subtitle = Label::new(Some("What's new in this update"));
    subtitle.add_css_class("greeting-subtitle");
    subtitle.set_halign(gtk4::Align::Start);

    let card_box = gtk4::Box::new(Orientation::Vertical, 10);
    card_box.set_margin_start(28);
    card_box.set_margin_end(28);
    card_box.set_margin_top(24);
    card_box.set_margin_bottom(24);
    card_box.append(&title);
    card_box.append(&subtitle);
    let notes_box = gtk4::Box::new(Orientation::Vertical, 8);
    for note in notes {
        let row = Label::new(Some(&format!("- {note}")));
        row.add_css_class("greeting-note");
        row.set_halign(gtk4::Align::Start);
        row.set_wrap(true);
        row.set_max_width_chars(52);
        notes_box.append(&row);
    }
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&notes_box));
    scroll.set_max_content_height(220);
    scroll.set_propagate_natural_height(true);
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let expander = gtk4::Expander::new(Some("What's new"));
    expander.set_expanded(false);
    expander.set_child(Some(&scroll));
    card_box.append(&expander);
    let close = Button::with_label("Got it");
    close.add_css_class("greeting-close");
    close.set_halign(gtk4::Align::End);
    card_box.append(&close);

    let card = crate::squircle::SquircleCard::new(&card_box, 28.0);
    card.set_color(theme.panel_bg);
    card.set_size_request(460, -1);
    card.set_halign(gtk4::Align::Center);
    card.set_valign(gtk4::Align::Center);

    let backdrop = gtk4::CenterBox::new();
    backdrop.set_hexpand(true);
    backdrop.set_vexpand(true);
    backdrop.set_center_widget(Some(&card));
    window.set_child(Some(&backdrop));

    let win = window.clone();
    close.connect_clicked(move |_| {
        mark_seen(&crate::ota::current_version());
        win.close();
    });
    window.present();
}
