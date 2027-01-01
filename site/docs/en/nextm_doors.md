# nextm_doors

Locks for the game's own doors, garages and gates. Staff stand in front of a door, type `/door`, and choose who opens it: everyone, a
job, a gang, whoever has an item, or whoever knows a code. Players see what the key does when they are close.

A garage or a gate can open and shut with the key. An ordinary door is locked and unlocked, and people push it open.

Doors of homes that players buy are the business of [`nextm_homes`](/docs/nextm_homes), not of this script.

## What the server needs

`empty_world = true` in `server.toml`. The platform lets a script lock doors only then. Without it `/door` says so and does nothing.

## Commands

### /door

```text
/door [number]
```

Locks the door in front of you, or opens its menu if it has a lock already. With a number: that door. Stand at it, as
a door the script doesn't know yet is kept with the spot you stand at.

**Who may:** admin (the permission `command.door`)

**Example:** `/door 13c0611016f81938`

### /doors

```text
/doors
```

Every door with a lock, whether it is locked, and how far it is. Choose one to change it. It shows 150 at most.

**Who may:** admin (the permission `command.door`)

## Your first lock

1. Stand in front of the door, less than 4 metres away, and type `/door`.
2. If the script doesn't know this door yet, it asks for its number: press `F9`, type `doorprobe 1`, and copy the 16 letters and digits of
   the door.
3. Give it a name: players read it next to the key, as in **Open: Garage**.
4. `Opens and shuts with the key`: leave it on for a garage or a gate. Off, for an ordinary door: the key only locks it.
5. **Everyone may use it:** leave it on for a door that everyone opens. Turn it off to choose who.
6. **Both leaves** is there when another door is within 3 metres: a double door then has one lock.

The door is locked from then on, and its menu opens.

## The menu of a door

| Line | What it does |
|---|---|
| **Open it**, **Shut it**, **Lock it**, **Unlock it** | Does it now |
| `Opens and shuts with the key` | On for garages and gates, off for a door people push |
| **Opens the other way** | If it goes the wrong way, or doesn't move |
| **Everyone may use it** | On: the lines below don't count |
| **Add a job**, **Add a gang** | Who opens it, and from which grade. Choose the line of a job or gang to take it off |
| **The key: an item** | Whoever has this [item](/docs/core-config-items) opens it. It isn't used up. Empty: no key |
| **Code** | Up to 12 letters and digits. Whoever types it opens the door. Empty: no code |
| **Locks itself after** | Seconds, up to 3600. `0`: it stays as it was left |
| **Within** | How close one must be, 1 to 15 metres. More for a gate that is opened from a car |
| **Name** | What players read |
| **Go there** | Takes you to it |
| **Take the lock off** | The door is as the game has it again |

One of them is enough: with a job, an item and a code on the same door, any of the three opens it. A door with none of them opens for
nobody but from this menu.

An armoury that police open from grade 2 and that locks itself: **Everyone may use it** off, **Add a job** Police from grade 2, **Locks itself after**
10.

## Configuration

`resources/nextm_doors/config.luau`. After a change: `restart nextm_doors`. The doors aren't in it: they are chosen in the game.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `reach` | number | `2` | Metres: how close one must be. A door may have its own, **Within** |
| `find` | number | `4` | Metres: how far `/door` looks for a door |
| `shut` | number | `4` | Seconds a garage or a gate takes to come down. It is locked after that |
| `pair` | number | `3` | Metres: another door this close is offered as the second leaf |
| `duty` | boolean | `true` | A job opens its doors only on duty. `false`: always |
| `code.tries` | number | `3` | Wrong codes in a row before a pause |
| `code.wait` | number | `60` | Seconds of that pause |
| `code.remember` | boolean | `true` | Who typed the right code isn't asked again, until it changes or the script restarts |
| `Config.text` | table | | Every text players read, by language |

`doors.luau` is the list of doors that `/door` finds by itself. It covers a part of the city; any other door works with its number.

## Good to know

- 256 doors at most, each leaf counted. That is the platform's limit for all scripts together, and `nextm_homes` takes from it too.
- A lock is for everyone at once: when somebody opens a door, it is open for all, until it is locked again.
- Doors are kept in the script's own database, in the table `nextm_doors`. After a restart a door is as it was; one that locks itself starts
  locked.
- Nobody uses a door while down or in handcuffs.
- Don't give a door of a home a lock here: two scripts would lock and unlock the same door.

## For scripts

```lua
local ok, reason = call("nextm_doors", "setDoor", "Vault", false) -- by name or number of the lock; true locks it
local list = call("nextm_doors", "doors") -- {{id, name, locked, x, y, z}, ...}
```

`setDoor` gives `true`, or `nil` and a reason: `invalid` or `unknown`. If two doors have the same name, use `id`.

Each time a door is locked or unlocked, the server event `nextm_doors:changed` says which. `source` is `nil` when it locked itself or a script
did it:

```lua
on("nextm_doors:changed", function(id, name, locked, source)
	print(`{name} is {locked and "locked" or "open"}`)
end)
```
