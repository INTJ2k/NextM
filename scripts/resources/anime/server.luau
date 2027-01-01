-- /anime: an animation viewer. The server decides who may use it (see
-- config.luau), checks what is typed and keeps each player's favourites; the
-- player's own game shows the viewer and plays the animation on their own
-- character (anim.scenario, anim.play), which the others then see through the
-- usual body sync.
local config = if type(ANIME) == "table" then ANIME else {}
local ADMIN_ONLY = config.admin_only == true
local FAVOURITES_MOST = 100
local T = anime_text()

local function say(id: number, text: string)
	net.emit(id, "chat:add", {kind="system", text=text})
end

-- A name anim.play takes: 1 to 200 printable characters, no spaces.
local function name_ok(s: any): boolean
	return type(s) == "string" and #s >= 1 and #s <= 200 and s:match("^[!-~]+$") ~= nil
end

-- A scenario hash as the viewer sends it: 8 hex digits, not all zero.
local function hash_ok(s: any): boolean
	return type(s) == "string" and #s == 8 and s:match("^%x+$") ~= nil and tonumber(s, 16) ~= 0
end

-- An entry of the viewer: {"s", hash} or {"c", dict, clip}; a clean copy, or nil.
local function entry(e: any): any
	if type(e) ~= "table" then return nil end
	if e[1] == "s" and hash_ok(e[2]) and e[3] == nil then return {"s", string.upper(e[2])} end
	if e[1] == "c" and name_ok(e[2]) and name_ok(e[3]) and e[4] == nil then return {"c", e[2], e[3]} end
	return nil
end

-- anim.play's options as the viewer sends them, checked: a clean copy, or nil.
local function options(o: any): any
	if type(o) ~= "table" then return nil end
	local out = {}
	if o.mode ~= "loop" and o.mode ~= "once" then return nil end
	out.mode = o.mode
	if o.duration ~= nil then
		local d = o.duration
		if type(d) ~= "number" or d % 1 ~= 0 or d < 1 or d > 600000 then return nil end
		out.duration = d
	end
	if o.cancel_on_move ~= nil then
		if type(o.cancel_on_move) ~= "boolean" then return nil end
		out.cancel_on_move = o.cancel_on_move or nil
	end
	if o.prop ~= nil then
		local p = o.prop
		if type(p) ~= "table" or type(p.model) ~= "string" or not (p.model:match("^0x%x+$") or p.model:match("^%x+$")) then return nil end
		if #p.model:gsub("^0x", "") > 16 then return nil end
		if type(p.bone) ~= "number" or p.bone % 1 ~= 0 or p.bone < 0 or p.bone > 4095 then return nil end
		out.prop = {model=p.model, bone=p.bone}
	end
	return out
end

-- The line of script that plays it.
local function clip_code(dict: string, clip: string, o: any): string
	local parts = {string.format("mode = %q", o.mode)}
	if o.duration then table.insert(parts, "duration = " .. string.format("%d", o.duration)) end
	if o.cancel_on_move then table.insert(parts, "cancel_on_move = true") end
	if o.prop then table.insert(parts, string.format("prop = {model = %q, bone = %d}", o.prop.model, o.prop.bone)) end
	return string.format("anim.play(%q, %q, {%s})", dict, clip, table.concat(parts, ", "))
end
local function scenario_code(hash: string, enter: boolean): string
	return string.format("anim.scenario(%q%s)", hash, if enter then "" else ", {enter = false}")
end

local function allowed(src: number): boolean
	return not ADMIN_ONLY or is_admin(src) == true
end

-- A player's favourites, kept by their key: a list of entries.
local function favourites(src: number): {any}
	local p = player(src)
	if not p or type(p.key) ~= "string" then return {} end
	local list = store.get("favourites:" .. p.key)
	return if type(list) == "table" then list else {}
end

register_command("anime", function(src, args)
	if src <= 0 then return print("Use /anime in the game: it plays animations on your own character.") end
	if not player(src) then return end
	if not allowed(src) then return say(src, T.admin_required) end
	if #args == 0 then
		return net.emit(src, "anime:open", favourites(src))
	elseif #args == 1 and string.lower(args[1]) == "stop" then
		return net.emit(src, "anime:stop")
	elseif #args == 2 and name_ok(args[1]) and name_ok(args[2]) then
		return net.emit(src, "anime:play", args[1], args[2])
	end
	say(src, T.usage)
end, {restricted=ADMIN_ONLY, help="Animation viewer: browse and play animations on your character", usage="/anime [stop | <dictionary> <clip>]",
	details={"no value: opens or closes the animation viewer", "stop: ends the animation you play", "<dictionary> <clip>: plays that clip, as the game names it"},
	complete={{"stop"}}})

-- Once a second at most for each player.
local last = {}

-- "Copy code" in the viewer: the line goes to that player's chat too.
net.on("anime:code", function(src, e, extra, ...)
	if not src or src <= 0 or not player(src) or not allowed(src) or select("#", ...) ~= 0 then return end
	local clean = entry(e)
	if not clean then return end
	local line
	if clean[1] == "s" then
		if type(extra) ~= "boolean" then return end
		line = scenario_code(clean[2], extra)
	else
		local o = options(extra)
		if not o then return end
		line = clip_code(clean[2], clean[3], o)
	end
	local stamp = now()
	if last[src] and stamp - last[src] < 1 then return end
	last[src] = stamp
	say(src, line)
end)

-- A star in the viewer: on adds the entry to the player's favourites, off takes it out.
net.on("anime:favourite", function(src, e, on, ...)
	if not src or src <= 0 or not allowed(src) then return end
	local p = player(src)
	if not p or type(p.key) ~= "string" then return end
	local clean = entry(e)
	if not clean or type(on) ~= "boolean" or select("#", ...) ~= 0 then return end
	local list = favourites(src)
	local same = function(f) return type(f) == "table" and f[1] == clean[1] and f[2] == clean[2] and f[3] == clean[3] end
	local kept = {}
	for _, f in list do
		if not same(f) then table.insert(kept, f) end
	end
	if on then
		if #kept >= FAVOURITES_MOST then
			net.emit(src, "anime:favourites", list)
			return say(src, string.format(T.favourites_full, FAVOURITES_MOST))
		end
		table.insert(kept, clean)
	end
	store.set("favourites:" .. p.key, if #kept > 0 then kept else nil)
	net.emit(src, "anime:favourites", kept)
end)

on("player_left", function(p) last[p.id] = nil end)
