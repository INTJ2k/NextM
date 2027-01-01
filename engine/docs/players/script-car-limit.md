# When cars stop spawning: the script-car limit

The game counts the cars a script makes and stops at 100. FasterMP makes
every car copy through that path, so on a busy server a player's game can
run out of car copies: other players' cars, staff spawns or script cars stop
appearing, with no clear error. This page is how to measure it and what to
report. It needs a build that includes the `carcount` diagnostic; if the
command is unknown, your build does not have it yet.

This is a limit in each player's game, not a server setting. A server owner
cannot raise it for players from `server.toml`; the diagnostic and the
optional pool raise below run on the player's own machine.

## First check: `carcount status`

Open the FasterMP console (F9) and run:

```text
carcount status
```

Bare `carcount` does the same thing. The command does nothing until typed
and holds no state before then. A server can keep the console's car tools
for its admins or turn them off, in which case the console says so in one
line; ask the owner for a tester with access instead of working around it.

The status line looks like this (numbers will differ):

```text
carcount status: sig=ok directcars=on pop7=87 in_flight=1 pop6=12 prot=99/500 veh_pool=180/256 (free 76) drawables=... record_pool=... p_aade0=... g_99aad78=... job=[idle]
```

What the parts mean:

- `sig=ok`: the game build matches what the diagnostic expects.
  `sig=UNSUPPORTED (...)` means it does not; include the whole line in a
  report and do not trust the rest.
- `directcars=on/off`: whether queued vehicle creation is available.
- `pop7`: cars in the counted script type. This is the counter that stops
  at 100, so a value at or near 100 while cars fail to appear is the limit
  itself.
- `pop6`: cars in the uncounted permanent type. Test cars the diagnostic
  converts land here.
- `in_flight`: car requests still being built.
- `prot=used/cap`: the protected list that keeps cars from ambient culling.
- Each pool (`veh_pool`, `drawables`, `record_pool`, `p_aade0`, `p_ab7a8`,
  `p_aada8` and the `g_...` gate pools) prints `used/capacity (free n)`.
  A `?` means that pool could not be read.
- `job=[...]`: what the diagnostic itself is doing; `idle` when it is not
  running a test.

The diagnostic's own test spawns refuse to start or stop early rather than
run a pool dry: they keep at least 40 free in `veh_pool`, 24 free in
`drawables`, `record_pool`, the three `p_...` component pools and the gate
pools, and 96 free in `g_99aad78`. Those floors are for the test commands,
not a promise about normal play, but a pool sitting under its floor in a
status line is worth reporting.

Do not run `carcount one`, `stress` or `live` on a live busy server to
"check": they create real test cars around you. `carcount clean` deletes
every car the command made. Leave test spawns to a tester on a test server
or an empty area, and use `status` for live reports.

## Optional: raise the pools at startup

There is a default-off startup pool raise. It does not change the 100
counter; it makes the component and gate pools behind car creation larger
before the game creates them, so more mod cars fit. In one-game testing
(no multiplayer) it fit about 234 to 237 mod cars with the safety floors
above. That is a test result, not a promise for a busy server.

To try it, before launching the game, create `raise-car-pools.txt` in the
mod's data folder. With the bundled host that is normally
`%LOCALAPPDATA%\larp\mods-data\sixm` (the same folder
[troubleshooting](troubleshooting.md#reporting) points at for settings).
The file's contents choose the level:

- Absent: off. Nothing is changed.
- Empty, or the word `all`: raise the three component pools and the
  vehicle gate pools. One gate pool stays at the game's 300 on purpose;
  raising it crashed the game in testing.
- `3`: raise only the three component pools.
- Anything else: refused, nothing changed, and the log says why.

The file is read once at startup, so restart the game after creating,
changing or removing it. The log prints a `carcount pool_raise:` line at
launch saying whether it is off, applied or refused. If the game crashes
or behaves worse with the marker present, remove the file, restart, and
report both runs; that comparison is the useful part.

Each player who wants the raise needs the file on their own machine. An
owner can ask testers to try it, but cannot switch it on for everyone from
the server.

One part needs no switch: abandoned car requests are cancelled instead of
holding pool slots, whenever the game's queue matches what the fix expects.
There is nothing to configure for that.

## What to report

When cars stop spawning on a busy server, a report with these parts lets a
developer tell the 100 limit apart from a pool running dry or a leak:

- FasterMP build, runner and game version, and roughly how many players
  were online.
- Whether `raise-car-pools.txt` was absent, empty/`all`, or `3`.
- The full `carcount status` line from when cars were failing, and another
  after leaving the area or after the server emptied, so pools returning
  to baseline (or not) is visible.
- What stopped appearing: other players' cars, staff spawns, script cars,
  or all of them, and whether it recovered on its own.
- The `carcount pool_raise:` log line from launch, and any crash files.
  Logs are in `%LOCALAPPDATA%\larp\logs` with the bundled host; see
  [troubleshooting](troubleshooting.md#reporting) for the other paths and
  what to remove before sharing.

See [commands](commands.md) for the rest of the console, including the
other `carcount` test commands and who may run them.
