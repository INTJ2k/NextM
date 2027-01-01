# Speedometer

What players see in a vehicle: how fast it goes, and what they should know about it. It is part of NextM's HUD, at the
bottom right above the button prompts, and there is nothing to install.

## The four looks

| `speedometer.style` | |
|---|---|
| `"tach"` | A band of revs that climbs, then runs level, its last part red. Under it the speed and the gear, small meters for the body and the fuel, and a row of lights. Over it the vehicle's name |
| `"digits"` | Big figures, the gear, a box of four lights and the fuel |
| `"dial"` | Round: a band around the speed, with the fuel at its foot |
| `"bars"` | The number over straight bars |

`"tach"` is the one of the [settings](/docs/core-config-main#speedometer) as they come. The side of the screen, km/h or mph and who sees it are
there too. Each player chooses km/h or mph for themselves with [`/units`](/docs/core-commands#units).

## What it shows

| | When |
|---|---|
| Speed | Always. With `"dial"` and `"bars"`, the band fills up to the speed set in `speedometer.full` |
| Name | With `"tach"`: as [`config/vehicles.luau`](/docs/core-config-vehicles) calls the vehicle |
| Gear | For cars: P (engine switched off, standing), N (standing), D (forwards), R (backwards) |
| Fuel | With [`nextm_fuel`](/docs/nextm_fuel). Red at 15% and under |
| Body | How whole it is. Red when it is badly damaged |
| Way gone | For an [owned vehicle](/docs/core-vehicles), with `"dial"` and `"bars"`. The server counts it, and keeps it with the papers |
| Headlights, full beams, indicators | While they are on, for the driver: the game of a passenger can't read them |
| Engine | While it can't run or is switched off: no key, no fuel, or the driver turned it off in the [quick menu](/docs/core-interface#the-quick-menu) |
| Doors | While one is open, with `"tach"` and `"digits"` |
| Lock | While the vehicle is locked, with [`nextm_keys`](/docs/nextm_keys) |

It depends on the vehicle:

| Vehicle | What changes |
|---|---|
| Cars, motorbikes | All of the above |
| Boats | Knots, except with `"tach"`. No lights, no gear |
| Aircraft | Knots, except with `"tach"`, and the altitude with the other three. No lights, no gear |
| Bicycles, wheelchairs, kayaks | No fuel, no body, no lights, no gear |

NextM knows boats, aircraft and bicycles by their model. A model it doesn't know is shown as a car.

It comes and goes with the rest of the HUD: it is not there in the inventory, the character list, a loading screen or the
game's map, and it moves with [`/hudzone`](/docs/core-commands#hudzone). With `hud = "off"` there is none.

## What it can't show

The platform tells a script neither the revs of an engine nor its real gear. So the band of `"tach"` is worked out from the speed, for the
eye only, and in the other looks the band is the speed's, without a red zone. The gear only says which way the car goes. The
speed is measured from the way the player goes, over a quarter of a second. A script that knows the revs or the gear can say them, below.

## From your own script

On platform build 193 or later, a script can put what it knows on someone's speedometer: a fuel script of your own, a
seatbelt. Say it when it changes.

```lua
call("nextm_core", "vehicleHud", source, { fuel = 62 })
```

| Field | Type | What shows |
|---|---|---|
| `fuel` | number | The fuel band, 0 to 100. `nextm_fuel` says it too: don't use both |
| `engine` | boolean | `false`: the engine's light |
| `belt` | boolean | `false`: the seatbelt's light, except with `"digits"` |
| `locked` | boolean | `true`: the lock's light, except with `"digits"`. `nextm_keys` says it too |
| `rpm` | number | The band becomes the engine's, 0 to 1, with a red zone from 0.85 |
| `gear` | number | The gear, in place of P, N, D and R. 0 is N, below 0 is R |
| `odometer` | number | The way gone, in kilometres. NextM says it for owned vehicles |

`false` takes a number away again. `true` puts the engine's and the seatbelt's light out, `false` the lock's. What you say stays until you say something else, so take it
back when they get out. The call answers `false` for someone who plays no character.

A client script does the same for its own player, without `source`: `call("nextm_core", "vehicleHud", { rpm = 0.6 })`.
