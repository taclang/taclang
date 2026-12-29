-- SPDX-License-Identifier: GPL-2.0-or-later
-- Taclang BAR bridge: a small game archive that adds the Taclang widgets and one gadget on top of Beyond All Reason. It
-- depends on the exact BAR version it was made against; the start script names this archive ("Taclang BAR Bridge
-- 0.3.0") as the game, and the engine loads BAR underneath it.

return {
	name = "Taclang BAR Bridge",
	description = "Beyond All Reason with the Taclang bridge widget",
	-- The game's own short name, so BAR's code (config file names, game checks) behaves as in BAR.
	shortName = "BYAR",
	version = "0.3.0",
	game = "Beyond All Reason",
	shortGame = "BYAR",
	modtype = 1,
	depend = {
		"Beyond All Reason test-32368-452d1d6",
	},
}
