# Inventory

What a character carries, and what is in shared containers.

## How it works

- Pockets have **slots** (30) and a **weight limit** (30 kg). Both are
  [settings](/docs/core-config-main#inventory).
- The same items share a slot, unless the item has `stack = false`: a phone or a weapon takes one slot each.
- A stack can carry **metadata**, a small table of its own: a serial number, a note. Two stacks with
  different metadata stay apart.
- Adding and taking is all or nothing. If five don't fit, none is added.
- Everything is decided on the server. The player's game only asks.

A player opens it with the inventory key, **Tab** unless changed. Beside the pockets is what lies [on the ground](#on-the-ground)
within reach, else the [bag](#bags) they carry. There they can use an item, move it, split a stack, give it to
someone within 5 metres, drop it [on the ground](#on-the-ground), or destroy it. A weapon in their hand is put away by
using it again. It doesn't open while they are down or in handcuffs, and closes when that happens to them.

With mouse and keyboard, on foot, they **go on walking** while it is open: W, A, S, D, running and jumping are still
the game's, and the pointer does everything else. So the letters of the card (use, give, drop) aren't there then. Typing an
amount takes the keyboard until it is done. In a vehicle, with a controller, or with `inventory.walk = false`, the
player stands still and the inventory has its keys.

Using an item closes the inventory. Food, drink and care take a few seconds, with a bar: stopped before the end, the item isn't used up.

With [`ui.customize`](/docs/core-config-main#ui) on, the gear of the pockets lets each player [move and size](/docs/core-interface#each-players-own-screen) the pockets, the container and the card of
the chosen item.

Which items exist, and what using one does, is in [items](/docs/core-config-items).

## On the ground

**Drop**, or a drag out of the window, puts things on the ground where the player stands. Whoever stands within 1.8 metres of them, on foot and turned to them, gets the
prompt to pick them up. Opening the inventory there shows them too, to take one thing or put one down.

With the resource `nextm_ground` they lie there as real objects: a bottle of water is a bottle, and what has no object of its
own, or a pile of different things, is a small box. Which object an item is stands in its `config.lua`. With a platform build
after p11.201 the object carries **the game's own prompt**, as the game's own things do ("Pick up: Weed ×3"), in every
world (zone), and NextM's prompt is left out there; with [`interaction = "menus"`](/docs/core-config-main) it is NextM's prompt
again. On an older platform build, `nextm_ground` needs six links in the `resources` folder, which the installer makes; its README
says how to make them by hand.

- Anyone can, with the key. **All of it** is taken at once: into the [bag](#bags) they carry as far as it goes, the rest
  into their pockets, each thing whole. If it doesn't all fit, nothing is taken: the pile opens beside them, and they take
  what they want. Two people can look through the same one.
- A bag lying there is not taken that way: the key asks whether to open it or take it, below.
- What is dropped within a metre and a half of a pile goes onto it.
- It is **not saved**: after 15 minutes, or when `nextm_core` or the server restarts, it is gone.
- Not from a vehicle, not in handcuffs, and not on a place that people use: it would take the place's prompt away.
- A character has 8 piles around at most. Both numbers are [settings](/docs/core-config-main#inventory), and so is whether
  there is any dropping at all.

## Bags

An item with [`holds`](/docs/core-config-items) is a bag: `duffelbag` is one. It has room of its own (the duffel bag: 40 slots and 50 kg, more than the pockets' 30 and 30 kg), and opens beside the pockets
of who carries it.

- What is in it goes where the bag goes: onto the ground, into a trunk, to somebody else.
- One for each person, and none inside another.
- On the ground, anyone can look into it or take it as it is. Unlike other things it is saved: it still lies there after a restart, for
  three days.
- What is in it isn't in the pockets: scripts that look for an item don't find it there, and a weapon in it can't be used.
- It can't be destroyed with things in it.

It isn't seen on the back of who carries it: platform p11.201 has no way to hang it there. `nextm_bag` does it as soon as it has one
(`props.attach`).

With [`nextm_bag`](/docs/nextm_bag), players can take one off somebody.

## The vest

`armour` is a vest: used, it goes on, and takes the hits before the health does until it is worn out. The item is used up.

- A hit that kills at once still kills. Bleeding goes past it.
- It stays with the character when they leave, and is gone when they go down.
- Another one can't go on while the present one is still as good.

## Trunks and gloveboxes

**The trunk.** On foot, behind the vehicle, at its boot and turned to it, the prompt **Open the trunk** comes, on the key of places (E).
The boot swings open while somebody looks in, and shuts when they close it, walk off or the vehicle is locked. Several people can
look in the same one. The prompt needs the resource `nextm_rear`.

**The glovebox.** From the [vehicle's panel](/docs/core-interface#the-vehicles-panel) of the quick menu, for anyone who sits in the
vehicle. It stays open as long as they sit there.

- A vehicle with papers keeps its things: in the garage, after a restart, and for its next owner.
- Any other car that somebody has taken keeps them only as long as the car is there.
- The game's parked cars have no trunk until somebody takes one.
- The trunk of a vehicle locked with [`nextm_keys`](/docs/nextm_keys) opens for nobody.
- A vehicle that is deleted for good takes what is in it along.

The file `resources/nextm_core/config/trunks.luau` says how much fits. `restart nextm_core` after a change.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `enabled` | boolean | `true` | `false`: no trunks and no gloveboxes |
| `normal` | string | `"normal"` | The size of every vehicle that isn't named under `vehicles` |
| `glovebox` | table or `false` | `{ slots = 5, maxWeight = 4000 }` | The glovebox of every vehicle that has a trunk. `false`: none |
| `sizes.small` | table | `{ slots = 12, maxWeight = 30000, reach = 3.8 }` | Sports cars and small ones |
| `sizes.normal` | table | `{ slots = 24, maxWeight = 60000, reach = 4.4 }` | The others |
| `sizes.big` | table | `{ slots = 36, maxWeight = 120000, reach = 8.5 }` | Vans, buses and trucks |
| `vehicles.none` | string | motorbikes, boats, aircraft and others | The vehicles without a trunk |
| `vehicles.small`, `vehicles.big` | string | in the file | The vehicles of these two sizes |

`maxWeight` is in grams. `reach` is the most metres from the player to the middle of the vehicle. The vehicles are written by their names in
[`config/vehicles.luau`](/docs/core-config-vehicles), with a space between them.

## Nothing twice

- All of it is decided on the server, one change after the other. Two players who reach for the same thing at the same
  moment: one has it.
- Whatever goes from one inventory to another is counted before and after. If there were suddenly more or less, or if
  something broke half way, both are put back as they were, and the console says so (`a move between … was undone`).
- Something with a slot of its own, such as a weapon, has a number that nobody else's has. It is kept with it and never
  sent to a game. When the same number turns up a second time, that copy is taken away, and the console names both places.
- What is saved is always the state of one past moment. A server that is killed loses what lay on the ground, and the
  last instant, but never has a thing in two places.

## In a script

| | |
|---|---|
| Counting | [`player:itemCount`](/docs/core-server-player#itemcount), [`player:hasItem`](/docs/core-server-player#hasitem), [`player:getInventory`](/docs/core-server-player#getinventory) |
| Giving and taking | [`player:addItem`](/docs/core-server-player#additem), [`player:removeItem`](/docs/core-server-player#removeitem), [`player:canCarry`](/docs/core-server-player#cancarry) |
| Selling | [`player:buy`](/docs/core-server-player#buy) |
| New items | [`NextM.registerItem`](/docs/core-server-functions#registeritem), [`NextM.registerUsableItem`](/docs/core-server-functions#registerusableitem) |
| Containers | [`player:openStash`](/docs/core-server-player#openstash) |

These metadata keys are shown to the player, with the item: `name`, `dob`, `citizenid`, `serial`,
`plate`, `purity` (a number, in percent) and `effects` (words). The others never leave the server: a mark you put on an item is yours alone to read.

## Stashes

A stash is a shared container: an evidence locker, a trunk, a wardrobe. It exists as soon as you name it,
and what is inside is saved.

```lua
NextM.registerPlaceType("evidence", { label = "Evidence room", prompt = "Open the locker" }, function(player, place)
	if player:hasJob("police") and player.job.onDuty then
		player:openStash("evidence:" .. place.name, { label = "Evidence", slots = 50, maxWeight = 100000 })
	end
end)
```

- Two players can have the same one open. Each sees what the other does.
- Once someone is more than 8 metres from where they opened it, it closes. So do someone's pockets, 8 metres from that
  person. Staff who look into pockets with `/openinv` may do so from anywhere, but have to go there to move something.
- Made smaller, a stash keeps what was beyond its new size: those things can be taken out, and nothing put in their place.
- Give ids a prefix of your own (`"evidence:"`), so that two scripts don't share one by accident.
- The id `"player:<citizen id>"` is someone's pockets: that is how a search works.
- The [trunk and the glovebox](#trunks-and-gloveboxes) of a vehicle with papers are `"trunk:<vehicle number>"` and
  `"glovebox:<vehicle number>"`. The number is in [`/vehicleinfo`](/docs/core-commands#vehicleinfo).

### Stashes by script

There is no function of its own for these yet. Use [`NextM.call`](/docs/core-server-functions#call). They wait, and work
on pockets too (`"player:<citizen id>"`).

| Call | Returns |
|---|---|
| `NextM.call("inventory.get", id)` | As `player:getInventory()` |
| `NextM.call("inventory.add", id, name, count, metadata)` | As `player:addItem`. `count` is needed |
| `NextM.call("inventory.remove", id, name, count, slot)` | As `player:removeItem`. `count` is needed |
| `NextM.call("inventory.setMetadata", id, slot, metadata)` | `true`, or `nil` and `not_enough_items` (an empty slot) or `invalid_metadata` |
| `NextM.call("inventory.clear", id)` | `true`. Everything in it is gone |

```lua
NextM.registerCommand("restock", { permission = "command.restock" }, function(ctx)
	NextM.call("inventory.add", "evidence:north", "evidencebag", 3)
	local locker = NextM.call("inventory.get", "evidence:north")
	ctx.reply(locker and locker.weight .. " g in the locker" or "No answer")
end)
```

## Weapons

A weapon is an item. Using it puts it in the player's hand, through the platform's `weapons` resource, which
must be running.

On platform build 193 or later, a weapon also leaves the hand when its item leaves the pockets, and when the player changes character.

A character comes into the game with empty hands, after a rejoin too: the weapon items stay in the pockets, and using one
takes it out again.

The game hands out weapons by itself too. So the server looks at each hit:
one made with a weapon that isn't in the attacker's pockets is cancelled
([`weapons.enforce`](/docs/core-config-main#weapons)). A grenade, a molotov or another throwable is one throw for each
item: in the hand there are as many as in the pockets, and each one thrown leaves them. It still counts for two minutes
after. [Guns and rounds](/docs/core-config-guns) has the guns and what they take. More in [limits](/docs/limits).
