# FasterMP on Linux with PengVIn (experimental)

[PengVIn](https://github.com/LloydNicholson/PengVIn) runs the game natively on Linux (no Wine or Proton) and loads native
Linux mods. FasterMP ships a build for it: `fastermp-pengvin-linux-x64.tar.gz` on the release page.

**Experimental.** It has been tried on a public server: joined, seen by other players, killed by one,
respawned, teleported to players. Tell us on the issue tracker or in the bug-reports channel what happened
for you (see [what to send](#what-to-send-us)). VODKA under Proton keeps working as before
([getting started](getting-started.md)).

It needs a PengVIn build that loads mods at ABI 1.4 (the overlay, mouse and programs tables).

| Works | Not on Linux yet |
|---|---|
| Joining a server, other players and their cars, chat, server scripts | |
| The console (F9), the spawn menu (F3), the server browser (F8), the mouse in them, voice chat | |
| FasterMP's own panes and servers' web-page menus (phones, F5 menus, HUDs), with WebKitGTK installed ([below](#server-menus-web-pages)) | Typing with an input method (IME) in those pages |
| Commands through the control file (below) | IPv6-only servers, port mapping, nearby servers |
| Keyboard and gamepad through PengVIn | Your own model files, crash places, Discord status |

PengVIn keeps the game itself offline. FasterMP's network goes through `fastermp-link`, a small program
beside `libsixm.so` that PengVIn starts with the network (`network = true` in `mod.toml`): it only moves
bytes and looks names up, while the encryption and your identity stay in the game.

## Install

1. In PengVIn's Launcher, open **Mods** and pick a mods folder if you have none (the default is
   `~/.local/share/PengVIn/mods`).
2. Unpack the download into that folder. You get a `fastermp` folder with `mod.toml`, `libsixm.so`,
   `fastermp-link`, `sixm-nui-host` (the browser for servers' menus) and this guide as `README.md`:
   ```sh
   tar -xzf fastermp-pengvin-linux-x64.tar.gz -C ~/.local/share/PengVIn/mods
   ```
3. In **Mods**, switch **FasterMP** on (new mods start off), then start the game. If the executable is incompatible,
   FasterMP logs the mismatch and stops.

## Server menus (web pages)

Many servers draw their menus as web pages (FiveM's NUI: a phone, an F5 menu, a HUD). On Linux FasterMP
shows them with **WebKitGTK**, which most desktops already have. If yours doesn't, FasterMP says so once
on screen when a server's page first loads; install it and restart the game:

| Distribution | Install |
|---|---|
| Ubuntu, Debian, Linux Mint, Pop!_OS | `sudo apt install libwebkit2gtk-4.1-0` |
| Fedora | `sudo dnf install webkit2gtk4.1` |
| Arch, Manjaro, EndeavourOS | `sudo pacman -S webkit2gtk-4.1` |
| SteamOS (Steam Deck, desktop mode) | `sudo steamos-readonly disable`, `sudo pacman-key --init`, `sudo pacman-key --populate archlinux holo`, `sudo pacman -S webkit2gtk-4.1`, `sudo steamos-readonly enable` (a SteamOS update may remove it again) |
| openSUSE | `sudo zypper install libwebkit2gtk-4_1-0` |

Older systems with only `libwebkit2gtk-4.0` work too. The pages run in `sixm-nui-host`, a program beside
`libsixm.so` that PengVIn starts; it has no network. Click and type in a page as on Windows; `nui release`
in the console (F9) gives the mouse and keys back if a page keeps them. `nui status` there says what the
browser is doing, and its lines in `fastermp.log` start with `nui helper:`.

## Joining a server

Press **F8** for the server browser, or **F9** for the console and `servers`, then `join <number>`. If
a desktop shortcut takes F9, Ctrl+Shift+F8 opens the console too.

Without the menus, you can give FasterMP its commands through a file. Its folder is
`<mods folder>/.pengvin/data/fastermp/`. Once you are in the world, write a command into `sixm-control.txt`
there, the same commands as the console's ([all commands](commands.md)):

```sh
cd ~/.local/share/PengVIn/mods/.pengvin/data/fastermp
echo "sixm connect 203.0.113.5:30120" >> sixm-control.txt
```

FasterMP runs every line within a second and removes the file. Its answers go to `sixm-control.log` beside
it. `sixm servers` lists the servers, `sixm join <number>` joins one, and `sixm disconnect` leaves.

## If something goes wrong

- **Turn FasterMP off without uninstalling it:** start PengVIn with `SIXM_PENGVIN=0`, or switch the mod off in **Mods**.
- **It crashes as the world loads:** start with `SIXM_LINUX_PATCHES=0`. FasterMP then changes none of the
  game's code (some features stay off), which tells us whether a code change caused it.
- FasterMP's log is PengVIn's log for the mod: `<mods folder>/.pengvin/logs/fastermp.log`.

## What to send us

Your distribution and GPU, PengVIn's version, `fastermp.log`, `sixm-control.log`, and what you did. Remove
your name and addresses from the logs first. Don't send `sixm-control.txt` or anything else from the data
folder: it holds your FasterMP identity key.
