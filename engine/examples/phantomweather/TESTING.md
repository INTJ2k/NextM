# How to test Phantom Weather

About 5 minutes, one player, nothing else needed.

1. FasterMP: this pull request's build or current `main`, on your own local
   server. It also runs on 197, but there it snows indoors too.
2. Copy `examples/phantomweather` into the server's `resources/`.
3. In the server console: `refresh`, then `start phantomweather`. It says
   `Phantom Weather v0.1.0 ready: ...`.
4. Join and make yourself admin: `admin add #1` in the console (`1` is your
   player number).

| # | Do this | This should happen |
|---|---|---|
| 1 | `/setweather snow now` | It snows, the air gets whiter, a bit of frost at the edges |
| 2 | Stand still and look around | The flakes stay in the world and don't stick to the screen |
| 3 | Drive fast | The flakes come at you |
| 4 | `/weatherui`, click every winter look | Each looks different. Blizzard is hard to see through |
| 5 | Move the four sliders | The snow changes while you drag |
| 6 | **Time**: click Night | It gets dark and the snow is dimmer |
| 7 | **My view**: Off, then High | The snow goes and comes back |
| 8 | **Esc** | The window closes and you can walk |
| 9 | Go indoors | On 197 it still snows. On newer builds it stops |
| 10 | Console: `weather rain` | The snow stops and it rains |

## Please look at these most

- Steps 2 and 3: does the snow move the right way?
- Your frames per second in a blizzard, and with My view on Off.
- Can you hear the wind?

If something is off, send the step number, a screenshot, and the server console
lines with `phantomweather`.
