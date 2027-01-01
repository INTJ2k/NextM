# الأشكال

الملف `resources/nextm_core/config/models.luau`. `Config.models` فيه الأشكال اللي تقدر تختار منها الشخصية
الجديدة: `m` للرجال، و`f` للنساء.

```lua
Config.models = {
	m = {
		{ id = "casual", label = "Casual", model = "1daa0fb76a94fc2c" },
	},
	f = {
		{ id = "casual", label = "Casual", model = "2bca866ce8670f3e" },
	},
}
```

## الإعدادات

| في الشكل | النوع | وش يسوي |
|---|---|---|
| `id` | string | اسم من عندك، مختلف عن باقي أسماء القائمة |
| `label` | string | اللي يقراه اللاعبين |
| `model` | string | الهاش 64-bit لشخص في اللعبة، بالـ hex |
| `made` | boolean | `true`: شخص مفصّل بـ [`nextm_character`](/docs/nextm_character). اللاعب اللي لعبته تقدر تسويه تنعرض له هالأشكال بس، وغيره ينعرض له الباقي بس |

بدون `nextm_character`، شيل الشكلين `face` من القوائم.

فيه هاشات أكثر في ملف المنصة `resources/peds/peds.txt`.

أول شكل في كل قائمة بدون `made` هو اللي يعطيه [`/char new`](/docs/core-commands#char). شيل شكل من القائمة
ما يغير الشخصيات اللي عندها. وشكل الشخصية ما يتغير بعدين، وما فيه ملابس
تختارها: شوف [الحدود](/docs/limits).
