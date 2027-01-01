-- Server-owned proximity policy; distances live in the manifest.
-- Other resources put a player on a channel with emit("voice:join", id, channel)
-- and take them off with emit("voice:leave", id, channel). `on` hears only the
-- server's own scripts, never a player's client. A third word says how they
-- are on it: "talk" (the default), "radio", "radio2", "listen" or "phone".
on("voice:join", function(id, channel, how) voice.join(id, channel, how) end)
on("voice:leave", function(id, channel) voice.leave(id, channel) end)

-- Staff mutes: a player muted for everyone (the server passes on none of their
-- voice) by /voicemute, or by another server script with
-- emit("voice:silence", id, true) (false lifts it). Kept by the player's key,
-- so leaving and joining again doesn't lift it; it lasts until lifted or until
-- this resource restarts.
local staff_mutes = {} -- key -> {name, by, why}
local silence -- set below, after player_label

on("voice:silence", function(id, on, why) silence(id, on == true, "a script", why) end)
on("player_joined", function(p)
    if p.key and staff_mutes[p.key] then voice.silence(p.id, true) end
end)
local modes = {whisper = 0, normal = 1, shout = 2}
register_command("voicerange", function(src, args)
    if src == 0 then return end
    local label = string.lower(args[1] or "")
    local mode = modes[label]
    if mode == nil then
        notice(src, "Usage: /voicerange whisper | normal | shout")
        return
    end
    local metres = voice.set_mode(src, mode)
    if metres ~= nil then
        notice(src, string.format("Voice range: %s (%g m). Hold your talk key to speak.", label, metres))
    end
end, {help = "proximity voice distance: /voicerange whisper | normal | shout", usage = "/voicerange <whisper | normal | shout>",
    details = {"whisper, normal, shout: how far your voice carries"}, complete = {{"whisper", "normal", "shout"}}})

-- Each player's client reports who they muted locally so the muted player and
-- staff (/voicemutes) can see it; muting itself stays on the listener's side.
local mutes_by_player = {}

net.limit("voice:mutes", 4, 2000)

local function player_label(id)
    local p = player(id)
    if p and p.name then return string.format("%s (%d)", p.name, id) end
    return string.format("Player %d", id)
end

-- Mutes (on) or lets player `id` be heard again. False and why ("not in" or
-- "voice off") when it can't; else true, and whether it lasts only until they
-- leave (a player with no key has nothing to keep it by). Tells them, and the
-- server's log.
silence = function(id, on, by, why)
    local p = type(id) == "number" and player(id) or nil
    if not p then return false, "not in" end
    local was = voice.silenced(id)
    if not voice.silence(id, on) then return false, "voice off" end
    if p.key then
        staff_mutes[p.key] = if on then {name = p.name, by = by, why = why} else nil
    end
    if on ~= was then
        print(string.format("voice: %s %s by %s%s", player_label(id), if on then "muted" else "unmuted", by,
            if on and why then ": " .. why else ""))
        notice(id, if on then "Staff muted your voice: nobody hears you" .. (if why then " (" .. why .. ")." else ".")
            else "Staff let you be heard again.")
    end
    return true, p.key == nil
end

local function staff_target(src, args, usage)
    local reply = if src == 0 then print else function(msg) notice(src, msg) end
    local id = tonumber(string.match(args[1] or "", "^#?(%d+)$") or "")
    if not id or not player(id) then
        reply(usage)
        return nil, reply
    end
    return id, reply
end

register_command("voicemute", function(src, args)
    local id, reply = staff_target(src, args, "Use /voicemute #id [reason]: the player must be in.")
    if not id then return end
    local why = if #args > 1 then table.concat(args, " ", 2) else nil
    -- 120 letters at most, never half of one.
    local stop = why and utf8.offset(why, 121)
    if stop then why = string.sub(why, 1, stop - 1) end
    local by = if src == 0 then "the console" else player_label(src)
    local ok, until_left = silence(id, true, by, why)
    if ok then
        reply(player_label(id) .. " is muted for everyone" .. (if until_left
            then " until they leave: they have no key, so it can't be kept for when they come back." else "."))
    elseif until_left == "not in" then
        reply(player_label(id) .. " has left.")
    else
        reply("Voice is off on this server.")
    end
end, {restricted = true, help = "mute a player's voice for everyone: /voicemute #id [reason]", usage = "/voicemute #id [reason]",
    details = {"#id: the player's number, from /players", "reason: shown to them", "/voiceunmute #id lifts it; leaving doesn't"}})

register_command("voiceunmute", function(src, args)
    local id, reply = staff_target(src, args, "Use /voiceunmute #id: the player must be in.")
    if not id then return end
    if not voice.silenced(id) then return reply(player_label(id) .. " isn't muted by staff.") end
    local by = if src == 0 then "the console" else player_label(src)
    silence(id, false, by)
    reply(player_label(id) .. " can be heard again.")
end, {restricted = true, help = "let a player staff muted be heard again: /voiceunmute #id", usage = "/voiceunmute #id",
    details = {"#id: the player's number, from /players"}})

net.on("voice:mutes", function(src, ids)
    if src == 0 or type(ids) ~= "table" then return end
    local next_set = {}
    local count = 0
    for _, raw in ids do
        local id = tonumber(raw)
        if id and id > 0 and id <= 4294967295 and id == math.floor(id) and id ~= src and player(id) ~= nil then
            if not next_set[id] then
                next_set[id] = true
                count = count + 1
                if count >= 256 then break end
            end
        end
    end
    local prev_set = mutes_by_player[src] or {}
    local src_label = player_label(src)
    for id in next_set do
        if not prev_set[id] then
            notice(id, string.format("%s muted you.", src_label))
        end
    end
    for id in prev_set do
        if not next_set[id] and player(id) ~= nil then
            notice(id, string.format("%s unmuted you.", src_label))
        end
    end
    mutes_by_player[src] = next_set
end)

on("player_left", function(p)
    local id = p.id
    mutes_by_player[id] = nil
    for _, set in mutes_by_player do
        set[id] = nil
    end
end)

register_command("voicemutes", function(src, args)
    if src ~= 0 and not is_admin(src) then
        notice(src, "Only admins can use /voicemutes.")
        return
    end
    local reply = if src == 0 then print else function(msg) notice(src, msg) end
    local raw = args[1]
    local target = nil
    if raw ~= nil and raw ~= "" then
        local n = tonumber(raw)
        if not n or n <= 0 or n > 4294967295 or n ~= math.floor(n) then
            reply("Usage: /voicemutes [id]")
            return
        end
        target = n
    end
    local lines = {}
    if target then
        local by = {}
        for muter, set in mutes_by_player do
            if set[target] then table.insert(by, player_label(muter)) end
        end
        if #by > 0 then
            table.sort(by)
            table.insert(lines, string.format("%s is muted by: %s", player_label(target), table.concat(by, ", ")))
        end
        local muted = {}
        for id in (mutes_by_player[target] or {}) do
            table.insert(muted, player_label(id))
        end
        if #muted > 0 then
            table.sort(muted)
            table.insert(lines, string.format("%s muted: %s", player_label(target), table.concat(muted, ", ")))
        end
        if #lines == 0 then
            reply(string.format("No active voice mutes for %s.", player_label(target)))
            return
        end
    else
        for muter, set in mutes_by_player do
            local muted = {}
            for id in set do
                table.insert(muted, player_label(id))
            end
            if #muted > 0 then
                table.sort(muted)
                table.insert(lines, string.format("%s muted: %s", player_label(muter), table.concat(muted, ", ")))
            end
        end
        for key, m in staff_mutes do
            table.insert(lines, string.format("%s is muted for everyone by %s%s", m.name or key, m.by,
                if m.why then ": " .. m.why else ""))
        end
        if #lines == 0 then
            reply("No active voice mutes.")
            return
        end
        table.sort(lines)
    end
    for _, line in lines do reply(line) end
end, {help = "list active voice mutes (optionally for one player ID)", usage = "/voicemutes [id]",
    details = {"id: optional player ID to inspect"}})
