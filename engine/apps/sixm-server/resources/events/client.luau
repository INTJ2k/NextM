-- Marks the server's current event on this player's map.
net.on("events:mark", function(m)
	if type(map) ~= "table" or type(map.marks) ~= "function" then return end
	if m then
		map.marks({{x=m.x, y=m.y, z=m.z, kind="place", label=m.label}})
	else
		map.marks(nil)
	end
end)
on("resource_started", function() net.emit("events:hello") end)
