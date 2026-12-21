-- modules/execs.lua
--
-- Autostart, run once on the hyprland.start event. The shell is the
-- only desktop component started here: it brings its own bar, start
-- menu, notifications, lock screen, idle handling, and wallpaper
-- engine, so no other shell, bar, or notification daemon should be
-- started alongside it.

hl.on("hyprland.start", function()
	-- Session environment first, so applications started later know
	-- they run under Wayland.
	hl.exec_cmd("dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP")
	hl.exec_cmd("systemctl --user import-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP")

	-- The shell itself, by its installed path.
	local state = require("modules.state")
	hl.exec_cmd(state.shell)

	-- The default cursor theme and size.
	hl.exec_cmd("hyprctl setcursor Adwaita 24")

	-- Graphical authentication prompts need a polkit agent. Start
	-- Hyprland's own when it is installed; the guard keeps this
	-- silent on systems without it.
	hl.exec_cmd("sh -c 'command -v hyprpolkitagent >/dev/null && systemctl --user start hyprpolkitagent'")
end)
