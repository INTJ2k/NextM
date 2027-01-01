# أسماء السيارات

الملف `resources/nextm_core/config/vehicles.luau`. `Config.vehicleModels` يعطي كل مركبة في اللعبة اسم، عشان
ما يحتاج أحد يكتب hash: `/givevehicle 12 thrax`، أو `player:giveVehicle("thrax")` في سكربت. الحروف الكبيرة والمسافات
والشرطات السفلية ما تفرق.

```lua
Config.vehicleModels = {
	thrax = { model = "98616824b640027a", label = "Thrax" },
	tulip = { model = "3d45e1e69ec09232", label = "Tulip" },
}
```

## الإعدادات

| في المركبة | النوع | وش يسوي |
|---|---|---|
| اسمها | string | اللي يكتبه الناس. حروف وأرقام |
| `model` | string | hash المركبة 64-bit في اللعبة، بالـ hex |
| `label` | string | اسمها في القوائم، إلا إذا اللي يعطيها قال غير كذا |

الملف فيه أكثر من 300 مركبة، من السيارات للقوارب والطائرات. ضيف أسطرك، أو غير label؛ وبعدها
`restart nextm_core`. المركبة اللي مو في القائمة تقدر تعطيها بالـ hash حقها.

وش تبيع الوكالات، وبكم، قائمة ثانية: شوف [`nextm_shops`](/docs/nextm_shops).

## القائمة

### سوبر (Super)

| الاسم | وش هي | Hash |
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

### رياضية (Sports)

{{list:core-config-vehicles-1}}

### رياضية كلاسيكية (Sports Classics)

{{list:core-config-vehicles-2}}

### عضلات (Muscle)

{{list:core-config-vehicles-3}}

### كوبيه وسيدان (Coupes & Sedans)

{{list:core-config-vehicles-4}}

### جيوب وبيك أب (SUVs & Pickups)

{{list:core-config-vehicles-5}}

### طرق وعرة (Off-Road)

{{list:core-config-vehicles-6}}

### دبابات وسياكل (Motorcycles & Bicycles)

{{list:core-config-vehicles-7}}

### طوارئ وعسكرية (Emergency & Military)

{{list:core-config-vehicles-8}}

### هليكوبترات (Helicopters)

| الاسم | وش هي | Hash |
|---|---|---|
| `buzzard` | Buzzard | `964e35f77d2e6f77` |
| `maverick` | Maverick | `7261f9eaa39b720e` |
| `seasparrow` | Seasparrow | `a71a14de62abc578` |
| `supervolito` | Supervolito | `1b71d2901009eb57` |
| `swift` | Swift | `82db2b6c2c21a79a` |
| `volatus` | Volatus | `d1ac77f0e14dbc67` |

### طائرات (Planes)

{{list:core-config-vehicles-9}}

### قوارب (Boats)

{{list:core-config-vehicles-10}}

### صناعية وخدمية (Industrial & Utility)

{{list:core-config-vehicles-11}}

### فانات وباصات (Vans & Buses)

{{list:core-config-vehicles-12}}

### شرطة وخدمات (Police & Service)

{{list:core-config-vehicles-13}}
