# FasterMP commands

Press **T** and start with a slash for chat. In **F9** type FasterMP's own commands
without a slash or prefix. For example, `/players` asks the server; `players`
shows your client's view. While you're on a server, F9 takes its commands too:
with a slash as in the chat (`/players`), or without one when FasterMP has no command of that
name. The answer comes where the server sends it, usually the chat. Off a
server a slash changes nothing. `tp` follows the server's rule for the console's movement tools, typed either way,
unless a resource has a `/tp` of its own. In a runner console that routes mod commands,
use `mod sixm players`. Square brackets below mean optional; replace words
like `id` with a value. See [playing](playing.md) for the keys.

In the chat, **Tab** completes the command you're typing, a player
by name (inserting `#id` for `/tp`, `/move`, `/w`, `/whisper` and `/msg`), a command's own values (`/weather r` gives `/weather
rain`), and the command after `/help`; press it again for the next match. `/help tp` says how a command is typed and what each of its
values means.

## Chat

Anyone can use these with the corresponding [stock resources](../../apps/sixm-server/resources)
running, except the **admin** rows. A server can add, remove or replace
resources. FasterMP handles settings, rebinds and teleport before asking
scripts; running client scripts get the next chance, then the server.

| Chat command | Arguments | Effect |
|---|---|---|
| `/help` | `[command]` | Show chat controls and every command you can use; with a command, how to type it and what its values mean. Admins see the admin commands too. |
| `/clear` | none | Clear local chat lines, not the server log. |
| `/me` | `action` | Send an action to everyone. |
| `/l` | `text` | Speak within 40 m in your zone. |
| `/near` | `text` | Same as `/l`. |
| `/w` | `#id text` | Whisper through the server. A single-word name also works. |
| `/whisper` | `#id text` | Same as `/w`. |
| `/msg` | `#id text` | Same as `/w`. |
| `/r` | `text` | Reply to your last whisper partner, including someone you wrote to. |
| `/say` | `text` | **Admin:** broadcast as the server. |
| `/time` | `21:30`, `freeze`, `run`, or nothing | **Admin:** set, stop or restart the clock for everyone, or show it. |
| `/weather` | a name and optionally `now`, `cycle`, `none`, or nothing | **Admin:** change the weather for everyone, or show it. `cycle` lets it change by itself. |
| `/trafficclean` | `on`, `off`, `set <name> <number>`, `reset`, or nothing | **Admin:** keep busy streets moving: clear stuck traffic and abandoned cars where no player is, and thin traffic when the server is busy. Off until turned on. See [busy streets](../hosting/admin.md#busy-streets). |
| `/tag` | optional `#id` first, then `on`, `off`, `text word`, `colour name` or `#rrggbb`, `bold on`/`off`, `reset`, `brackets on`/`off`/`default`, or nothing | **Admin:** your own tag before your name in chat and on your nameplate, as `[Admin] Ann`: show or hide it, change its word, colour or bold, or go back to the server's tag (`[admin_tag]` in server.toml). With `#id` first, another admin's (`/tag #5 colour green`); they are told. `brackets` is for every admin's tag at once; `default` goes back to server.toml's. Kept for next time. |
| `/ban` | `#id [length] [reason]` | **Admin:** remove a non-admin and refuse their current key, and their Fluxer account where the server requires Fluxer. With a length first (`30m`, `12h`, `7d`, up to `3650d`) the ban ends by itself. Any other word there, `1w` included, is part of the reason, and the ban stays until `/unban`. |
| `/whitelist` | `[on/off/add/remove/refused/after number]` | **Admin:** manage invitations privately. |
| `/bans` | `[after number]` | **Admin:** private list of bans. |
| `/unban` | `number` | **Admin:** remove a ban by its list number. |
| `/kick` | `#id [reason]` | **Admin:** disconnect a non-admin. F3 Admin asks for confirmation; chat acts immediately. |
| `/announce` | `message` | **Admin:** send a public chat notice labelled "An admin" (1-160 characters). |
| `/players` | none | List names and IDs across zones; nonzero zones are marked. |
| `/roster` | none | Toggle the session player list. |
| `/goto` | `#id` | **Admin:** visit a non-admin in main Free Roam. |
| `/bring` | `#id` | **Admin:** invite a non-admin over. Use only on trusted hosts: scripts can accept for you. |
| `/spectate` | `[#id]` | **Admin:** watch a player unseen: nobody sees or hears you, and your camera follows them however far. `/spectate` alone stops and puts you back where you stood. Also on the F3 Admin page. |
| `/god` | `[on/off]` | **Admin:** god mode for yourself: your character can't be hurt, and switching it on heals you to full health. `/god` alone switches it; chat says whether it is on. It goes off when you leave or stop being an admin. |
| `/kill` | `[player/@s/@a/@p/@r]` | Kills your own character (not in story mode or during a race). **Admins** may name others: a name, the start of one, or `#id`; `@s` is you, `@a` everyone, `@p` the nearest other player, `@r` anyone at random. When an admin kills someone else, chat tells everyone in yellow: "An admin has killed Ann with magic." |
| `/clearwanted` | none | **Admin:** clears your own wanted level, as a respawn does: police leave you for a few seconds so the chase ends. Free roam only. (Clearing heat too is off for now.) |
| `/neverwanted` | `[on\|off]` | **Admin:** never wanted for yourself: police ignore you, your stars stay at 0. No value switches it. Held in free roam only; off when you stop being an admin or leave. |
| `/acceptbring` | `#id code` | Accept the exact invitation in chat. Travel on foot or as a solo driver. |
| `/zone` | `[#id] [number]` | **Admin:** show your zone or move yourself or a player by number (0–999). Main is 0; 1 is reserved for story players, who cannot switch to other zones here. |
| `/tp` | nothing, `#id`, `name`, `@p` or `@r` | Nothing: go to your waypoint on the pause map (see [map marker and meeting friends](#map-marker-and-meeting-friends)). Otherwise teleport near a visible player: `@p` is the nearest, `@r` anyone. A server can turn either off. |
| `/tp` | `who to` | **Admin:** request moves without consent. Both values must be explicit: `#id`, `@p` (nearest, possibly yourself), `@r` (random other player), `@a` (group, first only) or `@s` (you, second only). Examples: `/tp #2 #4`, `/tp @a @s`. Names and `/tp player #5` remain visits. Admins aren't moved unless you add `--force` (`/tp @a @s --force`); both must be alive in main free roam. A moved player in a car gets out first. |
| `/tp` | `x y z` | **Admin (by default):** go to a place in the game's units. X and Y run across the map and Z is height, as on the map and in scripts. `~` is where you are, and `~10` is 10 more, so `/tp ~ ~ ~100` takes you 100 up and you fall from there. You go at once, with no sky camera, and the car you drive alone comes with you. `/tp 1000 100 30` goes to exactly that spot; you are not put on the ground. Each value must be under 100000. A server can let everyone use it, or nobody. |
| `/pos` | none | Shows where you are: X, Y and Z in the game's units (Z is height) and the way you face, written as `/tp x y z` takes it so you can come back later. Anyone can use it; only your own place is shown. It is also written to the log as `pos x y z`. |
| `/move` | `who to` | **Admin:** the same as `/tp who to`, which runs it. |
| `/tpwp` | none | Older games: travel to your marker. New games: use `/tp`. |
| `/meet` | `[#id, go or off]` | Invite everyone in free roam, or one player, to your marker; accept or decline. |
| `/blips` | `[on/off/status]` | Toggle, set or check local player radar markers. |
| `/radio` | `[on/off]` | With the `radio` resource, on a server with its own radio station: tunes the car you drive to it, or off it (alone it switches). Also in F3 under Radio while you sit in a car. Everyone in the car and around it hears it, fading out over about 25 m; picking a station on the game's radio wheel tunes it away. `serverradio off` keeps it silent for you. |
| `/station` | none | **Admin:** how the server's radio station is doing: playing, idle (nobody listening), waiting (and why), and how many hear it. |
| `/race` | `[join, leave, list or status]`; whoever opened the race also `start, end`; admins also `new, edit, cp, undo, car, time, weather, ghost, solid, air, organizer, save, delete, start, end` | Join a car race, or define one. See [races](#races). |
| `/weapon` | `[kind or name]` | List kinds, list a kind (`/weapon tools`) or choose by name or unique fragment (`/weapon fishing-rod`). All of them are in F3 under Weapons. Admins by default. Alive, on foot, in free roam. Wait three seconds between requests. |
| `/car` | `[model]` | Request a shared car. Default `tulip` or use a nonzero hex model hash (up to 16 digits). One per player; wait three seconds between requests (admins don't wait). |
| `/crew` | `create <name>`, `invite <id>`, `join <name>`, `leave` or `kick <id>` | Crews of up to 12: crew-mates can't hurt each other, on foot or in a car with only the crew in it, and see each other on the map. |
| `/c` | `<text>` | Talk to your crew. |
| `/turf` | admins also `add <metres> <name>`, `remove <name>` | Who holds which turf. A crew takes one by holding it 60 s. |
| `/sprint` | `[join or leave]` | A quick race from where you stand to your map marker (0.4-8 km). Players near you can join for 30 s. |
| `/passive` | `[on/off]` | You can't hurt players and they can't hurt you. Goes on after 10 s, unless you hit a player meanwhile; refused within 60 s of hitting one. Off at once. |
| `/safezone` | `add <metres> <name>`, `remove <name>` or `list` | **Admin:** zones around where you stand where no player can hurt another, marked on everyone's map. |
| `/pvp` | `[on/off]` | **Admin:** whether players can hurt each other on this server. |
| `/event` | admins also `on/off`, `now [race/meet/bounty]`, `every <minutes>`, `spot add/remove/list` | What event is on and when the next comes: races, car meets and bounties, marked on the map. Off until an admin turns them on. |
| `/fix` | none | Repair the car you drive. Stop first. Admins only, unless the host opens it to everyone. |
| `/flip` | none | Turn your overturned car upright. Same rule as `/fix`; nobody may stand right beside it. |
| `/dv` | none | Remove your `/car` vehicle. |
| `/ped` | `[reset]` | Open or close the F3 main menu: Vehicles, Characters, pages of other resources, players nearby, settings and controls. Every row is a button. **Find by name** in Vehicles and Characters narrows the list letter by letter; pick a name to use it or pin it for this session (up to eight cars and eight characters). Browser menus also offer larger text. Ping is yours, not each player’s. A request is not a confirmed spawn; `reset` restores your character model. |
| `/anime` | nothing, `stop`, or `<dictionary> <clip>` | Animation viewer, with the `anime` resource. Nothing: open or close a window on the right of the screen with the game's animations: its scenarios (about a thousand, by group: sitting, dancing, smoking...) and clips. A search over names, groups and hashes, tabs for each group, **Favourites** (kept on the server for you) and **Typed**. Up/Down choose, Enter plays it on your own character, Esc closes; the mouse works too. A scenario can start with or without its intro; a clip plays in a loop or once, with a duration, stopping when you move, a prop in hand. **Copy code** copies the line of script that plays it (`anim.scenario(...)` or `anim.play(...)`) and puts it in your chat and console. While the window is open a camera shows your character from the front: turn it with Q and E or the buttons, closer or farther with + and -. Closing gives the controls and camera back and stops the animation. `stop` ends it; `<dictionary> <clip>` plays any clip by its names without the window. Others see it as they see you move. The server chooses English or French and can keep it to admins (`config.luau`); without FasterMP's browser window (WebView2) only the typed form works. |
| `/settings` | none | Open FasterMP settings. |
| `/rebinds` | none | Open the controls page. |
| `/voice` | none | Open voice settings. |
| `/voicerange` | `whisper`, `normal` or `shout` | Change speaking range. |
| `/voicemutes` | `id?` | **Admin:** list active local voice mutes, or mutes involving one player ID, and the players staff muted for everyone. |
| `/voicemute` | `#id [reason]` | **Admin:** mute a player's voice for everyone: the server passes on none of it, by distance, channel or radio. They're told, with the reason. Leaving and joining again doesn't lift it (for a player with no key, it lasts only until they leave, and the reply says so); it lasts until `/voiceunmute` or until the voice resource restarts. |
| `/voiceunmute` | `#id` | **Admin:** let a player muted with `/voicemute` be heard again. |
| `/prices` | none | With the `wallet` resource, in free roam: writes every item the game's shops sell for cash, with its item hash and price, to `prices.txt` in FasterMP's folder (`%LOCALAPPDATA%\larp\mods-data\sixm`), for a server's price list. `/prices <item>` shows one item's price in chat. Only your own game. |
| `/bug` | `description` | Save a report on the server (first 300 characters, one per 20 seconds; admins don't wait); see [privacy](privacy.md). |
| `/bugs` | none | **Admin:** print up to ten latest reports in the server console, not in chat. |

## F9: everyday use

The [FasterMP console](../../mods/sixm/src/lib.rs) is local. None of its
built-ins needs a server admin role, unless the server keeps a family of its
tools for its admins or turns it off (`[console]` in
[server.toml](../hosting/server-toml.md#the-consoles-tools)): cars (`car`,
`share`, `directcars`, `carcount`, `drop`), people (`spawn`, `clone`, `walker`, `find`,
`walk`, `stop`, `obey`, `health`, `del`), moves (FasterMP's own `tp`,
`spawnpoint`), code (`eval`, `execute`, `nui press`) and tests (`loopback`,
`fakelook`, `marker`, `notice`). The console then says so in one line.
Commands that use a session, resource,
game character or runner feature need it available. Server rules still
apply, including permissions on commands sent through `execute`.

| Console command | Arguments | Effect |
|---|---|---|
| `help` | none | Short built-in list, not this full reference. |
| `rules` | none | Show FasterMP's basic rules. |
| `lang` | `[code/auto]` | Show the language FasterMP and the server's resources use for you, and where it comes from; `lang fr` (or `de`, `pt-BR`...) chooses one and keeps it, `lang auto` follows the game's again. Also in F8 > Settings > General. |
| `name` | `[new name]` | Show or save the name for next connection. `name unnamed` reopens setup; close F9. |
| `menu` | `[open/close/classic/enter/switch]` | Toggle browser, open or close it, open classic view, choose the highlighted entry or confirm its mode switch. |
| `site` | `[url]` | Show or set the server list source. Use a trusted HTTPS list. |
| `streams` | `[download CODE/without CODE/cancel]` | Show what the server offers to download, with size, speed and time left; allow it, refuse it or stop it. Use the code shown. The server browser (F8) asks the same with buttons when a server offers files. |
| `servers` | none | Fetch or show the numbered list. |
| `join` | `number` or `host:port fingerprint` | Join by list number or with a trusted 64-hex-digit server fingerprint. |
| `connect` | `invite` or `host[:port]`, then `story` (optional) | Connect directly. From story mode it goes online first (loads your last save), since story players see none of the free-roam ones; add `story` to join in story mode. |
| `autojoin` | `[on/off]` | Show or change whether to rejoin at startup. |
| `discord` | `on` or `off`, `servers on` or `servers off` | Shows FasterMP on your Discord profile, or stops. On unless you turn it off. `servers on` lets a server with its own Discord application show its own status there; off unless you turn it on ([privacy](privacy.md#discord)). |
| `disconnect` | none | Leave and clear the remembered server. |
| `reconnect` | none | Leave and join the same server again, with the same certificate pin. After a dropped connection, the server joined last. Nothing of the old session is kept, as when joining another server. |
| `quit` | none | Close the game, as the cross of its window does. The server is told you left. |
| `story` | `[on/off]` | Check mode, switch to story (on) or free roam (off). Switching loads your last save. |
| `save` | `[new/own]` | Check which save free roam started from. It starts afresh from the save FasterMP brings every time it loads, and keeps nothing it saves. `own` starts it from a copy of your story instead, each time; `new` goes back to the save FasterMP brings. |
| `players` | none | Show your session and visible players, including each one's round trip to the server when known (the server sends them every 3 s; an older server's are measured by pinging). |
| `peoplestate` | none | Show the game's counts of people and of requests that wait, for a report about invisible players. |
| `pause` | `[status/trace]` | Show whether the world keeps running behind the pause menu, the game's pause tokens and clock, or the last calls for a pause token (`trace`), for reports about pausing. |
| `ping` | `[id]` or `all` | Ping players through the server, default all. On an older server, `players` then shows the result. |
| `tp` | `#id` or `name` | Move near another visible player. |
| `tex` | `pick`, `replace`, `clear`, `name`, `held` | Experimental texture tools. They need a runner with the texture override patch. `tex pick` finds a world texture's id by colouring what is on screen, and you answer with the colour your thing shows. `tex replace <id> <file.bmp>` shows your picture on it, for you only, and `tex clear <id>` gives it back. The id can also be the texture's name or its `0x` hash; `tex name <name or hash>` shows both. `tex held` says how many textures are painted, how much picture memory that keeps, and what still waits on the runner. |
| `skycam` | `[on/off/test/sound/clear/stop]` | Show or change the sky camera: a teleport of 150 m or more, or a switch from one server to another, shows the view rising into the sky, crossing over and dropping back onto you, with the game's own switch sounds. A teleport under 1 km only goes partway up, and is quicker. Only a server's admin can turn it off (saved, and only for when they are an admin): their long teleports then hold the view still and cut to them at the other end. `test` shows it where you stand; `sound name` plays one of the switch's sounds (`In`, `Out`, `Hit_1`, `Hit_2`, `Camera_Move`, `close_range`); `clear` turns every screen effect off; `stop` gives the game's camera back at once. |
| `killcam` | `[on/off/test]` | Show or change the killer camera: when another player kills you, the view turns to them, head and shoulders with their nameplate, for about 4 s and before you respawn. On unless you turn it off (saved). `test` shows the nearest player. |
| `ride` | none | Ask to enter another player's vehicle as a passenger. |
| `settings` | none | Open settings. |
| `rebinds` | none | Open bindings. |
| `bind` | `[action key]` | List bindings or save a keyboard change. See [action IDs](playing.md). |
| `ui` | `size [percent]` | Check or change the egui scale (50–250%). |
| `nameplates` | `[perf]` | Say whether other players' names are shown (or hidden by the server) and how far. `perf` says what they cost over the last 5 seconds: milliseconds a frame, and calls into the game. |
| `voice` | `[status/on/off/diag]`, `hotmic [on/off]`, or `mute id`, `unmute id`, `volume id [0 to 2]` | Needs voice resource. Check devices, enable/disable, run a 30-second server diagnostic or mute/unmute a player locally. `volume 12 0.3` sets how loud you hear player 12, for you alone and until you leave (1 is as they are; without a number it says what is set). `hotmic` lets you talk without holding a key (without `on` or `off` it switches over): off by default and saved. Nearby players hear you when you speak, also while a menu is open; it pauses while the game isn't in front. The HOT MIC mark on screen changes to SENDING while your voice goes out. |
| `serverradio` | `[on/off/status]` | Whether servers' own radio stations play for you (on by default). `off` is kept (as `server-radio-off.txt` in the mod's data folder) and stops the sound at once; your game then doesn't ask servers for it from the next join, and `/radio` can't tune. `SIXM_SERVER_RADIO=0` in the environment keeps it off too. |
| `sounds` | `[on/off/status]` or `volume 0..100` | Whether sounds a server's scripts play (its own `.opus` files) play for you (on by default), and how loud. `off` is kept (as `server-sounds-off.txt` in the mod's data folder) and stops them at once; your game then doesn't download servers' sounds from the next join. The volume is kept too. `SIXM_SERVER_SOUNDS=0` in the environment keeps them off. |
| `talkface` | `[on/off/status]` | Whether the mouths of players who talk on voice move, your own too (on by default). Their face plays the game's own talking clips while their voice comes in; it goes back to its usual look a few seconds after they stop. Each game sees this from the voice it hears: nothing more is sent. `off` is kept (as `talking-faces-off.txt` in the mod's data folder). |
| `textures` | `[on/off/status]` | Whether your game takes the textures a server sends in place of the game's own (on by default, and asked about before each download). The game reads them with its own code after FasterMP has checked only their header, so turn them off if you join servers you don't trust. `off` is kept (as `server-textures-off.txt` in the mod's data folder): your game then downloads no textures, and doesn't join a server that requires them. Ones the game was already given stay in use until you restart it. `on` counts from the next join. `SIXM_SERVER_TEXTURES=0` in the environment keeps them off. |
| `console` | `[open/close]` | Show status and recent lines, open or close F9. |
| `execute` | `command arguments…` | Run a slash command, e.g. `execute players`. |
| `update` | `[check/now]` | Show build and status, check for updates or explicitly request installation. |
| `reports` | `[on/off]` or `fatal on/off` | Check or change ordinary crash sharing. Fatal metadata is a separate opt-in while connected; see [privacy](privacy.md). |
| `report` | none | Request a manual flight recorder upload to the current server, even with automatic reports off. Not a crash toggle. |

## F9: world and diagnostics

For testing, not required to play. Use a private test session with the
host's permission. These commands are available to any client under the
same rules as above. Some change the world or run code. Don't paste
commands you don't understand.

| Console command | Arguments | Effect |
|---|---|---|
| `objects` | none | Inspect shared objects and their IDs. |
| `slowtime` | none | Show whether the game's menus, scripts, the focus ability and the camera (as when you die) are kept from slowing time (on a server only) and how often they have been, for reports about slow motion. |
| `crashcam` | none | Show whether a car crash's crash camera is kept off (on a server only) and for how many frames it has been, for reports about the camera. |
| `guards` | none | Show how often each of FasterMP's counting crash guards took over in this game (the game would likely have crashed there), for crash reports. |
| `fxtrace` | `start` or `stop` | For developers: records which of the game's functions are called, and with what, until `stop` (or for 3 minutes), to a file in FasterMP's folder. The game may run slower meanwhile. |
| `share` | `[model [metres]]` | Request a shared vehicle, normally 6 m ahead. |
| `drop` | `object-id` | Ask to remove a shared object; only its owner may. |
| `vehicles` | none | Inspect parked vehicle handling. |
| `paint` | `[#player]` or `@object` | Read vehicle paint slots if supported. Defaults to your current vehicle. |
| `npcs` | none | Report shared population state. |
| `traffic` | none | The game's vehicles by distance (under 100 m, 100-250 m, beyond), how many are empty and moving, the drivers' population types, and ghost-car observations. |
| `roadcars` | nothing or `reset` | On a server's own roads: how far each copy of the server's cars here is off its place, and how long it stood while the server's car drove. `reset` measures anew. See [roads](../modding/roads.md#how-a-game-shows-them). |
| `ghosts` | `[off]` | Observe empty cars that keep moving near you. The game keeps ownership; this never removes a car. `off` stops observations. On by default. |
| `handover` | `[off]` | People your game drops while another player still sees them go on in that player's game; `off` removes them for everyone instead. On by default. |
| `peds` | none | Inspect pedestrian handling. |
| `riders` | none | Inspect NPC riders. |
| `boats` | none | Show boat diagnostics. |
| `fight` | `falls on`, `falls off`, `react on`, `react off`, `pair on` or `pair off` | `falls`: whether a blow from another player can knock you over (on at first). The others are for tests: how reactions to a hit end, and labels for a two-player fight check. |
| `fights` | none | Show combat state. |
| `costs` | none | How fast FasterMP's own work runs, joined or not: ticks a second over the last 5 s, how long each tick of ours took and its biggest parts, and how many repeat ticks in one game frame were skipped. Then the resources from the server whose scripts took most per second over the last 2 s (ms/s), and those whose start took longest (ms), five of each. Last, how long the copy of the shared world that each frame reads took, on average and at worst, since `costs` was last asked. Use it when the frame rate drops on a server. A runner that ticks more than once a frame is run once a frame; the environment variable `SIXM_EVERY_TICK=1` turns that off. |
| `pvplog` | `[on/off]` | For developers: a log of how other players' movement, shots and blows arrive and are shown on your screen, next to your own, for work on how fights look. `on` starts it and keeps it on over restarts; `off` stops it; without a word it says whether it is on. It writes `sixm-pvp-<time>.txt` in `%LOCALAPPDATA%\larp\logs` on your computer and sends nothing: positions, weapons and health of you and of the players your game is sent, by player number: no names and no chat. `python tools/pvplog.py <file>` sums one up. |
| `damage` | none | Show damage diagnostics. |
| `spawnpoint` | `[here/clear]` | Set your respawn point here; clear to respawn where you die. |
| `outfit` | `[numeric-player-id]` | Inspect clothing data, not change clothes. |
| `nudity` | none | Say whether **Hide nudity** is on, how many people it has dressed, who nearby is still nude and why, and how many outfits it has to lend. |
| `blips` | none | Report player and race marker state, not toggle it. |
| `doorprobe` | `[metres]` | Lists nearby registered doors on the supported title build. Defaults to 50 metres and accepts 1–250. |
| `interior` | `here` | Prints the interior and room you stand in: the game's word for it, the interior's rooms (name, flags, box) and portals, and which room is yours. Outside, it says so. Reads only; it refuses with a line saying which check failed when the game isn't the build it reads. Rooms' light and portal counts are shown as raw numbers until their places are named. |
| `copprobe` | `[metres]` | Lists the people near you (80 metres unless given, 1-300), nearest first, with model, relationship group, population type and the car they sit in, then how many there are of each group. Also written to the log. Reads only. |
| `dooropen` | `[ratio]` | Tests the nearest unlocked registered door in empty-world Free Roam. Ratio defaults to 1 and accepts -1 to 1. |
| `iplnear` | `[metres]` | Lists IPL hashes near the player by cached chunk bounds. Defaults to 100 metres and accepts 1–500. |
| `stock` | `[map\|collision on\|off]`, `reach <x0> <y0> <x1> <y1>\|off`, `sea <metres>\|off`, `bounds on\|off`, `auto on\|off` or `reset` | For testing: what the game has of its own map in reach and in memory, where thrown things live and how far the sea is moved. `map off` stops streaming the game's own map, `collision off` its ground and walls, `reach` lets grenades and rockets live around those corners too, `sea` puts the water at a height; `bounds on` keeps the game from killing you a minute after you leave its own map, `bounds off` leaves that rule alone; `reset` gives everything back, as leaving the game does. A server's world file asks for all of it by itself; `auto off` stops that until the next start. |
| `blipstyle` | `<style>[:<sprite>] ...`, `clear`, `remove <handle> ...`, `list [n]`, `dump <handle>` | For testing: make blips of a style (a name or `0x` hash, with a sprite after a colon) ahead of you, or list the game's blips nearest you with their style and sprite. |
| `listmenu` | `<row> \| <row> ...`, `hl <n>`, `close` | For testing: the game's own list menu with these rows (up to 12) in mid-screen; `hl` moves its highlight (from 0). |
| `notice` | `<big\|toast\|tip\|card\|banner> <title> [\| line]` | For testing: post one of the game's own HUD notices. |
| `marker` | `<0\|1\|2\|3\|5> [<offset><type>=<value> ...]`, `clear`, `models` | For testing: make one of the game's script markers 8 m ahead (kind 2 is the race checkpoint, kind 0 one of the game's marker models; see `docs/dev/races.md`), remove those made, or list the marker models. A vector field takes `x,y,z`, `here` or `here+dx,dy,dz`. |
| `resources` | none | Inspect client resources: each one's memory, its script time per second over the last 2 s (`scripts 1.2 ms/s`, from its third second) and how long its start took (`start 450 ms`). |
| `fivem` | none | Report compatibility layer status. |
| `eval` | `resource code` | Evaluate code in a running client resource. |
| `nui` | `[status/release]`, `net [status/approve <resource>/confirm <code>/cancel/reload/revoke <resource\|all>]` or `press resource route [json]` | Check browser UI, release focus or invoke a resource's UI callback. `net status` shows external destinations requested by this authenticated server and the locally approved subset; `approve` displays a consent preview and `confirm` saves it locally; `cancel` dismisses the preview; `reload` rereads `nui-network-approvals.json`; `revoke` removes the matching local approval and closes active tunnels. |
| `puppets` | `[on/off]` | Inspect or enable/disable the local copies of other players. Off removes the copies. |
| `things` | none, or `watch <seconds>` | Show what your own character carries, uses and which hat it last lost. `watch` shows changes for up to 60 seconds. For testing; nothing is shared. |
| `held` | none, `on`, `off`, `inspect`, or `try <model> [bone]` | Test of items in the hand that other players see. Off at first; switch it while disconnected, and the server needs `--held` too. `inspect` describes what you hold, `try` puts an object in your own hand for 20 seconds. |
| `clips` | `[on/off]` | Report or switch animation clip handling. |
| `anim` | `play <dict> <clip> [flags] [ms <duration>] [move]`, `stop [blend]`, `clear`, `state` or `keys` | Test clips on your own character: `play` starts a clip by its names (flags in hex, default `4000`; `ms` ends it after that time, `move` lets walking end it), `stop` ends it, `clear` ends every task of your character, `state` reports what plays and `keys` lists the clip keys your character plays now. |
| `gamephone` | `status`, `held [log on/off]`, `held <#id> put/task/create <state>` and `held <#id> destroy` (a spawned ped's phone), `log on/off`, `events`, `grid`, `home`, `hide <app>`, `show <app>`, `take <app>`, `give <app>`, `capture <app>`, `release <app>`, `asked on/off/list`, and more for research | The game's own phone: `status` tells whether FasterMP can change it, `log on` writes its events (tiles, rows, choices) to the log, `grid` lists the home screen's tiles with their ids, `asked` collects the picture keys a screen shows. The rest is for finding a screen's labels and data; some write the game's memory. See [Apps in the game's phone](../modding/game-phone.md). |
| `gametext` | `status`, `get <label>`, `set <label> <words>`, `clear <label>`, `asked on/off/list` | The game's texts: `get` shows a label's words, `set` and `clear` change them in this game only, `asked` collects the labels the game looks up while it is on (open a screen, then `asked list`). |
| `atm` | `status`, `log on/off` | A server's page on the screens of the game's ATMs: `status` says which resource has them, whether you are at one now and whether its screen is the server's. `log` writes what is found at an ATM to the log (on at first, while a resource has the screens). |
| `poses` | `[on/off]` | Report or switch pose handling. |
| `roll` | `1` or `2` | For testing the combat roll: `1` turns the body before the game builds its skeleton (the default), `2` turns only the finished skeleton. |
| `npctasks` | `[on/off]` | Switch NPC copy walking tasks; no argument enables. |
| `npcbare` | `[on/off]` | Switch NPC creation-only mode; no argument enables. |
| `maps` | none | The objects of the servers' map files: entries, how many are in the game, how many the game has no model for, by resource. |
| `world` | none | The server's [own map](../modding/whole-maps.md), if it has one: its bounds, what a player held on the way in waits for, and how the ground reads where you stand. |
| `minimap` | `[status/open/close]`, `wide <metres>` or `wide auto`, `parts`, `part <number>` or `part auto` | The [minimap of a resource's own map](../modding/minimap.md): what shows where you are and what it costs. `open` and `close` its big map, `wide` sets how many metres the corner map is across. `parts` lists the parts of the game's own HUD with their usual and present state (2 and 8 are hidden) and `part` holds another one hidden instead of the minimap: for checking a new build of the game. |
| `parts` | `[radius]` / `hide <key> [radius]` / `show` | The game's own parts within `radius` m of you (default 5, at most 50): model key, kind, how many, the nearest one's place, and a ready `hide` entry for the nearest map part. `parts hide` takes one model out near you to see which part it is; `parts show` brings it back. |
| `clearing` | `[on/off]` | Switch clearing of local people and cars; no argument enables. |
| `directcars` | `[on/off/test]` | Inspect or switch queued vehicle creation; test requests a car. |
| `carcount` | `[status/one/one_noreg/stress <1..=350> [models] [nofloors_gate]/live [1..=8]/promote <index>/demote <index>/watch/explode <index>/clean]` | For developers: diagnostic for the 100 script-vehicle counter (`title+0xA4ACA50`) and component pools. Default off; touches nothing until run (except a one-line read-only startup pointer probe at `crashfix::apply()` and first world load). `status` reads raw population-type 6 and 7 counts, the protected list, the vehicle pool, the drawables pool, the record pool (`title+0x7BC4FD8`), the three component pools (`title+0x99AADE0`, `0x99AB7A8`, `0x99AADA8`), and nine gate pools. `one` creates one car, confirms script ownership, converts it from raw type 7 to 6 via vtable `+0x310`, logs it once a second for 60 s, then deletes it. `one_noreg` creates one car without registering it, logs the pools at creation, `+1 frame`, `+1 s`, and `+5 s`, then registers it (logging `+0`, `+1 s`, `+5 s`), converts 7 to 6 only after confirming ownership, and deletes it (cleanup registers before deleting if interrupted). `stress <n> [models]` spawns up to 350 converted cars in a grid (`models` cycles 24 ordinary road car models to stress drawables), refusing to start or stopping early if any pool is unreadable or low (vehicle pool `< 40` free; drawables, record pool, `0x99AADE0`, `0x99AB7A8`, `0x99AADA8` and the gate pools `< 24` free, `0x99AAD78` `< 96`; `nofloors_gate` leaves the gate pools out), or on any ownership or conversion failure. `live [n]` puts converted cars ahead of you (2 unless you say) that stay until `clean`, and logs their state every 5 s and when one vanishes; `watch` prints it at once. With the index shown there, `promote` turns one from raw type 6 back to 7 (refused with 95 or more of that type), `demote` to 6 again, and `explode` blows it up. All but `status`, `watch` and `clean` are refused in story mode. `clean` deletes every car the command created (run `carcount clean` before unloading the mod). |
| `loopback` | `off` or `on [rtt-ms [offset-m [auto]]]` | Simulate a local copy as player 99. Bare command enables (300 ms, 25 m). |
| `fakelook` | `[hex,hex,…]` | Override loopback clothing items; omit to clear. |
| `cargain` | `[gain]` | Set vehicle copy gain; bare command sets 2. |
| `cardebug` | `[ticks]` | Log a fast vehicle copy for a number of ticks (150 if omitted). |
| `flightlog` | `[on/off]` | Switch flight logging; no argument enables. |
| `record` | `label` or `stop` | Record movement to a local CSV or finish recording. Reusing a label overwrites the file. |

## F9: local entities

Any client. Here `id` refers to the local `list`, **not** a player or
shared object ID. Console model values are hexadecimal hashes or `player`
for the current character model. A queued request doesn't guarantee a spawn.

| Console command | Arguments | Effect |
|---|---|---|
| `model` | none | Show your character model hash or fallback. |
| `models` | `[status/on/off/server on-off/find <model>/watch <1..300>]` | Own models: `watch` lists the stock blocks the game loads, `on`/`off` uses your own `.s6mo` files, `server off` stops using the server's model files. |
| `spawn` | `[model [metres]]` | Queue a pedestrian (default your model, 3 m ahead). |
| `clone` | none | Request a copy of your character. |
| `walker` | `[metres]` | Queue a pedestrian ahead (default 3 m) to walk 15 m farther. |
| `car` | `[model [metres]]` | Queue a local vehicle (default 6 m ahead), unlike chat `/car`. |
| `cars` | `[radius]` | Sample nearby vehicle model hashes (default 30 m). |
| `find` | `[radius]` | Take a nearby pedestrian into the local list (default 10 m). |
| `list` | none | Show tracked local entities; remove stale entries. |
| `walk` | `id here`, `id ahead metres` or `id x y z`, then optional `speed` | Send a tracked character to that spot. Default speed 1. |
| `stop` | `id` | Stop a tracked character. |
| `obey` | `id` | Ask a tracked character to follow tasks. |
| `flags` | `[count]` | List enabled character config flags within the first 800 or specified count. |
| `health` | `id [hp]` | Read or set health. |
| `del` | `id` or `all` | Request deletion of one or all tracked entities. |
| `delete` | `id` or `all` | Same as `del`. |

## Races

Admins define races once and the server keeps them. Anyone can then run one: one race at a time per
server, in free roam. The server keeps the time and decides who finished where.

**Running a race.** Each race is on the map ("Race: airport") where its organizer stands, beside the start line
unless an admin put them elsewhere. Talk to them (**Browse races**) and choose the race. One whose
organizer can't be shown is marked at its start line instead, where the panel says "Press E to start it".
That opens the race and tells everyone in chat; they have 60 seconds to type
`/race join` (or to join at the same place), and up to 16 can race. Then a five-second count begins by itself, once everyone is in
their car (it waits up to 20 seconds more for anyone still getting there, and no one else can join
then); whoever opened it can
`/race start` to skip the wait.

When you join:

- You race in the race's own copy of the world: players who are not in it, the traffic, parked cars and
  planes are gone until you leave. Nobody can shoot, punch or blow up a racer or a race car: a race is
  won by driving. Cars still bump.
- The time and weather are the race's own, for you only.
- The race's car appears for you on the grid behind the start line and you are put in the driver's
  seat with the engine running; joined from further away, you are first moved to the grid. It stays still until GO, and you stay in it until you
  finish.
- Stuck, crashed, or missed a checkpoint? Get out of the car. You are put back at the last
  checkpoint you passed (or the start), in your car, fully repaired and facing the next one. Your
  time keeps running. If the car is wrecked beyond repair, a new one appears there for you.
- The server watches every racer: one who jumps somewhere no car could drive in the time, or is out of
  the race's car (or in another one) for 3 seconds, is sent back to their last checkpoint the same
  way, and a checkpoint reached out of the race's car does not count.
- Everyone has a spot of their own on the grid, two cars to a row. The other racers' cars are ghosts you
  drive through until 10 seconds after GO, and turn solid once you are apart. A race an admin set with
  `/race solid <seconds>` (0: from GO) says when instead.

Drive through each checkpoint in turn: the next one stands as a pink beam with its distance, and all of
them are on your map. The panel on the right shows your time, checkpoints, the distance to the next one and the
standings. Finishes are announced as they happen, then the results in chat. The others get two minutes
after the winner. At the end, or if you `/race leave`, you are back in the shared world and the car goes.

`/race list` names the races, `/race status` says what is on, and `/race end` (whoever opened it, or an
admin) calls it off.

**Defining a race (admins).**

1. `/race new airport` starts a race called airport (up to 24 letters, digits, - or _).
2. `/race cp` where you stand sets the start line. Drive the route and `/race cp` at each checkpoint
   (at least 20 m apart, up to 63). E does the same as `/race cp` (so does D-pad left on a controller),
   so you can mark the route without stopping; a panel on the right shows the race and its checkpoints
   so far.
   `/race undo` takes the last one back; `/race cp x y z` places one by coordinates.
3. `/race car tulip` (or a model hash), `/race time 21:30` and `/race weather rain` set the car, time
   and weather. The defaults are the tulip, 12:00 and clear. Weathers: sunny, clear, clouds, overcast,
   fog, drizzle, rain, thunder, hurricane. `/race ghost on` makes it a ghost race: the cars pass through
   each other the whole way (off by default: they collide from 10 seconds after GO). `/race air on` makes it
   a race for planes: a ring in the sky at each checkpoint, reached within 50 m. `/race organizer`
   puts the race's organizer where you stand, facing the start line; `/race organizer start` puts them
   back beside it (6 m to the right of the start line as the race sets off).
4. `/race save` keeps it, and its start appears on everyone's map. Up to 16 races. Saving ends the
   definition: E goes back to the game until the next `/race new` or `/race edit`.

`/race edit airport` changes a saved race (then `/race save` again) and `/race delete airport` removes it.
Tracks saved by the first version of races are races too, with the defaults.

## Map marker and meeting friends

Set a marker on the pause map first (**A** on a controller), in free roam.

- `/tp` on its own takes you there. If you drive, your car comes along, as
  with `/tp <name>`. (On older games use `/tpwp`.)
- `/meet` invites everyone in free roam to your marker, `/meet #2` only player 2.
- Invited? `/meet go` takes you there, `/meet off` declines. An invitation ends
  after five minutes. Nobody is moved without accepting.
- `/meet off` also takes your own invitations back.

All of it is in **F3 → Map marker** too. If the place can't be reached safely,
you are brought back. A host can turn this off.
