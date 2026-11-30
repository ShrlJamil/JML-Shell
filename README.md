# JML Shell

A product-oriented desktop shell for Hyprland. Not a personal rice or a
config theme: JML Shell is built like an operating system layer that happens
to run on top of Hyprland, with sensible defaults meant to work for anyone,
not just its author.

## Direction

- **Layout** follows the proven bottom bar arrangement: a solid bar along the
  bottom edge with a launcher, window/task area, system tray, clock, a
  control center for quick settings, and a notifications area.
- **Product first.** The design language is that of a shipping commercial
  product: clean, neutral, and consistent. No concept-art styling.
- **Features over novelty.** The bar layout is deliberately conventional;
  the differentiation is in features that are more capable and more
  practical than the usual shell widgets.
- **Native implementation.** No QML or scripting-framework shell. The shell
  is a compiled native program; language and toolkit are being decided
  (Rust or C++, with GTK 4 as the leading UI candidate).
- **Efficiency is a feature.** CPU and GPU usage are the priority metrics.
  The shell is event-driven rather than polling-driven wherever possible.
  Memory usage matters, but a rich feature set may legitimately use memory;
  idle processes that do little are not acceptable.

## Status

Direction locked on 2026-11-30. No code yet: the next step is the feature
list and the technical foundation (language, toolkit, Wayland layer-shell
approach, IPC with Hyprland).

## Scope (planned)

- Bottom bar (launcher, tasks, tray, clock)
- Launcher with search
- Control center (quick toggles and sliders)
- Notification center
- System settings
- Session actions (lock, logout, power)

## License

To be decided.
