# قائمة الوظيفة

زر واحد، **F5** إلا إذا غيره السيرفر، يفتح قائمة باللي تقدر تسويه وظيفة اللاعب: كلبشة، تفتيش، غرامة،
علاج، تدخّل أحد سيارة، تعطي فاتورة. بدون أي أمر تكتبه ولا رقم لاعب تدور عليه. واللي يقدر أي أحد يسويه،
مهما كانت وظيفته، في [قائمة الإجراءات](#the-actions-menu)، على نفس الزر: الإعدادات تجي والثنتين قائمة وحدة.

هي واجهة القوائم لـ [إجراءات الوظايف](/docs/core-interaction). إذا المنصة فيها تصويب اللعبة و
[`interaction`](/docs/core-config-main#interaction) هو `"native"`، تكون نفس الإجراءات عليه بعد، وتنسوي على اللي
يطالعه اللاعب؛ والقوائم تبقى اختصار. ومع `interaction = "menus"`، القوائم هي الطريقة الوحيدة.

- تفتح لأحد وظيفته فيها سطر واحد على الأقل، وهو في الدوام. الوظيفة اللي فيها
  [`duty = false`](/docs/core-config-jobs#settings) دايم في الدوام. وإذا كان برا الدوام، ينقال له يدخل الدوام
  أول. ومع وظيفة ما لها أسطر، الزر ما يسوي شي.
- كل سطر يظهر من الرتبة اللي يحتاجها.
- الإجراء اللي ينسوي على أحد ينسوي على **أقرب لاعب** ضمن مسافته، حسب مكان وقوف الكل عند
  السيرفر. ما فيه قائمة تختار منها. وإذا ما فيه أحد قريب كفاية، ينقال للاعب وما يصير شي.
- إجراء [المنطقة](/docs/core-interaction#what-each-mode-shows) يظهر واللاعب واقف فيها. الإجراءات على السيارات
  وأشخاص السيرفر والمجسمات على تصويب اللعبة بس.
- بعد الاختيار، الـ resource اللي عطى السطر يفحص كل شي من جديد، مثل أمره: الوظيفة، الرتبة، الدوام،
  الأغراض، المسافة، وحالة الشخصين. القائمة اختصار، مو صلاحية.

## قائمة الإجراءات

أسطر الإجراءات المسجلة بـ [`everyone = true`](/docs/core-interaction#registeraction)،
اللي عند كل شخصية مهما كانت وظيفتها أو رتبتها أو دوامها. عنوان القائمة **Actions** إذا ما فيها سطر من وظيفة. أسطر
resources حقت NextM:

| السطر | من |
|---|---|
| تاخذ الشنطة (من أقرب واحد في المدى ما يقدر يمنعك) | [`nextm_bag`](/docs/nextm_bag) |
| النبتة أو المحطة اللي هنا | [`nextm_grow`](/docs/nextm_grow) |
| إصاباتي (وش اللي يوجعك، وضماداتك) | [`nextm_injuries`](/docs/nextm_injuries) |

إذا ما فيه سطر يظهر (ما فيه resource من هذا، أو سطر منطقة وأنت برا منطقته)، الزر ما يسوي شي. والباقي يشتغل
مثل قائمة الوظيفة: أقرب لاعب، والمناطق، والـ resource يفحص كل شي من جديد.

## الأزرار

`keys.actions` و`keys.jobmenu` في [`config/config.luau`](/docs/core-config-main#keys)، وافتراضياً الاثنين `"f5"`.
و`""` يقفل الزر. في يد التحكم ما فيه زر إلا إذا حطيت واحد في `pad.actions` أو `pad.jobmenu`، مثل
`"lb+left"`.

الاثنين على نفس الزر: هذا الزر يفتح قائمة وحدة فيها الاثنين، أسطر الوظيفة وأسطر الكل. تاخذ اسم الوظيفة إذا فيها سطر من
الوظيفة، وإلا **Actions**. عطهم زرين عشان تفصلهم:

```lua
Config.keys.actions = "f5"
Config.keys.jobmenu = "f4"
Config.pad.jobmenu = "lb+left"
```

لعبة اللاعب بس تقول إن زر انضغط. أي أسطر موجودة، وعلى مين ينسوي الإجراء، السيرفر هو اللي
يقرر.

## أسطر resources حقت NextM

| الوظيفة | الأسطر | من |
|---|---|---|
| الشرطة (النوع `law`) | كلبشة، فك الكلبشات، تفتيش، غرامة (نموذج يسأل عن المبلغ والسبب)، الرخص (تعطي أو تسحب، وحدة وحدة)، مرافقة وإيقاف المرافقة، إدخال السيارة، إنزال من السيارة | [`nextm_jobs`](/docs/nextm_jobs) |
| الشرطة (النوع `law`) | جهاز الشرطة، زر الاستغاثة | [`nextm_police`](/docs/nextm_police) |
| الشرطة (النوع `law`) | تاخذ النبتة أو المحطة اللي هنا | [`nextm_grow`](/docs/nextm_grow) |
| الإسعاف (النوع `medical`) | إنعاش (أقرب واحد طايح)، [فحص](/docs/nextm_jobs#examine)، علاج الجروح، إدخال السيارة، إنزال من السيارة | [`nextm_jobs`](/docs/nextm_jobs) |
| التاكسي | الطلبات والأجرة، مثل `/fares` | [`nextm_taxi`](/docs/nextm_taxi) |
| كل وظيفة في `Config.jobs` حق `nextm_bills`، ما عدا الشرطة (`menu = false`) | إعطاء فاتورة (نموذج يسأل عن المبلغ وعلى إيش) | [`nextm_bills`](/docs/nextm_bills) |
| وكيل السيارات | بيع سيارة: كتالوج الوكالة اللي هو واقف فيها، لنفسه أو لأقرب شخص، مع فاتورة | [`nextm_shops`](/docs/nextm_shops#sales-by-a-car-dealer) |

كل سطر يشغل نفس دالة أمره، فـ `/cuff 12` والقائمة يرفضون نفس الأشياء. والسطر ممكن يختار
شخصه بنفسه، مثل **Put into the vehicle** (أقرب واحد مكلبش، مو أقرب واحد): سجله بـ
[`NextM.registerAction`](/docs/core-interaction#registeraction)، مع `target = "player"` و`nearest = false`، فما توصل
`fn` أي `target` في قائمة الوظيفة وتدور بنفسها، وتاخذ اللي تطالعه في تصويب اللعبة.

### registerJobAction

```luau
NextM.registerJobAction(name: string, def: JobActionDef, fn: (player, target?) -> ())
```

تضيف سطر لقائمة الوظيفة للوظايف اللي تسميها. هي [`NextM.registerAction`](/docs/core-interaction#registeraction) مع
`target = true` بمعنى `"player"`، وبدون شي بمعنى `"self"`: السطر اللي فيه `target = true` يكون على تصويب
اللعبة بعد. الكود الجديد يقدر يستخدم `registerAction`، وهي توصل بعد للسيارات والمجسمات والمناطق.

**القيم**

- `name`: `string`. لين 40 حرف أو رقم أو `-` أو `_`. خاص فيك: resource ثاني يقدر يستخدم نفس الاسم
- `def`: `table`. شوف تحت
- `fn`: `function`. `fn(player, target)` لما يختار اللاعب السطر. تقدر تنتظر جواها. `target` موجود بس
  مع `target = true`: أقرب لاعب ثاني، ولسه متصل

| في `def` | النوع | المعنى |
|---|---|---|
| `label` | string | السطر. مطلوب |
| `jobs` | table | أسماء الوظايف اللي عندها السطر |
| `types` | table | أنواع الوظايف اللي عندها، مثل `{"law"}`. لازم `jobs` أو `types` |
| `grade` | number | أقل رتبة تشوفه. 0 إلا إذا حددت |
| `target` | boolean | `true`: ينسوي على أقرب لاعب ثاني ضمن `reach` |
| `reach` | number | بالمتر، من 1 إلى 15. 3 إلا إذا حددت |
| `description` | string | سطر تحته |
| `icon` | string | وحدة من [الأيقونات](/docs/core-interface#icons) |
| `order` | number | الأصغر أول. 100 إلا إذا حددت |

النص ممكن يكون دالة ترجعه، تتنادى لما تنعرف لغة السيرفر.

افحص في `fn` من جديد كل شي يسمح بالإجراء: `player` ممكن تغير والقائمة مفتوحة، و
`target` ممكن مشى من وقتها. عطِ السطر وأمرك نفس الدالة، ويبقى الاثنين صح.

**مثال**

```lua
local function hand_ticket(player, target)
	if player.job.name ~= "parking" or not player.job.onDuty or not player:isNear(target, 3) then
		return player:notify("You can't do that now.", "error")
	end
	-- ...
end

NextM.registerCommand("ticket", { help = "Give someone a parking ticket", playersOnly = true, args = { { name = "player", type = "player" } } }, function(ctx, args)
	hand_ticket(ctx.player, args.player)
end)

NextM.registerJobAction("ticket", { label = "Parking ticket", jobs = { "parking" }, target = true, reach = 3 }, hand_ticket)
```

أسطر الـ resource الواقف تبقى في القائمة لين يشتغل من جديد أو يعيد الأساس التشغيل؛ واختيار واحد منها وقتها
ما يسوي شي.
