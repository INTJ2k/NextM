# البيانات المشتركة

`NextM.shared` هو اللي موجود على السيرفر: الوظائف والعصابات والأغراض ورتب الطاقم وشوية إعدادات. وهو موجود
في الجهتين. اقرأه ولا تغيّره: تغييراتك بتبقى في نسختك.

على السيرفر يكون فاضي لين حدث [`ready`](/docs/core-server-events#ready). وفي لعبة اللاعب
يوصل مع الشخصية ([`playerLoaded`](/docs/core-client-events#playerloaded)). ويتحدث باللي
تضيفه الموارد الأخرى بعدين.

```lua
NextM.on("ready", function()
	for name, job in NextM.shared.jobs do
		print(name, job.label, #job.grades)
	end
end)
```

لعبة كل لاعب تستلم كل هذا، بما فيه الرواتب ورتب الطاقم.

## NextM.shared.jobs

حسب الاسم: `{name, label, type, society, defaultDuty, offDutyPay, grades}`. `grades` قائمة من
`{level, name, label, salary, isBoss}`. الرتب تُعد من 0 والقوائم من 1: الرتبة 0 هي `grades[1]`.

## NextM.shared.gangs

حسب الاسم: `{name, label, grades}`، والرتب مثل اللي فوق، بدون راتب.

## NextM.shared.items

حسب الاسم: `{name, label, weight, description, stack, holds, usable, weapon}`. و`holds` موجود [للشنطة](/docs/core-inventory#bags).

```lua
local function label_of(name)
	local item = NextM.shared.items[name]
	return item and item.label or name
end
```

## NextM.shared.groups

رتب الطاقم حسب الاسم: `{name, label, level, permissions}`. `level` يُعد من 1، وهو الأدنى.

## NextM.shared.config

| الحقل | وش هو |
|---|---|
| `currency` | الرمز اللي قبل المبالغ |
| `locale` | لغة الأساس، مثل `"en"` |
| `accounts` | `{"cash", "bank", "dirty"}` |
| `keys` | [مفاتيح](/docs/core-config-main#keys) السيرفر، بنفس الأسماء، مثل `keys.interact` |
| `theme` | [ثيم](/docs/core-config-main#theme) المالك، عشان تتبعه صفحتك |
| `interaction` | `"native"` أو `"menus"`: [وش يعرض الإجراءات](/docs/core-interaction)، من إعداد المالك `Config.interaction` |
| `markers` | علامات المالك على الأرض عند الأماكن، `{enabled, distance, kind, colour, scale}`، عشان علاماتك تطلع بنفس الشكل |

## حقول NextM الأخرى

| الحقل | وش هو |
|---|---|
| `NextM.version` | إصدار SDK، وهو `"1.1.2"` |
| `NextM.resource` | اسم موردك |
| `NextM.isReady` | السيرفر: `true` بعد ما يرد الأساس. اللعبة: `true` بعد ما تتحمل شخصية |
