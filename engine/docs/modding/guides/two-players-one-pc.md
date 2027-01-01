# Test with two players on one PC

If you need two players to test something but you've only got one PC, you can run a second copy
of the game on the same PC and join both to your local server. Bots can join a server too, but they
don't actually run the game, so there's no client scripts, no UI and nothing on screen, and you
never see what the other player sees.

With a real second game you can check things like whether player B sees player A's car, animation,
prop or name tag, menus, HUD and phone running in both games at once, two-player stuff like
trading, cuffing or giving items, and what someone who joins late sees of the world.

I tested this on 2026-12-20 with the VODKA runner, both games joined one local server with
different keys, both had the server's UI up and both held 30 fps.

## Can my PC handle it?

Memory is pretty much the only real problem. One game in the world takes about 18 GB of memory
(RAM plus page file), and both together hit about 54 GB on my end.

- **32 GB of RAM or more:** you're good, a normal page file is fine.
- **16 GB:** it works but it's on the edge, raise the page file to 40-48 GB and close everything else.
- **Less than 16 GB:** I wouldn't.

I ran it on 15 GB of RAM with a 40 GB page file, both games warned about low memory but they held
the whole time. Open a browser with a bunch of tabs though and one of them crashes.

To see how much room you've got, paste this in PowerShell with the first game already running,
you want about 18 GB or more:

```powershell
$o = Get-CimInstance Win32_OperatingSystem; '{0:N1} GB free' -f ($o.FreeVirtualMemory / 1MB)
```

To raise the page file: **Settings > System > About > Advanced system settings > Performance
Settings > Advanced > Virtual memory: Change**. Untick automatic, pick the drive, choose a custom
size (for example 16384 MB initial, 49152 MB maximum), click **Set** and restart.

## Set it up once

The steps say the runner is in `C:\Games\VODKA`, just swap in your own folder. You only do this
part once.

1. **Copy the runner folder.** Copy `C:\Games\VODKA` to `C:\Games\VODKA2` (about 400 MB). If the
   copy has a `scripts` folder with your own game scripts, empty it in the copy, or both games run
   them. Copy it again after every FasterMP update so both games have the same `mods\sixm.dll`.
2. **Make the second player's folders.** Create `C:\Games\VODKA2-data\Local\larp\mods-data\sixm`
   and `C:\Games\VODKA2-data\data`. Don't copy your `identity.key` in there, the second game makes
   its own key the first time it starts. That's the whole trick really, if two games join with the
   same key the server just kicks the first one.
3. **Tell it which server to join.** In that `sixm` folder, make four text files, each holding one
   line:

   | File | Holds |
   |---|---|
   | `last-server.txt` | your server's address, for example `127.0.0.1:30120` |
   | `last-server-mode.txt` | `free` |
   | `start-mode.txt` | `free` |
   | `name.txt` | the second player's name, for example `SecondPlayer` |

   With these, the second game joins the server by itself when it starts.
4. **Save the start script.** Save the script below as `start-second.ps1`. Change the two folders
   on its first lines if yours are different.

```powershell
$Runner  = 'C:\Games\VODKA2'        # the copied runner folder
$Profile = 'C:\Games\VODKA2-data'   # the second player's folders

# The game and shader cache folders, from the launcher's own settings
$cfg   = Get-Content "$env:APPDATA\app.skuza.vodka\launcher-config.json" -Raw | ConvertFrom-Json
$game  = Get-ChildItem $cfg.paths.gameDir -Filter 'game_*master.exe' | Select-Object -First 1
$cache = $cfg.paths.cacheDir
if (-not $cache) { $cache = "$env:LOCALAPPDATA\larp\cache" }

$env:LOCALAPPDATA        = "$Profile\Local"   # its own key, name and last server
$env:LARP_DATA_DIR       = "$Profile\data"    # its own saves and settings
$env:LARP_CACHE_DIR      = $cache             # shares the first game's shader cache
$env:LARP_LAZY_PIPELINES = '1'                # don't rebuild every shader at start
$env:LARP_RESOLUTION     = '1280x720'         # a smaller window
$env:SIXM_HOST_LOG       = "$Runner\mods\sixm-host.log"

Start-Process -FilePath "$Runner\vodka.exe" -WorkingDirectory $Runner `
  -ArgumentList 'run', $game.FullName, '--execute', '--console', 'series-s', '--', '-skipToIIS'
```

These settings only count for the game this script starts, so your first game isn't touched. The
`run` arguments are the ones I tested with, if your launcher starts the game with different ones
use those.

Don't skip `LARP_LAZY_PIPELINES` though. Without it a game started when memory is tight rebuilds
its 100k or so shaders on one worker, and after a minute mine was at 6 %. With it the second game
was in the server about 80 seconds after launch.

## Each time you test

1. Start your local test server.
2. Start the first game from the launcher, as usual, and let it load into the world.
3. Right-click `start-second.ps1` and choose **Run with PowerShell**. A second, smaller game
   window opens.
4. The second game sits on its first screen waiting for a key, so click its window and press
   **Shift**. It joins your server by itself from there.

You know it worked when your server's player list shows two players, like `#1 PlayerOne` and
`#2 SecondPlayer`, and each game can see the other player and their name tag.

The second player is brand new to your server so it gets whatever new players get, on most RP
servers that's the character creator, just make a character in that window. I'd give it a name
that's obviously a test account so its character and saves are easy to find and wipe later.

To close it just hit the **X** on the second window (or **Alt+F4**), that's the game's own quit so
the server sees a clean leave. Close it before you copy the runner folder again too.

## If something goes wrong

| What you see | What to do |
|---|---|
| The first game is kicked when the second joins | Both games used the same key. Check that you didn't copy `identity.key` into the second player's folder, and that you started the second game with the script. |
| The second game sits at a few percent on start | It's rebuilding every shader, check that the script sets `LARP_LAZY_PIPELINES`. |
| The second game stays on its first screen | It's waiting for a key, click its window and press Shift. |
| It opens the menu instead of joining | `last-server.txt` is missing from its `sixm` folder or holds the wrong address. |
| A game crashes, or both warn about low memory | You're out of room, close other stuff and raise the page file. |
| Copying the runner folder fails | The second game still has files open, close it first. |
| What you type in the F9 console ends up in the character form | The console doesn't open over the new character screen, finish the character first. |
| Something happens twice | Both games are using the same `scripts` folder, empty the copy's one. |
