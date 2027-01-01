# nextm_weather

The time and the weather of the whole server, for the staff: a page with a slider for the time, nine kinds of weather, and a
storm to announce a restart. It also makes the weather change by itself. Everyone in the city sees the same.

It needs [`nextm_core`](/docs/core-overview), and nothing else to set up: start it, and the weather changes by itself.

## Commands

### /weather

```text
/weather [kind] [now]
```

Alone, it opens the page **Weather & Time**. In the server's window it writes the time and the weather instead.

With a kind, it changes the weather at once, without the page: `sunny`, `clear`, `clouds`, `overcast`, `fog`, `drizzle`,
`rain`, `thunder` or `hurricane`. The weather then stays like that. `/weather cycle` lets it change by itself again. With
`now` it changes from one moment to the next, not little by little.

**Who may:** staff with the permission `admin.world` (from Admin), and the server's own admins

**Example:** `/weather rain now`

### /time

```text
/time [HH:MM | freeze | run]
```

Alone, it opens the same page. With a time, it sets the clock. `/time freeze` stops the clock, `/time run` lets it go on.

**Who may:** staff with the permission `admin.world` (from Admin), and the server's own admins

**Example:** `/time 21:30`

## The page

Open it with `/weather`, `/time`, or `/admin`, **World**, the first line. Esc closes it.

| On the page | What it does |
|---|---|
| The slider | The time to set |
| The nine kinds | The weather to set |
| Freeze time | The clock stands still |
| 24 hour clock | How the page writes the time. Only for you |
| Dynamic weather | The weather changes by itself |
| Real time | The city follows the real clock, `utc` hours ahead of UTC. The slider is off then |
| Instant time, Instant weather | The change comes at once, not little by little |
| Restart storm | [A storm that announces a restart](#the-restart-storm) |
| **Change** | Does it now, for everyone. It isn't kept through a restart |
| **Save** | Does it now, and keeps it through restarts |

Nothing changes until you press **Change** or **Save**.

1. Open the page and choose the time and the weather.
2. Press **Change** to try it.
3. Press **Save** if the server should start like that from now on.

## The restart storm

Turn on **Restart storm** and press **Change**: a hurricane comes over the city, and everyone reads *Storm warning: the server
restarts in 2 minutes*, then again at each moment of `remind`.

**It doesn't restart the server.** You do that yourself, when the time is up. If the server isn't restarted, the storm ends by
itself 10 minutes later and the weather from before comes back. To stop it earlier, turn the switch off and press **Change**.
A storm is never saved.

While it lasts, `/weather` with a kind is refused, and says to turn the storm off first.

## Configuration

`resources/nextm_weather/config.luau`. After a change: `restart nextm_weather`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `permission` | string | `"admin.world"` | The [permission](/docs/core-config-groups) for the page and the commands |
| `minute` | number | `nil` | Real milliseconds in one minute of the game. `nil`: as `server.toml` says, or `2000` where that is 0 |
| `slide` | number | `5` | Seconds that a change of the time takes, unless it is instant |
| `every` | number | `25` | Dynamic weather: real minutes between two changes |
| `chance.rain` | number | `5` | Percent, at each change, that rain or a drizzle comes |
| `chance.thunder` | number | `1` | Percent that a thunderstorm comes |
| `chance.fog` | number | `3` | Percent that fog comes |
| `calm` | list | `{ "sunny", "clear", "clouds", "overcast" }` | The rest of the time: one step on or back in this list |
| `utc` | number | `3` | Real time: hours ahead of UTC. 3 is Saudi Arabia |
| `storm` | number | `120` | Restart storm: seconds from the first warning to the restart |
| `remind` | list | `{ 120, 60, 30, 10 }` | Seconds left at which everyone is told |

For more rain, raise `chance.rain`. For none by itself, set `rain`, `thunder` and `fog` to `0`.

## Good to know

- Before the first **Save**, the server starts with the time of `server.toml` and dynamic weather. After it, it starts with what
  you saved, and goes on from the time where it was.
- Choosing a kind with `/weather` turns dynamic weather off, and `/time` with a time turns real time off.
- Every change is a line in the server's window: who, and what.
- The page and its messages are in English. There is no `locale` here.
- There are no places to put down, no items, and no functions for other scripts.
