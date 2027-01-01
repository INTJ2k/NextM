# nextm_society

جانب المدير في الشركة: فلوسها، وموظفينها، والتوظيف. لكل من رتبته فيها `isBoss = true` في
[`config/jobs.luau`](/docs/core-config-jobs).

- يشوف حساب الشركة، ويودع فيه، ويسحب منه (الوظائف اللي فيها `society = true`).
- يعرض الموظفين، المتصلين وغير المتصلين. ويغير رتبة، أو يفصل أحد.
- يعرض وظيفة على شخص واقف قريب. ينسأل، ويقدر يرفض.

المدير ما يتصرف إلا في اللي رتبتهم **أقل** من رتبته، وما يعطي إلا رتب أقل من رتبته. عشان تعين
مدير ثاني، استخدم [`/setjob`](/docs/core-commands#setjob).

## الأوامر

### /company

```text
/company
```

يفتح القائمة من أي مكان.

**لمين:** المدراء

## الأماكن

| النوع | وش يسوي اللاعب فيه |
|---|---|
| `office` | المدير يفتح القائمة |

| الإعداد | وش يسوي |
|---|---|
| `job` | مكتب مين. بدونه، أي مدير يقدر يستخدمه لشركته |

```text
/place add office police Police office
/place set 5 job police
```

تفاصيل أكثر عن إضافة الأماكن: [الأماكن](/docs/core-places).

## الإعدادات

`resources/nextm_society/config.luau`. بعد أي تعديل: `restart nextm_society`.

| الإعداد | النوع | الافتراضي | وش يسوي |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: لغة `nextm_core`. أو لغة من `Config.text` |
| `command` | string | `"company"` | اسم الأمر. `nil`: من المكتب بس |
| `reach` | number | `5` | بالأمتار. المدير اللي يبعد أكثر عن المكتب تنتهي عمليته |
| `hireDistance` | number | `5` | بالأمتار: قد إيش لازم يكون الشخص قريب عشان يوصله عرض وظيفة |
| `accounts` | list | `{ "bank", "cash" }` | حسابات المدير الخاصة اللي تروح لها الفلوس وتطلع منها |
| `jobless` | table | `unemployed`, grade 0 | وش يصير المفصول |
| `hireGrade` | number | `0` | الرتبة اللي يبدأ منها الموظف الجديد |
| `pause` | number | `1` | الثواني بين عمليتين |
| `offerPause` | number | `10` | الثواني بين عرضين وظيفيين |
| `Config.text` | table | | كل النصوص اللي يقرؤها اللاعبين، حسب اللغة |

## للسكربتات

حساب الشركة هو [حساب مشترك](/docs/core-server-functions#shared-accounts) باسم
الوظيفة:

```lua
NextM.registerUsableItem("repairkit", function(player)
	if player:hasJob("mechanic") and player:removeItem("repairkit", 1) then
		NextM.society.add("mechanic", 120, "Repair by " .. player.fullname)
	end
end)
```
