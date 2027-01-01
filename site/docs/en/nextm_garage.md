# nextm_garage

Garages and the impound. A dealership from [`nextm_shops`](/docs/nextm_shops) stores what it sells in a garage.

In their own vehicle, at the wheel, the key of a garage asks to put it away: they are put down beside it, and it goes. On foot it
opens the page of their vehicles, a card for each: its plate, how far it was driven, what is in the tank (with
[`nextm_fuel`](/docs/nextm_fuel)), and where it is. From there they store the one parked there, or take one out. To store it on foot, it must be
their own, empty, and within 25 metres. The page shows 120 vehicles at most.

## Places

| Type | What players do there |
|---|---|
| `garage` | Store their vehicle, take one out |
| `impound` | Pay the fee of an impounded vehicle and get it back at once. Also has a vehicle fetched that is out and lost, for `towFee` |
| `vehiclespawn` | Nothing, players don't see it. Optional: where the vehicles of the place **with the same name** appear, and which way they face. An impound can have more: name them like it with `-2`, `-3`... Without one, they appear in front of the player |

| Setting | For | What it does |
|---|---|---|
| `job` | the first two | Only for people with this job |
| `grade` | the first two | With `job`: from this grade up |
| `heading` | `vehiclespawn` | The way vehicles face, in degrees: 0 north, 90 west |

A garage with a proper parking spot, facing west:

```text
/place add garage north North garage
/place add vehiclespawn north
/place set 8 heading 90
```

Stand at the door for the first line, and on the parking spot for the second, less than 150 metres away. `8` is
the number the second line answered.

An impound with three spots where paid vehicles come out:

```text
/place add impound city City impound
/place add vehiclespawn city
/place add vehiclespawn city-2
/place add vehiclespawn city-3
```

More on putting places down: [Places](/docs/core-places).

## Configuration

`resources/nextm_garage/config.luau`. After a change: `restart nextm_garage`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `reach` | number | `10` | Metres. Someone who goes further away is done |
| `anyGarage` | boolean | `false` | `true`: every garage gives every stored vehicle |
| `accounts` | list | `{ "cash", "bank" }` | What the impound takes, in the order shown |
| `towFee` | number | `750` | What the impound asks to fetch a vehicle left somewhere, sunk or wrecked. `nil`: it doesn't do that |
| `pause` | number | `3` | Seconds between two vehicles |
| `spotRoom` | number | `3.5` | Metres. Someone this close to an impound's spot makes it taken: the vehicle comes out at another |
| `Config.text` | table | | Every text players read, by language |

What the impound asks, and where vehicles go when people leave, are
[settings of the core](/docs/core-config-main#vehicles).

## Good to know

- Each person can have one vehicle out. When they take out another one, the one before goes home by itself if it is
  empty.
- A vehicle is stored under the **name** of the garage. If you remove or rename a garage, what was in it can be
  taken out at any other one. So can a vehicle left in the garage of a job its owner has lost.
- A vehicle kept in the garage of a home ([`nextm_homes`](/docs/nextm_homes)) is shown with the name of that home, and comes out only
  there, even with `anyGarage`. Once they lose that home, any garage gives it out.
- If the console names a place of type `dealerdelivery` in `config/places.luau`, write `garage` there instead.
- A vehicle that was paid for at the impound comes out there at once. With several spots the player picks one, or
  **Leave it at** the garage; closing the menu takes the nearest free spot. With one spot, that one; with none, in
  front of them. If it can't come out (another one of theirs is in use, no room anywhere), it waits at the nearest
  garage without a `job`, and they are told which.
- There are no commands.

## For scripts

Everything about vehicles is in [Vehicles](/docs/core-vehicles). To find a garage:
`NextM.getPlaces("garage")`.
