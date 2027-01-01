# أسباب الرفض

لما ينرفض نداء، يرجع `nil` وكلمة من هذي. ما تغير شي، إلا يمكن مع
`timeout`. استخدمها عشان تختار وش تقول للاعب؛ مو المقصود تنعرض له مثل ما هي.

```lua
local WORDS = {
	not_enough_money = "You can't afford that.",
	too_heavy = "That is too heavy.",
	no_room = "Your pockets are full.",
}

NextM.registerCommand("buyrope", { playersOnly = true }, function(ctx)
	local ok, reason = ctx.player:buy({ { name = "rope", count = 1, price = 35 } }, "cash", "Rope")
	if not ok then
		ctx.player:notify(WORDS[reason] or "That didn't work.", "error")
	end
end)
```

## أي نداء

| السبب | المعنى |
|---|---|
| `timeout` | ما فيه رد خلال 10 ثواني. يمكن الأساس واقف أو بطيء. **ويمكن إنه سوّى كل شي رغم كذا**: تأكد قبل ما تعيد أو تتراجع عن أي شي |
| `not_ready` | الأساس لسه يشتغل، أو ما قدر يفتح قاعدة بياناته |
| `database` | قاعدة البيانات ما تنقرأ أو تنكتب حالياً. والكونسول يقول ليش |
| `failed` | خطأ داخل الأساس. التفاصيل في الكونسول: بلّغ عنه |
| `unknown_method` | `NextM.call` باسم ما عند الأساس. غالباً SDK أحدث من الأساس |

## الأشخاص

| السبب | المعنى |
|---|---|
| `not_found` | ما فيه شخصية كذا. وتنستخدم بعد لسيارة أو مكان مو موجود |
| `not_allowed` | بس resource ثاني يقدر يطلبه |
| `offline` | مو متصل، أو ما اختار شخصية، والنداء يحتاجه هنا. وكذلك لجيوب واحد مو موجود |
| `is_down` | طايح. `player:heal` ما ترجع الناس؛ `player:revive` ترجعهم |
| `same_person` | تحويل لنفسه، أو فتح جيوبه كمخزن |

## الفلوس

| السبب | المعنى |
|---|---|
| `invalid_amount` | مو رقم صحيح، أو أقل من 1 (0 في `setMoney`)، أو فوق `money.max`. وكذلك عدد أغراض غلط، أو سلة فاضية |
| `unknown_account` | مو `cash` ولا `bank` ولا `dirty`. وكذلك `player:moveMoney` بنفس الحساب مرتين |
| `not_enough_money` | الحساب ما فيه هالقد |
| `account_full` | الحساب بيتجاوز `money.max` |
| `unknown_society` | اسم الحساب المشترك فيه شي غير الحروف والأرقام و`-` و`_`، أو طويل مرة |

## الوظيفة والعصابة ورتبة الطاقم

| السبب | المعنى |
|---|---|
| `unknown_job` | ما فيه وظيفة بهالاسم |
| `no_duty` | `setDuty(false)` في وظيفة فيها [`duty = false`](/docs/core-config-jobs#settings): دايم في الدوام |
| `unknown_gang` | ما فيه عصابة بهالاسم |
| `unknown_grade` | الوظيفة أو العصابة ما فيها رتبة كذا |
| `unknown_group` | ما فيه مجموعة طاقم بهالاسم |

## الأغراض

| السبب | المعنى |
|---|---|
| `one_bag` | معه [شنطة](/docs/core-inventory#bags) من قبل |
| `bag_in_bag` | الشنطة ما تدخل في شنطة |
| `bag_not_empty` | الشنطة اللي فيها أشياء ما تنتلف |
| `unknown_item` | ما فيه غرض بهالاسم |
| `not_enough_items` | ما عنده هالعدد، أو هالخانة ما فيها |
| `too_heavy` | بيتجاوز حد الوزن |
| `no_room` | ما فيه خانة فاضية |
| `too_many_drops` | عنده أكوام على الأرض بقد المسموح للشخصية |
| `place_here` | ما ينفع ترمي شي على مكان يستخدمه الناس |
| `too_far` | جيوب أحد، من أبعد من 8 متر |
| `invalid_metadata` | بيانات غرض، أو قيمة في `setMeta`، كبيرة مرة، أو عميقة مرة، أو فيها شي ما ينحفظ |

## السيارات

| السبب | المعنى |
|---|---|
| `unknown_model` | لا اسم من `config/vehicles.luau` ولا hash بالـ hex (من 1 إلى 16 خانة) |
| `invalid_plate` | اللوحة من 2 إلى 8 حروف أو أرقام أو مسافات |
| `plate_taken` | سيارة ثانية عندها هاللوحة |
| `already_out` | هي طالعة أصلاً |
| `impounded` | في الحجز: فكها أول |
| `not_impounded` | مو في الحجز |
| `not_out` | مو طالعة |
| `not_stored` | مو في كراج. لـ [نقلها لكراج ثاني](/docs/core-vehicles#to-another-garage) |
| `invalid_radius` | radius المكان رقم من 0.5 إلى 50 |
| `unknown_ped` | لا `none`، ولا اسم من [`config/peds.luau`](/docs/core-config-peds)، ولا hash بالـ hex |
| `too_many_out` | فيه أحد قاعد في السيارة اللي طلعها هاللاعب قبل. وحدة في الوقت لكل شخص |
| `no_space` | سيرفر اللعبة رفض يسوي السيارة: بعيدة مرة عن اللاعب، أو الموقع لسه ما انعرف، أو مجسمات كثيرة للاعب واحد |
| `not_in_vehicle` | اللاعب مو في سيارة |
| `not_owned` | هالسيارة ما لها أوراق، أو مو اللي انطلبت |
| `not_driver` | هو راكب مو سايق |
| `occupied` | فيه أحد قاعد في السيارة |
| `no_car` | `/dv` ما لقى سيارة يشيلها |
| `too_far` | السيارة أبعد من 30 متر |

## الأماكن

| السبب | المعنى |
|---|---|
| `invalid_place` | مكان بدون نوع أو اسم أو `x`, `y`, `z` صحيحة. وكذلك موقع غلط في `teleport` و`revive` |
| `name_taken` | هالنوع فيه مكان بنفس الاسم |
| `in_config` | هالمكان جاي من `config/places.luau`: غيره هناك |
| `unknown_pose` | [`NextM.placePose`](/docs/core-places#placepose) تاخذ `"hands_up"` أو `"cower"` أو `"stand"` أو nil |

## الأسلحة

هذي يقولها الأساس بنفسه للاعب، لما يستخدم غرض سلاح أو طلقات أو درع.

| السبب | المعنى |
|---|---|
| `weapon_later` | سلاح ما تقدر هالنسخة من المنصة تحطه في اليد: شوف [الأسلحة](/docs/core-config-guns) |
| `other_gun` | السلاح اللي هالطلقات له مو في اليد |
| `gun_full` | السلاح ما ياخذ طلقات أكثر |
| `unknown_weapon` | الغرض يسمي سلاح مو في `config/weapons.luau` |
| `weapons_off` | الـ resource `weapons` في المنصة مو شغال |
| `not_in_car` | السلاح ينمسك وأنت على رجولك |
| `armour_on` | [الدرع](/docs/core-inventory#the-vest) اللي عليه لسه بنفس القوة |

## Callbacks

[`NextM.callback`](/docs/core-client-functions#callback)، في لعبة اللاعب، لها قائمة قصيرة خاصة:
`unknown callback`, `not loaded`, `failed` و`timeout` (15 ثانية).

## وقت التسجيل

`NextM.registerItem` وأخواتها ما ترجع شي. وإذا فيه غلط، يطلع في كونسول السيرفر
سطر يبدأ بـ `error:`، مثل
`error: registry.item my item: an item needs a plain name and a label`.
