-- SPDX-License-Identifier: GPL-2.0-or-later
--
-- Taclang micro holds for Beyond All Reason (Recoil engine): carries out the holds the Taclang host's micro rules
-- decide (micro/repair.tacl in the host's folder), for our own team only. It decides nothing: the host says which unit
-- to hold, where, with which repairer, when the repairer repairs it and when the hold ends; this widget
--   * holds a unit: a move to the hold's point that replaces its queue (the queue saved), given again whenever another
--     order replaced it (that order saved instead), checked every `EVERY` frames;
--   * releases it: its saved queue given back, its repairer's repair of it taken out;
--   * gives a repairer the repair of its patient first, behind the repairs it has (one in front of another drops it);
--   * takes a repair out when the host drops the repairer.
--
-- The switch: on only while the bridge says the host's `config` asked for micro units; off it reads and orders nothing.
-- The bridge hands it the host's hold orders (WG.TaclangMicroHold.exec).
--
-- This file is part of the GPL-licensed in-game part of the Taclang BAR example (see ../../LICENSE.md).

function widget:GetInfo()
	return {
		name = "Taclang Micro Holds",
		desc = "Carries out the Taclang host's micro holds (retreat and repair) for this player's own units",
		author = "Taclang contributors",
		date = "2026",
		license = "GNU GPL, v2 or later",
		layer = 1,
		enabled = true,
	}
end

local VERSION = "taclang-micro-hold/0.1.1"

local spEcho = Spring.Echo
local spGetGameFrame = Spring.GetGameFrame
local spGetSpectatingState = Spring.GetSpectatingState
local spGetMyTeamID = Spring.GetMyTeamID
local spGetUnitCommands = Spring.GetUnitCommands
local spGiveOrderToUnit = Spring.GiveOrderToUnit
local spGetGroundHeight = Spring.GetGroundHeight
local spValidUnitID = Spring.ValidUnitID
local spGetUnitIsDead = Spring.GetUnitIsDead

local CMD_MOVE = CMD.MOVE
local CMD_REPAIR = CMD.REPAIR
local CMD_INSERT = CMD.INSERT
local CMD_REMOVE = CMD.REMOVE
local OPT_SHIFT = CMD.OPT_SHIFT

local EVERY = 3 -- frames between two hold checks

local on = false
local myTeam

local holds = {} -- unitID -> {px, pz, saved, rep, given}

--------------------------------------------------------------------------------
-- Orders: every order this widget gives is pending until its command reaches the unit (the bridge asks, so it does not
-- count them as its own)

local pend = {}

local function give(unitID, cmdID, params, options)
	spGiveOrderToUnit(unitID, cmdID, params, options or 0)
	local list = pend[unitID]
	if not list then
		list = {}
		pend[unitID] = list
	end
	list[#list + 1] = { cmd = cmdID, f = spGetGameFrame() }
end

local function prunePending(frame)
	for u, list in pairs(pend) do
		while list[1] and frame - list[1].f > 90 do
			table.remove(list, 1)
		end
		if #list == 0 then
			pend[u] = nil
		end
	end
end

local function queueCopy(unitID)
	local out = {}
	for _, c in ipairs(spGetUnitCommands(unitID, -1) or {}) do
		if not c.options.internal then
			out[#out + 1] = { id = c.id, params = c.params, coded = (c.options and c.options.coded) or 0 }
		end
	end
	return out
end

local function restoreQueue(unitID, saved)
	if not saved or #saved == 0 then
		return
	end
	for i, c in ipairs(saved) do
		local coded = c.coded or 0
		local hasShift = math.floor(coded / OPT_SHIFT) % 2 == 1
		if i == 1 and hasShift then
			coded = coded - OPT_SHIFT
		elseif i > 1 and not hasShift then
			coded = coded + OPT_SHIFT
		end
		give(unitID, c.id, c.params, coded)
	end
end

-- The repairer's repair of the patient (its tag), in its first few commands
local function repairTag(repID, patientID)
	for _, c in ipairs(spGetUnitCommands(repID, 4) or {}) do
		if c.id == CMD_REPAIR and c.params and c.params[1] == patientID and #c.params == 1 then
			return c.tag
		end
	end
	return nil
end

local function removeRepair(repID, patientID)
	if repID and spValidUnitID(repID) and not spGetUnitIsDead(repID) then
		local tag = repairTag(repID, patientID)
		if tag then
			spGiveOrderToUnit(repID, CMD_REMOVE, { tag }, 0)
		end
	end
end

local function moveTo(unitID, x, z)
	give(unitID, CMD_MOVE, { x, spGetGroundHeight(x, z), z }, 0)
end

local function headIsHoldMove(unitID, h)
	local c = (spGetUnitCommands(unitID, 1) or {})[1]
	if not c then
		return true -- arrived and waiting
	end
	return c.id == CMD_MOVE and c.params and math.abs((c.params[1] or 0) - h.px) < 8
		and math.abs((c.params[3] or 0) - h.pz) < 8
end

--------------------------------------------------------------------------------
-- The host's hold orders: micro_hold, micro_release, micro_repair, micro_drop, micro_step (the dodge's step);
-- micro_stamp is the host's own clock and carries nothing out

local function doHold(unitID, x, z, rep, frame)
	local h = holds[unitID]
	if h then
		-- a held unit: its new point and repairer (the host found one)
		h.px, h.pz, h.rep = x, z, rep
		-- not checked again in this frame: the engine shows the move only from a later frame on
		h.given = frame
		moveTo(unitID, x, z)
		return true
	end
	h = { saved = queueCopy(unitID), px = x, pz = z, rep = rep, given = frame }
	moveTo(unitID, x, z)
	holds[unitID] = h
	return true
end

local function doRelease(unitID)
	local h = holds[unitID]
	if not h then
		return false
	end
	removeRepair(h.rep, unitID)
	holds[unitID] = nil
	if spValidUnitID(unitID) and not spGetUnitIsDead(unitID) then
		restoreQueue(unitID, h.saved)
	end
	return true
end

-- The repairer repairs its patient first, behind the repairs it has (one in front of another drops the other)
local function doRepair(repID, patientID)
	local h = holds[patientID]
	if not h then
		return false
	end
	h.rep = repID
	local at = 0
	for _, c in ipairs(spGetUnitCommands(repID, 4) or {}) do
		if c.id ~= CMD_REPAIR then
			break
		end
		at = at + 1
	end
	give(repID, CMD_INSERT, { at, CMD_REPAIR, 0, patientID }, { "alt" })
	return true
end

local function doDrop(unitID, rep, why)
	local h = holds[unitID]
	if not h then
		return false
	end
	if why == "rep_unsafe" then
		removeRepair(h.rep or rep, unitID)
	end
	h.rep = nil
	return true
end

--------------------------------------------------------------------------------
-- What the bridge calls

WG.TaclangMicroHold = {
	-- on while the host's config asks for micro units
	configure = function(want)
		local was = on
		on = want and true or false
		if on and not was then
			spEcho("[TaclangMicro] " .. VERSION .. " on (the Taclang host's micro holds)")
		elseif was and not on then
			spEcho("[TaclangMicro] " .. VERSION .. " off")
		end
	end,
	active = function()
		return on
	end,
	held = function(unitID)
		return holds[unitID] ~= nil
	end,
	-- An order of this player reached the unit: whether it is one of ours (our oldest pending order with that command
	-- was given before the bridge's oldest one with it, `otherFrame`)
	claim = function(unitID, cmdID, otherFrame)
		local list = pend[unitID]
		if not list then
			return false
		end
		for i, p in ipairs(list) do
			if p.cmd == cmdID then
				if otherFrame == nil or p.f < otherFrame then
					table.remove(list, i)
					if #list == 0 then
						pend[unitID] = nil
					end
					return true
				end
				return false
			end
		end
		return false
	end,
	-- A host order: true when carried out, else false and why
	exec = function(order, unitID)
		if not on then
			return false, "the micro holds are off (no micro units configured)"
		end
		local frame = spGetGameFrame()
		local cmd = order.cmd
		if cmd == "micro_stamp" then
			return true
		elseif cmd == "micro_hold" then
			local x, z = tonumber(order.x), tonumber(order.z)
			if not x or not z then
				return false, "needs x and z"
			end
			return doHold(unitID, x, z, tonumber(order.target), frame)
		elseif cmd == "micro_release" then
			return doRelease(unitID) or false, "not held"
		elseif cmd == "micro_repair" then
			local p = tonumber(order.target)
			if not p then
				return false, "needs a target"
			end
			return doRepair(unitID, p) or false, "the target is not held"
		elseif cmd == "micro_drop" then
			return doDrop(unitID, tonumber(order.target), order.why) or false, "not held"
		elseif cmd == "micro_step" then
			-- the dodge: a move in front of the unit's queue
			local x, z = tonumber(order.x), tonumber(order.z)
			if not x or not z then
				return false, "needs x and z"
			end
			give(unitID, CMD_INSERT, { 0, CMD_MOVE, 0, x, spGetGroundHeight(x, z), z }, { "alt" })
			return true
		end
		return false, "unknown micro command " .. tostring(cmd)
	end,
}

--------------------------------------------------------------------------------
-- Call-ins

function widget:Initialize()
	if spGetSpectatingState() then
		widgetHandler:RemoveWidget(self)
		return
	end
	myTeam = spGetMyTeamID()
end

function widget:GameFrame(frame)
	if not on or frame % EVERY ~= 0 then
		return
	end
	prunePending(frame)
	-- someone else's order in front (the host's, a gadget's): kept to be given back, and the hold again. A hold given
	-- in this frame is not checked: the bridge carries the host's orders out in this frame before this widget (layer 0
	-- before layer 1), and the engine's queue shows a move only from a later frame on, so the check would save the old
	-- queue's head (for a hold moved to a new point: the move to the old point, which would then come back at the
	-- release instead of the unit's orders) and give the move twice.
	for unitID, h in pairs(holds) do
		if h.given ~= frame and spValidUnitID(unitID) and not spGetUnitIsDead(unitID) and not headIsHoldMove(unitID, h) then
			h.saved = queueCopy(unitID)
			moveTo(unitID, h.px, h.pz)
		end
	end
end

function widget:UnitDestroyed(unitID, unitDefID, unitTeam)
	if not on then
		return
	end
	local h = holds[unitID]
	if h then
		removeRepair(h.rep, unitID)
		holds[unitID] = nil
	end
	-- a repairer of ours died while it had a patient; its holds go on without it
	if unitTeam == myTeam then
		for _, o in pairs(holds) do
			if o.rep == unitID then
				o.rep = nil
			end
		end
	end
	pend[unitID] = nil
end

function widget:Shutdown()
	WG.TaclangMicroHold = nil
end
