# العصابات

الملف `resources/nextm_core/config/gangs.luau`. `Config.gangs` يشتغل مثل [الوظائف](/docs/core-config-jobs)، بدون راتب
ولا دوام ولا نوع. والسكربت يقدر يضيف وحدة بـ [`NextM.registerGang`](/docs/core-server-functions#registergang).

```lua
Config.gangs.dockers = {
	label = "Dockers",
	grades = {
		{ name = "member", label = "Member" },
		{ name = "boss", label = "Boss", isBoss = true },
	},
}
```

حط أسطر مثل هذي في آخر الملف، أو اكتب نفس الشيء داخل القائمة.

## الإعدادات

| في العصابة | النوع | وش يسوي |
|---|---|---|
| `label` | string | اللي يقراه اللاعبين |
| `grades` | list | الرتب، الأقل أول: `name`، `label`، `isBoss` |

العصابة `none` لازم تبقى: معناها "بدون عصابة". فيه مثالين موجودين، `causeway` و`saltwater`. غير أسماءهم
أو شيلهم.

## العصابة وش فايدتها

`/setgang <player> <gang> [grade]` يحط شخص في عصابة. الأماكن اللي فيها إعداد `gang`
[تكون لأعضائها بس](/docs/core-places#settings-any-place-can-have). ما فيه شيء ثاني يستخدم العصابات إلى الحين، و
`isBoss` ما يفتح لهم شيء.
