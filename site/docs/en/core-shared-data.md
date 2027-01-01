# Shared data

`NextM.shared` is what exists on the server: jobs, gangs, items, staff groups and a few settings. It is there
on both sides. Read it, don't change it: your changes would stay in your copy.

On the server it is empty until the [`ready`](/docs/core-server-events#ready) event. In the player's game it
arrives together with the character ([`playerLoaded`](/docs/core-client-events#playerloaded)). It follows what
other resources add later.

```lua
NextM.on("ready", function()
	for name, job in NextM.shared.jobs do
		print(name, job.label, #job.grades)
	end
end)
```

Every player's game receives all of this, salaries and staff groups included.

## NextM.shared.jobs

By name: `{name, label, type, society, defaultDuty, offDutyPay, grades}`. `grades` is a list of
`{level, name, label, salary, isBoss}`. Grades count from 0 and lists from 1: grade 0 is `grades[1]`.

## NextM.shared.gangs

By name: `{name, label, grades}`, with grades as above, without a salary.

## NextM.shared.items

By name: `{name, label, weight, description, stack, holds, usable, weapon}`. `holds` is there for a [bag](/docs/core-inventory#bags).

```lua
local function label_of(name)
	local item = NextM.shared.items[name]
	return item and item.label or name
end
```

## NextM.shared.groups

Staff groups by name: `{name, label, level, permissions}`. `level` counts from 1, the lowest.

## NextM.shared.config

| Field | What it is |
|---|---|
| `currency` | The sign in front of amounts |
| `locale` | The language of the core, such as `"en"` |
| `accounts` | `{"cash", "bank", "dirty"}` |
| `keys` | The server's [keys](/docs/core-config-main#keys), by the same names, such as `keys.interact` |
| `theme` | The owner's [theme](/docs/core-config-main#theme), for a page of yours to follow |
| `interaction` | `"native"` or `"menus"`: [what shows the actions](/docs/core-interaction), the owner's `Config.interaction` |
| `markers` | The owner's marks on the ground at places, `{enabled, distance, kind, colour, scale}`, for marks of yours to look the same |

## Other fields of NextM

| Field | What it is |
|---|---|
| `NextM.version` | The version of the SDK, `"1.1.2"` |
| `NextM.resource` | The name of your resource |
| `NextM.isReady` | Server: `true` once the core has answered. Game: `true` once a character has been loaded |
