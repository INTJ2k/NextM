# nextm_jobs

The working side of the police and the ambulance: duty, handcuffs, searches, fines, licences, the armoury,
reviving and treating people, and calls for help.

Commands go by the `type` of a job (`law`, `medical`) in
[`config/jobs.luau`](/docs/core-config-jobs), not by its name. A second police force with
`type = "law"` has them too. Apart from `/duty` and `/call911`, all of them need the person to be **on duty**.

The same work is in the [job menu](/docs/core-jobmenu) (F5): handcuff, search, fine, licences, put in and take out
and escort for the police; revive, treat, [examine](#examine), put in and take out for the ambulance. It acts on the nearest person and runs the same
checks as the commands. **Put into the vehicle** takes the nearest person on foot who is in handcuffs or down (for the
ambulance, anyone on foot), and **Take out of the vehicle** the nearest one in a vehicle, not simply whoever stands
nearest: a colleague beside you is never the one. **Escort** too takes the nearest in handcuffs. On the game's own
[targeting](/docs/core-interaction), where the platform has it, the same actions are done to the one looked at, with the
same checks. Its words are the `menu...` lines of `Config.text`.

## Commands

`<player>` is a number, an identifier or the start of a first name: see
[Commands](/docs/core-commands).

### /duty

```text
/duty
```

On or off duty. Salaries and the commands below go by it.

**Who may:** anyone with a job, except those in `duty.never` and the jobs with
[`duty = false`](/docs/core-config-jobs#settings): those are always on duty, and need no `duty` place

### /cuff

```text
/cuff <player>
```

Puts someone next to you in handcuffs, at once. You need handcuffs; they aren't used up. What that does is
[below](#handcuffs).

**Who may:** `law`, from grade `cuffs.grade`

**Example:** `/cuff 12`

### /uncuff

```text
/uncuff <player>
```

Takes them off, at once.

**Who may:** `law`, from grade `cuffs.grade`. Staff with the permission `command.uncuff` (from Moderator) too, for anyone
and from anywhere, also in the server's log: for someone stuck in them.

### /search

```text
/search <player>
```

Opens the pockets of someone next to you. What you take is gone from them.

Someone in handcuffs, tied up or on the ground has no say in it. Anyone else is asked first, and may refuse
(`search.consent`).

**Who may:** `law`, from grade `search.grade`

### /fine

```text
/fine <player> <amount> [reason]
```

Asks someone next to you to pay. If they accept, the money goes to the officer's company account. They can
refuse.

**Who may:** `law`, from grade `fine.grade`

**Example:** `/fine 12 250 Parked on the beach`

### /licence

```text
/licence give <player> <type>
/licence remove <player> <type>
```

Gives or takes a licence, from any distance: `weapon`, `driver`, `bike` or `truck`.

**Who may:** `law`, from the grade of the licence (2 for `weapon`, 1 for `driver`)

**Example:** `/licence give 12 weapon`

### /rescue

```text
/rescue [player]
```

Brings back someone who is down, next to you; the closest one if you name nobody. Takes a defibrillator, which
stays, or a first aid kit, which is used up. Using a defibrillator from the inventory does the same.

**Who may:** `medical`, from grade `rescue.grade`

### /treat

```text
/treat <player>
```

Full health for someone next to you who isn't down, and every wound of [`nextm_injuries`](/docs/nextm_injuries) gone. `me`
works. Uses up a bandage or a first aid kit. To dress one wound only, use [Examine](#examine) in the job menu.

**Who may:** `medical`, from grade `treat.grade`

### /putin

```text
/putin <player>
```

Puts someone into the vehicle you sit in or stand next to, on the first free seat of `Config.seatOrder`: the back first,
then any free passenger seat. Only seats the vehicle has are tried, as their game counts them: in a vehicle of fewer than
three passenger seats, which has no back bench, the seat next to the driver comes first. The server's console says which
seat their game used, of how many (`putin: #2 in seat 0 of 1 passenger seats`). All three of you have to be close together, and the vehicle has to stand still. Standing next
to several, it is the one you last sat in, else the nearest.

| | Who can be put in |
|---|---|
| `law` | Someone in handcuffs, or down |
| `medical` | The same, and anyone who says yes: the others are asked |

From platform build 196 the server knows where every vehicle of a player or a script is, also one nobody has sat in since
a restart; the game's own parked cars don't count. On an older server it only knows a vehicle once somebody has sat in it,
and the officer is told so.

When it doesn't work, the officer reads what is missing: no vehicle next to them, the person too far from them or from the
vehicle, the vehicle still moving, an older platform build, or a person who couldn't get in (no free seat, or the vehicle not
close enough in their game).

Needs platform build 194 in the game of the person who is moved. On an older one the officer is told.

**Who may:** `law` and `medical`, from grade `seat.grade`

**Example:** `/putin 12`

### /takeout

```text
/takeout <player>
```

Takes someone out of the vehicle they sit in, in any seat. The same rules. Once out, their game sets them down a step
from the officer (or medic), facing them, so they are within reach for `/uncuff` and the job menu. Not when they already
stand that close, or are more than 12 m away.

**Who may:** `law` and `medical`, from grade `seat.grade`

### /escort

```text
/escort <player>
/escort
```

Leads someone in handcuffs (or tied up) who stands next to you: you walk, they follow at your side. `/escort` alone, or
**Stop escorting** in the job menu, lets go. It also ends by itself, and the officer reads why, when:

- one of you leaves, or the officer goes off duty, is down or in handcuffs;
- the handcuffs come off, or the one led is down;
- either of you gets into a vehicle. [`/putin`](#putin) lets go first, without a word;
- you are more than `escort.far` metres apart (10): you ran or drove off.

The server checks that twice a second, and decides who may lead whom: the police on duty, from `escort.grade`, next to
someone in handcuffs, both on foot, one officer for one person.

How they follow depends on the platform:

- **After build 196** (`attach_player`): the platform hangs them on the officer, at their right, for every game. No
  walking animation is played on them yet.
- **Build 196:** their own game moves them a step from the officer, ten times a second while the officer walks, in one cut
  each time (`teleport.to` with `exact`), turned towards the officer. The others see them slide along rather than walk, a
  little behind; on stairs and steep slopes they may drop a little after each step.
- **Before build 196** their game can't, and the officer is told.

**Who may:** `law`, from grade `escort.grade`

**Example:** `/escort 12`

### /call911

```text
/call911 <text>
```

Reaches the police and the ambulance on duty as an [alert](#alerts-the-dispatch): a mark on their map where you are, and a
card with the code `911`. Works while you are down too. You read "Help is on the way." when someone responds, or that nobody
is on duty. A second call while the first one lasts moves it to where you are now.

**Who may:** everyone

**Example:** `/call911 Car crash, two people hurt`

## Examine

In the ambulance's job menu, **Examine** opens the wounds of the nearest person, one line each, as
[`nextm_injuries`](/docs/nextm_injuries) keeps them.

- The first line does everything at once: **Treat wounds**, as `/treat`, or **Revive** for someone who is down, as `/rescue`.
- A wound's own line dresses that one alone. It uses up one `bandage` and takes `treat.ms`. Not while the person is down:
  revive them first.
- "No wounds" is there when they have none, or when `nextm_injuries` isn't running.

It needs a job of type `medical`, on duty, from grade `treat.grade`, within `reach` metres.

## Alerts: the dispatch

A call to [`/call911`](#call911), the alarm of a robbery ([`nextm_robbery`](/docs/nextm_robbery)), an officer's panic button
([`nextm_police`](/docs/nextm_police)): each is an alert for the jobs on duty. Each person on duty in those jobs:

- sees it on the map and the minimap: one mark, which **flashes** for the first `alerts.flash` seconds;
- gets a **card** at the top right of the screen: its code, what it is, the text, the place, how long ago, and who goes. The
  text is in the chat too;
- answers with a key, within `alerts.ask` seconds. **Y**: their GPS route goes there, and the others on duty read
  *Ann Dale responds to Grove St. shop.* **N**: put away. No answer: put away too.

One question at a time for each person: an alert raised while they are asked waits its turn (up to `alerts.queue`), as a
smaller card under the first (up to `alerts.waiting`, then a count of the others). An urgent one, such as the panic button, is
asked before the others that wait.

The keys do nothing while the chat, the console or one of NextM's menus is open. Someone who comes on duty while an alert
lasts sees it on the map within 15 seconds, without the question. With [`nextm_police`](/docs/nextm_police), officers also
see every alert on their device, and can respond, leave or close one there.

What needs which build of the platform:

| Part | Platform |
|---|---|
| The icon, the flashing, the card, the keys | p11.202 and later. The flashing is NextM's: its marks are put on and off the map twice a second |
| The GPS route | `map.waypoint` (p11.202). On a build without it, `SetNewWaypoint` where it is; otherwise they are told to follow the mark |
| The game blinking the marks itself | A platform build whose `map.marks` take `flash`. Set `alerts.buildFlash = true` there |

On a build before map icons (195), a plain mark at the place, and at most the 20 newest alerts. Where the card can't be
drawn, a notice asks the same question.

## Places

| Type | What players do there |
|---|---|
| `duty` | Go on or off duty |
| `armoury` | Take equipment for their job, free, up to what one person may carry and [what one gets in some hours](#armouries) |
| `fleet` | Take a [service vehicle](#service-vehicles) of their job, or put theirs back |

| Setting | For | What it does |
|---|---|---|
| `job` | all | Only people with this job see it |
| `stock` | `armoury` | Which list of `armouries` it hands out. Without it, the one with the name of the player's job |

```text
/place add duty station Front desk
/place set 6 job police
/place add armoury station Armoury
/place set 7 job police
```

More on putting places down: [Places](/docs/core-places).

## Configuration

`resources/nextm_jobs/config.luau`. After a change: `restart nextm_jobs`. A `grade` is always the lowest grade
allowed, from 0. Times called `ms` are in thousandths of a second.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text`: `"en"`, `"fr"`, or one you add |
| `reach` | number | `3` | Metres between two people, for anything one does to the other |
| `duty.command` | boolean | `true` | `/duty` works anywhere. `false`: only at a `duty` place |
| `duty.never` | table | `{ unemployed = true }` | Jobs without duty here. Better: [`duty = false`](/docs/core-config-jobs#settings) in the job, which keeps them always on duty for every resource |
| `duty.pause` | number | `10` | Seconds between two changes |
| `cuffs.grade`, `cuffs.item`, `cuffs.ms` | | `0`, `"handcuffs"`, `0` | Who may handcuff, what it takes, how long. `0`: at once, without a bar; more shows a bar to the officer for `/cuff` and `/uncuff` |
| `cuffs.alone.minutes` | number | `10` | Someone in handcuffs with no police on duty near them for this long gets out of them. `0`: never |
| `cuffs.alone.metres` | number | `60` | How near that is |
| `cuffs.freeze` | boolean | `true` | Keeps more of the game's controls from someone in handcuffs: fists, grabbing, the game's own actions on people and things, the weapon wheel ([below](#handcuffs)). `false`: only what the core holds |
| `cuffs.anims` | boolean | `true` | The gestures of `Config.gestures`: a pose while in handcuffs, the officer's gesture. `false`: none |
| `Config.gestures` | table | see below | `cuffed`: the pose, looped while in handcuffs on foot. `cuff`, `uncuff`, `seat`: the officer's, as they cuff, uncuff, or put someone in or take them out of a vehicle. Each `{ dict, clip, ms? }`, the game's own names (`{sex}` becomes `male` or `female`), or `false` for none |
| `search.grade`, `search.ms` | number | `0`, `4000` | Who may search, how long |
| `search.consent` | boolean | `true` | Someone neither in handcuffs, tied up nor on the ground is asked first, and may refuse. `false`: searched without being asked |
| `search.pause` | number | `10` | Seconds between two such questions by one officer |
| `fine.grade` | number | `0` | Who may fine |
| `fine.max` | number | `10000` | The largest fine |
| `fine.accounts` | list | `{ "bank", "cash" }` | Where it is taken, tried in this order |
| `fine.pause` | number | `10` | Seconds between two fines by one officer |
| `licences` | table | `weapon`, `driver`, `bike`, `truck` | The licences that exist, each with the `grade` that may give it. For a new one, add a line here and its name in `Config.text` |
| `armouries` | table | `police`, `ambulance` | What an armoury hands out, by list (below) |
| `rescue.grade`, `rescue.ms` | number | `0`, `8000` | Who may bring someone back, how long |
| `rescue.items` | list | `defib` (kept), `medkit` | What it takes: the first of these they carry. `keep = true`: not used up |
| `treat.grade`, `treat.ms` | number | `0`, `4000` | Who may treat, how long |
| `treat.items` | list | `bandage`, `medkit` | What it takes |
| `seat.grade`, `seat.ms` | number | `0`, `2500` | Who may put people into vehicles and take them out, how long |
| `seat.reach` | number | `6` | Metres from the vehicle, for both people, and between them |
| `seat.seconds` | number | `12` | How long the person's game may try, before the officer reads that it didn't work |
| `Config.seatOrder` | list | `{ 1, 2, 3, 0 }` | Which seats `/putin` uses, the first free one that the vehicle has. `0` is next to the driver, `1` and `2` are in the back. With fewer than three passenger seats, `0` comes first |
| `escort.grade` | number | `0` | Who may lead someone in handcuffs ([`/escort`](#escort)) |
| `escort.far` | number | `10` | Metres apart at which it ends by itself |
| `fleet.jobs` | table | `police`, `ambulance` | The [service vehicles](#service-vehicles) of each job |
| `fleet.most` | number | `1` | How many one person may have out at once |
| `fleet.alone` | number | `600` | Seconds a service vehicle may stand with nobody in it before it goes back |
| `dispatch.command` | string | `"call911"` | What one types to call for help |
| `dispatch.call` | list | `{ "law", "medical" }` | Types of jobs that get those calls |
| `dispatch.down` | list | `{ "medical" }` | Types of jobs told when someone goes down. `{}`: nobody |
| `dispatch.pause` | number | `20` | Seconds between two calls by one player |
| `dispatch.length` | number | `150` | Characters in a call |
| `dispatch.ms` | number | `12000` | How long the notice that someone is down stays. It is in the chat too |
| `dispatch.alerts.ask` | number | `20` | Seconds to answer an [alert](#alerts-the-dispatch). `0`: no question, only the notice and the map |
| `dispatch.alerts.queue` | number | `5` | Alerts waiting for one officer's answer. One more pushes out the oldest |
| `dispatch.alerts.keys.yes`, `dispatch.alerts.keys.no` | string | `"y"`, `"n"` | The keyboard keys, as the platform names them |
| `dispatch.alerts.others` | boolean | `true` | The others on duty told who responds |
| `dispatch.alerts.waiting` | number | `2` | Cards of the alerts that wait, under the one being asked |
| `dispatch.alerts.flash` | number | `60` | Seconds an alert flashes from when it is raised. `0`: never |
| `dispatch.alerts.blink` | number | `0.5` | Seconds on, then as long off, while it flashes |
| `dispatch.alerts.buildFlash` | boolean | `false` | `true` on a platform build whose `map.marks` take `flash`: the game blinks the marks. Elsewhere leave it `false`, or nothing blinks |
| `Config.text` | table | | Every text players read, by language |

### armouries

```lua
Config.armouries.sheriff = {
	job = "sheriff",
	limit = { hours = 12, times = 3 },
	items = {
		{ name = "handcuffs", grade = 0, max = 2 },
		{ name = "bandage", grade = 0, max = 10, count = 5 },
		{ name = "pistol", grade = 1, max = 1 },
	},
}
```

| In a list | What it does |
|---|---|
| `job` | Who it is for |
| `items` | Each with a `name`, a `grade`, a `max` (how many one person may carry) and a `count` (how many come at a time, 1 if you leave it out). A `limit` of its own is how many one character gets in those `hours`, instead of `times` × `max` |
| `limit` | `hours` and `times`: in that many hours, one character gets at most `times` times the `max` of each thing. The hours start with the first one taken. `false`: no limit. Left out: `12` and `3` for a job of type `law`, no limit for the others |

What one was handed is kept through a restart, a reconnection and a change of job. The menu says when there is more.
The ambulance has no limit in the default settings: give it one the same way.

Everything handed out is a line in the console.

## Service vehicles

The police and the ambulance take their cars from the job, not from their own garage. In
[`/place`](/docs/core-places#the-menu), the job's checklist has **Service vehicles**: put one down, then where its
vehicles appear.

There, someone on duty picks one of their job's list, up to their grade. It comes out at the place's `vehiclespawn`
(with `nextm_garage`), else in front of them. It belongs to nobody: never in a garage list, it can't be sold, there is
nothing to pay to get it back. With [`nextm_keys`](/docs/nextm_keys), it starts for them and their colleagues on duty, and
for nobody else.

It goes back, and is gone from the street:

- when they choose **Put it back** at the place;
- when they go off duty, change job or leave the server;
- when nobody sat in it for `fleet.alone` seconds, destroyed or not.

```lua
Config.fleet.jobs.sheriff = {
	{ name = "policegranger", grade = 0 },
	{ name = "policebuffalo", grade = 2, version = "a5088879" },
}
```

| In a line | What it does |
|---|---|
| `name` | A vehicle of [`nextm_core/config/vehicles.luau`](/docs/core-config-vehicles) |
| `grade` | The lowest grade that may take it |
| `version` | A preset of the model, such as a police livery, as eight hex digits. Leave it out if you don't know one |

Plates can't be written yet (the platform has no call for it). Who took which, and when it went back and why, are lines
in the console.

## Handcuffs

`cuffed` is a mark on the character. It is saved, so leaving and coming back doesn't remove it. In handcuffs `/logout` is
refused, and saying one is in story mode changes nothing until they are off. Left alone for `cuffs.alone.minutes`, with no
police on duty around, they get out by themselves.

Someone tied up with a rope by [`nextm_rope`](/docs/nextm_rope) has the same mark, with `"rope"` in it instead of `true`. The table
below is true for them too. `/uncuff` frees them, and `/cuff` puts handcuffs on them in place of the rope.

| In handcuffs, someone can't | They still can |
|---|---|
| Walk, run, sprint or jump | Look around |
| Get into a vehicle, fight, aim or use a weapon | Talk, write in the chat, use their voice |
| Open their inventory, use, move or give an item | Be put into a vehicle and taken out with [`/putin`](#putin) and [`/takeout`](#takeout), and led with [`/escort`](#escort) |
| Use a bank, a shop, a garage or any other place | Drive, if they were handcuffed at the wheel |
| Hand over cash, use the police and ambulance commands | |

They are held still the way [`/freeze`](/docs/core-commands#freeze) holds someone: their game keeps those controls from
them for as long as the server's mark says so. It follows the mark, so it comes back when they rejoin and ends with `/uncuff`.
It and `/freeze` don't mix: letting a frozen person go doesn't take their handcuffs off, and taking them off doesn't let
a frozen person move.

Someone in handcuffs who sits in a vehicle has the key to get out kept from them too (`input.block`, platform build 193).
**Don't count on it:** the platform takes the name of that control without promising that the game listens. So when someone put in by `/putin` gets out in handcuffs, the officer who did it is told at once.

With `cuffs.freeze` (on by default), `nextm_jobs` keeps more of the game's controls from them, because a punch and a grab still
went through in the game: the game's light and heavy punches and its block, its actions on the person they look at (grab,
threaten, rob, talk, sell), picking up and the game's use button, the next weapon, taking cover and sprinting. With the platform
after p11.201 the game's own interactions are switched off for them too (`interaction.block`: restrain, lift, hold hands,
rob, hand over a weapon, pick up, loot, pick a lock, copy a key, a car boot, calling a vehicle). On build 196 a resource
keeps at most 16 controls from the game: the list goes from what matters most, and the rest stays on. **Don't count on any
of these either:** the platform takes the names without promising that the game listens.

So the server doesn't rely on their game. In handcuffs, nobody is hurt by them: their fists, shoves, shots and anything
they throw are cancelled before they reach anyone (a car they drive still hits). And the moment handcuffs go on, whatever
is in their hand goes: bare hands where the platform can (after p11.201), else a melee or small weapon back to the pockets, else
the weapon put away. With [`weapons.wheel`](/docs/core-config-main) on an older build, a gun may stay in the
hand, harmless.

### Gestures

With `cuffs.anims`, someone in handcuffs takes the `cuffed` pose of `Config.gestures` while on foot and standing, asked
again every second (a move of the game may end it); it stops in a vehicle, on the ground, and when the handcuffs come off.
They keep it while [led](#escort). The officer plays `cuff`, `uncuff` or `seat` for a moment as they act; walking ends it.
A clip plays the whole body, so the officer leading someone has none.

```lua
Config.gestures = {
	cuffed = { dict = "gameplay@locomotion@male_type@arrest@handcuffs@back@idle@stance_left", clip = "idle" },
	cuff = { dict = "ambient@scenarios@stand@inspect@{sex}_a@average@base", clip = "base", ms = 2500 },
	uncuff = { dict = "ambient@scenarios@stand@inspect@{sex}_a@average@base", clip = "base", ms = 2000 },
	seat = { dict = "ambient@scenarios@stand@inspect@{sex}_a@average@base", clip = "base", ms = 2000 },
}
```

`cuffed` is the game's own pose of someone arrested, hands behind the back, one clip for everyone. The officer has a standing
"inspect". Other poses for `cuffed`, both with `clip = "idle"`:

- hands in front: `"gameplay@locomotion@male_type@arrest@handcuffs@front@idle@stance_left"`
- hands up: `"gameplay@interaction_ped@surrender@idle"`

A name that doesn't exist does nothing.

The server can't move a player's character itself: their own game holds them still, and moves them only to follow an
officer who [leads them](#escort). See [limits](/docs/limits). Other
scripts can read the mark and act on it:

```lua
NextM.on("vehicleEntered", function(player, vehicle, isDriver)
	if isDriver and player:getMeta("cuffed") then
		print(player.fullname .. " drives off in handcuffs, plate " .. vehicle.plate)
	end
end)
```

## For scripts

| Metadata | What it is |
|---|---|
| `cuffed` | `true` in handcuffs, `"rope"` when tied up with a rope. Ask `if player.metadata.cuffed`, not `== true` |
| `licences` | `{weapon = true, driver = true}` |

When someone goes down, the ambulance on duty is told by itself, with how far and in which direction. To raise an
[alert](#alerts-the-dispatch), with its flashing mark and the card, from a server script:

```lua
local id, told = call("nextm_jobs", "alert", {
	x = 25.7, y = -1347.3, z = 29.5, -- where
	place = "Grove St. pharmacy", -- what the answers name, up to 80 characters
	text = "Alarm at Grove St. pharmacy.", -- the card and the chat line, up to 200 characters
	label = "Alarm", -- on the map and the card, up to 32 characters
	code = "10-90", -- optional: the radio code before the label, up to 8 characters
	icon = "blip_cash_robbery", colour = "red", -- as the platform's map.marks take them; leave out for a plain mark
	jobs = { "law" }, -- job types, on duty. Default { "law" }
	seconds = 300, -- how long it lasts, 5 to 3600. Default 300
	key = "pharmacy", -- optional: the same key while it lasts moves it and makes it longer, instead of a new one
	urgent = false, -- true: asked before what else waits
})
-- id: its number, or nil and why. told: how many were told.
call("nextm_jobs", "alertEnd", id) -- or the key: off the maps at once
```

`caller = <citizen id>` in the same table: that person reads "Help is on the way." once, when somebody goes.
`askCaller = false`: the caller, if they are on duty too, isn't asked themselves.

For a screen of your own, all for a player on duty in the alert's jobs:

```lua
call("nextm_jobs", "alertList", source) -- the alerts they hear: id, code, label, text, place, at, urgent, going, mine
call("nextm_jobs", "alertGo", source, id) -- they respond, as with Y
call("nextm_jobs", "alertLeave", source, id) -- they turn back
call("nextm_jobs", "alertClose", source, id) -- it is over, for everyone
```

`call` gives `nil` and why when `nextm_jobs` isn't running: keep a way of your own then, as `nextm_robbery` does. Or tell
the people on duty yourself:

```lua
for _, medic in NextM.getPlayersByJob("ambulance", true) do
	medic:notify("The alarm of the pharmacy rings.", "warning", 12000)
end
```
