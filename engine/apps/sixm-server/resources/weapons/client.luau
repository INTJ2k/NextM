-- One page in F3 with everything on the host's list, kind by kind.
local choices = {}
local pending = false
net.on("weapons:page", function(groups, restricted)
    if type(ui.page) ~= "function" or type(weapon_step) ~= "function" then return end
    choices = {}
    local rows = {}
    for _, kind in {"rifles", "pistols", "melee", "thrown", "tools"} do
        for _, name in (type(groups) == "table" and groups[kind]) or {} do
            local id = "item_" .. name
            local label = name:gsub("[-_]", " ")
            choices[id] = name
            table.insert(rows, {id=id, label=label:sub(1, 1):upper() .. label:sub(2), admin=restricted == true})
        end
    end
    ui.page(if #rows > 0 then {title="Weapons", rows=rows} else nil)
end)
-- Guns the host added beyond the tested ones. Only this resource's game side
-- takes the list; it is checked there (8 hex digits, at most 256), and the
-- game itself is asked about each one before it is handed over.
local function allow(list)
    if type(weapon_allow) == "function" and type(list) == "table" then pcall(weapon_allow, list) end
end
net.on("weapons:allowed", allow)
on("menu_select", function(id)
    if choices[id] then net.emit("weapons:pick", choices[id]) end
end)
on("resource_started", function()
    net.emit("weapons:list")
    set_interval(30000, function() net.emit("weapons:list") end)
end)
local function step(key, way)
    local result = weapon_step(key, way)
    pending = result == "waiting"
    if not pending then ui.notify(result) end
end
-- `way`: nil gives and selects, as always; "give" only gives, "select" only
-- selects one already carried (or bare hands). A game without them would
-- give and select instead, so it is told to update and nothing is asked.
net.on("weapons:apply", function(key, extras, way)
    if way ~= nil and way ~= "give" and way ~= "select" then return end
    if type(weapon_step) ~= "function" then ui.notify("Update NextM to use equipment.") return end
    if way and not (type(weapon_ways) == "table" and table.find(weapon_ways, way)) then
        ui.notify("Update NextM to use equipment.")
        return
    end
    if pending then
        ui.notify("Still waiting for your last choice. Try again when it finishes.")
        return
    end
    if type(key) == "string" and #key == 8 and key:match("^%x+$") then
        if extras ~= nil then allow(extras) end
        step(key, way)
    end
end)
on("tick", function() if pending then step(nil) end end)
-- The server takes a weapon back. weapon.remove only touches this player.
-- `ask` numbers the server's question and goes back with the answer.
local function an_ask(ask)
    return type(ask) == "number" and ask >= 1 and ask % 1 == 0
end
net.on("weapons:remove", function(hash, ask)
    if type(hash) ~= "string" or #hash > 8 or not hash:match("^%x+$") or not an_ask(ask) then return end
    local ok, why = false, "update NextM"
    if type(weapon) == "table" and type(weapon.remove) == "function" then
        local called, result, reason = pcall(weapon.remove, hash)
        if called then ok, why = result == true, reason else why = "the game would not take it" end
    end
    net.emit("weapons:removed", hash, ok, why or "", ask)
end)
-- The server sets the ammo of a weapon this player carries.
net.on("weapons:ammo_set", function(hash, how, n, ask)
    if type(hash) ~= "string" or #hash > 8 or not hash:match("^%x+$") or not an_ask(ask) then return end
    if (how ~= "set" and how ~= "add") or type(n) ~= "number" then return end
    local ok, count, why = false, nil, "update NextM"
    local f = type(ammo) == "table" and ammo[how]
    if type(f) == "function" then
        local called, done, result = pcall(f, n, hash)
        if not called then
            why = "no ammo"
        elseif type(result) == "number" then
            ok, count, why = done == true, result, if done then "" else "kept"
        else
            why = if type(result) == "string" then result else "no ammo"
        end
    end
    net.emit("weapons:ammo_done", hash, ok, count, why, ask)
end)
