-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Alerts for the jobs on duty, as a police dispatch: one blinking mark on their map, and a card each one answers
-- with a key: yes sets their GPS route there and tells the others who goes, no puts it away. One question at a time
-- for each of them: the others wait their turn. Other resources raise one (a robbery's alarm):
--
--   local id = call("nextm_jobs", "alert", { x = 1, y = 2, z = 3, place = "Grove St. shop", text = "Alarm: hold-up at
--     Grove St. shop.", label = "Hold-up", code = "10-90", icon = "blip_cash_robbery", colour = "red",
--     jobs = { "law" }, seconds = 300, key = "robbery:12" })
--
-- code: the short radio code before the label on the card.
-- caller: the citizen id of who asked for help, told once when somebody goes. askCaller = false: they aren't asked
-- themselves (an officer's panic button). urgent = true: asked before what else waits.
-- For a screen of its own (nextm_police): alertList(source), alertGo(source, id), alertLeave(source, id),
-- alertClose(source, id).
--
-- Gives the alert's number, or nil and why. The same `key` while it lasts is the same alert, moved and made longer,
-- never asked again. call("nextm_jobs", "alertEnd", id or key) ends one early.

local say = Jobs.say
local rule = Config.dispatch.alerts

local alerts = {} -- id -> {id, key, jobs, x, y, z, place, text, label, code, icon, colour, raised, till, going}
local last = 0
-- source -> {current = {id, serial}?, queue = {id}}: what each one is asked, and what waits.
local offers = {}
local serial = 0

local function hears(p, a): boolean
	return p.source ~= nil and p.job ~= nil and p.job.onDuty == true and table.find(a.jobs, p.job.type) ~= nil
end

local function live(id)
	local a = alerts[id]
	return a and a.till > now() and a or nil
end

-- What their map shows: every alert they hear, with what is left of it.
local function send_map(p)
	if not p.source then
		return
	end
	local list = {}
	for _, a in alerts do
		local left = a.till - now()
		if left > 0 and hears(p, a) then
			table.insert(list, {
				id = a.id,
				x = a.x, y = a.y, z = a.z,
				label = a.label,
				icon = a.icon,
				colour = a.colour,
				seconds = math.ceil(left),
				flash = math.max(0, math.ceil(a.raised + rule.flash - now())),
			})
		end
	end
	table.sort(list, function(x, y)
		return x.id > y.id -- the newest first: past the map's limit, the oldest go
	end)
	net.emit(p.source, "nextm_jobs:alerts", list, { blink = rule.blink, build = rule.buildFlash == true })
end

local function send_maps()
	for _, p in NextM.getPlayers() do
		send_map(p)
	end
end

local function keys()
	return string.upper(rule.keys.yes), string.upper(rule.keys.no)
end

local ask_next -- below

-- Who goes there, by name.
local function going(a)
	local names = {}
	for source in a.going do
		local who = NextM.getPlayer(source)
		if who and hears(who, a) then
			table.insert(names, who.fullname)
		end
	end
	table.sort(names)
	return names
end

local function card(a)
	return { id = a.id, code = a.code, label = a.label, text = a.text, place = a.place, age = os.time() - a.at, urgent = a.urgent, going = going(a) }
end

-- The cards on their screen: the one they are asked about, then those that wait.
local function show(p)
	local o = p.source and offers[p.source]
	local a = o and o.current and live(o.current.id)
	if not a then
		return
	end
	local cards, more = { card(a) }, 0
	for _, id in o.queue do
		local w = live(id)
		if w and hears(p, w) and not w.going[p.source] then
			if #cards <= rule.waiting then
				table.insert(cards, card(w))
			else
				more += 1
			end
		end
	end
	local yes, no = keys()
	net.emit(p.source, "nextm_jobs:offer", {
		id = a.id, seconds = math.max(1, o.current.till - now()), all = rule.ask, yes = rule.keys.yes, no = rule.keys.no,
		cards = cards, more = more,
		title = say("alertTitle"), plain = say("alertAsk", { text = a.text, yes = yes, no = no }), -- for a game whose page doesn't work
	})
end

-- Everyone whose cards show alert `id`: something about it changed.
local function show_about(id)
	for source, o in offers do
		local p = o.current and NextM.getPlayer(source)
		if p and (o.current.id == id or table.find(o.queue, id)) then
			show(p)
		end
	end
end

-- Their question is over (answered, too late, gone): the next one waiting.
local function done(p)
	local o = offers[p.source]
	if o then
		o.current = nil
	end
	ask_next(p)
end

function ask_next(p)
	local o = p.source and offers[p.source]
	if not o or o.current then
		return
	end
	while #o.queue > 0 do
		local a = live(table.remove(o.queue, 1))
		if a and hears(p, a) and not a.going[p.source] then
			serial += 1
			local mine = serial
			o.current = { id = a.id, serial = mine, till = now() + rule.ask }
			show(p)
			set_timeout(rule.ask * 1000, function()
				local still = p.source and offers[p.source]
				if still and still.current and still.current.serial == mine then
					net.emit(p.source, "nextm_jobs:offer", false)
					done(p)
				end
			end)
			return
		end
	end
	net.emit(p.source, "nextm_jobs:offer", false)
end

-- Asks `p` about alert `a`: now, or after the one they are asked about.
local function offer(p, a)
	local o = offers[p.source]
	if not o then
		o = { queue = {} }
		offers[p.source] = o
	end
	if (o.current and o.current.id == a.id) or table.find(o.queue, a.id) then
		return
	end
	table.insert(o.queue, a.urgent and 1 or #o.queue + 1, a.id)
	while #o.queue > math.max(1, rule.queue) do
		table.remove(o.queue, a.urgent and 2 or 1)
	end
	if o.current then
		return show(p) -- one more under it
	end
	ask_next(p)
end

-- Whether `v` is a list of job types.
local function job_list(v): boolean
	if type(v) ~= "table" or #v == 0 then
		return false
	end
	for _, t in v do
		if type(t) ~= "string" then
			return false
		end
	end
	return true
end

local function text(v, most: number): string?
	if type(v) ~= "string" then
		return nil
	end
	local s = NextM.trim((v:gsub("%c", " ")))
	local length = utf8.len(s)
	if not length or length == 0 then
		return nil
	end
	return length > most and s:sub(1, utf8.offset(s, most + 1) - 1) or s -- letters, not bytes: never half of one
end

-- The alert's number and how many were told, or nil and why.
local function raise(def)
	if type(def) ~= "table" then
		return nil, "the alert must be a table"
	end
	local x, y, z = tonumber(def.x), tonumber(def.y), tonumber(def.z)
	if not (x and y and z) or x ~= x or y ~= y or z ~= z or math.abs(x) > 99999 or math.abs(y) > 99999 or math.abs(z) > 99999 then
		return nil, "x, y and z must be numbers"
	end
	local jobs = def.jobs == nil and { "law" } or def.jobs
	if not job_list(jobs) then
		return nil, "jobs must be a list of job types"
	end
	local place = text(def.place, 80) or say("whereUnknown")
	local key = def.key ~= nil and tostring(def.key):sub(1, 64) or nil
	local seconds = math.clamp(tonumber(def.seconds) or 300, 5, 3600)
	if key then
		for _, a in alerts do
			if a.key == key and a.till > now() then
				-- The same thing again: moved and longer, not a new question.
				a.x, a.y, a.z, a.till = x, y, z, math.max(a.till, now() + seconds)
				a.place = text(def.place, 80) or a.place
				local more, heard = text(def.text, 200), 0
				for _, p in NextM.getPlayers() do
					if hears(p, a) then
						heard += 1
						if more and more ~= a.text then
							p:notify(more, "warning", Config.dispatch.ms)
							net.emit(p.source, "chat:add", { kind = "system", text = more })
						end
						-- A panic button again: who goes gets the new place, the others are asked again.
						if a.urgent and a.going[p.source] then
							net.emit(p.source, "nextm_jobs:route", { x = x, y = y, z = z, fail = say("alertNoRoute") })
						elseif a.urgent and rule.ask > 0 and p.citizenid ~= a.caller then
							offer(p, a)
						end
					end
				end
				a.text = more or a.text
				show_about(a.id)
				send_maps()
				return a.id, heard
			end
		end
	end
	last += 1
	local a = {
		id = last,
		key = key,
		jobs = table.clone(jobs),
		x = x, y = y, z = z,
		place = place,
		text = text(def.text, 200) or place,
		label = text(def.label, 32) or text(place, 32),
		code = text(def.code, 8),
		icon = text(def.icon, 64),
		colour = text(def.colour, 16),
		raised = now(),
		till = now() + seconds,
		going = {},
		at = os.time(),
		caller = type(def.caller) == "string" and def.caller or nil,
		urgent = def.urgent == true,
	}
	alerts[a.id] = a
	local told = 0
	for _, p in NextM.getPlayers() do
		if hears(p, a) then
			told += 1
			-- The line in the chat can be read again once the notice has gone.
			net.emit(p.source, "chat:add", { kind = "system", text = a.text })
			if def.askCaller == false and p.citizenid == a.caller then
				continue
			elseif rule.ask > 0 then
				offer(p, a)
			else
				p:notify(a.text, "warning", Config.dispatch.ms)
			end
		end
	end
	send_maps()
	return a.id, told
end
Jobs.raise = raise

local function finish(id)
	if alerts[id] then
		alerts[id] = nil
		send_maps()
		for source, o in offers do
			local p = NextM.getPlayer(source)
			if p and o.current and o.current.id == id then
				net.emit(source, "nextm_jobs:offer", false)
				done(p)
			elseif p then
				show(p) -- it may have been one of those waiting
			end
		end
	end
end

provide("alert", function(def)
	return raise(def)
end)

provide("alertEnd", function(which)
	for id, a in alerts do
		if id == which or (a.key ~= nil and a.key == which) then
			finish(id)
			return true
		end
	end
	return false
end)

-- They go: the route on their map, the others told, and who asked for help.
local function respond(p, a)
	local again = a.going[p.source]
	a.going[p.source] = true
	net.emit(p.source, "nextm_jobs:route", { x = a.x, y = a.y, z = a.z, fail = say("alertNoRoute") })
	p:notify(say("alertGo", { place = a.place }), "success")
	if again then
		return
	end
	show_about(a.id)
	if rule.others then
		local line = say("alertOther", { name = p.fullname, place = a.place })
		for _, other in NextM.getPlayers() do
			if other ~= p and hears(other, a) then
				other:notify(line, "info")
				net.emit(other.source, "chat:add", { kind = "system", text = line })
			end
		end
	end
	local caller = a.caller and a.caller ~= p.citizenid and not a.comforted and NextM.getPlayerByCitizenId(a.caller)
	if caller then
		a.comforted = true
		caller:notify(say("alertComing"), "success", 8000)
	end
end

-- The one asked about it now isn't any more: they chose elsewhere.
local function settled(p, id)
	local o = offers[p.source]
	if o and o.current and o.current.id == id then
		net.emit(p.source, "nextm_jobs:offer", false)
		done(p)
	end
end

provide("alertList", function(source)
	local p = NextM.getPlayer(source)
	local list = {}
	for _, a in alerts do
		if p and a.till > now() and hears(p, a) then
			table.insert(list, { id = a.id, code = a.code, label = a.label, text = a.text, place = a.place, at = a.at, urgent = a.urgent, going = going(a), mine = a.going[source] == true })
		end
	end
	table.sort(list, function(x, y)
		return if x.urgent ~= y.urgent then x.urgent else x.id > y.id
	end)
	return list
end)

provide("alertGo", function(source, id)
	local p, a = NextM.getPlayer(source), live(id)
	if not p or not a or not hears(p, a) then
		return false
	end
	respond(p, a)
	settled(p, id)
	return true
end)

-- They turn back: no longer counted among those who go.
provide("alertLeave", function(source, id)
	local p, a = NextM.getPlayer(source), live(id)
	if not p or not a or not hears(p, a) or not a.going[source] then
		return false
	end
	a.going[source] = nil
	show_about(a.id)
	return true
end)

provide("alertClose", function(source, id)
	local p, a = NextM.getPlayer(source), live(id)
	if not p or not a or not hears(p, a) then
		return false
	end
	local line = say("alertClosed", { name = p.fullname, place = a.place })
	for _, other in NextM.getPlayers() do
		if other ~= p and hears(other, a) then
			net.emit(other.source, "chat:add", { kind = "system", text = line })
		end
	end
	finish(id)
	return true
end)

-- Their answer. Only to what they are asked now, and checked again: the alert may be over, they may be off duty.
net.on("nextm_jobs:answer", function(source, id, yes)
	local p = NextM.getPlayer(source)
	local o = offers[source]
	if not p or not o or not o.current or o.current.id ~= id or type(yes) ~= "boolean" then
		return
	end
	local a = live(id)
	if not yes then
		p:notify(say("alertNo"), "info", 3000)
	elseif not a or not hears(p, a) then
		p:notify(say("alertGone"), "warning")
	else
		respond(p, a)
	end
	done(p)
end)

-- Once a second: alerts that are over. While one flashes, the maps are sent again now and then, for whoever came on
-- duty since.
set_interval(1000, function()
	local gone = false
	for id, a in alerts do
		if a.till <= now() then
			alerts[id] = nil
			gone = true
		end
	end
	if gone then
		send_maps()
	end
end)
set_interval(15000, function()
	if next(alerts) then
		send_maps()
	end
end)

NextM.on("playerLoaded", send_map)
NextM.on("jobChanged", function(p)
	send_map(p)
	-- Off duty, or another job: what they were asked about no longer reaches them.
	local o = offers[p.source]
	if o and o.current then
		local a = live(o.current.id)
		if not a or not hears(p, a) then
			net.emit(p.source, "nextm_jobs:offer", false)
			done(p)
		end
	end
end)
NextM.on("playerUnloaded", function(_, _, source)
	if source then
		offers[source] = nil
		for _, a in alerts do
			a.going[source] = nil
		end
	end
end)
