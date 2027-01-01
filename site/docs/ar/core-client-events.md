# أحداث العميل (client)

في لعبة اللاعب، استمع بـ [`NextM.on`](/docs/core-client-functions#on). هذي تخص هذا اللاعب فقط. القيم
مو نفس قيم [أحداث السيرفر](/docs/core-server-events) اللي لها نفس الاسم.

| | |
|---|---|
| الدخول والخروج | [`playerLoaded`](#playerloaded)، [`playerUnloaded`](#playerunloaded) |
| التغييرات | [`playerUpdated`](#playerupdated)، [`jobChanged`](#jobchanged)، [`gangChanged`](#gangchanged)، [`moneyChanged`](#moneychanged) |

### playerLoaded

```luau
NextM.on("playerLoaded", fn: (data: PlayerData) -> ())
```

الشخصية صارت موجودة، و`NextM.shared` صار معبّى.

**القيم**

- `data`: `table`. نفس `NextM.player`

**مثال:**

```lua
NextM.on("playerLoaded", function(data)
	NextM.notify("Welcome, " .. data.firstname .. ".")
end)
```

### playerUnloaded

```luau
NextM.on("playerUnloaded", fn: (data: PlayerData) -> ())
```

رجع لقائمة الشخصيات. `NextM.player` يكون `nil` من قبل.

**القيم**

- `data`: `table`. اللي كان

**مثال:**

```lua
NextM.on("playerUnloaded", function(data)
	map.marks(nil)
end)
```

### playerUpdated

```luau
NextM.on("playerUpdated", fn: (key: string, value: any, old: any) -> ())
```

تغيّر حقل واحد.

**القيم**

- `key`: `string`. `job` أو `gang` أو `group` أو `money` أو `metadata` أو `items`
- `value`: `any`. الحقل الجديد كامل
- `old`: `any`. اللي كان

**مثال:**

```lua
NextM.on("playerUpdated", function(key, value)
	if key == "metadata" and value.cuffed then
		NextM.notify("You are in handcuffs.")
	end
end)
```

### jobChanged

```luau
NextM.on("jobChanged", fn: (new: Job, old: Job) -> ())
```

وظيفة جديدة، أو رتبة جديدة، أو دخول وخروج من الدوام.

**القيم**

- `new`: `table`. الوظيفة الحين
- `old`: `table`. الوظيفة قبل

**مثال:**

```lua
NextM.on("jobChanged", function(new, old)
	if new.onDuty ~= old.onDuty then
		NextM.notify(new.onDuty and "On duty" or "Off duty")
	end
end)
```

### gangChanged

```luau
NextM.on("gangChanged", fn: (new: Gang, old: Gang) -> ())
```

عصابة جديدة، أو رتبة جديدة فيها.

**القيم**

- `new`: `table`. العصابة الحين
- `old`: `table`. العصابة قبل

**مثال:**

```lua
NextM.on("gangChanged", function(new)
	NextM.notify("You are with: " .. new.label)
end)
```

### moneyChanged

```luau
NextM.on("moneyChanged", fn: (new: Accounts, old: Accounts) -> ())
```

دخلت فلوس أو طلعت.

**القيم**

- `new`: `table`. الحسابات الثلاثة الحين: `{cash, bank, dirty}`
- `old`: `table`. الثلاثة قبل

**مثال:**

```lua
NextM.on("moneyChanged", function(new, old)
	if new.cash > old.cash then
		NextM.notify("+" .. NextM.money(new.cash - old.cash))
	end
end)
```
