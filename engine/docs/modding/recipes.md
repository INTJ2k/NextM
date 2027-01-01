# Thirteen small resources

Each example stands alone. Use one new folder per example in the server's resources directory. Copy the TOML into `resource.toml` and each block below it into the named file. In a test server console use `refresh` then `start <folder>`; after edits use `restart <folder>`. Type slash commands in chat. See the [reference](reference.md) for limits.

## 1. Count players with a command

`/howmany` counts the server, not just nearby players.

```toml
server_scripts = ["server.luau"]
```

`server.luau`

```lua
register_command("howmany", function(id)
    local line = "Connected: " .. #players()
    if id == 0 then print(line) else notice(id, line) end
end, {help="Count connected players"})
```

## 2. A two-choice menu

`/pickcolour` opens a panel. Use up/down, confirm or back. The choice is local and temporary.

```toml
client_scripts = ["client.luau"]
```

`client.luau`

```lua
local open, choice = false, 1
local labels = {"Blue", "Green"}
local function close()
    open = false
    input.capture(false)
    ui.hide("left")
end
local function draw()
    local rows = {{band="title", spans={{0,"Choose a colour"}}}}
    for i, label in ipairs(labels) do
        table.insert(rows, {
            band = if choice == i then "selected" else "plain",
            spans = {{0,label}}
        })
    end
    if not ui.show("left", 24, rows) then close() end
end
register_command("pickcolour", function()
    if open then close() return end
    open = true
    input.capture(true)
    draw()
end)
on("tick", function()
    if not open then return end
    if input.action_pressed("back") then close()
    elseif input.action_pressed("accept") then
        ui.notify("Selected: " .. labels[choice])
        close()
    elseif input.action_pressed("up") or input.action_pressed("down") then
        choice = 3 - choice
        draw()
    end
end)
on("resource_stopping", close)
```

## 3. Nearby player blips

This turns the markers of all nearby players on or off together; for a mark at a place, use `map.marks` ([reference](reference.md)). Only the exact folder `playerblips` gets this binding. Use the [included resource](../../apps/sixm-server/resources/playerblips) for normal play; this alternative is for a separate test resources directory **instead of** that folder. Type `/markers` twice with another player nearby.

```toml
client_scripts = ["client.luau"]
```

`client.luau`

```lua
local enabled = false
register_command("markers", function()
    if not playerblips or not playerblips.enable
        or not playerblips.enable(not enabled) then
        ui.notify("Player markers unavailable")
        return
    end
    enabled = not enabled
    ui.notify(if enabled then "Markers on" else "Markers off")
end)
on("resource_stopping", function()
    if enabled then playerblips.enable(false) end
end)
```

## 4. Save a preference

`/compact` toggles a saved preference. Restart the resource and repeat: the next result should be the opposite. This does not change the game's own settings.

```toml
server_scripts = ["server.luau"]
```

`server.luau`

```lua
register_command("compact", function(id)
    local p = player(id)
    if not p then return end
    local key = "compact:" .. p.key
    local value = not store.get(key)
    local ok = pcall(store.set, key, value)
    if not ok then notice(id, "Could not save") return end
    notice(id, if value then "Compact saved" else "Full saved")
end)
```

## 5. One car per player

`/loaner` replaces only this resource's previous car. Ten seconds between attempts. The model comes from the [car list](../../apps/sixm-server/resources/car/server.luau). If the replacement fails the old car is already gone.

```toml
server_scripts = ["server.luau"]
```

`server.luau`

```lua
local cars, nextTry = {}, {}
local function clear(id)
    if cars[id] then remove_object(cars[id]) end
    cars[id] = nil
end
register_command("loaner", function(id)
    local p = player(id)
    if not p or not p.pos then return end
    if now() < (nextTry[id] or 0) then
        notice(id, "Please wait before replacing your car")
        return
    end
    nextTry[id] = now() + 10
    clear(id)
    cars[id] = spawn_car(id, "3d45e1e69ec09232")
    if not cars[id] then notice(id, "No car available") end
end)
on("player_left", function(p)
    clear(p.id)
    nextTry[p.id] = nil
end)
on("resource_stopping", function()
    for _, obj in pairs(cars) do remove_object(obj) end
end)
```

## 6. Welcome on join

Join after starting this resource. Only the new arrival gets the notice. Existing players don't get another greeting on resource restart.

```toml
server_scripts = ["server.luau"]
```

`server.luau`

```lua
on("player_joined", function(p)
    notice(p.id, "Welcome! Open chat to say hello.")
end)
```

## 7. A page with two buttons

On a [browser-enabled client](../../NUI.md) use `/buttons`. Count changes a local number. Close or Escape releases input. If the browser stops responding, use Ctrl+Shift+F8.

```toml
client_scripts = ["client.luau"]
ui_page = "index.html"
files = ["main.js"]
```

`client.luau`

```lua
local n = 0
register_command("buttons", function()
    if not IsNuiReady() then ui.notify("Page not ready") return end
    if not SetNuiFocus(true, true) then return end
    if not SendNUIMessage({open=true}) then SetNuiFocus(false, false) end
end)
RegisterNUICallback("count", function(_, reply)
    n += 1
    reply({count=n})
end)
RegisterNUICallback("close", function(_, reply)
    SetNuiFocus(false, false)
    reply({ok=true})
end)
```

`index.html`

```html
<!doctype html>
<meta charset="utf-8">
<title>Counter</title>
<main hidden>
  <button id="count">Count</button>
  <button id="close">Close</button>
</main>
<script src="main.js"></script>
```

`main.js`

```js
const panel = document.querySelector("main");
const count = document.querySelector("#count");
async function post(name) {
  const r = await fetch("/" + name, {
    method: "POST", headers: {"Content-Type":"application/json"}, body: "{}"
  });
  if (!r.ok) throw Error("No reply");
  return r.json();
}
window.addEventListener("message", e => {
  if (e.data?.open) panel.hidden = false;
});
count.onclick = async () => {
  try { count.textContent = "Count: " + (await post("count")).count; }
  catch { count.textContent = "Try again"; }
};
async function dismiss() {
  try { if ((await post("close")).ok) panel.hidden = true; }
  catch { count.textContent = "Use Ctrl+Shift+F8"; }
}
document.querySelector("#close").onclick = dismiss;
window.addEventListener("keydown", e => {
  if (!panel.hidden && e.key === "Escape") dismiss();
});
```

## 8. Admin-only announcement

A non-admin typing `/breaksoon` should be refused. An admin or the server console (`breaksoon` without slash) sends one fixed line to everyone. Only the server enforces the restriction.

```toml
server_scripts = ["server.luau"]
```

`server.luau`

```lua
register_command("breaksoon", function()
    for _, p in ipairs(players()) do
        notice(p.id, "Short break in five minutes.")
    end
end, {restricted=true, help="Announce a break"})
```
## 9. Keep a car's looks
`/loaner` from recipe 5, but the new car gets the looks of the one it replaces. The looks are the game's own hashes, read back from the old car with `car_looks`, so none are made up. Both cars must be the same model, as another model does not take every part.
```toml
server_scripts = ["server.luau"]
```
`server.luau`
```lua
local cars, nextTry = {}, {}
register_command("loaner", function(id)
    local p = player(id)
    if not p or not p.pos or now() < (nextTry[id] or 0) then return end
    nextTry[id] = now() + 10
    local kept = cars[id] and car_looks(cars[id])
    if cars[id] then remove_object(cars[id]) end
    cars[id] = spawn_car(id, "3d45e1e69ec09232")
    if cars[id] and kept then
        local ok, why = set_car_looks(cars[id], kept)
        if not ok then notice(id, "Your looks were not kept: " .. why) end
    end
end)
```

## 10. Inspect the car you are driving

In a private test resource, use /servicehood while driving your own parked,
unlocked test car. The command checks what the game can read and opens or
shuts the hood. The API will refuse resources that cannot write this car's
state. A real service job must check the server's locks and permission
rules before it asks; this example does not provide a public service job.

```toml
client_scripts = ["client.luau"]
```

`client.luau`

```lua
register_command("servicehood", function()
    local doors = car.doors()
    if doors == nil then
        ui.notify("No readable car")
        return
    end
    local open = false
    for _, door in ipairs(doors) do
        if door == "hood" then open = true end
    end
    local ok, why = car.door("hood", not open)
    if not ok then ui.notify("Hood not changed: " .. (why or "unavailable")) end
end)
```

## 11. Press E at a place

Change `SPOT` in both files to the same place in your world. A "Press E"
label shows within 10 metres of it. Pressing E within 3 metres asks the
server, and the server checks the distance again before it answers. That
check uses the position the client reports, so it stops ordinary mistakes
and casual misuse, but it is not proof against a changed client. Anything
valuable needs its own checks on the server: who may use it, how often,
and what it costs. Put your own action where the notice is.

```toml
server_scripts = ["server.luau"]
client_scripts = ["client.luau"]
```

`client.luau`

```lua
local SPOT = {x = 0, y = 0, z = 0}
local function near(range)
    local m = me()
    if not m then return false end
    local p = player(m.id)
    if not p or not p.pos then return false end
    local dx, dy, dz = p.pos.x - SPOT.x, p.pos.y - SPOT.y, p.pos.z - SPOT.z
    return dx * dx + dy * dy + dz * dz <= range * range
end
on("tick", function()
    if near(10) then
        label.set("presse", {x = SPOT.x, y = SPOT.y, z = SPOT.z, text = "Press E"})
    else
        label.clear("presse")
    end
    if near(3) and input.pressed("e") then
        net.emit("presse:use")
    end
end)
on("resource_stopping", function()
    label.clear("presse")
end)
```

`server.luau`

```lua
local SPOT = {x = 0, y = 0, z = 0}
net.on("presse:use", function(source)
    local p = player(source)
    if not p or not p.pos then return end
    local dx, dy, dz = p.pos.x - SPOT.x, p.pos.y - SPOT.y, p.pos.z - SPOT.z
    if dx * dx + dy * dy + dz * dz <= 9 then
        notice(source, "You pressed E at the spot.")
    end
end)
```

## 12. Number plates on the map, with a route

Postal-style numbers on the game's own map. The plates show for this
player only, fewer of them the further the map is zoomed out, and they go
when the resource stops. `/postal 3013` puts the game's GPS route on that
plate (the line shows while the player is in a vehicle); `/postal clear` takes the waypoint off. Change `PLATES` to your own
places. A number can be a string to keep zeros in front. The
`map.numbers` check keeps the plates optional on older builds, and the
command tells the player when the build is too old for the route.

```toml
client_scripts = ["client.luau"]
```

`client.luau`

```lua
local PLATES = {
    {x = 1758, y = 1080, z = 0, number = 3012},
    {x = 1800, y = 1100, z = 0, number = "3013"},
}
if map.numbers then
    local plates = {}
    for _, plate in ipairs(PLATES) do
        table.insert(plates, {x = plate.x, y = plate.y, number = plate.number})
    end
    map.numbers(plates, {label = "Postal"})
end
register_command("postal", function(_, args)
    if not (map.route and map.waypoint) then
        ui.notify("/postal needs a newer FasterMP build")
        return
    end
    if args[1] == "clear" then
        if map.waypoint() then
            ui.notify("Route cleared")
        end
        return
    end
    for _, plate in ipairs(PLATES) do
        if tostring(plate.number) == args[1] then
            if map.route(plate.x, plate.y, plate.z) then
                ui.notify("Postal " .. plate.number)
            end
            return
        end
    end
    ui.notify("No postal " .. tostring(args[1]))
end, {help = "Route to a postal, or /postal clear"})
```

## 13. Read and fill a car's real tank

The tank is the game's own, kept by the server across drivers, so a
station script does not keep its own number. `/tank` shows how full the
car you are in is; `/fillup` fills it. The level is a share from 0 to 1,
not litres or percent, and it is nil for a car nobody has driven and no
script has filled. `/fillup` here is free, so it is for a test server: a
real station takes the money first, checks the player is at the pump,
and only then sets the tank. The empty notice uses `car_fuel_empty`;
whether the engine then stops is the server's
`fuel_empty_stops_engine` setting. The `car_fuel` check keeps the
commands answering on older builds without the tank.

```toml
server_scripts = ["server.luau"]
```

`server.luau`

```lua
local function my_car(id)
    local p = player(id)
    if not p or not p.car then return nil end
    return p.car.object
end
register_command("tank", function(id)
    if not car_fuel then
        notice(id, "/tank needs a newer FasterMP build")
        return
    end
    local car = my_car(id)
    local level = car and car_fuel(car)
    if level == nil then
        notice(id, "No tank reading for this car")
    else
        notice(id, "Tank: " .. math.floor(level * 100 + 0.5) .. "%")
    end
end, {help = "Show this car's fuel"})
register_command("fillup", function(id)
    if not car_set_fuel then
        notice(id, "/fillup needs a newer FasterMP build")
        return
    end
    local car = my_car(id)
    if not car then
        notice(id, "Get in a car first")
        return
    end
    local ok, why = car_set_fuel(car, 1)
    notice(id, if ok then "Tank full" else "Not filled: " .. why)
end, {help = "Fill this car's tank (test servers)"})
on("car_fuel_empty", function(_, driver)
    if driver then notice(driver, "Tank empty") end
end)
```
