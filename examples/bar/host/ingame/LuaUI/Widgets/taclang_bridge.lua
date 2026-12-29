-- SPDX-License-Identifier: GPL-2.0-or-later
--
-- Taclang bridge widget for Beyond All Reason (Recoil engine).
--
-- Runs in the LuaUI of the player whose team a Taclang program controls. It sends that team's state over a local TCP
-- connection to the separate Taclang host process and gives the orders the host sends back, through the same command
-- interface a human player uses (Spring.GiveOrderToUnit). PROTOCOL.md, beside the `ingame` folder, describes every
-- message, field and order (JSON lines, version 1).
--
-- This file is part of the GPL-licensed in-game part of the example (see ../../LICENSE.md); the Taclang host and the
-- language are separate programs with their own licences.
--
-- Configuration, from the start script's [MODOPTIONS] (all optional):
--   taclang_mode         "link" (default): talk to the host; "off": do nothing
--   taclang_host         host address, default 127.0.0.1
--   taclang_port         host TCP port, default 7801
--   taclang_every        frames between two state messages, default 30 (one game second)
--   taclang_lockstep     1: after each state, wait for the host's orders for it (default 0)
--   taclang_wait_ms      lockstep wait limit in milliseconds, default 2000
--   taclang_lag_max      > 0, with lockstep: from frame 900 on the game goes on while the host answers a state, for at
--                        most that many frames (never more than taclang_every - 5); no micro state is sent meanwhile,
--                        and a second line a game minute gives the orders' age. Absent or 0: the wait is at once
--   taclang_quit_frame   > 0: end the game (quitforce) at this frame, for tests
--   taclang_retries      connection attempts (every 150 frames) before the link is given up, default 10
--   taclang_keep_widgets 1: keep the game's player widgets that give units orders by themselves (default: they are
--                        turned off)
--
-- What it sends: `hello` once a connection; a `state` every taclang_every frames; where the host's `config` message
-- asks for them, smaller `micro` states between the states, only while there is something to tell (a fight, a hit, a
-- hurt micro unit) and in lockstep answered like a state; the map (`terrain`) once, when the host asks.
--
-- The order of this file: configuration, unit definitions, the terrain and our units' fire, metal spots, orders, the
-- full state, micro states, the link, the lag, the engine's call-ins.

function widget:GetInfo()
	return {
		name = "Taclang Bridge",
		desc = "Lets a separate Taclang process control this player's team over a local socket",
		author = "Taclang contributors",
		date = "2026",
		license = "GNU GPL, v2 or later",
		layer = 0,
		enabled = true,
		-- The real widget handler (game-archive widgets only), to turn off the player's automation widgets.
		handler = true,
	}
end

local BRIDGE = "taclang-bar-bridge/0.28.2"
local PROTOCOL_VERSION = 1

local spEcho = Spring.Echo
local spGetGameFrame = Spring.GetGameFrame
local spGetModOptions = Spring.GetModOptions
local spGetMyTeamID = Spring.GetMyTeamID
local spGetMyPlayerID = Spring.GetMyPlayerID
local spGetMyAllyTeamID = Spring.GetMyAllyTeamID
local spGetSpectatingState = Spring.GetSpectatingState
local spGetTeamUnits = Spring.GetTeamUnits
local spGetUnitDefID = Spring.GetUnitDefID
local spGetUnitPosition = Spring.GetUnitPosition
local spGetUnitHealth = Spring.GetUnitHealth
local spGetUnitTeam = Spring.GetUnitTeam
local spGetUnitIsBuilding = Spring.GetUnitIsBuilding
local spGetUnitCommandCount = Spring.GetUnitCommandCount
local spGetFactoryCommandCount = Spring.GetFactoryCommandCount
local spGetTeamResources = Spring.GetTeamResources
local spGetGameRulesParam = Spring.GetGameRulesParam
local spGetGroundHeight = Spring.GetGroundHeight
local spPos2BuildPos = Spring.Pos2BuildPos
local spTestBuildOrder = Spring.TestBuildOrder
local spGetUnitsInCylinder = Spring.GetUnitsInCylinder
local spGetUnitsInRectangle = Spring.GetUnitsInRectangle
local spGiveOrderToUnit = Spring.GiveOrderToUnit
local spSendCommands = Spring.SendCommands

local CMD_MOVE = CMD.MOVE
local CMD_FIGHT = CMD.FIGHT
local CMD_ATTACK = CMD.ATTACK
local CMD_STOP = CMD.STOP
local CMD_GUARD = CMD.GUARD
local CMD_REPAIR = CMD.REPAIR
local CMD_PATROL = CMD.PATROL
local CMD_RECLAIM = CMD.RECLAIM
local spGetFeaturePosition = Spring.GetFeaturePosition
local spClosestBuildPos = Spring.ClosestBuildPos
local spGetAllUnits = Spring.GetAllUnits
local spGetUnitAllyTeam = Spring.GetUnitAllyTeam
local spGetGaiaTeamID = Spring.GetGaiaTeamID
local spGetTeamStartPosition = Spring.GetTeamStartPosition
local spGetMapStartPositions = Spring.GetMapStartPositions
local spGetTeamAllyTeam = Spring.GetTeamAllyTeam
local spGetUnitVelocity = Spring.GetUnitVelocity
local spGetUnitWeaponState = Spring.GetUnitWeaponState
local spGetUnitCommands = Spring.GetUnitCommands
local spFindUnitCmdDesc = Spring.FindUnitCmdDesc
local spValidUnitID = Spring.ValidUnitID
local spGetUnitIsDead = Spring.GetUnitIsDead
local spGetUnitLastAttacker = Spring.GetUnitLastAttacker
local spGetUnitWeaponTarget = Spring.GetUnitWeaponTarget
local spGetUnitStates = Spring.GetUnitStates

-- The D-gun (the commander's manual-fire weapon) and the fire state
local CMD_MANUALFIRE = CMD.MANUALFIRE
local CMD_FIRE_STATE = CMD.FIRE_STATE

-- Resurrect, the unit states, and BAR's builder priority (a command of the game's, by its id)
local CMD_RESURRECT = CMD.RESURRECT
local CMD_MOVE_STATE = CMD.MOVE_STATE
local CMD_ONOFF = CMD.ONOFF
local CMD_REPEAT = CMD.REPEAT
local CMD_PRIORITY = 34571
-- Further commands, helpers and state of this widget stand in one table, because its main chunk is near Lua 5.1's limit
-- of 200 local variables. Here: the engine's WAIT, an aircraft's auto-repair level, and two reads of what this player
-- sees.
local bridge = { CMD_WAIT = CMD.WAIT, CMD_AUTOREPAIRLEVEL = CMD.AUTOREPAIRLEVEL,
	getUnitLosState = Spring.GetUnitLosState, isPosInRadar = Spring.IsPosInRadar, isPosInLos = Spring.IsPosInLos }
-- The game's WANT_CLOAK (the gadget unit_cloak.lua refuses the engine's CMD.CLOAK) and the engine's stockpile command
bridge.CMD_WANT_CLOAK = 37382
bridge.CMD_STOCKPILE = CMD.STOCKPILE
-- What an aircraft does when it is idle: 0 flies, 1 lands
bridge.CMD_IDLEMODE = CMD.IDLEMODE
-- The engine's transport commands
bridge.CMD_LOAD_UNITS = CMD.LOAD_UNITS
bridge.CMD_LOAD_ONTO = CMD.LOAD_ONTO
bridge.CMD_UNLOAD_UNITS = CMD.UNLOAD_UNITS
bridge.CMD_UNLOAD_UNIT = CMD.UNLOAD_UNIT
bridge.getTransporter = Spring.GetUnitTransporter
-- Further commands: the engine's, and the game's (its number where the table GameCMD is missing)
bridge.CMD_SELFD = CMD.SELFD
bridge.CMD_CAPTURE = CMD.CAPTURE
bridge.CMD_RESTORE = CMD.RESTORE
bridge.CMD_AREA_ATTACK = CMD.AREA_ATTACK
bridge.CMD_AREA_ATTACK_GROUND = (GameCMD and GameCMD.AREA_ATTACK_GROUND) or 39954
bridge.CMD_CANCEL_TARGET = (GameCMD and GameCMD.UNIT_CANCEL_TARGET) or 34924
bridge.CMD_TRAJECTORY = (GameCMD and GameCMD.SMART_TOGGLE) or 37384
bridge.CMD_STOP_PRODUCTION = (GameCMD and GameCMD.STOP_PRODUCTION) or 13923
bridge.selfdAsked = {}

-- The Taclang micro's hold widget where it is on, else nil.
function bridge.micro()
	local h = WG.TaclangMicroHold
	return h and h.active() and h or nil
end
local spGetAllFeatures = Spring.GetAllFeatures
local spGetFeatureDefID = Spring.GetFeatureDefID
local spGetFeatureResources = Spring.GetFeatureResources
local spGetFeatureResurrect = Spring.GetFeatureResurrect
local spValidFeatureID = Spring.ValidFeatureID
local spGetFactoryCommands = Spring.GetFactoryCommands
local spGetUnitCmdDescs = Spring.GetUnitCmdDescs

local CMD_INSERT = CMD.INSERT
local CMD_REMOVE = CMD.REMOVE
-- BAR's "set target" (a target a unit keeps while it moves; the game's unit_target_on_the_move gadget).
local CMD_SET_TARGET = (GameCMD and GameCMD.UNIT_SET_TARGET) or 34923

local function log(text)
	spEcho("[Taclang] " .. text)
end

local FPS = Game.gameSpeed -- simulation frames a second

--------------------------------------------------------------------------------
-- Configuration

local cfg = {}

-- This player's ally team as it was at the start, and the engine's gaia team (set in Initialize).
local myAllyTeam
local gaiaTeam

local function readConfig()
	local mo = spGetModOptions() or {}
	cfg.mode = mo.taclang_mode or "link"
	cfg.host = mo.taclang_host or "127.0.0.1"
	cfg.port = tonumber(mo.taclang_port) or 7801
	cfg.every = math.max(1, tonumber(mo.taclang_every) or 30)
	cfg.lockstep = tonumber(mo.taclang_lockstep or "0") == 1
	cfg.waitSeconds = (tonumber(mo.taclang_wait_ms) or 2000) / 1000
	cfg.lagMax = math.min(tonumber(mo.taclang_lag_max or "0") or 0, cfg.every - 5)
	cfg.quitFrame = tonumber(mo.taclang_quit_frame) or 0
	cfg.keepWidgets = tonumber(mo.taclang_keep_widgets or "0") == 1
	cfg.retries = math.max(1, tonumber(mo.taclang_retries) or 10)
end

--------------------------------------------------------------------------------
-- Unit definitions

local function round1(v)
	return math.floor(v * 10 + 0.5) / 10
end

local function isCommanderDef(ud)
	return ud.customParams.iscommander ~= nil
end

local function isExtractorDef(ud)
	return ud.extractsMetal > 0
end

-- Whether a weapon fires only when its owner is told to (the commander's D-gun: 99,999 a shot).
local function isManual(wd)
	return wd.manualFire or wd.type == "DGun"
end

-- Whether `name` is the weapon's one target category.
local function onlyCategory(w, name)
	return next(w.onlyTargets) == name and next(w.onlyTargets, name) == nil
end

-- A weapon's damage a second against the armour type `armour` (0: the default): a salvo's damage over its reload time.
-- A manual-fire weapon counts for none.
local function weaponDps(wd, armour)
	if isManual(wd) or wd.reload <= 0 then
		return 0
	end
	return wd.damages[armour] * wd.salvoSize * wd.projectiles / wd.reload
end

-- A weapon that can only hit targets in the water: a depth charge (target category "underwater" and none that takes in
-- the surface or the air) or a torpedo (its one target category is "nothover": ships and submarines, never land or
-- hovercraft).
local function waterOnly(w, wd)
	local only = w.onlyTargets
	if only.underwater then
		return not (only.surface or only.notsub or only.nothover or only.all or only.vtol)
	end
	return onlyCategory(w, "nothover") and (wd.type == "TorpedoLauncher" or wd.waterWeapon)
end

-- The aircraft's armour type (the engine's armour id of "vtol"; 0: the default armour).
bridge.vtolArmor = Game.armorTypes.vtol or 0

-- What a definition's weapons give, under the message's own names and not yet rounded: their count; the ground weapons
-- (neither for aircraft nor for the water alone), their damage a second and their longest range; the longest range of
-- all, of those that hit aircraft and of those for the water alone, and the damage a second of these and of the
-- weapons for aircraft alone; of the first ground weapon its reload time (seconds), shot speed (elmos a second),
-- whether it is a cannon (whose shot flies an arc) and its own gravity (elmos a second squared; 0: the map's); the
-- energy of the costliest shot; an anti-nuke's coverage and a nuclear missile's radius (nil: none); and the numbers of
-- the first ground and the first manual-fire weapon (`groundIndex`, `manualIndex`; nil: none).
local function weaponInfo(ud)
	local t = { weapons = #ud.weapons, ground_weapons = 0, range = 0, dps = 0, ground_range = 0, air_range = 0, air_dps = 0,
		water_range = 0, water_dps = 0, reload_time = 0, shot_speed = 0, ballistic = false, shot_gravity = 0,
		energy_per_shot = 0 }
	for i, w in ipairs(ud.weapons) do
		local wd, only = WeaponDefs[w.weaponDef], w.onlyTargets
		local airOnly = not wd.canAttackGround or onlyCategory(w, "vtol")
		-- an interceptor (anti-nuke) or a shield shoots no unit: it counts for no range but `range`
		local aims = wd.interceptor == 0 and not wd.isShield
		t.range = math.max(t.range, wd.range)
		t.energy_per_shot = math.max(t.energy_per_shot, wd.energyCost)
		if isManual(wd) then
			t.manualIndex = t.manualIndex or i
		end
		if wd.interceptor ~= 0 then
			t.intercept_range = t.intercept_range or wd.coverageRange
		elseif wd.targetable ~= 0 then
			-- (damageAreaOfEffect is in Lua already the radius; targetable and no interceptor: the game's own test)
			t.nuke_radius = t.nuke_radius or wd.damageAreaOfEffect
		end
		if aims and not airOnly and waterOnly(w, wd) then
			t.water_range = math.max(t.water_range, wd.range)
			t.water_dps = t.water_dps + weaponDps(wd, 0)
		else
			if airOnly then
				t.air_dps = t.air_dps + weaponDps(wd, bridge.vtolArmor)
			else
				t.ground_weapons = t.ground_weapons + 1
				t.dps = t.dps + weaponDps(wd, 0)
				if aims then
					t.ground_range = math.max(t.ground_range, wd.range)
					if not t.groundIndex then
						t.groundIndex = i
						t.reload_time = wd.reload
						-- elmos a second (a beam or lightning: at once, 100000)
						if wd.type == "BeamLaser" or wd.type == "LightningCannon" then
							t.shot_speed = 100000
						else
							t.shot_speed = wd.projectilespeed * FPS
						end
						t.ballistic = wd.type == "Cannon"
						t.shot_gravity = math.abs(wd.myGravity) * FPS * FPS
					end
				end
			end
			-- an empty list: a gap in the unit's weapon list, which the engine fills with an empty weapon
			if aims and (airOnly or only.vtol or only.notsub or only.all or next(only) == nil) then
				t.air_range = math.max(t.air_range, wd.range)
			end
		end
	end
	return t
end

local function defInfo(ud)
	local options = {}
	for i, optionID in ipairs(ud.buildOptions) do
		options[i] = UnitDefs[optionID].name
	end
	local w = weaponInfo(ud)
	local cp = ud.customParams
	local out = {
		name = ud.name,
		human = ud.translatedHumanName or ud.humanName or ud.name,
		metal = ud.metalCost,
		energy = ud.energyCost,
		build_time = ud.buildTime,
		max_hp = ud.health,
		speed = round1(ud.speed),
		builder = ud.isBuilder,
		factory = ud.isFactory,
		extractor = isExtractorDef(ud),
		commander = isCommanderDef(ud),
		build_options = options,
		weapons = w.weapons,
		ground_weapons = w.ground_weapons,
		range = round1(w.range),
		ground_range = round1(w.ground_range),
		air_range = round1(w.air_range),
		air = ud.canFly,
		water = ud.minWaterDepth > 0,
		geo = ud.needGeo,
		energy_make = round1(math.max(ud.energyMake, 0) + math.max(-ud.energyUpkeep, 0)),
		wind = round1(ud.windGenerator),
		-- its tidal generation rating (0: none)
		tidal = round1(ud.tidalGenerator),
		build_speed = round1(ud.buildSpeed),
		dps = round1(w.dps),
		-- the longest range of its weapons that hit only targets in the water, and their damage a second
		water_range = round1(w.water_range),
		water_dps = round1(w.water_dps),
		-- the least and the most water depth it may stand in (-10,000,000 and 10,000,000: no limit)
		min_water_depth = round1(ud.minWaterDepth),
		max_water_depth = round1(ud.maxWaterDepth),
		-- how far from the builder its builds, repairs and assists reach; 0 for a type that is no builder or a factory
		-- (the engine gives every definition 128)
		build_distance = (ud.isBuilder and not ud.isFactory) and round1(ud.buildDistance) or 0,
		-- the reload time of its first weapon that hits ground targets, seconds
		reload_time = round1(w.reload_time * 100) / 100,
		-- the shot speed of its first ground weapon, elmos a second (0: no ground weapon)
		shot_speed = round1(w.shot_speed),
		-- whether that weapon is a cannon, and its own gravity (0: the map's)
		ballistic = w.ballistic,
		shot_gravity = round1(w.shot_gravity),
		-- how far it sees
		sight = round1(ud.sightDistance),
		-- how far its sonar sees units under water
		sonar = round1(ud.sonarDistance),
		-- its radius
		radius = round1(ud.radius or 16),
		-- its movement class (none: it flies or does not move) and its model's height
		move = bridge.moveName(ud),
		height = round1(ud.height),
		-- its damage a second against aircraft (weapons that hit only aircraft, the aircraft's armour)
		air_dps = round1(w.air_dps),
		-- its radar's and its jammer's distance, and whether no radar shows it
		radar_range = round1(ud.radarDistance),
		jammer_range = round1(ud.radarDistanceJam),
		stealth = ud.stealth == true,
		-- the energy one shot of its costliest weapon takes
		energy_per_shot = round1(w.energy_per_shot),
		-- the energy a second a metal maker converts at most (0: no converter)
		converter_capacity = round1(tonumber(cp.energyconv_capacity) or 0),
		-- its anti-nuke's coverage and its nuclear missile's radius (0: none)
		intercept_range = round1(w.intercept_range or 0),
		nuke_radius = round1(w.nuke_radius or 0),
		-- what the engine's transport test reads of a unit: its mass, its footprint in squares of 16 elmos, and whether
		-- no transport may take it
		mass = round1(ud.mass),
		foot = math.floor(ud.xsize / 2),
		no_transport = ud.cantBeTransported and true or nil,
	}
	if ud.isTransport then
		out.transport = { ud.transportCapacity or 0, round1(ud.transportMass or 0), round1(ud.minTransportMass or 0),
			ud.transportSize or 0, ud.minTransportSize or 0 }
	end
	return out
end

-- Definitions already described to the host in this connection.
local sentDefs = {}

local function addDef(defs, defID)
	if sentDefs[defID] then
		return
	end
	sentDefs[defID] = true
	local ud = UnitDefs[defID]
	defs[#defs + 1] = defInfo(ud)
	for _, optionID in ipairs(ud.buildOptions) do
		addDef(defs, optionID)
	end
end

--------------------------------------------------------------------------------
-- The terrain and our units' fire

-- A definition's movement class (the engine's move definition's name; nil: it flies or does not move).
function bridge.moveName(ud)
	if ud.canFly then
		return nil
	end
	-- (a definition that does not move has an empty table)
	local name = ud.moveDef.name
	return name ~= "" and name or nil
end

-- Every movement class of the game, by name: {name, family (0 tracked or wheeled, 1 legged, 2 hovering, 3 floating),
-- max_slope (the engine's slope measure), depth, xsize, zsize, submerged (whether it moves under water)}, sorted by
-- name.
function bridge.moveClasses()
	local seen, out = {}, {}
	for _, ud in pairs(UnitDefs) do
		local name = bridge.moveName(ud)
		if name and not seen[name] then
			seen[name] = true
			local md = ud.moveDef
			out[#out + 1] = { name = name, family = md.smClass or 0, max_slope = md.maxSlope or 1,
				depth = md.depth or 0, xsize = md.xsize or 1, zsize = md.zsize or 1, submerged = md.isSubmarine }
		end
	end
	table.sort(out, function(a, b)
		return a.name < b.name
	end)
	return out
end

-- The `terrain` message (one JSON line; PROTOCOL.md says what each row holds) in cells of about `cellAsked` elmos (16 x
-- k, k >= 1). The heightmap's vertices are 8 elmos apart; a cell of 16 x k elmos holds 2k x 2k squares and the slope
-- map's k x k.
function bridge.terrainLine(cellAsked, frame)
	local t0 = Spring.GetTimer()
	local floor, ceil, max = math.floor, math.ceil, math.max
	local k = max(1, floor((tonumber(cellAsked) or 16) / 16 + 0.5))
	local cell, sqs = 16 * k, 2 * k
	local mx, mz = Game.mapSizeX, Game.mapSizeZ
	local nx, nz = floor(mx / cell), floor(mz / cell)
	local nvx = nx * sqs + 1
	local gh, gn = spGetGroundHeight, Spring.GetGroundNormal
	-- the terrain types that stop a family: bits 1 tracked, 2 legged, 4 hovering, 8 floating
	local blockOf, anyBlock = {}, false
	for i = 0, 255 do
		local _, _, _, tank, kbot, hover, ship = Spring.GetTerrainTypeData(i)
		if type(tank) == "number" then
			local b = (tank <= 0 and 1 or 0) + ((kbot or 1) <= 0 and 2 or 0) + ((hover or 1) <= 0 and 4 or 0)
				+ ((ship or 1) <= 0 and 8 or 0)
			if b > 0 then
				blockOf[i] = b
				anyBlock = true
			end
		end
	end
	local function vrow(vz)
		local z, r = math.min(vz * 8, mz), {}
		for vx = 0, nvx - 1 do
			r[vx + 1] = gh(math.min(vx * 8, mx), z)
		end
		return r
	end
	local H, LO, HI, S, B = {}, {}, {}, {}, {}
	local rows = { [0] = vrow(0) }
	for cz = 0, nz - 1 do
		for j = 1, sqs do
			rows[j] = vrow(cz * sqs + j)
		end
		local hr, lr, ir, sr, br = {}, {}, {}, {}, {}
		for cx = 0, nx - 1 do
			local x0 = cx * sqs + 1
			local lo, hi = math.huge, -math.huge
			for j = 0, sqs - 1 do
				local ra, rb = rows[j], rows[j + 1]
				for i = 0, sqs - 1 do
					local a, b, c, d = ra[x0 + i], ra[x0 + i + 1], rb[x0 + i], rb[x0 + i + 1]
					local m = max(a, b, c, d)
					if m < lo then
						lo = m
					end
					if m > hi then
						hi = m
					end
				end
			end
			local s, bits = 0, 0
			for j = 0, k - 1 do
				for i = 0, k - 1 do
					local px, pz = cx * cell + i * 16 + 8, cz * cell + j * 16 + 8
					local _, _, _, sl = gn(px, pz)
					if sl and sl > s then
						s = sl
					end
					if anyBlock then
						local _, _, tt = Spring.GetGroundInfo(px, pz)
						bits = math.bit_or(bits, blockOf[tt or -1] or 0)
					end
				end
			end
			hr[cx + 1] = floor(rows[k][x0 + k] + 0.5)
			lr[cx + 1] = floor(lo)
			ir[cx + 1] = ceil(hi)
			sr[cx + 1] = ceil(s * 1000)
			br[cx + 1] = bits
		end
		H[cz + 1] = "[" .. table.concat(hr, ",") .. "]"
		LO[cz + 1] = "[" .. table.concat(lr, ",") .. "]"
		HI[cz + 1] = "[" .. table.concat(ir, ",") .. "]"
		S[cz + 1] = "[" .. table.concat(sr, ",") .. "]"
		if anyBlock then
			B[cz + 1] = "[" .. table.concat(br, ",") .. "]"
		end
		rows[0] = rows[sqs]
	end
	local ms = Spring.DiffTimers(Spring.GetTimer(), t0) * 1000
	local parts = { '{"v":', PROTOCOL_VERSION, ',"type":"terrain","frame":', frame, ',"cell":', cell, ',"nx":', nx,
		',"nz":', nz, ',"water_damage":', Game.waterDamage, ',"classes":', Json.encode(bridge.moveClasses()),
		',"h":[', table.concat(H, ","), '],"lo":[', table.concat(LO, ","), '],"hi":[', table.concat(HI, ","),
		'],"s":[', table.concat(S, ","), ']' }
	if anyBlock then
		parts[#parts + 1] = ',"b":[' .. table.concat(B, ",") .. ']'
	end
	parts[#parts + 1] = string.format(',"ms":%.1f}', ms)
	return table.concat(parts), nx, nz, cell, ms
end

-- Our units' fire since the last full state: per unit, each weapon's last reload frame seen and the experience seen;
-- per definition, the number of its weapons. A widget is told of no damage to an enemy's units; the experience a unit
-- gains, which the engine gives only for damage dealt to an enemy, stands for it.
bridge.fireReload, bridge.fireXp, bridge.fireWeapons = {}, {}, {}

-- Appends the unit's entry to `out` where it fired or gained experience since the last full state. `shots` comes from
-- each weapon's reload clock: right while it fires as often as it can, too high where it paused between two shots;
-- `last` is the frame of its last firing.
function bridge.fireOf(unitID, defID, ud, out)
	local nw = bridge.fireWeapons[defID]
	if nw == nil then
		nw = #ud.weapons
		bridge.fireWeapons[defID] = nw
	end
	if nw == 0 then
		return
	end
	local since = bridge.lastFullFrame or -1
	local shots, last = 0, nil
	local prev = bridge.fireReload[unitID]
	if not prev then
		prev = {}
		bridge.fireReload[unitID] = prev
	end
	for w = 1, nw do
		local r = spGetUnitWeaponState(unitID, w, "reloadFrame")
		if type(r) == "number" and r ~= prev[w] then
			local rf = math.max(1, math.floor((tonumber(spGetUnitWeaponState(unitID, w, "reloadTimeXP")) or 0) * FPS + 0.5))
			local shot = r - rf
			if shot > since then
				-- the first firing of the window came at the earliest when the weapon was ready again, or after the last
				-- state; the later ones at least a reload apart
				local first = math.max(prev[w] or (since + 1), since + 1)
				shots = shots + 1 + math.max(0, math.floor((shot - first) / rf))
				if not last or shot > last then
					last = shot
				end
			end
			prev[w] = r
		end
	end
	local gained = 0
	local xp = Spring.GetUnitExperience(unitID)
	if type(xp) == "number" then
		gained = xp - (bridge.fireXp[unitID] or 0)
		bridge.fireXp[unitID] = xp
	end
	if shots > 0 or gained > 1e-9 then
		out[#out + 1] = { unit = unitID, shots = shots, last = last,
			xp = gained > 1e-9 and tonumber(string.format("%.6g", gained)) or nil }
	end
end

--------------------------------------------------------------------------------
-- Metal spots

local metalSpots -- { {x=, z=, worth=, edge=}, ... }

-- A spot's `edge`: the largest distance from its middle (whole elmos) within which an extractor ordered at any place
-- still takes at least 99.9 % of its metal where the engine's build grid puts it (multiples of 16, for its footprint of
-- 4 x 4), taking each metal square of 16 elmos whose middle lies within the map's extractor radius; the spot's squares
-- are those within 100 of its middle. 0: not read; at least 1 where read.
local function edgeOf(spot)
	local radius = Game.extractorRadius
	if not (radius > 0) then
		return 0
	end
	local squares, full = {}, 0
	local nx, nz = Game.mapSizeX / 16, Game.mapSizeZ / 16
	for mz = math.max(0, math.floor((spot.z - 100) / 16)), math.min(nz - 1, math.floor((spot.z + 100) / 16)) do
		for mx = math.max(0, math.floor((spot.x - 100) / 16)), math.min(nx - 1, math.floor((spot.x + 100) / 16)) do
			local cx, cz = (mx + 0.5) * 16, (mz + 0.5) * 16
			if (cx - spot.x) ^ 2 + (cz - spot.z) ^ 2 < 10000 then
				local metal = Spring.GetMetalAmount(mx, mz) or 0
				if metal > 0 then
					squares[#squares + 1] = { cx, cz, metal }
					full = full + metal
				end
			end
		end
	end
	if full <= 0 then
		return 0
	end
	-- the places of the grid, each with the distance of the nearest place ordered that lands on it (within 8 in x and
	-- z of it), nearest first, up to the first that takes less
	local places, n = {}, math.floor((radius + 100) / 16)
	local bx, bz = math.floor(spot.x / 16 + 0.5) * 16, math.floor(spot.z / 16 + 0.5) * 16
	for i = -n, n do
		for j = -n, n do
			local x, z = bx + 16 * i, bz + 16 * j
			local dx = math.max(0, math.abs(x - spot.x) - 8)
			local dz = math.max(0, math.abs(z - spot.z) - 8)
			places[#places + 1] = { math.sqrt(dx * dx + dz * dz), x, z }
		end
	end
	table.sort(places, function(a, b)
		return a[1] < b[1]
	end)
	for _, p in ipairs(places) do
		local got = 0
		for _, s in ipairs(squares) do
			if (s[1] - p[2]) ^ 2 + (s[2] - p[3]) ^ 2 < radius * radius then
				got = got + s[3]
			end
		end
		if got < 0.999 * full then
			return math.max(1, math.ceil(p[1]) - 1)
		end
	end
	return math.ceil(places[#places][1]) - 1
end

local function loadMetalSpots()
	local spots = {}
	local count = spGetGameRulesParam("mex_count") or -1
	for i = 1, count do
		local x = spGetGameRulesParam("mex_x" .. i)
		local z = spGetGameRulesParam("mex_z" .. i)
		if x and z then
			spots[#spots + 1] = { x = x, z = z, worth = spGetGameRulesParam("mex_metal" .. i) or 0 }
		end
	end
	if #spots == 0 and WG.resource_spot_finder and type(WG.resource_spot_finder.metalSpotsList) == "table" then
		for _, s in ipairs(WG.resource_spot_finder.metalSpotsList) do
			spots[#spots + 1] = { x = s.x, z = s.z, worth = s.worth or 0 }
		end
	end
	for _, s in ipairs(spots) do
		s.edge = edgeOf(s)
	end
	return spots
end

-- The extractor this team builds (the first one its commander can build), for free-spot tests.
local extractorDefID

local function findExtractorDef(units)
	for _, unitID in ipairs(units) do
		local ud = UnitDefs[spGetUnitDefID(unitID)]
		if ud and isCommanderDef(ud) then
			for _, optionID in ipairs(ud.buildOptions) do
				if isExtractorDef(UnitDefs[optionID]) then
					return optionID
				end
			end
		end
	end
	return nil
end

-- Snapped build position of `defID` near (x, z), and whether something blocks it.
local function buildPosition(defID, x, z, facing)
	local bx, by, bz = spPos2BuildPos(defID, x, spGetGroundHeight(x, z), z, facing)
	local free = spTestBuildOrder(defID, bx, by, bz, facing) > 0
	return bx, by, bz, free
end

-- How near to a spot's middle an extractor counts as taking the spot, in elmos: the map's extractor radius where that
-- is at most 64 (the extractor's own square), else 0.85 of it, but at least 64. Extractors are often built well beside
-- the middle.
bridge.takenRadius = math.max(0.85 * Game.extractorRadius, math.min(Game.extractorRadius, 64))

-- Whether an extractor, ours or an enemy one in sight, takes the spot.
function bridge.extractorAt(spot)
	for _, unitID in ipairs(spGetUnitsInCylinder(spot.x, spot.z, bridge.takenRadius) or {}) do
		local ud = UnitDefs[spGetUnitDefID(unitID) or -1]
		if ud and isExtractorDef(ud) then
			return true
		end
	end
	return false
end

-- A spot is free when no extractor takes it and one can be built on its middle or, with the middle blocked, beside it
-- (bridge.besideSpot; that answer is kept for bridge.BESIDE_FRAMES frames).
bridge.BESIDE_FRAMES = 150

local function spotIsFree(spot)
	if bridge.extractorAt(spot) then
		return false
	end
	if extractorDefID then
		local _, _, _, free = buildPosition(extractorDefID, spot.x, spot.z, 0)
		if not free then
			local frame = spGetGameFrame()
			if not spot.besideFrame or frame - spot.besideFrame >= bridge.BESIDE_FRAMES then
				spot.besideFrame = frame
				spot.beside = bridge.besideSpot(nil, extractorDefID, spot, 0) ~= nil
			end
			return spot.beside
		end
	end
	return true
end

--------------------------------------------------------------------------------
-- Orders

-- Orders given and not yet seen by the simulation. An order a widget gives travels through the network, stamped with
-- the frame the engine's server has reached, and the server runs ahead of this client, the more the faster the game
-- runs. So the order reaches the unit some frames later (at an uncapped speed up to hundreds), often after the next
-- state was taken. Until then it counts in the unit's `queue` (and in `pending`): a unit that only seems idle would be
-- ordered again, and the later order would replace the first when both arrive.
--   * An order is pending until the UnitCommand call-in reports that command (the same command id) for the unit; the
--     orders other widgets give our units end none of ours.
--   * After each orders message that gave an order the bridge sends a marker through the same network path
--     (Spring.SendLuaUIMsg). It comes back (RecvLuaMsg) after the simulation has handled every order sent before it, so
--     an order still pending then was dropped by the game (a gadget's AllowCommand said no) and is reported as
--     `order_rejected` ("the game dropped the order").
--   * Only while no marker has come back (a game without LuaUI messages) an order stops counting after
--     PENDING_FRAMES_MAX frames.
--   * Each order's lag (the frames from giving it to its UnitCommand) goes to the host in the next message (`lag`).
local PENDING_FRAMES_MAX = 900
local MARK_PREFIX = "taclang_mark:"
local pendingOrders = {} -- unitID -> its pending orders, oldest first (giveOrder fills their fields)
local myPlayerID
local reportedLag = false
local markSeq = 0 -- markers sent
local marksSeen = false -- a marker came back: the game passes them (no time limit then)
local lastMarkSeen = 0
local unmarked = false -- an order was given since the last marker
local applyingIndex -- the 1-based index of the order being applied in its message, and its command
local applyingName

-- The lags of the orders that reached the simulation since the last message: count, sum, max, within 3 and 30 frames.
local lagAcc = { n = 0, sum = 0, max = 0, le3 = 0, le30 = 0 }
-- The game minute's, for the log line every game minute.
local lagTotal = { n = 0, sum = 0, max = 0, le3 = 0, le30 = 0 }

local function logLag(frame)
	local t = lagTotal
	if t.n > 0 then
		log(string.format("f%d order lag over the last minute: %d orders, mean %.1f frames, max %d, within 3 frames %d%%, "
			.. "within 30 %d%%", frame, t.n, t.sum / t.n, t.max, math.floor(100 * t.le3 / t.n + 0.5),
			math.floor(100 * t.le30 / t.n + 0.5)))
	end
	lagTotal = { n = 0, sum = 0, max = 0, le3 = 0, le30 = 0 }
end

local function addLag(acc, lag)
	acc.n = acc.n + 1
	acc.sum = acc.sum + lag
	if lag > acc.max then
		acc.max = lag
	end
	if lag <= 3 then
		acc.le3 = acc.le3 + 1
	end
	if lag <= 30 then
		acc.le30 = acc.le30 + 1
	end
end

local function takeLag()
	if lagAcc.n == 0 then
		return nil
	end
	local out = lagAcc
	lagAcc = { n = 0, sum = 0, max = 0, le3 = 0, le30 = 0 }
	return out
end

-- The `ack` of the orders message being applied: a refusal names the message its order came in.
local currentAck

-- The place of the build last given to each of our mobile builders without `queue`, while it is not finished: unitID ->
-- {defID, x, z, hx, hz} (the snapped centre and half the footprint, in elmos). The engine's own search sees only what
-- stands, so without these two builders would be sent to the same free place and the later order dropped. An order that
-- replaces the unit's queue ends its entry; a new build order sets it again.
local reservedPlaces = {}

local function giveOrder(unitID, cmdID, params, opts)
	-- whether this order empties the queue it arrives at (an insert, a WAIT or a queued order does not)
	local replaces = cmdID ~= CMD_INSERT and cmdID ~= bridge.CMD_WAIT and opts[1] ~= "shift"
	if replaces then
		reservedPlaces[unitID] = nil
	end
	spGiveOrderToUnit(unitID, cmdID, params, opts)
	local list = pendingOrders[unitID]
	if not list then
		list = {}
		pendingOrders[unitID] = list
	end
	-- x, z and replaces are for bridge.queueHolds: a build's place, and whether this order empties the queue it arrives at
	list[#list + 1] = { frame = spGetGameFrame(), cmd = cmdID, mark = markSeq + 1, ack = currentAck,
		index = applyingIndex, name = applyingName, x = params[1], z = params[3], replaces = replaces }
	unmarked = true
end

-- The number of the unit's orders still pending at `frame`. Without markers (none came back yet) an order stops
-- counting after PENDING_FRAMES_MAX.
local function pendingCount(unitID, frame)
	local list = pendingOrders[unitID]
	if not list then
		return 0
	end
	if not marksSeen then
		while list[1] and frame - list[1].frame >= PENDING_FRAMES_MAX do
			table.remove(list, 1)
		end
	end
	if #list == 0 then
		pendingOrders[unitID] = nil
		return 0
	end
	return #list
end

-- Whether the unit is there: a valid id and not dead.
local function alive(unitID)
	return spValidUnitID(unitID) and not spGetUnitIsDead(unitID)
end

-- Whether the unit has this command.
local function has(unitID, cmdID)
	return spFindUnitCmdDesc(unitID, cmdID) ~= nil
end

local events = {}

local function pushEvent(e)
	events[#events + 1] = e
end

-- Whether the unit has a command of this id in its queue (the first 32). A unit that is gone, or a factory, is not
-- looked at and taken as yes.
local function hasCommand(unitID, cmdID)
	if not alive(unitID) then
		return true
	end
	local ud = UnitDefs[spGetUnitDefID(unitID) or -1]
	if not ud or ud.isFactory then
		return true
	end
	local cmds = spGetUnitCommands(unitID, 32)
	if not cmds then
		return true
	end
	for _, c in ipairs(cmds) do
		if c.id == cmdID or (cmdID == CMD_INSERT and c.id == CMD_MOVE) then
			return true
		end
	end
	return false
end

-- After the orders of one message: a marker through the same network path, when an order was given.
local spSendLuaUIMsg = Spring.SendLuaUIMsg

local function sendMarker()
	if not unmarked then
		return
	end
	unmarked = false
	markSeq = markSeq + 1
	spSendLuaUIMsg(MARK_PREFIX .. markSeq, "a")
end

-- Marker `n` came back: every order given before it has been handled by the simulation. An order of an earlier batch
-- still pending was dropped by the game.
local function markerBack(n)
	if not marksSeen then
		log(string.format("markers come back: the first at frame %d", spGetGameFrame()))
	end
	marksSeen = true
	if n <= lastMarkSeen then
		return
	end
	lastMarkSeen = n
	for unitID, list in pairs(pendingOrders) do
		local i = 1
		while list[i] do
			local p = list[i]
			if p.mark <= n then
				table.remove(list, i)
				-- A gadget may take an order and give the unit another one for it (from synced code, which does not end
				-- a pending order): only an order whose command the unit does not have is reported.
				if not hasCommand(unitID, p.cmd) then
					pushEvent({ type = "order_rejected", order = p.index or 0, unit = unitID, cmd = p.name or tostring(p.cmd),
						reason = "the game dropped the order", ack = p.ack })
					log(string.format("order %s (%s for unit %d, given at frame %d) dropped by the game", tostring(p.index),
						tostring(p.name), unitID, p.frame))
				end
			else
				i = i + 1
			end
		end
		if #list == 0 then
			pendingOrders[unitID] = nil
		end
	end
end

local function reject(index, order, reason)
	pushEvent({ type = "order_rejected", order = index, unit = order.unit, cmd = order.cmd, reason = reason,
		ack = currentAck })
	log("order " .. index .. " (" .. tostring(order.cmd) .. " for unit " .. tostring(order.unit) .. ") rejected: " .. reason)
end

-- An order not given because giving it would do harm: only logged (no `order_rejected`, which the host takes for a bad
-- place and drops the builder's ordered builds).
function bridge.hold(index, order, reason)
	log("order " .. index .. " (" .. tostring(order.cmd) .. " for unit " .. tostring(order.unit) .. ") held: " .. reason)
end

-- Whether the unit's queue will hold this build once our orders on their way have arrived: the engine takes a second
-- queued copy as "cancel".
function bridge.queueHolds(unitID, cmdID, x, z)
	local list = pendingOrders[unitID] or {}
	for i = #list, 1, -1 do
		local p = list[i]
		if p.cmd == cmdID and p.x and math.abs(p.x - x) < 8 and math.abs(p.z - z) < 8 then
			return true
		end
		if p.replaces then
			return false
		end
	end
	for _, c in ipairs(spGetUnitCommands(unitID, 32) or {}) do
		if c.id == cmdID and c.params[1] and math.abs(c.params[1] - x) < 8 and math.abs(c.params[3] - z) < 8 then
			return true
		end
	end
	return false
end

-- Half the footprint of a building in elmos along x and z, turned by its facing (1 and 3: east and west).
local function halfFootprint(defID, facing)
	local ud = UnitDefs[defID]
	local hx, hz = ud.xsize * 4, ud.zsize * 4
	if facing == 1 or facing == 3 then
		hx, hz = hz, hx
	end
	return hx, hz
end

-- Drops the places whose builder is gone or no longer has the build (finished, replaced or dropped); one whose order
-- is still on its way to the simulation stays.
local function pruneReservedPlaces(frame)
	for unitID, r in pairs(reservedPlaces) do
		local keep = alive(unitID)
		if keep and pendingCount(unitID, frame) == 0 then
			keep = hasCommand(unitID, -r.defID)
		end
		if not keep then
			reservedPlaces[unitID] = nil
		end
	end
end

-- Whether a building of `defID` centred at (x, z), half sizes (hx, hz), comes within `margin` elmos of a place another
-- builder than `unitID` holds. The same building at the same place is no conflict: the builders build it together.
local function reservedConflict(unitID, defID, x, z, hx, hz, margin)
	for other, r in pairs(reservedPlaces) do
		if other ~= unitID and not (r.defID == defID and math.abs(r.x - x) < 1 and math.abs(r.z - z) < 1)
			and math.abs(r.x - x) < r.hx + hx + margin and math.abs(r.z - z) < r.hz + hz + margin then
			return true
		end
	end
	return false
end

-- Whether a building of ours or anyone's stands within the rectangle (the spacing a search keeps around a place).
local function buildingIn(x1, z1, x2, z2)
	for _, id in ipairs(spGetUnitsInRectangle(x1, z1, x2, z2) or {}) do
		local ud = UnitDefs[spGetUnitDefID(id) or -1]
		if ud and (ud.isBuilding or not ud.canMove) then
			return true
		end
	end
	return false
end

-- The exits of our land plants, which a search keeps free: a building there would shut the plant in. A plant: a factory
-- that is a building, is not a water plant and makes no aircraft (a construction turret is no factory). Its exit: from
-- its front edge outward along its facing, EXIT_ELMOS long and as wide as its footprint. bridge.plants: unitID -> the
-- exit's centre and half sizes, for a plant finished or not.
bridge.EXIT_ELMOS = 192
bridge.plants = {}

function bridge.isPlant(defID)
	local ud = UnitDefs[defID]
	if not ud or not ud.isFactory or not (ud.isBuilding or not ud.canMove) or ud.minWaterDepth > 0 then
		return false
	end
	for _, optionID in ipairs(ud.buildOptions) do
		if UnitDefs[optionID].canFly then
			return false
		end
	end
	return true
end

-- Keeps bridge.plants: the unit's exit while it is a land plant of this team.
function bridge.notePlant(unitID, defID, team)
	bridge.plants[unitID] = nil
	if team ~= spGetMyTeamID() or not bridge.isPlant(defID) then
		return
	end
	local x, _, z = spGetUnitPosition(unitID)
	local facing = Spring.GetUnitBuildFacing(unitID)
	if not x or not facing then
		return
	end
	-- facing 0 south (+z), 1 east (+x), 2 north (-z), 3 west (-x); the footprint turned with it
	local hx, hz = halfFootprint(defID, facing)
	local half = bridge.EXIT_ELMOS / 2
	if facing == 1 or facing == 3 then
		local dir = facing == 1 and 1 or -1
		bridge.plants[unitID] = { x = x + dir * (hx + half), z = z, hx = half, hz = hz }
	else
		local dir = facing == 0 and 1 or -1
		bridge.plants[unitID] = { x = x, z = z + dir * (hz + half), hx = hx, hz = half }
	end
end

-- Whether a building centred at (x, z), half sizes (hx, hz), lies in the exit of a plant of ours.
function bridge.exitConflict(x, z, hx, hz)
	for _, e in pairs(bridge.plants) do
		if math.abs(e.x - x) < e.hx + hx and math.abs(e.z - z) < e.hz + hz then
			return true
		end
	end
	return false
end

-- The nearest free place for `defID` within `search` elmos of (x, z) that keeps `margin` elmos from buildings and from
-- the reserved places of other builders, and out of our plants' exits (the place asked for, when free, excepted: that
-- one is the host's choice): square rings 16 elmos apart, on each the candidate nearest to (x, z). Used only when the
-- engine's own search found a reserved place or a plant's exit. Returns bx, by, bz or nil.
local SEARCH_STEP = 16

local function searchBesideReserved(unitID, defID, x, z, facing, search, margin)
	local hx, hz = halfFootprint(defID, facing)
	local mapX, mapZ = Game.mapSizeX, Game.mapSizeZ
	local ax, _, az, askedFree = buildPosition(defID, x, z, facing)
	local best, bestD
	local function try(cx, cz)
		if cx < 0 or cz < 0 or cx > mapX or cz > mapZ then
			return
		end
		local bx, by, bz, free = buildPosition(defID, cx, cz, facing)
		if not free or reservedConflict(unitID, defID, bx, bz, hx, hz, margin) then
			return
		end
		if margin > 0 and buildingIn(bx - hx - margin, bz - hz - margin, bx + hx + margin, bz + hz + margin) then
			return
		end
		if not (askedFree and bx == ax and bz == az) and bridge.exitConflict(bx, bz, hx, hz) then
			return
		end
		local d = (bx - x) * (bx - x) + (bz - z) * (bz - z)
		if not bestD or d < bestD then
			best, bestD = { bx, by, bz }, d
		end
	end
	try(x, z)
	if best then
		return best[1], best[2], best[3]
	end
	for r = SEARCH_STEP, search, SEARCH_STEP do
		for i = -r, r, SEARCH_STEP do
			try(x + i, z - r)
			try(x + i, z + r)
		end
		for i = -r + SEARCH_STEP, r - SEARCH_STEP, SEARCH_STEP do
			try(x - r, z + i)
			try(x + r, z + i)
		end
		if best then
			return best[1], best[2], best[3]
		end
	end
	return nil
end

-- The metal spot the place (x, z) lies on: the nearest one whose middle is within bridge.takenRadius, or within its
-- `edge`; nil for none.
function bridge.spotAt(x, z)
	local best, bestD
	for _, s in ipairs(metalSpots or {}) do
		local d = (s.x - x) * (s.x - x) + (s.z - z) * (s.z - z)
		local near = math.max(bridge.takenRadius, s.edge or 0)
		if d <= near * near and (not bestD or d < bestD) then
			best, bestD = s, d
		end
	end
	return best
end

-- The place of the build grid nearest to the spot's middle, within bridge.takenRadius of it (so that the extractor there
-- takes the spot), where `defID` can be built, clear of the places other builders than `unitID` hold (nil: of all) and
-- of our plants' exits. Returns bx, by, bz or nil.
function bridge.besideSpot(unitID, defID, spot, facing)
	pruneReservedPlaces(spGetGameFrame())
	local hx, hz = halfFootprint(defID, facing)
	local radius = bridge.takenRadius
	local n = math.ceil(radius / SEARCH_STEP)
	local best, bestD
	for i = -n, n do
		for j = -n, n do
			local bx, by, bz, free = buildPosition(defID, spot.x + i * SEARCH_STEP, spot.z + j * SEARCH_STEP, facing)
			local d = (bx - spot.x) * (bx - spot.x) + (bz - spot.z) * (bz - spot.z)
			if free and d <= radius * radius and (not bestD or d < bestD)
				and not reservedConflict(unitID, defID, bx, bz, hx, hz, 0) and not bridge.exitConflict(bx, bz, hx, hz) then
				best, bestD = { bx, by, bz }, d
			end
		end
	end
	if best then
		return best[1], best[2], best[3]
	end
	return nil
end

local function canBuild(unitDefID, defID)
	for _, optionID in ipairs(UnitDefs[unitDefID].buildOptions) do
		if optionID == defID then
			return true
		end
	end
	return false
end

-- The last move the bridge put at the front of a unit's queue: unitID -> {x, z}.
local frontMoves = {}

-- In elmos: a front move this near to the place of the unit's first order (a move) is the same order.
local FRONT_SAME = 16

-- A move at the front of the unit's queue (`front`): the unit walks there first and then goes on with its orders (an
-- attack-move, say). The previous front move the bridge put there, if it is still the first order, is removed first, so
-- kite steps do not pile up. When the unit's first order already is a move to that point, nothing is given.
local function frontMove(unitID, x, z)
	local c = (spGetUnitCommands(unitID, 1) or {})[1]
	local firstMove = c and c.id == CMD_MOVE and type(c.params) == "table"
	if firstMove and math.abs((c.params[1] or 0) - x) < FRONT_SAME and math.abs((c.params[3] or 0) - z) < FRONT_SAME then
		return
	end
	local last = frontMoves[unitID]
	if last and firstMove and c.tag
		and math.abs((c.params[1] or 0) - last[1]) < 1 and math.abs((c.params[3] or 0) - last[2]) < 1 then
		spGiveOrderToUnit(unitID, CMD_REMOVE, { c.tag }, {})
	end
	giveOrder(unitID, CMD_INSERT, { 0, CMD_MOVE, 0, x, spGetGroundHeight(x, z), z }, { "alt" })
	frontMoves[unitID] = { x, z }
end

-- The parameters of a mode command of a unit (the current option's index, then the options' names); nil when the unit
-- has none.
local function modeParams(unitID, cmdID)
	local i = spFindUnitCmdDesc(unitID, cmdID)
	local descs = i and spGetUnitCmdDescs(unitID, i, i)
	return descs and descs[1] and descs[1].params
end

-- The option index of the builder priority named `word` (low, high); nil when there is none.
local function priorityOption(unitID, word)
	local p = modeParams(unitID, CMD_PRIORITY)
	if not p then
		return nil
	end
	for k = 2, #p do
		if string.find(string.lower(tostring(p[k])), word, 1, true) then
			return k - 2
		end
	end
	return nil
end

-- The unit's builder priority: 0 low, 1 high, nil without the command.
local function priorityState(unitID)
	local p = modeParams(unitID, CMD_PRIORITY)
	if not p then
		return nil
	end
	local name = p[(tonumber(p[1]) or 0) + 2]
	if name == nil then
		return nil
	end
	return string.find(string.lower(tostring(name)), "low", 1, true) and 0 or 1
end

-- The id of the first command of a unit's queue (a factory's: of its production queue, where the engine keeps its
-- WAIT); nil for an empty queue.
function bridge.firstCommandID(unitID, ud)
	local cmds
	if ud and ud.isFactory then
		cmds = spGetFactoryCommands(unitID, 1)
	else
		cmds = spGetUnitCommands(unitID, 1)
	end
	local c = cmds and cmds[1]
	return c and c.id or nil
end

-- Whether a unit will be waiting once its orders on their way arrive: its queue's first command is WAIT, toggled by
-- each WAIT still pending (the engine's WAIT lifts a waiting unit's WAIT, and puts one first otherwise).
function bridge.willWait(unitID, ud)
	local waiting = bridge.firstCommandID(unitID, ud) == bridge.CMD_WAIT
	for _, p in ipairs(pendingOrders[unitID] or {}) do
		if p.cmd == bridge.CMD_WAIT then
			waiting = not waiting
		end
	end
	return waiting
end

-- An aircraft's auto-repair level (0-3) from the engine's health share (0, 0.3, 0.5, 0.8).
function bridge.autoRepairLevel(share)
	if share < 0.15 then
		return 0
	elseif share < 0.4 then
		return 1
	elseif share < 0.65 then
		return 2
	end
	return 3
end

-- Is the unit so deep that no transport takes it (the game's rule: its height does not reach the water's surface)?
-- `ground`: at that ground height instead of where it stands.
function bridge.underWater(unitID, ground)
	local y = ground
	if not y then
		local _, uy = spGetUnitPosition(unitID)
		y = uy
	end
	local h = Spring.GetUnitHeight(unitID)
	return y ~= nil and h ~= nil and y + h < 0
end

-- What befalls a unit, into its table `t`; each field only when there is something to say. An enemy out of sight
-- answers nothing to any of these.
function bridge.status(t, unitID, ud)
	local hp, maxHp, para, capture = spGetUnitHealth(unitID)
	if not hp then
		return
	end
	if para and para > 0 and maxHp and maxHp > 0 then
		t.para = math.floor(para / maxHp * 1000 + 0.5) / 1000
		local _, stunned = Spring.GetUnitIsStunned(unitID)
		if stunned then
			t.stun = 1
		end
	end
	if capture and capture > 0 then
		t.capture = math.floor(capture * 1000 + 0.5) / 1000
	end
	-- the engine counts in half seconds, and answers nothing for an enemy
	local left = Spring.GetUnitSelfDTime(unitID)
	if left and left > 0 then
		t.selfd = left / 2
	end
	if ud and ud.shieldWeaponDef then
		local _, power = Spring.GetUnitShieldState(unitID)
		if power then
			t.shield = round1(power)
		end
	end
end

-- The current option of a game mode command of a unit (its params' first entry); nil without it.
function bridge.modeOf(unitID, cmdID)
	local p = modeParams(unitID, cmdID)
	return p and tonumber(p[1])
end

-- The orders: bridge.orders, cmd -> function(unitID, order, opts, myTeam). A function gives the order and returns nil,
-- returns why the order is refused, or returns false where the order is held back (it writes its log line itself).
bridge.orders = {}

do
	-- The order's point as {x, ground height, z}; nil without x and z.
	local function placeOf(order)
		local x, z = tonumber(order.x), tonumber(order.z)
		if x and z then
			return { x, spGetGroundHeight(x, z), z }
		end
		return nil
	end

	-- The order's circle as {x, ground height, z, radius}; nil without x and z or without a radius above 0.
	local function circleOf(order)
		local place, r = placeOf(order), tonumber(order.radius)
		if place and r and r > 0 then
			place[4] = r
			return place
		end
		return nil
	end

	local function toPoint(unitID, order, cmdID, opts)
		local place = placeOf(order)
		if not place then
			return "needs x and z"
		end
		giveOrder(unitID, cmdID, place, opts)
		return nil
	end

	-- `front`: a move put at the front of the unit's queue
	function bridge.orders.move(unitID, order, opts)
		if not order.front then
			return toPoint(unitID, order, CMD_MOVE, opts)
		end
		local place = placeOf(order)
		if not place then
			return "needs x and z"
		end
		frontMove(unitID, place[1], place[3])
	end

	function bridge.orders.fight(unitID, order, opts)
		return toPoint(unitID, order, CMD_FIGHT, opts)
	end

	-- a patrol goes between where the unit stands and the point
	function bridge.orders.patrol(unitID, order, opts)
		return toPoint(unitID, order, CMD_PATROL, opts)
	end

	-- The game's set-target: fire at this enemy first, also while moving. Not counted as pending: it does not enter the
	-- unit's queue. Without a target: the ground at a point, or with a radius every enemy in the circle.
	function bridge.orders.set_target(unitID, order)
		local target = tonumber(order.target)
		local params = { target }
		if not target then
			params = circleOf(order) or placeOf(order)
		end
		if not params or (target and not alive(target)) then
			return "the target is gone"
		end
		if not has(unitID, CMD_SET_TARGET) then
			return "set_target is not available to this unit"
		end
		spGiveOrderToUnit(unitID, CMD_SET_TARGET, params, {})
	end

	-- A factory produces: the position is its own. `count` units in the engine's steps of 100, 20, 5 and 1
	-- (shift+ctrl, ctrl, shift, none); with `remove`, that many taken out (the right button).
	local function produce(unitID, ud, order, opts)
		if order.count == nil and not order.remove then
			giveOrder(unitID, -ud.id, {}, opts)
			return
		end
		local n = math.max(1, math.floor(tonumber(order.count) or 1))
		for _, step in ipairs({ { 100, { "shift", "ctrl" } }, { 20, { "ctrl" } }, { 5, { "shift" } }, { 1, {} } }) do
			while n >= step[1] do
				local o = {}
				for _, k in ipairs(step[2]) do
					o[#o + 1] = k
				end
				if order.remove then
					o[#o + 1] = "right"
				end
				giveOrder(unitID, -ud.id, {}, o)
				n = n - step[1]
			end
		end
	end

	-- The place of a mobile builder's build: the one asked for, beside its blocked metal spot, or with `search` the
	-- nearest free one. Returns bx, by, bz, whether it is free and what moved it (nil: nothing).
	local function findPlace(unitID, ud, order, x, z, facing, myTeam)
		local bx, by, bz, free = buildPosition(ud.id, x, z, facing)
		local search = tonumber(order.search) or 0
		local spacing = math.floor((tonumber(order.spacing) or 0) / 8)
		local hx, hz = halfFootprint(ud.id, facing)
		local moved
		-- an extractor whose place lies on a metal spot and is blocked goes to the nearest place to the spot's middle
		-- that takes it; a spot an extractor takes already is left to the search below
		local spot = not free and isExtractorDef(ud) and bridge.spotAt(bx, bz)
		if spot and not bridge.extractorAt(spot) then
			local rx, ry, rz = bridge.besideSpot(unitID, ud.id, spot, facing)
			if rx then
				bx, by, bz, free = rx, ry, rz, true
				moved = " (beside its blocked metal spot)"
			end
		end
		if search > 0 and not moved then
			-- a search passes over the places other builders were ordered to build on
			local margin = tonumber(order.spacing) or 0
			pruneReservedPlaces(spGetGameFrame())
			local reserved = free and reservedConflict(unitID, ud.id, bx, bz, hx, hz, margin)
			if not free or spacing > 0 or reserved then
				local ax, az, askedFree = bx, bz, free
				local cx, _, cz = spClosestBuildPos(myTeam, ud.id, x, spGetGroundHeight(x, z), z, search, spacing, facing)
				if cx and cx >= 0 then
					bx, by, bz, free = buildPosition(ud.id, cx, cz, facing)
				else
					free = false
				end
				local beside = free and reservedConflict(unitID, ud.id, bx, bz, hx, hz, margin)
				-- a place the search moved to is not taken in a plant's exit
				local inExit = free and not (askedFree and bx == ax and bz == az) and bridge.exitConflict(bx, bz, hx, hz)
				if beside or inExit then
					local rx, ry, rz = searchBesideReserved(unitID, ud.id, x, z, facing, search, margin)
					free = rx ~= nil
					if free then
						bx, by, bz = rx, ry, rz
						moved = beside and " (beside another builder's place)" or " (clear of a plant's exit)"
					end
				end
			end
		end
		return bx, by, bz, free, moved
	end

	function bridge.orders.build(unitID, order, opts, myTeam)
		local ud = UnitDefNames[order.def or ""]
		if not ud then
			return "unknown def " .. tostring(order.def)
		end
		local builderDef = UnitDefs[spGetUnitDefID(unitID)]
		if not canBuild(builderDef.id, ud.id) then
			return "unit cannot build " .. ud.name
		end
		if builderDef.isFactory then
			produce(unitID, ud, order, opts)
			return
		end
		local x, z = tonumber(order.x), tonumber(order.z)
		if not x or not z then
			return "needs x and z"
		end
		local facing = tonumber(order.facing) or 0
		local bx, by, bz, free, moved = findPlace(unitID, ud, order, x, z, facing, myTeam)
		if not free then
			return (tonumber(order.search) or 0) > 0 and "no free build position within the search radius"
				or "build position blocked"
		end
		if order.queue and bridge.queueHolds(unitID, -ud.id, bx, bz) then
			bridge.hold(applyingIndex, order, "the unit's queue holds this build already")
			return false
		end
		giveOrder(unitID, -ud.id, { bx, by, bz, facing }, opts)
		if not order.queue then
			local hx, hz = halfFootprint(ud.id, facing)
			reservedPlaces[unitID] = { defID = ud.id, x = bx, z = bz, hx = hx, hz = hz }
		end
		log(string.format("order: unit %d builds %s at (%.0f, %.0f)%s", unitID, ud.name, bx, bz, moved or ""))
	end

	-- guard, repair: a unit of this team
	local function helpUnit(unitID, order, cmdID, opts, myTeam)
		local target = tonumber(order.target)
		if not target or spGetUnitTeam(target) ~= myTeam then
			return "needs a target unit of this team"
		end
		giveOrder(unitID, cmdID, { target }, opts)
		return nil
	end

	function bridge.orders.guard(unitID, order, opts, myTeam)
		return helpUnit(unitID, order, CMD_GUARD, opts, myTeam)
	end

	function bridge.orders.repair(unitID, order, opts, myTeam)
		if not order.target and order.x then
			-- every damaged unit of ours in the circle
			local circle = circleOf(order)
			if not circle then
				return "needs x, z and radius"
			end
			giveOrder(unitID, CMD_REPAIR, circle, opts)
			return
		end
		return helpUnit(unitID, order, CMD_REPAIR, opts, myTeam)
	end

	function bridge.orders.attack(unitID, order, opts)
		local target = tonumber(order.target)
		local params = target and { target } or placeOf(order)
		if not params then
			return "needs target or x and z"
		end
		giveOrder(unitID, CMD_ATTACK, params, opts)
	end

	-- the D-gun at an enemy or the ground, put at the front of the queue: the unit goes on with its queue after it
	function bridge.orders.manual_fire(unitID, order)
		local target = tonumber(order.target)
		local params
		if target then
			if not alive(target) then
				return "the target is gone"
			end
			params = { 0, CMD_MANUALFIRE, 0, target }
		else
			local place = placeOf(order)
			if not place then
				return "needs target or x and z"
			end
			params = { 0, CMD_MANUALFIRE, 0, place[1], place[2], place[3] }
		end
		giveOrder(unitID, CMD_INSERT, params, { "alt" })
	end

	-- the engine's WAIT: 1 waits, 0 lifts it. WAIT toggles, so it is given only where the unit's waiting (with the
	-- WAITs still on their way) differs from the state asked; it enters the queue, so it is pending until it arrives.
	function bridge.orders.wait(unitID, order)
		local state = tonumber(order.state)
		if state ~= 0 and state ~= 1 then
			return "needs state 0 or 1"
		end
		if bridge.willWait(unitID, UnitDefs[spGetUnitDefID(unitID) or -1]) ~= (state == 1) then
			giveOrder(unitID, bridge.CMD_WAIT, {}, {})
		end
	end

	function bridge.orders.stop(unitID)
		giveOrder(unitID, CMD_STOP, {}, {})
	end

	-- BAR's builder priority: the option named low (0) or high (1)
	function bridge.orders.priority(unitID, order)
		local state = tonumber(order.state)
		local option = priorityOption(unitID, state == 1 and "high" or "low")
		if not state or option == nil then
			return "builder priority is not available to this unit"
		end
		spGiveOrderToUnit(unitID, CMD_PRIORITY, { option }, {})
	end

	-- The orders that set a state (not in the queue: not pending): order -> {command, highest state}. fire_state is hold
	-- fire (0), return fire (1), fire at will (2), fire at all (3, the engine's FIRESTATE_FIREATNEUTRAL), given without
	-- asking whether the unit has it; auto_repair is an aircraft's level (0 never, 1 below 30 % health, 2 below 50 %,
	-- 3 below 80 %), idle_mode what it does when idle (0 flies, 1 lands).
	for name, s in pairs({ fire_state = { CMD_FIRE_STATE, 3 }, move_state = { CMD_MOVE_STATE, 2 }, on_off = { CMD_ONOFF, 1 },
		["repeat"] = { CMD_REPEAT, 1 }, auto_repair = { bridge.CMD_AUTOREPAIRLEVEL, 3 }, idle_mode = { bridge.CMD_IDLEMODE, 1 },
		cloak = { bridge.CMD_WANT_CLOAK, 1 }, trajectory = { bridge.CMD_TRAJECTORY, 2 } }) do
		bridge.orders[name] = function(unitID, order)
			local state = tonumber(order.state)
			if not state or state < 0 or state > s[2] then
				return "needs state 0 to " .. s[2]
			end
			if name ~= "fire_state" and not has(unitID, s[1]) then
				return name .. " is not available to this unit"
			end
			spGiveOrderToUnit(unitID, s[1], { state }, {})
		end
	end

	-- a state, not in the queue: not pending. The game's gadget reads CMD.STOCKPILE as a change of the launcher's wish,
	-- not as an absolute number, so in one go: lower the wish by 100 (ctrl and shift, the right button; the game clamps
	-- at 0), then raise it by N in the engine's steps of 20, 5 and 1
	function bridge.orders.stockpile(unitID, order)
		local state = tonumber(order.state)
		if not state or not (state >= 0) then
			return "needs state 0 or more"
		end
		if not has(unitID, bridge.CMD_STOCKPILE) then
			return "stockpile is not available to this unit"
		end
		spGiveOrderToUnit(unitID, bridge.CMD_STOCKPILE, {}, { "ctrl", "shift", "right" })
		local n = math.min(math.floor(state), 100)
		for _, step in ipairs({ { 20, { "ctrl" } }, { 5, { "shift" } }, { 1, {} } }) do
			while n >= step[1] do
				spGiveOrderToUnit(unitID, bridge.CMD_STOCKPILE, {}, step[2])
				n = n - step[1]
			end
		end
	end

	-- reclaim, resurrect: a feature (by its own id; the engine's command wants that plus Game.maxUnits), a unit (where
	-- `withUnit`: reclaim only), or every feature in a circle
	local function takeUp(cmdID, withUnit)
		return function(unitID, order, opts)
			local feature, target = tonumber(order.feature), tonumber(order.target)
			if feature then
				if not spValidFeatureID(feature) then
					return "the feature is gone"
				end
				giveOrder(unitID, cmdID, { feature + Game.maxUnits }, opts)
			elseif target and withUnit then
				if not alive(target) then
					return "the target is gone"
				end
				giveOrder(unitID, cmdID, { target }, opts)
			else
				local circle = circleOf(order)
				if not circle then
					return "needs feature" .. (withUnit and ", target" or "") .. " or x, z and radius"
				end
				giveOrder(unitID, cmdID, circle, opts)
			end
		end
	end
	bridge.orders.reclaim = takeUp(CMD_RECLAIM, true)
	bridge.orders.resurrect = takeUp(CMD_RESURRECT, false)

	local function isTransport(unitID)
		local ud = UnitDefs[spGetUnitDefID(unitID) or -1]
		return ud and ud.isTransport
	end

	function bridge.orders.load(unitID, order, opts, myTeam)
		if not isTransport(unitID) then
			return "not a transport"
		end
		local target = tonumber(order.target)
		if target then
			if spGetUnitTeam(target) ~= myTeam then
				return "needs a target unit of this team"
			end
			if bridge.underWater(target) then
				return "the target is under water"
			end
			giveOrder(unitID, bridge.CMD_LOAD_UNITS, { target }, opts)
		else
			local circle = circleOf(order)
			if not circle then
				return "needs target or x, z and radius"
			end
			giveOrder(unitID, bridge.CMD_LOAD_UNITS, circle, opts)
		end
	end

	function bridge.orders.unload(unitID, order, opts)
		if not isTransport(unitID) then
			return "not a transport"
		end
		local circle = circleOf(order)
		if circle then
			giveOrder(unitID, bridge.CMD_UNLOAD_UNITS, circle, opts)
			return
		end
		local place = placeOf(order)
		if not place then
			return "needs x and z"
		end
		-- the engine keeps a single unload at a point under water for ever: refuse it for the cargo aboard now
		for _, c in ipairs(Spring.GetUnitIsTransporting(unitID) or {}) do
			if bridge.underWater(c, place[2]) then
				return "the point is under water"
			end
		end
		giveOrder(unitID, bridge.CMD_UNLOAD_UNIT, place, opts)
	end

	function bridge.orders.grab(unitID, order, opts)
		if not isTransport(unitID) then
			return "not a transport"
		end
		-- an enemy unit: it must be in sight (the game drops the order otherwise), above water, and no commander
		local target = tonumber(order.target)
		if not target or not alive(target) then
			return "the target is gone"
		end
		if spGetUnitAllyTeam(target) == myAllyTeam then
			return "needs an enemy unit"
		end
		local los = bridge.getUnitLosState(target, myAllyTeam, true)
		if type(los) == "number" and los % 2 ~= 1 then
			return "the target is not in sight"
		end
		local tdef = UnitDefs[spGetUnitDefID(target) or -1]
		if not tdef then
			return "the target is not in sight"
		end
		if isCommanderDef(tdef) then
			return "a commander is not carried"
		end
		if bridge.underWater(target) then
			return "the target is under water"
		end
		giveOrder(unitID, bridge.CMD_LOAD_UNITS, { target }, opts)
	end

	function bridge.orders.board(unitID, order, opts, myTeam)
		local target = tonumber(order.target)
		local td = target and spGetUnitTeam(target) == myTeam and UnitDefs[spGetUnitDefID(target) or -1]
		if not td then
			return "needs a transport of this team"
		end
		if not td.isTransport then
			return td.name .. " is no transport"
		end
		if bridge.underWater(unitID) then
			return "the unit is under water"
		end
		giveOrder(unitID, bridge.CMD_LOAD_ONTO, { target }, opts)
	end

	-- the engine's command toggles: given only where the countdown (or one asked in the last second) differs
	function bridge.orders.self_destruct(unitID, order)
		local state = tonumber(order.state)
		if state ~= 0 and state ~= 1 then
			return "needs state 0 or 1"
		end
		if not has(unitID, bridge.CMD_SELFD) then
			return "self_destruct is not available to this unit"
		end
		local counting = (Spring.GetUnitSelfDTime(unitID) or 0) > 0
		local asked = bridge.selfdAsked[unitID]
		if asked and spGetGameFrame() - asked.frame < 30 then
			counting = asked.state == 1
		end
		if counting ~= (state == 1) then
			spGiveOrderToUnit(unitID, bridge.CMD_SELFD, {}, {})
			bridge.selfdAsked[unitID] = { state = state, frame = spGetGameFrame() }
		end
	end

	-- A command over a circle.
	local function areaOrder(unitID, order, cmdID, name, opts)
		if not has(unitID, cmdID) then
			return name .. " is not available to this unit"
		end
		local circle = circleOf(order)
		if not circle then
			return "needs x, z and radius"
		end
		giveOrder(unitID, cmdID, circle, opts)
		return nil
	end

	function bridge.orders.capture(unitID, order, opts)
		local target = tonumber(order.target)
		if not target then
			return areaOrder(unitID, order, bridge.CMD_CAPTURE, "capture", opts)
		end
		if not has(unitID, bridge.CMD_CAPTURE) then
			return "capture is not available to this unit"
		end
		if not alive(target) then
			return "the target is gone"
		end
		giveOrder(unitID, bridge.CMD_CAPTURE, { target }, opts)
	end

	function bridge.orders.restore(unitID, order, opts)
		return areaOrder(unitID, order, bridge.CMD_RESTORE, "restore", opts)
	end

	function bridge.orders.attack_area(unitID, order, opts)
		local cmdID = has(unitID, bridge.CMD_AREA_ATTACK_GROUND) and bridge.CMD_AREA_ATTACK_GROUND or bridge.CMD_AREA_ATTACK
		return areaOrder(unitID, order, cmdID, "attack_area", opts)
	end

	-- A command without parameters.
	local function plain(cmdID, name)
		return function(unitID)
			if not has(unitID, cmdID) then
				return name .. " is not available to this unit"
			end
			spGiveOrderToUnit(unitID, cmdID, {}, {})
		end
	end
	bridge.orders.cancel_target = plain(bridge.CMD_CANCEL_TARGET, "cancel_target")
	bridge.orders.stop_production = plain(bridge.CMD_STOP_PRODUCTION, "stop_production")

	-- the team's level, the message the game's own slider sends (byte 137, then the percent)
	function bridge.orders.conversion(unitID, order)
		local state = tonumber(order.state)
		if not state or state < 0 or state > 100 then
			return "needs state 0 to 100"
		end
		Spring.SendLuaRulesMsg(string.char(137) .. math.floor(state))
	end
end

-- The Taclang micro's holds (micro_...), carried out by taclang_micro_hold.lua (its own orders, not pending here).
function bridge.microOrder(unitID, order)
	local mh = WG.TaclangMicroHold
	if not mh then
		return "the micro hold widget is not loaded"
	end
	local ok, why = mh.exec(order, unitID)
	if ok ~= true then
		return why or "refused"
	end
end

-- Carries out the order (number `index` of its message) for a unit of ours, or reports why not; returns whether it was
-- applied.
local function applyOrder(index, order, myTeam)
	local unitID, cmd = tonumber(order.unit), tostring(order.cmd)
	local run = bridge.orders[cmd] or (string.sub(cmd, 1, 6) == "micro_" and bridge.microOrder)
	local why
	if not unitID or spGetUnitTeam(unitID) ~= myTeam then
		why = "not a unit of this team"
	elseif not run then
		why = "unknown cmd " .. cmd
	else
		why = run(unitID, order, order.queue and { "shift" } or {}, myTeam)
	end
	if why then
		reject(index, order, why)
	end
	return why == nil
end

--------------------------------------------------------------------------------
-- State

local function resourceInfo(team, name)
	local current, storage, pull, income, expense = spGetTeamResources(team, name)
	return {
		current = round1(current or 0),
		storage = round1(storage or 0),
		income = round1(income or 0),
		expense = round1(expense or 0),
		-- what the consumers asked for, granted or refused
		pull = round1(pull or 0),
	}
end

local function commandCount(unitID, ud)
	if ud.isFactory then
		return spGetFactoryCommandCount(unitID) or 0
	end
	return spGetUnitCommandCount(unitID) or 0
end

-- A builder's command queue as the engine holds it (the first JOBS_MAX commands; the first is its current command):
-- {cmd, def, target, feature, x, z} each, the place where it is known; nil for an empty queue.
local JOBS_MAX = 16
local JOB_NAMES = {
	[CMD_REPAIR] = "repair",
	[CMD_GUARD] = "guard",
	[CMD_MOVE] = "move",
	[CMD_FIGHT] = "fight",
	[CMD_PATROL] = "patrol",
	[CMD_ATTACK] = "attack",
	[CMD_RECLAIM] = "reclaim",
}

local function unitJobs(unitID)
	local cmds = spGetUnitCommands(unitID, JOBS_MAX)
	if not cmds or #cmds == 0 then
		return nil
	end
	local maxUnits = Game.maxUnits
	local out = {}
	for i, c in ipairs(cmds) do
		local p = type(c.params) == "table" and c.params or {}
		local job
		if c.id < 0 then
			local bd = UnitDefs[-c.id]
			job = { cmd = "build", def = bd and bd.name or nil }
			if p[3] then
				job.x, job.z = round1(p[1]), round1(p[3])
			end
		else
			job = { cmd = JOB_NAMES[c.id] or "other" }
			if #p == 1 or #p == 2 then
				-- a target: one of the units (ours or an enemy's), or a feature (its id past the units')
				local target = p[1]
				job.target = target
				local x, z
				if target >= maxUnits then
					-- the feature by its own id
					job.feature = target - maxUnits
					local fx, _, fz = spGetFeaturePosition(target - maxUnits)
					x, z = fx, fz
				else
					local ux, _, uz = spGetUnitPosition(target)
					x, z = ux, uz
				end
				if x then
					job.x, job.z = round1(x), round1(z)
				end
			elseif #p >= 3 then
				job.x, job.z = round1(p[1]), round1(p[3])
			end
		end
		out[i] = job
	end
	return out
end

local seq = 0

-- Hits on our units since the last message: unitID -> {damage, frame, attacker, attackerDefID, ax, az}
-- (the attacker and its place only where this player sees it); the frame of each unit's last hit; enemy units seen
-- destroyed since the last message.
local hits = {}
local lastHit = {}
local gone = {}
local HIT_FRAMES = 90

-- The hits as a message carries them, in unit order; their attackers' definitions join `defs`.
local function takeHits(defs)
	local ids = {}
	for unitID in pairs(hits) do
		ids[#ids + 1] = unitID
	end
	table.sort(ids)
	local out = {}
	for _, unitID in ipairs(ids) do
		local h = hits[unitID]
		local attacker = h.attackerDefID and UnitDefs[h.attackerDefID]
		if attacker then
			addDef(defs, h.attackerDefID)
		end
		out[#out + 1] = { unit = unitID, damage = round1(h.damage), frame = h.frame, attacker = h.attacker,
			attacker_def = attacker and attacker.name, ax = h.ax, az = h.az }
	end
	hits = {}
	return out
end

-- With the Taclang micro's units every micro state takes `hits` and `gone`. The full states carry their own sums since
-- the last full state (bridge.fullHits, bridge.fullGone), so a full state says what it would say without micro states; taking
-- them also empties `hits` and `gone`. bridge.startFull: at the config that turns them on, the sums start from what the
-- next message would carry.
bridge.fullHits = {}
bridge.fullGone = {}
function bridge.startFull()
	bridge.fullHits, bridge.fullGone = {}, {}
	for unitID, h in pairs(hits) do
		bridge.fullHits[unitID] = { damage = h.damage, frame = h.frame, attacker = h.attacker, ax = h.ax, az = h.az,
			attackerDefID = h.attackerDefID }
	end
	for i, g in ipairs(gone) do
		bridge.fullGone[i] = g
	end
end
function bridge.takeFullHits(defs)
	hits = bridge.fullHits
	bridge.fullHits = {}
	return takeHits(defs)
end
function bridge.takeFullGone()
	local out = bridge.fullGone
	bridge.fullGone = {}
	gone = {}
	return out
end

-- An enemy's unit is gone, for the next message; with the Taclang micro's units for the next full state too.
local function addGone(unitID)
	if #gone < 1000 then
		gone[#gone + 1] = unitID
	end
	if bridge.microUnits and #bridge.fullGone < 1000 then
		bridge.fullGone[#bridge.fullGone + 1] = unitID
	end
end

-- An enemy unit our team destroyed out of our sight (the gadget taclang_kills.lua, through Script.LuaUI.TaclangKill):
-- `gone` as one seen destroyed, only while the host's config asked (`kills_gone`).
function bridge.killOutOfSight(unitID, unitDefID)
	if not cfg.killsGone or not unitID then
		return
	end
	bridge.foeBuildings[unitID] = nil
	addGone(unitID)
end

-- The enemy buildings seen, by unit id, with their place. One that two states running do not list although its place
-- is in our sight is not there any more and goes out as `gone` (two, because a unit's own sight state follows the sight
-- map a moment later).
bridge.foeBuildings = {}

-- Keeps the buildings among the listed enemies and looks at the places of the others, in the order of their ids.
function bridge.checkFoeBuildings(enemies, frame)
	local kept, listed = bridge.foeBuildings, {}
	for _, e in ipairs(enemies) do
		listed[e.id] = true
		local ud = UnitDefs[spGetUnitDefID(e.id) or -1]
		if ud and (ud.speed == 0 or ud.isImmobile) then
			local x, y, z = spGetUnitPosition(e.id)
			kept[e.id] = { x = x, y = y, z = z, seen = frame, miss = 0 }
		elseif ud then
			-- the id is a mobile unit's now
			kept[e.id] = nil
		elseif kept[e.id] then
			kept[e.id].miss = 0
		end
	end
	local unlisted = {}
	for unitID in pairs(kept) do
		if not listed[unitID] then
			unlisted[#unlisted + 1] = unitID
		end
	end
	table.sort(unlisted)
	for _, unitID in ipairs(unlisted) do
		local b = kept[unitID]
		b.miss = bridge.isPosInLos(b.x, b.y, b.z, myAllyTeam) and b.miss + 1 or 0
		if b.miss >= 2 then
			kept[unitID] = nil
			addGone(unitID)
		end
	end
end

local function takeGone()
	local out = gone
	gone = {}
	return out
end

-- A factory's production queue as the engine holds it: runs {def, n}; nil when empty.
local function factoryProduction(unitID)
	local cmds = spGetFactoryCommands(unitID, -1)
	if not cmds or #cmds == 0 then
		return nil
	end
	local out = {}
	for _, c in ipairs(cmds) do
		local bd = c.id and c.id < 0 and UnitDefs[-c.id]
		if bd then
			local last = out[#out]
			if last and last.def == bd.name then
				last.n = last.n + 1
			else
				out[#out + 1] = { def = bd.name, n = 1 }
			end
		end
	end
	return #out > 0 and out or nil
end

-- The states last sent per unit on this link (a key), so a state carries a unit's states only when they changed.
local sentStates = {}

-- Per unit, which of the state commands it has (read once). A state is sent only for a unit that has its command: a
-- building or a unit without on/off would otherwise read as holding position or switched off.
local stateCmds = {}

local function stateCommands(unitID)
	local c = stateCmds[unitID]
	if not c then
		c = {
			move = has(unitID, CMD_MOVE_STATE),
			on = has(unitID, CMD_ONOFF),
			rep = has(unitID, CMD_REPEAT),
			-- an aircraft's auto-repair level
			ar = has(unitID, bridge.CMD_AUTOREPAIRLEVEL),
			-- it can cloak
			cl = has(unitID, bridge.CMD_WANT_CLOAK),
			-- an aircraft: it can be told whether to land when it is idle
			idle = has(unitID, bridge.CMD_IDLEMODE),
			-- an artillery piece with a trajectory setting
			traj = has(unitID, bridge.CMD_TRAJECTORY),
		}
		stateCmds[unitID] = c
	end
	return c
end

local function unitStatesChanged(unitID)
	local st = spGetUnitStates(unitID)
	if not st then
		return nil
	end
	local own = stateCommands(unitID)
	local s = { priority = priorityState(unitID) }
	if own.move and type(st.movestate) == "number" then
		s.move = st.movestate
	end
	if own.on and st.active ~= nil then
		s.on = st.active and 1 or 0
	end
	if own.rep and st["repeat"] ~= nil then
		s["repeat"] = st["repeat"] and 1 or 0
	end
	-- waiting (every unit has the engine's WAIT), an aircraft's auto-repair level
	s.wait = bridge.firstCommandID(unitID, UnitDefs[spGetUnitDefID(unitID) or -1]) == bridge.CMD_WAIT and 1 or 0
	if own.ar and type(st.autorepairlevel) == "number" and st.autorepairlevel >= 0 then
		s.autorepair = bridge.autoRepairLevel(st.autorepairlevel)
	end
	-- told to cloak, and cloaked now (it shows again near an enemy, after a shot, without energy)
	if own.cl then
		s.cloak = Spring.GetUnitRulesParam(unitID, "wantcloak") == 1 and 1 or 0
		s.cloaked = Spring.GetUnitIsCloaked(unitID) and 1 or 0
	end
	-- an aircraft lands when it is idle (1) or stays in the air (0): the engine's boolean `autoland`
	if own.idle and st.autoland ~= nil then
		s.idlemode = st.autoland and 1 or 0
	end
	-- an artillery piece's arc: 0 low, 1 high, 2 its own choice
	if own.traj then
		s.trajectory = bridge.modeOf(unitID, bridge.CMD_TRAJECTORY)
	end
	local key = tostring(s.move) .. "," .. tostring(s.on) .. "," .. tostring(s["repeat"]) .. "," .. tostring(s.priority)
		.. "," .. tostring(s.wait) .. "," .. tostring(s.autorepair) .. "," .. tostring(s.cloak) .. "," .. tostring(s.cloaked)
		.. "," .. tostring(s.idlemode) .. "," .. tostring(s.trajectory)
	if sentStates[unitID] == key then
		return nil
	end
	sentStates[unitID] = key
	return s
end

-- The features this player sees with at least `cfg.featuresMin` metal; the definition a resurrection would give joins
-- `defs`.
local function featureList(defs)
	local out = {}
	for _, fid in ipairs(spGetAllFeatures() or {}) do
		local m, _, e = spGetFeatureResources(fid)
		local metal, energy = m or 0, e or 0
		if metal >= cfg.featuresMin then
			local x, _, z = spGetFeaturePosition(fid)
			local fd = FeatureDefs[spGetFeatureDefID(fid) or -1]
			if x and fd then
				local f = { id = fid, def = fd.name, x = round1(x), z = round1(z), metal = round1(metal), energy = round1(energy) }
				local rez = spGetFeatureResurrect(fid)
				if type(rez) == "string" and rez ~= "" and UnitDefNames[rez] then
					f.rez = rez
					addDef(defs, UnitDefNames[rez].id)
				end
				out[#out + 1] = f
			end
		end
	end
	return out
end

local featureStates = 0

-- What every message gives of a unit of ours.
local function unitInfo(unitID, ud, frame)
	local x, y, z = spGetUnitPosition(unitID)
	local hp, maxHp, _, _, build = spGetUnitHealth(unitID)
	local pending = pendingCount(unitID, frame)
	local queue = commandCount(unitID, ud) + pending
	return { id = unitID, def = ud.name, x = round1(x), y = round1(y), z = round1(z), hp = round1(hp or 0),
		max_hp = round1(maxHp or 0), build = round1((build or 1) * 1000) / 1000, queue = queue, pending = pending,
		idle = queue == 0, building = spGetUnitIsBuilding(unitID) or -1 }
end

-- The unit's team when it is an enemy (not ours, not an ally's, not gaia's), else nil.
local function enemyTeam(unitID)
	local team = spGetUnitTeam(unitID)
	if team and team ~= gaiaTeam and spGetUnitAllyTeam(unitID) ~= myAllyTeam then
		return team
	end
	return nil
end

-- The unit's definition name (the definition joins `defs`); nil for a radar contact.
local function nameOf(unitID, defs)
	local defID = spGetUnitDefID(unitID)
	local ud = defID and UnitDefs[defID]
	if not ud then
		return nil
	end
	addDef(defs, defID)
	return ud.name
end

-- A unit of ours as the full state gives it.
function bridge.ownUnit(unitID, ud, frame)
	local u = unitInfo(unitID, ud, frame)
	-- a builder's command queue (no factory: its queue is its production), a factory's production, the unit's states
	-- where they changed, the transport it is aboard (no field while it is aboard none)
	u.jobs = (ud.isBuilder and not ud.isFactory and u.queue > 0) and unitJobs(unitID) or nil
	u.production = (ud.isFactory and u.queue > 0) and factoryProduction(unitID) or nil
	u.states = unitStatesChanged(unitID)
	u.carrier = bridge.getTransporter(unitID)
	-- stun, capture, self-destruct, shield
	bridge.status(u, unitID, ud)
	-- a launcher's missiles, ready and queued
	if ud.canStockpile then
		local ready, queued = Spring.GetUnitStockpile(unitID)
		if ready then
			u.stock = { ready, queued or 0 }
		end
	end
	return u
end

-- Drops what was last sent of units that are gone.
function bridge.forgetGoneUnits()
	for unitID in pairs(sentStates) do
		if not alive(unitID) then
			sentStates[unitID] = nil
			stateCmds[unitID] = nil
		end
	end
end

-- An enemy unit as the full state gives it (in sight or on radar; a radar blip has no definition).
function bridge.enemyInfo(unitID, team, defs)
	local x, _, z = spGetUnitPosition(unitID)
	if not x then
		return nil
	end
	local e = { id = unitID, def = nameOf(unitID, defs), team = team, x = round1(x), z = round1(z) }
	-- its velocity, where it is in sight (the engine answers only then), elmos per second
	local vx, _, vz = spGetUnitVelocity(unitID)
	if vx and vz then
		e.svx, e.svz = round1(vx * FPS), round1(vz * FPS)
	end
	-- its build progress while it is in sight and still being built
	local _, _, _, _, build = spGetUnitHealth(unitID)
	if build and build < 1 then
		e.bp = math.floor(build * 100 + 0.5) / 100
	end
	-- a sonar contact: on radar or sonar (LOS_INRADAR, bit 2) where our sonar covers its place under water (the engine
	-- has no separate sonar bit: IsPosInRadar below y 0 answers it)
	local los = bridge.getUnitLosState(unitID, myAllyTeam, true)
	if type(los) == "number" and los % 4 >= 2 and bridge.isPosInRadar(x, -20, z, myAllyTeam) then
		e.son = 1
	end
	bridge.status(e, unitID, UnitDefs[spGetUnitDefID(unitID) or -1])
	-- the transport it hangs on (no field while on none)
	e.carrier = bridge.getTransporter(unitID)
	return e
end

-- The metal spots and whether they are free.
function bridge.spotList()
	local spots = {}
	for i, s in ipairs(metalSpots) do
		spots[i] = { x = round1(s.x), z = round1(s.z), worth = s.worth, free = spotIsFree(s), edge = round1(s.edge) }
	end
	return spots
end

local function buildState(myTeam, frame)
	local units, enemies, defs = {}, {}, {}
	local teamUnits = spGetTeamUnits(myTeam) or {}
	if not extractorDefID then
		extractorDefID = findExtractorDef(teamUnits)
	end
	-- our units that fired or dealt damage since the last full state
	local fire = {}
	for _, unitID in ipairs(teamUnits) do
		local defID = spGetUnitDefID(unitID)
		local ud = UnitDefs[defID]
		addDef(defs, defID)
		bridge.fireOf(unitID, defID, ud, fire)
		units[#units + 1] = bridge.ownUnit(unitID, ud, frame)
	end
	bridge.forgetGoneUnits()
	for _, unitID in ipairs(spGetAllUnits() or {}) do
		local team = enemyTeam(unitID)
		if team then
			enemies[#enemies + 1] = bridge.enemyInfo(unitID, team, defs)
		end
	end
	bridge.checkFoeBuildings(enemies, frame)
	local spots = bridge.spotList()
	seq = seq + 1
	local out = {
		v = PROTOCOL_VERSION,
		type = "state",
		seq = seq,
		frame = frame,
		resources = { metal = resourceInfo(myTeam, "metal"), energy = resourceInfo(myTeam, "energy") },
		units = units,
		enemies = enemies,
		defs = defs,
		metal_spots = spots,
		events = events,
		-- with the Taclang micro's units: every hit and enemy gone since the last full state
		hits = bridge.microUnits and bridge.takeFullHits(defs) or takeHits(defs),
		gone = bridge.microUnits and bridge.takeFullGone() or takeGone(),
		-- the lags of the orders that reached the simulation since the last message
		lag = takeLag(),
	}
	if #fire > 0 then
		out.fire = fire
	end
	-- the frame of the newest nuclear launch the game told us of (no field before the first)
	if bridge.nukeLaunch then
		out.nuke_launch = bridge.nukeLaunch
	end
	-- the team's conversion level, as the game keeps it
	out.conversion = Spring.GetTeamRulesParam(myTeam, "mmLevel")
	bridge.lastFullFrame = frame
	-- the enemy projectiles near our micro units, where the host asked (the dodge)
	if bridge.microUnits then
		out.projectiles = bridge.projectiles(myTeam)
	end
	-- the features, every `featuresEvery` states where the host asked
	if cfg.featuresEvery > 0 then
		if featureStates % cfg.featuresEvery == 0 then
			out.features = featureList(defs)
		end
		featureStates = featureStates + 1
	end
	events = {}
	return out
end

--------------------------------------------------------------------------------
-- Micro states

-- Per definition: is it a fighter (mobile, armed, no factory; the commander counts), its longest range against ground
-- or air (interceptors and shields left out), and the numbers of its first weapon that hits ground targets and of its
-- first manual-fire weapon.
local fighterDefs = {}

local function fighterInfo(defID)
	local f = fighterDefs[defID]
	if f == nil then
		local ud = UnitDefs[defID]
		local w = weaponInfo(ud)
		f = {
			fighter = w.weapons > 0 and ud.speed > 0 and not ud.isFactory,
			range = math.max(w.ground_range, w.air_range),
			groundWeapon = w.groundIndex,
			manualWeapon = w.manualIndex,
		}
		fighterDefs[defID] = f
	end
	return f
end

-- Velocity in elmos per second (the engine's is per frame); 0, 0 for a unit out of sight.
local function velocity(unitID)
	local vx, _, vz = spGetUnitVelocity(unitID)
	return round1((vx or 0) * FPS), round1((vz or 0) * FPS)
end

-- An enemy's entry in a micro state, with velocity and health; nil when it has no place.
local function microEnemy(unitID, team, defs)
	local x, _, z = spGetUnitPosition(unitID)
	if not x then
		return nil
	end
	local name = nameOf(unitID, defs)
	local vx, vz = velocity(unitID)
	local hp, maxHp = spGetUnitHealth(unitID)
	return { id = unitID, def = name, team = team, x = round1(x), z = round1(z), vx = vx, vz = vz,
		hp = hp and round1(hp) or nil, max_hp = maxHp and round1(maxHp) or nil }
end

-- A fighter's weapon state: seconds to reload, the weapon's target and whether a player set it, the fire state, the
-- D-gun loaded. Nil fields where the engine does not say.
local function weaponState(unitID, f, frame)
	local s = {}
	local reloadFrame = spGetUnitWeaponState(unitID, f.groundWeapon or 1, "reloadFrame")
	if type(reloadFrame) == "number" then
		s.reloaded = reloadFrame <= frame
		s.reload_s = round1(math.max(0, reloadFrame - frame) / FPS * 10) / 10
	end
	if f.manualWeapon then
		local manualFrame = spGetUnitWeaponState(unitID, f.manualWeapon, "reloadFrame")
		if type(manualFrame) == "number" then
			s.manual_ready = manualFrame <= frame
		end
	end
	if f.groundWeapon then
		local kind, user, target = spGetUnitWeaponTarget(unitID, f.groundWeapon)
		s.wtarget_set = user == true
		-- a unit target (kind 1) of another ally team only
		if kind == 1 and type(target) == "number" and spGetUnitAllyTeam(target) ~= myAllyTeam then
			s.wtarget = target
		end
	end
	local st = spGetUnitStates(unitID)
	if st and type(st.firestate) == "number" then
		s.fire_state = st.firestate
	end
	return s
end

-- The enemies within `radius` of (x, z): each joins the micro state's list (once). Returns whether there was one.
local function nearEnemies(x, z, radius, listed, enemies, defs)
	local near = false
	for _, other in ipairs(spGetUnitsInCylinder(x, z, radius) or {}) do
		local team = enemyTeam(other)
		if team then
			near = true
			if not listed[other] then
				listed[other] = true
				enemies[#enemies + 1] = microEnemy(other, team, defs)
			end
		end
	end
	return near
end

-- A micro state: our fighters with an enemy within their weapon range plus the reach (or hit lately), with velocities
-- and weapon state; the enemies near them (in sight or on radar), with velocities and health; the hits and the enemies
-- gone. Nil when there is nothing to say (no message, no wait).
local function buildMicro(myTeam, frame)
	local units, enemies, listed, defs = {}, {}, {}, {}
	for _, unitID in ipairs(spGetTeamUnits(myTeam) or {}) do
		local defID = spGetUnitDefID(unitID)
		local f = defID and fighterInfo(defID)
		if f and f.fighter then
			local x, _, z = spGetUnitPosition(unitID)
			if x then
				local near = nearEnemies(x, z, f.range + cfg.microReach, listed, enemies, defs)
				if near or (lastHit[unitID] and frame - lastHit[unitID] <= HIT_FRAMES) then
					local u = unitInfo(unitID, UnitDefs[defID], frame)
					u.vx, u.vz = velocity(unitID)
					-- the weapon state, by its first weapon that hits ground targets (weapon 1 may be the anti-air one)
					local ws = weaponState(unitID, f, frame)
					u.reloaded, u.reload_s, u.wtarget = ws.reloaded, ws.reload_s, ws.wtarget
					u.wtarget_set, u.fire_state, u.manual_ready = ws.wtarget_set, ws.fire_state, ws.manual_ready
					units[#units + 1] = u
				end
			end
		end
	end
	local projs
	if bridge.microUnits then
		-- the Taclang micro's units, our repairers and every enemy seen. Whether to send is decided before anything is
		-- added: a definition added to a micro state that is not sent would count as sent
		local needed = #units > 0 or next(hits) ~= nil or bridge.microNeeded(myTeam)
		projs = bridge.projectiles(myTeam)
		if projs and #projs > 0 then
			needed = true
		end
		if not needed then
			return nil
		end
		bridge.addMicroUnits(myTeam, frame, units, enemies, listed, defs)
	elseif #units == 0 and next(hits) == nil then
		return nil
	end
	seq = seq + 1
	return {
		v = PROTOCOL_VERSION,
		type = "micro",
		seq = seq,
		frame = frame,
		units = units,
		enemies = enemies,
		defs = defs,
		hits = takeHits(defs),
		gone = takeGone(),
		lag = takeLag(),
		micro_units = bridge.microUnits and true or nil,
		projectiles = projs,
	}
end

-- The enemy projectiles this player sees within `microProjectiles` elmos of the bounding box of our micro units (nil
-- where the host named no micro units or no distance): each its id, place, velocity (elmos per second), its weapon's
-- projectile speed, whether it tracks or is a beam, and the radius of its blast.
bridge.projectileDefs = {}
function bridge.projectiles(myTeam)
	local projectileDefs = bridge.projectileDefs
	local pad = bridge.microProjectiles or 0
	if not bridge.microUnits or pad <= 0 then
		return nil
	end
	local x1, z1, x2, z2 = math.huge, math.huge, -math.huge, -math.huge
	for _, unitID in ipairs(spGetTeamUnits(myTeam) or {}) do
		local defID = spGetUnitDefID(unitID)
		if defID and bridge.microUnits[defID] then
			local x, _, z = spGetUnitPosition(unitID)
			if x then
				x1, z1, x2, z2 = math.min(x1, x), math.min(z1, z), math.max(x2, x), math.max(z2, z)
			end
		end
	end
	local out = {}
	if x1 > x2 then
		return out
	end
	for _, p in ipairs(Spring.GetProjectilesInRectangle(x1 - pad, z1 - pad, x2 + pad, z2 + pad) or {}) do
		local team = Spring.GetProjectileTeamID(p)
		if team and team ~= myTeam and not Spring.AreTeamsAllied(team, myTeam) then
			local wdef = Spring.GetProjectileDefID(p)
			local info = wdef and projectileDefs[wdef]
			if wdef and info == nil then
				local wd = WeaponDefs[wdef]
				info = wd and {
					speed = round1((wd.projectilespeed or 0) * FPS),
					tracks = wd.tracks == true and (wd.turnRate or 0) > 0,
					beam = wd.type == "BeamLaser" or wd.type == "LightningCannon",
					aoe = round1(wd.damageAreaOfEffect), -- in Lua already the radius
				} or false
				projectileDefs[wdef] = info
			end
			local px, _, pz = Spring.GetProjectilePosition(p)
			local vx, _, vz = Spring.GetProjectileVelocity(p)
			if info and px and vx then
				out[#out + 1] = { id = p, x = round1(px), z = round1(pz), vx = round1(vx * FPS), vz = round1(vz * FPS),
					speed = info.speed, tracks = info.tracks, beam = info.beam, aoe = info.aoe }
			end
		end
	end
	return out
end

-- Adds to a micro state every finished unit of ours of the micro units' definitions and every finished repairer of ours
-- (a builder that is no factory; with its queue), those not in it yet, and every enemy this player sees (in sight or on
-- radar) not in it yet.
function bridge.addMicroUnits(myTeam, frame, units, enemies, listed, defs)
	local have = {}
	for _, u in ipairs(units) do
		have[u.id] = true
	end
	for _, unitID in ipairs(spGetTeamUnits(myTeam) or {}) do
		local defID = spGetUnitDefID(unitID)
		local ud = defID and UnitDefs[defID]
		local hp, _, _, _, build = spGetUnitHealth(unitID)
		if ud and hp and (build or 1) >= 1 then
			local micro = bridge.microUnits[defID] == true
			local repairer = not micro and ud.isBuilder and not ud.isFactory and (ud.buildSpeed or 0) > 0
				and ud.canRepair ~= false
			if (micro or repairer) and not have[unitID] then
				if spGetUnitPosition(unitID) then
					addDef(defs, defID)
					local u = unitInfo(unitID, ud, frame)
					u.vx, u.vz = velocity(unitID)
					if repairer and u.queue > 0 then
						u.jobs = unitJobs(unitID)
					end
					units[#units + 1] = u
					have[unitID] = true
				end
			end
		end
	end
	for _, unitID in ipairs(spGetAllUnits() or {}) do
		if not listed[unitID] then
			local team = enemyTeam(unitID)
			local e = team and microEnemy(unitID, team, defs)
			if e then
				listed[unitID] = true
				enemies[#enemies + 1] = e
			end
		end
	end
end

-- Whether a finished micro unit of ours is hurt (under 99.9 % of its full health) or held: a micro state is due.
function bridge.microNeeded(myTeam)
	local mh = WG.TaclangMicroHold
	for _, unitID in ipairs(spGetTeamUnits(myTeam) or {}) do
		local defID = spGetUnitDefID(unitID)
		if defID and bridge.microUnits[defID] then
			local hp, maxHp, _, _, build = spGetUnitHealth(unitID)
			if hp and (build or 1) >= 1 and (((maxHp or 0) > 0 and hp < maxHp * 0.999)
				or (mh and mh.held and mh.held(unitID))) then
				return true
			end
		end
	end
	return false
end

--------------------------------------------------------------------------------
-- The link (LuaSocket, available to widgets loaded from a game archive)

local client
local inbuf = ""
local nextConnectFrame = 0
local warnedConnect = false
local failedConnects = 0
local gaveUp = false
local RETRY_FRAMES = 150
local CONNECT_TIMEOUT = 0.25

local function encode(t)
	return Json.encode(t) .. "\n"
end

local function closeLink()
	client:close()
	client = nil
end

local function sendRaw(line)
	client:settimeout(1)
	local ok, err = client:send(line)
	client:settimeout(0)
	if not ok then
		log("send failed: " .. tostring(err) .. "; link closed")
		closeLink()
		return false
	end
	return true
end

-- The map's start positions (by team number of the map's list), this team's own start position, and each start's team
-- and ally team in the same order, by which the host names an opposing team's start (nil where the engine does not
-- say).
local function startPositions(myTeam)
	local list = {}
	local teams = {}
	local positions = spGetMapStartPositions()
	if positions then
		local keys = {}
		for k in pairs(positions) do
			keys[#keys + 1] = k
		end
		table.sort(keys)
		for _, k in ipairs(keys) do
			local p = positions[k]
			list[#list + 1] = { x = round1(p[1]), z = round1(p[3]) }
			local ally = spGetTeamAllyTeam and spGetTeamAllyTeam(k)
			teams[#teams + 1] = { team = k, ally_team = ally }
		end
		if not spGetTeamAllyTeam or teams[1] == nil or teams[1].ally_team == nil then
			teams = nil
		end
	end
	local x, _, z = spGetTeamStartPosition(myTeam)
	local own = x and { x = round1(x), z = round1(z) } or nil
	return list, own, teams
end

local function hello(myTeam, frame)
	local starts, own, teams = startPositions(myTeam)
	return {
		start_positions = starts,
		start_teams = teams,
		start = own,
		wind = { min = round1(Game.windMin), max = round1(Game.windMax) },
		-- the map's tidal strength (the energy per second of a tidal rating of 1)
		tidal = round1(Game.tidal),
		-- the map's gravity, elmos a second squared
		gravity = round1(Game.gravity),
		v = PROTOCOL_VERSION,
		type = "hello",
		bridge = BRIDGE,
		engine = Engine.versionFull,
		game = Game.gameName .. " " .. Game.gameVersion,
		map = Game.mapName,
		map_size = { Game.mapSizeX, Game.mapSizeZ },
		team = myTeam,
		ally_team = myAllyTeam,
		frame = frame,
		frames_per_second = Game.gameSpeed,
		extractor_radius = Game.extractorRadius,
		state_every = cfg.every,
		lockstep = cfg.lockstep,
	}
end

-- The host's settings and what is sent once a connection, as they are before the host's `config`. microEvery: frames
-- between two micro states (0: none); microReach: elmos over the weapon range at which a fight begins; featuresEvery:
-- the features every so many states (0: never); featuresMin: the least metal of a feature sent.
local function resetHostConfig()
	cfg.microEvery = 0
	cfg.microReach = 200
	cfg.featuresEvery = 0
	cfg.featuresMin = 1
	cfg.killsGone = false
	featureStates = 0
	sentStates = {}
	stateCmds = {}
	sentDefs = {}
end

local function tryConnect(myTeam, frame)
	if not socket then
		if not warnedConnect then
			log("LuaSocket is not available to this widget; the link cannot start")
			warnedConnect = true
		end
		return
	end
	if gaveUp then
		return
	end
	local c = socket.tcp()
	-- A local host answers at once; a short limit keeps a missing host from stalling the game's frames.
	c:settimeout(CONNECT_TIMEOUT)
	local ok, err = c:connect(cfg.host, cfg.port)
	if not ok then
		c:close()
		failedConnects = failedConnects + 1
		if failedConnects >= cfg.retries then
			gaveUp = true
			log(string.format("no Taclang host at %s:%d after %d tries (%s); the link is given up", cfg.host, cfg.port,
				failedConnects, tostring(err)))
			return
		end
		if not warnedConnect then
			log(string.format("no Taclang host at %s:%d (%s); retrying every %d frames, at most %d tries", cfg.host,
				cfg.port, tostring(err), RETRY_FRAMES, cfg.retries))
			warnedConnect = true
		end
		nextConnectFrame = frame + RETRY_FRAMES
		return
	end
	failedConnects = 0
	resetHostConfig()
	c:setoption("tcp-nodelay", true)
	c:settimeout(0)
	client = c
	inbuf = ""
	log(string.format("connected to the Taclang host at %s:%d", cfg.host, cfg.port))
	sendRaw(encode(hello(myTeam, frame)))
end

-- Further widgets of the game that give our units orders or states by themselves, turned off only when the host's
-- `config` asks (`widgets_off`; "all" for this whole list).
bridge.EXTRA_AUTOMATION = {
	-- every construction turret: maneuver and a FIGHT with META (it reclaims enemy units), again whenever it is idle
	"ImmobileBuilder",
	-- a new turret frame: every idle (or fighting) turret in range is ordered to help build it
	"Priority Construction Turrets",
	-- a bomber at its creation: hold fire and hold position
	"BombersDefaultHoldFire",
	-- a fighter: idle mode fly
	"Set fighters on Fly mode",
	-- the units of its list: cloak on when finished
	"Auto Cloak Units",
	-- every hold-fire order (the host's too): a STOP and a target cancel at the queue's front
	"Holdfire Fix",
	-- the units of its list: hold fire when told to cloak, the old fire state again when told to uncloak
	"Cloak Fire State",
}

-- Whether a widget is on now (the widget handler's record, else whether it is found).
function bridge.widgetActive(name)
	local info = (widgetHandler.knownWidgets or {})[name]
	local active = info and info.active
	if active == nil and widgetHandler.IsWidgetKnown and widgetHandler:IsWidgetKnown(name) and widgetHandler.FindWidget then
		active = widgetHandler:FindWidget(name) ~= nil
	end
	return active == true
end

-- Which of the widgets of `names` are still on.
function bridge.stillOn(names)
	local still = {}
	for _, name in ipairs(names) do
		if bridge.widgetActive(name) then
			still[#still + 1] = name
		end
	end
	return still
end

-- Turns the widgets of `names` off; returns those turned off and those the game does not know.
function bridge.turnOff(names)
	local off, unknown = {}, {}
	for _, name in ipairs(names) do
		local known = widgetHandler.IsWidgetKnown and widgetHandler:IsWidgetKnown(name)
		if not known then
			unknown[#unknown + 1] = name
		elseif widgetHandler.DisableWidget and pcall(widgetHandler.DisableWidget, widgetHandler, name) then
			off[#off + 1] = name
		end
	end
	return off, unknown
end

-- Logs which of the widgets the host asked off are still on (the widget handler removes a widget after the call-in that
-- asked for it, so this runs a frame later: GameFrame).
function bridge.reportStillOn()
	local still = bridge.stillOn(bridge.offCheck or {})
	bridge.offCheck = nil
	log("widgets the host asked off, still on a frame later: " .. (#still > 0 and table.concat(still, ", ") or "none"))
end

-- Turns off the widgets the host's `config` names ("all": EXTRA_AUTOMATION) and logs which are off and which the game
-- does not know; the next GameFrame logs those still on.
function bridge.turnOffWidgets(names)
	local list = {}
	for _, n in ipairs(names) do
		if n == "all" then
			for _, e in ipairs(bridge.EXTRA_AUTOMATION) do
				list[#list + 1] = e
			end
		elseif type(n) == "string" then
			list[#list + 1] = n
		end
	end
	local off, unknown = bridge.turnOff(list)
	bridge.offCheck = off
	log("widgets turned off on the host's request: " .. (#off > 0 and table.concat(off, ", ") or "none")
		.. (#unknown > 0 and ("; not known to the game: " .. table.concat(unknown, ", ")) or ""))
end

-- The host's `orders`: carries them out and returns the state they answer.
function bridge.handleOrders(msg, myTeam)
	local applied = 0
	currentAck = tonumber(msg.ack)
	for i, order in ipairs(msg.orders or {}) do
		applyingIndex, applyingName = i, tostring(order.cmd)
		if applyOrder(i, order, myTeam) == true then
			applied = applied + 1
		end
	end
	applyingIndex, applyingName = nil, nil
	currentAck = nil
	-- the answer the game went on without (taclang_lag_max)
	if bridge.owed and tonumber(msg.ack) == bridge.owed.seq then
		bridge.owed.answered = true
	end
	sendMarker()
	if #(msg.orders or {}) > 0 then
		log(string.format("frame %d: %d of %d orders applied (ack %s)", spGetGameFrame(), applied, #msg.orders, tostring(msg.ack)))
	end
	return msg.ack
end

-- The host's `config`.
function bridge.handleConfig(msg)
	cfg.microEvery = math.max(0, math.floor(tonumber(msg.micro_every) or 0))
	cfg.microReach = tonumber(msg.micro_reach) or cfg.microReach
	cfg.featuresEvery = math.max(0, math.floor(tonumber(msg.features_every) or 0))
	cfg.featuresMin = tonumber(msg.features_min_metal) or 1
	-- our kills out of sight as `gone` (told by the gadget taclang_kills.lua)
	cfg.killsGone = msg.kills_gone == true
	if cfg.killsGone then
		log("our kills out of sight are reported as gone")
	end
	if cfg.featuresEvery > 0 then
		log(string.format("features every %d states (at least %g metal)", cfg.featuresEvery, cfg.featuresMin))
	end
	log(string.format("micro states every %d frames (reach %d elmos)", cfg.microEvery, cfg.microReach))
	if type(msg.widgets_off) == "table" and #msg.widgets_off > 0 then
		bridge.turnOffWidgets(msg.widgets_off)
	end
	-- the Taclang micro's units: every one of ours of those definitions and our repairers go into the micro states,
	-- and the hold widget is on (a config without them: off)
	local hadMicroUnits = bridge.microUnits ~= nil
	bridge.microUnits = nil
	bridge.microProjectiles = math.max(0, tonumber(msg.micro_projectiles) or 0)
	if type(msg.micro_units) == "table" and #msg.micro_units > 0 then
		-- the full states' own hits and gone start from what the next message would carry
		if not hadMicroUnits then
			bridge.startFull()
		end
		bridge.microUnits = {}
		for _, name in ipairs(msg.micro_units) do
			local ud = UnitDefNames[name]
			if ud then
				bridge.microUnits[ud.id] = true
			end
		end
		log("micro units in every micro state: " .. table.concat(msg.micro_units, ", ") .. " and our repairers")
	end
	local mh = WG.TaclangMicroHold
	if mh and mh.configure and (bridge.microUnits or mh.active()) then
		mh.configure(bridge.microUnits ~= nil)
	end
end

local function handleMessage(line, myTeam)
	local ok, msg = pcall(Json.decode, line)
	if not ok or type(msg) ~= "table" then
		log("unreadable message from the host: " .. string.sub(line, 1, 120))
		return nil
	end
	if msg.v ~= PROTOCOL_VERSION then
		log("message with protocol version " .. tostring(msg.v) .. " ignored (bridge speaks " .. PROTOCOL_VERSION .. ")")
		return nil
	end
	if msg.type == "orders" then
		return bridge.handleOrders(msg, myTeam)
	elseif msg.type == "log" then
		log("host: " .. tostring(msg.text))
	elseif msg.type == "config" then
		bridge.handleConfig(msg)
	elseif msg.type == "terrain_ask" then
		-- the terrain is sent at the end of this frame (GameFrame), not inside a lockstep wait
		bridge.terrainAsked = tonumber(msg.cell) or 16
		log(string.format("the host asks for the terrain in cells of %s elmos", tostring(msg.cell)))
	elseif msg.type == "quit" then
		log("host asked to end the game")
		spSendCommands("quitforce")
	else
		log("unknown message type " .. tostring(msg.type))
	end
	return nil
end

-- The next whole line from the host, waiting at most `seconds`; nil when none came. Closes the link when the host did.
local function readLine(seconds)
	client:settimeout(seconds)
	local line, err, partial = client:receive("*l", inbuf)
	client:settimeout(0)
	inbuf = not line and partial or ""
	if err == "closed" then
		log("the Taclang host closed the link")
		closeLink()
	end
	return line
end

-- Handles every complete line waiting on the socket.
local function pump(myTeam)
	while client do
		local line = readLine(0)
		if not line then
			break
		end
		handleMessage(line, myTeam)
	end
end

-- Lockstep: wait until the host acknowledges state `wanted` (or the wait limit passes).
local function waitForAck(myTeam, wanted)
	local start = Spring.GetTimer()
	while client do
		local remaining = cfg.waitSeconds - Spring.DiffTimers(Spring.GetTimer(), start)
		if remaining <= 0 then
			log("lockstep: no orders for state " .. wanted .. " within the wait limit")
			return
		end
		local line = readLine(remaining)
		if line and handleMessage(line, myTeam) == wanted then
			return
		end
	end
end

--------------------------------------------------------------------------------
-- The game goes on while the host thinks (mod option taclang_lag_max above 0, in lockstep): from frame OWED_FROM on a
-- state's answer is not awaited at once. It is "owed": read as it comes, and waited for `lagMax` frames after the state
-- at the latest. No micro state is sent meanwhile (the host would answer it only after the state). Before that frame
-- the terrain and the settings are exchanged, so the wait is at once.

bridge.OWED_FROM = 900
bridge.owed = nil -- {seq, frame, answered}: the state whose answer is still to come
bridge.stateFrames = {} -- seq -> the frame of a state sent, for the orders' age
bridge.age = { n = 0, sum = 0, max = 0, hist = {} } -- frames from a state to its orders' execution, this game minute
bridge.ms = { state = 0, micro = 0, wait = 0 } -- milliseconds in buildState, buildMicro and waiting, this game minute

-- `f(a, b)`; with `lagMax` above 0 its milliseconds are added to bridge.ms[what].
function bridge.timed(what, f, a, b)
	if cfg.lagMax <= 0 then
		return f(a, b)
	end
	local start = Spring.GetTimer()
	local result = f(a, b)
	bridge.ms[what] = bridge.ms[what] + Spring.DiffTimers(Spring.GetTimer(), start) * 1000
	return result
end

-- The owed answer: read where it has come, waited for where `lagMax` frames have passed, dropped where the link closed.
function bridge.settle(myTeam, frame)
	local owed = bridge.owed
	if client then
		pump(myTeam)
	end
	if client and not owed.answered then
		if frame - owed.frame < cfg.lagMax then
			return
		end
		bridge.timed("wait", waitForAck, myTeam, owed.seq)
	end
	bridge.owed = nil
end

-- An order reached the simulation: its age, where it answers a state (a micro state's orders are not counted).
function bridge.addAge(ack, frame)
	local from = ack and bridge.stateFrames[ack]
	if not from then
		return
	end
	local t, age = bridge.age, frame - from
	t.n, t.sum, t.max = t.n + 1, t.sum + age, math.max(t.max, age)
	t.hist[age] = (t.hist[age] or 0) + 1
end

-- The game minute's second line, with `lagMax` above 0.
function bridge.logAge(frame)
	local t, ms = bridge.age, bridge.ms
	local p95, upTo = 0, 0
	for age = 0, t.max do
		upTo = upTo + (t.hist[age] or 0)
		if upTo >= 0.95 * t.n then
			p95 = age
			break
		end
	end
	log(string.format("f%d order age over the last minute: %d orders, mean %.1f frames, p95 %d, max %d; ms in "
		.. "buildState %.0f, buildMicro %.0f, waiting %.0f", frame, t.n, t.n > 0 and t.sum / t.n or 0, p95, t.max,
		ms.state, ms.micro, ms.wait))
	bridge.age = { n = 0, sum = 0, max = 0, hist = {} }
	bridge.ms = { state = 0, micro = 0, wait = 0 }
	for n, from in pairs(bridge.stateFrames) do
		if from < frame - 1800 then
			bridge.stateFrames[n] = nil
		end
	end
end

--------------------------------------------------------------------------------
-- Call-ins

local myTeam

-- The game's own player widgets that give this player's units orders or states by themselves (builders guarding a
-- factory, idle builders repairing, factories holding position, ...). They are turned off, so that every order the
-- team's units get comes from the host; `taclang_keep_widgets=1` keeps them.
local AUTOMATION = {
	"Factory Guard Default On",
	"Idle Constructor Guard After Build",
	"Auto Repair Idle Builders",
	"Guard damaged constructors",
	"Factory hold position",
	"Factory Assist Fix",
	"DGun Stall Assist",
	"Builder Priority",
	"Factory Auto-Repeat",
	"Everything hold position",
	-- removes a finished building's command from every builder near it: an order the host did not give
	"Clean Builder Queue",
}

local function disableAutomation()
	local off = bridge.turnOff(AUTOMATION)
	if #off > 0 then
		log("player automation widgets turned off: " .. table.concat(off, ", "))
	end
end

-- The widget handler inserts its start-up list after this widget's Initialize, so a widget turned off there can load
-- anyway ("Factory Guard Default On" does). The first GameFrame turns the list off again and logs which widgets are
-- still on (none, when it worked).
local automationChecked = false

local function recheckAutomation()
	automationChecked = true
	if cfg.keepWidgets then
		return
	end
	disableAutomation()
	local still = bridge.stillOn(AUTOMATION)
	log("taclang_bridge: automation widgets still on after game start: " .. (#still > 0 and table.concat(still, ", ") or "none"))
end

function widget:Initialize()
	readConfig()
	resetHostConfig()
	if cfg.mode == "off" then
		widgetHandler:RemoveWidget(self)
		return
	end
	if spGetSpectatingState() then
		log("this player is a spectator; the bridge needs a player with a team")
		widgetHandler:RemoveWidget(self)
		return
	end
	myTeam = spGetMyTeamID()
	myAllyTeam = spGetMyAllyTeamID()
	gaiaTeam = spGetGaiaTeamID()
	myPlayerID = spGetMyPlayerID()
	log(string.format("%s loaded: mode %s, team %d, state every %d frames%s, quit frame %d",
		BRIDGE, cfg.mode, myTeam, cfg.every, cfg.lockstep and ", lockstep" or "", cfg.quitFrame))
	if not cfg.keepWidgets then
		disableAutomation()
	end
	-- the plants that stand already (a widget loaded into a running game)
	for _, unitID in ipairs(spGetTeamUnits(myTeam) or {}) do
		bridge.notePlant(unitID, spGetUnitDefID(unitID), myTeam)
	end
	-- the gadget taclang_kills.lua tells of our kills out of sight (taken only with cfg.killsGone)
	widgetHandler:RegisterGlobal(widget, "TaclangKill", bridge.killOutOfSight)
end

local function ensureSpots()
	if not metalSpots then
		metalSpots = loadMetalSpots()
		log("metal spots on " .. Game.mapName .. ": " .. #metalSpots)
	end
end

function widget:GameFrame(frame)
	if not automationChecked then
		recheckAutomation()
	end
	-- the widgets the host asked off, a frame later
	if bridge.offCheck then
		bridge.reportStillOn()
	end
	if cfg.quitFrame > 0 and frame >= cfg.quitFrame then
		log(string.format("quit frame %d reached; ending the game", cfg.quitFrame))
		cfg.quitFrame = 0
		if client and sendRaw(encode({ v = PROTOCOL_VERSION, type = "bye", frame = frame, reason = "quit_frame" })) then
			closeLink()
		end
		spSendCommands("quitforce")
		return
	end
	if frame > 0 and frame % 1800 == 0 then
		logLag(frame)
		if cfg.lagMax > 0 then
			bridge.logAge(frame)
		end
	end
	-- the last state's answer, where the game went on without it (taclang_lag_max)
	if bridge.owed then
		bridge.settle(myTeam, frame)
	end
	if frame % cfg.every ~= 0 then
		if client then
			pump(myTeam)
			-- a micro tick, between the states, while the host asked for them (none while a state's answer is owed)
			if client and cfg.microEvery > 0 and frame % cfg.microEvery == 0 and not bridge.owed then
				local micro = bridge.timed("micro", buildMicro, myTeam, frame)
				if micro and sendRaw(encode(micro)) and cfg.lockstep then
					bridge.timed("wait", waitForAck, myTeam, micro.seq)
				end
			end
		end
		return
	end
	ensureSpots()
	if not client then
		if frame >= nextConnectFrame then
			tryConnect(myTeam, frame)
		end
		if not client then
			return
		end
	end
	pump(myTeam)
	if not client then
		return
	end
	local state = bridge.timed("state", buildState, myTeam, frame)
	if sendRaw(encode(state)) and cfg.lockstep then
		if cfg.lagMax > 0 then
			bridge.stateFrames[state.seq] = frame
		end
		if cfg.lagMax > 0 and frame >= bridge.OWED_FROM then
			bridge.owed = { seq = state.seq, frame = frame }
		else
			bridge.timed("wait", waitForAck, myTeam, state.seq)
		end
	end
	-- the terrain the host asked for, once, before the next state
	if bridge.terrainAsked and client then
		local ok, line, nx, nz, cell, ms = pcall(bridge.terrainLine, bridge.terrainAsked, frame)
		bridge.terrainAsked = nil
		if ok and line then
			sendRaw(line .. "\n")
			log(string.format("terrain sent: %d x %d cells of %d elmos, %d bytes, made in %.0f ms", nx, nz, cell, #line, ms))
		else
			log("terrain failed: " .. tostring(line))
		end
	end
end

local function unitEvent(kind, unitID, unitDefID, unitTeam)
	if unitTeam ~= myTeam then
		return
	end
	local ud = UnitDefs[unitDefID]
	pushEvent({ type = kind, unit = unitID, def = ud.name, frame = spGetGameFrame() })
	if kind == "finished" then
		local x, _, z = spGetUnitPosition(unitID)
		log(string.format("frame %d: %s %d finished at (%.0f, %.0f)%s", spGetGameFrame(), ud.name, unitID, x or -1, z or -1,
			isExtractorDef(ud) and " (metal extractor)" or ""))
	end
end

function widget:UnitCreated(unitID, unitDefID, unitTeam)
	bridge.notePlant(unitID, unitDefID, unitTeam)
	unitEvent("created", unitID, unitDefID, unitTeam)
end

function widget:UnitFinished(unitID, unitDefID, unitTeam)
	unitEvent("finished", unitID, unitDefID, unitTeam)
end

-- One of ours taken aboard a transport, or set down.
function bridge.cargoEvent(kind, unitID, unitDefID, unitTeam, transportID)
	if unitTeam == myTeam then
		pushEvent({ type = kind, unit = unitID, def = UnitDefs[unitDefID].name, carrier = transportID,
			frame = spGetGameFrame() })
		log(string.format("frame %d: unit %d %s (transport %d)", spGetGameFrame(), unitID, kind, transportID))
	end
end

-- An enemy's unit became ours (a capture): the host forgets it as an enemy.
function widget:UnitGiven(unitID, unitDefID, newTeam, oldTeam)
	bridge.notePlant(unitID, unitDefID, newTeam)
	if newTeam == myTeam and oldTeam and not Spring.AreTeamsAllied(oldTeam, myTeam) then
		bridge.foeBuildings[unitID] = nil
		pushEvent({ type = "captured", unit = unitID, def = UnitDefs[unitDefID].name, frame = spGetGameFrame() })
	end
end

function widget:UnitLoaded(unitID, unitDefID, unitTeam, transportID, transportTeam)
	bridge.cargoEvent("loaded", unitID, unitDefID, unitTeam, transportID)
end

function widget:UnitUnloaded(unitID, unitDefID, unitTeam, transportID, transportTeam)
	bridge.cargoEvent("unloaded", unitID, unitDefID, unitTeam, transportID)
end

function widget:UnitDestroyed(unitID, unitDefID, unitTeam)
	bridge.plants[unitID] = nil
	bridge.foeBuildings[unitID] = nil
	pendingOrders[unitID] = nil
	frontMoves[unitID] = nil
	lastHit[unitID] = nil
	hits[unitID] = nil
	bridge.fireReload[unitID] = nil
	bridge.fireXp[unitID] = nil
	bridge.fullHits[unitID] = nil
	if unitTeam ~= myTeam and spGetUnitAllyTeam(unitID) ~= myAllyTeam then
		-- an enemy seen destroyed: the host forgets it at once
		addGone(unitID)
	end
	unitEvent("destroyed", unitID, unitDefID, unitTeam)
end

-- Whether a hit has named its attacker yet (logged once).
local reportedAttacker = false

-- Adds a hit to the sums of `store`; `by` holds the attacker's id, place and definition (nil: none seen).
local function addHit(store, unitID, damage, frame, by)
	local h = store[unitID]
	if not h then
		h = { damage = 0 }
		store[unitID] = h
	end
	h.damage = h.damage + damage
	h.frame = frame
	if by then
		h.attacker, h.ax, h.az, h.attackerDefID = by.id, by.x, by.z, by.defID
	end
end

-- One of our units lost health: summed per unit until the next message, with the last attacker the engine names (only
-- one this player can see) and where it stood.
function widget:UnitDamaged(unitID, unitDefID, unitTeam, damage, paralyzer, weaponDefID, projectileID, attackerID,
	attackerDefID, attackerTeam)
	if unitTeam ~= myTeam or paralyzer or (damage or 0) <= 0 then
		return
	end
	-- BAR's widget handler passes the call-in no attacker: the engine's last attacker of the unit, which the hit has
	-- just set (an enemy in sight or on radar; none when it is neither, or the hit had no attacker).
	if not attackerID then
		local a = spGetUnitLastAttacker(unitID)
		if type(a) == "number" then
			attackerID, attackerDefID = a, nil
			if not reportedAttacker then
				reportedAttacker = true
				log("hits name their attacker (the engine's last attacker of the unit)")
			end
		end
	end
	local frame = spGetGameFrame()
	local by
	if attackerID and spValidUnitID(attackerID) and spGetUnitAllyTeam(attackerID) ~= myAllyTeam then
		local ax, _, az = spGetUnitPosition(attackerID)
		if ax then
			by = { id = attackerID, x = round1(ax), z = round1(az), defID = attackerDefID or spGetUnitDefID(attackerID) }
		end
	end
	lastHit[unitID] = frame
	addHit(hits, unitID, damage, frame, by)
	-- with the Taclang micro's units the full states keep their own sums (a micro state takes `hits`)
	if bridge.microUnits then
		addHit(bridge.fullHits, unitID, damage, frame, by)
	end
end

-- An order of this player reached the unit in the simulation: its oldest pending order with that command is no longer
-- pending. The command must match: another widget's order for the unit (BAR's "Clean Builder Queue" removing a finished
-- build) must not end ours while it is still on its way. Orders of other players and of synced code (the game's
-- gadgets: player -1) do not count.
function widget:UnitCommand(unitID, unitDefID, unitTeam, cmdID, cmdParams, cmdOpts, cmdTag, playerID, fromSynced, fromLua)
	if unitTeam ~= myTeam or (playerID ~= nil and playerID ~= myPlayerID) then
		return
	end
	local list = pendingOrders[unitID]
	-- an order of the micro widget's own (given before this bridge's oldest of that command) is not ours
	local micro = bridge.micro()
	if micro then
		local first
		for _, p in ipairs(list or {}) do
			if p.cmd == cmdID then
				first = p.frame
				break
			end
		end
		if micro.claim(unitID, cmdID, first) then
			return
		end
	end
	if not list then
		return
	end
	local given
	for i, p in ipairs(list) do
		if p.cmd == cmdID then
			given = table.remove(list, i)
			break
		end
	end
	if #list == 0 then
		pendingOrders[unitID] = nil
	end
	if not given then
		return
	end
	local lag = spGetGameFrame() - given.frame
	addLag(lagAcc, lag)
	addLag(lagTotal, lag)
	if cfg.lagMax > 0 then
		bridge.addAge(given.ack, spGetGameFrame())
	end
	if not reportedLag then
		reportedLag = true
		log(string.format("orders reach the simulation %d frames after they are given (the first one seen)", lag))
	end
end

-- A marker of this player came back: every order given before it was handled by the simulation.
function widget:RecvLuaMsg(msg, playerID)
	if playerID ~= myPlayerID or type(msg) ~= "string" or string.sub(msg, 1, #MARK_PREFIX) ~= MARK_PREFIX then
		return false
	end
	local n = tonumber(string.sub(msg, #MARK_PREFIX + 1))
	if n then
		markerBack(n)
	end
	return true
end

-- The game tells every enemy player of a nuclear launch ("NukeLaunched PLAYER"): the newest one's frame.
-- "AlliedNukeLaunched" does not count. In a headless engine the game leaves out the part that passes this on.
function widget:NotificationEvent(msg)
	if msg == "NukeLaunched " .. tostring(myPlayerID) then
		bridge.nukeLaunch = spGetGameFrame()
	end
end

function widget:UnitIdle(unitID, unitDefID, unitTeam)
	unitEvent("idle", unitID, unitDefID, unitTeam)
end

function widget:GameOver(winningAllyTeams)
	-- The ally team taken at the start: a defeated player spectates, and its "own" ally team is then another one's.
	local won = false
	for _, a in ipairs(winningAllyTeams or {}) do
		if a == myAllyTeam then
			won = true
		end
	end
	log("game over at frame " .. spGetGameFrame() .. (won and ": this team won" or ": this team did not win"))
	if client then
		sendRaw(encode({ v = PROTOCOL_VERSION, type = "game_over", frame = spGetGameFrame(), winners = winningAllyTeams or {}, won = won }))
	end
end

function widget:Shutdown()
	widgetHandler:DeregisterGlobal(widget, "TaclangKill")
	if client then
		pcall(sendRaw, encode({ v = PROTOCOL_VERSION, type = "bye", frame = spGetGameFrame(), reason = "shutdown" }))
		if client then
			closeLink()
		end
	end
end
