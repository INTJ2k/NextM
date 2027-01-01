# دوال العميل (client)

اللي يعطيه `NextM` لسكربت يشتغل في لعبة اللاعب.

**اللاعب يقدر يغيّر أي شي يشتغل هنا.** استخدم هذي الجهة للي ما تقدر عليه إلا اللعبة: المفاتيح،
والأصوات، والرسم، والعرض. لا تخليها أبداً تقرر في الفلوس أو الأغراض أو الصلاحيات. هي تسأل، والسيرفر يرد.

أغلب السكربتات ما تحتاج سكربت عميل أبداً: القوائم والنماذج والأماكن والأوامر والرسائل كلها تشتغل من
السيرفر.

| | |
|---|---|
| الشخصية | [`NextM.player`](#nextmplayer)، [`isLoaded`](#isloaded) |
| السيرفر | [`callback`](#callback) |
| الأزرار | [`key`](#key) |
| الرسائل | [`notify`](#notify) |
| الأحداث | [`on`](#on) |
| في الجهتين | [`thread`, `wait`, `await`, `money`, `comma`, `distance`, `int`, `trim`](/docs/core-shared-functions)، [`NextM.shared`](/docs/core-shared-data) |

## NextM.player

الشخصية اللي يلعب بها هذا اللاعب، أو `nil` قبل ما تتحمل. الحقول نفس حقت
[كائن اللاعب](/docs/core-server-player#fields)، بس ما فيه دوال: هذا للعرض. ويتحدث
أول بأول.

```lua
register_command("wallet", function()
	if NextM.player then
		NextM.notify("Cash: " .. NextM.money(NextM.player.money.cash))
	end
end, { help = "What you carry" })
```

## شاشة من عندك

الصفحة اللي تغطي الشاشة كلها ما تبي HUD حق NextM وراها. في بناء المنصة 193 أو أحدث، سكربت العميل يطلب هذا:

```lua
set_interval(1000, function()
	if my_screen_is_open then
		call("nextm_core", "clearScreen", "my_shop", true)
	end
end)
```

يختفي HUD وعداد السرعة وتنبيهات الأماكن، ومفاتيح الأماكن والحقيبة ما تسوي شي. اكتب اسم
موردك، وكرر الطلب كل ثلاث ثواني على الأقل: إذا وقف سكربتك، يرجع كل شي من نفسه. و`false` بدل
`true` يرجعه فوراً. ومع موردين، يرجع لما يفك الاثنين.

القوائم والنماذج والرسائل تبقى تظهر. وكذلك الخريطة المصغرة حقت اللعبة: المنصة ما فيها طريقة لإخفائها.

## لا تغطي قوائم NextM

صفحة من عندك مرسومة على يسار الشاشة بتغطي قوائم NextM، وهي بتغطيها. سكربت العميل يقدر يسأل هل فيه
قائمة أو نموذج أو صفحة من NextM مفتوحة الحين، ويخفي صفحته في هالوقت (هذا اللي تسويه اللوحة المباشرة في `nextm_dev`):

```lua
set_interval(250, function()
	local ok, open = pcall(call, "nextm_core", "menuOpen")
	SendNUIMessage({ hidden = ok and open == true })
end)
```

يرد بـ `true` أو `false`. ومع `nextm_core` أقدم ما فيه هذا، يفشل الاستدعاء: و`pcall` يخلي سكربتك مستمر.

## إزالة إشعار قبل وقته

الإشعار يبقى طول مدة `ms` حقته. أما الإشعار اللي تسأل به سؤال فالمفروض يختفي أول ما ينجاب عليه: أرسله مع `tag`
(`net.emit(source, "nextm:ui:notify", { text = "...", ms = 20000, tag = "my_question" })`)، وفي لعبة اللاعب نفسه:

```lua
pcall(call, "nextm_core", "closeNotice", "my_question")
```

الإشعار اللي له هذا التاق يطلع من الشاشة، أو ينحذف إذا كان لسا ينتظر دوره. ما يصير شي إذا كان
قد اختفى، أو مع `nextm_core` أقدم (`pcall` يخلي سكربتك مستمر).

## علامات خريطة من عندك في تبويب الخريطة

سكربت العميل اللي يحط علامات على الخريطة بـ `map.marks` من المنصة يقدر يخلي اللاعبين يختارونها في [تبويب
الخريطة](/docs/core-interface#the-map) حق `/ui`. أعطه الأنواع اللي عنده، وكررها كل كم ثانية: تختفي بعد عشر.

```lua
local kinds = {
	{ id = "shops", label = "Shops", icon = "blip_store_convenience", colour = "teal", count = 27, now = "on" },
	{ id = "banks", label = "Banks", icon = "blip_location_bank", colour = "green", count = 14, now = "always" },
}
local function draw(chosen)
	-- chosen.kinds.shops: "off", "on", "always", or nil while they have not chosen: `now` counts then.
	-- chosen.nearest: whether the nearest of each kind should stay at the edge of the small map.
end
provide("blipsChosen", draw) -- called as soon as the player changes something
set_interval(2000, function()
	local chosen = call("nextm_core", "blipKinds", "my_shops", "Around town", kinds)
	if chosen then
		draw(chosen)
	end
end)
```

`"my_shops"` هو اسم موردك. و`id` لين 30 من الحروف والأرقام و`_` و`-`. واللي اختاره اللاعب يحفظه NextM.

## تنبيه ومهمة من عندك

جولة شغل، أو سباق: اللي يطلبه سكربتك من اللاعب ممكن يطلع بنفس شكل باقي NextM. في بناء المنصة 193 أو أحدث،
سكربت العميل يعرض تنبيه NextM نفسه، ومهمة تحت الفلوس في HUD:

```lua
set_interval(100, function()
	local pressed = call("nextm_core", "prompt", "my_job", near_the_door and "Knock" or false)
	if pressed then
		net.emit("my_job:knock") -- the server looks where they are before it believes it
	end
end)

set_interval(1000, function()
	call("nextm_core", "task", "my_job", { title = "Night watch", text = "Try the doors", done = 2, count = 5, seconds = 90 })
end)
```

`prompt` يعرض النص بجنب مفتاح الأماكن، ويرد بـ `true` مرة وحدة بعد ضغط المفتاح. كرره مرة على الأقل
كل ثانية طول ما تبيه يبقى؛ و`false` يشيله فوراً. ويتقدم على تنبيه المكان، ومورد واحد
فقط يملكه في نفس الوقت.

`task` يعرض كم سطر بنفس خط HUD. `title` و`text` هما وش المهمة ووش المطلوب الحين؛ و`note` سطر
زيادة؛ و`done` من `count` تعبي شريط؛ و`seconds` عد تنازلي لين الصفر. كررها كل ثلاث ثواني على الأقل؛ و`false`
يشيلها. ويرد بـ `false` إذا لعبة اللاعب ما تقدر تعرض الصفحة: بلّغه بطريقة ثانية. الوقت يمشي على
الصفحة، فإرسال نفس القيم من جديد ما يغيّر شي.

## أسماء فوق العالم

نص فوق نقطة في العالم، بشكل تنبيه NextM بدل لوحات الأسماء حقت المنصة. سكربت العميل يعطي
قائمته؛ وصفحة NextM تحط كل واحد في المكان اللي تشوفه الكاميرا، في كل إطار:

```lua
set_interval(1000, function()
	local shown = call("nextm_core", "worldLabels", "my_job", { { x = 120, y = -40, z = 31, text = "Break the rock", range = 20 } })
	if not shown then
		-- No page, or no camera.get in this platform build: label.set draws it.
	end
end)
```

كل عنوان هو `{x, y, z, text, range?}`: `text` لين 64 حرف، و`range` بالأمتار (20 افتراضياً، و50 كحد أقصى)،
وبعدها يختفي، ويبهت خلال آخر ربع منها. اكتب اسم موردك، وأرسل القائمة من جديد كل ثلاث
ثواني على الأقل: إذا وقف سكربتك، تختفي من نفسها. و`false` يشيلها فوراً. لين 32 للمورد الواحد، و64 بالمجموع.
وتختفي خلف الكاميرا، وفوق خريطة اللعبة وقوائمها، وخلف شاشات NextM و`clearScreen`. ويرد بـ `true`
لما ترسمها الصفحة. تحتاج `camera.get` من المنصة.

## الدوال

### isLoaded

```luau
NextM.isLoaded(): boolean
```

هل فيه شخصية محمّلة.

**ترجع**

- `true` أو `false`

**مثال:**

```lua
on("tick", function()
	if NextM.isLoaded() and input.pressed("k") then
		NextM.notify(NextM.player.fullname)
	end
end)
```

### callback

```luau
NextM.callback(name: string, ...: any): ...any
```

تنتظر. تسأل سؤال تجاوب عليه جهة السيرفر في موردك بـ
[`NextM.registerCallback`](/docs/core-server-functions#registercallback).

لازم تشتغل داخل `NextM.thread` أو حدث من `NextM.on`. وإذا ما تبي، مرر دالة في الآخر: تستلم
الجواب.

**القيم**

- `name`: `string`. السؤال. `"other_resource/name"` عشان تسأل مورد ثاني
- `...`: `any`. اللي ترسله معه

**ترجع**

- اللي رجعته دالة السيرفر
- أو `nil` وأحد الأسباب اللي تحت

| السبب | المعنى |
|---|---|
| `unknown callback` | جهة السيرفر ما فيها callback بهذا الاسم |
| `not loaded` | هذا اللاعب لسا ما اختار شخصية |
| `failed` | الـ callback وقف بسبب خطأ. كونسول السيرفر يقول وش هو |
| `timeout` | ما جاء جواب خلال 15 ثانية، أو المورد مو شغال |

الـ callback اللي يفتح قائمة على السيرفر ممكن بسهولة ياخذ أكثر من 15 ثانية. لهذي الحالة، أرسل حدث
ورد بحدث ثاني.

**مثال:**

```lua
register_command("waterprice", function()
	NextM.thread(function()
		local price, reason = NextM.callback("price", "water")
		NextM.notify(price and NextM.money(price) or "No answer: " .. tostring(reason))
	end)
end)
```

### key

```luau
NextM.key(id: string, label: string, default: string): string
```

زر لشي يسويه سكربتك: اللي اختاره اللاعب في NextM تحت In Game Settings، وإلا الزر اللي حطيته أنت. والسطر يطلع في هالقائمة
بعد ما يشتغل سكربتك مرة.

**القيم**

- `id`: `string`. اسم من عندك له: a-z و0-9 و`_` و`.`
- `label`: `string`. اللي يقراه اللاعب هناك
- `default`: `string`. الزر إلا إذا اختار غيره

**ترجع**

- اسم الزر، لـ `input.pressed`

**مثال:**

```lua
local open_key = NextM.key("my_script.open", "Open my menu", "j"):lower()
on("tick", function()
	if NextM.isLoaded() and input.pressed(open_key) then
		net.emit("my_script:open")
	end
end)
```

### notify

```luau
NextM.notify(text: string, ms: number?)
```

رسالة قصيرة ترسمها المنصة. شكلها يختلف عن الرسائل اللي يرسلها السيرفر بـ
`player:notify`، واللي تمر من واجهة NextM.

**القيم**

- `text`: `string`. النص اللي يقرأه
- `ms`: `number?`. مدة بقائها (4000)

**مثال:**

```lua
NextM.notify("Press K to whistle.", 8000)
```

### on

```luau
NextM.on(name: string, fn: (...) -> ()): () -> ()
```

تستدعي دالتك عند كل [حدث](/docs/core-client-events). تقدر تنتظر داخلها.

**القيم**

- `name`: `string`. الحدث
- `fn`: `function`. تستلم قيم الحدث

**ترجع**

- دالة توقفها

**مثال:**

```lua
NextM.on("playerLoaded", function(data)
	NextM.notify("Welcome, " .. data.firstname .. ".")
end)
```

## دوال المنصة

`ui` و`input` و`map` و`teleport` و`skin` و`anim` و`net` و`on` و`set_timeout` والباقي هي
حقت المنصة نفسها. تشتغل جنب
NextM. وفيه كم شي لازم تعرفه:

- المنصة تقبل 100 علامة خريطة من كل مورد، و500 من الكل مع بعض. وعلامات NextM ما تنحسب من حقك.
- NextM يبقي اللاعبين طايحين بعد الموت. عشان ترجّع أحد، استخدم
  [`player:revive`](/docs/core-server-player#revive) على السيرفر بدل `health.revive` هنا.
- مفاتيح السيرفر في `NextM.shared.config.keys`: الحقيبة، والأماكن، والقائمة السريعة، و[الباقي](/docs/core-config-main#keys).
  شف هناك قبل ما تاخذ مفتاح لنفسك.
- موردك يقدر يكون له صفحته الخاصة (`ui_page`)، صفحة وحدة لكل مورد. ما يقدر يضيف أي شي على صفحة NextM.
