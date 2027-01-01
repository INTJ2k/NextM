# قاعدة البيانات

NextM ما يحتاج سيرفر قاعدة بيانات. المنصة تعطي كل resource ملف خاص، وكل شي يعرفه NextM في ملف واحد:
`data/db/nextm_core.db`، في مجلد سيرفرك. ينسوي في أول تشغيل ويتحدث من
نفسه لما تحتاج نسخة جديدة.

## وش ينحفظ، ومتى

| | |
|---|---|
| الفلوس، الأغراض، الوظايف، العصابات، بيانات الشخصيات، السيارات، الأماكن، الحسابات المشتركة | على طول، كل ما تتغير |
| مكان وقوف اللاعب | لما يطلع، وكل `saveSeconds` |
| الجوع والعطش | مع باقي الشخصية، كل دقيقة |

الأشياء اللي تصير مع بعض تنحفظ مع بعض. إذا انقتل السيرفر، ممكن يضيع آخر جزء من الثانية،
لكن ما يضيع نص شي أبداً: يا طرفين الدفعة فيها، يا ولا واحد.

إذا رفض القرص يحفظ، الكونسول يقول `CAN'T SAVE` وNextM يحاول من جديد كل 5 ثواني. ما يضيع
شي دام السيرفر شغال: افحص القرص. [`/nextm`](/docs/core-commands#nextm) يعرض هل الحفظ شغال و
كم تغيير ينتظر.

النسخ الاحتياطي أمر من المنصة: شوف
backups and updates.

## الجداول

للبحث، بأي برنامج يفتح ملفات SQLite. وقّف السيرفر أول، أو افتح نسخة احتياطية.

| الجدول | وش فيه |
|---|---|
| `nextm_users` | الأشخاص: مفتاحهم، اسمهم في المنصة، مجموعة الطاقم، أول وآخر زيارة |
| `nextm_characters` | الشخصيات: الأسماء، الوظيفة، العصابة، الموقع، metadata |
| `nextm_accounts` | الفلوس: سطر لكل شخصية وحساب |
| `nextm_transactions` | كل حركة فلوس: مين، كم، ليش، أي resource. تنحفظ `money.keepDays` يوم |
| `nextm_inventories` | الجيوب (`player:<citizen id>`) والمخازن |
| `nextm_vehicles` | أوراق السيارات |
| `nextm_places` | الأماكن المحطوطة بـ `/place` |
| `nextm_societies` | الحسابات المشتركة |
| `nextm_meta` | نسخة هالجداول، ونقطة البداية المحطوطة بـ `/setspawn` |

لا تكتب فيها والسيرفر شغال: NextM يشتغل من ذاكرته وبيكتب فوق كلامك.

**ترجيع شخصية محذوفة.** هي مخفية، مو ممسوحة. والسيرفر واقف:

```sql
UPDATE nextm_characters SET deleted_at = NULL WHERE citizenid = 'K7RM2QXA';
```

## PostgreSQL

::: warning لسه مو في build منشور للمنصة
المنصة تحفظ بياناتها في ملفات SQLite. وNextM جاهز لـ
PostgreSQL: هالقسم للنسخة اللي تدعمه.
:::

للسيرفرات اللي تشغل PostgreSQL أصلاً، أو تبي نسخه الاحتياطية وأدواته. في `server.toml` حق السيرفر:

```text
[database]
url = "postgres://nextm:password@localhost/nextm"
```

ما يتغير شي في NextM. يسأل المنصة أي قاعدة بيانات عندها، ويسوي جداوله هناك، في الـ schema `res_nextm_core`.
عشان تشوفها: `SET search_path TO res_nextm_core;`.

- **السيرفر الموجود يبدأ فاضي هناك.** ما فيه شي ينقل بيانات ملف SQLite لسه.
- الجداول نفسها، مع عمود زيادة: `nextm_transactions.seq`، ترتيب الأسطر.
- خذ النسخ الاحتياطية بـ `pg_dump`.

## بياناتك أنت

resource ثاني ما يقدر يفتح ملف NextM. السكربت عنده ثلاث أماكن للي يبي يحفظه:

| وش | وين |
|---|---|
| كم قيمة عن شخصية | [`player:setMeta`](/docs/core-server-player#setmeta) |
| قائمة، سجل، شي تدور فيه | `db` حق المنصة، ملف خاص فيك |
| كم إعداد | `store.get` و`store.set` حق المنصة |

في جداولك، استخدم `player.citizenid` كمفتاح. ودايم مرر القيم منفصلة عن الـ SQL، لا تلصقها
داخله أبداً:

```lua
db.run("CREATE TABLE IF NOT EXISTS catches(citizenid TEXT, weight INTEGER, at INTEGER)")

local function remember(player, weight)
	db.run("INSERT INTO catches VALUES(?, ?, ?)", { player.citizenid, weight, os.time() }, function(_, problem)
		if problem then
			print("catch not saved: " .. problem)
		end
	end)
end

-- تنتظر. أثقل صيدة له، أو nil.
local function best(player)
	return NextM.await(function(resolve)
		db.scalar("SELECT max(weight) FROM catches WHERE citizenid = ?", { player.citizenid }, resolve)
	end)
end
```

`db.scalar.await` وأمثالها تخص threads المنصة نفسها (`db.thread`). داخل `NextM.thread` و
كل شي يناديه NextM، استخدم `NextM.await` مثل فوق.
