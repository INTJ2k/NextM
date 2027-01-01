# الوظائف

الملف `resources/nextm_core/config/jobs.luau`. `Config.jobs` هي قائمة الوظائف، بالاسم. والسكربت يقدر يضيف
وظيفة بـ [`NextM.registerJob`](/docs/core-server-functions#registerjob)، بنفس الشكل.

```lua
Config.jobs.fisher = {
	label = "Fisher",
	society = true,
	grades = {
		{ name = "deckhand", label = "Deckhand", salary = 250 },
		{ name = "captain", label = "Captain", salary = 500, isBoss = true },
	},
}
```

حط أسطر مثل هذي في آخر الملف، أو اكتب نفس الشيء داخل القائمة.

الاسم (`fisher`) هو اللي تستخدمه الأوامر والسكربتات: حروف وأرقام و`-` و`_`. لا تغيره بعد ما
يصير عند الناس هذي الوظيفة.

## الإعدادات

| في الوظيفة | النوع | وش يسوي |
|---|---|---|
| `label` | string | اللي يقراه اللاعبين |
| `type` | string | `"law"`: أوامر الشرطة في [`nextm_jobs`](/docs/nextm_jobs). `"medical"`: أوامر الإسعاف. ممكن جهتين شرطة يكون عندهم `"law"`. أي نص ثاني لسكربتاتك الخاصة |
| `society` | boolean | `true`: الوظيفة لها حساب شركة |
| `defaultDuty` | boolean | `true`: يكون مداوم أول ما ياخذ الوظيفة |
| `duty` | boolean | `false`: الوظيفة ما لها دوام. أهلها دايم مداومين، بالراتب والشغل؛ و[`/place`](/docs/core-places#the-menu) ما يطلب لها نقطة دوام، و`/duty` يقول ما لها دوام. للشغل اللي تسجيل الدوام فيه ما له معنى |
| `offDutyPay` | boolean | `true`: ينصرف لها راتب حتى وهو مو مداوم |
| `grades` | list | الرتب، الأقل أول. العد يبدأ من 0: أول سطر هو الرتبة 0 |

| في الرتبة | النوع | وش يسوي |
|---|---|---|
| `name` | string | للسكربتات |
| `label` | string | اللي يقراه اللاعبين |
| `salary` | number | ينصرف كل [`paycheck.minutes`](/docs/core-config-main#paycheck) |
| `isBoss` | boolean | `true`: يفتح قائمة الشركة في [`nextm_society`](/docs/nextm_society) |

## الوظائف الافتراضية

| الوظيفة | النوع | الرتب من 0، ورواتبها |
|---|---|---|
| `unemployed` | | عاطل 50 |
| `police` | `law` | طالب عسكري 400، ضابط 550، رقيب 700، ملازم 850، قائد 1,100 (رئيس) |
| `ambulance` | `medical` | متدرب 400، مسعف 600، دكتور 850، رئيس الأطباء 1,100 (رئيس) |
| `mechanic` | `mechanic` | صبي ميكانيكي 300، ميكانيكي 500، صاحب الورشة 750 (رئيس) |
| `taxi` | | سواق 350، مالك 600 (رئيس) |
| `fisher` | | بحّار 250، مالك 500 (رئيس) |
| `courier` | | مندوب توصيل 250، مالك 500 (رئيس) |
| `cardealer` | | بائع 350، مالك 650 (رئيس) |

الشغل نفسه في الإضافات: [`nextm_jobs`](/docs/nextm_jobs) للشرطة والإسعاف،
و[`nextm_repair`](/docs/nextm_repair)، و[`nextm_taxi`](/docs/nextm_taxi)، و[`nextm_fishing`](/docs/nextm_fishing)،
و[`nextm_delivery`](/docs/nextm_delivery). `cardealer` ياخذ جزء من كل بيعة مركبة، و[يبيع المركبات](/docs/nextm_shops#sales-by-a-car-dealer) في المعرض. اللاعبين ياخذون وظيفة عامة أو يقدمون في
[مركز التوظيف](/docs/nextm_jobcenter).

## حذف وظيفة

وظيفة البداية ([`start.job`](/docs/core-config-main#start)) لازم تبقى في الملف. الناس اللي تشيل وظيفتهم يلعبون
بوظيفة البداية. ووظيفتهم تنحفظ: رجّع الوظيفة وترجع لهم.
