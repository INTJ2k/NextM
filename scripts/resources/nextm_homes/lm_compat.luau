-- LeonidaMP RP (https://github.com/sixm-qbcore/sixm-qbcore), on the XEL framework. LGPL-3.0-or-later: see LICENSE.
-- Changed by NextM on 29 December 2026: names, look, doors without world.doors, no furniture.
-- Each resource runs its own VM. Keep live objects, callback functions and awaits here.
local sdk = NextM
local function proxy(resourceName, names)
    local api = {}
    for _, name in names do
        local key = name
        api[key] = function(...) return call(resourceName, key, ...) end
    end
    return table.freeze(api)
end

local function money(n, sign)
    local digits, out = string.format("%d", math.abs(n)), ""
    while #digits > 3 do
        out = "," .. string.sub(digits, -3) .. out
        digits = string.sub(digits, 1, -4)
    end
    return (if n < 0 then "-" else "") .. (sign or "$") .. digits .. out
end
local shared = table.freeze({
    format = function(pattern: string, fields)
        local result = string.gsub(pattern, "{(%w+)}", fields or {})
        return result
    end,
    money = money,
})
local client = {"prompt", "blipKinds", "clearScreen"}
local server = {}

-- Local-only operations. Never serialize functions or turn mutations into public RPCs.
-- A held player object must still represent the active session.
local function playerService(names)
    if CLIENT or not sdk then return nil end
    local methods = {}
    for _, name in names do
        local key = name
        methods[key] = function(ref, ...)
            local id = if type(ref) == "table" then ref.source else ref
            local current = if type(id) == "number" then sdk.getPlayer(id) else nil
            if not current or (type(ref) == "table" and ref ~= current) then
                return nil, "inactive_character"
            end
            return current[key](current, ...)
        end
    end
    return table.freeze(methods)
end

local function localService(names)
    if not sdk then return nil end
    local methods = {}
    for _, name in names do methods[name] = sdk[name] end
    return table.freeze(methods)
end

-- Resolve the dictionary per request so changing language never needs a reload.
local function messages(selectText, defaults)
    return function(key, fields)
        local dictionary = selectText() or defaults
        local pattern = dictionary[key] or defaults[key] or key
        if not fields or not string.find(pattern, "{", 1, true) then return pattern end
        return shared.format(pattern, fields)
    end
end

-- Keep handlers in their owning VM. The engine removes them on resource stop.
local function listen(name, callback, ...)
    return net.on(name, callback, ...)
end
local function send(...)
    return net.emit(...)
end
-- A second request needs a free frame before applying the hold again.
-- Never force another resource's engine on.
local function engineLock(channel)
    local available = type(car) == "table" and type(car.engine) == "function"
    local locked, refresh = false, false
    listen(channel .. ":hold", function(requested)
        if not available then
            if requested then send(channel .. ":old") end
            return
        end
        if requested ~= true then
            if locked then car.engine() end
            locked = false
            return
        end
        refresh = locked
        locked = true
    end)
    on("tick", function()
        if refresh then
            refresh = false
            car.engine()
        elseif locked and not car.engine(false) then
            locked = false
            car.engine()
        end
    end)
end

LM = table.freeze({
    engineLock = if CLIENT then engineLock else nil,
    messages = messages,
    network = table.freeze({ listen = listen, send = send,
        limit = function(...) return net.limit(...) end }),
    lifecycle = table.freeze({
        listen = function(...) return on(...) end,
        after = function(...) return set_timeout(...) end,
        every = function(...) return set_interval(...) end,
    }),
    players = localService({"getPlayer", "getPlayers", "getPlayerByCitizenId", "getPlayersByJob",
        "getCharacter", "nearbyPlayers", "findPlayer", "isLoaded"}),
    events = localService({"on", "thread", "wait", "await", "registerCallback", "callback",
        "registerCommand", "cooldown", "notify"}),
    registry = localService({"registerItem", "registerJob", "registerGang", "registerUsableItem",
        "registerPlaceType", "addPlace", "removePlace", "getPlaces"}),
    economy = playerService({"getMoney", "addMoney", "removeMoney", "setMoney",
        "transferMoney", "moveMoney", "getTransactions"}),
    inventory = playerService({"itemCount", "hasItem", "addItem", "removeItem", "giveItem",
        "canCarry", "getInventory", "buy", "exchange", "openStash"}),
    roles = playerService({"setJob", "setDuty", "hasJob", "setGang", "hasGang", "setGroup", "can", "isAtLeast"}),
    character = playerService({"position", "isNear", "setModel", "getMeta", "setMeta", "addMeta",
        "revive", "heal", "teleport", "kick"}),
    garage = playerService({"getVehicles", "giveVehicle", "buyVehicle"}),
    ui = playerService({"notify", "menu", "input", "confirm", "progress"}),
    vehicles = sdk and sdk.vehicles,
    society = sdk and sdk.society,
    lib = shared,
    core = proxy("nextm_core", if CLIENT then client else server),
    sdk = sdk,
    -- Never cache a character across disconnect or character selection.
    player = function(id)
        if not sdk then return nil, "SDK not loaded on this side" end
        if CLIENT then return sdk.player end
        return sdk.getPlayer(id)
    end,
    ready = function() return sdk ~= nil and (if CLIENT then sdk.isLoaded() else sdk.isReady == true) end,
    locale = function(override)
        if sdk then return sdk.language(override) end
        return override or "en"
    end,
    currency = function(n)
        local sign = sdk and sdk.shared and sdk.shared.config and sdk.shared.config.currency
        return shared.money(n, sign or "$")
    end,
})
