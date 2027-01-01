# أحداث السيرفر

استمع لها بـ [`NextM.on`](/docs/core-server-functions#on). تقدر تنتظر داخل دالتك. هذي أخبار، مو
أسئلة: ما تقدر توقف اللي تخبرك به.

```lua
NextM.on("jobChanged", function(player, new, old)
	if new.name ~= old.name then
		print(player.fullname .. ": " .. old.name .. " to " .. new.name)
	end
end)
```

لعبة اللاعب لها [أحداثها الخاصة](/docs/core-client-events)، بقيم مختلفة.

| | |
|---|---|
| الأساس | [`ready`](#ready) |
| الدخول والخروج | [`playerLoaded`](#playerloaded)، [`playerUnloaded`](#playerunloaded) |
| التغييرات | [`playerUpdated`](#playerupdated)، [`moneyChanged`](#moneychanged)، [`jobChanged`](#jobchanged)، [`gangChanged`](#gangchanged) |
| أفعالهم | [`itemUsed`](#itemused)، [`placeUsed`](#placeused)، [`placeAimed`](#placeaimed)، [`vehicleEntered`](#vehicleentered)، [`vehicleLeft`](#vehicleleft)، [`vehicleStored`](#vehiclestored) |
| الأذى | [`playerDown`](#playerdown)، [`playerRevived`](#playerrevived)، [`playerHealed`](#playerhealed)، [`weaponBlocked`](#weaponblocked) |

## الأساس

### ready

```luau
NextM.on("ready", fn: () -> ())
```

الأساس رد: [`NextM.shared`](/docs/core-shared-data) صار معبّى والاستدعاءات تشتغل. ويتكرر كل
مرة يعيد `nextm_core` التشغيل.

**مثال:**

```lua
NextM.on("ready", function()
	print(NextM.shared.items.water.label)
end)
```

## الدخول والخروج

### playerLoaded

```luau
NextM.on("playerLoaded", fn: (player: Player) -> ())
```

شخصية بدأت تلعب. ولما يبدأ موردك أو الأساس، يتكرر مرة لكل شخصية
موجودة من قبل: ما تحتاج تدور عليهم بنفسك.

**القيم**

- `player`: `Player`. [كائن اللاعب](/docs/core-server-player)

**مثال:**

```lua
NextM.on("playerLoaded", function(player)
	player:notify("Good to see you, " .. player.firstname .. ".")
end)
```

### playerUnloaded

```luau
NextM.on("playerUnloaded", fn: (player: Player, reason: string, source: number) -> ())
```

طلع من السيرفر، أو رجع لقائمة شخصياته. انسَ هنا اللي حفظته عنه.

لما يعيد `nextm_core` التشغيل، الكل ياخذ هذا الحدث مع `"left"`، وبعده `playerLoaded`.

**القيم**

- `player`: `Player`. مثل ما كان. `player.source` يكون `nil` من قبل
- `reason`: `string`. `"left"` أو `"logout"`
- `source`: `number`. رقم اللاعب إلى الحين

**مثال:**

```lua
local tables = {}
NextM.on("playerUnloaded", function(player, reason, source)
	tables[source] = nil
end)
```

## التغييرات

### playerUpdated

```luau
NextM.on("playerUpdated", fn: (player: Player, key: string, value: any) -> ())
```

تغيّر حقل واحد في كائن اللاعب. يجي كثير: الجوع والعطش يتغيرون كل دقيقة.

**القيم**

- `player`: `Player`. والقيمة الجديدة فيه من قبل
- `key`: `string`. `job` أو `gang` أو `group` أو `money` أو `metadata` أو `items`
- `value`: `any`. الحقل الجديد كامل

**مثال:**

```lua
NextM.on("playerUpdated", function(player, key)
	if key == "group" then
		print(player.fullname .. " is now " .. player.group)
	end
end)
```

### moneyChanged

```luau
NextM.on("moneyChanged", fn: (player: Player, account: string, balance: number, delta: number, reason: string) -> ())
```

دخلت فلوس أو طلعت.

**القيم**

- `player`: `Player`. صاحبها
- `account`: `string`. `"cash"` أو `"bank"` أو `"dirty"`
- `balance`: `number`. رصيد الحساب الحين
- `delta`: `number`. الفرق، وتحت الصفر إذا طلعت فلوس
- `reason`: `string`. سبب العملية

**مثال:**

```lua
NextM.on("moneyChanged", function(player, account, balance, delta, reason)
	if delta >= 100000 then
		print(player.fullname .. " received " .. NextM.money(delta) .. " (" .. reason .. ")")
	end
end)
```

### jobChanged

```luau
NextM.on("jobChanged", fn: (player: Player, new: Job, old: Job) -> ())
```

وظيفة جديدة، أو رتبة جديدة، أو دخول وخروج من الدوام.

**القيم**

- `player`: `Player`. مَن
- `new`: `table`. الوظيفة الحين، مثل `player.job`
- `old`: `table`. الوظيفة قبل

**مثال:**

```lua
NextM.on("jobChanged", function(player, new, old)
	if new.name == old.name and new.onDuty and not old.onDuty then
		player:notify("Your shift begins.")
	end
end)
```

### gangChanged

```luau
NextM.on("gangChanged", fn: (player: Player, new: Gang, old: Gang) -> ())
```

عصابة جديدة أو رتبة جديدة فيها.

**القيم**

- `player`: `Player`. مَن
- `new`: `table`. العصابة الحين، مثل `player.gang`
- `old`: `table`. العصابة قبل

**مثال:**

```lua
NextM.on("gangChanged", function(player, new)
	print(player.fullname .. " is with " .. new.label)
end)
```

## أفعالهم

### itemUsed

```luau
NextM.on("itemUsed", fn: (player: Player, item: UsedItem) -> ())
```

استخدم غرض، أي غرض قابل للاستخدام. لغرض واحد فقط، استخدم
[`NextM.registerUsableItem`](/docs/core-server-functions#registerusableitem).

**القيم**

- `player`: `Player`. مَن
- `item`: `table`. `{name, slot, count, metadata}`

**مثال:**

```lua
NextM.on("itemUsed", function(player, item)
	if item.name == "coffee" then
		player:addMeta("sleep", -20)
	end
end)
```

### placeUsed

```luau
NextM.on("placeUsed", fn: (player: Player, place: Place) -> ())
```

ضغط المفتاح عند مكان، من أي نوع. لأماكنك أنت، استخدم
[`NextM.registerPlaceType`](/docs/core-places#registerplacetype).

**القيم**

- `player`: `Player`. مَن
- `place`: `table`. `{id, type, name, label, x, y, z, heading, data}`

**مثال:**

```lua
NextM.on("placeUsed", function(player, place)
	print(player.fullname .. " at " .. place.type .. " " .. place.name)
end)
```

### placeAimed

```luau
NextM.on("placeAimed", fn: (player: Player, place: Place) -> ())
```

يوجّه شي على الشخص اللي واقف عند مكان (مثل بائع المحل)، حسب ما تقوله لعبته. وهو مجرد تلميح: السيرفر تأكد إن المكان فيه شخص،
وإنهم واقفين على بعد 15 متر من ذاك الشخص، وإن لهم حق استخدام المكان، وإنهم مو طايحين ولا مكلبشين، ويمسكون
شي غير اليد الفاضية. افحص السلاح بنفسك إذا يهمك: `player(player.source).weapon`. ويتكرر
كل 3 ثواني طول ما هو مستمر في التوجيه. [`NextM.placePose`](/docs/core-places#placepose) يخلي الشخص يتفاعل.

**القيم**

- `player`: `Player`. مَن
- `place`: `table`. `{id, type, name, label, x, y, z, heading, data, marked}`

**مثال:**

```lua
NextM.on("placeAimed", function(player, place)
	if place.type == "shop" then
		NextM.placePose(place.id, "hands_up")
	end
end)
```

### vehicleEntered

```luau
NextM.on("vehicleEntered", fn: (player: Player, vehicle: Vehicle, isDriver: boolean) -> ())
```

ركب مركبة لها أوراق. سيارات الشارع ما تنحسب. الأساس يفحص مرة كل ثانية.

**القيم**

- `player`: `Player`. مَن
- `vehicle`: `table`. [أوراقها](/docs/core-vehicles#papers)
- `isDriver`: `boolean`. `true` إذا على المقود

**مثال:**

```lua
NextM.on("vehicleEntered", function(player, vehicle, isDriver)
	if isDriver and vehicle.citizenid ~= player.citizenid then
		player:notify("This isn't your car.", "warning")
	end
end)
```

### vehicleLeft

```luau
NextM.on("vehicleLeft", fn: (player: Player, vehicle: Vehicle) -> ())
```

نزل منها. ما ينرسل إذا انشالت المركبة وهو جالس فيها.

**القيم**

- `player`: `Player`. مَن
- `vehicle`: `table`. [أوراقها](/docs/core-vehicles#papers)

**مثال:**

```lua
NextM.on("vehicleLeft", function(player, vehicle)
	print(vehicle.plate .. " was left")
end)
```

### vehicleStored

```luau
NextM.on("vehicleStored", fn: (player: Player, vehicle: Vehicle) -> ())
```

انساقت مركبة إلى كراج وانحفظت بـ [`vehicles.store`](/docs/core-vehicles#vehiclesstore).

**القيم**

- `player`: `Player`. اللي طلب
- `vehicle`: `table`. [أوراقها](/docs/core-vehicles#papers)

**مثال:**

```lua
NextM.on("vehicleStored", function(player, vehicle)
	print(player.fullname .. " parked " .. vehicle.plate .. " at " .. vehicle.garage)
end)
```

## الأذى

`playerDown` و`playerRevived` يحتاجون [`death.enabled`](/docs/core-config-main#death).

### playerDown

```luau
NextM.on("playerDown", fn: (player: Player, death: Death) -> ())
```

طاح. لعبته هي اللي تقول هذا، وتقول مين سواها: تلميح، مو دليل.

**القيم**

- `player`: `Player`. مَن
- `death`: `table`. `killer`: رقم لاعب، أو `nil`. `weapon`: قيمة hash، كرقم

**مثال:**

```lua
NextM.on("playerDown", function(player, death)
	local killer = death.killer and NextM.getPlayer(death.killer)
	print(player.fullname .. " went down" .. (killer and ", by " .. killer.fullname or ""))
end)
```

### playerRevived

```luau
NextM.on("playerRevived", fn: (player: Player) -> ())
```

قام على رجوله مرة ثانية: أنقذه أحد، أو قوّمه الطاقم، أو رجع من المستشفى.

**القيم**

- `player`: `Player`. مَن

**مثال:**

```lua
NextM.on("playerRevived", function(player)
	player:setMeta("stress", 50)
end)
```

### playerHealed

رجعت صحته كاملة: `/heal`، أو [`player:heal`](/docs/core-server-player#heal)، أو غرض فيه `health`. هذا مو من
أحداث `NextM.on`: اسمع حدث الأساس نفسه، وهو يعطي رقم اللاعب.

```lua
on("nextm:playerHealed", function(source)
	local player = NextM.getPlayer(source)
	if player then
		print(player.fullname .. " is well again")
	end
end)
```

### weaponBlocked

```luau
NextM.on("weaponBlocked", fn: (player: Player, target: number?, weapon: string) -> ())
```

ضرب أحد بسلاح مو موجود في جيوبه، والسيرفر ألغى الضربة. مرة وحدة كحد أقصى
كل 10 ثواني لكل لاعب. يحتاج [`weapons.enforce`](/docs/core-config-main#weapons).

**القيم**

- `player`: `Player`. اللي ضرب
- `target`: `number?`. رقم اللاعب المضروب. `nil` إذا كانت سيارة
- `weapon`: `string`. hash السلاح، بصيغة hex

**مثال:**

```lua
NextM.on("weaponBlocked", function(player, target, weapon)
	print(player.fullname .. " uses a weapon they don't have: " .. weapon)
end)
```
