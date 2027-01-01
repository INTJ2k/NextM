-- Host choice: admins, everyone or nobody. Unknown values deny all.
local access = "admins"
local names, ids, used, opened = {}, {}, {}, {}
local kinds = {"rifles", "pistols", "melee", "thrown", "tools"}
local verified = {
    rifles = {"13a8dc79"},
    pistols = {"362c337e"},
    melee = {"29e48687", "0208ac5f", "027df103", "ed6e6008", "6b992eee", "d39bacd9"},
    thrown = {"517ab3f0", "25eae03c", "c24e18bf", "82ace2d4"},
    tools = {"eba4bbde", "9b1c613c", "ccca787d"},
}
-- Tested after the first 15 (two players; a script fired each through a game
-- native). A row needs no mark, but the hash still travels with the host's
-- extras, so a game from before it was tested takes it too. Not rows of the stock weapons.txt:
-- that list must load with an earlier server.luau a host edited and kept.
local later = {
    rifles = {"a13bcf8e", "241c85a2", "01b42dd9"},
    pistols = {"7f0243fe"},
}
local groups, available = {}, {}
local untested = {} -- hashes beyond the first 15; each client is told them
local kind = "pistols" -- legacy single-item list
for line in weapon_list:gmatch("[^\r\n]+") do
    if line:sub(1, 1) == "#" then continue end
    local header = line:match("^%[([a-z]+)%]%s*$")
    if header then
        assert(verified[header], "Unknown equipment kind")
        kind = header
        continue
    end
    -- "name hash" for a tested gun, "name hash untested" for one the host adds
    -- on purpose. Untested guns can crash or desync: try each with a second player.
    local name, key, mark = line:match("^([a-z0-9_-]+)%s+(%x+)%s*(%l*)%s*$")
    key = key and key:lower()
    local extra = (key and later[kind] and table.find(later[kind], key))
        or (mark == "untested" and key and #key == 8 and tonumber(key, 16) ~= 0
            and not table.find(verified[kind], key))
    assert(name and #name <= 40 and (mark == "" or mark == "untested")
        and (table.find(verified[kind], key) or extra)
        and not verified[name] and not ids[name] and #names < 99, "Invalid equipment entry")
    if extra and not table.find(untested, key) then
        assert(#untested < 256, "Too many untested equipment entries")
        table.insert(untested, key)
    end
    table.insert(names, name)
    ids[name] = key
    groups[kind] = groups[kind] or {}
    table.insert(groups[kind], name)
end
assert(#names > 0, "Empty equipment list")
for _, group in kinds do
    if groups[group] then table.insert(available, group) end
end
table.sort(names)

local function allowed(id)
    return access == "everyone" or (access == "admins" and is_admin(id))
end

local function say(id, text)
    net.emit(id, "chat:add", {kind="system", text=text})
end

-- `way` is nil (give and select, as /weapon does) or "give" (give only).
local function request(id, query, way)
    if type(id) ~= "number" or id <= 0 or id > 4294967295 or id % 1 ~= 0 then return end
    local p = player(id)
    if not p then return end
    local t = now()
    if used[id] and t - used[id] < 3 then return end
    used[id] = t
    if not allowed(id) then return say(id, "Equipment is restricted here.") end
    if not p.pos then return say(id, "Wait until you have joined.") end
    if type(query) ~= "string" or #query > 40 then return say(id, "Use /weapon and a short name.") end
    query = query:lower()
    if query == "" then return say(id, "Choose /weapon kind: " .. table.concat(available, ", ")) end
    if groups[query] then
        return say(id, "Choose /weapon name: " .. table.concat(groups[query], ", ", 1, math.min(6, #groups[query])))
    end
    local key = ids[query]
    if not key then
        local matches = {}
        for _, name in names do
            if name:find(query, 1, true) then table.insert(matches, name) end
        end
        if #matches == 0 then return say(id, "No match. /weapon lists kinds.") end
        if #matches > 1 then
            local prefix = "Several matches: "
            return say(id, prefix .. table.concat(matches, ", ", 1, math.min(5, #matches))
                .. (if #matches > 5 then " (narrow the search)" else ""))
        end
        key = ids[matches[1]]
    end
    -- A host-added gun carries the host's extras in the same message, so a
    -- command or script grant works before the menu ever opened. Older games
    -- ignore the extra argument and refuse the gun, as before.
    local extras = if table.find(untested, key) then untested else nil
    if way then return net.emit(id, "weapons:apply", key, extras, way) end
    if extras then return net.emit(id, "weapons:apply", key, extras) end
    net.emit(id, "weapons:apply", key)
end

register_command("weapon", function(id, args)
    request(id, if #args > 1 then false else args[1] or "")
end, {help="List or choose equipment: /weapon [name]", usage="/weapon [kind or name]",
    details={"nothing: the kinds", "kind: what it has, e.g. /weapon pistols", "name: part of a name to take it", "the server may keep it for admins"},
    complete = {table.move(names, 1, #names, #kinds + 1, table.clone(kinds))}})
-- A script may name a listed weapon by its hash, as for select_weapon; the
-- /weapon command still takes names only.
local function by_hash(what)
    if type(what) ~= "string" or ids[what] or #what ~= 8 or not what:match("^%x+$") then return what end
    what = what:lower()
    for name, listed in ids do
        if listed == what then return name end
    end
    return what
end
-- Local server events only. Clients cannot supply a target.
on("weapons:script", function(id, name, way)
    if way == nil or way == "give" then request(id, by_hash(name), way) end
end)

-- Putting a weapon the player already carries in their hand, or bare hands
-- ("unarmed"), for server scripts: select_weapon(id, what). `what` is a name
-- on the list or its hash. Nothing is given, so it is not limited by
-- `access`; their game checks they carry it. No receipt, as for giving.
local chosen = {}
local UNARMED = "5595784f"
on("weapons:select", function(id, what)
    if type(id) ~= "number" or id <= 0 or id > 4294967295 or id % 1 ~= 0 then return end
    if type(what) ~= "string" or #what > 40 then return end
    local p = player(id)
    if not p or not p.pos then return end
    local t = now()
    if chosen[id] and t - chosen[id] < 1 then return end
    what = what:lower()
    local key = if what == "unarmed" or what == UNARMED then UNARMED else ids[what]
    if not key and #what == 8 and what:match("^%x+$") then
        for _, listed in ids do
            if listed == what then key = what break end
        end
    end
    if not key then return end
    chosen[id] = t
    net.emit(id, "weapons:apply", key, if table.find(untested, key) then untested else nil, "select")
end)
net.on("weapons:list", function(id, ...)
    if select("#", ...) ~= 0 or not id or id <= 0 or not player(id) then return end
    local t = now()
    if opened[id] and t - opened[id] < 1 then return end
    opened[id] = t
    -- Before the page, so a pick from it is accepted by the player's game.
    if #untested > 0 then net.emit(id, "weapons:allowed", untested) end
    net.emit(id, "weapons:page", if allowed(id) then groups else {}, access == "admins")
end)
net.on("weapons:pick", function(id, key, ...)
    if select("#", ...) ~= 0 or type(key) ~= "string" or #key > 40 then return end
    if ids[key] then request(id, key) end
end)

-- Taking a weapon back, for server scripts: take_weapon(id, hash). It is not
-- limited by `access`, which is about who may be given equipment. Clients
-- cannot start it; the player's game is asked and what it answers is a claim.
local answer_ms = 5000
local reasons = {}
for _, why in {"bare hands", "not carried", "not in free roam", "no player", "dead", "in car",
    "the game would not take it", "update NextM"} do
    reasons[why] = true
end
local taking = {} -- player id -> the take still waiting for their game
-- Each question to a player's game carries its own number and the answer must
-- bring it back, so a late answer to a question already given up on cannot
-- settle a newer one about the same weapon.
local asked = 0
local function next_ask()
    asked += 1
    return asked
end

local function taken(id, hash, ok, why)
    emit("weapons:taken", id, hash, ok, why)
end

on("weapons:take", function(id, hash)
    if type(id) ~= "number" or type(hash) ~= "string" then return end
    hash = hash:lower()
    if #hash > 8 or not hash:match("^%x+$") or tonumber(hash, 16) == 0 then
        return taken(id, hash:sub(1, 8), false, "not a weapon")
    end
    if not player(id) then return taken(id, hash, false, "no such player") end
    if taking[id] then return taken(id, hash, false, "busy") end
    local entry = {hash = hash, ask = next_ask()}
    taking[id] = entry
    -- A game that never answers (an old NextM, a lost message) is not waited for.
    set_timeout(answer_ms, function()
        if taking[id] == entry then
            taking[id] = nil
            taken(id, hash, false, "no answer")
        end
    end)
    net.emit(id, "weapons:remove", hash, entry.ask)
end)
net.on("weapons:removed", function(id, hash, ok, why, ask, ...)
    local entry = id and taking[id]
    if select("#", ...) ~= 0 or not entry or ask ~= entry.ask or hash ~= entry.hash or type(ok) ~= "boolean" then return end
    taking[id] = nil
    if ok then return taken(id, hash, true, nil) end
    taken(id, hash, false, if reasons[why] then why else "refused")
end)

-- Ammo for server scripts: set_ammo(id, hash, n) and add_ammo(id, hash, n)
-- set the count of one weapon a player carries, magazine included. As with
-- taking, the player's game is asked and its answer is a claim, on
-- `weapons:ammo` (id, hash, ok, count, why).
local ammo_reasons = {}
for _, why in {"no player", "no ammo", "kept", "update NextM"} do
    ammo_reasons[why] = true
end
local filling = {} -- player id -> the ammo change still waiting for their game

local function ammo_told(id, hash, ok, count, why)
    emit("weapons:ammo", id, hash, ok, count, why)
end

on("weapons:ammo_ask", function(id, hash, how, n)
    if type(id) ~= "number" or type(hash) ~= "string" then return end
    hash = hash:lower()
    if #hash > 8 or not hash:match("^%x+$") or tonumber(hash, 16) == 0 then
        return ammo_told(id, hash:sub(1, 8), false, nil, "not a weapon")
    end
    local low = if how == "add" then -9999 else 0
    if (how ~= "set" and how ~= "add") or type(n) ~= "number" or n % 1 ~= 0 or n < low or n > 9999 then
        return ammo_told(id, hash, false, nil, "not a count")
    end
    if not player(id) then return ammo_told(id, hash, false, nil, "no such player") end
    if filling[id] then return ammo_told(id, hash, false, nil, "busy") end
    local entry = {hash = hash, ask = next_ask()}
    filling[id] = entry
    set_timeout(answer_ms, function()
        if filling[id] == entry then
            filling[id] = nil
            ammo_told(id, hash, false, nil, "no answer")
        end
    end)
    net.emit(id, "weapons:ammo_set", hash, how, n, entry.ask)
end)
net.on("weapons:ammo_done", function(id, hash, ok, count, why, ask, ...)
    local entry = id and filling[id]
    if select("#", ...) ~= 0 or not entry or ask ~= entry.ask or hash ~= entry.hash or type(ok) ~= "boolean" then return end
    filling[id] = nil
    if type(count) ~= "number" or count % 1 ~= 0 or count < 0 or count > 9999 then count = nil end
    if ok then return ammo_told(id, hash, true, count, nil) end
    ammo_told(id, hash, false, count, if ammo_reasons[why] then why else "refused")
end)

on("player_left", function(p)
    opened[p.id], used[p.id], chosen[p.id] = nil, nil, nil
    local entry = taking[p.id]
    taking[p.id] = nil
    if entry then taken(p.id, entry.hash, false, "left") end
    local fill = filling[p.id]
    filling[p.id] = nil
    if fill then ammo_told(p.id, fill.hash, false, nil, "left") end
end)
