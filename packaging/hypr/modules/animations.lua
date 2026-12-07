-- modules/animations.lua
--
-- Animation curves and leaves. The whole layer family (layers,
-- layersIn, layersOut, fadeLayers, fadeLayersIn, fadeLayersOut) is
-- disabled on purpose: JML Shell animates its own panels from inside
-- its process, and a compositor layer animation on top of that
-- replays the surface fading and shrinking after the shell's own
-- motion has already finished. Window, fade, and workspace leaves
-- stay on.

hl.config({
	animations = {
		enabled = true,
	},
})

-- Curves

-- General smooth curve
hl.curve("smooth", {
	type = "bezier",
	points = {
		{ 0.16, 1.00 },
		{ 0.30, 1.00 },
	},
})

-- Fast entrance
hl.curve("fast", {
	type = "bezier",
	points = {
		{ 0.25, 1.00 },
		{ 0.50, 1.00 },
	},
})

-- Menu and layer fade
hl.curve("menu", {
	type = "bezier",
	points = {
		{ 0.10, 1.00 },
		{ 0.00, 1.00 },
	},
})

-- Snappy spring with a small visible overshoot
hl.curve("macos", {
	type = "spring",
	mass = 1,
	stiffness = 1000,
	dampening = 42,
})

-- Spring for move and resize, fluid with minimal wobble
hl.curve("macos-move", {
	type = "spring",
	mass = 1,
	stiffness = 900,
	dampening = 52,
})

-- Global

hl.animation({
	leaf = "global",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

-- Windows

hl.animation({
	leaf = "windows",
	enabled = true,
	speed = 1.5,
	spring = "macos",
	style = "popin 92%",
})

hl.animation({
	leaf = "windowsIn",
	enabled = true,
	speed = 1.5,
	spring = "macos",
	style = "popin 92%",
})

hl.animation({
	leaf = "windowsOut",
	enabled = true,
	speed = 1.5,
	spring = "macos",
	style = "popin 92%",
})

hl.animation({
	leaf = "windowsMove",
	enabled = true,
	speed = 2,
	spring = "macos-move",
	style = "slide",
})

-- Layers, disabled as explained at the top of this file

hl.animation({
	leaf = "layers",
	enabled = false,
	speed = 2,
	bezier = "smooth",
	style = "popin 90%",
})

hl.animation({
	leaf = "layersIn",
	enabled = false,
	speed = 2,
	bezier = "smooth",
	style = "popin 90%",
})

hl.animation({
	leaf = "layersOut",
	enabled = false,
	speed = 2,
	bezier = "smooth",
	style = "popin 90%",
})

hl.animation({
	leaf = "fadeLayers",
	enabled = false,
	speed = 2,
	bezier = "menu",
})

hl.animation({
	leaf = "fadeLayersIn",
	enabled = false,
	speed = 2,
	bezier = "menu",
})

hl.animation({
	leaf = "fadeLayersOut",
	enabled = false,
	speed = 2,
	bezier = "menu",
})

-- Fade

hl.animation({
	leaf = "fade",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadeIn",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadeOut",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadeSwitch",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadeDim",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadePopups",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadePopupsIn",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

hl.animation({
	leaf = "fadePopupsOut",
	enabled = true,
	speed = 2,
	bezier = "smooth",
})

-- Border

hl.animation({
	leaf = "border",
	enabled = true,
	speed = 5,
	bezier = "smooth",
})

hl.animation({
	leaf = "borderangle",
	enabled = false,
	speed = 8,
	bezier = "linear",
	style = "loop",
})

-- Workspaces

hl.animation({
	leaf = "workspaces",
	enabled = true,
	speed = 3,
	bezier = "smooth",
	style = "slide",
})

hl.animation({
	leaf = "workspacesIn",
	enabled = true,
	speed = 3,
	bezier = "smooth",
	style = "slide",
})

hl.animation({
	leaf = "workspacesOut",
	enabled = true,
	speed = 3,
	bezier = "smooth",
	style = "slide",
})

-- Special workspace

hl.animation({
	leaf = "specialWorkspace",
	enabled = true,
	speed = 3,
	bezier = "smooth",
	style = "slidevert",
})

hl.animation({
	leaf = "specialWorkspaceIn",
	enabled = true,
	speed = 3,
	bezier = "smooth",
	style = "slidevert",
})

hl.animation({
	leaf = "specialWorkspaceOut",
	enabled = true,
	speed = 3,
	bezier = "smooth",
	style = "slidevert",
})
