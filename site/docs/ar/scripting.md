# كتابة سكربت

هذا الدليل ياخذك من مجلد فاضي إلى وظيفة صيد صغيرة تشتغل، ويشرح لك في الطريق الأفكار القليلة اللي تحتاجها.
القائمة الدقيقة للدوال موجودة في المرجع:
[دوال السيرفر](/docs/core-server-functions)، [كائن اللاعب](/docs/core-server-player)،
[الواجهة](/docs/core-interface)، [الأماكن](/docs/core-places).

تحتاج سيرفر على جهازك وعليه NextM: شف Installation. السكربتات تنكتب بلغة
[Luau](https://luau.org/syntax)، وهي Lua مع شوية إضافات.

## المورد (resource)

المورد مجلد داخل `resources/` فيه ملف `resource.toml` وسكربت واحد أو أكثر.

```text
resources/
  my_fishing/
    resource.toml
    nextm.luau        the SDK: copied, never edited
    server.luau     your code
```

```toml
description = "Fishing"
version = "1.0.0"
server_scripts = ["nextm.luau", "server.luau"]
```

`nextm.luau` يجي أول القائمة: هو اللي يسوي المتغير العام `NextM` اللي تستخدمه ملفاتك. السكربتات تشتغل بترتيب
القائمة وتتشارك المتغيرات العامة؛ وأسماء `local` تبقى داخل ملفها.

في كونسول السيرفر: `refresh` يلقى المجلد الجديد، و`start my_fishing` يشغله، و`restart my_fishing` يشغله
من جديد بعد أي تعديل. الأخطاء تظهر في هذا الكونسول. أما السكربت اللي يشتغل في لعبة اللاعب فأخطاؤه في كونسول
`F9` داخل اللعبة.

`nextm_template` مورد صغير كامل تقدر تنسخه.

### حزمة SDK

الاستدعاءات اللي تغيّر شي ممكن تنتظر الأساس. عشان كذا كل مورد يحمل نسخة من SDK، وهي
`resources/nextm_core/sdk/nextm.luau`، والنسخة هي اللي تكلم الأساس: مباشرة عبر استدعاءات المنصة بين
الموارد في بناء 196 أو أحدث، وبالأحداث في البناء الأقدم، وبالأحداث كذلك لأي جواب ما يقدر الأساس يعطيه
فوراً. بعد تحديث NextM، انسخ هذا الملف مكان
`nextm.luau` في سكربتاتك.

### بدون SDK

في بناء المنصة 193 أو أحدث، أي سكربت سيرفر يقدر يسأل الأساس مباشرة. الجواب يكون جاهز فوراً، كنسخة:

```lua
local p = call("nextm_core", "getPlayer", source)
if p and p.job.name == "police" then
	print(p.fullname, p.money.cash)
end
```

| الدالة | الجواب |
|---|---|
| `getPlayer(source)` | الشخصية اللي يلعب بها، بنفس شكل [بيانات اللاعب](/docs/core-shared-data)، أو nil |
| `getPlayerByCitizenId(citizenid)` | نفس الشي، إذا كانت الشخصية قيد اللعب |
| `getSources(job?, onDuty?)` | أرقام كل من يلعب بشخصية، أو أصحاب تلك الوظيفة فقط |
| `getItemCount(source, item)` | كم يحمل من غرض معين |
| `held(source)` | ليش ما يقدر يغادر مكانه بكيفه: `"down"` أو `"cuffed"` أو `"fight"`. و`nil`: يقدر |
| `hasPermission(source, permission)` | هل رتبة الطاقم عنده تسمح بها، مثل `"command.setjob"` |
| `getPlaces(type?)` | الأماكن، أو أماكن نوع واحد |
| `holdLooks(object, on)` | لسكربت يجرّب الألوان والقطع على مركبة مملوكة. طول ما هي محجوزة، NextM ما يحفظ شكل المركبة: لو انحفظت في الكراج وسط التجربة، ترجع مثل ما كانت. `false` يفك الحجز ويحفظ شكلها وقتها. يرجع false لمركبة بدون أوراق. و`object` هو رقم المنصة للمركبة |
| `vehicleModels()` | كل مركبة في [`config/vehicles.luau`](/docs/core-config-vehicles): الاسم -> `{model, label}`، لقائمة خاصة بالطاقم |
| `gesture(source, name)` | يشغّل إيماءة من [`config/anims.luau`](/docs/core-config-anims) على شخص، مثل `"eat"`. يرجع false إذا الاسم مو موجود |
| `vehicleHud(source, values)` | يحط البنزين وحزام الأمان وما شابه على [عداد السرعة](/docs/core-speedometer#from-your-own-script) عند شخص |
| `interaction()` | `"native"` أو `"menus"`: إعداد [`interaction`](/docs/core-config-main#interaction). المورد اللي يحط تنبيه اللعبة نفسه على مجسماته يتركه مطفي مع `"menus"`، ويقدم نفس الشي عبر القوائم |
| `weapons()` | أسماء أسلحة NextM، مع رقم المنصة لكل واحد |
| `fillWheel(source)` | يعبي عجلة أسلحته من جيوبه مرة ثانية، بعد ما تضيّع لعبته أسلحة ما أخذها NextM |
| `gestures()` | كل إيماءة في [`config/anims.luau`](/docs/core-config-anims): الاسم -> `{dict, clip, ms, prop, once}` |
| `plain(text)` | اسم أو سطر للشات بدون اللي ممكن ينحسب من الطاقم: القوس اللي فيه كلمة طاقم ينشال. و`nil` إذا مو نص |
| `isReady()`, `version()` | هل بدأ الأساس، وأي إصدار هو |

الباقي للقراءة فقط، ما عدا `gesture`. عشان تعطي فلوس أو تاخذ غرض أو تغيّر أي شي، استخدم SDK: هذي الاستدعاءات ممكن تنتظر الأساس، والاستدعاء المباشر ما يقدر ينتظر.

هذي هي أسماء الأساس الوحيدة للموارد الأخرى. SDK يستخدم اثنين زيادة، `rpc` و`rpc.resend`، و`nextm_ground` اثنين،
`dropTake` و`dropsAgain`، وهي خاصة فيهم: قيمها وأجوبتها ممكن تتغير مع أي إصدار.

### الجهتين

`server_scripts` تشتغل على سيرفرك. و`client_scripts` تنرسل لكل لاعب وتشتغل في لعبته، وهناك يقدر
اللاعب يغيّرها. فالقرار دايماً للسيرفر. القوائم والنماذج والأماكن والرسائل والأوامر كلها تشتغل
من السيرفر: أغلب السكربتات ما لها جهة عميل أبداً.

## الانتظار

الاستدعاء اللي يطلب شي من الأساس ينتظر الجواب. السطر ببساطة ياخذ لحظة، والسطر اللي بعده
تكون عنده النتيجة:

```lua
NextM.registerCommand("coffee", { playersOnly = true }, function(ctx)
	local ok, reason = ctx.player:removeMoney("cash", 3, "Coffee")
	if ok then
		ctx.player:addItem("coffee")
	else
		ctx.reply("No coffee: " .. reason)
	end
end)
```

وفي هالوقت باقي السيرفر ماشي. ومع هذا قاعدتين.

في بناء المنصة 196 أو أحدث، أغلب الاستدعاءات ما تنتظر أبداً: SDK يسأل الأساس مباشرة عبر
استدعاءات المنصة بين الموارد، والجواب يكون جاهز على نفس السطر. بس اللي ما يقدر الأساس يجاوبه
فوراً (شخصية مو متصلة تنقرأ من قاعدة البيانات؛ أو سؤال للعبة لاعب) هو اللي ينتظر. وفي
بناء أقدم، كل استدعاء ينتظر حدث. اكتب كل سكربت كأن كل استدعاء ينتظر: كذا يشتغل في الحالتين.

### داخل thread فقط

الانتظار يشتغل داخل أي شي يستدعيه NextM لك: أحداث `NextM.on`، الأوامر، الردود (callbacks)، الأماكن، الأغراض
القابلة للاستخدام. وفي أي مكان ثاني (أعلى ملفك، مؤقت، حدث من المنصة) لفّه بـ `NextM.thread`:

```lua
set_interval(60000, function()
	NextM.thread(function()
		local balance = NextM.society.balance("ambulance")
		print("The ambulance has " .. NextM.money(balance or 0))
	end)
end)
```

لو نسيته، الكونسول يقول: *this waits for an answer: call it inside NextM.thread*.

### الأشياء تتغير وأنت تنتظر

القائمة ممكن تبقى مفتوحة عشر دقايق. ولما ترجع، يمكن اللاعب مشى، أو صرف فلوسه، أو خسر
وظيفته، أو طلع من السيرفر. عشان كذا بعد كل انتظار، تأكد مرة ثانية من الشي المهم:

```lua
NextM.registerPlaceType("lemonade", { label = "Lemonade", prompt = "Buy a lemonade" }, function(player, place)
	if not player:confirm("Lemonade", "Two dollars. Want one?") then
		return
	end
	if not player:isNear(place, 5) then
		return player:notify("You walked away.", "warning")
	end
	player:buy({ { name = "water", count = 1, price = 2 } }, "cash", "Lemonade")
end)
```

إذا طلع اللاعب، يصير `player.source` قيمته `nil`، و`isNear` يرجع `false`، وكل استدعاء يخصه ينرفض. ما
ينكسر شي؛ بس عليك توقف.

## خذ أولاً، لا تفحص

هذا يبين صح، وهو طريقة لصناعة فلوس من العدم:

```lua
NextM.registerCommand("badlunch", { playersOnly = true }, function(ctx)
	if ctx.player:getMoney("cash") >= 14 then -- wrong
		ctx.player:addItem("sandwich")
		ctx.player:removeMoney("cash", 14)
	end
end)
```

بين الفحص والأخذ فيه انتظار. اللي يكتب الأمر عشر مرات في ثانية ينفحص
عشر مرات قبل ما ينأخذ منه شي، ويحصل على عشر سندويتشات بسعر اللي معه.

كل استدعاء في NextM ياخذ شي يفحص وياخذ في خطوة وحدة، ويقول لا إذا ما يقدر. لذلك:

1. **خذ أولاً، وأعط بعدين.** إذا انرفض الأخذ، وقّف.
2. **استخدم الاستدعاءات اللي تسوي الاثنين** إذا فيه: [`player:buy`](/docs/core-server-player#buy) للبضايع،
   [`player:buyVehicle`](/docs/core-server-player#buyvehicle)،
   [`player:transferMoney`](/docs/core-server-player#transfermoney)،
   [`NextM.society.deposit`](/docs/core-server-functions#societydeposit). تسوي كل شي أو ولا شي، حتى
   لو انطفى السيرفر في نفس اللحظة.

`getMoney` و`hasItem` لعرض الأشياء: سطر رمادي في قائمة، أو تلميح.

## سؤال اللاعب

[`player:menu`](/docs/core-interface#menu) و[`player:input`](/docs/core-interface#input) و
[`player:confirm`](/docs/core-interface#confirm) و
[`player:progress`](/docs/core-interface#progress) تحط شي على شاشة اللاعب وتنتظر
الجواب. والجواب مفحوص: الرقم داخل حدودك، والخيار واحد من اللي عرضتها.

```lua
NextM.registerUsableItem("idcard", function(player, item)
	local choice = player:menu({
		title = "ID card",
		items = {
			{ label = "Read it", value = "read" },
			{ label = "Show it", description = "To everyone close by", value = "show" },
		},
	})
	local words = (item.metadata and item.metadata.name) or "A blank card"
	if choice == "read" then
		player:notify(words)
	elseif choice == "show" then
		for _, other in NextM.nearbyPlayers(player.source, 5) do
			other:notify(player.fullname .. " shows you a card: " .. words)
		end
	end
end)
```

## سؤال السيرفر

لما سكربت في لعبة اللاعب يبي يعرف شي، يسأل بـ
[`NextM.callback`](/docs/core-client-functions#callback)، والسيرفر يرد بـ
[`NextM.registerCallback`](/docs/core-server-functions#registercallback):

```lua
-- server.luau
NextM.registerCallback("colleagues", function(player)
	return #NextM.getPlayersByJob(player.job.name, true)
end)
```

```lua
-- client.luau
register_command("colleagues", function()
	NextM.thread(function()
		local count = NextM.callback("colleagues")
		NextM.notify(count and count .. " on duty" or "No answer")
	end)
end)
```

## مثال كامل: الصيد

لاعب معه سنارة يروح لمكان صيد، ينتظر لين تعلق سمكة، ويحطها في جيوبه. وفي مكان ثاني
فيه واحد يشتريها. الغرضين `fishingrod` و`fish` يجون مع NextM؛ و`nextm_shops` يبيع السنارة.

### 1. المكان

`server.luau`:

```lua
NextM.registerPlaceType("fishingspot", { label = "Fishing spot", prompt = "Fish", radius = 4 }, function(player)
	player:notify("Nothing bites yet.")
end)
```

شغّل المورد. داخل اللعبة، وقف على رصيف بحري واكتب `/place add fishingspot pier`. المفتاح يشتغل على طول.

### 2. سنارة وشوية صبر

```lua
NextM.registerPlaceType("fishingspot", { label = "Fishing spot", prompt = "Fish", radius = 4 }, function(player)
	if not player:hasItem("fishingrod") then
		return player:notify("You need a fishing rod.", "error")
	end
	if player:progress({ label = "Fishing", ms = 8000 }) then
		player:notify("A bite!")
	end
end)
```

`progress` ينتظر لين يمتلي الشريط. يرجع `false` إذا وقّفه اللاعب، وكذلك إذا لعبته
ادّعت إنها خلصت بدري.

### 3. الصيدة

يمكن اللاعب مشى خلال الثمان ثواني، فالسكربت يتأكد مرة ثانية. بعدها يعطيه السمكة، ويقول
له إذا ما فيه مكان:

```lua
local function ready(player, place)
	return player:isNear(place, 8) and not player.metadata.isDead and not player.metadata.cuffed
end

local function catch(player, place)
	if not ready(player, place) then
		return
	end
	if math.random() < 0.4 then
		return player:notify("It got away.")
	end
	local ok, reason = player:addItem("fish", 1)
	if not ok then
		return player:notify(reason == "too_heavy" and "You can't carry more." or "No room for it.", "error")
	end
	player:notify("You caught a fish.", "success")
end
```

### 4. المشتري

البيع هو العكس: شي يطلع من الجيوب، وفلوس تدخل. **خذ السمك أولاً.** وإذا ما قدرت
تعطيه الفلوس، رجّع السمك.

### الملف النهائي

```lua
-- my_fishing/server.luau: a rod, a spot, a bar, a catch, and someone who buys it.

local PRICE = 12 -- for one fish
local MS = 8000 -- for one try

-- Asked after every wait: still here, still at the place, still able to?
local function ready(player, place)
	return player:isNear(place, 8) and not player.metadata.isDead and not player.metadata.cuffed
end

local busy = {} -- player number -> true while their line is out

NextM.registerPlaceType("fishingspot", { label = "Fishing spot", prompt = "Fish", radius = 4 }, function(player, place)
	local source = player.source
	if busy[source] then
		return -- one line at a time
	end
	if not player:hasItem("fishingrod") then
		return player:notify("You need a fishing rod.", "error")
	end

	busy[source] = true
	local done = player:progress({ label = "Fishing", ms = MS })
	busy[source] = nil
	if not done or not ready(player, place) then
		return
	end

	if math.random() < 0.4 then
		return player:notify("It got away.")
	end
	local ok, reason = player:addItem("fish", 1)
	if not ok then
		return player:notify(reason == "too_heavy" and "You can't carry more." or "No room for it.", "error")
	end
	player:notify("You caught a fish.", "success")
end)

NextM.registerPlaceType("fishbuyer", { label = "Fish buyer", prompt = "Sell your fish" }, function(player, place)
	local carried = player:itemCount("fish")
	if carried == 0 then
		return player:notify("Come back with fish.", "warning")
	end
	local form = player:input({
		title = "Fish buyer",
		text = `{NextM.money(PRICE)} each. You carry {carried}.`,
		fields = {
			{ name = "count", label = "How many", type = "number", min = 1, max = carried, default = carried, required = true },
		},
	})
	if not form or not ready(player, place) then
		return
	end

	-- Take first: if they gave the fish away meanwhile, this says no and nothing is paid.
	if not player:removeItem("fish", form.count) then
		return player:notify("You don't have that many any more.", "error")
	end
	local paid, reason = player:addMoney("cash", form.count * PRICE, "Fish")
	if not paid then
		-- "timeout" isn't a no: the money may have arrived.
		if reason ~= "timeout" then
			player:addItem("fish", form.count)
		end
		return player:notify("The buyer has no money for you.", "error")
	end
	player:notify(`Sold for {NextM.money(form.count * PRICE)}.`, "success")
end)
```

داخل اللعبة: `/place add fishingspot pier`، `/place add fishbuyer market`، `/giveitem me fishingrod`.

من هنا تقدر تكمل: وظيفة ([`NextM.registerJob`](/docs/core-server-functions#registerjob)) أجرها أحسن،
سمكة أثقل مع `metadata = {weight = 4200}`، أو سعر في إعدادات المكان
([`fields`](/docs/core-places#registerplacetype)).

## أخطاء تجنبها

| الخطأ | وش يصير | بدالها |
|---|---|---|
| تفحص الفلوس ثم تعطي | أغراض ببلاش | [خذ أولاً، لا تفحص](#take-dont-check) |
| تستدعي شي ينتظر في أعلى الملف أو في مؤقت | خطأ في الكونسول | `NextM.thread` |
| تستدعيه في أعلى الملف، حتى داخل thread | `not_ready` أو `timeout`: الأساس ممكن يشتغل بعدك | سوّه في حدث [`ready`](/docs/core-server-events#ready) |
| ما تتأكد مرة ثانية بعد القائمة | الناس تتصرف وهي في الطرف الثاني من المدينة | `player:isNear(place, ...)` |
| ترجّع الشي عند `timeout` | الفلوس تتضاعف | `timeout` معناها "ما جاء جواب"، مو "لا" |
| تسمي متغير `player` ثم تستدعي دالة المنصة `player(id)` | خطأ: متغيرك غطّى عليها | خلّه في الأعلى: `local record = player` |
| تحتفظ بكائن لاعب في جدول للأبد | يوقف عن التغير لما يطلع | احتفظ بـ `citizenid`، واسأل من جديد بـ `NextM.getPlayerByCitizenId` |
| `db.all.await` داخل thread من NextM | خطأ | [`NextM.await`](/docs/core-shared-functions#await) |
| تترك قيمة قبل callback | خطأ يخص دالة | حط `nil` مكانها |

## قائمة فحص الأمان

أي أحد يقدر يغيّر اللي يشتغل في لعبته ويرسل أي حدث بأي قيم. السيرفر هو اللي لازم يصمد.

- كل سعر ومكافأة وحد يكون في سكربت سيرفر.
- كل قيمة تجي لأي callback، ولأي `net.on` من عندك، تنفحص: نوعها، وحدودها، وهل هي
  تخصه. `NextM.int` يساعدك. القيمة الأولى (اللاعب) هي الوحيدة اللي تقدر تثق فيها.
- أي شي يعطي شي له حد: [`NextM.cooldown`](/docs/core-server-functions#cooldown)، أو
  غرض يُستهلك، أو علامة "مشغول".
- اللي ينأخذ ينأخذ قبل ما ينعطى شي.
- بعد كل انتظار، تأكد من المسافة والحالة مرة ثانية.
- أوامر الطاقم لها `permission`.
- ما فيه شي سري في `client_scripts`، ولا في `files`، ولا في metadata الشخصية: اللاعبين يستلمون كل هذا.
- القيم تدخل SQL منفصلة عنه (`?`)، وما تنلصق في النص أبداً.
- جربته بلاعبين في نفس الوقت، وبالخروج من السيرفر في وسط العملية.

## مشاركة سكربتك

السكربتات المبنية على NextM ممكن يكون لها أي رخصة، حتى المغلقة. نسخة `nextm.luau` اللي داخلها تبقى تحت
رخصة LGPL: خلّ أسطرها الأولى مثل ما هي. واذكر أي إصدار من NextM وأي بناء من المنصة جربت عليه.
