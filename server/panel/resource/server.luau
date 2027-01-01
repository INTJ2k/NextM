-- NextM Server's panel asks here who is in, and warns a player. Only the server window (0) may use these two
-- commands, and every answer carries the word the panel sent, which nobody else knows.

register_command("panel_state", function(src, args)
	local word = args[1]
	if src ~= 0 or type(word) ~= "string" then
		return
	end
	local n = 0
	for _, p in players() do
		n += 1
		print(word .. ":p:" .. json.encode({
			id = p.id,
			name = p.name,
			key = p.key,
			ping = p.ping,
			online = p.online,
			admin = is_admin(p.id),
			driving = p.car ~= nil and p.car ~= false,
			health = p.health,
			max_health = p.max_health,
		}))
	end
	print(word .. ":e:" .. n)
end, { restricted = true, help = "used by NextM Server's panel" })

register_command("panel_warn", function(src, args)
	if src ~= 0 then
		return
	end
	local id = tonumber(string.match(args[1] or "", "^#(%d+)$") or "")
	if not id or not player(id) then
		return print("That player has left.")
	end
	notice(id, "WARNING: " .. table.concat(args, " ", 2))
	print("Warned #" .. id .. ".")
end, { restricted = true, help = "used by NextM Server's panel" })
