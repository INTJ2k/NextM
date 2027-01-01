# الحركات

الملف `resources/nextm_core/config/anims.luau`، وفيه `Config.anims`. وش تسوي الشخصية وهي تاكل أو تشرب أو طايحة على
الأرض، ووش يكون في يدها. لو تبي قائمة حركات يختار منها اللاعبين، شوف [`nextm_emotes`](/docs/nextm_emotes).

```lua
Config.anims = {
	burger = {
		dict = "ambient@iteminteraction@eat@multibite@sandwich@righthand@male",
		clip = "bite_a",
		ms = 3500,
		prop = { model = "b1878daf5ddee55a", bone = 371 },
	},
}
```

الغرض يحدد وحدة منها بـ [`use.anim`](/docs/core-config-items): `use = { anim = "burger", hunger = 45 }`. بدونه، الأكل ياخذ `eat`
والمشروب ياخذ `drink`.

| الحركة | متى |
|---|---|
| `eat`, `sandwich`, `burger` | الأكل |
| `drink`, `can`, `coffee` | المشروبات |
| `vest` | يلبس درع |
| `down` | على الأرض |
| `carried`, `carried_f`, `dragged` | [مشيول أو مسحوب](/docs/core-interface#dragging-and-carrying) من أحد. و`carried_f` للنساء |
| `trunk_open`, `trunk_close` | عند شنطة السيارة |
| `bag_in`, `bag_out`, `bag_down`, `bag_up` | شنطة: شي يدخل فيها أو يطلع، أو تنحط، أو تنرفع |

## الإعدادات

| في الحركة | النوع | وش يسوي |
|---|---|---|
| `dict`, `clip` | string | أسماء اللعبة نفسها للحركة. `{sex}` تصير `male` أو `female` |
| `ms` | number | كم تستمر، بالملي ثانية. بدونه تستمر إلى أن ينهيها شيء |
| `once` | boolean | `true`: لآخرها وبس، ما تنعاد |
| `prop` | table | وش في اليد: `model`، وهو الهاش 64-bit بالـ hex، و`bone`، و`371` لليد اليمين |

المشي ينهي الحركة اللي فيها `ms`. عشان تغير الأكل أو الوضعية، حط أسماء ثانية هنا، وبعدين `restart nextm_core`. والحركة اللي
مو موجودة ما تسوي شيء: الناس ياكلون بدون ما يتحركون.
