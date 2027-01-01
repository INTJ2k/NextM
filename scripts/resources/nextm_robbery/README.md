# nextm_robbery

Robberies for NextM servers. The game's own shop robberies are NextM's: the police on duty get the alarm and a mark on
their map, and the cash the game gives the robber becomes marked bills that a fence buys. Needs `nextm_core`, and
`ambient = true` with `block_shops = false` in `server.toml`.

NextM's own scripted hold-ups (stores, pawn shops, jewellers and banks with registers, cases, safes and vaults) are off by
default: `holdups = true` in `config.luau`.

Settings, the kinds of robbery and every text are in `config.luau`.
[Documentation](../../docs/addons/nextm_robbery.md)
