# رتب الطاقم

الملف `resources/nextm_core/config/permissions.luau`. `Config.groups` هي قائمة رتب الطاقم، الأقل
أول. كل رتبة لها صلاحياتها وصلاحيات كل الرتب اللي قبلها.

```lua
Config.groups = {
	{ name = "user", label = "Player", permissions = {} },
	{ name = "mod", label = "Moderator", permissions = { "command.revive", "command.heal", "command.tpto" } },
	{ name = "admin", label = "Admin", permissions = { "command.*" } },
	{ name = "owner", label = "Owner", permissions = { "*" } },
}
```

## الإعدادات

| في الرتبة | النوع | وش يسوي |
|---|---|---|
| `name` | string | اللي تستخدمه الأوامر والسكربتات |
| `label` | string | اللي يقراه الناس |
| `permissions` | list | وش تضيف الرتبة |

## الرتب الافتراضية

| الرتبة | وش تضيف |
|---|---|
| `user` | ولا شيء. كل لاعب جديد ياخذ أول رتبة في القائمة |
| `helper` | `/playerinfo`، `/revive`، `/heal`، `/tpto`، `/admin` |
| `mod` | `/tphere`، `/tpcoords`، `/wp`، `/broadcast`، `/openinv`، `/vehicleinfo`، `/impound`، `/repair`، `/dv`، `/freeze`، `/dm`، و[`/uncuff`](/docs/nextm_jobs) من أي مكان، بدون ما يكون شرطي |
| `admin` | `"command.*"`: كل أوامر الطاقم، و`"admin.*"`: أسطر `/admin` اللي ما لها أمر |
| `owner` | `"*"`: كل شيء |

## الصلاحيات

- صلاحية الأمر هي `command.` ومعها اسمه: `"command.setjob"`.
- `"command.*"` تغطي كل اسم يبدأ بـ `command.`. و`"*"` تغطي كل شيء.
- ثلاثة أسطر في [`/admin`](/docs/core-commands#admin) ما لها أمر، ولها صلاحية خاصة: `admin.kick`،
  و`admin.world` (الوقت والطقس والزحمة) و`admin.log` (سجل الطاقم).
- السكربتات تقدر تطلب أسماء خاصة فيها، بـ [`player:can("vault.open")`](/docs/core-server-player#can). عط هذا
  الاسم لرتبة هنا.

## إعطاء رتبة

`/setgroup <player> <group>`، من اللعبة أو من الكونسول. ما أحد يقدر يعطي رتبة أعلى من رتبته.

أدمن السيرفر نفسه (`admin add` في الكونسول) يقدرون يسوون كل شيء، مهما كانت رتبتهم، طول ما هم
أدمن.
