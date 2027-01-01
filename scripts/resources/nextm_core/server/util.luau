-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Core: the framework's own table. Other resources never see it; they use the SDK.

Core = {
	version = NextM.version,
	ready = false, -- true once the database is open and up to date
	sessions = {}, -- player number -> session (server/sessions.luau)
	shared = { jobs = {}, gangs = {}, items = {}, groups = {}, config = {} },
}

function Core.debug(...)
	if Config.debug then
		print(...)
	end
end

-- Whether players' games take more guns than the fifteen weapons the platform tried itself: the version after p11.201, which is
-- also the one that brought `set_ammo`. Players have the same version as the server.
Core.moreGuns = type(set_ammo) == "function"

-- Text in the server's language: L("paid", { amount = "$50" }).
function L(key: string, vars): string
	local mine = Locales[Config.locale] or Locales.en
	local text = mine[key] or Locales.en[key] or key
	if vars then
		text = text:gsub("{(%w+)}", function(name)
			return vars[name] ~= nil and tostring(vars[name]) or nil
		end)
	end
	return text
end

-- The name something of the config has in the server's language, if the language has
-- one for that very text; else as it is written there.
function Core.name(text: any)
	local mine = Locales[Config.locale]
	return text ~= nil and mine and mine.names and mine.names[text] or text
end

function Core.copy(value)
	if type(value) ~= "table" then
		return value
	end
	local out = {}
	for k, v in value do
		out[k] = Core.copy(v)
	end
	return out
end

function Core.same(a, b): boolean
	if a == b then
		return true
	end
	if type(a) ~= "table" or type(b) ~= "table" then
		return false
	end
	for k, v in a do
		if not Core.same(v, b[k]) then
			return false
		end
	end
	for k in b do
		if a[k] == nil then
			return false
		end
	end
	return true
end

-- Letters and digits nobody mistakes for one another on a screen.
local LETTERS = "ABCDEFGHJKLMNPRSTUVWXYZ"
local CLEAR = "ABCDEFGHJKLMNPRSTUVWXYZ23456789"

local function pick(set: string): string
	local i = math.random(1, #set)
	return set:sub(i, i)
end

function Core.randomCode(length: number): string
	local out = {}
	for i = 1, length do
		out[i] = pick(CLEAR)
	end
	return table.concat(out)
end

-- "AAA 000" -> "KTR 482"
function Core.randomPlate(): string
	return (Config.vehicles.plate:gsub("[A0]", function(c)
		return c == "A" and pick(LETTERS) or tostring(math.random(0, 9))
	end))
end

local run = string.format("%x%04x", os.time(), math.random(0, 0xFFFF))
local count = 0
-- An id for a line of the money journal: writing the same one twice does nothing.
function Core.uniqueId(): string
	count += 1
	return run .. "-" .. count
end

-- Text a player typed, as it may be kept: no control characters, trimmed, and
-- within the length; nil otherwise.
function Core.cleanText(text: any, min: number, max: number): string?
	if type(text) ~= "string" or #text > max * 4 then
		return nil
	end
	text = NextM.trim((text:gsub("%c", "")))
	local length = utf8.len(text)
	if not length or length < min or length > max then
		return nil
	end
	return text
end

-- What a player writes can't look like it comes from the staff. The real tag is drawn by
-- the chat; typed, "[Admin]" loses its square brackets, and a staff word alone between
-- brackets goes.
local BRACKET = {}
for open, close in { [0x5B] = 0x5D, [0x7B] = 0x7D, [0xFF3B] = 0xFF3D, [0xFF5B] = 0xFF5D, [0xFF08] = 0xFF09, [0x3010] = 0x3011, [0x3014] = 0x3015, [0x3016] = 0x3017, [0x27E6] = 0x27E7, [0x27E8] = 0x27E9, [0x2045] = 0x2046, [0x300C] = 0x300D, [0x300E] = 0x300F, [0xFD3E] = 0xFD3F } do
	BRACKET[open], BRACKET[close] = "(", ")"
end
-- Letters that look the same, and the forms of the Arabic alef.
local SAME = {
	[0x430] = "a", [0x410] = "a", [0x456] = "i", [0x406] = "i", [0x43C] = "m", [0x41C] = "m", [0x43E] = "o", [0x41E] = "o",
	[0x435] = "e", [0x415] = "e", [0x623] = "\u{627}", [0x625] = "\u{627}", [0x622] = "\u{627}",
}
local STAFF = {
	admin = true, admins = true, administrator = true, mod = true, moderator = true, owner = true, staff = true, helper = true,
	server = true, system = true, console = true, nextm = true,
	["\u{627}\u{62F}\u{645}\u{646}"] = true, ["\u{645}\u{634}\u{631}\u{641}"] = true,
	["\u{627}\u{62F}\u{627}\u{631}\u{629}"] = true, ["\u{627}\u{648}\u{646}\u{631}"] = true,
}

function Core.staffWord(text: string): boolean
	local out = {}
	for _, code in utf8.codes(text) do
		if not (code >= 0x200B and code <= 0x200F) and code ~= 0x640 and code ~= 0x2060 and code ~= 0xFEFF and code ~= 0xAD then
			table.insert(out, SAME[code] or utf8.char(code))
		end
	end
	local word = table.concat(out):lower():gsub("[%p%s%d]", "")
	return STAFF[word] == true or STAFF[(word:gsub("^\u{627}\u{644}", ""))] == true
end

function Core.plain(text: any): string?
	if type(text) ~= "string" or not utf8.len(text) then
		return nil
	end
	local out = {}
	for _, code in utf8.codes(text) do
		table.insert(out, BRACKET[code] or utf8.char(code))
	end
	local clean = table.concat(out):gsub("%(([^()]*)%)", function(inside)
		return Core.staffWord(inside) and "" or nil
	end)
	return NextM.trim(clean)
end
provide("plain", Core.plain) -- for the resources that write in the chat

-- A whole amount of money above zero, or nil.
function Core.amount(value: any): number?
	if type(value) ~= "number" then
		return nil
	end
	return NextM.int(value, 1, Config.money.max)
end

-- A point a script or a player gave: three finite numbers the map can hold.
function Core.point(value: any)
	if type(value) ~= "table" then
		return nil
	end
	local out = {}
	for _, axis in { "x", "y", "z" } do
		local n = value[axis]
		if type(n) ~= "number" or n ~= n or math.abs(n) >= 100000 then
			return nil
		end
		out[axis] = n
	end
	return out
end

-- A notice to a player, in the server's language.
function Core.tell(source: number?, key: string, vars, kind: string?)
	if source and source ~= 0 then
		NextM.notify(source, L(key, vars), kind)
	end
end

-- The engine's own small resources (waypoint, weapons...) show their notices in our design: their game
-- sends the words here, and only that same player gets them back.
net.on("nextm:note", function(source, text)
	if type(text) == "string" and #text > 0 and #text <= 600 and NextM.cooldown(source, "note", 0.3) then
		net.emit(source, "nextm:ui:notify", { text = (Core.plain(text) or ""):sub(1, 300), type = "info", ms = 6000 })
	end
end)