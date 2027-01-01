-- Only looks, changes nothing. `call("nextm_rear", "car", number)` -> {x, y, z, fx, fy, rear, half}, or false for a car
-- this game has not made yet. rear: from its middle to the back bumper, below 0; half: half its width.
local sizes = {} -- model -> {rear, half}: they never change

exports('car', function(object)
	if type(object) ~= 'number' then
		return false
	end
	local car = NetworkGetEntityFromNetworkId(object)
	if not car or car == 0 then
		return false
	end
	local at, ahead = GetEntityCoords(car), GetEntityForwardVector(car)
	if at.x == 0 and at.y == 0 then
		return false -- the game didn't answer
	end
	local model = GetEntityModel(car)
	local size = sizes[model]
	if not size then
		size = { -2.4, 1.0 }
		local low, high = GetModelDimensions(model)
		if low and high and high.y - low.y > 1 then
			size = { low.y, math.max(-low.x, high.x) }
			sizes[model] = size
		end
	end
	return { x = at.x, y = at.y, z = at.z, fx = ahead.x, fy = ahead.y, rear = size[1], half = size[2] }
end)
-- `call("nextm_rear", "beside", x, y, z)` -> the car nearest to that place, one of the game's own too:
-- {x, y, z, fx, fy, rear, front, half, object}. object: its shared number, or nil. False when there is none.
local long = {} -- model -> its front bumper, from its middle
exports('beside', function(x, y, z)
	if type(x) ~= 'number' or type(y) ~= 'number' or type(z) ~= 'number' then
		return false
	end
	local car = GetClosestVehicle(x, y, z, 5.0, 0, 70)
	if not car or car == 0 then
		return false
	end
	local at, ahead = GetEntityCoords(car), GetEntityForwardVector(car)
	if at.x == 0 and at.y == 0 then
		return false
	end
	local model = GetEntityModel(car)
	if not sizes[model] or not long[model] then
		local low, high = GetModelDimensions(model)
		if low and high and high.y - low.y > 1 then
			sizes[model], long[model] = { low.y, math.max(-low.x, high.x) }, high.y
		end
	end
	local size = sizes[model] or { -2.4, 1.0 }
	local number = NetworkGetNetworkIdFromEntity(car)
	return { x = at.x, y = at.y, z = at.z, fx = ahead.x, fy = ahead.y, rear = size[1], front = long[model] or 2.4, half = size[2],
		object = number and number ~= 0 and number or nil }
end)
