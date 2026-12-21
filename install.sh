#!/usr/bin/env bash
# JML Shell installer
#
# Installs JML Shell and everything it needs from this release folder,
# aiming at a bare Hyprland install where nothing is set up yet:
#
#   - checks the machine, the architecture, the Hyprland version,
#     and the runtime libraries
#   - offers to install the tools the shell calls at runtime
#     (NetworkManager, Bluetooth, brightness, audio, capture, and
#     the Color Picker / Night Light companions) plus the Adwaita
#     icon theme, and to enable the services behind them
#   - offers to install the default applications the keybinds
#     open (kitty, nautilus, firefox, btop) and the terminal
#     stack behind them (fish, starship, zoxide, eza, and the
#     JetBrains Mono Nerd Font, Inter, and Noto)
#   - copies the binary to ~/.local/bin/jml-shell
#   - backs up the existing ~/.config/hypr to a timestamped folder
#     and installs the Hyprland configuration bundled with the
#     shell, plus its kitty, fish, and starship configurations,
#     each backed up and only replaced after asking when it
#     differs from the bundled one
#   - seeds a default wallpaper when the shell has none yet
#   - verifies the installed binary and offers to restart the
#     shell, or the whole Hyprland session, at the end
#
# It never installs system packages or enables services without
# asking first, and it refuses to run as root, because the shell
# and its configuration are per-user. Running it again is safe:
# the binary is replaced, a configuration the user has edited
# since the last install is only replaced after asking, and a
# fresh backup of the previous configuration is made every time
# (the five newest backups are kept).

set -eu

cd "$(dirname "$0")"

BIN_SRC="jml-shell"
BIN_DST="$HOME/.local/bin/jml-shell"
HYPR_SRC="hypr"
HYPR_DST="$HOME/.config/hypr"
WALLPAPER_SRC="wallpaper.jpg"
WALLPAPER_DST="$HOME/.local/share/jml-shell/wallpaper.jpg"
STATE_JSON="$HOME/.config/jml-shell/state.json"
MARKER=".jml-shell-installed"
# The bundled configuration is written in Hyprland's Lua API,
# which exists from this version on.
HYPR_MIN_MAJOR=0
HYPR_MIN_MINOR=57

say()  { printf '%s\n' "$*"; }
warn() { printf 'Warning: %s\n' "$*" >&2; }
die()  { printf 'Error: %s\n' "$*" >&2; exit 1; }

ask_yes() {
    # ask_yes "question" - returns 0 only on an explicit yes, and
    # only ever asks on a real terminal.
    [ -t 0 ] || return 1
    printf '%s [y/N] ' "$1"
    read -r answer || answer=""
    case "$answer" in
        y|Y|yes|YES) return 0 ;;
        *) return 1 ;;
    esac
}

have() { command -v "$1" >/dev/null 2>&1; }

# ---------------------------------------------------------------- checks

[ "$(uname -s)" = "Linux" ] || die "JML Shell only runs on Linux."
[ "$(uname -m)" = "x86_64" ] || die "This release is built for x86_64, this machine reports $(uname -m)."
[ -f "$BIN_SRC" ] || die "$BIN_SRC is missing next to this installer. Extract the full release tarball first."
[ -d "$HYPR_SRC" ] || die "The bundled Hyprland configuration ($HYPR_SRC/) is missing. Extract the full release tarball first."

if [ "$(id -u)" = "0" ]; then
    die "Do not run this installer as root. The shell belongs to your normal user, run it without sudo."
fi

# The shell and its bundled configuration only work on Hyprland,
# and the configuration needs the Lua API. Catch both here, with a
# clear message, instead of leaving a desktop that does not start.
if ! have Hyprland; then
    die "Hyprland is not installed. JML Shell is a shell for Hyprland; install Hyprland $HYPR_MIN_MAJOR.$HYPR_MIN_MINOR or newer first."
fi
hypr_version="$(Hyprland --version 2>/dev/null | head -n 1 || true)"
hypr_major="$(printf '%s' "$hypr_version" | sed -n 's/^Hyprland \([0-9][0-9]*\)\.\([0-9][0-9]*\).*/\1/p')"
hypr_minor="$(printf '%s' "$hypr_version" | sed -n 's/^Hyprland \([0-9][0-9]*\)\.\([0-9][0-9]*\).*/\2/p')"
if [ -n "$hypr_major" ] && [ -n "$hypr_minor" ]; then
    if [ "$hypr_major" -lt "$HYPR_MIN_MAJOR" ] ||
       { [ "$hypr_major" -eq "$HYPR_MIN_MAJOR" ] && [ "$hypr_minor" -lt "$HYPR_MIN_MINOR" ]; }; then
        die "Hyprland $hypr_major.$hypr_minor is too old. The bundled configuration uses the Lua API and needs Hyprland $HYPR_MIN_MAJOR.$HYPR_MIN_MINOR or newer."
    fi
    say "Hyprland $hypr_major.$hypr_minor found."
else
    warn "Could not read the Hyprland version; continuing. The bundled configuration needs Hyprland $HYPR_MIN_MAJOR.$HYPR_MIN_MINOR or newer."
fi

# ------------------------------------------------------- runtime libraries

check_libs() {
    # Prints the shared libraries the binary needs but the system
    # does not provide. Prints nothing when all are present.
    have ldd || return 0
    ldd "$BIN_SRC" 2>/dev/null | awk '/not found/ {print $1}' | sort -u
}

missing="$(check_libs)"
if [ -n "$missing" ]; then
    say "Some runtime libraries are missing:"
    printf '%s\n' "$missing" | while IFS= read -r lib; do say "  $lib"; done
    if have pacman; then
        say "On Arch Linux they are provided by the gtk4 and gtk4-layer-shell packages."
        if ask_yes "Install those two packages now with sudo?"; then
            sudo pacman -S --needed gtk4 gtk4-layer-shell \
                || die "Package installation failed. Install gtk4 and gtk4-layer-shell, then run this installer again."
        else
            die "Cannot continue without the runtime libraries."
        fi
    else
        die "Install the GTK 4 and gtk4-layer-shell runtime libraries for your distribution, then run this installer again."
    fi
    missing="$(check_libs)"
    [ -z "$missing" ] || die "Libraries are still missing after installation. Aborting."
    say "All runtime libraries are present now."
fi

# --------------------------------------------------------- runtime tools

# The shell drives Wi-Fi, Bluetooth, brightness, audio, capture,
# notifications, and updates through small system tools, and its
# Color Picker and Night Light tiles run hyprpicker and hyprsunset.
# On a bare Hyprland install most of these are missing and the
# matching features would fail silently, so offer them as one
# batch. The shell itself runs without them, so a refusal here
# only warns, it does not abort the install.
tool_package() {
    case "$1" in
        nmcli)          echo networkmanager ;;
        bluetoothctl)   echo bluez-utils ;;
        brightnessctl)  echo brightnessctl ;;
        wpctl)          echo wireplumber ;;
        pactl)          echo pipewire-pulse ;;
        grim)           echo grim ;;
        notify-send)    echo libnotify ;;
        curl)           echo curl ;;
        xdg-open)       echo xdg-utils ;;
        hyprpicker)     echo hyprpicker ;;
        hyprsunset)     echo hyprsunset ;;
        ffmpeg)         echo ffmpeg ;;
    esac
}

tools_missing=""
packages_missing=""
for tool in nmcli bluetoothctl brightnessctl wpctl pactl grim \
            notify-send curl xdg-open hyprpicker hyprsunset ffmpeg; do
    if ! have "$tool"; then
        tools_missing="$tools_missing $tool"
        pkg="$(tool_package "$tool")"
        case " $packages_missing " in
            *" $pkg "*) ;;
            *) packages_missing="$packages_missing $pkg" ;;
        esac
    fi
done

# The start menu and tray draw application icons from the system
# icon theme, and the bundled configuration sets the Adwaita
# cursor. Without the theme both can come up blank.
if [ ! -d /usr/share/icons/Adwaita ]; then
    tools_missing="$tools_missing adwaita-icon-theme"
    case " $packages_missing " in
        *" adwaita-icon-theme "*) ;;
        *) packages_missing="$packages_missing adwaita-icon-theme" ;;
    esac
fi

if [ -n "$tools_missing" ]; then
    say "Tools the shell uses are missing:$tools_missing"
    if have pacman; then
        if ask_yes "Install the Arch packages for them now with sudo? ($packages_missing )"; then
            # shellcheck disable=SC2086
            sudo pacman -S --needed $packages_missing \
                || warn "Package installation failed; the matching features will not work until they are installed."
        fi
    else
        warn "Install the equivalents for your distribution; the matching features will not work until then."
    fi
    tools_still=""
    for tool in nmcli bluetoothctl brightnessctl wpctl pactl grim \
                notify-send curl xdg-open hyprpicker hyprsunset ffmpeg; do
        have "$tool" || tools_still="$tools_still $tool"
    done
    [ -d /usr/share/icons/Adwaita ] || tools_still="$tools_still adwaita-icon-theme"
    if [ -n "$tools_still" ]; then
        warn "Still missing:$tools_still. The shell will run, but the features behind them will not."
    else
        say "All runtime tools are installed."
    fi
fi

# --------------------------------------------------------------- services

# Installing NetworkManager and bluez is not enough: their
# services have to run, or the Wi-Fi and Bluetooth tiles stay
# dead. The same goes for the PipeWire audio stack. Offer to
# enable what is installed but not yet enabled.
if have systemctl; then
    system_services=""
    if have nmcli && ! systemctl is-enabled NetworkManager >/dev/null 2>&1; then
        system_services="$system_services NetworkManager"
    fi
    if have bluetoothctl && ! systemctl is-enabled bluetooth >/dev/null 2>&1; then
        system_services="$system_services bluetooth"
    fi
    if [ -n "$system_services" ]; then
        say "Services the shell needs are not enabled:$system_services"
        if ask_yes "Enable and start them now with sudo?"; then
            # shellcheck disable=SC2086
            sudo systemctl enable --now $system_services \
                || warn "Could not enable:$system_services. Wi-Fi or Bluetooth may not work."
        else
            warn "Left disabled:$system_services. Wi-Fi or Bluetooth will not work until they run."
        fi
    fi

    user_services=""
    for unit in pipewire pipewire-pulse wireplumber; do
        if systemctl --user list-unit-files "$unit.service" >/dev/null 2>&1 &&
           ! systemctl --user is-enabled "$unit" >/dev/null 2>&1; then
            user_services="$user_services $unit"
        fi
    done
    if [ -n "$user_services" ]; then
        say "Audio services are not enabled:$user_services"
        if ask_yes "Enable and start them now?"; then
            # shellcheck disable=SC2086
            systemctl --user enable --now $user_services \
                || warn "Could not enable:$user_services. Audio controls may not work."
        else
            warn "Left disabled:$user_services. Audio controls may not work until they run."
        fi
    fi
fi

# ---------------------------------------------- optional desktop pieces

# Not shell dependencies, but a bare Hyprland without a polkit
# agent cannot show graphical authentication prompts, and without
# the Hyprland portal screen sharing and file pickers break in
# many applications. Offer both as one optional batch. The
# bundled configuration starts the polkit agent when it exists;
# the portal is activated over D-Bus on its own.
optional_missing=""
have hyprpolkitagent || optional_missing="$optional_missing hyprpolkitagent"
if [ ! -x /usr/lib/xdg-desktop-portal-hyprland ] &&
   [ ! -x /usr/libexec/xdg-desktop-portal-hyprland ]; then
    optional_missing="$optional_missing xdg-desktop-portal-hyprland"
fi
if [ -n "$optional_missing" ] && have pacman; then
    say "Optional desktop pieces are missing:$optional_missing"
    say "They provide graphical authentication prompts, screen sharing, and file pickers."
    if ask_yes "Install them now with sudo?"; then
        # shellcheck disable=SC2086
        sudo pacman -S --needed $optional_missing \
            || warn "Optional package installation failed; continuing without them."
    fi
fi

# -------------------------------------------------- icon theme

# The reference setup uses the Kora icon theme. It lives in the
# AUR, not the official repositories, so it can only be offered
# when an AUR helper is present; without one the shell falls
# back to Adwaita, covered by the runtime tools above. Setting
# the theme writes the same places the reference setup uses:
# gsettings plus the GTK settings files.
kora_present=0
[ -d /usr/share/icons/kora ] && kora_present=1
[ -d "$HOME/.local/share/icons/kora" ] && kora_present=1
aur_helper=""
have yay && aur_helper="yay"
[ -z "$aur_helper" ] && have paru && aur_helper="paru"
if [ "$kora_present" = "0" ] && [ -n "$aur_helper" ]; then
    say "The Kora icon theme is not installed. It is the icon theme of the reference setup, from the AUR."
    if ask_yes "Install kora-icon-theme with $aur_helper and use it?"; then
        "$aur_helper" -S --needed --noconfirm kora-icon-theme \
            || warn "Kora installation failed; the shell will use Adwaita icons."
        [ -d /usr/share/icons/kora ] && kora_present=1
    fi
elif [ "$kora_present" = "0" ]; then
    say "The Kora icon theme of the reference setup is in the AUR (kora-icon-theme); install it with an AUR helper to match, or keep Adwaita."
fi
if [ "$kora_present" = "1" ]; then
    current_icon_theme=""
    if have gsettings; then
        current_icon_theme="$(gsettings get org.gnome.desktop.interface icon-theme 2>/dev/null | tr -d "'")"
    fi
    if [ "$current_icon_theme" != "kora" ] &&
       ask_yes "Use Kora as the icon theme?"; then
        if have gsettings; then
            gsettings set org.gnome.desktop.interface icon-theme kora || true
        fi
        for gtk_dir in "$HOME/.config/gtk-3.0" "$HOME/.config/gtk-4.0"; do
            mkdir -p "$gtk_dir"
            settings_ini="$gtk_dir/settings.ini"
            if [ -f "$settings_ini" ] && grep -q '^gtk-icon-theme-name=' "$settings_ini"; then
                sed -i 's|^gtk-icon-theme-name=.*|gtk-icon-theme-name=kora|' "$settings_ini"
            elif [ -f "$settings_ini" ]; then
                printf 'gtk-icon-theme-name=kora\n' >> "$settings_ini"
            else
                printf '[Settings]\ngtk-icon-theme-name=kora\n' > "$settings_ini"
            fi
        done
        say "Icon theme set to Kora."
    fi
fi

# ------------------------------------------- default applications

# The keybinds open one canonical application per job, named in
# modules/state.lua: kitty on SUPER+Return, nautilus on SUPER+E,
# firefox on SUPER+W, and btop inside the terminal on
# CTRL+SHIFT+Escape. The terminal stack behind kitty is fish
# with starship, zoxide, and eza, in JetBrains Mono Nerd Font.
# On a bare install none of these exist yet and the keybinds
# would open nothing, so offer the missing ones as one batch.
# Declining keeps the keybinds; they start working as soon as
# the applications are installed, or state.lua is edited to
# name other programs.
apps_missing=""
for app in kitty nautilus firefox btop fish starship zoxide eza; do
    have "$app" || apps_missing="$apps_missing $app"
done
# Fonts: JetBrains Mono Nerd for the terminal, Inter for the
# shell interface (its default font family), and Noto for
# broad script and emoji coverage on a bare install.
font_missing=""
if have fc-list; then
    fc-list 2>/dev/null | grep -qi 'JetBrainsMono Nerd' \
        || font_missing="$font_missing ttf-jetbrains-mono-nerd"
    fc-list 2>/dev/null | grep -qi 'Inter' \
        || font_missing="$font_missing inter-font"
    fc-list 2>/dev/null | grep -qi 'Noto Sans:' \
        || font_missing="$font_missing noto-fonts"
    fc-list 2>/dev/null | grep -qi 'Noto Color Emoji' \
        || font_missing="$font_missing noto-fonts-emoji"
    apps_missing="$apps_missing$font_missing"
fi
if [ -n "$apps_missing" ]; then
    say "Default applications are missing:$apps_missing"
    say "They are what the terminal, file manager, browser, and system monitor keybinds open."
    if have pacman; then
        if ask_yes "Install them now with sudo?"; then
            # shellcheck disable=SC2086
            sudo pacman -S --needed $apps_missing \
                || warn "Default application installation failed; the keybinds will not open anything until they are installed."
        fi
    else
        warn "Install the equivalents for your distribution; the keybinds will not open anything until then."
    fi
    apps_still=""
    for app in kitty nautilus firefox btop fish starship zoxide eza; do
        have "$app" || apps_still="$apps_still $app"
    done
    for font_pkg in $font_missing; do
        case "$font_pkg" in
            ttf-jetbrains-mono-nerd) font_name='JetBrainsMono Nerd' ;;
            inter-font) font_name='Inter' ;;
            noto-fonts) font_name='Noto Sans:' ;;
            noto-fonts-emoji) font_name='Noto Color Emoji' ;;
            *) font_name="$font_pkg" ;;
        esac
        fc-list 2>/dev/null | grep -qi "$font_name" \
            || apps_still="$apps_still $font_pkg"
    done
    if [ -n "$apps_still" ]; then
        warn "Still missing:$apps_still. The matching keybinds will not open anything until they are installed."
    else
        say "All default applications are installed."
    fi
fi

# ------------------------------------------------------------- the binary

mkdir -p "$(dirname "$BIN_DST")"
install -m 0755 "$BIN_SRC" "$BIN_DST"
say "Installed the binary to $BIN_DST"

case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) warn "$HOME/.local/bin is not on your PATH. The bundled configuration starts the shell by its full path, so this is only a convenience note." ;;
esac

shell_was_running=0
if pgrep -x jml-shell >/dev/null 2>&1; then
    shell_was_running=1
    say "A jml-shell process is already running. The new binary takes effect the next time it starts."
fi

# The shell provides the notification daemon, the tray watcher,
# and the bar itself. Another daemon or bar from a previous setup
# fights it for those roles until it is removed from autostart.
conflicts=""
for proc in mako dunst swaync waybar; do
    if pgrep -x "$proc" >/dev/null 2>&1; then
        conflicts="$conflicts $proc"
    fi
done
if [ -n "$conflicts" ]; then
    warn "Another notification daemon or bar is running:$conflicts"
    warn "JML Shell provides notifications, tray, and bar itself; remove$conflicts from your autostart or they will fight over those roles."
fi

# ------------------------------------------- the Hyprland configuration

config_hash() {
    # Hash of every file in a configuration tree, excluding the
    # installer's own marker and monitors.lua (the display
    # layout the shell itself rewrites from Settings), so a
    # later run can tell whether the user edited the
    # configuration since it was installed.
    (cd "$1" && find . -type f ! -name "$MARKER" ! -name "monitors.lua" -print0 | sort -z |
        xargs -0 sha256sum 2>/dev/null | sha256sum | cut -d' ' -f1)
}

install_config=1
backup_dir=""
if [ -d "$HYPR_DST" ]; then
    if [ -f "$HYPR_DST/$MARKER" ]; then
        recorded_hash="$(sed -n 's/^hash=//p' "$HYPR_DST/$MARKER" | head -n 1)"
        current_hash="$(config_hash "$HYPR_DST")"
        if [ -n "$recorded_hash" ] && [ "$recorded_hash" != "$current_hash" ]; then
            say "Your Hyprland configuration was edited since JML Shell installed it."
            if ask_yes "Replace it with the bundled configuration? A backup is made either way."; then
                say "Replacing it; your edited version goes to the backup."
            else
                install_config=0
                say "Keeping your configuration. The binary and tools are still updated."
            fi
        fi
    fi
fi

if [ "$install_config" = "1" ]; then
    if [ -d "$HYPR_DST" ]; then
        stamp="$(date +%Y%m%d-%H%M%S)"
        backup_dir="$HOME/.config/hypr.bak-$stamp"
        cp -a "$HYPR_DST" "$backup_dir"
        [ -d "$backup_dir" ] || die "Could not back up $HYPR_DST. Aborting before touching it."
        say "Your existing Hyprland configuration was backed up to $backup_dir"
        rm -rf "$HYPR_DST"
        # Keep the five newest installer backups so repeated
        # installs do not fill the config folder.
        ls -dt "$HOME"/.config/hypr.bak-* 2>/dev/null | tail -n +6 |
            while IFS= read -r old_backup; do
                rm -rf "$old_backup"
                say "Removed old configuration backup $old_backup"
            done
    fi
    mkdir -p "$(dirname "$HYPR_DST")"
    cp -a "$HYPR_SRC" "$HYPR_DST"
    say "Installed the bundled Hyprland configuration to $HYPR_DST"
    # The saved display layout is the user's arrangement, not
    # part of the bundled configuration: carry monitors.lua
    # over so an upgrade does not reset their monitors. The
    # bundled hyprland.lua applies it on start and hotplug,
    # with auto-extend at preferred mode for outputs that
    # have no saved spec.
    if [ -n "$backup_dir" ] && [ -f "$backup_dir/monitors.lua" ]; then
        cp -a "$backup_dir/monitors.lua" "$HYPR_DST/monitors.lua"
        say "Kept your saved display layout (monitors.lua)."
    fi

    # Record what was installed, so the next run can tell user
    # edits from our own.
    {
        printf 'installed=%s\n' "$(date +%Y-%m-%dT%H:%M:%S)"
        printf 'hash=%s\n' "$(config_hash "$HYPR_DST")"
    } > "$HYPR_DST/$MARKER"
fi

# ------------------------------------------- terminal stack configs

# The bundled kitty, fish, and starship configurations that make
# the terminal match the shell: fish inside kitty, starship as
# the prompt, zoxide for cd, and colors the shell regenerates
# from the wallpaper palette into kitty's colors.conf and
# starship's palette. A file that differs from the bundled one
# is only replaced after asking, with a timestamped backup.
install_config_file() {
    # install_config_file <source> <destination> <label>
    # Returns 1 when the user keeps their existing file.
    src="$1"; dst="$2"; label="$3"
    [ -f "$src" ] || return 0
    mkdir -p "$(dirname "$dst")"
    if [ -f "$dst" ]; then
        if have cmp && cmp -s "$src" "$dst"; then
            return 0
        fi
        if ask_yes "Replace your $label with the bundled one? A backup is made either way."; then
            cp -a "$dst" "$dst.bak-$(date +%Y%m%d-%H%M%S)"
        else
            say "Keeping your $label."
            return 1
        fi
    fi
    cp -f "$src" "$dst"
    say "Installed $label to $dst"
    return 0
}

kitty_config_kept=0
install_config_file "kitty/kitty.conf" "$HOME/.config/kitty/kitty.conf" "kitty configuration" \
    || kitty_config_kept=1
install_config_file "kitty/search.py" "$HOME/.config/kitty/search.py" "kitty search kitten" \
    || true
# colors.conf is owned by the shell's color engine once it runs;
# seed the bundled one only so kitty has colors before that.
if [ -f "kitty/colors.conf" ] && [ ! -f "$HOME/.config/kitty/colors.conf" ]; then
    mkdir -p "$HOME/.config/kitty"
    cp -f "kitty/colors.conf" "$HOME/.config/kitty/colors.conf"
    say "Seeded initial kitty colors; the shell regenerates them from your wallpaper."
fi
if [ "$kitty_config_kept" = "1" ]; then
    warn "Your kitty configuration was kept. Add 'include colors.conf' to it if you want kitty to follow the wallpaper palette."
fi
install_config_file "fish/config.fish" "$HOME/.config/fish/config.fish" "fish configuration" \
    || true
install_config_file "starship.toml" "$HOME/.config/starship.toml" "starship configuration" \
    || true

# ------------------------------------------------------------ wallpaper

# Seed the bundled wallpaper only when the shell has none yet;
# an existing choice in state.json is never overwritten.
if [ -f "$WALLPAPER_SRC" ]; then
    mkdir -p "$(dirname "$WALLPAPER_DST")"
    cp -f "$WALLPAPER_SRC" "$WALLPAPER_DST"
    if [ -f "$STATE_JSON" ] && grep -q '"wallpaper"' "$STATE_JSON"; then
        say "Keeping your current wallpaper; the bundled one is at $WALLPAPER_DST if you want it."
    elif have python3; then
        mkdir -p "$(dirname "$STATE_JSON")"
        WALLPAPER_DST="$WALLPAPER_DST" STATE_JSON="$STATE_JSON" python3 - <<'PYEOF'
import json, os, pathlib
path = pathlib.Path(os.environ["STATE_JSON"])
try:
    state = json.loads(path.read_text())
    if not isinstance(state, dict):
        state = {}
except Exception:
    state = {}
state.setdefault("wallpaper", os.environ["WALLPAPER_DST"])
path.write_text(json.dumps(state, indent=2) + "\n")
PYEOF
        say "Default wallpaper installed to $WALLPAPER_DST"
    elif [ ! -f "$STATE_JSON" ]; then
        mkdir -p "$(dirname "$STATE_JSON")"
        printf '{\n  "wallpaper": "%s"\n}\n' "$WALLPAPER_DST" > "$STATE_JSON"
        say "Default wallpaper installed to $WALLPAPER_DST"
    else
        warn "Could not record the default wallpaper in $STATE_JSON; pick $WALLPAPER_DST in Settings if the desktop is bare."
    fi
fi

# ----------------------------------------------------------- verification

installed_version=""
if installed_version="$("$BIN_DST" --version 2>/dev/null)"; then
    say "Verified: $installed_version runs from $BIN_DST"
else
    warn "The installed binary did not answer --version. It may need a newer system library set than this machine has."
fi
still_missing="$(ldd "$BIN_DST" 2>/dev/null | awk '/not found/ {print $1}' | sort -u || true)"
if [ -n "$still_missing" ]; then
    warn "The installed binary is still missing libraries:"
    printf '%s\n' "$still_missing" | while IFS= read -r lib; do warn "  $lib"; done
fi

# ----------------------------------------------------------------- finish

say ""
say "JML Shell is installed."
say ""
if [ "$install_config" = "1" ]; then
    say "The bundled configuration autostarts the shell and binds its lock"
    say "screen, settings, capture, and overview to the keys documented in"
    say "~/.config/hypr/modules/keybinds.lua. Default applications live in"
    say "~/.config/hypr/modules/state.lua."
else
    say "Your Hyprland configuration was kept; make sure it autostarts"
    say "$BIN_DST and no other shell or bar."
fi
say ""
say "To uninstall, run ./uninstall.sh from this folder."
if [ -n "$backup_dir" ]; then
    say "To restore your previous configuration, move $backup_dir back"
    say "to $HYPR_DST."
fi

# ---------------------------------------------------------------- restart

# Offer the restart here instead of leaving the user to guess:
# restarting only the shell applies the new binary inside the
# current session, while restarting Hyprland applies the whole
# bundled configuration but closes every window. Nothing happens
# without an explicit choice, and never on a non-terminal.
hyprland_running=0
if [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] || pgrep -x Hyprland >/dev/null 2>&1; then
    hyprland_running=1
fi

start_shell() {
    if have hyprctl && hyprctl dispatch "hl.dsp.exec_cmd('$BIN_DST')" >/dev/null 2>&1; then
        say "JML Shell started through Hyprland."
    else
        nohup "$BIN_DST" >/dev/null 2>&1 &
        say "JML Shell started."
    fi
}

if [ -t 0 ] && [ "$hyprland_running" = "1" ]; then
    say ""
    if [ "$shell_was_running" = "1" ]; then
        say "Restart now?"
        say "  s  restart JML Shell only, applying the new binary"
    else
        say "Start now?"
        say "  s  start JML Shell in this session"
    fi
    say "  h  restart the Hyprland session, applying the full configuration"
    say "     (this closes every window and logs you out)"
    say "  n  not now"
    printf 'Choice [n] '
    read -r restart_choice || restart_choice=""
    case "$restart_choice" in
        s|S)
            if [ "$shell_was_running" = "1" ]; then
                pkill -x jml-shell || true
                sleep 1
            fi
            start_shell
            ;;
        h|H)
            if ask_yes "Really restart Hyprland? Every window will close."; then
                say "Restarting Hyprland. Log back in to start JML Shell with the bundled configuration."
                hyprctl dispatch "hl.dsp.exit()" >/dev/null 2>&1 ||
                    warn "Could not ask Hyprland to exit; log out manually to apply the configuration."
            else
                say "Left running. Restart Hyprland when you are ready."
            fi
            ;;
        *)
            say "Left as is. Restart Hyprland to start JML Shell with the bundled configuration."
            ;;
    esac
elif [ "$hyprland_running" = "1" ]; then
    say ""
    say "Restart Hyprland to start JML Shell with the bundled configuration,"
    say "or start it in this session with: $BIN_DST"
else
    say ""
    say "Start Hyprland to use JML Shell with the bundled configuration."
fi
