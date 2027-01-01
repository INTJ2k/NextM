# Commands

Type them in the chat with a slash in front: `/whoami`. In the server's console, type them without it:
`setgroup 1 owner`.

- `<...>` is needed, `[...]` can be left out.
- **`<player>`** is the number shown next to a name in the player list, an identifier (8 letters and digits),
  or the start of the character's first name if only one person matches. `me` is yourself. One word only: for
  Ann Moss, type `Ann`.
- `/help <command>` says how to type one.

**Who may** names a [staff group](/docs/core-config-groups) of the default setup: that group and the ones above
it. You can change it. The server's own admins (`admin add` in the console) and the console itself may use
everything.

| | |
|---|---|
| Everyone | [`/whoami`](#whoami), [`/givecash`](#givecash), [`/logout`](#logout), [`/ui`](#ui), [`/blips`](#blips), [`/hudzone`](#hudzone), [`/units`](#units), [`/char`](#char) |
| Staff: people | [`/admin`](#admin), [`/playerinfo`](#playerinfo), [`/revive`](#revive), [`/kill`](#kill), [`/heal`](#heal), [`/tpto`](#tpto), [`/wp`](#wp), [`/tpcoords`](#tpcoords), [`/tphere`](#tphere), [`/noclip`](#noclip), [`/freeze`](#freeze), [`/dm`](#dm), [`/broadcast`](#broadcast), [`/setgroup`](#setgroup), [`/setjob`](#setjob), [`/setgang`](#setgang) |
| Staff: money and items | [`/addmoney`](#addmoney), [`/removemoney`](#removemoney), [`/setmoney`](#setmoney), [`/giveitem`](#giveitem), [`/removeitem`](#removeitem), [`/clearinventory`](#clearinventory), [`/openinv`](#openinv) |
| Staff: vehicles | [`/vehicleinfo`](#vehicleinfo), [`/impound`](#impound), [`/car`](#car), [`/dv`](#dv), [`/repair`](#repair), [`/givevehicle`](#givevehicle), [`/deletevehicle`](#deletevehicle) |
| Staff: the map | [`/shop`](#shop), [`/place`](#place), [`/coords`](#coords), [`/setspawn`](#setspawn), [`/startspot`](#startspot), [`/startwait`](#startwait) |
| The framework | [`/nextm`](#nextm), [`/saveall`](#saveall), [`/ped`](#ped), [`/gamehud`](#gamehud), [`/hudscan`](#hudscan), [`/hudhide`](#hudhide) |
| Speech, from `nextm_chat` | [`/me`](/docs/nextm_chat#me), [`/do`](/docs/nextm_chat#do), [`/ooc`](/docs/nextm_chat#ooc), [`/w`](/docs/nextm_chat#w), [`/r`](/docs/nextm_chat#r), [`/players`](/docs/nextm_chat#players), [`/say`](/docs/nextm_chat#say), [`/help`](/docs/nextm_chat#help), [`/clear`](/docs/nextm_chat#clear) |
| Identity, from `nextm_id` | [`/id`](/docs/nextm_id#id) |
| Radio, from `nextm_radio` | [`/radio`](/docs/nextm_radio#radio), [`/rt`](/docs/nextm_radio#rt) |
| Help from the staff, from `nextm_report` | [`/report`](/docs/nextm_report#report), [`/reports`](/docs/nextm_report#reports) |
| Bugs, from `nextm_bug` | [`/bug`](/docs/nextm_bug#bug), [`/bugs`](/docs/nextm_bug#bugs) |
| Company, from `nextm_society` | [`/company`](/docs/nextm_society#company) |
| Parcels, from `nextm_delivery` | [`/delivery`](/docs/nextm_delivery#delivery) |
| Jobs made in the game, from `nextm_farm` | [`/farm`](/docs/nextm_farm#farm), [`/work`](/docs/nextm_farm#work) |
| Bills, from `nextm_bills` | [`/bill`](/docs/nextm_bills#bill), [`/bills`](/docs/nextm_bills#bills) |
| Jail, from `nextm_jail` | [`/jail`](/docs/nextm_jail#jail), [`/unjail`](/docs/nextm_jail#unjail), [`/jailtime`](/docs/nextm_jail#jailtime) |
| Applications, from `nextm_jobcenter` | [`/applications`](/docs/nextm_jobcenter#applications) |
| Taxi, from `nextm_taxi` | [`/taxi`](/docs/nextm_taxi#taxi), [`/fares`](/docs/nextm_taxi#fares) |
| Small ads, from `nextm_ads` | [`/ad`](/docs/nextm_ads#ad), [`/announce`](/docs/nextm_ads#announce), [`/ads`](/docs/nextm_ads#ads) |
| Chance, from `nextm_dice` | [`/roll`](/docs/nextm_dice#roll), [`/coin`](/docs/nextm_dice#coin) |
| Ropes, from `nextm_rope` | [`/untie`](/docs/nextm_rope#untie), [`/struggle`](/docs/nextm_rope#struggle) |
| Work, from `nextm_jobs` | [`/duty`](/docs/nextm_jobs#duty), [`/cuff`](/docs/nextm_jobs#cuff), [`/uncuff`](/docs/nextm_jobs#uncuff), [`/search`](/docs/nextm_jobs#search), [`/fine`](/docs/nextm_jobs#fine), [`/licence`](/docs/nextm_jobs#licence), [`/rescue`](/docs/nextm_jobs#rescue), [`/treat`](/docs/nextm_jobs#treat), [`/putin`](/docs/nextm_jobs#putin), [`/takeout`](/docs/nextm_jobs#takeout), [`/escort`](/docs/nextm_jobs#escort), [`/call911`](/docs/nextm_jobs#call911) |

## Everyone

### /whoami

```text
/whoami
```

Your name, identifier, job and money.

### /givecash

```text
/givecash <player> <amount>
```

Hands cash to someone next to you, within `money.giveDistance` (5 metres).

**Example:** `/givecash 12 50`

### /logout

```text
/logout
```

Back to your list of characters, where you stand. Not while you are down, in handcuffs or tied up, in a vehicle, or within
`characters.fightSeconds` (60 s) of a hit given or taken. A server can make it take
`characters.logoutSeconds`, standing still, and then wait `characters.switchSeconds` before anyone is played
again. Both are 0.

### /ui

```text
/ui
```

Opens the edit mode of [your screen](/docs/core-interface#each-players-own-screen): where the inventory, the bars, the money,
the speedometer and the messages stand, how large they are, and how they look. Kept for you.

**Who may:** everyone, once [`ui.customize`](/docs/core-config-main#ui) is `true`. As the config comes it is off, and the command says so

**Example:** `/ui`

### /blips

```text
/blips
```

Opens [the Map tab](/docs/core-interface#the-map) of your screen: which blips you see on your own map. Kept for you.

**Who may:** everyone

**Example:** `/blips`

### /hudzone

```text
/hudzone <percent>
```

Moves your HUD in from the edges of the screen, from 0 to 100, to match the safe zone you set in the game. Kept
with the character.

**Who may:** everyone

**Example:** `/hudzone 30`

### /units

```text
/units <unit>
```

Your [speedometer](/docs/core-speedometer) in kilometres or miles an hour. Kept with the character.

**Arguments**

- `unit`: `kmh`, `mph`, or `auto`: as the game shows it in its own settings

**Who may:** everyone

**Example:** `/units mph`

### /char

```text
/char [action] [details]
```

Choosing a character from the chat, for games that can't show the interface.

**Arguments**

- `action`: nothing: lists your characters. A number: plays that one. `new`: makes one
- `details`: with `new`: first name, last name, date of birth as year-month-day, then `m` or `f`

**Example:** `/char new Ann Moss 1994-03-14 f`

## Staff: people

### /admin

```text
/admin
```

The staff's menu, in parts. A line does what the command of its name does, and shows only to those who may use that
command; a part shows only when it has a line for them.

| Part | What is in it |
|---|---|
| **Me** | Going to your waypoint, reviving and healing yourself, where you stand, another look |
| **Players** | Find someone by name, number or citizen ID, or pick them from the list, the nearest first in distance. For one: go to them, bring them, revive, heal, [freeze](#freeze), [a message](#dm), their money, their pockets, their job, gang and group, a vehicle, put down, everything about them, and kick |
| **Vehicles** | Bring one, chosen from the list, found by a word or typed; repair, take away, papers, impound, delete for good |
| **Map** | [Places](/docs/core-places), [blips](/docs/core-blips#blips-made-in-game), and where people start: [new characters](#setspawn), [the character list](#startspot) |
| **World** | The time, the clock, the weather, traffic, people on foot, names over heads, wanted levels: for everyone, until the server restarts. With the resource `nextm_weather`, one line, **Time and weather**, opens its own page in place of the first three |
| **Server** | An announcement, saving everyone, the state of NextM, and the staff log: the last 100 things staff did, newest first |
| **Other tools** | The staff commands of the other resources that need nothing typed after them, such as [`/reports`](/docs/nextm_report#reports). Chosen, it runs as if typed, with the command's own rights |

Three lines have no command behind them, and their own rights: **Kick** (`admin.kick`), the **World** part
(`admin.world`) and the **staff log** (`admin.log`). Admins have them. Nobody can freeze or kick someone of a higher
group.

**Who may:** helper

These, and the ones that follow, work on people who are connected and playing a character.

### /playerinfo

```text
/playerinfo <player>
```

Name, identifier, group, job, gang and money.

**Who may:** helper

**Example:** `/playerinfo 12`

### /revive

```text
/revive [player]
```

Brings someone back; yourself if you name nobody. Someone who isn't down is healed.

**Who may:** helper

**Example:** `/revive 12`

### /kill

```text
/kill [player]
```

Puts someone down, or you: to try what happens then.

**Who may:** admin

### /heal

```text
/heal [player]
```

Full health, no hunger, no thirst. Not for someone who is down.

**Who may:** helper

**Example:** `/heal 12`

### /tpto

```text
/tpto <player>
```

Takes you to them.

**Who may:** helper

**Example:** `/tpto 12`

### /wp

```text
/wp
```

Takes you to the waypoint on your map, out of your vehicle first.

**Who may:** mod

### /tpcoords

```text
/tpcoords <x> <y> [z]
```

Takes you to coordinates. With `x` and `y` alone, your game finds the ground there, and you get out of your vehicle first. With
`z` too, you go to that height. Paste them as you have them: with commas, as [`/coords`](#coords) says them, or as a map on the web
writes them, `X: 1,200, Y: -350`. Also in `/admin`, **Me**.

**Who may:** mod

**Examples:** `/tpcoords 1200 -350`, `/tpcoords 1200, -350, 12`, `/tpcoords x = 1200.00, y = -350.00, z = 12.00`

### /repair

```text
/repair
```

Repairs the vehicle you drive, standing still: its body, windows and doors.

**Who may:** mod

### /tphere

```text
/tphere <player>
```

Brings them to you.

**Who may:** mod

**Example:** `/tphere 12`

### /noclip

```text
/noclip
```

Flies you, or the vehicle you drive, where the camera looks, through everything: the letters W, A, S and D, Space up,
Ctrl down, Shift faster, Alt slower. Again to stop. How fast: [`noclip`](/docs/core-config-main#noclip).

- Off in the air, you fall, and a long fall kills: nothing puts you on the ground. Fly down first, or
  [`/revive`](#revive) yourself.
- The platform reads the letters, not their places: on a French (AZERTY) keyboard forward is the key marked W, not Z
  (see [limits](/docs/limits)).
- If the game stops moving you while noclip is on (Space or Ctrl held for 6 seconds and you don't move), it goes off by
  itself and says so. The staff log has a line for it. Only Space and Ctrl count, being the same on every keyboard: a
  letter held while nothing moves may just be the wrong letter. When that stop comes from a fault the platform caught, the
  game refuses every move by script until it is restarted, teleports too: restart the game if you are stuck.
- It goes off when you go back to the characters, leave the server or `nextm_core` stops.
- Needs a platform build with noclip; otherwise it says so.

**Who may:** admin

### /freeze

```text
/freeze <player>
```

Keeps someone where they stand: they can't walk or fight, and still talk, write and use their phone. Again to let them
go. It also ends when they leave or go back to their characters. They are told both times. Nobody can freeze someone
of a higher group. Someone in [handcuffs](/docs/nextm_jobs#handcuffs) is held the same way, but on its own: letting them go
here doesn't take the handcuffs off.

It is their own game that holds them: a modified one can ignore it, and going back to the list of characters ends it. It is
a way to talk to someone, not to stop a cheater: kick them.

**Who may:** mod

**Example:** `/freeze 12`

### /dm

```text
/dm <player> <text>
```

A private message from the staff: a notice on their screen, and a line in their chat to read again. Up to 200
characters.

**Who may:** mod

**Example:** `/dm 12 Come to the front desk, please`

### /broadcast

```text
/broadcast <text>
```

A notice on everyone's screen.

**Who may:** mod

**Example:** `/broadcast Restart in ten minutes`

### /setgroup

```text
/setgroup <player> <group>
```

Gives a staff group. Never one above your own, and not to someone above you or to an admin of the server.

**Arguments**

- `group`: a name from [`config/permissions.luau`](/docs/core-config-groups): `user`, `helper`, `mod`, `admin` or `owner`

**Who may:** admin

**Example:** `/setgroup 12 mod`

### /setjob

```text
/setjob <player> <job> [grade]
```

Gives a job.

**Arguments**

- `job`: a name from [`config/jobs.luau`](/docs/core-config-jobs)
- `grade`: counted from 0, which is also the one used when you leave it out

**Who may:** admin

**Example:** `/setjob 12 police 2`

### /setgang

```text
/setgang <player> <gang> [grade]
```

Puts someone in a gang.

**Arguments**

- `gang`: a name from [`config/gangs.luau`](/docs/core-config-gangs). `none` takes them out
- `grade`: counted from 0

**Who may:** admin

**Example:** `/setgang 12 causeway 1`

## Staff: money and items

### /addmoney

```text
/addmoney <player> <account> <amount>
```

Gives money.

**Arguments**

- `account`: `cash`, `bank` or `dirty`

**Who may:** admin

**Example:** `/addmoney 12 bank 1000`

### /removemoney

```text
/removemoney <player> <account> <amount>
```

Takes money. Refused when they have less.

**Arguments**

- `account`: `cash`, `bank` or `dirty`

**Who may:** admin

**Example:** `/removemoney 12 cash 50`

### /setmoney

```text
/setmoney <player> <account> <amount>
```

Sets an account to an amount, 0 included.

**Arguments**

- `account`: `cash`, `bank` or `dirty`

**Who may:** admin

**Example:** `/setmoney 12 dirty 0`

### /giveitem

```text
/giveitem <player> <item> [count]
```

Gives items, if they fit.

**Arguments**

- `item`: a name from [`config/items.luau`](/docs/core-config-items)
- `count`: 1 if you leave it out

**Who may:** admin

**Example:** `/giveitem 12 water 3`

### /removeitem

```text
/removeitem <player> <item> [count]
```

Takes items. Refused when they have fewer.

**Who may:** admin

**Example:** `/removeitem 12 pistol`

### /clearinventory

```text
/clearinventory <player>
```

Empties their pockets. There is no way back.

**Who may:** admin

**Example:** `/clearinventory 12`

### /openinv

```text
/openinv <player>
```

Opens their pockets beside yours. You can move things both ways, while you are within 8 metres of them. With `me`, your own.

**Who may:** mod

**Example:** `/openinv 12`

## Staff: vehicles

### /vehicleinfo

```text
/vehicleinfo [plate]
```

The papers of a plate, or of the vehicle you sit in: number, owner, where it is.

**Who may:** mod

**Example:** `/vehicleinfo KTR 482`

### /impound

```text
/impound [number]
```

Impounds a vehicle by its number, or the one you sit in.

**Who may:** mod

**Example:** `/impound 7`

### /givevehicle

```text
/givevehicle <player> <model> [label]
```

A vehicle in their name, waiting in the garage called `central`. If no garage has that name, they can take it out at any.

**Arguments**

- `model`: a name of the [list](/docs/core-config-vehicles), such as `tulip`, or the hash of a model in hex
- `label`: what it is called in menus. Without it, the name in the list

**Who may:** admin

**Example:** `/givevehicle 12 thrax`, or `/givevehicle 12 tulip Family car`

### /car

```text
/car <model>
```

Brings any vehicle of the game in front of you: car, boat, plane or helicopter. It has no papers, and goes when you leave
or type `/dv`. Ask again and you have one more: the others stay, and so does a vehicle of your own that is out. The game's
server stops at 16 things for one player; then you are told there is no room, and `/dv 50` makes some. Players taking out
their own vehicles still have one at a time.

**Arguments**

- `model`: a name of the [list](/docs/core-config-vehicles), such as `thrax` or `maverick`, or a hash

**Who may:** admin

**Example:** `/car maverick`

### /dv

```text
/dv [radius]
```

Takes away the vehicle you sit in, or the nearest one within 10 metres. With a radius in metres, all of them around you.
People inside are put down first. One with papers isn't lost: it goes back to its garage.

With a radius, the game's own traffic and parked cars go too, up to 100 metres around you (platform build 193). New traffic comes as usual.

**Who may:** mod

**Example:** `/dv 10`

### /deletevehicle

```text
/deletevehicle <number>
```

Takes a vehicle from its owner for good. The number is in `/vehicleinfo`.

**Who may:** admin

**Example:** `/deletevehicle 7`

## Staff: the map

### /shop

```text
/shop
```

The quickest way to put a place down: stand where the player should stand, facing the way the shopkeeper's customer faces, type it and
choose. It is there at once.

| Line | [Type of place](/docs/core-places) |
|---|---|
| **General store**, **Gun shop**, **Hardware store**, **Clinic supplies** | `shop`, with the `stock` `general`, `guns`, `hardware` or `clinic` |
| **Clothes shop** | `clothing` |
| **Workshop** | `repair_shop` |
| **Fuel station** | `fuel` |
| **Bank**, **ATM** | `bank`, `atm` |
| **Car dealer** | `dealership` |
| **Garage** | `garage` |
| **Where a garage's cars come out** | `vehiclespawn` |
| **Impound** | `impound` |

Only the types that a running resource has are there. When a place made in the game is within 50 metres, the first line moves or
removes the nearest one. Everything else is in [`/place`](#place).

**Who may:** admin, with the right of `/place`: `command.place`

### /place

```text
/place add <type> <name> [label]
/place set <number> <setting> [value]
/place list [type]
/place goto <number>
/place remove <number>
```

Puts banks, garages, shops and the rest on the map. [Places](/docs/core-places) explains it, with every type and
setting.

**`/place` alone opens a menu** that does all of it without typing: a new place where you stand, with its settings in a
form, and the list of those that exist, the nearest first, to go there, change, move or remove.

`/place help` shows the types that exist. `list` shows 40 at most: give a type to see the others.

**Who may:** admin

**Example:** `/place add bank central Central bank`

A `vehiclespawn` keeps the way you face. `/place add vehiclespawn dealer` makes it a spot of the nearest dealership
within 100 metres, which can have two: bought vehicles appear on the first free one.

### /coords

```text
/coords
```

Where you stand, ready to paste in a config file.

**Who may:** admin

### /setspawn

```text
/setspawn
```

New characters start where you stand.

**Who may:** admin

### /startspot

```text
/startspot
```

Players choosing a character stand where you stand, facing the way you face, with the camera of
`characters.scene` on them. Kept in the database, and wins over the place in the config.

**Who may:** admin

### /startwait

```text
/startwait [clear]
```

While the character pointed at stands on the scene as a person of its own, the player choosing waits
where you stand, out of the camera's picture, and hidden on their own screen where the platform can. Kept in the database. `clear`: a couple of metres behind the
camera again.

**Who may:** admin

## The framework

### /nextm

```text
/nextm
```

How many play, whether the database is saving, how many changes wait, which types of places exist.

**Who may:** admin

### /ped

```text
/ped [name]
```

Gives you the look of anyone in the game, animals included. `/ped` alone gives yours back.

**Arguments**

- `name`: a name of the [list](/docs/core-config-peds), or a hash of 16 hex digits

**Who may:** admin

**Example:** `/ped a_m_x_aa_daywear_casual_mixed_mid_00`

### /saveall

```text
/saveall
```

Saves every character now. Not needed in daily use.

**Who may:** admin

### /gamehud

```text
/gamehud
```

Shows the game's own display on your screen, to compare; again to put it away. Only for you. What is kept away for everyone is
[`gameHud`](/docs/core-config-main#gamehud).

**Who may:** admin

### /hudscan

```text
/hudscan
```

Finds the parts of the game's display. The first time, your game begins to note which ones show: play for a while. The second time,
the list is in the server's console, on a line that starts with `hudscan:`.

**Who may:** admin

### /hudhide

```text
/hudhide <part>
```

Hides one part of the game's display on your own screen, or brings it back. For good and for everyone, put it in
`gameHud.widgets`.

**Arguments**

- `part`: its 8 letters and numbers, from `/hudscan`

**Who may:** admin

**Example:** `/hudhide cec5fd3f`

## Names already taken

When two resources have a command of the same name, only one of them gets it:

1. A command of a script in the player's game goes before one of the server.
2. On the server, the first resource in alphabetical order has it. The platform's resources (`car`, `chat`,
   `moderation`, ...) come before `nextm_...`, so **the platform's names win**.

The commands of `nextm_chat` replace those of the platform's `chat`, and `/car` and `/dv` those of its `car`: both are switched off. No
other command of NextM has the name of a stock command today. If you add one, avoid the
platform's names: `tp`, `goto`,
`bring`, `kick`, `ban`, `time` and so on. In the server's console, its own words (`players`,
`stop`, `restart`, `remove`, `time`, ...) go before any resource.

`/goto`, `/bring`, `/kick`, `/ban` and `/announce` belong to the platform's `moderation` resource. They work for
the server's own admins, not for NextM's staff groups.
