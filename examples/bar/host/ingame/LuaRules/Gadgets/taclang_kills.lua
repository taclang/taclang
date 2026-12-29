-- SPDX-License-Identifier: GPL-2.0-or-later
--
-- Taclang kill reports for Beyond All Reason (Recoil engine). A widget hears of an enemy unit's death only when the
-- unit was in this player's sight (BAR's own gadget "Widget Events" forwards nothing else), so the Taclang host would
-- keep remembering enemies our units destroyed out of sight (a building killed by artillery or under radar only). This
-- unsynced gadget tells the bridge widget of every enemy unit this player's team destroyed out of its sight
-- (`Script.LuaUI.TaclangKill(unitID, unitDefID)`); the bridge passes them on as `gone` only when the host asked for
-- them (its config's `kills_gone`). It decides nothing and gives no order; it changes nothing in the synced game.
--
-- This file is part of the GPL-licensed in-game part of the Taclang BAR example (see ../../LICENSE.md).

if gadgetHandler:IsSyncedCode() then
	return
end

function gadget:GetInfo()
	return {
		name = "Taclang Kills",
		desc = "Tells the Taclang bridge of the enemy units this player's team destroyed out of its sight",
		author = "Taclang contributors",
		date = "2026",
		license = "GNU GPL, v2 or later",
		layer = 0,
		enabled = true,
	}
end

local spAreTeamsAllied = Spring.AreTeamsAllied
local spGetUnitLosState = Spring.GetUnitLosState
local spGetSpectatingState = Spring.GetSpectatingState

local myTeamID, myAllyTeamID, spec

local function refresh()
	myTeamID = Spring.GetLocalTeamID()
	myAllyTeamID = Spring.GetLocalAllyTeamID()
	spec = spGetSpectatingState()
end

function gadget:Initialize()
	refresh()
end

function gadget:PlayerChanged()
	refresh()
end

function gadget:UnitDestroyed(unitID, unitDefID, unitTeam, attUnitID, attUnitDefID, attTeamID)
	if spec or attTeamID == nil or attTeamID ~= myTeamID or spAreTeamsAllied(unitTeam, myTeamID) then
		return
	end
	-- in sight: the widget's own UnitDestroyed has it (BAR's "Widget Events")
	local los = spGetUnitLosState(unitID, myAllyTeamID, true)
	if los and los % 2 == 1 then
		return
	end
	-- only while a widget listens (an unbound global would spam errors)
	if Script.LuaUI("TaclangKill") then
		Script.LuaUI.TaclangKill(unitID, unitDefID)
	end
end
