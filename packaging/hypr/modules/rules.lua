-- modules/rules.lua
--
-- Window and layer rules. Only the rules the shell itself depends
-- on and the generic ones ship here; application-specific rules are
-- yours to add.

-- Windows without a class and a title (for example XWayland drags)
-- get no blur.
hl.window_rule({
	name = "no-blur-empty",
	match = { class = "^()$", title = "^()$" },
	no_blur = true,
})

-- Every floating window gets a larger rounding than tiled windows.
hl.window_rule({
	name = "rounding-float",
	match = { float = true },
	rounding = 20,
})

-- Blur behind layer shell surfaces, the shell's panels among them.
hl.layer_rule({
	name = "gtk-layer-shell-ui",
	match = { namespace = "^(gtk-layer-shell)$" },
	blur = true,
	ignore_alpha = 0.19,
})

-- The shell's settings window is a real Hyprland client with its own
-- application id. It opens floating and centered like a settings
-- application instead of tiling across the workspace.
hl.window_rule({
	name = "jml-settings-float",
	match = { class = "^(dev\\.sahruljamil\\.JMLShell\\.Settings)$" },
	float = true,
	center = true,
	size = "1000 650",
})
