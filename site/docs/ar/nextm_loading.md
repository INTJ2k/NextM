# nextm_loading

شاشة تحميل تظهر وقت دخول اللاعبين. على حالها الأصلي: شعار NextM كبير، يختفي من نفسه أول ما تجهز اللعبة. ومع مقطعك
وأغنيتك: المقطع على الشاشة كلها مع الأغنية، وكلها تتكرر، وكل لاعب يدخل وقت ما يختار.

تحتاج إصدار المنصة 195 مع صفحات المتصفح حقته (WebView2)، وتحتاج `nextm_core`.

## وش يشوف اللاعبون

- الشعار في النص، شعار NextM أو شعارك، فوق المقطع إذا فيه مقطع. شعار NextM ينكتب حرف حرف كأنه بالقلم،
  وبعدها ينرسم خطه مرة ورا مرة طول ما اللعبة تحمّل. مع أغنية يكون داخل دائرة حولها
  موجات الأغنية، ويتحرك مع البيس؛ وتهدأ لما الأغنية تكون موقفة أو مكتومة. لحاله، بدون مقطع ولا أغنية، يختفي من نفسه بعد لحظة من
  جاهزية اللعبة: ما فيه شي تنتظره.
- تحت الشعار خط يمتلي، ومعه وش قاعد يصير وكم وصل: السيرفر، ثم المدينة، ثم الشخصية.
- المقطع، بدون صوته، ويتكرر، والأغنية تتكرر.
- تحت على اليسار، مع مقطع أو أغنية: **Ready** و **Enter →** أول ما تجهز اللعبة: قائمة الشخصيات في مشهدها، أو الشخصية في
  المكان اللي يلعبون فيه. مع `loadingLine = true` تظهر كلمة **Loading** صغيرة هناك لين تجهز.
- تحت على اليمين: إيقاف مؤقت وتشغيل (للمقطع والأغنية)، وكتم، وصوت الأغنية.
- مع مقطع أو أغنية، تبقى الشاشة لين يضغط **Enter →**، فيقدر أي أحد يشوف المقطع كامل.
- بعدها يدخل في لقطة وحدة: تنزل أشرطة سينمائية، ويذوب المقطع في العالم من فوق، وتنزل الكاميرا
  لشخصيته والموسيقى تبتعد وأصوات الشارع ترتفع. تظهر قائمة الشخصيات
  لما توصل الكاميرا. وإذا ضغط Enter مرة ثانية يتخطى الباقي.
- الأزرار: Space إيقاف مؤقت، M كتم، الأسهم تغير الصوت، Enter أو Escape للدخول إذا جهزت.
- الصوت والكتم ينحفظون لزيارته الجاية للسيرفر.
- مع `countdown` أكبر من 0، تختفي من نفسها بعد هالعدد من الثواني من جاهزية اللعبة، ويظهر زر رابع، **keep
  watching** (حرف K)، يخليها مستمرة.
- إذا اللعبة ما سمحت للصفحة تشغل الصوت من نفسها، يظهر **Click for sound**: ضغطة وحدة وتشتغل الأغنية.

تظهر مرة وحدة في الزيارة: ما تظهر بعد `/logout`، ولا لما ينعاد تشغيل المورد (resource) وسط اللعب. وطول ما هي
ظاهرة يكون الماوس معها؛ و `nextm_core` يرجعه لقائمة الشخصيات أول ما تختفي.

ما تحبس أحد للأبد أبد. إذا اللعبة ما جهزت بعد `giveUp` ثانية (90)، فيه شي خربان في
السيرفر: تختفي الشاشة من نفسها، ويرجع الماوس للاعب، ويقرأ رسالة إنجليزية معناها: **واجهة NextM في هذا السيرفر ما
اشتغلت، فما تقدر تختار شخصية. بلّغ طاقم السيرفر.** وتطلع في كونسول F9 عنده سطر بالسبب
المحتمل، ونفس الشي في كونسول السيرفر مع اسمه:

```text
nextm_loading: #3 Ann waited 90 s on the loading screen without the game getting ready, so it went. nextm_core's page never loaded for them: check that every file of resources/nextm_core/ui is on the server, whole (a hosting panel may have cut one short).
```

الأسباب اللي يفرّق بينها: `nextm_core` ما يشتغل في لعبته؛ أو ما وصله شي من السيرفر (هل اشتغل؟ وقاعدة
بياناته؟)؛ أو صفحته ما تحمّلت (ملف من `resources/nextm_core/ui` ناقص أو مقطوع؛ وساعتها `nextm_core` يذكر، في
نفس الكونسول، أي ملف وصل اللعبة ناقص)؛ أو قائمة الشخصيات ما وصلت. ونفس الشي لو اختفت الشاشة
قبل كذا، بضغطة **Enter** بعد `most` ثانية أو بسبب صفحة خربت: برضه يتبلّغون لما يجي وقت `giveUp`.

## مقطعك وأغنيتك

المنصة ترسل للاعبين 6 MiB كحد أقصى للمورد الواحد، وتحسب الفيديو أو الأغنية أكبر من ملفها بالثلث: المقطع
والأغنية مع بعض لازم يكونون أقل من حوالي 4.4 MB. صغّرهم ليناسبون بأداة [ffmpeg](https://ffmpeg.org):

```text
ffmpeg -i song.mp3 -c:a libopus -b:a 96k media/song.ogg
ffmpeg -i clip.mp4 -vf scale=960:-2 -an -c:v libvpx-vp9 -b:v 270k -pass 1 -f null NUL
ffmpeg -i clip.mp4 -vf scale=960:-2 -an -c:v libvpx-vp9 -b:v 270k -pass 2 media/clip.webm
```

معدل الفيديو هو المساحة الباقية مقسومة على طول المقطع: لأغنية حجمها 1.9 MB، يبقى حوالي 2.5 MB للمقطع، يعني 270k
لمقطع طوله 75 ثانية. بعدها حط الاثنين في `resources/nextm_loading/media/`، وضيفهم إلى `files` في `resource.toml`، وسمّهم في
`config.luau`:

```toml
files = ["ui/index.html", "ui/loading.css", "ui/loading.js", "ui/waves.js", "ui/logo.svg", "media/clip.webm", "media/song.ogg"]
```

```lua
Config.video = "media/clip.webm"
Config.music = "media/song.ogg"
```

الصفحات تشغل مقاطع `.webm` و `.mp4` (VP9 هو الخيار المضمون) وأغاني `.ogg` و `.mp3` و `.wav`. بدون مقطع
يبقى الشعار؛ وبدون أغنية ما فيه كتم ولا صوت.

وشعارك نفس الطريقة: صورة في `media/` (`.svg`, `.png`, `.webp`)، تنضاف في `files`، وتسميها في
`config.luau`: `logo = "media/logo.png"`. ومع `logo = ""` وبدون مقطع ولا أغنية، ما فيه شاشة تحميل.

اختر وش يظهر بـ `show`:

```lua
Config.show = "both" -- الشعار فوق المقطع
Config.show = "clip" -- المقطع لحاله
Config.show = "logo" -- الشعار لحاله، مع الأغنية إذا فيه
Config.waves = false -- الشعار على حاله، بدون الدائرة وموجات الأغنية
```

مع `"logo"` اللاعبون برضه ينزلون المقطع: شيله من `files` إذا ما تستخدمه.

لا ترسل إلا اللي لك الحق ترسله: كل لاعب يدخل توصله الملفات.

## الإعدادات

`resources/nextm_loading/config.luau`. بعد التغيير: `restart nextm_loading`؛ ويشوفه اللاعبون في دخولهم الجاي.

| الإعداد | النوع | الافتراضي | وش يسوي |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: لغة `nextm_core`. أو وحدة من `Config.text` |
| `logo` | string | `"ui/logo.svg"` | الصورة اللي في النص، ملف من ملفات المورد. `""`: بدون |
| `show` | string | `"both"` | `"logo"`: الشعار بدون المقطع. `"clip"`: المقطع بدون الشعار. `"both"`: الشعار فوق المقطع |
| `waves` | boolean | `true` | مع أغنية: الشعار داخل دائرة وحولها موجات الأغنية. `false`: الشعار على حاله |
| `video` | string | `""` | المقطع، ملف من ملفات المورد: `"media/clip.webm"`. `""`: بدون |
| `music` | string | `""` | الأغنية: `"media/song.ogg"`. `""`: بدون |
| `loadingLine` | boolean | `false` | كلمة **Loading** صغيرة، تحت على اليسار، لين تجهز اللعبة |
| `progress` | boolean | `true` | خط تحت الشعار، ومعه وش قاعد يصير وكم وصل. `false`: بدون |
| `buttons` | boolean | `true` | إيقاف مؤقت وكتم وصوت، تحت على اليمين. `false`: بدون؛ والأزرار في الكيبورد تبقى شغالة |
| `accent` | string | `nil` | لون النقطة وكلمة Enter والموجات، `"#rrggbb"`. `nil`: لون السيرفر، من `nextm_core` |
| `background` | list | `{ "#1d1d24", "#131317", "#0a0a0d" }` | ورا الشعار إذا ما فيه مقطع شغال، من النص للأطراف: لون إلى ثلاثة |
| `logoSize` | number | `1` | حجم الشعار، من 0.2 إلى 3 |
| `circleSize` | number | `1` | حجم الدائرة والشعار داخلها، من 0.4 إلى 2 |
| `circleColour` | string | `"#0a0a0d"` | داخل الدائرة، ورا الشعار |
| `waveColours` | list | `nil` | أربعة ألوان، من الخارج للداخل. `nil`: تنشتق من اللون المميز (accent) |
| `waveHeight` | number | `1` | قد وين توصل الموجات، من 0 إلى 3 |
| `pulse` | number | `1` | قد إيش يتحرك الشعار مع البيس، من 0 (ثابت) إلى 3 |
| `fit` | string | `"cover"` | `"cover"`: المقطع يعبي الشاشة وأطرافه تنقص. `"contain"`: المقطع كامل، مع أشرطة |
| `dim` | number | `0.2` | قد إيش المقطع أغمق، من 0 إلى 1 |
| `volume` | number | `0.5` | صوت الأغنية، من 0 إلى 1، لين يختار اللاعب صوته |
| `quiet` | number | `300` | ارتفاع الكاميرا بالأمتار فوق الشارع وهي تنتظر والشاشة ظاهرة، عشان ما تنسمع ناس اللعبة وسياراتها تحت الأغنية. `0`: تنسمع |
| `arrive` | number | `5` | ثواني من **Enter →** إلى اللعبة، في هاللقطة الوحدة، 10 كحد أقصى. `0`: تلاشي قصير |
| `bars` | boolean | `true` | أشرطة سينمائية فوق وتحت وقت الدخول |
| `alone` | number | `1.5` | ثواني يبقى فيها الشعار بعد جاهزية اللعبة إذا ما فيه مقطع ولا أغنية، من 0 إلى 60 |
| `countdown` | number | `0` | مع مقطع أو أغنية. `0`: تبقى الشاشة لين يضغط Enter. أكثر: تختفي من نفسها بعد هالعدد من الثواني من جاهزية اللعبة، إلا إذا اختار يكمل المشاهدة |
| `most` | number | `120` | أقصى ثواني قبل ما يظهر **Enter**، حتى لو اللعبة ما قالت إنها جاهزة |
| `giveUp` | number | `90` | أقصى ثواني قبل ما تختفي الشاشة من نفسها واللعبة لسا ما جهزت، ويتبلّغ اللاعب وكونسول السيرفر بالسبب. `0`: أبد |
| `Config.text` | table | | الكلمات اللي في الزاوية، وتلميحات الأزرار، و `gaveUp` (اللي يقرأه اللاعب لما تستسلم الشاشة)، حسب اللغة |

## شاشة التحميل حقتك

هالشاشة هي بس اللي تجي مع NextM. السيرفر يقدر يحط أي شاشة ثانية، مسوية من الصفر، كمورد مستقل.

طفّ هذي أول: في `resources/nextm_loading/resource.toml` حط `autostart = false`، وبعدها `stop nextm_loading` في
نافذة السيرفر. بعدها سوّ مجلد، هنا `resources/my_loading/`، فيه ثلاث ملفات. وهذي شاشة تحميل كاملة:

```toml
description = "My loading screen"
version = "1.0.0"
client_scripts = ["client.luau"]
ui_page = "index.html"
files = ["index.html"]
```

```lua
-- client.luau
local up, there, ready, leaving = false, false, false, false
local silent = 0 -- عدد المرات المتتالية اللي انسألت فيها الصفحة إذا هي موجودة وما ردت
local since = now()

-- يبلّغ الأساس إذا الشاشة ظاهرة. رده: {joined, language, accent}، أو nil طول ما هو ما يشتغل.
local function tell(shown: boolean?)
	local quiet, arrive = 300, nil -- الكاميرا تنتظر على ارتفاع 300 متر، وين ما ينسمع الشارع
	if leaving then
		quiet, arrive = 0, 3000 -- وتنزل في 3 ثواني
	end
	local ok, answer = pcall(call, "nextm_core", "loadingScreen", shown, quiet, arrive)
	return if ok and type(answer) == "table" then answer else nil
end

local function finish()
	if up then
		up = false
		SetNuiFocus(false, false)
		SetNuiVisible(false)
		tell(false) -- راحت: الأساس يرجع ياخذ الماوس الحين
	end
end

-- المورد انعاد تشغيله وسط اللعب: ما فيه شي ينعرض.
local first = tell(nil)
if not (first and first.joined) then
	up = true
	SetNuiRect(0, 0, 1, 1, true) -- على النافذة كلها، فوق كل الصفحات الثانية
	SetNuiFocus(true, true)
end

-- الصفحة ترد إنها موجودة.
RegisterNUICallback("alive", function(_, cb)
	cb({ ok = true })
	there, silent = true, 0
end)

-- يبي يدخل.
RegisterNUICallback("enter", function(_, cb)
	cb({ ok = true })
	if up and ready and not leaving then
		leaving = true
		tell(true)
		set_timeout(3000, finish)
	end
end)

set_interval(500, function()
	if not up then
		return
	end
	-- صفحة ما جت أبد، أو خربت، ما لازم تحبس أحد: 20 ثانية بدون رد وتختفي الشاشة.
	silent += 1
	if silent > 40 then
		return finish()
	end
	SendNUIMessage({ action = "alive" })
	-- يتبلّغ على الأقل كل 3 ثواني؛ وبس لما تكون الصفحة موجودة، عشان الأساس يحتفظ بالماوس لين وقتها.
	local answer = tell(there)
	if not there or leaving then
		return
	end
	if not ready and ((answer and answer.joined) or now() - since > 120) then
		ready = true -- أو بعد دقيقتين، مهما قال الأساس
		SendNUIMessage({ action = "ready" })
	end
	if not IsNuiFocused() then
		SetNuiFocus(true, true) -- مثلاً الكونسول كان ماخذه
	end
end)
```

```html
<!doctype html>
<meta charset="utf-8">
<style>
  body { margin: 0; height: 100vh; display: grid; place-items: center; background: #101020; transition: opacity 3s; }
  body.gone { opacity: 0; }
  button { font: 32px sans-serif; color: #fff; background: none; border: 0; }
</style>
<button id="enter" disabled>Loading</button>
<script>
  const post = route => fetch('/' + route, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json; charset=UTF-8' },
    body: '{}',
  });
  const enter = document.getElementById('enter');
  enter.addEventListener('click', () => {
    document.body.classList.add('gone');
    post('enter');
  });
  window.addEventListener('message', ({ data }) => {
    if (data.action === 'alive') post('alive');
    if (data.action === 'ready') {
      enter.disabled = false;
      enter.textContent = 'Enter';
    }
  });
</script>
```

في نافذة السيرفر: `refresh`، وبعدها `ensure my_loading`. تظهر في دخولك الجاي.

`call("nextm_core", "loadingScreen", up, quiet, arrive)` هو كل اللي بين الاثنين:

| اللي تعطيه | وش معناه |
|---|---|
| `up` | `true`: الشاشة ظاهرة. كرره على الأقل كل 3 ثواني. `false`: اختفت، أو لسا ما ظهرت. `nil`: بس تسأل |
| `quiet` | ارتفاع الكاميرا بالأمتار فوق الشارع طول ما الشاشة ظاهرة، 1000 كحد أقصى. `0` أو بدون شي: مكانها |
| `arrive` | مع `quiet` يساوي `0`، وقت دخول اللاعب: الكاميرا تنزل خلال هالعدد من أجزاء الثانية (milliseconds)، 10000 كحد أقصى |

يرد بـ `{joined, language, accent}`، أو ما يرد بشي طول ما الأساس لسا ما يشتغل في هاللعبة. `joined` تصير `true`
لما يقدر اللاعب يدخل: قائمة الشخصيات في مشهدها، أو الشخصية في المكان اللي يلعب فيه. `language` لغة السيرفر
(`"en"`)، و `accent` لونه (`"#ff93b2"`).

**الأساس يسوي هذا للشاشة:**

- يترك الماوس والكيبورد لصفحتك طول ما ينقال له `true`.
- يرفع الكاميرا ويخليها، وبعدين ينزلها، وقائمة الشخصيات مخفية لين توصل.
- إذا ما وصله شي لمدة 3 ثواني، لأن سكربتك وقف أو فشل، يرجع ياخذ الماوس والكاميرا.

**وشاشتك تسوي الباقي:**

- تاخذ الماوس (`SetNuiFocus`)، وترجعه لما تختفي.
- تظهر مرة وحدة في الزيارة: إذا `joined` كانت `true` من أول ما تشتغل، معناها اللاعب وسط اللعب.
- لها طريقة خروج خاصة فيها. طول ما سكربتك يقول `true`، الأساس ينتظر، حتى لو الصفحة خربانة أو فاضية.
  ما فيه سكربت يشوف ضغطة زر وهي مع الصفحة، فاسأل الصفحة إذا هي موجودة، مثل فوق، واختف إذا ما ردت.

## معلومات مفيدة

- الشاشة صفحة مثبتة فوق كل شي، ومعها الماوس طول ما هي ظاهرة. `nextm_core` يترك لها الماوس طول ما
  تقول إنها ظاهرة، كل نص ثانية، ويرد إذا اللعبة جاهزة: `call("nextm_core", "loadingScreen", up, quiet, arrive)`.
- ما فيه سكربت يقدر يكتم اللعبة. بدالها، الكاميرا تنتظر على ارتفاع `quiet` متر وما أحد يشوف من خلالها، بعيدة
  عن الشارع لدرجة ما تسمعه، وتنزل مع اختفاء الشاشة. العالم يبقى محمّل: اللعبة تحمّله حول
  اللاعب مو حول الكاميرا.
- أول مرة يدخل فيها اللاعب، لعبته تنزل المورد قبل ما يظهر أي شي؛ وبعدها يبقى محفوظ.
- مع الأجزاء، الجزء اللي لسا يتحمّل ينضم للتسلسل لما يوصل؛ ولين وقتها، الأجزاء اللي قبله
  تتكرر.
- الأجزاء يتقال لها كل نص ثانية إنها لسا مطلوبة؛ وإذا ما وصلها شي لأربع ثواني تختفي.
- الصفحة اللي ما تتحمّل أبد (بدون WebView2) ما تحبس شي: بعد 20 ثانية يرجع الماوس للأساس كالعادة.
- والصفحة اللي تخرب بعدين نفس الشي. ما فيه سكربت يشوف ضغطة زر وهي مع الصفحة، فتنسأل الصفحة مرتين في
  الثانية إذا هي لسا موجودة. بعد 10 ثواني بدون رد، أو دخول ما يخلص، تختفي الشاشة من
  نفسها.
