# NextM engine

NextM's multiplayer engine is FasterMP (previously SixM) build 213 (commit d590cac)
(https://git.gtahub.st/FasterMP/FasterMP), GPL-3.0-or-later, built from source by NextM.
Parts of FasterMP are ported from GotTwoApples by TideOPL; see FasterMP's third-party notices.

What NextM changed:
1. mods/sixm/src/update.rs, update_server.rs: no self-update, and no server can switch the
   game to another build. NextM installs each version itself.
2. crates/larp-net/src/update.rs, list.rs: the upstream release and server-list addresses are
   replaced by an address that reaches nothing (nextm.invalid).
3. mods/sixm/src/crash.rs, counts.rs: no diagnostics, stats or crash receipts are sent to game servers,
   and nothing about how a player uses it is counted or sent anywhere.
4. mods/sixm/src/menu.rs: F8 opens no server browser; servers are picked in NextM.
5. mods/sixm/src/ui/cover.rs: NextM's start screen over the game until the server shows its own;
   scripts get screen.uncover() and hud.metric().
6. mods/sixm/src/start_screen.rs: the game's "press A" start screen does not open on the way to a server.
7. mods/sixm/src/crashfix.rs, native_guards.rs: a fight whose fighter loses its part midway ends instead of crashing the game.
8. (gone: FasterMP now shows a face made in the game to the other players itself.)
9. mods/sixm/src/holding.rs, puppets.rs, ride.rs, car_keys.rs, resources.rs: ped.hold, ped.board, car.entering, car.locked_near
   and car.pick for scripts; a page opened with a weapon out leaves it out.
10. mods/sixm/src/gestures.rs, gesture_asks.rs: the prompt to kiss or hold hands is not offered.
11. mods/sixm/src/crashfix.rs, native_guards.rs: four more places where a body already gone crashed the game.
12. mods/sixm/src/start_screen.rs, puppets.rs, crashfix.rs, native_guards.rs: no "controller disconnected" screen on the way to
    a server; a player who went far off is shown there at once; one more crash place.
13. sixm_host.dll is built from this source and embedded in sixm.dll.

The changed source is this folder. CHANGED-FILES.md names every file that was changed or added.
