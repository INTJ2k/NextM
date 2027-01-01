# Vehicle names

The file `resources/nextm_core/config/vehicles.luau`. `Config.vehicleModels` gives each vehicle of the game a name, so that
nobody has to type a hash: `/givevehicle 12 thrax`, or `player:giveVehicle("thrax")` in a script. Capitals, spaces and
underscores don't matter.

```lua
Config.vehicleModels = {
	thrax = { model = "98616824b640027a", label = "Thrax" },
	tulip = { model = "3d45e1e69ec09232", label = "Tulip" },
}
```

## Settings

| In a vehicle | Type | What it does |
|---|---|---|
| its name | string | What people type. Letters and digits |
| `model` | string | The 64-bit hash of the vehicle in the game, in hex |
| `label` | string | What it is called in menus, unless whoever gives it says otherwise |

The file has more than 300 of them, from cars to boats and planes. Add your own lines, or change a label; then
`restart nextm_core`. A vehicle that isn't in the list can still be given by its hash.

What dealerships sell, and for how much, is another list: see [`nextm_shops`](/docs/nextm_shops).

## The list

### Super

| Name | What it is | Hash |
|---|---|---|
| `coquettewrapped` | Coquette (Wrapped) | `96f79e5e3405b7e9` |
| `emerus` | Emerus | `9132b1fa6b156c7c` |
| `furia` | Furia | `53a3f4ae497e0c3b` |
| `tempesta` | Tempesta | `c5dfeb180225a12a` |
| `tempestablack` | Tempesta (Black) | `c5dfeb180225a12a` |
| `tempestawrapped` | Tempesta (Wrapped) | `c5dfeb180225a12a` |
| `thrax` | Thrax | `98616824b640027a` |
| `vitello` | Vitello | `b6d4dcd1e5accbe0` |
| `zorrusso` | Zorrusso | `e2db600c92ac9f01` |

### Sports

{{list:core-config-vehicles-1}}

### Sports Classics

{{list:core-config-vehicles-2}}

### Muscle

{{list:core-config-vehicles-3}}

### Coupes & Sedans

{{list:core-config-vehicles-4}}

### SUVs & Pickups

{{list:core-config-vehicles-5}}

### Off-Road

{{list:core-config-vehicles-6}}

### Motorcycles & Bicycles

{{list:core-config-vehicles-7}}

### Emergency & Military

{{list:core-config-vehicles-8}}

### Helicopters

| Name | What it is | Hash |
|---|---|---|
| `buzzard` | Buzzard | `964e35f77d2e6f77` |
| `maverick` | Maverick | `7261f9eaa39b720e` |
| `seasparrow` | Seasparrow | `a71a14de62abc578` |
| `supervolito` | Supervolito | `1b71d2901009eb57` |
| `swift` | Swift | `82db2b6c2c21a79a` |
| `volatus` | Volatus | `d1ac77f0e14dbc67` |

### Planes

{{list:core-config-vehicles-9}}

### Boats

{{list:core-config-vehicles-10}}

### Industrial & Utility

{{list:core-config-vehicles-11}}

### Vans & Buses

{{list:core-config-vehicles-12}}

### Police & Service

{{list:core-config-vehicles-13}}
