# server.toml

[Set up a server](../../apps/sixm-server/HOSTING.md) · [Console](admin.md) · [Updates](updates.md)

Edit the file in the working folder, then restart. A matching command-line flag wins.
Use `--config other.toml` to select a different file; it must exist. Unknown keys
stop startup. Put the settings listed under [Top level](#top-level) **before** the
first table of the file, be it `[list]`, `[network]` or any other: what stands
below a table's name belongs to that table.

Defaults below mean **key omitted**. The [template](../../apps/sixm-server/server.toml)
written by `sixm-server init` makes three important choices: home, **32** players
and its own placeholder name. With no arguments, an interactive first start
without a file asks for visibility and name, then writes the setup.

## Top level

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `who` | string | unset unless listing is enabled | `"home"` for local discovery, `"friends"` or `"private"` (the same) for invites without a public listing, `"everyone"` for invites and listing. These control discovery and reach, not a player allowlist. | `"friends"` |
| `open_port` | boolean | true | true/false: ask the router for a mapping in friends or everyone mode without a public override. False does not turn off introductions. | `false` |
| `introduce` | boolean | false | true/false: act as an introducer for other servers. Leave off for normal hosting. | `false` |
| `bind` | string | all IPv4 interfaces, UDP 30120 | Local address or resolvable host, optional port 0–65535 (0 lets the system choose). Without a public override a busy nonzero port can move up by at most nine. | `"localhost:30120"` |
| `max_players` | integer | 64 | Nonnegative, fits the host's unsigned pointer size and TOML integer (0 admits nobody). Use 1–1024 for the supplied list. | `32` |
| `same_build` | boolean | true, or false when `min_build` is set | true: only games on this server's build get in; a game on another build, newer or older, changes to it by itself and joins again. False lets other builds in by the two settings below. See [updates](updates.md). | `false` |
| `min_build` | integer | server BUILD | 0–4294967295, capped at this server's build. Zero disables the build check only. Setting it turns `same_build` off unless that is set too. | `0` |
| `old_builds` | string | `"warn"` | `"warn"` privately or `"refuse"` clients below the minimum or without a build. Says nothing while `same_build` is on. See [updates](updates.md). | `"refuse"` |
| `welcome` | string | empty | Private stock chat greeting at join. | `"Welcome, {name}!"` |
| `name_filter` | boolean | false | Enable additional whole-word refusals from `names.txt`. | `true` |
| `first_join` | boolean | false | true/false: require unique saved character names across both modes. | `true` |
| `stream_player_kib` | integer | 512 | KiB per second for [resource downloads](stream-files.md) to one player, at least 1. | `1024` |
| `stream_server_kib` | integer | 4096 | KiB per second for resource downloads to all players together, at least 1. Keep it well below your spare upload. | `2048` |
| `time` | string | `"12:00"` | Initial clock, hour 0–23 and minute 0–59 separated by a colon. | `"18:30"` |
| `minute_ms` | integer | 2000 | 0–4294967295 real milliseconds per game minute; 0 freezes time. | `3000` |
| `weather` | string | cycle | Blank or `"cycle"` for shared changes; `"none"` for local weather. Otherwise a name or `0x` hex value up to FFFFFFFF. Names are hashed, not checked against a list. | `"rain"` |
| `ambient` | boolean | true | true/false: game pedestrians and traffic. With `false`, parked cars already there are cleared too, and in free roam the games share none of their own people, traffic and parked cars. | `false` |
| `empty_world` | boolean | false | Free Roam for a custom gamemode. Skips installing default resources and hides built-in map icons for clients that support it. `[empty_world_parts]` turns single parts off. See [Empty world](#empty-world-for-custom-gamemodes). | `true` |
| `empty_world_parts` | table | every part on | With `empty_world`: each part (`hide_cash`, `hide_map_icons`, `hide_map_tabs`, `hide_story_feeds`, `block_weapon_wheel`, `block_phone`, `block_shops`, `unlimited_stamina`, `disable_focus`, `unlock_doors`, `block_atms`, `block_rentals`, `block_car_storage`, `block_lockon`, `block_world_systems`, `block_personal_vehicles`) is on unless set to `false`. A server script can change them while the server runs (`world.set_part`). See [Turning parts off](#turning-parts-off). | `{ block_weapon_wheel = false }` |
| `hide_cash` | boolean | false | true/false: hide the game's own cash and bank (BuckMe) on the HUD and the map on any server, empty world or not (`--hide-cash`), so an economy of your own shows one money number. An older game still shows them. Inside an empty world the `hide_cash` part does the same. | `true` |
| `npc_punches` | boolean | false | true/false: the punches of the game's own people hurt players in free roam (`--npc-punches`), at the game's own strength. Off, and in an older game, they do nothing. Another player's punch counts once either way: while a player's copy within 4 m of you swings, the game's people's punches do nothing. Never during a race, nor to a player in god mode. **Not checked in the game yet.** | `true` |
| `block_atms` | boolean | false | true/false: switch off the game's own ATMs on any server, empty world or not (`--block-atms`), so a player can't take the game's money out of one and your scripts run the bank: a client script finds the ATM a player stands at with `atm.near` and opens its own page. An older game keeps them. Inside an empty world the `block_atms` part does the same. | `true` |
| `adult_content` | boolean | false | true/false: adults only. Let this server's scripts bare a player's body (`skin.outfit` with no items and `replace`), use nude pieces the game keeps locked, and use `bend`, `stiff` and `length` of `pair.play` (`--adult-content`). Each player is told once on joining. It never applies to a player who turned **Hide nudity** on: their character stays dressed, and others are dressed on their screen. Off, and in an older game, scripts can't do any of it. | `true` |
| `nameplates` | boolean | true | true/false: other players' names, with their health and armour bars, over their heads (`--no-nameplates`). With `false` no game that knows the setting draws them, admins' too; an older game still shows them. Tags in chat lines and a resource's own labels stay. A player's own setting in Settings still hides them where the server shows them. Cosmetic only, not a privacy setting: names still reach every game (player list, chat), and positions too. | `false` |
| `blocked_peds` | list of strings | none | Ped models every updated game hides, as 16 hex digits (an optional `0x`), at most 32. The game's own people of those models within 100 m of a player stay where they are, out of sight, not solid, held still and quiet, so a post the game would refill (a prison's guard posts) is not given a new person. Never a player, anyone within 3 m of the player, a person the server shares, or one a resource placed. Other models stay as they are. An older game skips the setting and still shows them. A resource can change the list while the server runs (`world.set_blocked_peds`). **Not checked in the game yet.** | `["397adc12ac14eee3"]` |
| `cops` | boolean | true | true/false: the game's own police cars and officers on the streets in free roam (`--no-cops`). With `false` every game that knows the setting stops the game making them, and takes away the game's police near it, with any car only they sit in (the `COP` group, the game's scripts' police and any a resource places included; players are never touched, and people shared from another player's game are left to that game). Where the game puts a guard straight back (a prison's guard posts), the guard is calmed instead: he stays at his post but leaves players alone, so the post isn't refilled. At most 40 police go a minute, nearest first; past that, police within 100 m of the player are calmed the same way; one already fighting within 100 m is calmed at once, whatever the budget (at most 64 calmed at once, 8 a sweep; calming never counts as a removal). Calmed guards are not put back as they were: when police are allowed again, or the game leaves the server, they are swapped for fresh ones the game makes (at the same 40 a minute). An older game keeps them. For servers whose police are players. Wanted levels are separate (`wanted`). | `false` |
| `wanted` | boolean | true | true/false: free roam wanted levels and police (`--no-wanted` turns them off). Players in one shared car share their stars. Never during races. With `false`, or with games and servers from before wanted levels, the police never come. Runtime changes (`wanted on`/`off`, `max_wanted` and per-zone overrides) apply only to updated games; older games ignore them and keep police on or off as negotiated at join (with up to 6 stars when on). | `false` |
| `compact_voice` | boolean | true | true/false: send games that decode Opus and agree to it only the Opus part of each voice frame, about a quarter of the voice bytes (`--no-compact-voice` turns it off). With `false`, or with games and servers from before it, wideband games get each frame whole (8 kHz and Opus), as before. Games without Opus get the 8 kHz part either way. | `false` |
| `explosions` | boolean | false | true/false: a blast a player's weapon makes (grenade, sticky bomb, molotov, flash grenade, launcher) is shown, heard and felt by the other players within 400 m, in games that know it (`--explosions` turns it on). Off by default: the other games replay it with a damage scale of 0, which is not yet confirmed in the game to do no damage for every kind. The damage itself still comes from the thrower's game, as for bullets. A game sends a blast only when it goes off after one of its player's throws or launcher shots, within that weapon's reach of where they stood, one blast a throw; one going off there in the meantime (a burning car, a mission's) can be taken for it. The server takes a blast only within 80 m of its thrower's last place (300 m for a launcher, if their game showed one in hand in the last 40 s), at most 4 a second from a player, and lets scripts cancel it (`explosion`, FiveM's `explosionEvent`). With `false`, or with games and servers from before it, each player sees only their own. | `false` |
| `explosion_kinds` | list of numbers | `[0, 1, 2, 53]` | The game's explosion kinds the server passes on (0 grenade, 1 sticky bomb, 2 molotov, 53 flash grenade, as seen in the game). A refused kind is logged once per player (`#3's explosion dropped: kind 7 is not taken`), so a launcher's kind can be added here once seen. | `[0, 1, 2, 53, 7]` |
| `script_explosions` | boolean | false | true/false: a blast a script makes is shown, heard and felt without damage by the other players within 400 m in its zone, in games that know it (`--script-explosions` turns it on). Two sources: a player's client script (FiveM's `AddExplosion`, `explosion.add`), which goes off with damage only in that player's game and is taken within 150 m of them, at most 4 at once and 2 a second from a player; and the server's own `explosion.add`, at most 8 at once and 4 a second for all resources, shown without damage everywhere. Only the kinds in `explosion_kinds`. Apart from `explosions`. Scripts may cancel a player's (`explosion`, FiveM's `explosionEvent`). With `false`, or with games and servers from before it, a client script's blast stays in its own game and the server's is refused. | `true` |
| `traffic` | number | 0.6 | Free roam traffic cap, 0 to 1 (`--traffic`). | `0.5` |
| `idle_heartbeat` | boolean | true | true/false: a player standing still (body and place unchanged) is passed on 4-5 times a second instead of about 20; the first change goes at once. A player standing in the game's idle animation, or sitting in a car, gets every other pose (aiming, shooting and the like at once), and a sitting player's state goes as a still one's while car, seat and driver inputs stay the same. Saves about a fifth of the server's upload with a few players standing about. `false` (or `--no-idle-heartbeat`) passes on every update, as before. Newer games are told it is on and hold back what would be dropped themselves, so a still player also uploads less; older games need no update. Takes effect on restart. | `false` |
| `street_drivers` | integer | 40 | 0-120: the most NPC drivers one game shares with the players near it while traffic is shared (`--street-drivers`). One game supplies each street; the others show its people and cars. Each shared driver costs its game about 1.5 KB/s of upload. Games from before this setting keep 40. | `30` |
| `street_people` | integer | 90 | 1-200: the most NPCs, drivers included, one game shares at once while traffic is shared (`--street-people`). The server takes as many from each game (at least 96). Each person on foot costs its game 0.45-1.2 KB/s of upload; at 40 drivers and 90 in all, the supplying game sends about 150 KB/s. Games from before this setting keep 90. | `60` |
| `street_share_radius` | integer | 200 | 50-400 m: people on foot within this distance of a game's player are shared while traffic is shared (`--street-share-radius`). Cars are shared within 400 m. Games from before this setting keep 200. | `150` |
| `street_copy_radius` | integer | 200 | 50-400 m: another game's people on foot are shown within this distance, and given up 40 m further, so none is made and removed in turn at the line (`--street-copy-radius`). Keep it at `street_share_radius` or more, or pavement between the two stands empty for the players who don't supply the street. The server passes people on within 400 m either way, so it costs entities in each game, not bandwidth. Games from before this setting show them within 120 m. | `200` |
| `street_trim` | boolean | true | true/false: the game that supplies a street makes no more of its own people and drivers than it can share (`--no-street-trim`). Each half second a game that had to leave some unshared lowers its own density a tenth, to 0.3 of the host's `traffic` and `people` at most, and raises it again slowly when well under its caps; alone, it keeps the host's. With `false` it makes as many as the host allows, and those past its caps are seen by its player alone. | `false` |
| `car_catch_up` | boolean | true | true/false: a car whose owner's game stalls for half a second or more is left behind. With `true` it drives up to its owner over a few seconds, faster than they go, and is put in place only if it still can't make it. `false` (or `--no-car-catch-up`) puts it in place tens of metres on a second later, as games before it did. | `false` |
| `foot_clock_blend` | boolean | false | true/false: a player on foot is played back on one of two clocks, depending on whether their body poses reach you (they stop past 40, 60 or 150 m, depending on the crowd). With `true` their place eases from one clock to the other at 0.85-1.15 times the pace instead of jumping a metre or so (`--foot-clock-blend`). A trial: games that don't know it stay as before. | `true` |
| `fuel_empty_stops_engine` | boolean | false | true/false: with `true` the driver's game switches a car's engine off while its tank is empty (its gauge at 0) and keeps it off, the driver's own start included, until the tank has fuel again (a refuel, `car_set_fuel`), so a fuel script need not cut the engine itself (`--fuel-empty-stops-engine`). Games that don't know it let the engine run, as before. Server scripts hear `car_fuel_empty` either way. | `true` |
| `anticheat` | boolean or string | false | `false`/`"off"`, `"log"`, or `true`/`"on"`/`"kick"` (`--anticheat [off\|log\|kick]`). `"log"` records one structured `ev=anticheat` line per trigger (`action=would_kick`) and near-miss (`action=near_miss`, over half the threshold) using player IDs only (no names or IPs), with damage, hits, HP/armour lost, ping, and state gap, without kicking or announcing. `true`/`"kick"` also kicks detected non-admins and announces in chat when the `chat` resource is loaded. Admins and hits cancelled by server-side `on("impact")` (passive mode, safe zones) bypass the check; custom resources using client `ped.set({invincible = true})` or combat `health.set` should call server-side `anticheat.exempt` / `anticheat.note_heal`. | `"log"` |
| `anticheat_ban` | string | unset | How long a player the anticheat kicks is banned too, in whole minutes, hours or days: `"30m"`, `"12h"`, `"7d"` (up to `"3650d"`), as `ban #id <length>` would; they read how long, and a rejoin before it ends is refused with its end. Unset: kicked only, as before. Only with `anticheat` kicking; `anticheat ban <length\|off>` in the server window changes it until restart (`--anticheat-ban`). | `"30m"` |
| `people` | number | 1.0 | Free roam pedestrian cap, 0 to 1 (`--people`). Both caps need updated clients and servers. `ambient = false` overrides them. | `0.8` |
| `max_wanted` | integer | 6 | 0–6: highest wanted level allowed when `wanted` is true (`--max-wanted`). Applies only to updated games; older games ignore it and keep up to 6 stars whenever wanted is on. | `3` |
| `map_marks_per_resource` | integer | 100 | 1–500: how many map marks (`map.marks`) one resource may have (`--map-marks-per-resource`). Each game's map takes 500 script marks, all resources together; a resource asking for more than its share, or more than are left, gets an error from `map.marks` and the game logs it once. Raise it for one resource that marks many places (cameras, shops); games from before this setting keep 100 for the whole map. | `250` |
| `resources` | string | `"resources"` | Resource directory path. A missing folder means no resources, including chat. | `"resources"` |
| `update_resources` | boolean | true | true/false: a newer build updates the default resources it ships, except files you changed ([Updating a server](updates.md#the-default-resources)). false: it only adds missing files, as before. | `false` |
| `optional` | list of strings | `[]` | Optional resources the build carries but no server gets by default. The only one is `"online"`, FasterMP's own game mode (jobs, wallet, garage, levels): listed, it is written to `resources/online/` and kept up to date; not listed, it never starts ([Optional game mode](#optional-game-mode)). Any other name stops the server with an error. | `["online"]` |
| `key` | string | `"sixm-server.key"` | Server identity file path, created if missing. Keep it private and stable. | `"sixm-server.key"` |

**`bind` to one home-network address** (like `"192.168.1.5:30120"`): games on the same PC no
longer find the server when they join it by its internet address. It answers the search only at
that address, and a join by address alone trusts only an answer from `127.0.0.1` or `::1`, so
the join goes out through the router, which often can't lead it back in. Join it from the list,
by invite code, or at the address it's bound to instead. The default bind, all interfaces,
isn't affected.

## Automatic traffic and walkers ([server_population])

The optional `[server_population]` table fills gaps in shared traffic and foot
traffic around host-supplied or discovered spots in zone 0. See [Shared street life](admin.md#shared-street-life)
for the JSON format and crowd limits.

| Key | Default | Meaning |
|---|---|---|
| `server_population.enabled` | false | Enable automatic shared AI. Supply seeds unless discovery is on. |
| `server_population.discover` | false | Learn road and foot spots in memory when two players follow a similar route. With this enabled the default seed file is optional. |
| `server_population.seed_file` | world_spots_seed.json | JSON path relative to the server settings file. |
| `server_population.traffic_per_area` | 2 | Target number of moving cars with AI drivers, 0 to 4. |
| `server_population.peds_per_area` | 2 | Separate target for people on foot, 0 to 4. |

## Empty world for custom gamemodes

Set `empty_world = true` at the top level. Use the usual `resources/` folder or
point `resources` to an empty folder when enabling this on an existing server.
Init and startup skip installing or updating bundled defaults in this mode.
Resources already in the selected folder still load under the usual rules,
and an explicitly configured optional resource still works.
The `ambient`, `traffic`, `people` and `wanted` settings work as usual.

Clients that support this mode must join in Free Roam. Free Roam ends the
story's scripts after startup. On the supported title build FasterMP also hides
the game's map icon records and their blips while connected. This mode also
blocks the stock shop interaction script. The map keeps
its Map tab and hides Jason & Lucia, Brief and Progress. BuckMe and cash are
hidden on the map and gameplay HUD. The stock phone and weapon wheel controls
are blocked, and selected story notification feeds are hidden. Focus is disabled
and stamina is unlimited by default. Resources can set their own stamina drain.

Loaded registered doors default to unlocked where the title exposes its door
physics. An empty-world server resource can set a per-door lock with
`SixM.SetDoorLocked` or a synced open ratio with `SixM.SetDoorOpen`. A door a resource locks can't be picked or forced open while it stays locked. Higher game script overrides still take priority.
Place [sixm-ipl](../../resources/sixm-ipl/README.md) in your server's resources
to configure IPL removals, door locks and custom map pins in one place.

Older clients
can still join under the server's build policy and use their usual map.

The game's ATMs and street rentals are switched off. Empty world clears the
game's own cargo from loaded vehicles. The controls of
the game's lock-on interactions with people (talk, threaten, rob) are
blocked, and ten more of the story's world systems are switched off. What
these two do in the game is not checked yet.

### Turning parts off

Each part of an empty world is on unless you set it to `false` in an
`[empty_world_parts]` table. `empty_world = true` without the table is every
part, as before. A part set to `false` leaves that part as the game has it.
Joining in Free Roam and skipping the bundled defaults always come with
`empty_world`. A misspelt part stops the server with an error.

```toml
empty_world = true

[empty_world_parts]
block_weapon_wheel = false
hide_map_icons = false
hide_map_tabs = false
```

| Part | What it does while on |
| --- | --- |
| `hide_cash` | Hides the game's cash and bank (BuckMe) on the HUD and the map. |
| `hide_map_icons` | Hides the game's map icon records and their blips. Resources' map marks show either way. |
| `hide_map_tabs` | Hides the map's Jason & Lucia, Brief and Progress tabs. |
| `hide_story_feeds` | Hides selected story notification feeds, the stock English “Map updated” card and the story relationship-decline alert. |
| `block_weapon_wheel` | Blocks the weapon wheel control. Off, the wheel shows the weapons the player has. |
| `block_phone` | Blocks the stock phone control and disables the stock phone camera and WAiNK on the supported title. |
| `block_shops` | Blocks the stock shop interaction script and Refuel action. With `block_world_systems` on too, the story's `Shops` world system is switched off as well. |
| `unlimited_stamina` | Stamina never runs out and its HUD bar is hidden. If a resource sets a drain with `SetStaminaDrainMultiplier`, the bar shows again unless a resource hides it with `SetStaminaBarHidden`. Off, stamina is the game's own until a resource sets a drain. |
| `disable_focus` | Turns off focus (the player's special ability) and hides its HUD bar. |
| `unlock_doors` | Registered doors default to unlocked. Off, only doors a resource set with `SixM.SetDoorLocked` or `SixM.SetDoorOpen` change. |
| `block_atms` | Switches off the game's own ATMs (its world system `ATMs`). Back on when the part is off or the player leaves. |
| `block_rentals` | Switches off the game's `Rentals` world system. On the supported title it also blocks the street rental prompt and purchase for scooters, bicycles and jet skis. |
| `block_car_storage` | Disables stock cargo in loaded vehicles on the supported title, clearing the cargo component and its props. FasterMP releases the vehicle flags it set when the part is off or the player leaves. |
| `block_lockon` | Blocks the controls of the game's lock-on interactions with people, on foot and in a car: talk, greet, yell, threaten, rob, and selling a car to a fence (`INPUT_INTERACT_LOCKON`, `_VEH`, `_POS`, `_NEG`, `_NEG_ALTERNATE`, `_Y`, `_A`). Aiming and shooting are other controls. The rob control (`_Y`, the button the game's own hint names) is disabled; the game's separate "Rob" action may still work. Not checked in the game yet: whether robbing and the other interactions stop, whether their prompts go too, and whether aiming is touched. Also not checked: whether FasterMP's own game interactions on people (the **Interact** prompt for kissing and holding hands, the race's organizers) or other stock Y prompts (a car trunk, a door) use one of these controls, `_Y` most likely. Turn this part off if the Interact prompt, a race organizer or a stock Y prompt stops answering. |
| `block_world_systems` | Switches off the story's other world systems: `Shops`, `FenceContact`, `ActivityLocation`, `ActivityLocations`, `AmbientMisc`, `Basketball`, `Collectibles`, `Enterprises`, `PhotoOps` and `Stunts`. `Shops` goes off only while `block_shops` is on too. Back on when the part is off or the player leaves. The names match the hashes the story uses; what each one runs in the world is not checked in the game yet. Turn the part off if your gamemode needs one of them. |
| `block_personal_vehicles` | Switches off the game's personal vehicles: its world system `PlayerVehicles`. Back on when the part is off or the player leaves. The game's own actions to call, find and tow one and a car boot's loadout, longarms and storage stay on: which value of their switch means off is not checked in the game yet, and the wrong one would leave them off after the player leaves. A server that wants them gone opts in with a client script, `interaction.block("personal_vehicle", true)` (the log says the value used). Not checked in the game yet either: whether a personal vehicle appears in free roam at all, and what the world system runs. The map blip of a personal vehicle is not handled. |

`block_atms`, `block_rentals`, `block_world_systems` and `block_personal_vehicles` give each world system back when the part is off or the player leaves. If another script still holds a system when the part goes off or the player leaves, that system can stay off after that script ends, until the story switches it on again. If the game doesn't take a system back at once, FasterMP keeps trying while connected and for about ten seconds after leaving, then says in the log which ones stay off.

While the server runs, a server script turns a part on or off for everyone with `world.set_part` (and gives it back to this file's with `nil`), and switches one of the game's world systems for everyone, a zone or a player with `world_system.set`; a client script blocks one of the game's own interactions in its game with `interaction.block`. See the [reference](../modding/reference.md).

Games from before these parts treat every part as on. The server log's
world line names the parts that are off. A game from before `block_lockon`,
`block_world_systems` and `block_personal_vehicles` doesn't do them. A server
from before `block_personal_vehicles` that turns any part off leaves it off in
a newer game. A game newer than the server also
has the parts the server doesn't know: on when every part is on, and off when
any part is set to `false`.

The `--empty-world` flag takes precedence over `SIXM_EMPTY_WORLD` (`1`/`true` to
enable it, `0`/`false` to disable it). The environment variable takes precedence
over the TOML setting. These choices also apply to `sixm-server init`.

## Listing

The optional `[list]` table defaults to the values below. Use the short spelling
inside the table: for example, write `story = true`, not `list.story = true`.
Text limits here are those of the [included list](../../apps/sixm-list/lib/listing.js),
not TOML limits. It trims text, removes control characters and cuts lengths in
UTF-16 units.

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `list.enabled` | boolean | false | true/false: legacy switch. True implies everyone when no explicit visibility is set. Prefer `who`. | `false` |
| `list.site` | string | built-in public list | List site URL for a listed start; blank uses the built-in list. | `"https://example.com"` |
| `list.name` | string | `"a sixm server"` | Nonempty listing title, cut to 48. | `"example.com"` |
| `list.description` | string | `""` | Optional text, cut to 300. | `"Free roam"` |
| `list.icon` | string | unset (initials) | A PNG file, relative to the working folder, that the list keeps for the server, to show instead of its initials in the F8 browser. Square, 128×128 recommended, at most 256×256 pixels and 16 KiB. Checked at start; a file that doesn't pass is named in the log with the reason (`icon icon.png: 300×200, and an icon is square; listed without an icon`) and the server is listed with its initials. Blank means unset. Same as `--icon`. See [Server icon](#server-icon). | `"icon.png"` |
| `list.tags` | string array | `[]` | Commas split tags too. The list lowercases and keeps up to eight nonempty tags of up to 20 each. Allow room for automatic mode and first-join tags. | `["casual", "au"]` |
| `list.public` | string | unset; list uses heartbeat source | External host with optional port. Host: 1–253 ASCII letters, digits, dots, hyphens or colons. Listed port 1–65535; omitted or 0 uses listening port. Blank means unset. It also tells the server it is reachable from outside as it stands: no router mapping is asked for and no introducer is signed in at (see [A public address](#a-public-address)). | `"example.com:30120"` |
| `list.story` | boolean | false | true/false: separate listings and counts for free roam and story (zone 1). This changes the listing, not the chat resource's zone logic. | `true` |

### A public address

A server behind a router is *led* players by the introducer - the public service
that tells a host and a game each other's address so both routers open - and may
also ask its own router for a mapping (`open_port`). Neither is right for a
server that already has an address the internet reaches: a forwarded port, a
VPS, a tunnel. Set `public` under `[list]` and the server asks no router for a
mapping and does not sign in at an introducer, whatever `who` says.

```toml
[list]
public = "p1.example.com:30120"   # the address players use, port included
```

The list takes a host name or an IP. A server that gives anything else, such as
an IP with a number above 255, stays off it, and its console says
`not listed: the list said 400 Bad Request: ...`.

An introducer takes in only so many hosts from one address (eight, in
`crates/larp-net/src/meet.rs`), so several servers on one IP that sign in at it
can be turned away. `public` on each of them is what keeps them out of that
line.

### Server icon

`list.icon` gives the server a picture, to show on the list and in the F8
browser in place of the tile with its initials.

**Where it shows.** The F8 browser draws it on the server's tile, in the
list, Popular and Recently played. It shows the initials first and swaps the
icon in once the game has fetched it from the list (once a session, in the
background). The list site doesn't draw it yet: there the server keeps its
initials.

**Make it 128×128 pixels.** The F8 browser's server tiles are at most 44 pixels
wide, in a square with rounded corners (32 pixels in the list rows). 128
pixels stays sharp on large and high-DPI screens, where the page is scaled
up. 64×64 is the least that looks right.

| | |
| --- | --- |
| Format | PNG, still (no animated PNG) |
| Shape | square: the same width and height |
| Size | **128×128** recommended; from 1×1 up to 256×256 is taken |
| File | at most **16 KiB** (16,384 bytes) |
| Background | fill the whole square: transparent parts show the page behind |
| Corners | keep text and logos away from the edges: the corners are rounded off |

A logo with a few flat colours at 128×128 is usually 2–10 KiB. A photo or a
gradient often isn't. To get under 16 KiB, export an 8-bit (palette, up to
256 colours) PNG, or run it through a PNG optimiser such as pngquant or
oxipng. Larger pictures are not shrunk for you: a file over 256×256 or
16 KiB, or one that isn't square, is refused at start. The log says why,
for example `icon icon.png: 300×200, and an icon is square; listed without
an icon`, and the server is listed with its initials.

The server sends only the icon's hash with its heartbeat. When the list hasn't got the
picture yet, it asks, and the server sends it once (`icon: sent to the list`
in the log). Change the file and restart to change the icon. Maintainers can
hide an icon on the public list, in which case the server shows its initials
again. Older lists and games show the initials and ignore the setting, and so
does the Classic F8 browser.

`--list` alone overrides file visibility with everyone. An explicit `--who`
other than everyone turns listing off. A file setting for `list.site` isn't
applied when starting unlisted: set visibility in the file and restart if
you want a custom list.

## Fluxer sign-in

The optional `[fluxer]` table. With `required = false` the server neither asks for nor uses a pass. A server needs no Fluxer secret: it checks the
pass a signed-in player's game sends against the server list's key, built into
sixm. A `secret` key in this table stops startup. See
[Fluxer sign-in](../../apps/sixm-server/HOSTING.md#fluxer-sign-in).

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `fluxer.required` | boolean | false | true/false: let in only players signed in with Fluxer. Others are refused with a reason that starts `Fluxer sign-in required:`, and the listing gets a `fluxer-required` tag. Players play under their Fluxer display name, or their username when that one is empty or blocked, not the name chosen in the game. Same as `--fluxer-required`. | `true` |
| `fluxer.trust` | string array | `[]` | Public keys of other signers (64 hex digits each) whose passes are taken too. The server list's passes are always taken. A signer can also vouch for your admins' accounts, so only add one you trust that far. Same as `--fluxer-trust`. | `["<64 hex digits>"]` |

[Settings reader](../../apps/sixm-server/src/config.rs) · [Startup defaults](../../apps/sixm-server/src/main.rs) · [Visibility](../../apps/sixm-server/src/reach.rs)

## Admin tags in chat

The optional `[admin_tag]` table: the tag an admin's chat lines and nameplate
show before their name, as `[Admin] Ann: hello`. It needs the
[chat](../../apps/sixm-server/resources/chat/server.luau) resource. Each admin
can change their own tag with `/tag` in chat (word, colour, bold, or hide it);
that is kept, and `/tag reset` goes back to these settings. A colour the server
can't read or a word that is empty or too long stops startup.

**When you upgrade:** tags are on by default, without this table. Every player
is then sent which players are admins, and sees it on their chat lines and on
their nameplates wherever they are, not only once they speak or come near.
To keep admins unmarked, add `[admin_tag]` with `enabled = false` before
starting the new server, or have each admin type `/tag off`.

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `admin_tag.enabled` | boolean | true | true/false: admins' lines show a tag. With false there are none, and `/tag` says so. | `false` |
| `admin_tag.text` | string | `"Admin"` | The word in the tag, 1-16 characters on one line. | `"Dev"` |
| `admin_tag.color` | string | `"red"` | `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `pink`, `white`, `grey`, or `"#rrggbb"`. | `"#3080ff"` |
| `admin_tag.brackets` | boolean | true | true: `[Admin]`. false: `Admin`. An admin's `/tag brackets on` or `off` changes it for every admin and is kept over this; `/tag brackets default` goes back to it. | `false` |
| `admin_tag.bold` | boolean | false | true: the tag is bold (the plain text overlay, without the browser helper, shows the colour only). | `true` |

## Settings for scripts (convars)

Two optional tables hold the settings your FiveM-style resources read with
`GetConvar`, `GetConvarInt`, `GetConvarFloat` and `GetConvarBool`, and your
`.luau` server scripts with `convar.get` (see the
[reference](../modding/reference.md)), so a setting needs no code edit. Each
key is a name and each value is text, a number or true/false, kept as text.
The tables are read at start: change them, then restart. In either table a name
that is empty, over 64 characters or has anything but letters, digits and
`_ . : -`, a value over 1 KiB, or more than 256 keys stops startup.

- `[convars]` is for **your server's scripts only**. Nothing in it is ever sent
  to a player's game, whatever its name: a script running in a player's game
  that asks for one of these names gets its own default. Put a database
  password, a webhook address or a key here, such as `mysql_connection_string`.
  Settings copied over from a FiveM `server.cfg` by name belong here.
- `[convars_players]` is for settings a player's game may read as well. **Every
  player's game is sent all of them** with each FiveM-style resource's files,
  whether or not that resource reads them, and a player can read what their
  game was sent. Put nothing private here. A name starting with `sv_` (any case)
  stops startup here, and so does a name that is in both tables: the message
  names the setting, never its value.

The server's scripts read both tables, and that means every server resource
you run, not only the one a setting is meant for: as in FiveM, any of them can
read any name in `[convars]`. Only install resources you trust with those keys.

**When you upgrade:** without either table every `GetConvar` call gives the
script's own default, as before, and nothing else changes. A resource that
only runs here (its `resource.toml` and `.luau` scripts, not an `fxmanifest.lua`
one) has no `GetConvar`: its server scripts read the same tables with
`convar.get`, and its scripts in a player's game read neither.

One name is read by FasterMP itself: `real_target_resources = true` in
`[convars_players]` lets an ox_target, qb-target or qtarget written for FasterMP
answer its own exports once it has started. Leave it out with FiveM's own
ox_target, which can't work here ([reference](../modding/reference.md#ox_target-and-qb-target-exports)).

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `convars` | table | empty | Names to text, number or true/false values, as above. Read by the server's scripts only; never sent to a player's game. | `mysql_connection_string = "mysql://user:password@localhost/db"` |
| `convars_players` | table | empty | Names to text, number or true/false values, as above. Read by the server's scripts and sent to every player's game. A name starting with `sv_`, or one also in `convars`, stops startup. | `shop_name = "Corner Store"` |

## The console's tools

The optional `[console]` table: who may use each family of the F9 console's
tools. Each is `"all"` (every player, the default: as before), `"admin"` (the
keys in `admins.txt`, as for `/kick`) or `"off"`. Everyday commands and reads
(`players`, `objects`, `report`, `nui status`, `ride`) always stay open.

The server refuses a closed `share` and `drop` itself, whatever the game
says, and nobody drops a car a server script made (`spawn_car`), whoever
drives it. The other families run in the player's own game, which refuses
them when the server says so: a changed game could still use them on its own
screen, but nothing of theirs reaches the server. A player made an admin
while playing gets the console's tools at their next join. Scripts read it
with `console_access(id)` on the server and `console_access()` on the client.

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `console.cars` | string | `"all"` | `car`, `share`, `directcars`, `drop`. The server refuses `share` and `drop` itself. | `"admin"` |
| `console.people` | string | `"all"` | `spawn`, `clone`, `walker`, `find`, `walk`, `stop`, `obey`, `health`, `del`. | `"admin"` |
| `console.moves` | string | `"all"` | FasterMP's own `tp` (a resource's `/tp` keeps its own rules) and `spawnpoint`. | `"admin"` |
| `console.code` | string | `"all"` | `eval`, `execute`, `nui press`. | `"off"` |
| `console.tests` | string | `"all"` | `loopback`, `fakelook`, `marker`, `notice`. | `"admin"` |

## How far the server syncs ([sync])

The optional `[sync]` table. The defaults suit most servers.

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `sync.distance` | number | 400 | 50 to 2000 (m). Players are sent the movement of others, and of shared cars and people, this far. Games draw others up to 450 m. Shorter saves upload where many stand together. A script can set another for one player or one car (`set_player_sync_distance`, `set_object_sync_distance`). Anything else stops startup. | `300` |
| `sync.street_scope` | number or boolean | true | Whether a game is told only of the street cars and people near it (the sync distance and 50 m more, until 200 m past it), instead of all of them in the zone. A number: from that many players on. true: always. false: never. Players' and scripts' own cars are always told to the whole zone. Games of any version understand it. | `64` |

With more than 256 players in, a player's place is told to those farther than
the sync distance less often than once a second (at 512 every two seconds, at
most every eight): that is what the map marks and `/tp` go by.

## Discord

The optional `[discord]` table. Without it, a player's Discord shows SixM and
never your server. With your own Discord application, your client scripts can
show your server's name and their own words on the profiles of players here
([`discord.presence`](../modding/reference.md#client)). Make the application in
Discord's developer portal; its name is what profiles show, and its Rich
Presence art assets are the images scripts can name. Only players who turned
on **Let servers show their own status on Discord** (off by default) show it;
the others show SixM's words, or nothing if they turned Discord off. Older
games ignore it.

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `discord.app` | string | unset | Your Discord application ID (digits). Anything else stops startup. | `"1374503052933075015"` |

## A welcome message and your own blocked names

`welcome` is one line of up to 160 characters, for example
`"Welcome, {name}! Join our Discord."`. Only the new player reads it, in the
chat, each time they join. `{name}` becomes their name. It needs the stock chat.

To block more names than FasterMP already does, make a file `names.txt` beside the
settings file with one word per line (letters and digits, what follows a `#` is
ignored), then set `name_filter = true`. A name with one of these words is
refused, and the player can choose another.

- Whole words only: `test` blocks `test` and `My_Test`, but not `contest`.
- Capitals, repeated letters and digits used as letters count as the same:
  `test` also blocks `T33ST`.
- If the filter is on and the file is missing or has a mistake, the server
  doesn't start and says why.

In the server window, `rules` shows what is on, and `rules reload` reads both
again without a restart. With a mistake in them, the old ones stay. Players who
are already here are not affected.

### Resource database
Optional [database] settings and limits: [database guide](../modding/database.md).

## Web requests from scripts ([network])

Without `[network]`, your server's scripts reach nothing on the network:
`http.request` and `PerformHttpRequest` fail with status 0, and `ws.connect`
with an error. With it, they reach only the hosts you list, for web requests
and WebSockets alike. Scripts in a player's game never get any network, and
resource pages are offline unless both the server asks for destinations under
`[network.pages]` and each player has approved the exact request locally. For
modders, the [network guide](../modding/network.md) shows how server scripts
use network access.

```toml
[network]
allow = ["discord.com"]

[network.resources]
panel = ["api.example.com"]
bridge = ["127.0.0.1:4000"]
```

- `allow` is for every resource.
- A host under `[network.resources]` is only for the resources that list it.
- A resource may reach both: all of `allow` plus its own. Nothing needs to be
  written twice. Here `panel` reaches `discord.com` and `api.example.com`,
  `bridge` reaches `discord.com` and `127.0.0.1:4000`, and every other
  resource only `discord.com`.
- The same host and port in `allow` and under `[network.resources]` stops
  startup, and the message names it.
- The name under `[network.resources]` is the resource's folder name. A name
  no resource has is not an error: check the spelling if a resource is
  refused.

**An entry is a host and a port.** Write the port, or a scheme that gives it:

| Entry | Frees |
| --- | --- |
| `discord.com` | `discord.com`, port 443 |
| `api.example.com:8443` | that port only |
| `https://api.example.com` or `wss://api.example.com` | port 443 (for both https and wss) |
| `http://192.168.1.5` or `ws://192.168.1.5` | port 80 (for both http and ws) |
| `127.0.0.1:4000`, `localhost:4000`, `[::1]:4000` | that address and port |

The scheme only gives the port: `https://api.example.com` also lets a script
open `wss://api.example.com`. Only `http`, `https`, `ws` and `wss` are taken;
another scheme stops startup. Names are compared in lowercase.

**Public hosts are always encrypted.** A script reaches a host on the internet
only with `https://` or `wss://`, and its certificate must be valid. An
unencrypted entry for a public host, such as `http://example.com`, stops
startup. Each `https://` request and `wss://` socket does a full TLS
handshake: the server keeps no session tickets, because a host chooses their
size and they would stay in memory outside `queued_bytes`. Unencrypted `http://` and `ws://` work only to your own machine and
local network, and only to addresses you list word for word.

**Your own machine and network need their address.** `localhost`, `127.0.0.1`
and private addresses (`192.168.x.x`, `10.x.x.x`, `fd00::...`) are reached only
when an entry names that address and its port. A public name that leads to a
private address is refused: a script can't reach into your network through a
name. A name is looked up once per request, and only the addresses checked are
connected to. `localhost` and `127.0.0.1` are different entries.

**No paths, no wildcards.** An entry such as `https://example.com/panel/` stops
startup, and `*.example.com` is not taken. To let different resources reach
different services, give each service its own port or host name. For example,
behind a reverse proxy on this machine, with services on 3001, 3002 and 3003:

```toml
[network]
allow = ["127.0.0.1:3003"]          # every resource

[network.resources]
panel = ["127.0.0.1:3001"]          # only panel
bridge = ["127.0.0.1:3002"]         # only bridge
```

Redirects to the same origin (scheme, host and port) are followed, at most 5,
and each one is checked like the first request. A script only follows a
redirect to another origin when it asks for that (`redirect = "follow"`), and
then the `Authorization` and `Cookie` headers stay behind. A redirect from a
public host to a local or private address is always refused, so a host you
allow can't steer a request to the services you listed for direct use. A WebSocket never follows a redirect: it fails instead.

**Page requests need each player's approval: `[network.pages]`.** A resource
can ask to show external pictures, audio, video or an HTTPS frame such as a
YouTube player:

```toml
[network.pages]
my-phone = ["www.youtube.com", "*.googlevideo.com", "*.ytimg.com"]
```

This list is not authority. A current game shows the request in FasterMP's
trusted F9 console with this server's certificate fingerprint, the resource
and every destination. It intersects the request with the player's local
`nui-network-approvals.json`; without an exact matching server, resource and
canonical host or wildcard entry, the page stays offline and its bundled
HTML, scripts and assets still work. A server page, join event or legacy
bundle entry cannot answer the request. Traffic comes from the player's
connection and exposes the player's public address to the approved service,
not the server's address.

Page entries are host names or `*.` and one suffix, at most 32 per resource.
They are always public HTTPS on port 443; addresses, `localhost`, paths and
ports stop server startup. A wildcard covers subdomains only. The Windows
helper keeps the existing public-address check after DNS and isolates each
networked page in its own browser view. Native Linux pages remain offline.
Older games do not recognise the versioned request and load the page offline.
Removing or changing the request restarts that resource page and closes its
existing external tunnels; stopping the resource or changing server does the
same. A resource can have FasterMP put the question to the player with
`RequestNuiNetwork()`. See [NUI: external media and embeds](../../NUI.md#external-media-and-embeds)
for that, and for the player's local approval and revocation steps.

**WebSockets** (`ws.connect`) take only text messages. A binary message
closes the socket (code 1003), and so does one larger than `message_bytes`
(1009). The server pings a socket after 20 seconds of quiet and gives it up
after 60 seconds without any answer. A script that is slow to read doesn't
lose messages: the server stops reading from that socket until the script
catches up. Stopping or restarting a resource closes its sockets.

The server window says once when a resource first connects to a host, and
once when a host is refused for a resource, with the reason. Once means once
while the server runs: restarting the resource doesn't say it again.

Limits, each for one resource unless it says otherwise. A request over one
fails with status 0, a socket with an error. The whole server has at most 128
requests and 64 WebSockets open at once.

Local and private addresses have rates of their own (`local_per_second`,
`local_messages_per_second`). They are your own services, such as a game core
next to the server, and may be asked far more often than a host on the
internet, which a script that runs away must not flood. The
[network guide](../modding/network.md#your-own-service) has measured numbers.

| Key | Type | Default | Allowed values and effect | Example value |
| --- | --- | --- | --- | --- |
| `network.allow` | list | empty | Entries every resource may reach, as above. | `["discord.com"]` |
| `network.resources` | table | empty | `[network.resources]`: a resource name to the entries only it may reach. | `bridge = ["127.0.0.1:4000"]` |
| `network.pages` | table | empty | `[network.pages]`: resource names to public HTTPS hosts their pages request. Every player denies them until a matching local approval; at most 32 canonical hosts or wildcards each. | `phone = ["www.youtube.com", "*.googlevideo.com"]` |
| `network.open` | number | 16 | 1 to 128. Requests one resource may have open at once: requests a second × the seconds one takes. Each counts 1112 KiB of `queued_bytes` while it is open. More than that wait in line for a free connection, in call order, within `timeout_ms` from the call; at most 256 of a resource are under way or waiting. All resources together have 128 open, given in the order they are asked for. | `8` |
| `network.per_second` | number | 10 | 1 to 5000. Requests one resource may start in a second to hosts that are not local or private. | `5` |
| `network.local_per_second` | number | 1000 | 1 to 5000. Requests one resource may start in a second to local and private addresses. | `2000` |
| `network.request_bytes` | number | 1048576 (1 MiB) | 1024 to 67108864. The most a request may send: address, headers and body. For a WebSocket, its opening: address and headers. The headers alone are at most 64 KiB, whatever this is. | `65536` |
| `network.response_bytes` | number | 4194304 (4 MiB) | 1024 to 67108864. The most of a reply's body taken; a larger one fails. | `1048576` |
| `network.timeout_ms` | number | 30000 | 1000 to 300000. The longest one request may take, all of it: finding the host, connecting, redirects and the reply. For a WebSocket, the longest opening it may take. | `10000` |
| `network.sockets` | number | 4 | 1 to 16. WebSockets one resource may have open at once. | `2` |
| `network.message_bytes` | number | 65536 (64 KiB) | 1024 to 16777216. The most one WebSocket message may hold, sent or received. A larger one to send is refused; a larger one received closes the socket. | `1048576` |
| `network.messages_per_second` | number | 50 | 1 to 20000. WebSocket messages one resource may send in a second to hosts that are not local or private, all those sockets together. | `20` |
| `network.local_messages_per_second` | number | 10000 | 1 to 20000. WebSocket messages one resource may send in a second to local and private addresses, all those sockets together. | `20000` |
| `network.send_queue` | number | 1024 | 1 to 1024. Messages waiting to go out on one WebSocket: what a script sends in one go has to fit. When it is full, `send` returns `false`. | `256` |
| `network.queued_bytes` | number | 33554432 (32 MiB) | 65536 to 1073741824. The bytes one resource may have in memory for the network, each counted for as long as it is in use. An open request: 1112 KiB for its connection (what the HTTP and TLS code may buffer at the limits the server sets) until the connection is gone, and its headers and body until the reply's head is in. A WebSocket, from `ws.connect` until it has closed: 384 KiB + the larger of 448 KiB and 7 × `message_bytes` + 202 KiB (1034 KiB by default), for its connection and the messages being read and written. Replies (headers and body) and messages not yet handed to its scripts, and messages not yet sent, at their size and 64 bytes each. A request that waits in line for a free connection: its headers, body and 8 KiB; all that wait may take what `queued_bytes` has beyond the least below (about 6 MiB with the defaults; with exactly the least, no request can wait and one over `open` is refused), and on the whole server what `server_queued_bytes` has beyond its least. When it is full, replies and messages wait to be read (the other side waits), and a new request, WebSocket or `send` is refused. Must be at least `open` × 1112 KiB + `sockets` × the WebSocket's count + `response_bytes` + 200 KiB, so a reply always fits in the end: about 25.6 MiB with the defaults. These counts are upper limits: a test measures them against the allocator, and an idle WebSocket really takes about 20 KiB. The start says the number when it is too small. | `67108864` |
| `network.server_queued_bytes` | number | 268435456 (256 MiB) | 65536 to 4294967296. The same for all resources together. Must be at least `response_bytes` more than `queued_bytes`, and than the same sum for the server's 128 requests and 64 WebSockets: about 211.8 MiB with the defaults. The `response_bytes` are set aside for the one reply that may be copied at a time while it is read. | `536870912` |

The settings are read at start: change them, then restart.

## Optional game mode

Add `optional = ["online"]` at the top level of `server.toml` and restart for
[FasterMP's public game mode](../../apps/sixm-server/optional/online/README.md).
A release already contains it. No copying is required. Before enabling it on
an older server, follow the migration steps there and disable overlapping
resources. Existing host folders are not removed or disabled automatically.

The default is `optional = []`. Init never installs the mode. A listed server
writes it to `resources/online/` at startup, even when enabled on the same build.
Edited files stay in place; updates are offered in `resources/.new/online/`.

With Online, the game's own money is Online's: its bank (BuckMe) is the
account and its cash in hand the pocket, so the game's shops, ATMs, pumps,
fences and car sales can be switched back on: what they take or move is
booked on the server, and what they pay only with `GAME_MONEY.earn = true`
in Online's `config.luau` ([The game's own money](../../apps/sixm-server/optional/online/README.md#the-games-own-money)).
Turn them on with these parts set off:

```toml
[empty_world_parts]
hide_cash = false
block_shops = false
block_atms = false
block_rentals = false
block_world_systems = false
block_lockon = false
```
The optional update record and backup are separate in `resources/.optional/`.
With `update_resources = false` only missing files are added. Remove the entry
and restart to leave the folder and data untouched and disable the reserved
name, including manual starts and refresh.
