# دوال السيرفر

اللي يعطيه `NextM` لسكربت يشتغل على السيرفر. أما اللي يخص لاعب واحد (فلوسه ووظيفته وأغراضه) فهو
على [كائن اللاعب](/docs/core-server-player).

**تنتظر** معناها إن الاستدعاء يسأل الأساس وممكن ينام لين يجي الجواب. في بناء المنصة 196 أو أحدث
SDK يسأل الأساس مباشرة عبر استدعاءات المنصة بين الموارد، وأغلب الأجوبة تكون جاهزة فوراً
بدون نوم؛ واللي ما يقدر الأساس يجاوبه فوراً (قاعدة البيانات، لعبة لاعب) يجي بعدين. اكتب كأن
كل واحد ينام: القواعد نفسها. سوّ هذا الاستدعاء داخل
شي يشغله NextM لك (حدث من `NextM.on`، أمر، مكان، غرض قابل للاستخدام، callback) أو داخل
[`NextM.thread`](/docs/core-shared-functions#thread). وفي أي مكان ثاني يوقف بخطأ يقول لك هذا. في بداية
موردك، انتظر حدث [`ready`](/docs/core-server-events#ready): الأساس ممكن يشتغل بعدك.

**إذا انرفض** الاستدعاء، يرجع `nil` و[سبب](/docs/core-reasons). وما يتغير شي. الأسباب
المذكورة هنا هي أسباب الاستدعاء نفسه؛ وأي استدعاء ينتظر ممكن يعطي كذلك `timeout`، `not_ready`،
`database` أو `failed`.

**عشان تكمل بدون انتظار**، مرر دالة كقيمة إضافية بعد كل القيم، وحط `nil` بدل
اللي تتركه. الدالة تستلم اللي كان الاستدعاء بيرجعه.

```lua
NextM.on("ready", function()
	NextM.society.balance("city", function(amount, reason)
		print(amount or reason)
	end)
end)
```

## كل الدوال

| | |
|---|---|
| اللاعبين | [`getPlayer`](#getplayer)، [`getPlayers`](#getplayers)، [`getPlayerByCitizenId`](#getplayerbycitizenid)، [`getPlayersByJob`](#getplayersbyjob)، [`getCharacter`](#getcharacter)، [`nearbyPlayers`](#nearbyplayers)، [`findPlayer`](#findplayer)، [`notify`](#notify) |
| الأوامر والردود | [`registerCommand`](#registercommand)، [`registerCallback`](#registercallback)، [`registerTest`](#registertest)، [`cooldown`](#cooldown) |
| الأحداث | [`on`](#on) |
| الإضافة للسيرفر | [`registerItem`](#registeritem)، [`registerUsableItem`](#registerusableitem)، [`registerJob`](#registerjob)، [`registerGang`](#registergang) |
| الحسابات المشتركة | [`society.balance`](#societybalance)، [`society.add`](#societyadd)، [`society.remove`](#societyremove)، [`society.deposit`](#societydeposit)، [`society.withdraw`](#societywithdraw)، [`society.history`](#societyhistory)، [`society.members`](#societymembers) |
| إجراءات الوظائف | [`registerAction`](/docs/core-interaction#registeraction)، [`removeAction`](/docs/core-interaction#removeaction)، [`registerJobAction`](/docs/core-jobmenu#registerjobaction) |
| الأماكن | [`registerPlaceType`](/docs/core-places#registerplacetype)، [`addPlace`](/docs/core-places#addplace)، [`removePlace`](/docs/core-places#removeplace)، [`getPlaces`](/docs/core-places#getplaces) |
| المركبات | [`vehicles.get`](/docs/core-vehicles#vehiclesget) وباقي `NextM.vehicles` |
| الأساس بالاسم | [`call`](#call) |
| في الجهتين | [`thread`, `wait`, `await`, `money`, `comma`, `distance`, `int`, `trim`](/docs/core-shared-functions) |

## اللاعبين

### getPlayer

```luau
NextM.getPlayer(source: number): Player?
```

اللاعب صاحب هذا الرقم. `nil` إذا مو موجود، أو لسا ما اختار شخصية.

**القيم**

- `source`: `number`. رقم اللاعب في السيرفر

**ترجع**

- [كائن اللاعب](/docs/core-server-player)، أو `nil`

**مثال:**

```lua
on("player_died", function(p)
	local player = NextM.getPlayer(p.id)
	if player then
		print(player.fullname .. " died")
	end
end)
```

### getPlayers

```luau
NextM.getPlayers(): { Player }
```

كل لاعب عنده شخصية، حسب الرقم.

**ترجع**

- قائمة كائنات لاعبين

**مثال:**

```lua
for _, player in NextM.getPlayers() do
	player:notify("The bus leaves in five minutes.")
end
```

### getPlayerByCitizenId

```luau
NextM.getPlayerByCitizenId(citizenid: string): Player?
```

اللاعب اللي شخصيته لها هذا المعرّف.

**القيم**

- `citizenid`: `string`. المعرّف، بحروف كبيرة

**ترجع**

- كائن اللاعب، أو `nil` إذا ما أحد يلعب بهذي الشخصية الحين

**مثال:**

```lua
local player = NextM.getPlayerByCitizenId("K7RM2QXA")
print(player and "here" or "away")
```

### getPlayersByJob

```luau
NextM.getPlayersByJob(job: string, onDuty: boolean?): { Player }
```

اللاعبين أصحاب وظيفة.

**القيم**

- `job`: `string`. اسم الوظيفة
- `onDuty`: `boolean?`. `true`: اللي في الدوام فقط

**ترجع**

- قائمة كائنات لاعبين

**مثال:**

```lua
local medics = NextM.getPlayersByJob("ambulance", true)
print(#medics .. " on duty")
```

### getCharacter

```luau
NextM.getCharacter(citizenid: string): (Player?, string?)
```

تنتظر. شخصية، متصلة أو لا.

الفلوس والوظيفة والعصابة والبيانات والأغراض والمركبات تشتغل بنفس الطريقة على شخص غير متصل. أما القوائم والرسائل
وكل شي يخص الجسم فلا: ترجع `nil` أو `false` أو `offline`.

للشخص غير المتصل، الكائن صورة من لحظة ما سألت. ما يتغير من نفسه، ولا
حتى بعد استدعاءاتك أنت: اسأل من جديد عشان تشوف القيم الجديدة.

**القيم**

- `citizenid`: `string`. المعرّف، بحروف كبيرة

**ترجع**

- كائن اللاعب، مع `source` قيمته `nil` إذا غير متصل
- أو `nil` وسبب

**الأسباب:** `not_found`

**مثال:**

```lua
NextM.registerCommand("bonus", {
	permission = "command.addmoney",
	args = { { name = "citizen", type = "string" } },
}, function(ctx, args)
	local character, reason = NextM.getCharacter(args.citizen:upper())
	if not character then
		return ctx.reply("No: " .. reason)
	end
	character:addMoney("bank", 1000, "Bonus")
	ctx.reply("Paid to " .. character.fullname)
end)
```

### nearbyPlayers

```luau
NextM.nearbyPlayers(source: number, radius: number): { Player }
```

اللاعبين الآخرين حول واحد منهم، في نفس العالم (zone).

**القيم**

- `source`: `number`. اللاعب اللي في الوسط. ما يكون في القائمة
- `radius`: `number`. بالأمتار

**ترجع**

- قائمة كائنات لاعبين

**مثال:**

```lua
NextM.registerUsableItem("lighter", function(player)
	for _, other in NextM.nearbyPlayers(player.source, 10) do
		other:notify(player.firstname .. " lights a lighter.")
	end
end)
```

### findPlayer

```luau
NextM.findPlayer(text: string): Player?
```

اللاعب المقصود بنص. الأوامر اللي فيها قيمة من نوع `player` تسوي هذا عنك.

**القيم**

- `text`: `string`. رقم (`"12"` أو `"#12"`)، أو معرّف، أو بداية اسم الشخصية

**ترجع**

- كائن اللاعب. `nil` إذا ما انطبق على أحد، أو انطبق على أكثر من واحد

**مثال:**

```lua
local player = NextM.findPlayer("ann")
```

### notify

```luau
NextM.notify(source: number, text: string, type: string?, ms: number?)
```

رسالة على شاشة لاعب. `player:notify` يسوي نفس الشي.

**القيم**

- `source`: `number`. رقم اللاعب. `-1`: الكل
- `text`: `string`. النص اللي يقرأه
- `type`: `string?`. `"info"` (الافتراضي)، `"success"`، `"warning"` أو `"error"`
- `ms`: `number?`. مدة بقائها، بأجزاء من الألف من الثانية (5000)

**مثال:**

```lua
NextM.notify(-1, "The harbour is closed tonight.", "warning")
```

## الأوامر والردود

### registerTest

```luau
NextM.registerTest(label: string, about: string?, fn: (player: Player) -> ())
```

تضيف زر لقائمة المطور، عشان تجرب سكربت وأنت تبنيه. يشوفه فقط من يحق له يفتح تلك القائمة.
وبدون المورد `nextm_dev` ما تسوي شي.

**القيم**

- `label`: `string`. النص المكتوب على الزر
- `about`: `string?`. وش يسوي، بكلمات قليلة. ممكن تتركها
- `fn`: `function`. `fn(player)`، مع [اللاعب](/docs/core-server-player) اللي ضغطه. تقدر تنتظر داخلها. وأي خطأ فيها ينعرض له

**ترجع:** ولا شي

**مثال:**

```lua
NextM.registerTest("Coffee for free", "Without paying, to see the gesture", function(player)
	player:addItem("coffee", 1)
end)
```

### registerCommand

```luau
NextM.registerCommand(name: string, def: CommandDef, fn: (ctx, args, raw) -> ())
```

تضيف أمر. من يحق له يستخدمه واللي كتبه ينفحصون قبل ما تشتغل دالتك. الأمر الغلط
يجيه رد يشرح له كيف يكتبه.

**القيم**

- `name`: `string`. الكلمة بعد الشرطة المائلة
- `def`: `table`. شف تحت
- `fn`: `function`. `fn(ctx, args, raw)`. تقدر تنتظر داخلها

| في `def` | النوع | المعنى |
|---|---|---|
| `help` | string | سطر واحد لـ `/help` |
| `args` | list | القيم بالترتيب (تحت) |
| `permission` | string | فقط من رتبة طاقمهم فيها هذي الصلاحية، مثل `"command.fix"` |
| `group` | string | فقط أصحاب هذي الرتبة أو أعلى |
| `playersOnly` | boolean | مو من كونسول السيرفر |
| `allowUnloaded` | boolean | حتى قبل اختيار شخصية. و`ctx.player` وقتها `nil` |

بدون `permission` و`group`، الكل يقدر. ومع أي منهما، أدمن السيرفر نفسه والكونسول دايماً
يقدرون.

| في القيمة | المعنى |
|---|---|
| `name` | المفتاح في `args`، واسمها في المساعدة |
| `type` | `"player"`، `"int"` (عدد صحيح)، `"number"`، `"string"` (كلمة وحدة) أو `"text"` (باقي السطر) |
| `min`, `max` | حدود الرقم. وفي النص، `max` هو طوله بالبايت (500 بدونه) |
| `optional` | `true`: ممكن تتركها، وتكون وقتها `nil`. حط هذي في الآخر |
| `help` | وش هي، لـ `/help <command>` |

القيمة من نوع `player` تعطيك كائن لاعب. الناس يكتبون رقم، أو معرّف، أو بداية الاسم
الأول، بكلمة وحدة؛ و`me` يعني نفسه.

| في `ctx` | |
|---|---|
| `source` | من كتبه. 0 للكونسول |
| `player` | كائن اللاعب. `nil` للكونسول |
| `isConsole` | `true` للكونسول |
| `reply(text)` | يرد في الشات، أو في الكونسول |

`raw` هو السطر كامل بدون الشرطة المائلة. ولمعرفة الأسماء المتاحة: شف
[الأسماء المحجوزة](/docs/core-commands#names-already-taken).

**مثال:**

```lua
NextM.registerCommand("wake", {
	help = "Wake someone up",
	permission = "command.wake",
	args = {
		{ name = "player", type = "player" },
		{ name = "words", type = "text", optional = true },
	},
}, function(ctx, args)
	args.player:notify(args.words or "Wake up!", "warning")
	ctx.reply(args.player.fullname .. " was told.")
end)
```

### registerCallback

```luau
NextM.registerCallback(name: string, fn: (player, ...) -> ...)
```

ترد على [`NextM.callback`](/docs/core-client-functions#callback) الجاي من لعبة لاعب.

`player` دايماً شخصية محمّلة، وهو فعلاً صاحبها. كل قيمة ثانية أرسلتها لعبته
وممكن تكون أي شي: افحصها. وما فيه حد من عندنا على عدد مرات سؤال اللعبة: استخدم
[`cooldown`](#cooldown) إذا الجواب له تكلفة.

**القيم**

- `name`: `string`. اسم السؤال، في موردك
- `fn`: `function`. `fn(player, ...)`. اللي ترجعه هو الجواب. تقدر تنتظر داخلها، لين 15 ثانية
  بالمجموع

**مثال:**

```lua
local prices = { water = 4, bread = 5 }
NextM.registerCallback("price", function(player, name)
	return type(name) == "string" and prices[name] or nil
end)
```

### cooldown

```luau
NextM.cooldown(source: number, key: string, seconds: number): boolean
```

تمنع اللاعب من تكرار شي.

**القيم**

- `source`: `number`. رقم اللاعب
- `key`: `string`. اسم من اختيارك. الموارد الأخرى لها أسماؤها
- `seconds`: `number`. مدة الرفض

**ترجع**

- `true` أول مرة، ثم `false` لين تخلص الثواني. وتنتسى لما يطلع من السيرفر

**مثال:**

```lua
NextM.registerCommand("horn", { playersOnly = true }, function(ctx)
	if not NextM.cooldown(ctx.source, "horn", 30) then
		return ctx.reply("Not so fast.")
	end
	NextM.notify(-1, "A horn sounds in the distance.")
end)
```

## الأحداث

### on

```luau
NextM.on(name: string, fn: (...) -> ()): () -> ()
```

تستدعي دالتك عند كل [حدث](/docs/core-server-events). تقدر تنتظر داخلها.

**القيم**

- `name`: `string`. الحدث
- `fn`: `function`. تستلم قيم الحدث

**ترجع**

- دالة توقفها

**مثال:**

```lua
local stop = NextM.on("playerLoaded", function(player)
	player:notify("Good to see you, " .. player.firstname .. ".")
end)
```

## الإضافة للسيرفر

هذي تاخذ نفس الجداول اللي في ملفات الإعدادات. ما تنتظر وما ترجع شي. إذا الجدول غلط، يطلع
سطر في الكونسول يقول وش المشكلة. وتنرسل من جديد تلقائياً لما يعيد `nextm_core` التشغيل. والاسم
الموجود من قبل يُستبدل.

### registerItem

```luau
NextM.registerItem(name: string, def: ItemDef)
```

تضيف غرض.

**القيم**

- `name`: `string`. حروف وأرقام و`-` و`_`، لين 40
- `def`: `table`. `label`, `weight`, `description`, `stack`, `holds`, `use`: شف [الأغراض](/docs/core-config-items)

**مثال:**

```lua
NextM.registerItem("shell", { label = "Sea shell", weight = 30, description = "You can hear the sea." })
```

### registerUsableItem

```luau
NextM.registerUsableItem(name: string, fn: (player, item) -> ())
```

تحدد وش يصير لما يستخدم اللاعب غرض من الحقيبة.

الغرض ما ينأخذ منه: سوّ هذا بنفسك. الاستثناء غرض تعريفه فيه `use` خاص
به: الأساس يكون قد استهلك واحد (إلا إذا `keep = true`)، و`count` هو الباقي.

سجّل الغرض أولاً، أو حطه في `config/items.luau`. وإذا سوّى موردين هذا لنفس الغرض، تشتغل
الدالتين.

**القيم**

- `name`: `string`. الغرض
- `fn`: `function`. `fn(player, item)`. `item` هو `{name, slot, count, metadata}`، مع العدد الموجود في تلك
  الخانة

**مثال:**

```lua
NextM.registerUsableItem("goldwatch", function(player, item)
	if player:removeItem(item.name, 1, item.slot) then
		player:addMoney("cash", 400, "Gold watch")
	end
end)
```

### registerJob

```luau
NextM.registerJob(name: string, def: JobDef)
```

تضيف وظيفة. وطول ما موردك مو شغال، أصحابها يلعبون بوظيفة البداية، ويرجعون لوظيفتهم
أول ما تنسجل من جديد.

**القيم**

- `name`: `string`. حروف وأرقام و`-` و`_`، لين 40
- `def`: `table`. `label`, `type`, `society`, `defaultDuty`, `offDutyPay`, `grades`: شف
  [الوظائف](/docs/core-config-jobs)

**مثال:**

```lua
NextM.registerJob("fisher", {
	label = "Fisher",
	grades = {
		{ name = "deckhand", label = "Deckhand", salary = 250 },
		{ name = "captain", label = "Captain", salary = 500, isBoss = true },
	},
})
```

### registerGang

```luau
NextM.registerGang(name: string, def: GangDef)
```

تضيف عصابة.

**القيم**

- `name`: `string`. حروف وأرقام و`-` و`_`، لين 40
- `def`: `table`. `label` و`grades`: شف [العصابات](/docs/core-config-gangs)

**مثال:**

```lua
NextM.registerGang("dockers", {
	label = "Dockers",
	grades = { { name = "member", label = "Member" }, { name = "boss", label = "Boss", isBoss = true } },
})
```

## الحسابات المشتركة

فلوس تخص شركة أو عصابة أو المدينة. الحساب يصير موجود أول ما تسميه. الاسم لين
40 من الحروف والأرقام و`-` أو `_`. وحساب الوظيفة له اسم الوظيفة.

### society.balance

```luau
NextM.society.balance(name: string): (number?, string?)
```

تنتظر. الرصيد الموجود في الحساب.

**القيم**

- `name`: `string`. الحساب

**ترجع**

- المبلغ، و0 لحساب ما استخدمه أحد
- أو `nil` وسبب

**الأسباب:** `unknown_society`

**مثال:**

```lua
NextM.registerCommand("treasury", { permission = "command.treasury" }, function(ctx)
	ctx.reply("The city has " .. NextM.money(NextM.society.balance("city") or 0))
end)
```

### society.add

```luau
NextM.society.add(name: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. تضيف فلوس.

**القيم**

- `name`: `string`. الحساب
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. نص قصير لقائمة الحركات

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `invalid_amount`، `account_full`، `unknown_society`

**مثال:**

```lua
NextM.on("playerDown", function(player)
	NextM.society.add("ambulance", 100, "Call for " .. player.fullname)
end)
```

### society.remove

```luau
NextM.society.remove(name: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. تاخذ فلوس، أو ترفض إذا الرصيد ما يكفي.

**القيم**

- `name`: `string`. الحساب
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. نص قصير لقائمة الحركات

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `invalid_amount`، `unknown_society`

**مثال:**

```lua
NextM.registerCommand("lamps", { permission = "command.lamps" }, function(ctx)
	local ok, reason = NextM.society.remove("city", 1200, "Street lamps")
	ctx.reply(ok and "Paid." or "No: " .. reason)
end)
```

### society.deposit

```luau
NextM.society.deposit(name: string, player: Player, account: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. من شخصية إلى الحساب المشترك: الطرفين مع بعض، أو ولا واحد.

**القيم**

- `name`: `string`. الحساب المشترك
- `player`: `Player`. اللي يدفع. ممكن يكون غير متصل
- `account`: `string`. حسابه: `"cash"` أو `"bank"` أو `"dirty"`
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. نص قصير لقائمة الحركات

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `account_full`، `invalid_amount`، `unknown_account`، `unknown_society`، `not_found`

**مثال:**

```lua
NextM.registerCommand("donate", {
	playersOnly = true,
	args = { { name = "amount", type = "int", min = 1 } },
}, function(ctx, args)
	local ok, reason = NextM.society.deposit("ambulance", ctx.player, "bank", args.amount, "Donation")
	ctx.reply(ok and "Thank you." or "No: " .. reason)
end)
```

### society.withdraw

```luau
NextM.society.withdraw(name: string, player: Player, account: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. العكس: من الحساب المشترك إلى شخصية. القيم والأسباب نفس حقت
[`society.deposit`](#societydeposit).

**ترجع**

- `true`، أو `nil` وسبب

**مثال:**

```lua
NextM.on("playerRevived", function(player)
	NextM.society.withdraw("city", player, "bank", 50, "Get well soon")
end)
```

### society.history

```luau
NextM.society.history(name: string, limit: number?): ({ Movement }?, string?)
```

تنتظر. آخر حركات الحساب، الأحدث أولاً.

**القيم**

- `name`: `string`. الحساب
- `limit`: `number?`. 20 إلا إذا حددت غيره، و200 كحد أقصى

**ترجع**

- قائمة من `{account, delta, balance, reason, at}`. اسم الشخص ينضاف لسبب
  الإيداعات والسحوبات

**مثال:**

```lua
NextM.registerCommand("accounts", { permission = "command.accounts" }, function(ctx)
	for _, line in NextM.society.history("city", 5) or {} do
		ctx.reply(os.date("%d/%m ", line.at) .. NextM.money(line.delta) .. " " .. line.reason)
	end
end)
```

### society.members

```luau
NextM.society.members(job: string): ({ Member }?, string?)
```

تنتظر. كل أصحاب وظيفة، متصلين أو لا، الأعلى رتبة أولاً. 500 كحد أقصى.

**القيم**

- `job`: `string`. الوظيفة

**ترجع**

- قائمة من `{citizenid, fullname, grade, gradeLabel, online}`
- أو `nil` وسبب

**الأسباب:** `unknown_job`

**مثال:**

```lua
NextM.registerCommand("medics", {}, function(ctx)
	for _, member in NextM.society.members("ambulance") or {} do
		ctx.reply(member.fullname .. ", " .. member.gradeLabel .. (member.online and " (here)" or ""))
	end
end)
```

## الأساس بالاسم

### call

```luau
NextM.call(method: string, ...: any): ...any
```

تنتظر. كل استدعاء ينتظر فوق يمر من هنا. ما تحتاجها إلا للطرق القليلة اللي ما لها
دالة خاصة: شف [المخازن من السكربت](/docs/core-inventory#stashes-by-script).

تسأل الأساس عبر استدعاءات المنصة بين الموارد إذا قدرت، وبالأحداث إذا ما قدرت: بناء منصة
أو أساس أقدم، أو أكثر من 8 استدعاءات داخل بعض، أو جواب أكبر من إن الاستدعاء يحمله. الجواب نفسه في
الحالتين، والطريقة ما تشتغل مرتين أبداً. بعد تغيير على لاعب، يكون `player.money` (وباقي كائن
اللاعب) فيه القيمة الجديدة لما يرجع الاستدعاء.

الأساس عنده 10 ثواني عشان يرد. بعدها تحصل على `nil` و`timeout`. **وهذي مو "لا"**: ممكن الأساس
يكون سواها. لا تعيد دفعة، ولا ترجّع شي، عند `timeout` قبل ما تتأكد.

**القيم**

- `method`: `string`. مثل `"inventory.get"`
- `...`: `any`. قيمها

**ترجع**

- اللي ترجعه الطريقة، أو `nil` وسبب

**الأسباب:** `unknown_method`

**مثال:**

```lua
NextM.registerCommand("locker", { permission = "command.locker" }, function(ctx)
	local locker, reason = NextM.call("inventory.get", "evidence:12")
	ctx.reply(locker and #locker.items .. " things" or "No: " .. reason)
end)
```
