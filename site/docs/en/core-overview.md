# nextm_core

The framework itself. Every other resource of NextM, and every script you add, works through it.

## What it looks after

| | |
|---|---|
| People | Choosing, making and deleting characters. Where they stood, what they had, when they come back |
| Money | Cash, bank and dirty money, shared accounts of companies, salaries. Each movement is written down |
| Jobs, gangs, staff groups | With their grades, and what staff may do |
| [Inventory](/docs/core-inventory) | Pockets with slots and weight, stashes, giving, weapons as items |
| [Vehicles](/docs/core-vehicles) | Who owns what, plates, where it is, the impound |
| [Places](/docs/core-places) | Points on the map where a key does something |
| Body | Hunger, thirst, going down, the hospital |
| [Speedometer](/docs/core-speedometer) | What players see in a vehicle |
| [Interface](/docs/core-interface) | Everything players see, and menus for scripts |
| [Database](/docs/core-database) | Saving, so that nothing is lost or doubled even if the server is killed |

## How a script talks to it

A script never touches the core's files. It carries a copy of the SDK, `nextm.luau`, which gives it the global
`NextM`:

```lua
NextM.registerUsableItem("orange", function(player)
	player:notify("Sweet.")
end)
```

- [Server functions](/docs/core-server-functions), the [player object](/docs/core-server-player) and
  [server events](/docs/core-server-events)
- [Client functions](/docs/core-client-functions) and [client events](/docs/core-client-events)
- [Shared functions](/docs/core-shared-functions) and [shared data](/docs/core-shared-data)
- [Reasons](/docs/core-reasons): why a call was refused

## Changing it

Change the files in `config/` and `locales/`, not those in `server/`, `client/` and `ui/`: an update would put
them back, or leave you behind. If something can't be done from a script, open an issue: that is a gap in the
SDK.

## Starting order

There is none to look after. The other resources may start before or after the core, and the core may be
restarted while they run: they find each other again.
