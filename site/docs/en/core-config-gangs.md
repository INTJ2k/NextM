# Gangs

The file `resources/nextm_core/config/gangs.luau`. `Config.gangs` works as [jobs](/docs/core-config-jobs) do, without salary,
duty or type. A script can add one with [`NextM.registerGang`](/docs/core-server-functions#registergang).

```lua
Config.gangs.dockers = {
	label = "Dockers",
	grades = {
		{ name = "member", label = "Member" },
		{ name = "boss", label = "Boss", isBoss = true },
	},
}
```

Put lines like these at the end of the file, or write the same thing inside the list.

## Settings

| In a gang | Type | What it does |
|---|---|---|
| `label` | string | What players read |
| `grades` | list | The grades, lowest first: `name`, `label`, `isBoss` |

The gang `none` must stay: it means "no gang". Two examples are there, `causeway` and `saltwater`. Rename them
or remove them.

## What a gang is for

`/setgang <player> <gang> [grade]` puts someone in one. Places with a `gang` setting
[are for its members only](/docs/core-places#settings-any-place-can-have). Nothing else uses gangs yet, and
`isBoss` opens nothing for them.
