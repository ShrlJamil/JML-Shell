-- modules/keybinds.lua
--
-- All keybinds of this configuration. Applications and the shell
-- path come from modules/state.lua. Shell features are bound to the
-- shell binary's own commands: the lock screen on SUPER+L, the power
-- menu on SUPER+X, the workspace overview on SUPER+TAB, the capture
-- tool on SUPER+SHIFT+A and Print, and the settings on SUPER+I.
--
-- There is deliberately no bind on the Super key alone. A bind whose
-- only key is Super never fires on current Hyprland, so the shell
-- detects a clean Super tap itself and opens the start menu.

local state = require("modules.state")

local main_mod = state.main_mod or "SUPER"
local terminal = state.terminal or "kitty"
local fileManager = state.fileManager or "nautilus"
local browser = state.browser or "firefox"
local monitor = state.monitor or "btop"
local menu = state.menu
local shell = state.shell

local function toggle_dynamic_float()
	local w = hl.get_active_window()

	if w ~= nil then
		if w.floating then
			hl.dispatch(hl.dsp.window.float({ action = "toggle" }))
		else
			local wide = 900
			local height = 550
			hl.dispatch(hl.dsp.window.float({ action = "toggle" }))
			hl.dispatch(hl.dsp.window.resize({ x = wide, y = height }))
			hl.dispatch(hl.dsp.window.center())
		end
	end
end

-- Applications

hl.bind(main_mod .. " + Return", hl.dsp.exec_cmd(terminal, { tile = true, fullscreen_state = "0 0" }))
hl.bind(main_mod .. " + E", hl.dsp.exec_cmd(fileManager))
hl.bind(main_mod .. " + W", hl.dsp.exec_cmd(browser))
hl.bind("CTRL + SHIFT + Escape", hl.dsp.exec_cmd(terminal .. " -e " .. monitor))
hl.bind(main_mod .. " + Space", hl.dsp.exec_cmd(menu))
hl.bind(main_mod .. " + R", hl.dsp.exec_cmd(menu))

-- Shell surfaces

hl.bind(main_mod .. " + L", hl.dsp.exec_cmd(shell .. " --lock"))
hl.bind(main_mod .. " + X", hl.dsp.exec_cmd(shell .. " --power-menu"))
hl.bind("SUPER + TAB", hl.dsp.exec_cmd(shell .. " --toggle-overview"))
hl.bind(main_mod .. " + I", hl.dsp.exec_cmd(shell .. " --settings"))
hl.bind(main_mod .. " + SHIFT + W", hl.dsp.exec_cmd(shell .. " --settings appearance"))
hl.bind(main_mod .. " + P", hl.dsp.exec_cmd(shell .. " --settings display"))
hl.bind(main_mod .. " + SHIFT + A", hl.dsp.exec_cmd(shell .. " --capture open"))
hl.bind(main_mod .. " + Print", hl.dsp.exec_cmd(shell .. " --capture screen"))
hl.bind("Print", hl.dsp.exec_cmd(shell .. " --capture screen"))

-- Window management

hl.bind(main_mod .. " + Q", hl.dsp.window.close())
hl.bind("ALT + F4", hl.dsp.window.close())
hl.bind(main_mod .. " + ALT + Space", toggle_dynamic_float)
hl.bind(main_mod .. " + F", hl.dsp.window.fullscreen(), { release = true })

-- Focus movement
hl.bind(main_mod .. " + Left", hl.dsp.focus({ direction = "l" }))
hl.bind(main_mod .. " + Right", hl.dsp.focus({ direction = "r" }))
hl.bind(main_mod .. " + Up", hl.dsp.focus({ direction = "u" }))
hl.bind(main_mod .. " + Down", hl.dsp.focus({ direction = "d" }))

-- Move windows
hl.bind(main_mod .. " + SHIFT + Left", hl.dsp.window.move({ direction = "l" }))
hl.bind(main_mod .. " + SHIFT + Right", hl.dsp.window.move({ direction = "r" }))
hl.bind(main_mod .. " + SHIFT + Up", hl.dsp.window.move({ direction = "u" }))
hl.bind(main_mod .. " + SHIFT + Down", hl.dsp.window.move({ direction = "d" }))

-- Mouse binds
hl.bind(main_mod .. " + mouse:272", hl.dsp.window.drag(), { mouse = true })
hl.bind(main_mod .. " + mouse:273", hl.dsp.window.resize(), { mouse = true })
hl.bind(main_mod .. " + mouse_up", hl.dsp.focus({ workspace = "r+1" }))
hl.bind(main_mod .. " + mouse_down", hl.dsp.focus({ workspace = "r-1" }))
hl.bind(main_mod .. " + mouse:275", toggle_dynamic_float)
hl.bind(main_mod .. " + mouse:276", hl.dsp.window.fullscreen())

-- Scratchpad (the special workspace)
hl.bind(main_mod .. " + S", hl.dsp.workspace.toggle_special(""))
hl.bind(main_mod .. " + SHIFT + S", hl.dsp.exec_cmd("hyprctl dispatch movetoworkspacesilent special"))

-- Session
hl.bind(main_mod .. " + SHIFT + L", hl.dsp.exec_cmd("systemctl suspend"))
hl.bind("CTRL + ALT + " .. main_mod .. " + SHIFT + Delete", hl.dsp.exec_cmd("systemctl poweroff"))

-- Workspace navigation, relative
hl.bind("CTRL + " .. main_mod .. " + Left", hl.dsp.focus({ workspace = "r-1" }))
hl.bind("CTRL + " .. main_mod .. " + Right", hl.dsp.focus({ workspace = "r+1" }))
hl.bind("CTRL + " .. main_mod .. " + Up", hl.dsp.focus({ workspace = "r-5" }))
hl.bind("CTRL + " .. main_mod .. " + Down", hl.dsp.focus({ workspace = "r+5" }))

hl.bind("CTRL + " .. main_mod .. " + SHIFT + Left", hl.dsp.window.move({ workspace = "r-1" }))
hl.bind("CTRL + " .. main_mod .. " + SHIFT + Right", hl.dsp.window.move({ workspace = "r+1" }))
hl.bind("CTRL + " .. main_mod .. " + SHIFT + Up", hl.dsp.window.move({ workspace = "r-5" }))
hl.bind("CTRL + " .. main_mod .. " + SHIFT + Down", hl.dsp.window.move({ workspace = "r+5" }))

-- Workspaces 1 to 10
for i = 1, 10 do
	local key = i % 10
	hl.bind(main_mod .. " + " .. key, hl.dsp.focus({ workspace = i }))
	hl.bind(main_mod .. " + SHIFT + " .. key, hl.dsp.window.move({ workspace = i }))
end

-- Hardware keys, routed through the shell so its OSD answers

hl.bind("XF86MonBrightnessUp", hl.dsp.exec_cmd(shell .. " --osd brightness-up"), { repeating = true })
hl.bind("XF86MonBrightnessDown", hl.dsp.exec_cmd(shell .. " --osd brightness-down"), { repeating = true })

hl.bind("XF86AudioMute", hl.dsp.exec_cmd(shell .. " --osd volume-mute"), { locked = true })
hl.bind(main_mod .. " + SHIFT + M", hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle"), { locked = true })

hl.bind("XF86AudioRaiseVolume", hl.dsp.exec_cmd(shell .. " --osd volume-up"), { locked = true, repeating = true })
hl.bind("XF86AudioLowerVolume", hl.dsp.exec_cmd(shell .. " --osd volume-down"), { locked = true, repeating = true })

-- Resize submap: SUPER+ALT+R, then arrows or HJKL resize the active
-- window in 15px steps, Escape or Return leaves the submap.

hl.bind(main_mod .. " + ALT + R", hl.dsp.submap("resize"))

hl.define_submap("resize", function()
	hl.bind("right", hl.dsp.window.resize({ x = 15, y = 0, relative = true }))
	hl.bind("l", hl.dsp.window.resize({ x = 15, y = 0, relative = true }))
	hl.bind("left", hl.dsp.window.resize({ x = -15, y = 0, relative = true }))
	hl.bind("h", hl.dsp.window.resize({ x = -15, y = 0, relative = true }))
	hl.bind("up", hl.dsp.window.resize({ x = 0, y = -15, relative = true }))
	hl.bind("k", hl.dsp.window.resize({ x = 0, y = -15, relative = true }))
	hl.bind("down", hl.dsp.window.resize({ x = 0, y = 15, relative = true }))
	hl.bind("j", hl.dsp.window.resize({ x = 0, y = 15, relative = true }))

	hl.bind("escape", hl.dsp.submap("reset"))
	hl.bind("return", hl.dsp.submap("reset"))
end)

-- Zoom escape: SUPER+Z leaves the Control Center Zoom tile's
-- magnifier mode by returning the zoom factor to 1.0.

hl.bind(main_mod .. " + Z", hl.dsp.exec_cmd("hyprctl eval \"hl.config({ cursor = { zoom_factor = 1.0, zoom_rigid = false } })\""))
