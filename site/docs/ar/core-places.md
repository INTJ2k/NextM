# الأماكن

المكان نقطة على الخريطة يضغط عندها اللاعب زر: بنك، كراج، محل. تحطها من داخل اللعبة، في المكان اللي أنت واقف فيه،
فما يحتاج أحد يعرف إحداثيات. اللاعبين اللي يقدرون يستخدمون المكان يشوفونه على خريطتهم،
ويشوفون وش يسوي الزر إذا قربوا منه.

أصحاب السيرفرات: ابدؤوا من هنا. كتّاب السكربتات: الدوال [تحت](#for-scripts).

## القائمة

اكتب `/place` لحاله في اللعبة. تطلع لك قائمة باللي في سيرفرك، بالشكل اللي يعرفه اللاعبين:

- **What's missing** (الناقص)، في الأعلى: كل نقطة لسه ناقصة، في كل مكان. اختر وحدة عشان تحطها وين ما أنت واقف.
- **كل وظيفة** من [`config/jobs.luau`](/docs/core-config-jobs) تحتاج نقاط، مثل `Police  2/3`: النقاط
  الموجودة ثم النقاط المطلوبة. علامة صح إذا ما فيه نقص، وإلا علامة تحذير وأسماء الناقص.
- **كل خدمة**: البنوك، الكراجات والسيارات، الوقود، المحلات، الملابس، المستشفى، السجن، مدرسة القيادة، صيد السمك،
  التوصيل، الكازينو، مركز الوظائف، وظائف المزارع، البيوت.

وداخلها سطر لكل نوع نقطة، مع اللي يسويه اللاعب عندها. كل سطر يقول كم واحد موجود وكم يبعد
أقرب واحد، أو **MISSING** (ناقص). بعضها لازم: واحد على الأقل. وبعضها على كيفك (أجهزة الصرافة، محطات الوقود،
أماكن الصيد، آلات السلوتس): تعرض عددها بدون أي تحذير.

في الوظيفة، الأسطر هي اللي تحتاجها الوظيفة، مربوطة فيها من الأساس: **Duty** (دخول الدوام والخروج منه)، **Armoury** (عتادها،
إذا كان عند [`nextm_jobs`](/docs/nextm_jobs) قائمة لها)، **Company office** (مكتب الشركة)، **Service vehicles** (سيارات الخدمة، إذا
كان عند `nextm_jobs` أسطول لها) ومكان ظهورها. وكيل السيارات عنده **صالة العرض** (`dealership`، فيها يشتري اللاعبين
السيارات؛ واللي يشترونه ينحفظ في كراج، الكراج اللي يحدده الإعداد `garage` فيها أو أقرب كراج). وكمان فيها **Garage** خاص فيها للسيارات اللي يملكها الناس،
بقد ما تبي.

اختر سطر:

- **Put one here** يحط وحدة وين ما أنت واقف، ووجهها لنفس اتجاهك. في الوظيفة تكون تابعة لها تلقائياً بدون أي سؤال.
  أول خانة **Name on the map**: اللي يقرؤه اللاعب على الخريطة وجنب الزر، مثل `Job Center`. تبدأ
  باسم النوع نفسه؛ 32 حرف بحد أقصى. النموذج يجيك معبّى: هذا الاسم، والاسم القصير، وإعدادات النوع (`stock` للمحل، و`step` التالي
  لاختبار القيادة)، وأيقونة الخريطة وعلامة الأرض.
- تحتها الأماكن الموجودة، الأقرب أول: انتقل له، **Duplicate here**، **Name on the map**، غيّر الإعدادات، مكان وقوف
  الشخص، أيقونة الخريطة، علامة الأرض، انقله، احذفه.

**Duplicate here** يحط نسخة وين ما أنت واقف، ووجهها لنفس اتجاهك: نفس النوع والاسم على الخريطة والإعدادات (الوظيفة،
الأيقونة، العلامة، مين واقف هناك، البضاعة...). اسمها القصير هو الرقم الفاضي التالي، مثل **Put one here**؛ ونقطة
اختبار القيادة تاخذ `step` التالي؛ واللي واقف جنب النقطة يوقف جنب النسخة بنفس الطريقة. القائمة
تبقى مفتوحة: امش للمضخة أو جهاز الصرافة اللي بعده واختره مرة ثانية. النوع اللي يجر وراه نوع ثاني (كراج، ثم مكان ظهور
سياراته) يطلب منك الثاني بعد كل نسخة.

بعض النقاط تجي أزواج، والقائمة تمشي معك فيها: بعد الكراج أو الحجز، مكان ظهور السيارات؛ بعد السجن، مخرجه؛ بعد مدرسة القيادة، مكان
انتظار سيارات الاختبار، ثم كل نقطة من الطريق وحدة ورا الثانية لين تختار **Later**. امش للمكان، وجّه نفسك للاتجاه، واختر
**Here**.

**Map icon** (أيقونة الخريطة): حسب النوع، أو none (المكان ما يطلع على الخريطة)، أو وحدة تكتبها: اسم مثل `blip_marker_star`، أو
كود مثل `0x6BFA7A8B`. تلقاها في [صفحة علامات الخريطة](/docs/core-blips): اضغط على وحدة عشان تنسخ اسمها. أي شي ثاني ينرفض،
ويبقى المكان على أيقونته. بعدها [لونها](/docs/core-blips#colours). وفي نموذج **Put one here** نفس الخانة:
فاضية لأيقونة النوع، أو `none`، أو اسم أو كود.

**Who sees its map icon** (مين يشوف الأيقونة): كالعادة (الكل، أو أصحاب وظيفته فقط إذا كان له `job`)، أو الكل، أو هذي الوظيفة فقط، أو ما أحد
إلا الطاقم. استخدام المكان يبقى حسب `job`: صالة عرض شركة ممكن تظهر للكل، والمخزن العسكري يبقى
للشرطة.

**Someone standing there** (شخص واقف هناك): كالعادة (المحلات ومحلات الملابس والوكالات فيها شخص، والأماكن الثانية ما فيها أحد)، أو ما أحد، أو
شخص. **Their model** (شكله): اسم من [`config/peds.luau`](/docs/core-config-peds) أو hash؛ وإذا تركته فاضي ينختار واحد عشوائي
من [`people`](/docs/core-config-main#people) في الإعدادات، ويبقى نفسه دايم في ذاك المكان. الخيارين موجودين في نموذج
**Put one here** وفي **Change its settings**. **Where they stand** (وين يوقف)، سطر في قائمة كل مكان: على النقطة ووجهه
لاتجاهها، أو **Here, facing my way**: وين ما أنت واقف الحين، لين 30 متر من النقطة، مثلاً ورا الكاونتر. والمكان
اللي ما فيه أحد يجيه شخص عشوائي وقتها. يتحركون ويلفون مع المكان.

**Ground marker** (علامة الأرض): كالعادة، أو بدون، أو عمود، أو سهم، أو عمود وردي؛ ولونها؛ وحجمها small أو normal أو large.
[`markers`](/docs/core-config-main#markers) في الإعدادات تعطي العلامات المعتادة.
كل هذا ينحفظ في إعدادات المكان: يبقى بعد إعادة التشغيل، ويروح مع المكان.

**All places, nearest first** (كل الأماكن، الأقرب أول)، في الأسفل، تعرض كل الأماكن.

## تحط مكان بالأوامر

1. قف في المكان اللي تبيه.
2. اكتب `/place add <type> <name> [label]`. النوع واحد من الجدول تحت. الاسم على كيفك، من كلمة
   وحدة. والـ label هو اللي يقرؤه اللاعب على الخريطة؛ بدونه يصير اسم النوع.
3. الرد يعطيك رقم المكان، والإعدادات اللي ممكن تكون له.
4. غيّر أي إعداد بـ `/place set <number> <setting> <value>`.

```text
/place add shop harbour Harbour store
/place set 3 stock hardware
```

يشتغل على طول، للكل، ويبقى بعد إعادة التشغيل.

| | |
|---|---|
| `/place list [type]` | كل الأماكن مع أرقامها |
| `/place goto <number>` | ينقلك له |
| `/place set <number> <setting>` | بدون قيمة: يشيل الإعداد |
| `/place remove <number>` | يحذف المكان |
| `/place` | [القائمة](#the-menu)؛ ومن الكونسول، الأنواع الموجودة في هالسيرفر |

عشان تنقل مكان أو تغير اسمه، استخدم [القائمة](#the-menu). ما ينفع مكانين من نفس النوع يكون لهم نفس
الاسم.

## الأنواع

| النوع | من | وش يسوي اللاعب هناك |
|---|---|---|
| [`bank`](/docs/nextm_banking#places) | `nextm_banking` | يودع، يسحب، يحوّل، ويشوف حركات حسابه |
| [`atm`](/docs/nextm_banking#places) | `nextm_banking` | يودع ويسحب، لين حد معين |
| [`garage`](/docs/nextm_garage#places) | `nextm_garage` | يخزن سيارته أو يطلع وحدة |
| [`impound`](/docs/nextm_garage#places) | `nextm_garage` | يدفع عشان يرجع سيارته |
| [`vehiclespawn`](/docs/nextm_garage#places) | `nextm_garage` | ولا شي: يحدد وين تظهر السيارات |
| [`driving_school`](/docs/nextm_school#opening-a-school) | `nextm_school` | ينجح في الاختبار النظري، ثم اختبار القيادة |
| [`driving_check`](/docs/nextm_school#opening-a-school) | `nextm_school` | بدون زر: نقطة على طريق اختبار القيادة |
| [`driving_start`](/docs/nextm_school#opening-a-school) | `nextm_school` | بدون زر: وين تنتظر سيارات الاختبار |
| [`fuel`](/docs/nextm_fuel#pumps) | `nextm_fuel` | يعبي التانكي، ويشتري جركن |
| [`repair_shop`](/docs/nextm_repair#the-workshop) | `nextm_repair` | يصلّح سيارته، عند ميكانيكي إذا فيه واحد. والميكانيكيين يفتحون [ورقة الشغل](/docs/nextm_mechanic) هناك |
| [`shop`](/docs/nextm_shops#places) | `nextm_shops` | يشتري أغراض |
| [`clothing`](/docs/nextm_clothing) | `nextm_clothing` | يقيس الملابس ويشتريها |
| [`dealership`](/docs/nextm_shops#places) | `nextm_shops` | يشتري سيارات. وفي `/place` تلقاها تحت وكيل السيارات بعد |
| [`office`](/docs/nextm_society#places) | `nextm_society` | يدير شركته |
| [`duty`](/docs/nextm_jobs#places) | `nextm_jobs` | يدخل الدوام أو يطلع منه |
| [`armoury`](/docs/nextm_jobs#places) | `nextm_jobs` | ياخذ عتاد وظيفته |
| [`fleet`](/docs/nextm_jobs#service-vehicles) | `nextm_jobs` | ياخذ سيارة خدمة من وظيفته، أو يرجعها |
| [`jail`](/docs/nextm_jail#places) | `nextm_jail` | يقضي مدة السجن |
| [`jail_exit`](/docs/nextm_jail#places) | `nextm_jail` | ولا شي: يحدد وين يطلعون |
| [`fishing`](/docs/nextm_fishing#places) | `nextm_fishing` | يصيد سمك بسنارة |
| [`fish_market`](/docs/nextm_fishing#places) | `nextm_fishing` | يبيع السمك |
| [`grow_supplier`](/docs/nextm_grow#places) | `nextm_grow` | يشتري بذور ومراكن وموية وسماد وطاولات تجفيف |
| [`grow_buyer`](/docs/nextm_grow#places) | `nextm_grow` | يبيع الحشيش والكوك والميث والحبوب |
| [`lab_supplier`](/docs/nextm_grow#places) | `nextm_grow` | يشتري كيماويات وإضافات وطاولات شغل ومواقد وخلاطات |
| [`casino_cage`](/docs/nextm_casino#the-games) | `nextm_casino` | يشتري فيش ويصرفها |
| [`casino_roulette`](/docs/nextm_casino#roulette) | `nextm_casino` | يلعب روليت مع كل اللي على الطاولة |
| [`casino_blackjack`](/docs/nextm_casino#blackjack) | `nextm_casino` | يلعب بلاك جاك، خمس كراسي |
| [`casino_slots`](/docs/nextm_casino#slot-machines) | `nextm_casino` | يلعب على آلة سلوتس |
| [`casino_wheel`](/docs/nextm_casino#the-wheel-of-fortune) | `nextm_casino` | يدور عجلة الحظ، مرة في اليوم |
| [`delivery`](/docs/nextm_delivery#places) | `nextm_delivery` | ياخذ جولة طرود، أو يرجعها |
| [`farm`](/docs/nextm_farm#places) | `nextm_farm` | يبدأ شغلة مسوية بأمر `/farm`. و`/farm` يحط هالنقاط بنفسه |
| [`jobcenter`](/docs/nextm_jobcenter#places) | `nextm_jobcenter` | ياخذ وظيفة عامة، أو يقدم على شركة |
| [`robbery`](/docs/nextm_robbery#places) | `nextm_robbery` | ما يسوي شي بالزر: يسطو على الكاشير بسلاح |
| [`robbery_spot`](/docs/nextm_robbery#places) | `nextm_robbery` | بدون زر: كاشير أو صندوق عرض أو خزنة أو قبو، يشتغل عليه وقت السرقة |
| [`fence`](/docs/nextm_robbery#places) | `nextm_robbery` | يبيع غنايم السرقة (والفلوس المعلّمة بعد) مقابل فلوس وسخة |
| [`apartment`](/docs/nextm_apartments#places) | `nextm_apartments` | يطلع لشقته الخاصة |
| [`homeoffice`](/docs/nextm_homes#places) | `nextm_homes` | يسترجع أغراض بيت راح منه |
| [`hospital`](#hospital) | `nextm_core` | ولا شي: يحدد وين يصحون الناس |

النوع يصير موجود أول ما يشتغل الـ resource حقه. بدونه تبقى أماكنه محفوظة لكن اللاعبين ما يشوفونها.
وإذا وقفت الـ resource والناس يلعبون، تبقى أماكنه على خريطتهم لين إعادة التشغيل الجاية، وما تسوي شي.

### hospital

ما يظهر شي للاعبين. اللي يطيح ويستسلم يصحى عند أقرب واحد. وإذا ما فيه ولا واحد،
يصحى في مكانه اللي طاح فيه. حط واحد قدام كل مستشفى: `/place add hospital main`.

## متى يطلع التنبيه

- **على رجولك**، خلال 2 متر من المكان ووجهك له، أو جنبه بالضبط. الوقود له 8 متر، ومكان الصيد 4، والورشة
  3.5، والكراج وأسطول الوظيفة 3. وعند المضخة ومكان الصيد، وين ما كان وجهك.
- **داخل مركبة**، بس عند المضخة (15 متر)، والورشة (5)، والكراج وأسطول الوظيفة (4)، وأنت شبه واقف.
- النوع اللي له `radius` أصغر من هذي يبقى على حقه على الرجول. والإعداد `radius` لمكان واحد، تحت، ينحسب بدالها كلها.

[`/shop`](/docs/core-commands#shop) يسوي محل وين ما أنت واقف، بدون القائمة.

## إعدادات ممكن تكون لأي مكان

| الإعداد | وش يسوي | مثال |
|---|---|---|
| `job` | بس أصحاب هالوظيفة يشوفونه ويستخدمونه | `/place set 4 job police` |
| `gang` | نفس الشي للعصابة | `/place set 9 gang causeway` |
| `radius` | قد إيش لازم تكون قريب، بالمتر. اكتب رقم | `/place set 4 radius 5` |
| `ped` | مين واقف هناك: اسم من [`config/peds.luau`](/docs/core-config-peds)، أو hash، أو `random` (واحد من [`people`](/docs/core-config-main#people)، نفسه دايم في ذاك المكان) أو `none`. المحلات والوكالات فيها شخص إلا إذا كتبت `none`. يحتاج build المنصة 193 | `/place set 4 ped s_m_x_aa_shopkeeperbodega_00` |
| `pedAt` | وين يوقف إذا مو على النقطة: `{x, y, z, heading}`، 30 متر من النقطة بحد أقصى. تضبطه بـ **Where they stand** في [القائمة](#the-menu) | |
| `icon` | أيقونته على الخريطة، بدل أيقونة النوع: [اسم](/docs/core-blips) | `/place set 4 icon blip_store_gun` |
| `colour` | [لون](/docs/core-blips#colours) الأيقونة | `/place set 4 colour red` |
| `blip` | `none`: ما يطلع على الخريطة | `/place set 4 blip none` |
| `seen` | مين يشوف أيقونته: `everyone`، أو `job` (أصحاب وظيفته فقط: المعتاد إذا كان له `job`) أو `staff`. ما يغير مين يقدر يستخدمه | `/place set 4 seen everyone` |
| `marker` | علامته على الأرض: `none` أو `cylinder` أو `chevron` أو `pink_cylinder` | `/place set 4 marker none` |
| `markerColour` | لون العلامة: `red` أو `blue` أو `green` أو `yellow` أو `white`، أو اسم لون ثاني من ألوان اللعبة | `/place set 4 markerColour red` |
| `markerSize` | `small` أو `normal` أو `large`، مضروب في [`markers.scale`](/docs/core-config-main#markers) | `/place set 4 markerSize small` |

الإعدادات الخاصة بنوع واحد (`stock` و`category` و`grade` وغيرها) تلقاها في صفحة الـ resource حقه.

## أو من ملف الإعدادات

تقدر بعد تكتب الأماكن في [`nextm_core/config/places.luau`](#configplaces). يفيدك إذا تبي تنسخ خريطة
من سيرفر لسيرفر. أرقام هذي الأماكن تحت الصفر، و`/place` ما يقدر يغيرها أو يحذفها.

### Config.places

```lua
Config.places = {
	{ type = "bank", name = "central", label = "Central bank", x = 12.5, y = -40.2, z = 9.1 },
	{ type = "office", name = "police", x = 80.0, y = 5.5, z = 9.0, data = { job = "police" } },
}
```

| في المكان | النوع | وش يسوي |
|---|---|---|
| `type` | string | مطلوب. واحد من الأنواع اللي فوق |
| `name` | string | اسم من عندك، مختلف عن باقي الأماكن من نفس النوع |
| `label` | string | الاسم على الخريطة. بدونه اسم النوع |
| `x`, `y`, `z` | number | مطلوبة. قف هناك واكتب [`/coords`](/docs/core-commands#coords) |
| `heading` | number | لـ `vehiclespawn`: اتجاه السيارات، بالدرجات |
| `data` | table | الإعدادات اللي كان بيعطيها `/place set` |

## للسكربتات

الـ resource حقك يقول وش أنواع الأماكن الموجودة ووش يصير فيها. والأدمن يقررون وينها.

### registerPlaceType

```luau
NextM.registerPlaceType(type: string, def: PlaceDef, fn: (player, place) -> ())
```

يسوي نوع أماكن.

لما تشتغل دالتك، يكون السيرفر تأكد من قبل إن اللاعب قريب، ومو طايح، وعنده
`job` أو `gang` المكان إذا كان له. وإذا سجل اثنين resources نفس النوع، تشتغل الدالتين: فعطِ نوعك
اسم ما يستخدمه غيرك.

**القيم**

- `type`: `string`. لين 40 حرف أو رقم أو `-` أو `_`
- `def`: `table`. شوف تحت
- `fn`: `function`. `fn(player, place)`، لما يضغط اللاعب الزر. تقدر تنتظر جواها. و`place` هو
  `{id, type, name, label, x, y, z, heading, radius, data, marked}`

| في `def` | النوع | المعنى |
|---|---|---|
| `label` | string | الاسم على الخريطة، للأماكن اللي ما لها اسم خاص |
| `prompt` | string | اللي يقرؤه اللاعب جنب الزر |
| `radius` | number | بالمتر، من 0.5 إلى 50. وهو 2 إلا إذا حددت غيره. هذا اللي يقبله السيرفر؛ والتنبيه [يطلع من أقرب](#when-the-prompt-comes) |
| `ped` | string | مين يوقف في هالنوع من الأماكن، إلا إذا المكان له شخصه. ما أحد إذا ما كتبته |
| `icon` | string | [أيقونة](/docs/core-blips) اللعبة نفسها على الخريطة. مكان معين يقدر يكون له غيرها: `/place set <number> icon <name>` |
| `colour` | string | [لون](/docs/core-blips#colours) الأيقونة. ومكان معين يقدر يكون له غيره: `/place set <number> colour <name>` |
| `blip` | boolean | `false`: ما يطلع على الخريطة |
| `hidden` | boolean | `true`: بدون زر ولا علامة. نقطة تدور عليها السكربتات |
| `quiet` | boolean | `true`: ممكن يوقف أحد هناك، لكن بدون زر، وبدون علامة على الأرض إلا إذا حطها أدمن. لـ resource يعرض زره الخاص هناك، لبعض اللاعبين أو في أوقات معينة فقط (كاونترات `nextm_robbery`) |
| `mapOnly` | boolean | `true`: بس علامة على الخريطة كاملة، تنشاف من أي مكان. بدون زر، ولا شي على الأرض، ولا أحد واقف. [علامات الطاقم](/docs/core-blips#blips-made-in-game) من هالنوع |
| `fields` | table | `{name = "what it does"}`: إعدادات يشوفها الأدمن لما يحط المكان. إذا انتهت بقائمة، مثل `"what it sells: general, hardware"`، تصير اختيار في القائمة. وإذا انتهت بنوع بين قوسين، مثل `"where they go: <garage>"`، تصير اختيار من أماكن هذا النوع بأسمائها |
| `description` | string | وش يسوي اللاعب هناك، في سطر، لقائمة `/place` |
| `next` | string | نوع تعرضه القائمة مباشرة بعد هذا، بنفس الاسم. كراجات `nextm_garage` عندها `"vehiclespawn"`. وفي القائمة يصير مطلوب أول ما يوجد واحد من هذا |
| `group` | string | الخدمة اللي تعرضه القائمة تحتها: `banks`, `garages`, `fuel`, `repair`, `shops`, `clothes`, `hospital`, `prison`, `school`, `fishing`, `delivery`, `casino`, `jobcenter`, `farm`, `homes`، أو اسم من عندك. بدونه وبدون `jobs`: تحت Other |
| `need` | boolean | `true`: السيرفر يحتاج واحد على الأقل، والقائمة تقول إذا ما فيه. غير كذا: على كيفهم |
| `jobs` | boolean, string or table | مربوط بالوظائف: القائمة تعرضه في كل وظيفة، واللي ينحط من هناك ياخذ هالـ `job`. `true`: كل وظيفة تحتاج واحد. قائمة أسماء وظايف: هذي اللي تحتاج. `"optional"`: أي وظيفة ممكن يكون لها |
| `except` | table | أسماء وظايف ما تحتاج واحد أبداً، مع `jobs = true` |
| `public` | boolean | مع `jobs`: تابع للوظيفة لكنه مفتوح للكل، فالقائمة ما تضبط `job` حقه. وكالات `nextm_shops` كذا |
| `duty` | boolean | مع `jobs`: وين تدخل الوظيفة الدوام. الوظيفة اللي فيها [`duty = false`](/docs/core-config-jobs#settings) ما تحتاج. نقاط الدوام في `nextm_jobs` كذا |

`place.data` فيه اللي أعطاه `/place set`: رقم أو نص أو `true` أو `false`. الأدمن يكتب اللي يبي،
فاقرأه بـ `tonumber` أو `tostring`.

**مثال**

```lua
NextM.registerPlaceType("coffeecart", {
	label = "Coffee cart",
	prompt = "Buy a coffee",
	fields = { price = "what a coffee costs (3 without it)" },
}, function(player, place)
	local price = NextM.int(place.data.price, 1) or 3
	local ok, reason = player:buy({ { name = "coffee", count = 1, price = price } }, "cash", place.label)
	player:notify(ok and "Careful, it's hot." or "No coffee: " .. reason)
end)
```

### addPlace

```luau
NextM.addPlace(def: NewPlace): (Place?, string?)
```

تنتظر. تحط مكان بشكل دائم: ينحفظ، ويبقى بعد إعادة التشغيل. ما يضر لو ناديتها كل تشغيل:
من المرة الثانية ترد `name_taken`.

**القيم**

- `def`: `table`. `{type, name, x, y, z, label?, heading?, data?}`

**يرجع**

- المكان، أو `nil` وسبب

**الأسباب:** `invalid_place`, `name_taken`

**مثال**

```lua
NextM.on("ready", function()
	NextM.addPlace({ type = "coffeecart", name = "pier", x = 10, y = 20, z = 5, data = { price = 4 } })
end)
```

### removePlace

```luau
NextM.removePlace(id: number): (true?, string?)
```

تنتظر. تحذف مكان.

**القيم**

- `id`: `number`. رقمه

**يرجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_found`, `in_config`

**مثال**

```lua
NextM.registerCommand("nocoffee", { permission = "command.nocoffee" }, function()
	for _, place in NextM.getPlaces("coffeecart") or {} do
		NextM.removePlace(place.id)
	end
end)
```

### placePose

```luau
NextM.placePose(id: number, act: string?): (true?, string?)
```

تنتظر. تخلي الشخص الواقف في المكان يرفع يديه (`"hands_up"`)، أو ينكمش خايف (`"cower"`)، أو يوقف من جديد
(`"stand"` أو nil)، في لعبة كل لاعب قريب منه. تستمر لين تغيرها، أو يروح المكان، أو يعيد السيرفر التشغيل: خله يوقف
لما تخلص. المكان اللي ما فيه أحد يحتفظ فيها لين يجيه شخص. و
حدث [`placeAimed`](/docs/core-server-events#placeaimed) يقول لك لما أحد يوجه سلاح على هالشخص.

**القيم**

- `id`: `number`. رقم المكان
- `act`: `string?`. `"hands_up"` أو `"cower"` أو `"stand"` أو nil

**يرجع**

- `true`، أو `nil` وسبب

**الأسباب:** `not_found`, `unknown_pose`

**مثال**

```lua
NextM.on("placeAimed", function(player, place)
	if place.type == "shop" then
		NextM.placePose(place.id, "hands_up")
		NextM.thread(function()
			NextM.wait(10000)
			NextM.placePose(place.id, "stand")
		end)
	end
end)
```

### getPlaces

```luau
NextM.getPlaces(type: string?): ({ Place }?, string?)
```

تنتظر. أماكن نوع معين، أو كلها، كل واحد بالشكل اللي تستلمه `fn` في [`registerPlaceType`](#registerplacetype)، بدون
`radius`. و`marked` يكون `true` إذا اللاعبين يشوفون علامة على الأرض (أو أحد واقف): فالـ resource اللي يرسم علاماته
الخاصة يترك هالمكان لها.

**القيم**

- `type`: `string?`. النوع

**يرجع**

- قائمة أماكن

**مثال**

```lua
NextM.registerCommand("carts", {}, function(ctx)
	for _, place in NextM.getPlaces("coffeecart") or {} do
		ctx.reply(place.name .. ": " .. place.label)
	end
end)
```
