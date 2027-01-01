# كائن اللاعب

شخصية يلعب بها أحد. تحصل عليه من الأحداث والأوامر والأماكن والردود (callbacks)، أو بـ
[`NextM.getPlayer`](/docs/core-server-functions#getplayer).

```lua
NextM.on("playerLoaded", function(player)
	print(player.fullname, player.job.label, player.money.bank)
end)
```

قراءة أي حقل ما تنتظر أبداً، ولا الدوال اللي تقرأ فقط (`getMoney`، `hasItem`، `hasJob`،
...). أما اللي تغيّر شي فتنتظر جواب الأساس: وصف كل وحدة يقول لك، و
[طريقة عمل الانتظار](/docs/scripting#waiting) في الدليل. ولما يرجع استدعاء غيّر
شي، تكون الحقول قد أظهرت التغيير.

## الحقول

| الحقل | النوع | وش هو |
|---|---|---|
| `source` | number | رقم اللاعب في السيرفر. يصير `nil` إذا طلع أو غيّر الشخصية |
| `name` | string | اسمه في المنصة، مو اسم الشخصية |
| `citizenid` | string | معرّف الشخصية: 8 حروف وأرقام. استخدمه كمفتاح لأي شي تحفظه |
| `charId` | number | رقم الشخصية في قاعدة البيانات |
| `firstname`, `lastname`, `fullname` | string | اسم الشخصية |
| `dob` | string | تاريخ الميلاد، `"1994-03-14"` |
| `sex` | string | `"m"` أو `"f"` |
| `nationality` | string | اللي كتبه |
| `model` | string | الشكل اللي اختاره، على صورة hash |
| `group` | string | رتبته في الطاقم، مثل `"user"`. أدمن السيرفر نفسه يقدرون يسوون كل شي مهما كانت: اسأل بـ [`can`](#can) |
| `job` | table | `{name, label, type, onDuty, grade = {level, name, label, salary, isBoss}}` |
| `gang` | table | `{name, label, grade = {level, name, label, isBoss}}`. `name` يكون `"none"` بدون عصابة |
| `money` | table | `{cash, bank, dirty}` |
| `metadata` | table | [بيانات محفوظة مع الشخصية](#data-kept-with-the-character) |
| `items` | table | كم يحمل من كل غرض: `{water = 2}` |

لا تكتب في هذي الحقول: التغيير يصير في نسختك فقط، والتحديث الجاي يمسحه.

**بعد ما يطلع**، يصير `source` قيمته `nil` والكائن ما يتغير بعدها. وإذا رجع، تحصل على كائن
ثاني. عشان تعرف إن اللاعب لسا موجود بعد انتظار:

```lua
local function still_here(player)
	return player.source ~= nil and NextM.getPlayer(player.source) == player
end
```

## كل الدوال

| | |
|---|---|
| الفلوس | [`getMoney`](#getmoney)، [`addMoney`](#addmoney)، [`removeMoney`](#removemoney)، [`setMoney`](#setmoney)، [`transferMoney`](#transfermoney)، [`moveMoney`](#movemoney)، [`getTransactions`](#gettransactions) |
| الوظيفة والعصابة والطاقم | [`setJob`](#setjob)، [`setDuty`](#setduty)، [`hasJob`](#hasjob)، [`setGang`](#setgang)، [`hasGang`](#hasgang)، [`setGroup`](#setgroup)، [`can`](#can)، [`isAtLeast`](#isatleast) |
| الشكل | [`setModel`](#setmodel) |
| البيانات | [`getMeta`](#getmeta)، [`setMeta`](#setmeta)، [`addMeta`](#addmeta) |
| الأغراض | [`itemCount`](#itemcount)، [`hasItem`](#hasitem)، [`addItem`](#additem)، [`removeItem`](#removeitem)، [`giveItem`](#giveitem)، [`canCarry`](#cancarry)، [`getInventory`](#getinventory)، [`buy`](#buy)، [`exchange`](#exchange)، [`openStash`](#openstash) |
| المركبات | [`getVehicles`](#getvehicles)، [`giveVehicle`](#givevehicle)، [`buyVehicle`](#buyvehicle) |
| الجسم | [`position`](#position)، [`isNear`](#isnear)، [`revive`](#revive)، [`heal`](#heal)، [`teleport`](#teleport)، [`kick`](#kick) |
| الشاشة | [`notify`](/docs/core-interface#notify)، [`menu`](/docs/core-interface#menu)، [`input`](/docs/core-interface#input)، [`confirm`](/docs/core-interface#confirm)، [`progress`](/docs/core-interface#progress) |

`NextM.Player` هو الجدول اللي وراء كل كائن لاعب في موردك. أي دالة تضيفها له تصير
method:

```lua
function NextM.Player:isAdult()
	return self.metadata.adult == true
end
```

## الفلوس

الحسابات هي `"cash"` و`"bank"` و`"dirty"`. المبالغ أعداد صحيحة من 1. كل حركة تنكتب
مع سببها واسم موردك. السبب نص قصير للناس، لين 100 حرف؛
وبدونه يكون `unspecified`.

### getMoney

```luau
player:getMoney(account: string): number
```

الرصيد الموجود في الحساب.

**القيم**

- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`

**ترجع**

- المبلغ. و0 لحساب غير موجود

**مثال:**

```lua
NextM.on("playerLoaded", function(player)
	if player:getMoney("bank") < 100 then
		player:notify("Your account is nearly empty.", "warning")
	end
end)
```

### addMoney

```luau
player:addMoney(account: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. تعطي فلوس.

**القيم**

- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. سبب العملية

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `invalid_amount`، `unknown_account`، `account_full`

**مثال:**

```lua
NextM.on("playerRevived", function(player)
	player:addMoney("bank", 50, "Insurance")
end)
```

### removeMoney

```luau
player:removeMoney(account: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. تاخذ فلوس، أو ترفض إذا ما يقدر يدفعها: وقتها ما ينأخذ شي.

لا تفحص فلوسه أولاً. خذها، وشوف هل نجحت:
[خذ أولاً، لا تفحص](/docs/scripting#take-dont-check).

**القيم**

- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. سبب العملية

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `invalid_amount`، `unknown_account`

**مثال:**

```lua
NextM.registerCommand("busticket", { playersOnly = true }, function(ctx)
	local ok, reason = ctx.player:removeMoney("cash", 3, "Bus ticket")
	ctx.reply(ok and "Have a good trip." or "No ticket: " .. reason)
end)
```

### setMoney

```luau
player:setMoney(account: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. تحدد رصيد الحساب بمبلغ. لأدوات الطاقم فقط: لأنها تتجاهل اللي صار في هالوقت. للدفع أو
الخصم، استخدم الدالتين اللي فوق.

**القيم**

- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `amount`: `number`. عدد صحيح من 0
- `reason`: `string?`. سبب العملية

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `invalid_amount`، `unknown_account`

**مثال:**

```lua
NextM.registerCommand("washall", {
	permission = "command.setmoney",
	args = { { name = "player", type = "player" } },
}, function(ctx, args)
	args.player:setMoney("dirty", 0, "Fresh start")
end)
```

### transferMoney

```luau
player:transferMoney(to: Player | string, account: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. من شخصية لشخصية ثانية، بنفس الحساب في الطرفين: الطرفين مع بعض، أو ولا واحد.

**القيم**

- `to`: `Player or string`. المستلم: كائن لاعب، أو معرّف. ممكن يكون غير متصل
- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. سبب العملية

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `account_full`، `same_person`، `invalid_amount`، `unknown_account`، `not_found`

**مثال:**

```lua
NextM.registerCommand("tip", {
	playersOnly = true,
	args = { { name = "player", type = "player" }, { name = "amount", type = "int", min = 1, max = 100 } },
}, function(ctx, args)
	local ok, reason = ctx.player:transferMoney(args.player, "bank", args.amount, "Tip")
	ctx.reply(ok and "Sent." or "No: " .. reason)
end)
```

### moveMoney

```luau
player:moveMoney(from: string, to: string, amount: number, reason: string?): (true?, string?)
```

تنتظر. بين حسابين لنفس الشخصية، مثل الإيداع: الطرفين مع بعض، أو ولا واحد.

**القيم**

- `from`: `string`. الحساب اللي تطلع منه
- `to`: `string`. الحساب اللي تروح له
- `amount`: `number`. عدد صحيح من 1
- `reason`: `string?`. سبب العملية

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `account_full`، `invalid_amount`، `unknown_account`

`unknown_account` ترجع كذلك إذا كان الحسابين نفس الشي.

**مثال:**

```lua
NextM.registerCommand("stash50", { playersOnly = true }, function(ctx)
	local ok, reason = ctx.player:moveMoney("cash", "bank", 50, "Deposit")
	ctx.reply(ok and "Paid in." or "No: " .. reason)
end)
```

### getTransactions

```luau
player:getTransactions(account: string?, limit: number?): ({ Movement }?, string?)
```

تنتظر. آخر الحركات، الأحدث أولاً.

**القيم**

- `account`: `string?`. حساب واحد. وبدونه، كل الحسابات
- `limit`: `number?`. 20 إلا إذا حددت غيره، و200 كحد أقصى

**ترجع**

- قائمة من `{account, delta, balance, reason, at}`. `delta` تحت الصفر إذا طلعت فلوس، و`balance` هو
  رصيد الحساب بعدها، و`at` وقت يصلح لـ `os.date`
- أو `nil` وسبب

**الأسباب:** `unknown_account`

**مثال:**

```lua
NextM.registerCommand("lastpaid", { playersOnly = true }, function(ctx)
	for _, line in ctx.player:getTransactions("bank", 3) or {} do
		ctx.reply(NextM.money(line.delta) .. " " .. line.reason)
	end
end)
```

## الوظيفة والعصابة ورتبة الطاقم

### setJob

```luau
player:setJob(name: string, grade: number?): (true?, string?)
```

تنتظر. تعطي وظيفة. الوظيفة الجديدة تبدأ داخل الدوام أو خارجه حسب `defaultDuty` حقها. وتغيير الرتبة فقط
يبقي حالة الدوام.

**القيم**

- `name`: `string`. الوظيفة
- `grade`: `number?`. تُعد من 0، وهي المستخدمة إذا تركتها

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `unknown_job`، `unknown_grade`

**مثال:**

```lua
NextM.registerPlaceType("jobcentre", { label = "Job centre", prompt = "Look for work" }, function(player)
	if player:confirm("Job centre", "Drive a taxi?") then
		player:setJob("taxi")
	end
end)
```

### setDuty

```luau
player:setDuty(onDuty: boolean): (true?, string?)
```

تنتظر. تدخله الدوام أو تطلعه منه. في وظيفة فيها [`duty = false`](/docs/core-config-jobs#settings) يكون دايماً في
الدوام: و`false` تنرفض.

**القيم**

- `onDuty`: `boolean`. `true`: في الدوام

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `no_duty`

**مثال:**

```lua
NextM.on("playerDown", function(player)
	player:setDuty(false)
end)
```

### hasJob

```luau
player:hasJob(name: string, minGrade: number?): boolean
```

هل عنده الوظيفة. ما تنظر للدوام: لهذا اقرأ `player.job.onDuty`.

**القيم**

- `name`: `string`. الوظيفة
- `minGrade`: `number?`. هذي الرتبة أو أعلى

**ترجع**

- `true` أو `false`

**مثال:**

```lua
NextM.registerUsableItem("repairkit", function(player)
	if not player:hasJob("mechanic") or not player.job.onDuty then
		return player:notify("Leave that to a mechanic.", "error")
	end
end)
```

### setGang

```luau
player:setGang(name: string, grade: number?): (true?, string?)
```

تنتظر. تدخله عصابة. و`"none"` تطلعه منها.

**القيم**

- `name`: `string`. العصابة
- `grade`: `number?`. تُعد من 0

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `unknown_gang`، `unknown_grade`

**مثال:**

```lua
NextM.registerCommand("leavegang", { playersOnly = true }, function(ctx)
	ctx.player:setGang("none")
end)
```

### hasGang

```luau
player:hasGang(name: string, minGrade: number?): boolean
```

هل هو في العصابة.

**القيم**

- `name`: `string`. العصابة
- `minGrade`: `number?`. هذي الرتبة أو أعلى

**ترجع**

- `true` أو `false`

**مثال:**

```lua
NextM.registerCommand("hideout", { playersOnly = true }, function(ctx)
	ctx.reply(ctx.player:hasGang("causeway") and "Behind the bait shop." or "What hideout?")
end)
```

### setGroup

```luau
player:setGroup(group: string): (true?, string?)
```

تنتظر. تعطي رتبة طاقم. الرتبة للشخص نفسه مو للشخصية: كل شخصياته تاخذها.

**القيم**

- `group`: `string`. اسم الرتبة، مثل `"mod"`

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `unknown_group`

**مثال:**

```lua
NextM.registerCommand("stepdown", { playersOnly = true }, function(ctx)
	ctx.player:setGroup("user")
end)
```

### can

```luau
player:can(permission: string): boolean
```

هل عنده صلاحية، من رتبة الطاقم حقه. أدمن السيرفر نفسه عندهم كل الصلاحيات. الأسماء
تختارها أنت؛ و`"command.*"` في رتبة تغطي `"command.anything"`. شف
[رتب الطاقم](/docs/core-config-groups).

**القيم**

- `permission`: `string`. مثل `"vault.open"`

**ترجع**

- `true` أو `false`

**مثال:**

```lua
NextM.registerPlaceType("vault", { label = "Vault", prompt = "Open the vault" }, function(player)
	if not player:can("vault.open") then
		return player:notify("It is locked.", "error")
	end
	player:openStash("vault", { label = "Vault", slots = 60, maxWeight = 200000 })
end)
```

### isAtLeast

```luau
player:isAtLeast(group: string): boolean
```

هل رتبته في الطاقم هي هذي أو أعلى. دايماً `true` لأدمن السيرفر نفسه.

**القيم**

- `group`: `string`. اسم الرتبة

**ترجع**

- `true` أو `false`

**مثال:**

```lua
NextM.on("playerLoaded", function(player)
	if player:isAtLeast("mod") then
		player:notify("Two reports are waiting.")
	end
end)
```

## بيانات محفوظة مع الشخصية

أي شي تبي تحفظه مع الشخصية: رقم، نص، `true` أو `false`، أو جدول منها. ينحفظ،
ويكون موجود في الزيارة الجاية. اسمه metadata.

NextM يستخدم المفاتيح `hunger` و`thirst` و`isDead` و`armour` و`cuffed` و`licences` و`look` و`lookAgain` و`clothes` و`outfits` و`weapons`
و`rounds` و`emotes` و`hudZone` و`speedUnit`. ابدأ مفاتيحك باسم
موردك إذا ممكن سكربت ثاني يستخدم نفس الكلمة. ضبط `cuffed` (بأي قيمة غير `false` أو `nil`) يسوي أكثر من
حفظها: الأساس يفضّي اليد ويلغي ضربات هذا اللاعب على الآخرين، ما عدا ضربات السيارة، طول ما هي موجودة.

لعبة اللاعب نفسه تستلم كل هذي البيانات. لا تحط فيها أسرار.

### getMeta

```luau
player:getMeta(key: string): any
```

تقرأ قيمة. إذا كانت جدول، عدّل على نسخة (`table.clone`)، ثم احفظ النسخة بـ `setMeta`.

**القيم**

- `key`: `string`. الاسم اللي عطيته لها

**ترجع**

- القيمة، أو `nil`

**مثال:**

```lua
NextM.on("playerLoaded", function(player)
	local visits = (player:getMeta("visits") or 0) + 1
	player:setMeta("visits", visits)
end)
```

### setModel

```luau
player:setModel(model: string): (true?, string?)
```

تنتظر. تعطي الشخصية جسم ثاني بشكل دائم. `player.model` فيه الجسم الحالي.

**القيم**

- `model`: `string`. hash لشخص من اللعبة، بصيغة hex: من الموجودين في [`config/models.luau`](/docs/core-config-looks) و[`config/peds.luau`](/docs/core-config-peds)

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `unknown_model`

**مثال:**

```lua
NextM.registerCommand("biker", { playersOnly = true }, function(ctx)
	ctx.player:setModel("3276f5c8fe1c1571")
end)
```

### setMeta

```luau
player:setMeta(key: string, value: any): (true?, string?)
```

تنتظر. تحفظ قيمة.

**القيم**

- `key`: `string`. من 1 إلى 60 حرف
- `value`: `any`. `nil` تحذفها. تقريباً 16,000 حرف كحد أقصى بعد كتابتها كـ JSON

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `invalid_metadata`

**مثال:**

```lua
NextM.registerCommand("motto", {
	playersOnly = true,
	args = { { name = "words", type = "text" } },
}, function(ctx, args)
	ctx.player:setMeta("motto", args.words:sub(1, 100))
end)
```

### addMeta

```luau
player:addMeta(key: string, delta: number, min: number?, max: number?): (number?, string?)
```

تنتظر. تضيف على رقم وتبقيه داخل الحدود. القيمة المفقودة تعتبر 0.

**القيم**

- `key`: `string`. الاسم اللي عطيته لها
- `delta`: `number`. المقدار المضاف. تحت الصفر للخصم
- `min`: `number?`. 0 إلا إذا حددت غيره
- `max`: `number?`. 100 إلا إذا حددت غيره

**ترجع**

- القيمة الجديدة، أو `nil` وسبب

**الأسباب:** `invalid_amount`، `invalid_metadata`

**مثال:**

```lua
NextM.registerUsableItem("cola", function(player)
	if player:addMeta("stress", -10) == 0 then
		player:notify("You feel calm.")
	end
end)
```

## الأغراض

طريقة عمل الخانات والوزن والتكديس موجودة في [الحقيبة](/docs/core-inventory).

### itemCount

```luau
player:itemCount(name: string): number
```

كم يحمل من غرض.

**القيم**

- `name`: `string`. الغرض

**ترجع**

- العدد

**مثال:**

```lua
NextM.registerCommand("myfish", { playersOnly = true }, function(ctx)
	ctx.reply("Fish: " .. ctx.player:itemCount("fish"))
end)
```

### hasItem

```luau
player:hasItem(name: string, count: number?): boolean
```

هل يحمل الغرض. زينة لاختيار وش تعرض. أما قبل ما تاخذ شي، فما تثبت شي:
[خذ أولاً، لا تفحص](/docs/scripting#take-dont-check).

**القيم**

- `name`: `string`. الغرض
- `count`: `number?`. على الأقل هذا العدد (1)

**ترجع**

- `true` أو `false`

**مثال:**

```lua
NextM.registerUsableItem("scrap", function(player)
	player:notify(player:hasItem("lockpick") and "You have all you need." or "Scrap alone won't do.")
end)
```

### addItem

```luau
player:addItem(name: string, count: number?, metadata: table?): (true?, string?)
```

تنتظر. تعطي أغراض: كلها، أو ولا شي.

**القيم**

- `name`: `string`. الغرض
- `count`: `number?`. 1 إلا إذا حددت غيره
- `metadata`: `table?`. بيانات محفوظة مع هذي الأغراض، مثل `{note = "From Ann"}`. تقريباً 4,000 حرف
  كحد أقصى، وبدون كثرة جداول داخل جداول

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `unknown_item`، `too_heavy`، `no_room`، `invalid_amount`، `invalid_metadata`

**مثال:**

```lua
NextM.registerCommand("sample", { playersOnly = true }, function(ctx)
	if not NextM.cooldown(ctx.source, "sample", 3600) then
		return ctx.reply("One per hour.")
	end
	local ok, reason = ctx.player:addItem("coffee", 1)
	ctx.reply(ok and "On the house." or "No: " .. reason)
end)
```

### removeItem

```luau
player:removeItem(name: string, count: number?, slot: number?): (true?, string?)
```

تنتظر. تاخذ أغراض: كلها، أو ولا شي.

**القيم**

- `name`: `string`. الغرض
- `count`: `number?`. 1 إلا إذا حددت غيره
- `slot`: `number?`. من هذي الخانة فقط

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_items`، `invalid_amount`

**مثال:**

```lua
NextM.registerPlaceType("scrapyard", { label = "Scrapyard", prompt = "Sell ten pieces" }, function(player)
	if player:removeItem("scrap", 10) then
		player:addMoney("cash", 150, "Scrap metal")
	else
		player:notify("Bring me ten.", "error")
	end
end)
```

### giveItem

```luau
player:giveItem(to: Player | string, name: string, count: number?): (true?, string?)
```

تنتظر. تسلّم أغراض لشخصية ثانية، كلها أو ولا شي: تطلع من جيوب واحد وتوصل لجيوب الثاني في خطوة
وحدة، مع بياناتها. التأكد من المسافة عليك أنت.

**القيم**

- `to`: `Player | string`. كائن لاعب أو citizen id
- `name`: `string`. الغرض
- `count`: `number?`. 1 إلا إذا حددت غيره

**ترجع**

- `true`، أو `nil` وسبب

**مثال:**

```lua
NextM.registerCommand("passwater", { playersOnly = true, args = { { name = "player", type = "player" } } }, function(ctx, args)
	if not ctx.player:isNear(args.player, 3) then
		return ctx.reply("Too far.")
	end
	local ok, reason = ctx.player:giveItem(args.player, "water")
	ctx.reply(ok and "Given." or `Not given: {reason}`)
end)
```

### canCarry

```luau
player:canCarry(name: string, count: number?): (true?, string?)
```

تنتظر. هل `addItem` بيقبلها الحين، عشان تبلغه بدري. و`addItem` يتأكد مرة ثانية.

**القيم**

- `name`: `string`. الغرض
- `count`: `number?`. 1 إلا إذا حددت غيره

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `too_heavy`، `no_room`، `unknown_item`، `invalid_amount`

**مثال:**

```lua
NextM.registerCommand("roomforfish", { playersOnly = true }, function(ctx)
	local ok, reason = ctx.player:canCarry("fish", 5)
	ctx.reply(ok and "Yes." or "No: " .. reason)
end)
```

### getInventory

```luau
player:getInventory(): (Inventory?, string?)
```

تنتظر. كل اللي في جيوبه، خانة خانة.

**ترجع**

- `{id, label, slots, weight, maxWeight, items}`. `items` قائمة من
  `{slot, name, label, count, weight, description, usable, metadata}`. الأوزان بالجرام؛ و`weight` في كل عنصر هو وزن الكومة كاملة
- أو `nil` وسبب

**مثال:**

```lua
NextM.registerCommand("pockets", { playersOnly = true }, function(ctx)
	local pockets = ctx.player:getInventory()
	for _, item in pockets and pockets.items or {} do
		ctx.reply(item.count .. " " .. item.label)
	end
end)
```

### buy

```luau
player:buy(cart: { CartLine }, account: string, reason: string?): (number?, string?)
```

تنتظر. بضايع مقابل فلوس في خطوة وحدة: يدفع فقط إذا كل شي يدخل، ويستلم فقط إذا دفع.

الأسعار من عندك أنت. لا تستخدم أبداً سعر أرسلته لعبة لاعب.

**القيم**

- `cart`: `list`. من 1 إلى 50 سطر `{name, count, price, metadata?}`. `price` سعر الحبة، وممكن يكون 0
- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `reason`: `string?`. سبب العملية

**ترجع**

- إجمالي المدفوع، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `too_heavy`، `no_room`، `unknown_item`، `invalid_amount`، `unknown_account`، `invalid_metadata`

**مثال:**

```lua
NextM.registerCommand("lunch", { playersOnly = true }, function(ctx)
	local paid, reason = ctx.player:buy({
		{ name = "sandwich", count = 1, price = 14 },
		{ name = "water", count = 1, price = 4 },
	}, "cash", "Lunch")
	ctx.reply(paid and "Enjoy. " .. NextM.money(paid) or "No: " .. reason)
end)
```

### exchange

```luau
player:exchange(deal: Deal, reason: string?): (true?, string?)
```

تنتظر. عدة تغييرات على شخصية وحدة في خطوة وحدة: أغراض تطلع وتدخل، وفلوس، وبيانات محفوظة معها، وحصة شركة.
كل شي ينفحص أولاً؛ وبعدها إما يصير كل شي أو ولا شي. تنفع للشغل اللي يحوّل شي إلى شي ثاني، أو لعملية بيع،
أو لأجر يجي معه نقاط خبرة.

الأسعار من عندك أنت. لا تستخدم أبداً سعر أرسلته لعبة لاعب.

**القيم**

- `deal`: `table`. كل جزء فيه اختياري:

| في `deal` | النوع | وش يسوي |
|---|---|---|
| `take` | list | لين 50 عنصر `{name, count, slot?, metadata?}` تطلع من الجيوب. مكانها يُحسب للي بيدخل. مع `slot` و`metadata` اللي شفتها هناك، أي كومة ثانية انحطت في الخانة بعدها تنرفض (`not_enough_items`)؛ والغرض اللي ما له بيانات له `{}` |
| `give` | list | لين 50 عنصر `{name, count, metadata?}` تدخل |
| `money` | number | عدد صحيح. فوق 0 تنعطى له، وتحت 0 تنأخذ منه |
| `account` | string | `"cash"` (الافتراضي)، أو `"bank"`، أو `"dirty"` |
| `society` | table | `{name, amount}`: تنضاف لهذا الحساب المشترك زيادة. ما ينأخذ منه شي مقابلها |
| `meta` | table | `{key = value}`: تنحفظ مع الشخصية، مثل [`setMeta`](#setmeta) |

- `reason`: `string?`. سبب العملية، يظهر في السجلات

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_enough_items`، `not_enough_money`، `account_full`، `too_heavy`، `no_room`، `unknown_item`، `invalid_amount`، `unknown_account`، `unknown_society`، `invalid_metadata`

**مثال:**

```lua
NextM.registerPlaceType("smelter", { label = "Smelter", prompt = "Melt three ores" }, function(player)
	local ok, reason = player:exchange({
		take = { { name = "iron_ore", count = 3 } },
		give = { { name = "ironbar", count = 1 } },
		money = -5,
	}, "Smelter")
	player:notify(ok and "One bar." or "No: " .. reason)
end)
```

### openStash

```luau
player:openStash(id: string, options: StashOptions?): (true?, string?)
```

تنتظر. تفتح جيوبه وبجنبها [مخزن](/docs/core-inventory#stashes). ترجع أول ما تنفتح
النافذة، مو لما تتقفل.

من يحق له يفتحه شغلك أنت: أي شخص تستدعيها له يقدر.

**القيم**

- `id`: `string`. المخزن، من 1 إلى 80 حرف. `"player:<citizen id>"` يعني جيوب شخص
- `options`: `table?`. `label` (الاسم المعروض؛ وبدونه id)، `slots` (من 1 إلى 200)، `maxWeight` (بالجرام).
  بدون الأخيرين، تُستخدم قيم إعدادات `inventory`. ولا تنطبق على جيوب شخص

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `offline`، `not_found`، `same_person`، `too_far`

`offline` ترجع كذلك لجيوب شخص مو موجود، و`too_far` لجيوب شخص يبعد أكثر من 8 أمتار.

**مثال:**

```lua
NextM.registerPlaceType("wardrobe", { label = "Wardrobe", prompt = "Open your wardrobe" }, function(player)
	player:openStash("wardrobe:" .. player.citizenid, { label = "Wardrobe", slots = 20 })
end)
```

## المركبات

أوراق المركبة، وكل شي ثاني تقدر تسويه فيها، موجود في [المركبات](/docs/core-vehicles).

### getVehicles

```luau
player:getVehicles(): ({ Vehicle }?, string?)
```

تنتظر. المركبات اللي يملكها، 200 كحد أقصى.

**ترجع**

- قائمة [أوراق](/docs/core-vehicles#papers)، أو `nil` وسبب

**مثال:**

```lua
NextM.registerCommand("mycars", { playersOnly = true }, function(ctx)
	for _, vehicle in ctx.player:getVehicles() or {} do
		ctx.reply(vehicle.label .. " " .. vehicle.plate .. ": " .. vehicle.state)
	end
end)
```

### giveVehicle

```luau
player:giveVehicle(model: string, options: VehicleOptions?): (Vehicle?, string?)
```

تنتظر. مركبة جديدة باسمه، موقفة في كراج.

NextM ما يعرف هل الموديل موجود في اللعبة. أي hash غلط ينقبل هنا، وبعدين ما تطلع
أي سيارة.

**القيم**

- `model`: `string`. اسم من [القائمة](/docs/core-config-vehicles)، مثل `"tulip"`، أو hash الموديل بصيغة hex
- `options`: `table?`. `label` (`"Vehicle"` بدونه)، `garage` (`"central"`)، `plate` (من 2 إلى 8 حروف
  أو أرقام أو مسافات؛ وبدونها تنختار عشوائياً)

**ترجع**

- [أوراقها](/docs/core-vehicles#papers)، أو `nil` وسبب

**الأسباب:** `unknown_model`، `invalid_plate`، `plate_taken`

**مثال:**

```lua
NextM.registerCommand("prize", {
	permission = "command.givevehicle",
	args = { { name = "player", type = "player" } },
}, function(ctx, args)
	local car, reason = args.player:giveVehicle("3d45e1e69ec09232", { label = "First prize" })
	ctx.reply(car and "Plate " .. car.plate or "No: " .. reason)
end)
```

### buyVehicle

```luau
player:buyVehicle(model: string, price: number, account: string, options: VehicleOptions?): (Vehicle?, string?)
```

تنتظر. مثل `giveVehicle`، والفلوس تطلع في نفس الخطوة: ياخذ الأوراق فقط إذا دفع.

**القيم**

- `model`: `string`. اسم من [القائمة](/docs/core-config-vehicles)، مثل `"tulip"`، أو hash الموديل بصيغة hex
- `price`: `number`. عدد صحيح من 0
- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `options`: `table?`. مثل اللي فوق

**ترجع**

- [أوراقها](/docs/core-vehicles#papers)، أو `nil` وسبب

**الأسباب:** `not_enough_money`، `invalid_amount`، `unknown_account`، `unknown_model`، `invalid_plate`، `plate_taken`

**مثال:**

```lua
NextM.registerPlaceType("usedcar", { label = "Used car", prompt = "Buy this one" }, function(player)
	local car, reason = player:buyVehicle("3d45e1e69ec09232", 4500, "bank", { label = "Old coupe" })
	player:notify(car and "It waits at the garage." or "No: " .. reason)
end)
```

## الجسم

السيرفر ما يقدر يقرأ صحة اللاعب ولا يحددها: يطلب هذا من لعبته. `true` معناها إن الطلب انرسل.

### position

```luau
player:position(): Point?
```

مكانه.

**ترجع**

- `{x, y, z}`، أو `nil` إذا مو معروف

**مثال:**

```lua
NextM.registerCommand("where", { playersOnly = true }, function(ctx)
	local at = ctx.player:position()
	ctx.reply(at and string.format("%.0f, %.0f", at.x, at.y) or "Nobody knows.")
end)
```

### isNear

```luau
player:isNear(target: Player | Point, radius: number): boolean
```

هل هو قريب من شي. اسأل مرة ثانية بعد كل انتظار.

**القيم**

- `target`: `Player or point`. كائن لاعب، أو `{x, y, z}`. المكان (place) ينفع
- `radius`: `number`. بالأمتار

**ترجع**

- `true` أو `false`. و`false` إذا الموقع مو معروف

**مثال:**

```lua
NextM.registerPlaceType("fountain", { label = "Fountain", prompt = "Make a wish" }, function(player, place)
	local wish = player:input({ title = "Your wish", fields = { { name = "text", label = "Wish" } } })
	if wish and player:isNear(place, 5) then
		player:removeMoney("cash", 1, "Fountain")
	end
end)
```

### revive

```luau
player:revive(position: Point?): (true?, string?)
```

تنتظر. تقوّم واحد طايح، مكانه أو في مكان ثاني. وإذا مو طايح،
تعالجه.

**القيم**

- `position`: `point?`. `{x, y, z}`

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `offline`، `invalid_place`

**مثال:**

```lua
NextM.registerCommand("miracle", { permission = "command.revive" }, function()
	for _, player in NextM.getPlayers() do
		if player.metadata.isDead then
			player:revive()
		end
	end
end)
```

### heal

```luau
player:heal(): (true?, string?)
```

تنتظر. صحة كاملة.

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `offline`، `is_down`

**مثال:**

```lua
NextM.registerPlaceType("spring", { label = "Warm spring", prompt = "Take a bath" }, function(player)
	if player:progress({ label = "Bathing", ms = 10000 }) then
		player:heal()
	end
end)
```

### teleport

```luau
player:teleport(position: Point): (true?, string?)
```

تنتظر. تنقله.

**القيم**

- `position`: `point`. `{x, y, z}`

**ترجع**

- `true`، أو `nil` وسبب

**الأسباب:** `offline`، `invalid_place`

**مثال:**

```lua
NextM.registerPlaceType("ferry", { label = "Ferry", prompt = "Cross the bay" }, function(player)
	local ports = NextM.getPlaces("ferry") or {}
	if #ports > 1 then
		player:teleport(ports[math.random(#ports)])
	end
end)
```

### kick

```luau
player:kick(reason: string?): boolean
```

تفصله من السيرفر.

**القيم**

- `reason`: `string?`. النص اللي يقرأه

**ترجع**

- `true` إذا نجحت

**مثال:**

```lua
NextM.registerCommand("bye", { playersOnly = true }, function(ctx)
	ctx.player:kick("See you soon.")
end)
```

## الشاشة

### notify

```luau
player:notify(text: string, type: string?, ms: number?)
```

رسالة. شف [الواجهة](/docs/core-interface#notify).

### menu

```luau
player:menu(def: MenuDef): (any, MenuItem?, boolean?)
```

قائمة تختار منها. شف [الواجهة](/docs/core-interface#menu).

### input

```luau
player:input(def: FormDef): { [string]: any }?
```

نموذج تعبئة. شف [الواجهة](/docs/core-interface#input).

### confirm

```luau
player:confirm(title: string, text: string?): boolean
```

سؤال بنعم أو لا. شف [الواجهة](/docs/core-interface#confirm).

### progress

```luau
player:progress(def: ProgressDef): boolean
```

شريط يمتلي. شف [الواجهة](/docs/core-interface#progress).
