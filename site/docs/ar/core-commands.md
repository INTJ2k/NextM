# الأوامر

اكتبها في الشات وقبلها شرطة مائلة: `/whoami`. وفي كونسول السيرفر اكتبها بدونها:
`setgroup 1 owner`.

- `<...>` لازم تكتبه، و`[...]` تقدر تتركه.
- **`<player>`** هو الرقم اللي يطلع جنب الاسم في قائمة اللاعبين، أو المعرّف (8 حروف وأرقام)،
  أو بداية الاسم الأول للشخصية إذا ما يطابقه إلا شخص واحد. `me` يعني أنت. كلمة وحدة بس: لـ
  Ann Moss اكتب `Ann`.
- `/help <command>` يعلمك كيف تكتب الأمر.

**لمين** تعني [رتبة طاقم](/docs/core-config-groups) من الإعداد الافتراضي: هذي الرتبة واللي
فوقها. وتقدر تغيرها. أدمن السيرفر نفسه (`admin add` في الكونسول) والكونسول نفسه يقدرون يستخدمون
كل شيء.

| | |
|---|---|
| الكل | [`/whoami`](#whoami), [`/givecash`](#givecash), [`/logout`](#logout), [`/ui`](#ui), [`/blips`](#blips), [`/hudzone`](#hudzone), [`/units`](#units), [`/char`](#char) |
| الطاقم: الناس | [`/admin`](#admin), [`/playerinfo`](#playerinfo), [`/revive`](#revive), [`/kill`](#kill), [`/heal`](#heal), [`/tpto`](#tpto), [`/wp`](#wp), [`/tpcoords`](#tpcoords), [`/tphere`](#tphere), [`/noclip`](#noclip), [`/freeze`](#freeze), [`/dm`](#dm), [`/broadcast`](#broadcast), [`/setgroup`](#setgroup), [`/setjob`](#setjob), [`/setgang`](#setgang) |
| الطاقم: الفلوس والأغراض | [`/addmoney`](#addmoney), [`/removemoney`](#removemoney), [`/setmoney`](#setmoney), [`/giveitem`](#giveitem), [`/removeitem`](#removeitem), [`/clearinventory`](#clearinventory), [`/openinv`](#openinv) |
| الطاقم: المركبات | [`/vehicleinfo`](#vehicleinfo), [`/impound`](#impound), [`/car`](#car), [`/dv`](#dv), [`/repair`](#repair), [`/givevehicle`](#givevehicle), [`/deletevehicle`](#deletevehicle) |
| الطاقم: الخريطة | [`/shop`](#shop), [`/place`](#place), [`/coords`](#coords), [`/setspawn`](#setspawn), [`/startspot`](#startspot), [`/startwait`](#startwait) |
| الأساس | [`/nextm`](#nextm), [`/saveall`](#saveall), [`/ped`](#ped), [`/gamehud`](#gamehud), [`/hudscan`](#hudscan), [`/hudhide`](#hudhide) |
| الكلام، من `nextm_chat` | [`/me`](/docs/nextm_chat#me), [`/do`](/docs/nextm_chat#do), [`/ooc`](/docs/nextm_chat#ooc), [`/w`](/docs/nextm_chat#w), [`/r`](/docs/nextm_chat#r), [`/players`](/docs/nextm_chat#players), [`/say`](/docs/nextm_chat#say), [`/help`](/docs/nextm_chat#help), [`/clear`](/docs/nextm_chat#clear) |
| الهوية، من `nextm_id` | [`/id`](/docs/nextm_id#id) |
| الراديو، من `nextm_radio` | [`/radio`](/docs/nextm_radio#radio), [`/rt`](/docs/nextm_radio#rt) |
| مساعدة الطاقم، من `nextm_report` | [`/report`](/docs/nextm_report#report), [`/reports`](/docs/nextm_report#reports) |
| الأخطاء، من `nextm_bug` | [`/bug`](/docs/nextm_bug#bug), [`/bugs`](/docs/nextm_bug#bugs) |
| الشركة، من `nextm_society` | [`/company`](/docs/nextm_society#company) |
| الطرود، من `nextm_delivery` | [`/delivery`](/docs/nextm_delivery#delivery) |
| وظائف تنسوي داخل اللعبة، من `nextm_farm` | [`/farm`](/docs/nextm_farm#farm), [`/work`](/docs/nextm_farm#work) |
| الفواتير، من `nextm_bills` | [`/bill`](/docs/nextm_bills#bill), [`/bills`](/docs/nextm_bills#bills) |
| السجن، من `nextm_jail` | [`/jail`](/docs/nextm_jail#jail), [`/unjail`](/docs/nextm_jail#unjail), [`/jailtime`](/docs/nextm_jail#jailtime) |
| طلبات التوظيف، من `nextm_jobcenter` | [`/applications`](/docs/nextm_jobcenter#applications) |
| التاكسي، من `nextm_taxi` | [`/taxi`](/docs/nextm_taxi#taxi), [`/fares`](/docs/nextm_taxi#fares) |
| الإعلانات الصغيرة، من `nextm_ads` | [`/ad`](/docs/nextm_ads#ad), [`/announce`](/docs/nextm_ads#announce), [`/ads`](/docs/nextm_ads#ads) |
| الحظ، من `nextm_dice` | [`/roll`](/docs/nextm_dice#roll), [`/coin`](/docs/nextm_dice#coin) |
| الحبال، من `nextm_rope` | [`/untie`](/docs/nextm_rope#untie), [`/struggle`](/docs/nextm_rope#struggle) |
| العمل، من `nextm_jobs` | [`/duty`](/docs/nextm_jobs#duty), [`/cuff`](/docs/nextm_jobs#cuff), [`/uncuff`](/docs/nextm_jobs#uncuff), [`/search`](/docs/nextm_jobs#search), [`/fine`](/docs/nextm_jobs#fine), [`/licence`](/docs/nextm_jobs#licence), [`/rescue`](/docs/nextm_jobs#rescue), [`/treat`](/docs/nextm_jobs#treat), [`/putin`](/docs/nextm_jobs#putin), [`/takeout`](/docs/nextm_jobs#takeout), [`/escort`](/docs/nextm_jobs#escort), [`/call911`](/docs/nextm_jobs#call911) |

## الكل

### /whoami

```text
/whoami
```

اسمك ومعرّفك ووظيفتك وفلوسك.

### /givecash

```text
/givecash <player> <amount>
```

تسلّم كاش لشخص جنبك، ضمن `money.giveDistance` (5 أمتار).

**مثال:** `/givecash 12 50`

### /logout

```text
/logout
```

ترجع لقائمة شخصياتك وين ما أنت واقف. ما ينفع وأنت طايح، أو مكلبش أو مربوط، أو داخل مركبة، أو خلال
`characters.fightSeconds` (60 ثانية) من ضربة عطيتها أو جتك. والسيرفر يقدر يخليها تاخذ
`characters.logoutSeconds` وأنت واقف مكانك، وبعدها تنتظر `characters.switchSeconds` قبل لا تلعب أي
شخصية من جديد. الثنتين قيمتهم 0.

### /ui

```text
/ui
```

يفتح وضع التعديل [لشاشتك](/docs/core-interface#each-players-own-screen): وين تكون الحقيبة والأشرطة والفلوس
وعداد السرعة والرسائل، وكم حجمها، وكيف شكلها. ينحفظ لك.

**لمين:** الكل، إذا كان [`ui.customize`](/docs/core-config-main#ui) على `true`. الإعدادات تجي وهو مطفي، والأمر يقول لك

**مثال:** `/ui`

### /blips

```text
/blips
```

يفتح [تبويب الخريطة](/docs/core-interface#the-map) في شاشتك: أي علامات تشوفها في خريطتك. ينحفظ لك.

**لمين:** الكل

**مثال:** `/blips`

### /hudzone

```text
/hudzone <percent>
```

يدخّل الـ HUD من أطراف الشاشة لجوّا، من 0 إلى 100، عشان يطابق المنطقة الآمنة اللي ضبطتها في اللعبة. ينحفظ
مع الشخصية.

**لمين:** الكل

**مثال:** `/hudzone 30`

### /units

```text
/units <unit>
```

[عداد السرعة](/docs/core-speedometer) حقك بالكيلومتر أو بالميل في الساعة. ينحفظ مع الشخصية.

**القيم**

- `unit`: `kmh` أو `mph` أو `auto`: مثل ما هو مضبوط في إعدادات اللعبة نفسها

**لمين:** الكل

**مثال:** `/units mph`

### /char

```text
/char [action] [details]
```

اختيار الشخصية من الشات، للألعاب اللي ما تقدر تعرض الواجهة.

**القيم**

- `action`: بدون شيء: يعرض شخصياتك. رقم: يلعب بهذي الشخصية. `new`: ينشئ وحدة
- `details`: مع `new`: الاسم الأول، اسم العائلة، تاريخ الميلاد بصيغة سنة-شهر-يوم، وبعدها `m` أو `f`

**مثال:** `/char new Ann Moss 1994-03-14 f`

## الطاقم: الناس

### /admin

```text
/admin
```

قائمة الطاقم، مقسمة أقسام. كل سطر يسوي اللي يسويه الأمر اللي بنفس اسمه، وما يطلع إلا للي يقدر يستخدم
هذا الأمر؛ والقسم ما يطلع إلا إذا فيه سطر لهم.

| القسم | وش فيه |
|---|---|
| **Me** | الذهاب لنقطتك على الخريطة، وإنعاش نفسك وعلاجها، ووين أنت واقف، وشكل ثاني |
| **Players** | تدور على شخص بالاسم أو الرقم أو رقم الهوية، أو تختاره من القائمة والأقرب مسافةً أول. وللشخص الواحد: تروح له، تجيبه، تنعشه، تعالجه، [تجمّده](#freeze)، [ترسل له رسالة](#dm)، فلوسه، جيوبه، وظيفته وعصابته ورتبته، مركبة، تنزّله، كل شيء عنه، وتطرده |
| **Vehicles** | تجيب مركبة، تختارها من القائمة أو تلقاها بكلمة أو تكتبها؛ تصلّحها، تشيلها، أوراقها، تحجزها، تحذفها نهائياً |
| **Map** | [الأماكن](/docs/core-places)، و[العلامات](/docs/core-blips#blips-made-in-game)، ووين يبدأ الناس: [الشخصيات الجديدة](#setspawn)، و[قائمة الشخصيات](#startspot) |
| **World** | الوقت، والساعة، والطقس، والزحمة، والناس الماشين، والأسماء فوق الروس، ومستوى المطلوبية: على الكل، إلى أن يعيد السيرفر التشغيل. ومع المورد `nextm_weather`، سطر واحد اسمه **Time and weather** يفتح صفحته الخاصة بدال الثلاثة الأولى |
| **Server** | إعلان، وحفظ الكل، وحالة NextM، وسجل الطاقم: آخر 100 شيء سواه الطاقم، الأحدث أول |
| **Other tools** | أوامر الطاقم في الموارد الثانية اللي ما تحتاج تكتب شيء بعدها، مثل [`/reports`](/docs/nextm_report#reports). إذا اخترتها تشتغل كأنك كتبتها، بصلاحيات الأمر نفسه |

ثلاثة أسطر ما وراها أمر، ولها صلاحيات خاصة: **Kick** (`admin.kick`)، وقسم **World**
(`admin.world`)، و**staff log** (`admin.log`). وهي عند الأدمن. ما أحد يقدر يجمّد أو يطرد شخص رتبته
أعلى منه.

**لمين:** helper

هذا الأمر واللي بعده تشتغل على الناس المتصلين واللي يلعبون بشخصية.

### /playerinfo

```text
/playerinfo <player>
```

الاسم والمعرّف والرتبة والوظيفة والعصابة والفلوس.

**لمين:** helper

**مثال:** `/playerinfo 12`

### /revive

```text
/revive [player]
```

ينعش شخص؛ أو ينعشك أنت إذا ما سميت أحد. واللي مو طايح ينعالج.

**لمين:** helper

**مثال:** `/revive 12`

### /kill

```text
/kill [player]
```

يطيّح شخص، أو يطيّحك: عشان تجرب وش يصير بعدها.

**لمين:** admin

### /heal

```text
/heal [player]
```

صحة كاملة، بدون جوع وبدون عطش. ما ينفع للي طايح.

**لمين:** helper

**مثال:** `/heal 12`

### /tpto

```text
/tpto <player>
```

يوديك له.

**لمين:** helper

**مثال:** `/tpto 12`

### /wp

```text
/wp
```

يوديك لنقطتك اللي على الخريطة، وينزلك من مركبتك أول.

**لمين:** mod

### /tpcoords

```text
/tpcoords <x> <y> [z]
```

يوديك لإحداثيات. إذا عطيته `x` و`y` بس، لعبتك تلقى الأرض هناك، وتنزل من مركبتك أول. وإذا عطيته
`z` بعد، تروح لهذا الارتفاع. الصقها مثل ما هي عندك: بفواصل، أو مثل ما يطلعها [`/coords`](#coords)، أو مثل ما تكتبها
خريطة في النت، `X: 1,200, Y: -350`. وموجود بعد في `/admin`، قسم **Me**.

**لمين:** mod

**أمثلة:** `/tpcoords 1200 -350`, `/tpcoords 1200, -350, 12`, `/tpcoords x = 1200.00, y = -350.00, z = 12.00`

### /repair

```text
/repair
```

يصلّح المركبة اللي تسوقها وهي واقفة: الهيكل والشبابيك والأبواب.

**لمين:** mod

### /tphere

```text
/tphere <player>
```

يجيبه لعندك.

**لمين:** mod

**مثال:** `/tphere 12`

### /noclip

```text
/noclip
```

يطيّرك، أو يطيّر المركبة اللي تسوقها، لوين ما تناظر الكاميرا، وتخترق كل شيء: الحروف W و A و S و D، و Space لفوق،
و Ctrl لتحت، و Shift أسرع، و Alt أبطأ. اكتبه مرة ثانية عشان توقف. كم السرعة: [`noclip`](/docs/core-config-main#noclip).

- إذا طفيته وأنت في الهوا تطيح، والطيحة العالية تقتل: ما فيه شيء ينزلك على الأرض. انزل طيران أول، أو
  [`/revive`](#revive) لنفسك.
- المنصة تقرأ الحروف مو أماكنها: في الكيبورد الفرنسي (AZERTY) زر القدام هو المكتوب عليه W، مو Z
  (شوف [الحدود](/docs/limits)).
- إذا وقفت اللعبة عن تحريكك والـ noclip شغال (ضاغط Space أو Ctrl لمدة 6 ثواني وما تتحرك)، ينطفي من
  نفسه ويعلمك. وينكتب له سطر في سجل الطاقم. بس Space و Ctrl هي اللي تنحسب لأنها نفسها في كل كيبورد: الحرف
  اللي تضغطه وما يتحرك شيء ممكن يكون الحرف الغلط بس. وإذا كان التوقف من خلل التقطته المنصة، اللعبة
  ترفض أي تحريك من سكربت إلى أن تعيد تشغيلها، حتى الانتقال: أعد تشغيل اللعبة إذا علقت.
- ينطفي إذا رجعت لقائمة الشخصيات، أو طلعت من السيرفر، أو وقف `nextm_core`.
- يحتاج نسخة من المنصة فيها noclip؛ وإلا يقول لك.

**لمين:** admin

### /freeze

```text
/freeze <player>
```

يثبّت شخص مكانه: ما يقدر يمشي ولا يتضارب، ويقدر يتكلم ويكتب ويستخدم جواله. اكتبه مرة ثانية عشان
تفكه. وينتهي بعد إذا طلع أو رجع لشخصياته. ينبلغ في المرتين. وما أحد يقدر يجمّد شخص
رتبته أعلى منه. واللي [مكلبش](/docs/nextm_jobs#handcuffs) ممسوك بنفس الطريقة، بس لحاله: إذا فكيته
من هنا ما تنفك الكلبشات.

لعبته هو هي اللي تمسكه: النسخة المعدلة تقدر تتجاهله، والرجوع لقائمة الشخصيات ينهيه. هو
وسيلة تتكلم فيها مع شخص، مو توقف فيها هكر: الهكر اطرده.

**لمين:** mod

**مثال:** `/freeze 12`

### /dm

```text
/dm <player> <text>
```

رسالة خاصة من الطاقم: تنبيه على شاشته، وسطر في الشات يرجع يقراه. إلى 200
حرف.

**لمين:** mod

**مثال:** `/dm 12 Come to the front desk, please`

### /broadcast

```text
/broadcast <text>
```

تنبيه على شاشة الكل.

**لمين:** mod

**مثال:** `/broadcast Restart in ten minutes`

### /setgroup

```text
/setgroup <player> <group>
```

يعطي رتبة طاقم. ما تقدر تعطي رتبة أعلى من رتبتك، ولا تعطيها لواحد فوقك أو لأدمن السيرفر.

**القيم**

- `group`: اسم من [`config/permissions.luau`](/docs/core-config-groups): `user` أو `helper` أو `mod` أو `admin` أو `owner`

**لمين:** admin

**مثال:** `/setgroup 12 mod`

### /setjob

```text
/setjob <player> <job> [grade]
```

يعطي وظيفة.

**القيم**

- `job`: اسم من [`config/jobs.luau`](/docs/core-config-jobs)
- `grade`: العد يبدأ من 0، وهو بعد اللي ينستخدم إذا ما كتبتها

**لمين:** admin

**مثال:** `/setjob 12 police 2`

### /setgang

```text
/setgang <player> <gang> [grade]
```

يحط شخص في عصابة.

**القيم**

- `gang`: اسم من [`config/gangs.luau`](/docs/core-config-gangs). `none` يطلعه منها
- `grade`: العد يبدأ من 0

**لمين:** admin

**مثال:** `/setgang 12 causeway 1`

## الطاقم: الفلوس والأغراض

### /addmoney

```text
/addmoney <player> <account> <amount>
```

يعطي فلوس.

**القيم**

- `account`: `cash` أو `bank` أو `dirty`

**لمين:** admin

**مثال:** `/addmoney 12 bank 1000`

### /removemoney

```text
/removemoney <player> <account> <amount>
```

يسحب فلوس. ينرفض إذا عنده أقل.

**القيم**

- `account`: `cash` أو `bank` أو `dirty`

**لمين:** admin

**مثال:** `/removemoney 12 cash 50`

### /setmoney

```text
/setmoney <player> <account> <amount>
```

يخلي الحساب على مبلغ محدد، حتى لو 0.

**القيم**

- `account`: `cash` أو `bank` أو `dirty`

**لمين:** admin

**مثال:** `/setmoney 12 dirty 0`

### /giveitem

```text
/giveitem <player> <item> [count]
```

يعطي أغراض، إذا فيه مكان لها.

**القيم**

- `item`: اسم من [`config/items.luau`](/docs/core-config-items)
- `count`: ‏1 إذا ما كتبته

**لمين:** admin

**مثال:** `/giveitem 12 water 3`

### /removeitem

```text
/removeitem <player> <item> [count]
```

يسحب أغراض. ينرفض إذا عنده أقل.

**لمين:** admin

**مثال:** `/removeitem 12 pistol`

### /clearinventory

```text
/clearinventory <player>
```

يفضّي جيوبه. ما فيه رجعة.

**لمين:** admin

**مثال:** `/clearinventory 12`

### /openinv

```text
/openinv <player>
```

يفتح جيوبه جنب جيوبك. تقدر تنقل الأغراض بالاتجاهين، طول ما أنت على بعد 8 أمتار منه. ومع `me` يفتح جيوبك أنت.

**لمين:** mod

**مثال:** `/openinv 12`

## الطاقم: المركبات

### /vehicleinfo

```text
/vehicleinfo [plate]
```

أوراق لوحة، أو المركبة اللي أنت جالس فيها: الرقم والمالك ووين هي.

**لمين:** mod

**مثال:** `/vehicleinfo KTR 482`

### /impound

```text
/impound [number]
```

يحجز مركبة برقمها، أو اللي أنت جالس فيها.

**لمين:** mod

**مثال:** `/impound 7`

### /givevehicle

```text
/givevehicle <player> <model> [label]
```

مركبة باسمه، تنتظره في الكراج اللي اسمه `central`. وإذا ما فيه كراج بهذا الاسم، يقدر يطلعها من أي كراج.

**القيم**

- `model`: اسم من [القائمة](/docs/core-config-vehicles)، مثل `tulip`، أو هاش الموديل بالـ hex
- `label`: وش اسمها في القوائم. بدونه يكون اسمها اللي في القائمة

**لمين:** admin

**مثال:** `/givevehicle 12 thrax`، أو `/givevehicle 12 tulip Family car`

### /car

```text
/car <model>
```

يجيب أي مركبة من اللعبة قدامك: سيارة أو قارب أو طيارة أو هليكوبتر. ما لها أوراق، وتختفي إذا طلعت
أو كتبت `/dv`. اطلب مرة ثانية ويصير عندك وحدة زيادة: الباقي يبقى، ومركبتك الخاصة اللي طالعة بعد تبقى. سيرفر
اللعبة يوقف عند 16 شيء للاعب الواحد؛ بعدها يقول لك ما فيه مكان، و`/dv 50` يفضي لك مكان. واللاعبين اللي يطلعون
مركباتهم الخاصة لسا لهم وحدة في كل مرة.

**القيم**

- `model`: اسم من [القائمة](/docs/core-config-vehicles)، مثل `thrax` أو `maverick`، أو هاش

**لمين:** admin

**مثال:** `/car maverick`

### /dv

```text
/dv [radius]
```

يشيل المركبة اللي أنت جالس فيها، أو أقرب وحدة خلال 10 أمتار. ومع نصف قطر بالمتر، يشيل كل المركبات حولك.
الناس اللي داخلها ينزلون أول. واللي لها أوراق ما تضيع: ترجع لكراجها.

مع نصف القطر، تختفي بعد سيارات الزحمة والسيارات الموقفة حق اللعبة، إلى 100 متر حولك (نسخة المنصة 193). والزحمة الجديدة تجي مثل العادة.

**لمين:** mod

**مثال:** `/dv 10`

### /deletevehicle

```text
/deletevehicle <number>
```

يسحب المركبة من مالكها نهائياً. الرقم تلقاه في `/vehicleinfo`.

**لمين:** admin

**مثال:** `/deletevehicle 7`

## الطاقم: الخريطة

### /shop

```text
/shop
```

أسرع طريقة تحط فيها مكان: أوقف وين المفروض يوقف اللاعب، ووجهك للاتجاه اللي يناظره الزبون، واكتبه
واختر. ويصير موجود على طول.

| السطر | [نوع المكان](/docs/core-places) |
|---|---|
| **General store**, **Gun shop**, **Hardware store**, **Clinic supplies** | `shop`، ومعه `stock` على `general` أو `guns` أو `hardware` أو `clinic` |
| **Clothes shop** | `clothing` |
| **Workshop** | `repair_shop` |
| **Fuel station** | `fuel` |
| **Bank**, **ATM** | `bank`، `atm` |
| **Car dealer** | `dealership` |
| **Garage** | `garage` |
| **Where a garage's cars come out** | `vehiclespawn` |
| **Impound** | `impound` |

ما يطلع إلا الأنواع اللي لها مورد شغال. وإذا فيه مكان مسوى داخل اللعبة خلال 50 متر، أول سطر ينقل
أو يشيل أقرب واحد. وكل شيء ثاني في [`/place`](#place).

**لمين:** admin، بصلاحية `/place`: `command.place`

### /place

```text
/place add <type> <name> [label]
/place set <number> <setting> [value]
/place list [type]
/place goto <number>
/place remove <number>
```

يحط البنوك والكراجات والمحلات والباقي على الخريطة. صفحة [الأماكن](/docs/core-places) تشرحه، مع كل الأنواع
والإعدادات.

**`/place` لحاله يفتح قائمة** تسوي كل هذا بدون كتابة: مكان جديد وين ما أنت واقف، وإعداداته في
نموذج، وقائمة الأماكن الموجودة، الأقرب أول، عشان تروح لها أو تغيرها أو تنقلها أو تشيلها.

`/place help` يعرض الأنواع الموجودة. و`list` يعرض 40 بالكثير: اكتب النوع عشان تشوف الباقي.

**لمين:** admin

**مثال:** `/place add bank central Central bank`

`vehiclespawn` يحفظ الاتجاه اللي أنت مواجهه. و`/place add vehiclespawn dealer` يخليه نقطة لأقرب معرض
سيارات خلال 100 متر، والمعرض يقدر يكون له نقطتين: المركبات المشتراة تطلع في أول وحدة فاضية.

### /coords

```text
/coords
```

وين أنت واقف، جاهزة تلصقها في ملف إعدادات.

**لمين:** admin

### /setspawn

```text
/setspawn
```

الشخصيات الجديدة تبدأ وين ما أنت واقف.

**لمين:** admin

### /startspot

```text
/startspot
```

اللاعبين اللي يختارون شخصية يوقفون وين ما أنت واقف، ووجههم بنفس اتجاهك، وكاميرا
`characters.scene` عليهم. ينحفظ في قاعدة البيانات، ويغلب المكان اللي في الإعدادات.

**لمين:** admin

### /startwait

```text
/startwait [clear]
```

طول ما الشخصية المؤشَّر عليها واقفة في المشهد كشخص مستقل، اللاعب اللي يختار ينتظر
وين ما أنت واقف، برا صورة الكاميرا، ومخفي في شاشته إذا المنصة تقدر. ينحفظ في قاعدة البيانات. `clear`: يرجع ورا
الكاميرا بكم متر.

**لمين:** admin

## الأساس

### /nextm

```text
/nextm
```

كم واحد يلعب، وهل قاعدة البيانات تحفظ، وكم تغيير ينتظر، وأي أنواع أماكن موجودة.

**لمين:** admin

### /ped

```text
/ped [name]
```

يعطيك شكل أي أحد في اللعبة، حتى الحيوانات. `/ped` لحاله يرجع لك شكلك.

**القيم**

- `name`: اسم من [القائمة](/docs/core-config-peds)، أو هاش من 16 خانة hex

**لمين:** admin

**مثال:** `/ped a_m_x_aa_daywear_casual_mixed_mid_00`

### /saveall

```text
/saveall
```

يحفظ كل الشخصيات الحين. ما تحتاجه في الاستخدام اليومي.

**لمين:** admin

### /gamehud

```text
/gamehud
```

يطلع عرض اللعبة نفسها على شاشتك، عشان تقارن؛ ومرة ثانية يخفيه. لك أنت بس. واللي ينخفي عن الكل في
[`gameHud`](/docs/core-config-main#gamehud).

**لمين:** admin

### /hudscan

```text
/hudscan
```

يلقى أجزاء عرض اللعبة. أول مرة، لعبتك تبدأ تسجل أي أجزاء تطلع: العب شوي. وثاني مرة،
القائمة تكون في كونسول السيرفر، في سطر يبدأ بـ `hudscan:`.

**لمين:** admin

### /hudhide

```text
/hudhide <part>
```

يخفي جزء من عرض اللعبة على شاشتك أنت، أو يرجعه. وعشان يكون دايم وللكل، حطه في
`gameHud.widgets`.

**القيم**

- `part`: حروفه وأرقامه الثمانية، من `/hudscan`

**لمين:** admin

**مثال:** `/hudhide cec5fd3f`

## أسماء محجوزة

إذا كان فيه موردين عندهم أمر بنفس الاسم، واحد منهم بس ياخذه:

1. أمر السكربت اللي في لعبة اللاعب يجي قبل أمر السيرفر.
2. في السيرفر، أول مورد بالترتيب الأبجدي ياخذه. موارد المنصة (`car`, `chat`,
   `moderation`, ...) تجي قبل `nextm_...`، يعني **أسماء المنصة هي اللي تفوز**.

أوامر `nextm_chat` تحل محل أوامر `chat` حق المنصة، و`/car` و`/dv` تحل محل أوامر `car` حقها: الاثنين مطفيين. وما فيه
أمر ثاني في NextM له نفس اسم أمر أصلي اليوم. إذا أضفت أمر، ابعد عن
أسماء المنصة: `tp` و`goto`
و`bring` و`kick` و`ban` و`time` وغيرها. وفي كونسول السيرفر، كلماته الخاصة (`players`،
`stop`، `restart`، `remove`، `time`، ...) تجي قبل أي مورد.

`/goto` و`/bring` و`/kick` و`/ban` و`/announce` تابعة لمورد `moderation` حق المنصة. تشتغل
لأدمن السيرفر نفسه، مو لرتب طاقم NextM.
