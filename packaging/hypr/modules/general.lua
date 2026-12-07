-- modules/general.lua
--
-- Core compositor behavior: gaps, borders, the tiling layout, and
-- the module loads that belong to the general setup (gestures,
-- decoration, misc, input, animations, xwayland).

-- Workspace rules
hl.workspace_rule({
	workspace = "w[t1]",
	gaps_out = 10,
	gaps_in = 10,
	no_rounding = false,
	border_size = 2,
})
hl.workspace_rule({ workspace = "f[1]", gaps_out = 0, gaps_in = 0 })

require("modules.gestures")

local colors = require("modules.colors")

hl.config({
	general = {
		gaps_in = 5,
		gaps_out = 5,
		gaps_workspaces = 50,

		border_size = 2,

		-- Solid neutral border colors from the palette, no gradients.
		col = {
			active_border = colors.border_active,
			inactive_border = colors.border,
		},

		layout = "dwindle",
		resize_on_border = true,
		extend_border_grab_area = 15,
		allow_tearing = true,
	},

	dwindle = {
		preserve_split = true,
	},

	cursor = {
		no_hardware_cursors = true,
	},
})

require("modules.decoration")
require("modules.misc")
require("modules.input")
require("modules.animations")
require("modules.xwayland")
