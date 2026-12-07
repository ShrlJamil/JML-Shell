-- JML Shell, bundled Hyprland configuration.
--
-- This is the configuration the installer places in ~/.config/hypr.
-- It is a complete, self-contained setup tuned for JML Shell: the
-- shell autostarts from modules/execs.lua, its settings window gets
-- its floating rule in modules/rules.lua, and the layer animation
-- family is off in modules/animations.lua because the shell animates
-- its own surfaces.
--
-- Personal values live in modules/state.lua (terminal, browser, file
-- manager) and modules/colors.lua (border and bar colors). Edit those
-- two files to make the setup yours.

require("modules.general")
require("modules.keybinds")
require("modules.env")
require("modules.execs")
require("modules.rules")

-- Any connected output that has no explicit rule anywhere gets its
-- preferred mode, placed automatically, at scale 1. Add your own
-- hl.monitor calls above this line for fixed multi-monitor layouts.
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })
