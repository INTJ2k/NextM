# nextm_keys

Keys for owned vehicles. A key locks and unlocks the doors, and starts the engine. Without one the engine stays off, and whoever gets into a
locked vehicle is put out again.

- The owner always has a key.
- `/keys` lends one to someone close by, and takes it back.
- A [key to one car](/docs/nextm_homes#the-garage) given in `nextm_homes` works here too.
- A lockpick can do without, with a steady hand.

Cars of the street and cars that staff bring with `/car` have no owner, so they need no key and can't be locked. Some of the street's are
locked by the game itself: a lockpick opens those.

Needs platform build 193 or later. Someone with an older one is told to update, and can drive everything meanwhile.

## Commands

### /keys

```text
/keys
```

Their vehicles that are out. Choose one to lend a key to somebody next to you, or to take one back.

**Who may:** everyone, for their own vehicles

## Locking the doors

Press `L` next to your vehicle, or in it: it locks, and the next time it unlocks. The key is
[`keys.lock`](/docs/core-config-main#keys) of `nextm_core`. It takes the nearest vehicle within 7 metres that you have a key for, your own and lent ones
first.

- Whoever is inside when it is locked may stay, and gets out as usual.
- Someone without a key who gets into a locked vehicle is put out at once, and told that it is locked.
- Someone with a key who gets in unlocks it.
- The trunk of a locked vehicle is locked too.
- A vehicle that is stored and taken out again is unlocked. So are all after a restart of `nextm_keys`.

## Lent keys

A key is for one outing of a vehicle. It ends when:

- the vehicle is stored, fetched or impounded;
- it is sold or given to someone else;
- its owner takes it back, even while the other one is driving;
- the server, `nextm_core` or `nextm_keys` restarts.

## Lockpicks

The item `lockpick` opens the doors of a locked vehicle, and forces the ignition of one you have no key for. They are two locks: opening the
doors doesn't start the engine.

1. **At the door:** stand beside it and press the key at **Pick the lock**, or use the item. **At the wheel:** use the item.
2. **Feel out the lock:** the mouse turns the pick. The left bow fills the closer you are to the right spot. Hold it there until the right bow is full.
   You have 20 seconds. `Escape` or `X` stops.
3. **A bar fills**, for 12 seconds. You stand still the whole time.
4. The lock gives, and the lockpick may break: 40 % of the time, whether it worked or not.

An ignition that was forced can be started by that person until the vehicle is stored.

Each try on an owned vehicle may reach the police on duty: what vehicle, its plate, how far and in which direction. The owner isn't told that
somebody forced it. A try on a car of the street tells nobody.

No shop sells lockpicks until you add them to a list of [`nextm_shops`](/docs/nextm_shops):
`{ name = "lockpick", price = 120, max = 3 }`.

The key at the door needs the script `nextm_rear`. Without it, use the item.

## Configuration

`resources/nextm_keys/config.luau`. After a change: `restart nextm_keys`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `command` | string | `"keys"` | The name of the command |
| `reach` | number | `5` | Metres between two people when a key is lent |
| `jobs.law`, `jobs.mechanic` | boolean | `true` | Types of jobs that can start and lock any vehicle while on duty. `false`: they need a key too. Add a line for another type |
| `forced.after` | number | `6` | Seconds a driver without a key is given before the way counts |
| `forced.metres` | number | `150` | Metres they may go then. Further, and the vehicle goes back to its garage |
| `lock.reach` | number | `7` | Metres to the middle of the vehicle one locks |
| `lock.pickReach` | number | `3.5` | Metres to the middle of the vehicle whose door one picks |
| `lockpick.ms` | number | `12000` | How long the bar takes, in thousandths of a second |
| `lockpick.chance` | number | `100` | Percent: the lock gives at the end of the bar |
| `lockpick.breaks` | number | `40` | Percent: the lockpick is gone, whether it worked or not |
| `lockpick.alarm` | number | `50` | Percent: the police hear of it |
| `lockpick.pause` | number | `5` | Seconds between two tries |
| `lockpick.tells` | string | `"law"` | Type of the jobs told, on duty. `""`: nobody |
| `lockpick.seconds` | number | `20` | Seconds to feel out the lock |
| `lockpick.give` | number | `11` | Degrees: how wide the right spot is, to each side. More is easier |
| `lockpick.hold` | number | `1.4` | Seconds it must be held there |
| `Config.text` | table | | Every text players read, by language |

## Good to know

- **A changed game can ignore the engine.** The server decides who has a key, but only the driver's own game can keep the engine off.
  The server watches: someone who drives on without a key is put out after 150 metres, and the vehicle goes back to its garage. Its
  owner is told.
- The server looks twice a second, and learns which owned vehicle it is within another second. So an engine may run for a moment
  before it stops.
- A [service vehicle](/docs/nextm_jobs#service-vehicles) of `nextm_jobs` starts for whoever took it and their colleagues on duty. It can't be
  locked.
- After a restart of `nextm_keys` alone, a vehicle whose owner isn't connected is free until somebody gets in again.
- Nobody uses keys or lockpicks while down or in handcuffs.

## For scripts

Each time a try rings, the server event `nextm_keys:alarm` says who and which vehicle. Use it for a dispatch of your own, and set
`lockpick.tells` to `""`:

```lua
on("nextm_keys:alarm", function(source, vehicle)
	print(`player {source} is forcing {vehicle.label}, plate {vehicle.plate}`)
end)
```

Whether somebody has a key for a vehicle, as the engine sees it but without the jobs' rule: the owner, a key lent or
forced, a service vehicle of their own or of their job on duty. `nil` for a vehicle `nextm_keys` knows nothing of (no papers,
no service vehicle). `nextm_trunk` uses it.

```lua
local has = call("nextm_keys", "hasKey", source, car) -- car: the vehicle's number in the shared world
local locked = call("nextm_keys", "isLocked", car) -- true while its doors are locked
```

To keep an engine off in a script of yours as well, call `car.engine(false)` on every frame while you need it, and `car.engine()` to
let go. The platform has one hold for all resources, and the last to ask has it: asked for once, yours would be lost when another
resource lets go. Never call `car.engine(true)`: that starts an engine `nextm_keys` keeps off.
