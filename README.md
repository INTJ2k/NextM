<p align="center"><img src="docs/banner.png" alt="NextM by AYMAN" width="100%"></p>

<p align="center"><b>Play together, host your own server, write your own scripts.</b></p>

NextM is a multiplayer launcher and server for PC, whole and open: the launcher, the engine, the server with its panel, and a complete roleplay server in Luau.

<p align="center">
  <img src="docs/home.png" alt="The launcher" width="49%">
  <img src="docs/host.png" alt="Hosting a server" width="49%">
</p>

## What is in here

| Folder | What it is |
| --- | --- |
| `launcher` | The launcher: links your game, joins servers, hosts one from your PC. English and Arabic |
| `engine` | The multiplayer engine: FasterMP 213 with NextM's changes |
| `server` | NextM-Server.exe and its panel in the browser |
| `scripts` | The roleplay server: characters, inventory, phone, police, homes, jobs, shops and more |
| `hub` | The server list and the updates |
| `site` | The website and the docs |
| `status` | A status page for a server |
| `tools` | Builds the docs, the releases and the apartment |

## Build it

You need Windows, [Rust](https://rustup.rs), [Node](https://nodejs.org) 24 or newer, and the C++ build tools of Visual Studio.

```powershell
.\build.ps1
```

The finished program is in `out\NextM`. Open `NextM.exe` there.

## Make it your own

Everything of yours goes in one file, [`your-settings.rs`](your-settings.rs): your site, your hub, your key and your Discord. Left as it is, hosting and joining by address still work, and the server list and the updates stay off.

## What is not in here

- No file and no picture of the game. Cars, clothes and gestures show a drawing or their name.
- No address, key or account of any server.
- The radio and the bank use NextM's plain menus.

## Licence

GPL-3.0-or-later, with the terms in [NOTICE](NOTICE): keep the credit **NextM by AYMAN**, say what you changed, and give a changed version another name. The engine and the scripts also hold the work of others, under their own licences.

Not connected to Rockstar Games or Take-Two Interactive.

---

<div dir="rtl">

## بالعربي

نيكست ام لانشر وسيرفر للعب الجماعي على البي سي، كامل ومفتوح: اللانشر والمحرك والسيرفر ولوحته وسيرفر رول بلاي جاهز.

<p align="center"><img src="docs/home-ar.png" alt="اللانشر بالعربي" width="80%"></p>

### وش فيه؟

| المجلد | وش هو |
| --- | --- |
| `launcher` | اللانشر: يربط لعبتك، يدخلك السيرفرات، ويشغّل سيرفرك من جهازك |
| `engine` | محرك اللعب الجماعي |
| `server` | برنامج السيرفر ولوحة التحكم بالمتصفح |
| `scripts` | سيرفر الرول بلاي: شخصيات وشنطة وجوال وشرطة وبيوت ووظايف ومحلات |
| `hub` | قائمة السيرفرات والتحديثات |
| `site` | الموقع والشروحات |
| `status` | صفحة حالة السيرفر |
| `tools` | أدوات تبني الشروحات والإصدارات والشقة |

### كيف أبنيه؟

ركّب الأدوات الثلاث المكتوبة فوق، وافتح المجلد بالباورشل وشغّل:

</div>

```powershell
.\build.ps1
```

<div dir="rtl">

البرنامج يطلع لك جاهز داخل مجلد `out`.

### كيف أخليه باسمي؟

كل شي يخصك بملف واحد: [`your-settings.rs`](your-settings.rs). تحط فيه موقعك ومفتاحك والديسكورد حقك. وإذا خليته مثل ما هو، الاستضافة والدخول بالعنوان يشتغلون عادي.

### وش اللي مو موجود؟

- ما فيه أي ملف أو صورة من اللعبة. السيارات والملابس والحركات تطلع برسمة أو باسمها.
- ما فيه أي عنوان أو مفتاح أو حساب لأي سيرفر.
- الراديو والبنك بالقوائم العادية.

### الحقوق

تقدر تستخدمه وتعدل عليه، بشرط تخلي حقوق **AYMAN** مكتوبة، وتوضح وش غيّرت، وتسمي نسختك باسم ثاني. الشروط كاملة بملف [NOTICE](NOTICE).

المشروع ما له علاقة بروكستار ولا تيك تو.

</div>
