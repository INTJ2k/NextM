# Porting from FiveM

FasterMP runs FiveM resources as they are, as long as they only use what FasterMP has.
Most Lua works: threads, events, commands, timers, saved values and web pages.
Many natives that change the game work too, mostly for the player's own
character and car; others are missing or change nothing.
This page shows how to find what your script needs and adapt it. The
[script reference](reference.md) lists the compatibility calls and their limits.

FasterMP doesn't connect to FiveM. The script stays under its own licence, so
check that you may change it, and credit its author.

## 1. Try it first

1. Put the folder in your server's `resources/`, under the name its author gave it.
   `[category]` folders work as on a FiveM server: `resources/[jobs]/police` is
   the resource `police`.
2. In the server's console type `refresh`, then `start <name>`.
3. Read the server's console. If a server script needs something FasterMP hasn't
   got, one line names all of it:
   `[name] its server scripts use what sixm doesn't have: ...`
4. Join, and press F9. The client scripts have a line of their own there:
   `[name] uses what sixm doesn't have: CreateVehicle, GiveWeaponToPed, ...`

No such lines? It may already work: try it. Otherwise look each name up in the
tables below.

Before you start, some scripts won't work whatever you do:

| It needs | Today |
|---|---|
| ESX, QBCore | their server side starts (es_extended 1.16 with esx_lib and its resources, qb-core with its jobs, garages and shops), not yet tried in a game. Their shared objects cross between resources (`exports.es_extended:getSharedObject()`, an xPlayer's methods: functions pass as [functions that call home](reference.md#shared), see `call`), a framework function that waits (a `MySQL.*.await`, `Citizen.Await`, `Wait`) answers a caller in a thread, and a call passes at most 65536 values. `TriggerEvent("esx:getSharedObject", cb)` still drops the function. Their notice events are shown (see Notices below) |
| `PerformHttpRequest`, so Discord webhooks | only to the hosts the server's owner allows in [`[network]`](../hosting/server-toml.md#web-requests-from-scripts-network); otherwise it fails with status 0. A redirect to another host is not followed unless the script asks ([Redirects](network.md#redirects)) |
| JavaScript or C# scripts | not run, only Lua |
| `stream/` (its own cars, clothes, maps) | only texture files (`.ztd`) are sent, and replace the game's own of the same name; the rest are not loaded |
| `@other/file.lua` in the manifest | only Lua files the other resource's manifest declares, its server scripts only on the server; copy anything else in |
| `require '@other.module'` (another resource's module, ox_lib's own too) | only in a resource that imports `@ox_lib/init.lua`, as ox_lib's `require` (elsewhere `require` is Lua's and finds no `@` name, which esx_lib's `xLib.require` counts on; `lib.require` takes them everywhere). On the server, only a running supplier’s public manifest files are available. The module runs in the caller's globals. Keep private modules in their own resource and expose a function through an export. In a player's game refused with an error naming that resource, since a game has only the resource's own files |
| `io`, `os.getenv`, `io.popen` (ox_doorlock lists its own files through a shell) | not there: a script gets no shell, environment or file system, only its own files through `LoadResourceFile` and `SaveResourceFile` |
| A page over 6 MiB or 512 files (qb-inventory's 8.8 MB of item images) | not sent: the resource doesn't start (`NUI asset limit exceeded`) |
| `load(text)` | only of a `.lua` file as `LoadResourceFile` read it, as es_extended, esx_lib and ox_inventory load their own files ([reference](reference.md#data-and-metadata)). Text a script makes or is sent (`load('return ' .. data)`, code from a web request) is refused, so a resource can't be made to run code that isn't in its files. Two files joined into one text are refused too |
| `goto` out of a `repeat ... until`, or back up past a `break` or another `goto` | the file doesn't load, since Luau has no `goto`. The rest works: `goto continue`, past some lines of a block (unless a `break` or a second `goto` among them leads out of them too), out of `for` and `while` loops to a label after them, back up to a label earlier in the same block (a retry), and from anywhere to the end of the function or the file |
| A `ui_page` on the web | only pages in the resource itself. It may request external media/embed hosts under `[network.pages]`, but every player denies them until an exact local approval ([NUI](../../NUI.md#external-media-and-embeds)) |
| More than 1,024 threads or timeouts waiting at once in one resource | refused: "too many timers at once"; the thread that hit it ends. One waiting for a promise or an export still gets its answer |

## 2. What works as it is

| | |
|---|---|
| Block comments | `/* ... */` beside Lua's own, on one line or over many |
| Bit operators | `&`, `\|`, `~`, `<<` and `>>` on 64-bit whole numbers, as in Lua 5.4. A result past 2^53 is rounded, as every Luau number is |
| Fields by name | `local id, price in item`, CfxLua's short way to write `local id, price = item.id, item.price` |
| Threads and time | `CreateThread`, `Wait`, `SetTimeout`, `Citizen.Await`, promises. A file's main chunk runs as a thread, as in FiveM, so `Wait` and `Citizen.Await` work at its top level too; the next file loads while it waits |
| Events | `AddEventHandler`, `RegisterNetEvent`, `TriggerEvent`, `TriggerServerEvent`, `TriggerClientEvent`, `CancelEvent` |
| Commands and keys | `RegisterCommand`, `ExecuteCommand`, `RegisterKeyMapping` (keyboard) |
| Other resources | `StartResource` and `StopResource` on the server (admin panels), `GetResourceState` (`started`, `stopped` or `missing`) |
| Players | `GetPlayers`, `GetPlayerName`, `GetPlayerIdentifiers` (`license:`, and `fluxer:` for a player signed in with Fluxer), `DropPlayer`, `IsPlayerAceAllowed` and `IsPrincipalAceAllowed` (the server's `permissions.txt`, FiveM-style `add_ace` and `add_principal`; admins are allowed everything), `GetPlayerPing`, `GetPlayerTimeOnline`. `GetPlayerTokens` is an empty list: ban by identifier ([reference](reference.md#server-players)) |
| A player on the server | `GetEntityCoords`, `GetEntityHeading`, `GetEntityVelocity`, `GetEntitySpeed`, `GetEntityHealth`, `GetEntityMaxHealth` and `GetPedArmour` on `GetPlayerPed(id)`, as their game last said: a claim, not proof |
| Routing buckets | `SetPlayerRoutingBucket`, `GetPlayerRoutingBucket`, their `Entity` kin for a player's ped, and `SetRoutingBucketPopulationEnabled`: FasterMP's zones |
| Joining | `playerConnecting` with `setKickReason`, `CancelEvent` and deferrals (`defer`, `done`) for whitelists, bans and queues: `source`, `GetPlayerIdentifiers` and `IsPlayerAceAllowed` work before they are in. The joining game shows no `deferrals.update` text or cards ([reference](reference.md#compatibility-events)) |
| Respawns | `playerSpawned` after each respawn, with where the player stands, as spawnmanager raises it in FiveM (and once at start, as before) |
| Deaths | `baseevents:onPlayerKilled` and `baseevents:onPlayerDied` on the server, from the player's own game (a claim, as `player_died`), and in that player's own game too, for their own death (`own_died`); `playerDropped` says why they went, and their name and identifiers can still be read in it |
| Players kept down (death and last-stand scripts: qb-ambulancejob, esx_ambulancejob, wasabi-style ones) | A script that keeps a dead player down until someone revives them, by bringing them back where they lie (`NetworkResurrectLocalPlayer`, `SetEntityHealth`) and playing a lying clip, is also kept down for the others when it sets `LocalPlayer.state.isDead` (or the server sets `Player(id).state.isDead`): that is FasterMP's `health.down` ([reference](reference.md#state-bags)). Then the death is taken back in place 1 s after it, before the game's own respawn (6 to 9 s, which nothing else stops), `baseevents:onPlayerDied` comes for the death as usual, `playerSpawned` comes only once the player is let up (not when the death is taken back), and on other screens the copy stays where it fell (`IsPedDeadOrDying(GetPlayerPed(id))` is true there) until the script sets `isDead` to false, or 10 minutes at most (as `health.hold`). A script that keeps that state only in its own variables needs one line where it sets it: `health.down(true, {ragdoll = false})`, and `health.down(false)` on revive. Without it, the player stands up again on other screens and the game's respawn moves them after a few seconds |
| Cars | `baseevents:enteredVehicle` and `baseevents:leftVehicle` on the server, for shared cars, from the seat the player's game reports (`player_car`); `entityCreated` and `entityRemoved` on the server, for shared cars (`object_created`, `object_removed`), not for a world car parked and made again |
| Scope | `playerEnteredScope` and `playerLeftScope` on the server, with FiveM's `{for, player}` as text: whose states the server sends each player (same routing bucket, within 400 m, out again past 425 m), looked at 4 times a second; not FiveM's 424-unit OneSync culling, and none for a player who leaves the server ([reference](reference.md#compatibility-events)) |
| Exports | `exports("name", fn)` and `exports.other:name(...)` between resources on the same side: server to server, and game to game. Never across the network. See `exports` in the [reference](reference.md) |
| spawnmanager | `exports.spawnmanager:spawnPlayer`, `setAutoSpawn`, `setAutoSpawnCallback`, `forceRespawn`, `addSpawnPoint`, `removeSpawnPoint` and `loadSpawns` in the game, answered by FasterMP itself ([reference](reference.md#spawnmanager-exports)) |
| Garages | `lib.getVehicleProperties` and `lib.setVehicleProperties` (ox_lib's) in the game, answered by FasterMP itself: plate, fuel, body health, paint and every fitted part under ox_lib's names, put back on the car the player drives. GTA V's colour and mod numbers mean nothing here and are left out, said once. `QBCore.Functions.GetVehicleProperties` is not there: use `lib.getVehicleProperties` ([reference](reference.md#ox_lib-vehicle-properties)) |
| ox_lib | answered by FasterMP itself, without ox_lib (`@ox_lib/init.lua` is skipped, and an ox_lib folder in `resources` isn't run): `lib.callback`, `lib.callback.await` and `lib.callback.register` both ways (the server takes only the asked player's answer), `lib.addCommand` with its params, `lib.notify`, `lib.showTextUI` (a notice), `lib.progressBar` and `lib.progressCircle` (a notice, the clip, fighting held off, X to cancel), `cache` and `lib.onCache`, `lib.points`, `lib.zones.sphere`, `box` and `poly`, `lib.getClosestPlayer` and its kin, `lib.addKeybind`, `lib.waitFor`, `lib.versionCheck` (on the server, asking no one), `lib.cron.new` (on the server), `lib.print`, `lib.context`, `lib.checkDependency`, `lib.table`, `lib.math.groupdigits`, `lib.math.clamp` and `lib.string.random`, the `lib.request*` loaders, and the menus and dialogs: `lib.registerContext` and `lib.showContext` (context menus with sub-menus), `lib.registerMenu` and `lib.showMenu` (list menus, read with the game's keys), `lib.inputDialog` and `lib.alertDialog` (waited for in a thread), drawn by the bundled `dialogs` resource, which must be running. Icons and images are not drawn. Each with its limits ([reference](reference.md#ox_lib-functions)) |
| Notices | `ox_lib:notify`, `QBCore:Notify` and `esx:showNotification`: raised in the game they are FasterMP's notice; sent by the server with `TriggerClientEvent`, the server's notice to that player (or all), so a server script written for ESX or QBCore still tells its players. Words only ([reference](reference.md#ox_lib-functions)) |
| ox_target, qb-target | `exports.ox_target:addGlobalVehicle`, `addGlobalPlayer`, `addModel`, `addLocalEntity`, `addEntity`, `addSphereZone`, `addBoxZone` and their removes, and qb-target's `AddTargetEntity`, `AddTargetModel`, `AddCircleZone`, `AddBoxZone`, `AddGlobalVehicle`, `AddGlobalPlayer`, in the game, answered by FasterMP itself with `target.add`, even when a resource of that name runs (unless the host sets `real_target_resources`): the player holds Left Alt, looks at the thing, and picks from the game's own list; `onSelect`, `event`, `serverEvent`, `command`, qb's `action` and `type`, and `canInteract` work. An option's `groups` and `items` (qb: `job`, `gang`, `citizenid`, `item`) decide who is shown it, as XEL, Qbox, QBCore or ESX knows the player; a server must still check the pick. A model is matched by a name from the bundled car list (or its `GetHashKey`), or by this game's hex; a prop's name or hash is not this game's model, and people are not matched by model ([reference](reference.md#ox_target-and-qb-target-exports)) |
| A database | `MySQL.*` (oxmysql's and mysql-async's names) and `exports.oxmysql:*` on the server, on the resource's own SQLite database (not with PostgreSQL): MySQL statements are translated ([database](database.md)) |
| Modules | `require 'modules.x.y'`, `lib.require` and `lib.load('data.items')`, as ox_lib's: the resource's own `modules/x/y.lua` (or `modules/x/y/init.lua`), CfxLua as its scripts, run in its globals. The server reads its own folder; a player's game has only what the manifest sends, so list client modules in `files {}`, as FiveM wants too. A module of another resource is refused ([reference](reference.md#data-and-metadata)) |
| Saved data | `SetResourceKvp` and the rest of it, `LoadResourceFile`, `SaveResourceFile` on the server |
| Settings | `GetConvar`, `GetConvarInt`, `GetConvarFloat`, `GetConvarBool`: the host's `[convars]` (server only) and `[convars_players]` (players too) tables in `server.toml` |
| State bags | `Player(id).state`, `LocalPlayer.state`, `GlobalState` and `AddStateBagChangeHandler`, as FasterMP's player data (`GlobalState` is player 0's, the server's own): the server's replicated sets reach every game. `Entity(veh).state` is a shared car's entity data, the same way ([reference](reference.md#state-bags)) |
| Fuel | `GetVehicleFuelLevel`, `SetVehicleFuelLevel`, `Entity(veh).state.fuel` (ox_fuel's), decor `_FUEL_LEVEL` and `exports.LegacyFuel:GetFuel`/`SetFuel` (also `cdn-fuel`, `ps-fuel`, `lj-fuel`), 0 to 100: one tank, the game's own, kept by the server across drivers (`car_fuel`). A game fills the car its player drives; a server's `Entity(veh).state.fuel = level` (or `car_set_fuel`) fills it for everyone. `IsVehicleEngineOn`, `GetIsVehicleEngineRunning`. No fuel pump is found (`GetClosestObjectOfType` gives 0): a station is a place in the script ([reference](reference.md#state-bags)) |
| Pages | `SendNUIMessage`, `RegisterNUICallback`, `SetNuiFocus`, jQuery |
| Text in the world | the usual `DrawText3D` helpers (`SetDrawOrigin` and `DrawText`, or `World3dToScreen2d` and `DrawText` at the point it gave), drawn every frame as in FiveM, as FasterMP's `label.set`: plain text, at most 64 characters, up to 32 a resource ([reference](reference.md#client-pages-and-notices)) |
| Text entries | `AddTextEntry` and `AddTextEntryByHash`: the words of the script's own labels, for its notices and help (`~a~` filled with the parts) and `GetLabelText`. The game's own text is not changed |
| Script cameras | `CreateCam`, `CreateCamWithParams`, `SetCamCoord`, `SetCamRot`, `PointCamAtCoord`, `SetCamActive`, `RenderScriptCams` and their kin, as FasterMP's `camera.set` and `camera.clear`: one camera shows at a time ([reference](reference.md#world-camera-and-the-rest)) |
| Loading | `RequestModel` and `HasModelLoaded`, the texture, anim set, particle, collision and load scene ones: ready at once, since the game loads what it shows by itself. `IsModelInCdimage` says whether a model is this game's |
| Text | `chat:addMessage`; `chat:addSuggestion`, `chat:removeSuggestion` and `chat:clear` for the chat box ([reference](reference.md#bundled-resource-events)); help text and notifications come as FasterMP notices, with the key for `~INPUT_CONTEXT~` and its kin |
| Looking at the game | `GetEntityCoords`, `GetEntityHeading`, `GetEntitySpeed`, `GetEntityHealth`, `GetEntityMaxHealth`, `GetPedMaxHealth`, `GetEntityModel`, `GetVehiclePedIsIn`, `GetPedInVehicleSeat`, `IsPedInAnyVehicle`, `IsPedSittingInAnyVehicle`, `IsPedSittingInVehicle`, `IsPedInVehicle`, `IsPedOnFoot`, `IsPedDeadOrDying`, `IsPedRagdoll`, `IsPedMale`, `IsPedFalling`, `IsPedSwimming`, `IsPedSprinting`, `IsPedShooting`, `IsPedReloading`, `IsPedInMeleeCombat`, `IsPedClimbing`, `IsPedJumping`, `IsPedRunning`, `IsPedWalking`, `IsPedStill`, `GetSeatPedIsTryingToEnter` (your own character), `IsEntityInWater`, `GetEntityHeightAboveGround`, `IsPlayerFreeAiming`, `IsPlayerDead`, `GetVehicleBodyHealth`, the clock (`GetClockHours` and its kin), shape tests and their like |
| Damage reads | `HasEntityBeenDamagedByEntity` (was `victim` hurt by `by` since its damage was last cleared; the third argument is not used) and `ClearEntityLastDamageEntity` (true when it forgot who last hurt the entity; false, and nothing done, for another player's character or car as your game shows it, a shared car and a prop a resource made, which SixM's own hit reports read and clear; `HasEntityBeenDamagedByEntity` still reads them). Not yet seen in the game ([reference](reference.md#compatibility-functions)) |
| Your own character | `SetEntityCoords`, `SetPedIntoVehicle`, `TaskLeaveVehicle`, `SetEntityHealth`, `GetPedArmour`, `SetPedArmour` (it fills armour the character wears; not yet seen in the game), `NetworkResurrectLocalPlayer`, `FreezeEntityPosition`, `SetEntityInvincible`, `SetEntityHeading`, `GetSelectedPedWeapon`, `GetCurrentPedWeapon`, `IsPedArmed`, `HasPedGotWeapon`, `SetCurrentPedWeapon` (a weapon already carried), `RemoveWeaponFromPed`, the ammo ones and their kin, for `PlayerPedId()` only, made from FasterMP's functions in section 3. `SetPlayerInvincible` takes the player, not the ped: `PlayerId()` (or -1). A seat only in a car the server shares |
| The car you drive | `SetVehicleEngineOn`, `SetVehicleFixed`, `SetVehicleDeformationFixed`; `SetVehicleDoorOpen`, `SetVehicleDoorShut`, `SetVehicleDoorsShut` and `GetVehicleDoorAngleRatio` (open or shut, not how far), also for a shared car by its network ID, with `car.door`'s rules; `SetVehicleIndicatorLights`, `SetVehicleLights`, `SetVehicleFullbeam`, `SetVehicleSiren`, `IsVehicleSirenOn` and `GetVehicleLightsState`, as `car.lights` for the car you drive; `SetVehicleDoorBroken` ([reference](reference.md#client-changes-and-controls)); `SetVehicleOnGroundProperly` and `SetVehicleForwardSpeed` for a car this game runs, and the reads `IsVehicleOnAllWheels`, `GetVehicleModelNumberOfSeats`, `IsThisModelABike` and `IsThisModelABicycle` |
| The map | `RequestIpl` and its kin, `SetNewWaypoint`, `SetWaypointOff`, `IsWaypointActive`, and the waypoint as `GetFirstBlipInfoId(8)` |
| Animations, fades, wanted level | `TaskPlayAnim`, `StopAnimTask`, `ClearPedTasks`, `IsEntityPlayingAnim` and the anim dictionary calls for the player's own character; `DoScreenFadeOut`/`In` and their questions; `GetPlayerWantedLevel`, `SetPlayerWantedLevel`, `ClearPlayerWantedLevel`, `SetMaxWantedLevel` for `PlayerId()`; `StartScreenEffect`, `AnimpostfxPlay` and their stops, `SetTimecycleModifier` and its strength, as `screen.effect` and `screen.filter` (only the effects and filters those take); `ShutdownLoadingScreen` ([reference](reference.md#client-changes-and-controls)) |
| Ground markers | `DrawMarker`, called every frame as in FiveM, as FasterMP's `marker.set`: arrows and chevrons stand as a chevron, the rest as a cylinder, in the nearest of red, blue, green, yellow and white. Up to 32 a resource ([reference](reference.md#client-pages-and-notices)) |
| Controls | `IsControlJustPressed` and its kin: the key GTA V gives the control on a keyboard, so `38` is `E`. Mouse controls are never pressed. `DisableAllControlActions` turns every game control off without hiding the keys from the chat or push to talk (`input.capture`'s `controls_only`, not yet seen in the game), with `EnableControlAction` letting chosen ones through; `DisableControlAction` for every FiveM control number with a game control of its own: walking, sprint, jump, duck, cover, attacks, aim, the weapon wheel and next weapon, the phone, pick up, talk, the use button, driving, getting out, the horn, the pause and player menus and more (the list is in the [reference](reference.md)); a number without one (weapon slots, F keys, chat, push to talk) stays on and is said once in the console; `DisableAllControlActions` for the fighting controls, jump and getting in; `SetPlayerControl` and `IsPlayerControlOn` for `PlayerId()` |
| A shared car's ID | `VehToNet`, `NetworkGetNetworkIdFromEntity` and `NetToVeh`, `NetworkGetEntityFromNetworkId` (and `NetToEnt`, `NetworkDoesNetworkIdExist`): the object ID the server uses, and back. 0 for a street car or one not bound here |
| Control of an entity | `NetworkHasControlOfEntity` is true when this game runs it: the player's own character, what only this game has, and the shared cars and people the server has it run. `NetworkRequestControlOfEntity` (and the network ID ones) on another game's asks the server to hand it over, usually in well under a second; it refuses while someone sits at the wheel, past 50 m, or after 10 in 10 s. Refused, control stays false, as on FiveM, so a `while not NetworkHasControlOfEntity(v)` loop wants a time limit; the resource's console says why once ([reference](reference.md#client-game-queries)) |
| Cars on the server | `NetworkGetEntityFromNetworkId` and back, `GetVehiclePedIsIn`, `GetPedInVehicleSeat(veh, -1)`, `NetworkGetEntityOwner`, `GetEntityCoords`, `GetAllVehicles`, `DeleteEntity`, `GetVehicleType` (from the bundled car list): shared cars, by the network ID the game's `VehToNet` gives ([reference](reference.md#server-players)) |
| Broken doors and windows | `IsVehicleDoorDamaged`, `IsVehicleWindowIntact` and `GetIsDoorValid` in the game, read from `car.health`'s parts, for the car you are in or a shared car ([reference](reference.md#client-game-queries)) |
| Packed events | `TriggerClientEventInternal` with `msgpack.pack_args`, as es_extended and ox_lib send one payload to many players: the same as `TriggerClientEvent` ([reference](reference.md#threads-and-events)) |
| Saving before a stop | `txAdmin:events:scheduledRestart` during the server's own `restart` countdown (`secondsRemaining`, `translatedMessage`), and `txAdmin:events:serverShuttingDown` once before every stop, while the players are still in: the events frameworks save on ([reference](reference.md#compatibility-events)) |
| Discord status | `SetRichPresence` and the `SetDiscordRichPresenceAsset*` calls, as `discord.presence`, when the server has its own Discord application (`[discord] app`); `SetDiscordAppId` and the buttons change nothing ([reference](reference.md#client-pages-and-notices)) |

Every resource on the server can read a player's Fluxer account id with `GetPlayerIdentifiers`
(the `fluxer:` entry, digits only), next to their `license:`. Server owners running resources they did
not write should know this: the id is the one the server uses for admin and bans, so it is private.

Some answers are fixed: `GetPlayerEndpoint` is empty and
`GetGameBuildNumber` is 0, since this isn't GTA V:
a script that checks for a build takes its oldest path. `GetScriptTaskStatus` is always 7 (no GTA V task runs here), and an on-screen keyboard (`DisplayOnscreenKeyboard`) is cancelled at once: use a page. `DrawText` on the
screen (not at a place in the world), rectangles and sprites show nothing: use
a page or a notice.
Calls that only change the game's HUD, traffic, weather, clock or sounds for
the player are taken and change nothing, so the script goes on
([the list](reference.md#client-calls-that-change-nothing)): the server sets
weather, time and traffic for everyone.
`GetConvar` and its kin read the host's `[convars]` and `[convars_players]`
tables in `server.toml`
([settings for scripts](../hosting/server-toml.md#settings-for-scripts-convars)),
and give your default for a name the host did not set. A script in the game
sees only `[convars_players]`: a name from `[convars]` gives your default there. `SetConvar` is ignored.

Particle effects and scaleform movies draw nothing, but a script waiting for
one goes on: a looped effect and a movie get a handle that is never 0, and a
movie is loaded at once. `GetControlInstructionalButton` gives the key (`"t_E"`).

## 3. What to use instead

Some of these also work under their FiveM names, for the player's own
character, as the right-hand column says ([reference](reference.md#client-changes-and-controls)). The
FasterMP function says more: why a move or a seat was refused, and options
FiveM's don't have.

`CreateVehicle`, `CreateObject` and `GiveWeaponToPed`
are **not** there under their FiveM names: a script that calls one stops
there, and the missing-function line names it. Use the FasterMP function in
their rows below.

| FiveM | FasterMP |
|---|---|
| `SetEntityCoords(PlayerPedId(), ...)` | `teleport.to(x, y, z)` in the game |
| `RequestIpl`, `RemoveIpl`, `IsIplActive` | `map.load(name)`, `map.unload(name)`, `map.loaded(name)` in the game |
| `CreateVehicle` (missing) + `TaskWarpPedIntoVehicle` | `spawn_car(player, model)` on the server: it comes in front of them, and everyone sees it |
| `CreateVehicle` + `SetVehicleNumberPlateText` + `lib.setVehicleProperties` (a garage taking a car out) | `spawn_car(player, model, {handoff = true, props = saved})` on the server, with `saved` from `car_props(car)` (or the player's `car.props()`): the plate, fuel and looks go on the car for every game |
| `SetPedIntoVehicle(PlayerPedId(), vehicle, seat)` | `seat.put(car, seat)` in the game: seats are numbered as in FiveM (`-1` the driver), it waits for the car and tries for 20 s |
| `TaskLeaveVehicle(PlayerPedId(), vehicle, 0)` | `seat.leave()` in the game: your own player, out of the car they sit in, the game's own way |
| `DeleteEntity(vehicle)` | works on the server for a shared car; `remove_object(car)` is the same |
| A car parked in the street that stays when its owner leaves (a garage's "out" cars) | `world_car.create({model, x, y, z, heading, props = saved})` on the server: the server keeps it and a nearby game makes it when someone comes ([reference](reference.md#server)) |
| `CreateVehicleServerSetter(model, type, x, y, z, heading)` on the server (garages, ox_lib, qbx) | works: a world car of the resource, kept by the server and made by a nearby game; its entity and network ID answer at once ([reference](reference.md#server)) |
| `GetEntityBoneIndexByName` + `GetWorldPositionOfEntityBone` (a target at a door, a wheel or the boot) | work in the game: a ped's bones by skeleton names or `ped.bone` names; a car's by the names its own model gives them, which are not always FiveM's |
| `CreateVehicle(model, x, y, z, heading, true)` at an exact place | `spawn_car(player, model, {at = {x, y, z}, heading = h})` on the server, within 150 m of the player |
| `SetVehicleDoorsLocked(vehicle, 2)`, `SetVehicleDoorsLockedForAllPlayers`, `GetVehicleDoorLockStatus` | work on the server for a shared car (as qb-vehiclekeys' server sets them): every game locks its copy and its boot, those that join later too; a game reads the lock with `GetVehicleDoorLockStatus`. `entity_data.set(car, "locked", true)` is the same. `SetVehicleIndividualDoorsLocked(vehicle, 5, 2)` on the server locks the boot alone (`trunk_locked`), read with `GetVehicleIndividualDoorLockStatus`; another door changes nothing. A game's own set on a shared car changes nothing and is said once |
| `RemoveWeaponFromPed(PlayerPedId(), weapon)` | `weapon.remove(hash)` in the game, for your own player, on foot; `take_weapon(id, hash)` on the server, for any player, with the bundled weapons resource |
| `SetPlayerModel` | works for your own player with a listed person (a name from the peds list); `skin.set(model)` in the game is the same, and takes a look (`preset`) too |
| `SetPedAmmo`, `AddAmmoToPed` | work for any weapon your own player carries: `ammo.set(amount, hash)` and `ammo.add(amount, hash)` in the game, up or down (lowering is read from the game but not yet confirmed in it: check the count they return); `set_ammo(id, hash, n)` and `add_ammo(id, hash, n)` on the server, for any player, with the bundled weapons resource |
| `GetAmmoInPedWeapon`, `GetMaxAmmo`, `GetAmmoInClip`, `SetAmmoInClip` | work: `ammo.count(hash)` for a weapon carried, `ammo.clip()` for the magazine of the one in hand |
| `SetPlayerRoutingBucket` | works; `set_zone(player, n)` on the server is the same |
| `AttachEntityToEntity(PlayerPedId(), GetPlayerPed(other), ...)` (drag, escort, carry) | works in the game, on that screen alone (the others see the player follow by their position); `attach_player(id, other, {mode = "escort"})` on the server shows it in every game, keeps the held player's controls, and lets go when either leaves, dies, gets into a car or changes zone. On the server, `AttachEntityToEntity`, `DetachEntity`, `IsEntityAttached`, `IsEntityAttachedToEntity` and `GetEntityAttachedTo` on two player peds are `attach_player` and its kin. The bone index is ignored: a ped hangs on the other's body itself ([reference](reference.md#server)) |
| A carry script's `AttachEntityToEntity` + `TaskPlayAnim` on both peds | the attach as above (`attach_player(id, leader, {mode = "carry"})`), and each player's own game plays its own clip (`anim.play`): the others see clips through the body poses, near enough. The game's own carry (its pick-up of a body, no script) needs nothing: every game shows it by itself, the carried player's too, and a server can forbid it (`native_carry(false)`, event `player_carry`) |
| `NetworkSetInSpectatorMode(true, ped)` (admin spectate) | asks the server (event `spectate:request`): the bundled moderation resource lets an admin watch that player unseen, with the server's `spectate`; `NetworkIsInSpectatorMode()` says whether the server did. Unlike FiveM, the admin's character is hidden from everyone by the server, not by the script ([reference](reference.md#server)) |
| `weaponDamageEvent` + `CancelEvent` | works on the server, from `impact` ([reference](reference.md)), best effort: a hit not answered within 25 ms goes on; in a FasterMP resource, `on("impact", ...)` and return `false` |
| `explosionEvent` + `CancelEvent` | works on the server, from `explosion` ([reference](reference.md)): a blast of a player's grenade, sticky bomb, molotov, flash grenade or launcher, before the other players are shown it; CancelEvent keeps it from them (the thrower still sees it, and its damage is not undone). `ev` has `explosionType`, `posX`, `posY`, `posZ`, `damageScale`, `isAudible`, `isInvisible`, `cameraShake`, `weaponType`; `ownerNetId` is always 0 (the sender is the owner). Only blasts the thrower's game tied to one of its player's throws or launcher shots and the server took (`explosions`, off by default, and `explosion_kinds` in server.toml) are heard: one blast a throw, going off after it within the weapon's reach of where the player stood. Another blast there in that time (a burning car, a mission's) can be taken for the throw's, so treat it as a claim. Best effort: not answered within 25 ms, it goes on |
| `AddExplosion`, `AddOwnedExplosion`, `IsExplosionInSphere` | work in a game ([reference](reference.md)) for FiveM's GRENADE, STICKYBOMB, MOLOTOV and FLASHGRENADE types; any other type makes nothing (not checked, said once). The blast hurts only in the game that made it; with `script_explosions` on in server.toml the players near see and hear it without damage. `AddOwnedExplosion` drops its owner. `IsExplosionInSphere` is true only for a short time after a blast (about 0.1 s, false from 0.3 s on): ask every frame. The server makes its own with `explosion.add` (FiveM has no server call). Seen in the game for the four types, with one player |
| `IsControlJustPressed` | `input.pressed("e")` in the game, or `RegisterKeyMapping` |
| Turning the base game's own systems off (its ATMs, shops, personal vehicles, its interaction prompts) | FiveM has no one call for this. On the server, `world_system.set(name, on, {player = id})` (or `{bucket = n}`) switches one of the game's world systems for a player, a routing bucket or everyone, and `world.set_part` turns an empty-world part on or off; in the game, `interaction.block("vehicle_call", true)` switches one of the game's own interactions off, and `world_system.set` changes this game alone ([reference](reference.md)) |
| `DrawText` on the screen, `DrawRect`, `DrawSprite` | `ui.show`, `ui.notify`, or a page; text at a place in the world works as it is (`label.set`) |
| `GiveWeaponToPed` (missing) | `give_weapon(id, name)` on the server, with the bundled weapons resource; with `{select = false}` it is only given (FiveM's `bForceInHand` false) |
| `SetCurrentPedWeapon` | works in the game for your own player: a weapon they carry, or bare hands (`GetHashKey("WEAPON_UNARMED")` too), never one they don't carry; `select_weapon(id, what)` on the server does the same for any player, with the bundled weapons resource |
| `AddBlipForCoord` | works as a point on the map, with its limits ([reference](reference.md#client-game-queries)): FiveM's sprite numbers and colours are not translated. The usual set-up calls (`SetBlipDisplay`, `SetBlipAsShortRange`, the name commands) go through, `GetBlipInfoIdCoord` reads its place back, and `SetBlipRoute` puts the waypoint on it until the route is turned off, the blip removed or the resource stops (`map.route`) |
| `CreatePed` on the server (shopkeepers, job givers, guards), with `SetEntityInvincible`, `FreezeEntityPosition`, `SetBlockingOfNonTemporaryEvents`, `TaskStartScenarioInPlace`, `TaskPlayAnim`/`TaskPlayAnimAdvanced`, `StopAnimTask`, `ClearPedTasks`, `SetEntityHeading`, `DeletePed`/`DeleteEntity`, `DoesEntityExist` | works: `npc.create` stands the person in every game of the zone (`SetEntityRoutingBucket` moves it), always held still and unhurt (so every game shows it the same: `FreezeEntityPosition(ped, false)` and `SetEntityInvincible(ped, false)` do nothing and say so once) and never reacting to the world; the other calls change it there. Give it a model of this game (a name from the bundled ped list with `GetHashKey`, or its hex). For ox_target/qb-target style "press E on the clerk", `npc.create({..., interact = "Talk"})` and `on("npc_interact", ...)` instead ([reference](reference.md#server)). A scenario is played by FiveM's hash of its name, which this game's scenarios may not have. `TaskPlayAnim` on such a ped is its `anim` (flag 1 loops, as in the game; the blends, duration and other flags are left out), `StopAnimTask` of that clip and `ClearPedTasks` take it away |
| `CreatePed` in the game (not networked) | works for this screen alone: the resource's `peds.place` list, at most 16; the same calls change it. The game's own functions don't know its handle ([reference](reference.md#server-players)) |
| `CreateObject`, `CreateObjectNoOffset` on the server, with `DeleteEntity`, `SetEntityCoords`, `SetEntityHeading`, `SetEntityRotation`, `SetEntityRoutingBucket`, `GetAllObjects` | works: a prop of the resource (`prop.place`), kept by the server under one number. It stands still: `FreezeEntityPosition(obj, false)` does nothing. In a client script: `prop.set` for that player alone |
| `SetPedComponentVariation` | nothing yet |

**Models are different.** This is another game: `sultan` isn't in it, and
hashes are 64 bits. Take one from the [`car`](../../apps/sixm-server/resources/car/server.luau)
resource's list.

**Places are different too.** A coordinate from Los Santos means nothing here.
Every saved position in the script needs a new one.

## 4. Port one: the meeting place

The folder [`examples/fivem_port`](../../examples/fivem_port) has a small FiveM
script in [`original/`](../../examples/fivem_port/original). `/setmeet` saves a
place, `/meet` goes there, `/meetcar` gives you a car. Start it, and FasterMP runs
it, saves the place and takes you there: `SetEntityCoords` works for your own
character. But `CreateVehicle` isn't there, so no car comes.

### The quick way: keep the script, change two lines

A FiveM **server** script can send an event to the other resources on its
server. [`examples/sixm_bridge`](../../examples/sixm_bridge) is a FasterMP resource
that listens, and does what the script can't. Copy it into `resources/`.

```diff
-    TriggerClientEvent('meetup:go', source, json.decode(saved))
+    local at = json.decode(saved)
+    TriggerEvent('sixm_bridge:teleport', source, at.x, at.y, at.z)
```
```diff
-    TriggerClientEvent('meetup:car', source, 'sultan')
+    TriggerEvent('sixm_bridge:car', source, '3d45e1e69ec09232')
```

Only the car needs the bridge. With the move sent there too, the client script
has nothing left to do and can go. Everything else stays as its author wrote it.
That is [`quick_port/`](../../examples/fivem_port/quick_port).

| The bridge's event | |
|---|---|
| `sixm_bridge:teleport` `(player, x, y, z)` | moves a player |
| `sixm_bridge:car` `(player, model)` | a car in front of them |
| `sixm_bridge:car_made` `(player, car)` | comes back when it's there; `car` is nil if it failed |
| `sixm_bridge:remove_car` `(car)` | takes it away |

Add your own to it the same way, for anything FasterMP's scripts can do. Players
can't send these events, only scripts on your server can.

### The full way: a FasterMP resource

Choose this when most of the script has to change anyway, or when you want
`ui`, `input` or `impact`. This is how the pieces map:

| FiveM | FasterMP |
|---|---|
| `fxmanifest.lua` | `resource.toml` |
| `RegisterCommand(name, fn, true)` | `register_command(name, fn, { restricted = true })` |
| `TriggerClientEvent(name, player, ...)` | `net.emit(player, name, ...)` |
| `TriggerServerEvent(name, ...)` | `net.emit(name, ...)` |
| `RegisterNetEvent(name, fn)`, using `source` | `net.on(name, fn)`; on the server `fn`'s first argument is the player |
| `AddEventHandler` / `TriggerEvent` | `on` / `emit` |
| `CreateThread` with `Wait(ms)` | `set_interval(ms, fn)` |
| `CreateThread` with `Wait(0)` | `on("tick", fn)` in the game |
| `SetResourceKvp` / `GetResourceKvpString` | `store.set` / `store.get`, tables too |
| `playerJoining` / `playerDropped` | `player_joined(p)` / `player_left(p)` |
| `playerEnteredScope` / `playerLeftScope` | `player_scope(viewer, player, entered)` |
| `chatMessage` (server) | `on("chat:said", ...)`: a line said to everyone, once the `chat` resource let it through; `CancelEvent` can't hold it back |
| `GetEntityCoords(GetPlayerPed(id))` | `player(id).pos` |

Put a `resource.toml` in the folder and FasterMP reads it as its own, even if an
`fxmanifest.lua` is still there. The result is
[`full_port/`](../../examples/fivem_port/full_port), which also takes a
player's old car away when they ask for a new one.

Keep the checks on the server. `/setmeet` is `restricted`, so only admins can
use it, and the server reads where the admin stands instead of asking their game.

## 5. Before you share it

- Start it and read the server's console and F9 once more: no missing functions, no errors.
- Join with a second person. Some things only break with two.
- `restart` it while people are in. Cars and pages should not stay behind.
- Name the original author and licence in your README.

Server resource database: MySQL query/single/scalar/insert/update/prepare/rawExecute/transaction and MySQL.ready, each also with .await; MySQL.Async and MySQL.Sync with fetchAll, fetchSingle, fetchScalar, insert, execute, prepare and transaction; exports.oxmysql with the first eight, execute and fetch, each also with _async or Sync behind the name. oxmysql's store, startTransaction, isReady and awaitConnection are not there. See [database limits](database.md). These names alone do not implement ESX or QBCore.
