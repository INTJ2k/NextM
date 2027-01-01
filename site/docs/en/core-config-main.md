# Main settings

The file `resources/nextm_core/config/config.luau`. Open it with any text editor, change what you want, save,
then type `restart nextm_core` in the server's console. Players go on as the character they were; the other
resources don't need a restart.

**How to write in it.** Text goes between quotes: `"Corner shop"`. Numbers have no quotes and no spaces:
`15000`. `true` is yes, `false` is no, `nil` means "nothing". Every line inside `{ }` ends with a comma. What
follows `--` is a note for you. If you make a mistake, the resource doesn't start and the console names the
file and the line.

Players' games receive what their screen has to show. The rest of this file stays on the server.

To change something, change its value and leave its line there. A line taken out of the file goes back to a value of its
own in `server/defaults.luau`, which isn't always the default given on this page.

| | |
|---|---|
| General | [`locale`](#locale), [`currency`](#currency), [`debug`](#debug), [`stockOff`](#stockoff), [`saveSeconds`](#saveseconds), [`noclip`](#noclip) |
| Interface | [`theme`](#theme), [`hud`](#hud), [`gameHud`](#gamehud), [`ui`](#ui), [`speedometer`](#speedometer), [`interaction`](#interaction), [`keys`](#keys), [`blips`](#blips), [`markers`](#markers), [`people`](#people) |
| Characters | [`start`](#start), [`characters`](#characters), [`needs`](#needs), [`death`](#death), [`hold`](#hold) |
| Money | [`money`](#money), [`paycheck`](#paycheck) |
| Things | [`inventory`](#inventory), [`vehicles`](#vehicles), [`weapons`](#weapons) |

## General

### locale

Type: string. Default: `"en"`.

The language of the core and the interface: `"en"`, `"fr"`, or one you add. The other resources have their own
setting: see [Languages](/docs/core-config-languages).

### currency

Type: string. Default: `"$"`.

The sign put in front of amounts.

### debug

Type: boolean. Default: `false`.

`true` writes more lines in the console.

### stockOff

Type: boolean. Default: `true`.

The platform's own `save`, `car` and `peds` fight with NextM: `save` puts a new player straight into the world, without
making a character; `car` and `peds` give anyone cars and looks. `chat` does too beside
[`nextm_chat`](/docs/nextm_chat), which takes its place. With `true`, NextM stops those that run when it starts,
and every ten seconds after (`chat` only while `nextm_chat` runs), and the console says which:

```text
nextm_core stopped the platform's save, car, peds, chat (...). It does so at every start, as their resource.toml still starts them: ...
```

It doesn't change their files, so it happens again at each start: turn them off for good with `autostart = false`
(installation) or in your hosting panel. With
`false`, they run, and the console has a warning for each at every start.

### saveSeconds

Type: number. Default: `60`. Never less than 10.

How often the place where players stand is saved. Money and items don't wait for it:
[they are saved at once](/docs/core-database#what-is-saved-and-when).

### noclip

How fast staff fly with [`/noclip`](/docs/core-commands#noclip), in metres a second.

| Key | Type | Default | What |
|---|---|---|---|
| `noclip.normal` | number | `12` | No key held |
| `noclip.fast` | number | `36` | Shift held |
| `noclip.slow` | number | `3` | Alt held |

Needs a platform build after build 197; an older one flies at its own speeds, the same as these defaults. Each is kept
between 0.1 and 200, but a step is at most 1 m a frame, so a high speed is reached only at high frame rates.

## Interface

### theme

The look of the interface. Change the values to have your own colours, name and logo. The lines of the file that start
with `--` are examples and do nothing until you take the two dashes off. A value that isn't valid is ignored.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `theme.accent` | string | `"#ff3d8b"` | The main colour: what is selected, the main button. `#` and six digits, such as `"#d9822b"` |
| `theme.surface` | string | `"#121216"` | The background of windows. With a light one, the text turns dark by itself |
| `theme.text` | string | `"#f4f4f6"` | The colour of text. Replaced when it can't be read on the background |
| `theme.style` | string | `"game"` | `"game"`: square tiles, as the game's own menus. `"glass"`: rounded smoked glass |
| `theme.radius` | number | none | How round the corners are with the style `"glass"`, 0 to 40 |
| `theme.glass` | number | `0.9` | How solid the windows are, from 0 (clear) to 1 |
| `theme.font` | string | none | A font for the other texts, which players must have on their PC, such as `"Segoe UI"` |
| `theme.displayFont` | string | none | A font file for the money's numbers, such as `"fonts/mine.woff2"` |
| `theme.name` | string | `"NextM"` | The server's name, shown when choosing a character. Up to 60 characters |
| `theme.logo` | string | `"nextm-logo.png"` | A picture shown there too: png, jpg, webp, gif or svg |

A logo or a font goes in `nextm_core/ui/`. Add its path to `files` in `nextm_core/resource.toml` (`"ui/logo.png"`), and
write it here without the `ui/`.

```lua
Config = {
	-- ...
	theme = {
		accent = "#d9822b",
		name = "Harbour Roleplay",
		logo = "logo.png",
	},
}
```

### hud

Type: string. Default: `"auto"`.

When money, job, hunger and thirst are on screen. They carry on the game's own display, which also shows things only
when they change.

| Value | |
|---|---|
| `"auto"` | Each shows when it changes or runs low. All of them while the key `keys.hud` is held |
| `"always"` | All the time |
| `"off"` | Never |

`hudShift` (number, `0`) moves the money down, in pixels of a 1080-line screen. Use it if the game's own money
shows in the same place on your server. Each player can also move their whole HUD in from the edges with
[`/hudzone`](/docs/core-commands#hudzone), to match the safe zone they set in the game.

### gameHud

The game's own display. With `gameHud.hide`, it stays away, and NextM's shows health, stamina, armour and ammunition too. NextM's is then
always there: the key `keys.hud` hides it, and brings it back.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `gameHud.hide` | boolean | `true` | `false`: the game keeps its own display, and NextM's comes and goes with it |
| `gameHud.widgets` | list | the eight below | The parts of the game's display that are kept away, each by its 8 letters and numbers, 14 at most |
| `gameHud.learn` | boolean | `false` | `true`: while staff play, the server's console gets the parts that show when they stand, run, are hurt or drive (lines that start with `hudlearn:`). Only for finding parts: put it back to `false` after |

The parts in the file:

| Part | What it is |
|---|---|
| `"0359e1e9"` | What D-pad down shows |
| `"f61b6146"` | The car's damage, over the map |
| `"28dd49ea"` | The fuel |
| `"1a6a53ff"` | The icons where those two are |
| `"03ea3bea"` | The car's name |
| `"1f874655"` | The signs of the player's state |
| `"cec5fd3f"` | The stamina |
| `"cd251ea3"` | The health |

Take a line out to have that part of the game back. To find another one, use [`/hudscan`](/docs/core-commands#hudscan), try it on your
own screen with [`/hudhide`](/docs/core-commands#hudhide), then add it here. [`/gamehud`](/docs/core-commands#gamehud) shows the
game's display to you alone, to compare. In a version of the platform that can't hide it, the game's display stays.

### ui

| Setting | Type | Default | What it does |
|---|---|---|---|
| `ui.customize` | boolean | `false` | `true`: players may [arrange their own screen](/docs/core-interface#each-players-own-screen) with `/ui` or the gear of their pockets. `hud`, `speedometer` and `inventory.layout` are then where they begin. `false`: everyone has it as it is set here, and chooses only the blips of their map, with `/blips` |

### speedometer

What players see in a vehicle: [what it shows](/docs/core-speedometer).

| Setting | Type | Default | What it does |
|---|---|---|---|
| `speedometer.enabled` | boolean | `true` | `false`: none |
| `speedometer.style` | string | `"tach"` | `"tach"`: a band of revs that climbs, then runs level, over the figures. `"digits"`: big figures, the gear and a box of lamps. `"dial"`: round. `"bars"`: the number over straight bars, like hunger and thirst |
| `speedometer.side` | string | `"right"` | `"map"`: beside the mini-map. `"right"`: above the button prompts |
| `speedometer.unit` | string | `"kmh"` | `"kmh"` or `"mph"`, for those who haven't chosen with [`/units`](/docs/core-commands#units). Boats and aircraft show knots, except with the style `"tach"` |
| `speedometer.passengers` | boolean | `true` | `false`: only the driver sees it |
| `speedometer.full.car` | number | `260` | The speed at which the band is full, in km/h, for cars and motorbikes |
| `speedometer.full.boat` | number | `120` | The same for boats |
| `speedometer.full.air` | number | `500` | The same for aircraft |
| `speedometer.full.pedal` | number | `60` | The same for bicycles |

### interaction

Type: string. Default: `"native"`.

How players reach the [actions of their job](/docs/core-interaction).

| Value | |
|---|---|
| `"native"` | The game's own targeting (hold Left Alt, look, pick in the game's list) on builds of the platform that have it, and the [job and actions menus](/docs/core-jobmenu) as well. On a build without it, the menus alone |
| `"menus"` | The job and actions menus, places and commands only |

With `"native"`, `keys.jobmenu = ""` and `keys.actions = ""` leave the game's targeting alone; actions done to nobody are then reached by
their commands.

### keys

What players have until they choose their own: each can change all of these in NextM, under **In Game Settings**.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `keys.inventory` | string | `"tab"` | Opens the inventory |
| `keys.interact` | string | `"e"` | Uses a place, and goes to the hospital when the wait is over |
| `keys.hud` | string | `"u"` | Hides NextM's display and brings it back. With `gameHud.hide = false`, while held: shows money, job, hunger and thirst |
| `keys.cancel` | string | `"x"` | Stops a progress bar that may be stopped, and a gesture |
| `keys.quick` | string | `"f1"` | Opens the [quick menu](/docs/core-interface#the-quick-menu) |
| `keys.map` | string | `"m"` | Opens the game's map. With the inventory on Tab, the game doesn't get Tab, which is its own key for the map |
| `keys.lock` | string | `"l"` | Locks and unlocks your vehicle, with [`nextm_keys`](/docs/nextm_keys) |
| `keys.view` | string | `"v"` | The first person view, and back |
| `keys.actions` | string | `"f5"` | Opens the [actions menu](/docs/core-jobmenu#the-actions-menu): what anyone can do, whatever their job (take a bag, the plant here). `""` for none |
| `keys.jobmenu` | string | `"f5"` | Opens the [job menu](/docs/core-jobmenu), for those whose job has lines and who are on duty. `""` for none. The same key as `keys.actions`: one menu with both |
| `pad.inventory` | string | `"rb+down"` | The same on a controller: opens the pockets. `""` for none |
| `pad.interact` | string | `"right"` | The same on a controller: uses a place. The game keeps its own use of the button |
| `pad.actions` | string | none | The same on a controller: opens the actions menu. Not in the file: add it, such as `actions = "lb+right"` |
| `pad.jobmenu` | string | none | The same on a controller: opens the job menu. Not in the file: add it, such as `jobmenu = "lb+left"` |

Keyboard keys: a letter, a digit, `f1` to `f12`, `tab`, `space`, `insert`, `home` and so on. The
platform's list has them all.
Avoid those the platform uses: `T`, `F3`, `F8`, `F9`, `F11` and the key under Escape.

On a controller: `a`, `b`, `x`, `y`, `up`, `down`, `left`, `right`, `lb`, `rb`, `lb+left`, `lb+right`, `rb+up` or `rb+down`.

### blips

| Setting | Type | Default | What it does |
|---|---|---|---|
| `blips.enabled` | boolean | `true` | The places near the player are marked on the map. [Blips](/docs/core-blips#blips-made-in-game) made in `/admin` show either way |
| `blips.style` | string | `"icon"` | `"icon"`: the game's own [icon](/docs/core-blips) for each kind of place (a plain point on build 192). `"dot"`: always a plain point. `"race"`: the race flag, with a ring on the ground. Blips made in `/admin` always show their icon |
| `blips.max` | number | `90` | How many places are on the map: the nearest ones. Blips made in `/admin` come first, then these; 90 at most in all. Fewer when the platform takes fewer: 20 before build 194 |

The game's map has a list beside it, with room for 12 marks, from where a player goes to them. NextM fills it: the
nearest shops and other places first, at least four of the nearest fuel stations when there are any, then the staff's blips.

The platform takes 100 marks on the map from each resource, 500 from all together. NextM's other resources
draw their own marks, from their own 100:

| Resource | Marks | When |
|---|---|---|
| [`nextm_farm`](/docs/nextm_farm) | 20 | The points of a job in hand |
| [`nextm_delivery`](/docs/nextm_delivery) | `most`, 6 | The places of a round |
| [`nextm_school`](/docs/nextm_school) | 1 | The next point of a driving test |
| [`nextm_taxi`](/docs/nextm_taxi) | 1 | Where the driver goes |

With many blips made in `/admin`, the farthest places lose their mark: the staff's blips and the places share the 90.

### markers

A mark on the ground where a place is. It needs platform build 193; before that, nothing is drawn and the prompt on the screen does its work.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `markers.enabled` | boolean | `false` | `true`: places are marked on the ground, unless [someone stands there](/docs/core-places#settings-any-place-can-have) |
| `markers.distance` | number | `25` | From how far they are seen, in metres. 75 at most |
| `markers.kind` | string | `"cylinder"` | `"cylinder"`, `"chevron"` or `"pink_cylinder"` |
| `markers.colour` | string | `"pink"` | A colour name of the game, such as `"red"` or `"green"` |
| `markers.scale` | number | `0.5` | The size, 0.1 to 10. One place can be smaller or larger: [its marker](/docs/core-places#the-menu) |

### people

Type: list. Default: eleven shop and counter staff of [`config/peds.luau`](/docs/core-config-peds).

Who stands at a place set in `/place` to **Someone** without a model: one of these, picked by the place's number, so
everyone sees the same person there, and still after a restart. Names of [`config/peds.luau`](/docs/core-config-peds), or hashes.

```lua
Config = {
	-- ...
	people = { "s_m_x_aa_shopkeeperbodega_00", "s_f_x_aa_shopkeeperbodega_00" },
}
```

## Characters

### start

What a new character begins with.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `start.money` | table | 500 cash, 2,500 bank, 0 dirty | Their money |
| `start.items` | list | 2 water, 2 bread, 1 phone, 1 ID card | What is in their pockets. An `idcard` in this list is filled in with their name, date of birth and identifier |
| `start.job` | table | `unemployed`, grade 0 | Their job. Also the one people play with while theirs doesn't exist |

Money and items are given for as many characters as `characters.slots` allows, deleted ones included. So nobody gets
rich by deleting and starting again.

```lua
Config = {
	-- ...
	start = {
		money = { cash = 200, bank = 1500, dirty = 0 },
		items = { { name = "idcard", count = 1 }, { name = "water", count = 1 } },
		job = { name = "unemployed", grade = 0 },
	},
}
```

### characters

Choosing and making a character.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `characters.slots` | number | `3` | Characters per player, 20 at most |
| `characters.canDelete` | boolean | `true` | Players may delete their own. It is hidden, not erased: [it can be brought back](/docs/core-database#the-tables) |
| `characters.uniqueNames` | boolean | `true` | Nobody can take a first and last name someone else has. A deleted character frees theirs |
| `characters.isolate` | boolean | `true` | Someone who is choosing is alone in a world of their own, so nobody sees them |
| `characters.minAge`, `characters.maxAge` | number | `18`, `90` | Ages allowed |
| `characters.spawn` | table | `{ x = -379.9, y = 1183.7, z = 4.0 }` | Where characters without a saved position start. `nil`: where the game puts them |
| `characters.scene` | table or `false` | below | Where someone choosing a character stands, and the still camera on them: `characters.scene.at` (`{ x, y, z }`), `characters.scene.heading` (degrees), and the camera: `characters.scene.camera.distance` (metres in front), `characters.scene.camera.height` (below them when negative), `characters.scene.camera.side` (positive: they stand right of the middle) and `characters.scene.camera.fov`. `false`: where they are, with the game's camera. While the characters stand there as people of their own, the player's own character waits out of the picture, and is hidden on their own screen where the platform can (`ped.hide`). Should the game take the view back from the still camera (as a long move ends), NextM sets it again within a second |
| `characters.skyCamera` | boolean | `false` | `true`: a character who is more than 60 metres away is reached through the clouds, with the game's own camera; closer, they are there at once. `false`: a black screen, in one cut |
| `characters.scene.lastPlace` | boolean | `true` | The scene is where the character in front was last: the first of the list, or the one just left with `/logout`. Playing them is then immediate. `characters.scene.at` is for a new player. `false`: always at `characters.scene.at` |
| `characters.logoutSeconds` | number | `0` | How long [`/logout`](/docs/core-commands#logout) takes, standing still. `0`: at once |
| `characters.logoutBar` | boolean | `true` | Shows that time as a bar. `false`: the wait alone |
| `characters.fightSeconds` | number | `60` | No `/logout` for this long after a hit given or taken |
| `characters.switchSeconds` | number | `0` | After a `/logout`, this long before a character can be played again |

The scene in the file:

```lua
scene = {
	lastPlace = true,
	at = { x = -1502.90, y = 166.93, z = 17.51 },
	heading = 123.2,
	camera = { distance = 4, height = -0.5, side = 0, fov = 40 },
},
```

[`/setspawn`](/docs/core-commands#setspawn) in game does the same as `characters.spawn`, and wins over it. With
neither, they stay where the game puts them.

Where a character starts: where they last stood (noted every 5 s, saved every `saveSeconds`); for a new
one, the `/setspawn` place, then `characters.spawn`. A respawn after being down goes to the nearest
`hospital` place.

[`/startspot`](/docs/core-commands#startspot) sets the place and way of `characters.scene` in game. The
camera needs a platform build with `camera.set`; without one they stand there with the game's camera.

### needs

Hunger and thirst.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `needs.enabled` | boolean | `true` | `false`: no hunger, no thirst |
| `needs.hungerMinutes` | number | `100` | Minutes of play from full to empty |
| `needs.thirstMinutes` | number | `70` | The same for thirst |
| `needs.deadly` | boolean | `false` | `false`: at zero, hunger or thirst only warns them. `true`: it takes `hurt` percent of their health each minute, down to `least` |
| `needs.hurt` | number | `5` | Percent of their most health lost each minute at zero (1 to 100) |
| `needs.least` | number | `0` | It never takes them below this percent of their health. `0`: until they collapse (they go down like any other death). `30` keeps them alive |
| `needs.remind` | number | `10` | Minutes between two reminders at zero. `0`: they are told once |

Players are warned below 20, and at zero.

### death

| Setting | Type | Default | What it does |
|---|---|---|---|
| `death.enabled` | boolean | `true` | Someone who dies stays down until somebody helps, or until they give up. `false`: the game's own respawn. Then there is nobody to rescue, no bill, and no call to the ambulance |
| `death.seconds` | number | `180` | How long before they may give up and go to the hospital. 600 at most: after 10 minutes the platform gets people up by itself |
| `death.fee` | number | `500` | What that costs. If they have less, all they have. Getting up without help in any other way costs the same: only a rescue, `/revive` or a script's revive is free |
| `death.account` | string | `"bank"` | Where it is taken |
| `death.loseItems` | boolean | `false` | `true`: giving up empties their pockets. Being rescued doesn't |
| `death.rejoinDead` | boolean | `true` | Someone who leaves while down comes back down, and the wait starts again. `false`: they come back on their feet |

They wake up at the nearest [`hospital`](/docs/core-places#hospital) place. Without one, where they lie.

### hold

Dragging and carrying someone, from the [quick menu](/docs/core-interface#the-quick-menu). All in metres.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `hold.reach` | number | `2.5` | How close to be to take hold of someone |
| `hold.loose` | number | `12` | Further apart than this, they are let go |
| `hold.car` | number | `6` | How far a vehicle may be to put them in it |
| `hold.drag.gap`, `hold.carry.gap` | number | `0.95`, `0.4` | How far behind they come, dragged and carried |
| `hold.drag.lift`, `hold.carry.lift` | number | `0`, `1.35` | How high they hang |
| `hold.drag.m`, `hold.carry.m` | list | `{ 0, 0.45, 0 }`, `{ -0.114, -0.071, 0.595 }` | Where a man is held, from the middle of the one who holds him: to the right, ahead, up |
| `hold.drag.f`, `hold.carry.f` | list | `{ 0, 0.45, 0 }`, `{ -0.15, -0.03, 0.501 }` | The same for a woman |
| `hold.drag.down` | list | `{ 0, -0.95, 0 }` | The same for someone dragged who lies on the ground |

## Money

### money

| Setting | Type | Default | What it does |
|---|---|---|---|
| `money.max` | number | `1000000000000` | The most an account can hold |
| `money.keepDays` | number | `60` | Days the list of money movements is kept. `0`: for ever |
| `money.giveDistance` | number | `5` | Metres, to hand over cash or items |

### paycheck

| Setting | Type | Default | What it does |
|---|---|---|---|
| `paycheck.minutes` | number | `15` | Minutes of play between two salaries. `0`: no salaries |
| `paycheck.account` | string | `"bank"` | Where salaries go |
| `paycheck.fromSociety` | boolean | `false` | `true`: jobs with a shared account pay from it. When it is empty, the player is told that there is no salary |

The salary goes to whoever is on duty when the time is up, and to jobs with
[`offDutyPay`](/docs/core-config-jobs#settings) in any case. The amounts are in [jobs](/docs/core-config-jobs).

## Things

### inventory

| Setting | Type | Default | What it does |
|---|---|---|---|
| `inventory.slots` | number | `30` | Slots of a character's pockets, and of a stash that doesn't say |
| `inventory.maxWeight` | number | `30000` | Grams they can carry |
| `inventory.layout` | string | `"stacked"` | Where it stands on the screen. `"stacked"`: on the right, a stash or a trunk over the pockets. `"belt"`: along the bottom, wide and low. `"sides"`: larger, the pockets on the left and the other on the right |
| `inventory.walk` | boolean | `true` | On foot, with mouse and keyboard, players walk, run and jump while their inventory is open; the pointer does the rest. `false`: they stand still, and the inventory has its keys |
| `inventory.stillView` | boolean | `true` | While the inventory, or the edit mode of `/ui`, is open on foot, the view doesn't turn and the mouse only moves the pointer. It comes along with who walks. `false`: the game keeps its camera, which with some ways to run the game follows the mouse |
| `inventory.drop.enabled` | boolean | `true` | Players can drop things [on the ground](/docs/core-inventory#on-the-ground). `false`: only give or destroy them |
| `inventory.drop.minutes` | number | `15` | How long something lies there |
| `inventory.drop.perPlayer` | number | `8` | Piles one character may have lying around at once |

If you lower them, nothing is lost. Someone over the weight limit keeps what they have and can't add to it.
Things in slots that no longer exist are kept too: players can take them out, and put nothing in their place.

### vehicles

| Setting | Type | Default | What it does |
|---|---|---|---|
| `vehicles.plate` | string | `"AAA 000"` | The shape of plates: each `A` becomes a letter, each `0` a digit. Keep it to 8 characters |
| `vehicles.onLeave` | string | `"garage"` | Where a vehicle goes when the person who took it out leaves, once nobody is in it: `"garage"` or `"impound"`. A restart of the server counts too |
| `vehicles.impoundFee` | number | `500` | What the impound asks, unless a script says otherwise |

Each person can have one vehicle out at a time. That is the platform's rule, not a setting.

### weapons

| Setting | Type | Default | What it does |
|---|---|---|---|
| `weapons.enforce` | boolean | `true` | A hit with a weapon that isn't in the attacker's pockets does nothing. The game itself gives weapons away, and a changed game could do the same: this is what makes weapon items worth something |
| `weapons.blockUnknown` | boolean | `false` | `true`: also cancels bullets from weapons this server has no item for |
| `weapons.wheel` | boolean | `false` | `true`: every weapon in the pockets is in the game's weapon wheel, also after joining, and none that isn't: one that goes into a bag, a trunk or to somebody else leaves it. A [small one](/docs/core-config-weapons) may still be seen there, and leaves the hand at once. A [melee one](/docs/core-config-weapons), such as a bat, isn't put in the wheel: it comes to the hand when used. Platform p11.201 can add one only by putting it in the hand for a moment; a later platform build (with `select_weapon`, and a player's game that has it) adds it without, and empties the hand without a spare weapon. A spare weapon that NextM hands over only to empty the hand is put away again at once, and is not told to the player as a weapon that left their pockets. `false`: a weapon enters the wheel when it is first used |
| `weapons.strip` | boolean | `true` | A weapon in the hand that no item in the pockets backs is taken off at once, out of the game's weapon wheel too where the game lets it: one taken from a person the player fought (a police officer's gun), one off the ground, one the game or the platform's `/weapon` handed out. Each time it is picked again it goes again, and the player reads "Only weapons in your pockets can be used here". With the wheel on or off. NextM's own weapons stay: those in the pockets, a thrown one for two minutes, and the spare it hands over for a moment to empty a hand. A weapon only seen in the wheel, never picked, can't be seen by the server: it goes the first time it comes to the hand. `false`: only the damage of such a weapon is cancelled (`enforce`, and `blockUnknown` for one with no item at all) |
| `weapons.keep` | list | `{}` | Hashes, as `player(id).weapon` gives them (`"1b06d571"`), of things the game holds like a weapon that `strip` never takes off. Empty unless something of the game's own is taken that shouldn't be |
| `weapons.gameActions` | list | `{ "pickup", "hand_over_weapon" }` | The game's own interactions switched off in every player's game, so that a weapon isn't picked up in the first place: names of the platform's `interaction.block` presets. Only on a platform build that has `interaction.block` (after build 196); on build 196 nothing is switched off and `strip` does the work. A name that the platform doesn't know is left out, said once in the player's F9 console. `{}` for none |
| `weapons.thrownMinutes` | number | `10` | The game lets a player throw a melee weapon held in the hand (aim to show its arc, attack to throw), and drops one as another weapon comes to the hand; it then lies on the ground as the game's own. With `weapons.wheel`, one that leaves the hand without NextM putting it away leaves the pockets, and its item waits: the thrower who picks the game's one up gets it back, wherever it went (also at once, while NextM is still making sure it left); someone else gets it within 50 m of where it left the hand (the item moves, it is never two). One pick-up each; any other copy picked up leaves the hand again (`strip`). Put away before anyone picks it up, it doesn't come back. This setting is how long the item waits. After that it lies where it went as an NextM pile (`inventory.drop`), for its usual minutes; with drops off, or no room for another pile, the item is gone. Kept in memory: a restart of the core loses the ones waiting |
| `weapons.worldPickup` | text | `"xel"` | What a weapon of the game picked up in the world becomes: one lying in the map, dropped by someone the game moves. `"xel"`: only weapons that are items count; such a one is taken off at once (`strip`), but for a melee weapon a player threw, which comes back with its item (`thrownMinutes`). `"melee"`: as `"xel"`, and a melee one (bat, crowbar, golf club, machete, sledgehammer...) becomes an item in the pockets of whoever picked it up, with a serial of its own, marked as in the hand. `"all"`: guns too (config/guns.luau); its rounds are the game's, unless the character already has a count for that kind of rounds, which wins. Throwables never. Seen by the server once their game says the weapon is in the hand with no item behind it. Pockets full, or over `worldPickupMax`: taken off, and the player is told why. Each one is in the staff log (/admin, Server, Staff log) and the server's console |
| `weapons.worldPickupMax` | number | `5` | With `worldPickup` `"melee"` or `"all"`: at most so many weapons of the world made items for one character in 10 minutes; more are taken off. Kept in memory |
