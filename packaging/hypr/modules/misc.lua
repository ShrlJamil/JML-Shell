-- Miscellaneous compositor switches.

hl.config({
	misc = {
		disable_hyprland_logo = true,
		disable_splash_rendering = true,
	},
})

hl.config({
	render = {
		-- Direct scanout: a fullscreen application (a video or a game)
		-- may present directly to the display, bypassing compositing
		-- on that output. Permissive only, Hyprland engages it per
		-- frame when the fullscreen buffer is display-compatible and
		-- composites as before when it is not.
		direct_scanout = 1,
	},
})
