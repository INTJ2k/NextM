# Database

NextM needs no database server. The platform gives each resource a file of its own, and everything NextM knows is in one:
`data/db/nextm_core.db`, in your server's folder. It is made at the first start and brought up to date by
itself when a new version needs it.

## What is saved, and when

| | |
|---|---|
| Money, items, jobs, gangs, data of characters, vehicles, places, shared accounts | At once, each time they change |
| Where a player stands | When they leave, and every `saveSeconds` |
| Hunger and thirst | With the rest of the character, each minute |

Things that happen together are saved together. If the server is killed, the last fraction of a second may be lost,
but never half of something: either both sides of a payment have it or neither does.

When the disk refuses to save, the console says `CAN'T SAVE` and NextM tries again every 5 seconds. Nothing is
lost as long as the server runs: check the disk. [`/nextm`](/docs/core-commands#nextm) shows whether saving works and
how many changes are waiting.

Backups are a command of the platform: see
backups and updates.

## The tables

For looking things up, with any program that opens SQLite files. Stop the server first, or open a backup.

| Table | What is in it |
|---|---|
| `nextm_users` | People: their key, name on the platform, staff group, first and last visit |
| `nextm_characters` | Characters: names, job, gang, position, metadata |
| `nextm_accounts` | Money: one line per character and account |
| `nextm_transactions` | Every movement of money: who, how much, why, which resource. Kept for `money.keepDays` days |
| `nextm_inventories` | Pockets (`player:<citizen id>`) and stashes |
| `nextm_vehicles` | Papers of vehicles |
| `nextm_places` | Places put down with `/place` |
| `nextm_societies` | Shared accounts |
| `nextm_meta` | The version of these tables, the starting point set with `/setspawn` |

Don't write in them while the server runs: NextM works from its memory and would write over you.

**Bringing back a deleted character.** It is hidden, not erased. With the server stopped:

```sql
UPDATE nextm_characters SET deleted_at = NULL WHERE citizenid = 'K7RM2QXA';
```

## PostgreSQL

::: warning Not in a released platform build yet
The platform keeps its data in SQLite files. NextM is ready for
PostgreSQL: this section is for the version that has it.
:::

For servers that already run PostgreSQL, or want its backups and tools. In the `server.toml` of the server:

```text
[database]
url = "postgres://nextm:password@localhost/nextm"
```

Nothing changes in NextM. It asks the platform which database it has, and makes its tables there, in the schema `res_nextm_core`.
To look at them: `SET search_path TO res_nextm_core;`.

- **An existing server starts empty there.** Nothing moves the data of the SQLite file yet.
- The tables are the same, with one column more: `nextm_transactions.seq`, the order of the lines.
- Back up with `pg_dump`.

## Your own data

Another resource can't open NextM's file. A script has three places for what it wants to keep:

| What | Where |
|---|---|
| A few values about a character | [`player:setMeta`](/docs/core-server-player#setmeta) |
| A list, a history, something to search | The platform's `db`, a file of your own |
| A handful of settings | The platform's `store.get` and `store.set` |

In your own tables, use `player.citizenid` as the key. Always give values apart from the SQL, never glued
into it:

```lua
db.run("CREATE TABLE IF NOT EXISTS catches(citizenid TEXT, weight INTEGER, at INTEGER)")

local function remember(player, weight)
	db.run("INSERT INTO catches VALUES(?, ?, ?)", { player.citizenid, weight, os.time() }, function(_, problem)
		if problem then
			print("catch not saved: " .. problem)
		end
	end)
end

-- Waits. Their heaviest catch, or nil.
local function best(player)
	return NextM.await(function(resolve)
		db.scalar("SELECT max(weight) FROM catches WHERE citizenid = ?", { player.citizenid }, resolve)
	end)
end
```

`db.scalar.await` and the like belong to the platform's own threads (`db.thread`). Inside `NextM.thread` and
everything NextM calls, use `NextM.await` as above.
