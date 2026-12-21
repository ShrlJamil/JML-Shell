#!/usr/bin/env bash
# JML Shell uninstaller
#
# Removes the shell binary and, after asking, restores the newest
# Hyprland configuration backup the installer made. Your shell
# settings and wallpaper under ~/.config/jml-shell and
# ~/.local/share/jml-shell are kept unless you say otherwise, so
# reinstalling later picks up where you left off.
#
# Like the installer, it refuses to run as root and never removes
# anything beyond the shell's own files without asking.

set -eu

BIN_DST="$HOME/.local/bin/jml-shell"
HYPR_DST="$HOME/.config/hypr"
MARKER=".jml-shell-installed"

say()  { printf '%s\n' "$*"; }
warn() { printf 'Warning: %s\n' "$*" >&2; }
die()  { printf 'Error: %s\n' "$*" >&2; exit 1; }

ask_yes() {
    [ -t 0 ] || return 1
    printf '%s [y/N] ' "$1"
    read -r answer || answer=""
    case "$answer" in
        y|Y|yes|YES) return 0 ;;
        *) return 1 ;;
    esac
}

if [ "$(id -u)" = "0" ]; then
    die "Do not run this uninstaller as root. The shell belongs to your normal user, run it without sudo."
fi

if pgrep -x jml-shell >/dev/null 2>&1; then
    if ask_yes "JML Shell is running. Stop it now?"; then
        pkill -x jml-shell || true
        say "Stopped JML Shell."
    else
        warn "JML Shell keeps running until it exits; the binary is removed underneath it."
    fi
fi

if [ -f "$BIN_DST" ]; then
    rm -f "$BIN_DST"
    say "Removed $BIN_DST"
else
    say "No binary at $BIN_DST; nothing to remove there."
fi

# The configuration is only touched when it is the one the
# installer put there, which the marker file proves. A
# configuration without the marker is the user's own and stays.
if [ -f "$HYPR_DST/$MARKER" ]; then
    newest_backup="$(ls -dt "$HOME"/.config/hypr.bak-* 2>/dev/null | head -n 1 || true)"
    if [ -n "$newest_backup" ]; then
        say "The bundled Hyprland configuration is installed, and a backup exists:"
        say "  $newest_backup"
        if ask_yes "Restore that backup as your Hyprland configuration?"; then
            # Move the bundled configuration aside first, so a
            # failed restore never leaves the user with neither.
            aside="$HYPR_DST.jml-uninstall-aside"
            rm -rf "$aside"
            mv "$HYPR_DST" "$aside"
            if mv "$newest_backup" "$HYPR_DST"; then
                rm -rf "$aside"
                say "Restored $newest_backup to $HYPR_DST"
            else
                mv "$aside" "$HYPR_DST"
                die "Could not restore $newest_backup; your configuration was left as it was."
            fi
        elif ask_yes "Remove the bundled configuration without restoring? Hyprland will generate a default one."; then
            rm -rf "$HYPR_DST"
            say "Removed $HYPR_DST"
        else
            say "Keeping the bundled configuration at $HYPR_DST"
        fi
    else
        if ask_yes "Remove the bundled Hyprland configuration at $HYPR_DST? Hyprland will generate a default one."; then
            rm -rf "$HYPR_DST"
            say "Removed $HYPR_DST"
        else
            say "Keeping the bundled configuration at $HYPR_DST"
        fi
    fi
else
    say "Your Hyprland configuration at $HYPR_DST was not installed by JML Shell; leaving it alone."
fi

if [ -d "$HOME/.config/jml-shell" ] || [ -d "$HOME/.local/share/jml-shell" ]; then
    if ask_yes "Also remove JML Shell settings and its bundled wallpaper?"; then
        rm -rf "$HOME/.config/jml-shell" "$HOME/.local/share/jml-shell"
        say "Removed JML Shell settings and wallpaper."
    else
        say "Kept JML Shell settings under ~/.config/jml-shell."
    fi
fi

say ""
say "JML Shell is uninstalled. Restart Hyprland to finish."
