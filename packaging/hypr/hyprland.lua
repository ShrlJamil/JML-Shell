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

-- Display layout. Settings > Display persists the arrangement it
-- applies to monitors.lua next to this file; re-apply those specs
-- here so the layout survives restarts, and again whenever an
-- output is plugged or unplugged. Any connected output with no
-- saved spec (a monitor never seen before) falls through to the
-- empty-output rule: preferred mode, placed automatically to the
-- right, at scale 1, so a new display extends at full resolution
-- with no setup. Explicit specs always win over the fallback.
local function apply_layout()
    package.loaded["monitors"] = nil
    local ok, specs = pcall(require, "monitors")
    if ok and type(specs) == "table" then
        for _, spec in ipairs(specs) do
            hl.monitor(spec)
        end
    end
    hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })
end

apply_layout()
hl.on("monitor.added", apply_layout)
hl.on("monitor.removed", apply_layout)
