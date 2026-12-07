-- Window decoration: rounding, blur, and inactive dimming.

local colors = require("modules.colors")

hl.config({
	decoration = {
		rounding = 10,

		blur = {
			enabled = true,
			xray = false,
			special = false,
			new_optimizations = true,
			size = 4,
			passes = 2,
			brightness = 1,
			noise = 0.006,
			contrast = 1.0,
			vibrancy = 0.30,
			vibrancy_darkness = 0.20,
			popups = true,
			popups_ignorealpha = 0.2,
			input_methods = true,
			input_methods_ignorealpha = 0.8,
		},

		shadow = {
			enabled = false,
			range = 50,
			offset = { 0, 4 },
			render_power = 4,
			color = colors.bg .. "33",
		},

		dim_inactive = true,
		dim_strength = 0.05,
		dim_special = 0.07,
	},
})
