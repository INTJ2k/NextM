# الأغراض

الملف `resources/nextm_core/config/items.luau`. `Config.items` هي قائمة الأغراض، بالاسم: حروف
وأرقام و`-` و`_`. والسكربت يقدر يضيف غرض بـ [`NextM.registerItem`](/docs/core-server-functions#registeritem)،
بنفس الشكل.

```lua
Config.items.lemonade = { label = "Lemonade", weight = 400, description = "Cold.", use = { thirst = 30 } }
```

حط أسطر مثل هذي في آخر الملف، أو اكتب نفس الشيء داخل القائمة.

## الإعدادات

| في الغرض | النوع | بدونه | وش يسوي |
|---|---|---|---|
| `label` | string | لازم | اللي يقراه اللاعبين |
| `weight` | number | 0 | وزن الوحدة بالجرام |
| `description` | string | | سطر في الحقيبة |
| `holds` | table | ولا شيء | `{ slots = 20, maxWeight = 25000 }` يخليه [شنطة](/docs/core-inventory#bags) |
| `stack` | boolean | `true` | `false`: واحد في كل خانة، للأشياء اللي لها تاريخ خاص |
| `use` | table | | وش يصير لما يستخدمه اللاعب. بدونه ما يصير شيء، إلا إذا سكربت تكفل فيه |

| في `use` | النوع | وش يسوي |
|---|---|---|
| `hunger`, `thirst` | number | ينضاف لهذي الحاجة، اللي تمشي من 0 إلى 100 |
| `anim` | string | [الحركة](/docs/core-config-anims) أثناء الاستخدام. بدونها `eat` للأكل و`drink` للمشروب |
| `health` | boolean | `true`: صحة كاملة |
| `armour` | number | [درع](/docs/core-inventory#the-vest) يتحمل هالقد من الضرر، لين 100، قبل الصحة |
| `ms` | number | كم ياخذ استخدامه، بالملي ثانية، مع شريط. بدونه الأكل والشرب ياخذ قد حركته |
| `weapon` | string | يحط سلاح في اليد: اسم من [`config/weapons.luau`](/docs/core-config-weapons) أو [`config/guns.luau`](/docs/core-config-guns) |
| `ammo` | string | يدخل في السلاح اللي في اليد: اسم من `Config.ammo` في [`config/guns.luau`](/docs/core-config-guns) |
| `keep` | boolean | `true`: ما يخلص |

الغرض اللي ينستخدم بهذي الطريقة يروح، إلا إذا كان `keep` يساوي `true`. ولأي شيء ثاني اكتب سكربت:
[`NextM.registerUsableItem`](/docs/core-server-functions#registerusableitem).

## الأغراض الافتراضية

| | |
|---|---|
| أكل وشرب | `bread`، `sandwich`، `burger`، `orange`، `water`، `cola`، `coffee` |
| العلاج | `medkit` (صحة كاملة وكل جرح يتعالج)، `armour` (درع)، `bandage` ([`nextm_injuries`](/docs/nextm_injuries))، `defib` (للإسعاف) |
| الشرطة | `handcuffs`، `evidencebag` |
| شنطة | `duffelbag` |
| مع [`nextm_phone`](/docs/nextm_phone) | `phone`، `phone_pro`، `phone_classic`، `phone_edge`، `phone_slim`، `phone_blue` |
| مع [`nextm_fishing`](/docs/nextm_fishing) | `fish` |
| مع [`nextm_grow`](/docs/nextm_grow) | `weed`، `coke` |
| مع [`nextm_robbery`](/docs/nextm_robbery) | `goldwatch` |
| مع [`nextm_id`](/docs/nextm_id) | `idcard` |
| مع [`nextm_radio`](/docs/nextm_radio) | `radio` |
| في اليد | `pistol`، `rifle`، `bat`، `golfclub`، `sledgehammer`، `machete`، `knife`، `crowbar`، `molotov`، `stickybomb`، `grenade`، `flashbang`، `flashlight`، `binoculars`، `fishingrod` |
| مع [`nextm_keys`](/docs/nextm_keys) | `lockpick` |
| مع [`nextm_repair`](/docs/nextm_repair) | `repairkit` |
| مع [`nextm_rope`](/docs/nextm_rope) | `rope` |
| لسكربتاتك: ما يصير شيء لما تنستخدم | `lighter`، `scrap` |

الأسلحة النارية وطلقاتها أغراض بعد: شوف [الأسلحة](/docs/core-config-guns). السلاح اللي ما يتكدس ياخذ رقم تسلسلي خاص فيه.

## حذف غرض

الناس اللي عندهم منه يبقى معهم. يطلع باسمه، وما ينستخدم، ويرجع يشتغل إذا رجعت الغرض.

صورة الغرض تنختار من اسمه. ما لها إعداد.
