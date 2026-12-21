-- Personal values for this configuration. The keybind module reads
-- its applications from here, so changing the terminal or the browser
-- is a one-line edit in this file only.

local home = os.getenv("HOME") or ""

return {
	main_mod = "SUPER",

	-- Basic applications
	fileManager = "nautilus",
	terminal = "kitty",
	browser = "firefox",
	monitor = "btop",

	-- The installed shell binary and the start menu command the
	-- keybinds call.
	shell = home .. "/.local/bin/jml-shell",
	menu = home .. "/.local/bin/jml-shell --toggle-start-menu",
}
