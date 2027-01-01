# السيارات

NextM يحتفظ بأوراق كل سيارة يملكها أحد: لمن هي، ولوحتها، وينها. سيارات اللعبة نفسها،
حقت الشارع، ما لها أوراق.

[`nextm_garage`](/docs/nextm_garage) و[`nextm_shops`](/docs/nextm_shops) مبنيين على هالصفحة. ما
تحتاجها إلا إذا تبي تكتب شي خاص فيك.

## كيف تشتغل

السيارة تكون في وحدة من ثلاث حالات:

| `state` | |
|---|---|
| `stored` | في كراج، تحت اسم الكراج |
| `out` | في العالم |
| `impound` | في الحجز، مع رسوم |

- سيارة وحدة في الوقت لكل شخص. لما يطلع وحدة ثانية، اللي قبلها ترجع لكراجها
  من نفسها، إذا كانت فاضية.
- اللي طلع السيارة هو المسؤول عنها. لما يطلع من السيرفر، تروح وين ما يقول
  [`vehicles.onLeave`](/docs/core-config-main#vehicles)، أول ما ما يبقى فيها أحد.
- بعد إعادة تشغيل السيرفر أو `nextm_core`، ما تكون أي سيارة طالعة.
- اللعبة ما تسحب السيارة من تحت أحد أبداً. اللي تنشال وفيها ناس تبقى، لهم هم بس، لين
  ينزلون. عشان كذا NextM ينزلهم جنبها أول.
- اللوحات في الأوراق بس. اللعبة ما تعرضها على السيارة.

## الأوراق

وش ترجعه هالدوال: `{id, plate, citizenid, model, label, garage, state, fee, note, odometer, object, position}`.

| الحقل | النوع | المعنى |
|---|---|---|
| `id` | number | رقمها، للدوال اللي تحت |
| `plate` | string | لوحتها |
| `citizenid` | string | مالكها |
| `model` | string | hash الموديل، بالـ hex |
| `label` | string | اسمها |
| `garage` | string | اسم الكراج اللي تنتظر فيه، أو آخر واحد انتظرت فيه |
| `state` | string | شوف فوق |
| `fee` | number | كم يطلب الحجز |
| `note` | string | ليش هي في الحجز |
| `odometer` | number | كم قطعت، بالمتر، حسب ما شاف السيرفر سواقينها |
| `object` | number | وهي طالعة: رقمها في العالم المشترك |
| `position` | `{x, y, z}` | وهي طالعة: آخر مكان كان أحد قاعد فيها |

سيارات اللاعب، والجديدة: [`player:getVehicles`](/docs/core-server-player#getvehicles)،
[`player:giveVehicle`](/docs/core-server-player#givevehicle)، [`player:buyVehicle`](/docs/core-server-player#buyvehicle).

## الدوال

### vehicles.get

```luau
NextM.vehicles.get(id: number): (Vehicle?, string?)
```

تنتظر. أوراق سيارة.

**القيم**

- `id`: `number`. رقمها

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_found`

**مثال**

```lua
NextM.registerCommand("vehicle", {
	permission = "command.vehicle",
	args = { { name = "number", type = "int", min = 1 } },
}, function(ctx, args)
	local vehicle = NextM.vehicles.get(args.number)
	ctx.reply(vehicle and vehicle.label .. ": " .. vehicle.state or "No such vehicle.")
end)
```

### vehicles.byPlate

```luau
NextM.vehicles.byPlate(plate: string): (Vehicle?, string?)
```

تنتظر. أوراق لوحة.

**القيم**

- `plate`: `string`. الحروف الكبيرة والصغيرة ما تفرق

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_found`

**مثال**

```lua
NextM.registerCommand("whose", {
	permission = "command.whose",
	args = { { name = "plate", type = "text" } },
}, function(ctx, args)
	local vehicle = NextM.vehicles.byPlate(args.plate)
	local owner = vehicle and NextM.getCharacter(vehicle.citizenid)
	ctx.reply(owner and owner.fullname or "Nobody's.")
end)
```

### vehicles.takeOut

```luau
NextM.vehicles.takeOut(player: Player, id: number, options: TakeOutOptions?): (Vehicle?, string?)
```

تنتظر. تطلع سيارة مخزنة قريب من لاعب.

ما تتأكد إن السيارة له: هذا شغلك.

**القيم**

- `player`: `Player`. مين يستلمها
- `id`: `number`. رقمها
- `options`: `table?`. `at`: نقطة `{x, y, z}` في حدود 150 متر من اللاعب. بدونها تظهر السيارة
  قدامه. `heading`: مع `at`، اتجاهها بالدرجات (0 شمال، 90 غرب). أو `spots`: قائمة
  `{at, heading}`، ينستخدم أول مكان فاضي منها؛ و`no_space` إذا ما فيه ولا واحد. المكان فاضي إذا ما أحد واقف
  فيه ولا فيه سيارة يعرف الأساس إنها متروكة هناك

**يرجع**

- الأوراق، مع `object`، أو `nil` وسبب

**الأسباب:** `already_out`, `impounded`, `too_many_out`, `no_space`, `not_found`, `offline`

`too_many_out`: فيه أحد قاعد في السيارة اللي طلعها هاللاعب قبل. الفاضية ترجع من نفسها.

**مثال**

```lua
NextM.registerCommand("mycar", { playersOnly = true }, function(ctx)
	local mine = ctx.player:getVehicles()
	if not mine or not mine[1] then
		return ctx.reply("You have no vehicle.")
	end
	local car, reason = NextM.vehicles.takeOut(ctx.player, mine[1].id)
	ctx.reply(car and car.label .. " is here." or "No: " .. reason)
end)
```

### vehicles.store

```luau
NextM.vehicles.store(player: Player, garage: string, id: number?): (Vehicle?, string?)
```

تنتظر. تخزن سيارة. ما تتأكد إن السيارة له.

- **وهو سايق**: كل اللي فيها ينزلون جنبها، وتروح على طول.
  وينطلق [`vehicleStored`](/docs/core-server-events#vehiclestored).
- **وهو على رجوله**، مع رقمها: سيارة فاضية في حدود 30 متر تروح على طول.

**القيم**

- `player`: `Player`. اللي سايق، أو اللي جنبها
- `garage`: `string`. اسم الكراج
- `id`: `number?`. بس هالسيارة. مطلوب وأنت على رجولك. وعطه بعد إذا كنت شفت السيارة قبل: ممكن
  يكون غير سيارته من وقتها

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_in_vehicle`, `not_owned`, `not_driver`, `occupied`, `too_far`

`not_owned`: هالسيارة ما لها أوراق، أو مو اللي عطيت رقمها.

**مثال**

```lua
NextM.registerPlaceType("carpark", { label = "Car park", prompt = "Leave your car" }, function(player, place)
	local car, reason = NextM.vehicles.store(player, place.name)
	player:notify(car and car.label .. " is being parked." or "No: " .. reason)
end)

NextM.on("vehicleStored", function(player, vehicle)
	player:notify(vehicle.label .. " is parked.")
end)
```

### vehicles.recall

```luau
NextM.vehicles.recall(id: number, garage: string?): (Vehicle?, string?)
```

تنتظر. ترجع سيارة طالعة، وين ما كانت. واللي فيها تنزله اللعبة.

**القيم**

- `id`: `number`. رقمها
- `garage`: `string?`. الكراج اللي تروح له. بدونه، آخر واحد

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_out`, `not_found`

**مثال**

```lua
NextM.registerCommand("towall", { permission = "command.towall" }, function(ctx)
	for _, player in NextM.getPlayers() do
		for _, vehicle in player:getVehicles() or {} do
			if vehicle.state == "out" then
				NextM.vehicles.recall(vehicle.id)
			end
		end
	end
end)
```

### لكراج ثاني

السيارة المخزنة تنتقل من كراج لكراج باسم من أسماء الأساس نفسه. ويطلب المالك بعد، عشان ما تنتقل سيارة
أحد ثاني. تنتظر.

```lua
NextM.registerCommand("movecar", {
	playersOnly = true,
	args = { { name = "number", type = "int", min = 1 }, { name = "garage", type = "text" } },
}, function(ctx, args)
	local car, reason = NextM.call("vehicle.move", args.number, args.garage, ctx.player.citizenid)
	ctx.reply(car and car.label .. " is at " .. car.garage or "No: " .. reason)
end)
```

**الأسباب:** `not_found`, `not_owned`, `not_stored`

### vehicles.impound

```luau
NextM.vehicles.impound(id: number, fee: number?, reason: string?): (Vehicle?, string?)
```

تنتظر. للحجز، سواء كانت طالعة أو مخزنة.

**القيم**

- `id`: `number`. رقمها
- `fee`: `number?`. كم يكلف ترجيعها. بدونه، `vehicles.impoundFee`
- `reason`: `string?`. يظهر للمالك

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_found`

**مثال**

```lua
NextM.on("vehicleLeft", function(player, vehicle)
	if player:isNear({ x = 0, y = 0, z = 10 }, 15) then
		NextM.vehicles.impound(vehicle.id, 200, "Parked in front of the fire station")
	end
end)
```

### vehicles.release

```luau
NextM.vehicles.release(id: number, garage: string?): (Vehicle?, string?)
```

تنتظر. تطلعها من الحجز وتخزنها في كراج. ما تاخذ فلوس: حصّل أول.

**القيم**

- `id`: `number`. رقمها
- `garage`: `string?`. الكراج اللي تروح له. بدونه، آخر واحد

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_impounded`, `not_found`

**مثال**

```lua
NextM.registerCommand("forgive", {
	permission = "command.forgive",
	args = { { name = "number", type = "int", min = 1 } },
}, function(ctx, args)
	local car, reason = NextM.vehicles.release(args.number)
	ctx.reply(car and "It waits at " .. car.garage or "No: " .. reason)
end)
```

### vehicles.transfer

```luau
NextM.vehicles.transfer(id: number, to: Player | string): (Vehicle?, string?)
```

تنتظر. تعطيها لشخصية ثانية.

**القيم**

- `id`: `number`. رقمها
- `to`: `Player or string`. كائن لاعب، أو معرّف

**يرجع**

- الأوراق، أو `nil` وسبب

**الأسباب:** `not_found`

**مثال**

```lua
NextM.registerCommand("givecar", {
	playersOnly = true,
	args = { { name = "player", type = "player" }, { name = "plate", type = "text" } },
}, function(ctx, args)
	local car = NextM.vehicles.byPlate(args.plate)
	if not car or car.citizenid ~= ctx.player.citizenid then
		return ctx.reply("That isn't yours.")
	end
	NextM.vehicles.transfer(car.id, args.player)
end)
```

### vehicles.delete

```luau
NextM.vehicles.delete(id: number): (true?, string?)
```

تنتظر. تروح للأبد، ومن العالم بعد، مع اللي في [شنطتها ودرجها](/docs/core-inventory#trunks-and-gloveboxes).

**القيم**

- `id`: `number`. رقمها

**يرجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_found`

**مثال**

```lua
NextM.registerCommand("scrapcar", {
	permission = "command.deletevehicle",
	args = { { name = "number", type = "int", min = 1 } },
}, function(ctx, args)
	ctx.reply(NextM.vehicles.delete(args.number) and "Crushed." or "No such vehicle.")
end)
```
