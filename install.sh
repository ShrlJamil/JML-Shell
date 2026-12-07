#!/usr/bin/env bash
# JML Shell installer
#
# Installs JML Shell and everything it needs from this release folder:
#
#   - checks the machine, the architecture, and the runtime libraries
#   - installs the companion tools hyprpicker and hyprsunset when they
#     are missing (the Color Picker and Night Light features use them)
#   - copies the binary to ~/.local/bin/jml-shell
#   - backs up the existing ~/.config/hypr to a timestamped folder and
#     installs the Hyprland configuration bundled with the shell, so
#     the desktop matches the shell out of the box
#
# It never installs system packages without asking first, and it
# refuses to run as root, because the shell and its configuration are
# per-user. Running it again is safe: the binary and the configuration
# are replaced, and a fresh backup of the previous configuration is
# made every time.

set -eu

cd "$(dirname "$0")"

BIN_SRC="jml-shell"
BIN_DST="$HOME/.local/bin/jml-shell"
HYPR_SRC="hypr"
HYPR_DST="$HOME/.config/hypr"

say()  { printf '%s\n' "$*"; }
warn() { printf 'Warning: %s\n' "$*" >&2; }
die()  { printf 'Error: %s\n' "$*" >&2; exit 1; }

# ---------------------------------------------------------------- checks

[ "$(uname -s)" = "Linux" ] || die "JML Shell only runs on Linux."
[ "$(uname -m)" = "x86_64" ] || die "This release is built for x86_64, this machine reports $(uname -m)."
[ -f "$BIN_SRC" ] || die "$BIN_SRC is missing next to this installer. Extract the full release tarball first."
[ -d "$HYPR_SRC" ] || die "The bundled Hyprland configuration ($HYPR_SRC/) is missing. Extract the full release tarball first."

if [ "$(id -u)" = "0" ]; then
    die "Do not run this installer as root. The shell belongs to your normal user, run it without sudo."
fi

ask_yes() {
    # ask_yes "question" - returns 0 only on an explicit yes, and only
    # ever asks on a real terminal.
    [ -t 0 ] || return 1
    printf '%s [y/N] ' "$1"
    read -r answer || answer=""
    case "$answer" in
        y|Y|yes|YES) return 0 ;;
        *) return 1 ;;
    esac
}

# ------------------------------------------------------- runtime libraries

check_libs() {
    # Prints the shared libraries the binary needs but the system does
    # not provide. Prints nothing when all are present.
    command -v ldd >/dev/null 2>&1 || return 0
    ldd "$BIN_SRC" 2>/dev/null | awk '/not found/ {print $1}' | sort -u
}

missing="$(check_libs)"
if [ -n "$missing" ]; then
    say "Some runtime libraries are missing:"
    printf '%s\n' "$missing" | while IFS= read -r lib; do say "  $lib"; done
    if command -v pacman >/dev/null 2>&1; then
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

# --------------------------------------------------------- companion tools

# The Control Center's Color Picker tile runs hyprpicker and its Night
# Light tile runs hyprsunset. The shell itself works without them, so a
# refusal here only warns, it does not abort the install.
tools_missing=""
for tool in hyprpicker hyprsunset; do
    command -v "$tool" >/dev/null 2>&1 || tools_missing="$tools_missing $tool"
done

if [ -n "$tools_missing" ]; then
    say "Companion tools are missing:$tools_missing"
    if command -v pacman >/dev/null 2>&1; then
        if ask_yes "Install them now with sudo?"; then
            # shellcheck disable=SC2086
            sudo pacman -S --needed $tools_missing || warn "Companion tool installation failed."
        fi
    fi
    tools_still=""
    for tool in hyprpicker hyprsunset; do
        command -v "$tool" >/dev/null 2>&1 || tools_still="$tools_still $tool"
    done
    if [ -n "$tools_still" ]; then
        warn "Still missing:$tools_still. The Color Picker and Night Light features need them."
        warn "Install them with: sudo pacman -S$tools_still"
    else
        say "Companion tools are installed."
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

if pgrep -x jml-shell >/dev/null 2>&1; then
    say "A jml-shell process is already running. The new binary takes effect the next time it starts."
fi

# ------------------------------------------- the Hyprland configuration

backup_dir=""
if [ -d "$HYPR_DST" ]; then
    stamp="$(date +%Y%m%d-%H%M%S)"
    backup_dir="$HOME/.config/hypr.bak-$stamp"
    cp -a "$HYPR_DST" "$backup_dir"
    [ -d "$backup_dir" ] || die "Could not back up $HYPR_DST. Aborting before touching it."
    say "Your existing Hyprland configuration was backed up to $backup_dir"
    rm -rf "$HYPR_DST"
fi
mkdir -p "$(dirname "$HYPR_DST")"
cp -a "$HYPR_SRC" "$HYPR_DST"
say "Installed the bundled Hyprland configuration to $HYPR_DST"

# ----------------------------------------------------------------- finish

say ""
say "JML Shell is installed."
say ""
say "Restart Hyprland to start it with the bundled configuration. The"
say "configuration autostarts the shell and binds its lock screen,"
say "settings, capture, and overview to the keys documented in"
say "~/.config/hypr/modules/keybinds.lua."
say ""
say "To uninstall, delete $BIN_DST and remove $HYPR_DST."
if [ -n "$backup_dir" ]; then
    say "To restore your previous configuration, move $backup_dir back"
    say "to $HYPR_DST."
fi
