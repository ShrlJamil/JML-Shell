<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-white.svg">
    <img src="assets/logo.svg" alt="JML Shell logo" width="120">
  </picture>
</p>

<h1 align="center">JML Shell</h1>

<p align="center">A native desktop shell for Hyprland, written in Rust with GTK 4.</p>

JML Shell is a complete desktop shell that runs as one compiled binary. It
provides the bar, the start menu, the control center, notifications, the lock
screen, and a full settings app, and it is built like a product rather than a
personal configuration. The pieces that a typical setup borrows from separate
daemons, such as the wallpaper engine, the color palette generator, the idle
manager, and the lock screen, are implemented inside the shell itself, so the
whole desktop is one program with one settings surface.

## Features

**Bar**

- Workspace widget with state-aware keycap badges, a task list, and a system tray
- Media chip with cover art, a scrolling title, and a live audio spectrum,
  opening into a full player popover
- Battery, microphone, and caps lock indicators, plus a clock with a calendar popover
- Four positions (bottom, top, left, right) with Attached, Float, and Island
  modes, adjustable height, icon size, and transparency

**Start menu**

- Fuzzy search across applications
- Categorized app grid, one-level file browsing, and clipboard history
- Power menu with instant keyboard shortcuts for shutdown, restart, suspend,
  hibernate, lock, and logout

**Control Center**

- Quick toggles and sliders for the everyday system controls
- Notification history with do not disturb, synthesized notification sounds,
  and low battery alerts at 20 and 10 percent

**Workspace overview**

- A snapshot of every workspace with its real windows, with drag and drop of
  windows between workspaces

**Lock screen and idle**

- A built-in lock screen on the ext-session-lock protocol with PAM
  authentication, showing the active wallpaper dimmed on every monitor
- Built-in idle management on ext-idle-notify with dim, lock, and suspend
  stages, plus a Caffeine mode that holds the system awake

**Wallpaper and theming**

- A built-in wallpaper engine with crossfade transitions
- A dynamic palette generated from the active wallpaper, with dark and light
  modes and a per-wallpaper accent color

**Settings**

- Appearance, Display, Bar, Sound, Icons, Clock and Date, Lock Screen, Quick
  Settings, and About, all as working pages
- The Display page arranges monitors on a drag and drop canvas and applies
  every change live, including mirror and extend layouts
- The Icons page switches the application icon pack in real time, with an
  optional accent tint

**Capture**

- Built-in screenshot capture for the screen, a window, or a region

## Design principles

- **Product first.** The design language is that of a shipping product, clean,
  neutral, and consistent. Solid colors, no decorative gradients on surfaces.
- **Features over novelty.** The layout is deliberately familiar. The
  differentiation is in features that are more capable and more practical than
  the usual shell widgets.
- **Native implementation.** No QML and no scripting framework. One compiled
  Rust program using GTK 4 and the Wayland layer-shell, session-lock, and
  idle-notify protocols directly.
- **Efficiency is a feature.** CPU and GPU usage are the priority metrics, and
  the shell stays event-driven wherever possible. Memory is watched against a
  strict budget, and features that idle while doing little are not acceptable.
- **As few external dependencies as possible.** Small pieces that other setups
  install as separate tools are absorbed into the shell instead.

## Status

JML Shell is in active development. The first public beta, v0.1.0-beta.1, is
in preparation. Releases are built by GitHub Actions in an Arch Linux
container and published from the PRODUCTION branch. Day-to-day development
happens on the DEVELOPMENT branch, which is the default branch of this
repository.

## Requirements

- Hyprland running on Wayland
- An Arch Linux based system for the prebuilt release binary, which is built
  against current Arch library versions
- The GTK 4 and gtk4-layer-shell runtime libraries
- No other bar or shell autostarting at the same time

Building from source additionally needs the Rust toolchain and the build
packages used by the release workflow, among them gtk4, gtk4-layer-shell,
clang, wayland, and pam.

## Setup

1. Download the latest release tarball from the Releases page and extract it.
2. Run the installer inside the extracted folder.

   ```sh
   ./install.sh
   ```

   The installer checks the machine and the runtime libraries, installs
   the companion tools hyprpicker and hyprsunset when they are missing,
   copies the binary to `~/.local/bin`, and installs the Hyprland
   configuration bundled with the shell. An existing `~/.config/hypr` is
   backed up to a timestamped folder next to it before anything is
   replaced, and the installer asks before installing any system package.
3. Restart Hyprland. The bundled configuration autostarts the shell, and
   no other bar or shell should be started together with it. Once the
   shell is running, its settings window opens with `jml-shell
   --settings`.

The bundled configuration is a complete setup in `~/.config/hypr`.
Personal values live in its `modules/state.lua` (terminal, browser,
file manager) and `modules/colors.lua`, and every keybind is listed in
`modules/keybinds.lua`.

To build from source instead, install the build dependencies shown in
`.github/workflows/release.yml`, then run `cargo build --release --locked`
and install the resulting binary the same way.
