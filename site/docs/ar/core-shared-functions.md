# الدوال المشتركة

أدوات صغيرة تشتغل بنفس الطريقة على السيرفر وفي لعبة اللاعب.

## الانتظار

[طريقة عمل الانتظار](/docs/scripting#waiting) مشروحة في الدليل.

### thread

```luau
NextM.thread(fn: (...) -> (), ...: any)
```

تشغّل دالة بحيث تقدر تنتظر. أي شي ما يستدعيه NextM يحتاجها: مؤقت، أو حدث أو
أمر من المنصة، أو أعلى ملفك. وأي خطأ داخلها ينكتب في الكونسول.

**القيم**

- `fn`: `function`. اللي تبي تشغله
- `...`: `any`. قيمها

**مثال:**

```lua
set_interval(60000, function()
	NextM.thread(function()
		NextM.wait(500)
		print("half a second later")
	end)
end)
```

### wait

```luau
NextM.wait(ms: number)
```

تنتظر مدة. داخل thread فقط.

**القيم**

- `ms`: `number`. بأجزاء من الألف من الثانية

**مثال:**

```lua
NextM.on("playerLoaded", function(player)
	NextM.wait(5000)
	print("five seconds later")
end)
```

### await

```luau
NextM.await(start: (resolve: (...any) -> ()) -> ()): ...any
```

تحوّل دالة ترد عن طريق callback إلى دالة تنتظر.

**القيم**

- `start`: `function`. تبدأ الشغل، وتستدعي `resolve(...)` لما يخلص

**ترجع**

- اللي انعطى لـ `resolve`

**مثال:**

```lua
-- The platform's database, without callbacks. (Its own `db.all.await` doesn't work inside NextM's threads.)
local function db_all(sql, values)
	return NextM.await(function(resolve)
		db.all(sql, values, resolve)
	end)
end
```

## اللغة

### language

```luau
NextM.language(own: string?): string
```

لغة السيرفر، مثل `"en"` أو `"fr"`. على السيرفر تكون معروفة بعد ما يرد الأساس: وقبل
هذا تكون `"en"`.

**القيم**

- `own`: `string?`. اللغة اللي تطلبها إعداداتك، إذا حددت وحدة: هي اللي تغلب

**مثال:**

```lua
local words = { en = { hi = "Hello" }, fr = { hi = "Bonjour" } }

NextM.registerPlaceType("greeter", {
	-- A function: asked once the language is known.
	prompt = function()
		return (words[NextM.language()] or words.en).hi
	end,
}, function(player)
	player:notify((words[NextM.language()] or words.en).hi)
end)
```

## الأرقام والنصوص

### int

```luau
NextM.int(value: any, min: number?, max: number?): number?
```

عدد صحيح داخل حدود. لأي شي كتبه اللاعب أو أرسله.

**القيم**

- `value`: `any`. رقم، أو نص فيه رقم
- `min`: `number?`. أصغر قيمة مسموحة
- `max`: `number?`. أكبر قيمة مسموحة

**ترجع**

- الرقم، أو `nil` إذا مو عدد صحيح داخل الحدود

**مثال:**

```lua
print(NextM.int("12", 1, 20), NextM.int("1.5"), NextM.int(99, 1, 20)) -- 12  nil  nil
```

### money

```luau
NextM.money(n: number): string
```

المبلغ بالشكل اللي يقرأه الناس، مع عملة السيرفر.

**القيم**

- `n`: `number`. المبلغ

**ترجع**

- مثل `"$1,234,567"`

**مثال:**

```lua
print(NextM.money(1234567))
```

### comma

```luau
NextM.comma(n: number): string
```

رقم بفواصل.

**القيم**

- `n`: `number`. الرقم. الكسور العشرية تنقص

**ترجع**

- مثل `"1,234,567"`

**مثال:**

```lua
print(NextM.comma(1234567))
```

### trim

```luau
NextM.trim(text: string): string
```

النص بدون المسافات من الطرفين.

**القيم**

- `text`: `string`. النص

**ترجع**

- النص

**مثال:**

```lua
print("[" .. NextM.trim("  hello ") .. "]") -- [hello]
```

## الأماكن والمسافة

### distance

```luau
NextM.distance(a: Point?, b: Point?): number
```

المسافة بالأمتار بين نقطتين.

**القيم**

- `a`: `point`. `{x, y, z}`. المكان (place) ينفع
- `b`: `point`. نفس الشي

**ترجع**

- المسافة. ما لا نهاية (`math.huge`) إذا وحدة منها ناقصة

**مثال:**

```lua
print(NextM.distance({ x = 0, y = 0, z = 0 }, { x = 3, y = 4, z = 0 })) -- 5
```
