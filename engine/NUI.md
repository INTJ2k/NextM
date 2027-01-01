# FasterMP browser UI (NUI)

Windows FasterMP clients built with the NUI helper can display transparent HTML, CSS
and JavaScript pages above the LARP game window, without changing the LARP binary.
The isolated helper uses the Microsoft Edge WebView2 Runtime. If it isn't
available, the game can keep running without browser panels; use F9 `nui status`
to check the last error. The existing native menus and regular scripts don't
require WebView2.

### Missing or old WebView2 (Windows)

Once a game session, before the first page, the mod reads the installed runtime
version from where Microsoft documents it (the EdgeUpdate client's `pv`, machine
or user) and logs it (`webview2: runtime ... found`). Runtimes older than
120.0.2210.55 (the first with `ICoreWebView2_22`, which the helper needs to keep
out-of-process subframes in a page's sandbox) count as missing. When it is
missing or old, the mod, on a thread of its own:

1. downloads Microsoft's Evergreen bootstrapper from
   `https://go.microsoft.com/fwlink/p/?LinkId=2124703` (HTTPS only) to a temp folder,
2. checks its Authenticode signature (WinVerifyTrust) and that the signer is
   Microsoft Corporation, and refuses to run it otherwise,
3. runs `MicrosoftEdgeWebview2Setup.exe /silent /install` (per user, no admin),
4. checks the version again and starts the browser helper.

The player sees one notice when it starts ("Menus need Microsoft WebView2:
installing it now...") and one when it ends: ready, or a link to
<https://developer.microsoft.com/microsoft-edge/webview2/> to install it by
hand. It is tried once a session. Put `no-webview2-install.txt` in the mod's
data folder, or set `SIXM_NO_WEBVIEW2_INSTALL=1`, to turn automatic installs off
(the player is then only told where to get it). Linux/PengVIn uses WebKitGTK and
is not affected.

## Add a page to a resource

```toml
client_scripts = ["client.luau"]
ui_page = "ui/index.html"
files = ["ui/index.html", "ui/main.css", "ui/main.js"]
```

List the entry and every asset explicitly. Build npm frontends into static
assets first. Client bundle files are capped at 6 MiB. Bundles larger than the
768 KiB inline allowance use their own stream. Binary assets cost extra in
transport; see the [transport limits](crates/larp-net/src/proto.rs).
Bundle dependencies locally; remote pages and CDN dependencies aren't supported.
External media and frames are a separate, player-approved exception described
below; they never replace the local `ui_page`.
No additional HTTP listener or network port is needed.

In `client.luau`:

```lua
RegisterNUICallback("save", function(data, cb)
    if type(data) ~= "table" or type(data.name) ~= "string" then
        cb({ ok = false, error = "Expected a name" })
        return
    end
    cb({ ok = true })
    SetNuiFocus(false, false)
end)

register_command("myui", function()
    SetNuiFocusKeepInput(false)
    SetNuiFocus(true, true)
    SendNUIMessage({ action = "open" })
end)
```

In the browser:

```js
window.addEventListener('message', ({ data }) => {
  if (data?.action === 'open') openPanel();
});

const response = await fetch('/save', {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ name: 'sample' }),
});
const result = await response.json();
```

Treat callback data as untrusted input. Reply once with `cb(...)`; a browser
callback isn't authority to change a server state. Validate on the server too.

**An empty Lua table reaches the page as `{}`, not `[]`** — Luau has one empty
table, so a list with no entries is sent as an object, and `data.rows.findIndex`
then throws `is not a function`. Guard arrays that came from Lua:
`const rows = Array.isArray(data.rows) ? data.rows : [];` (as the bundled
`chat/ui/chat.js` and `peds/ui/menu.js` do). A page error like that leaves the
screen as it was — put a `try`/`catch` around each message handler if the page
shows a "loading" state, so a bad payload is visible rather than stuck.
A FiveM resource (`fxmanifest.lua`) sends `[]` instead, as in FiveM.

`SetNuiFocus(keyboard, cursor)` gives an interactive page the active focus.
Call `SetNuiFocus(false, false)` to release it. Where the browser helper can
never start (a build without it, or no WebKitGTK on Linux) the focus is refused:
`false` and why. A page can still render a HUD
without requesting focus; use a transparent page background and hide your modal
in response to a close message. `SetNuiFocusKeepInput(true)` disables FasterMP's
explicit game-input block. It doesn't duplicate ordinary Windows keyboard input
from the browser into the game. An F9 console or native FasterMP menu takes priority
whenever it is open. F9 `nui release` clears resource focus. If the browser has the keyboard,
use Ctrl+Shift+F8 to give it back. Stopping the
resource or disconnecting removes the pane.

### One shared view, pages loaded on use

Every resource page is an iframe in one transparent browser view over the
game, each from an origin of its own (`https://sixmnui.r<pid>-<n>.localhost`),
so a page can't read or script another page or the view around it. There is
no fixed page limit (a safety bound of 64 pages loaded at once makes the least
recently used idle page unload first). Pages keep the FiveM interface: the
`message` event with `.data`, `fetch('https://<resource>/<route>')` or
`fetch('/route')`, and `GetParentResourceName()`.

A page is loaded when it is first used: `SendNUIMessage`, `SetNuiFocus(true,
…)`, `SetNuiVisible(true)` or `SetNuiRect(…)`. Messages sent before it has
loaded wait and arrive in order after the page's `load` event. `IsNuiReady()`
is true for a page that can take messages: loaded, or not loaded yet but ready
to be (it loads on use). It is false while a page loads, for a while after a
page failed, and before the browser has started.

A loaded page is unloaded again after 60 s left alone (no message, no focus,
not shown or placed) unless it is persistent. Change the time with
`nui-idle-seconds.txt` in the mod's data folder (`0` never unloads). A page is
persistent when:

- its resource calls `SetNuiPersistent(true)` (this also loads it now;
  `SetNuiPersistent(false)` lets it unload again), or the page has
  `<meta name="sixm-nui-persistent" content="true">`, which also loads it
  when the resource starts; or
- it is used as an overlay: given a message, shown or placed while it doesn't
  have focus, and without taking or losing focus within 3 s of that (a HUD, a
  phone told the player's data while closed). Messages that open or close a
  menu around `SetNuiFocus` don't count.

A page that was unloaded loads fresh: whatever it only had in memory is gone.
FasterMP tells the resource: the Luau event `nui_ready` fires when its page has
loaded, with `true` when an earlier copy was unloaded, and `nui_unloaded`
fires when it is unloaded, so a resource can send its state again:

```lua
on("nui_ready", function(reloaded)
    if reloaded then SendNUIMessage({ action = "setup", config = config }) end
end)
```

(With the FiveM layer, `AddEventHandler("nui_ready", ...)` does the same.)

`IsNuiReady()` is false while the page loads again, so a resource that waits
for it to turn true (and then sends what the page needs) keeps working as is.

The focused page takes the mouse and keyboard; every other page lets the mouse
through. If a page's renderer fails, the page is
unloaded, gives up input focus, and loads again when next used (after a short
wait; after five failures in a row it stays off until its resource restarts).
F9 `nui status` lists the pages registered, loaded and kept loaded.

### Showing, placing and keeping a page

Every page covers the whole game window by default, drawn above the pages
before it. Three functions change that for the calling resource's page; each
returns `true` when it was applied:

- `SetNuiVisible(visible)` hides the page (`false`) without unloading it, or
  shows it again (`true`, which also loads it). A hidden page still gets its
  messages; it isn't drawn and takes no input.
- `SetNuiRect(left, top, width, height, pinned)` puts the page in part of the
  window, in fractions of the window from 0 to 1 (`SetNuiRect(0.75, 0, 0.25,
  0.4)` is the top right corner; other numbers are refused). The rect is the page's viewport. With
  `pinned` true the page draws above every page that isn't pinned, even the
  focused one, but it still takes no input unless it has the focus.
  `SetNuiRect()` without numbers makes the page full-window again.
- `SetNuiPersistent(keep)` keeps the page loaded (`true`, which also loads it
  now) or lets it unload again when idle (`false`); see above.

```lua
-- A small HUD in the bottom left corner, always above menus.
SetNuiRect(0.01, 0.75, 0.2, 0.2, true)
SetNuiPersistent(true)
SendNUIMessage({ action = "hud", health = 100 })
```

`no-nui-stage.txt` in the mod's data folder gives each resource page a browser
view of its own again, as in earlier builds (at most 24 at once). The F9
console and the server browser always keep their own views. A page with
locally approved external destinations also gets a view of its own so another
resource cannot inherit its browser policy.

## External media and embeds

Pages are offline by default. A server may request public HTTPS destinations
under `[network.pages]`, but neither that setting nor metadata in a resource
bundle grants access. On first seeing a request, FasterMP's trusted F9 console
prints the connected server's 64-digit certificate fingerprint, the resource
name, every requested host and the warning that traffic originates from the
player's connection. The page's bundled assets continue to work while the
request is denied.

To approve, open the trusted F9 console and run `nui net status`, then
`nui net approve my-phone` (replace the example with the resource name).
The console displays the connected server fingerprint, resource, every
requested host, the privacy warning and a one-time confirmation code. Type
`nui net confirm <code>` within 60 seconds only if you approve these
destinations. Doing nothing denies access. `nui net cancel` dismisses the
pending approval. A changed server, resource request or expired code requires
another confirmation.

A resource with a page can also have FasterMP ask. `RequestNuiNetwork()` puts
FasterMP's own question over the game: the resource name, every requested
site, and that those sites see the player's address. Call it when the player
opens the thing that needs it, such as a music app. The script can't change
the words, see the answer or press a button, and pages get no input while it
shows. Only a mouse click on Yes allows it, and it saves the same approval as
the console. Closing it with Esc or No holds for that server and resource until
the game is closed. Two questions left unanswered (45 seconds each) count as a no.

```lua
local asked, why = RequestNuiNetwork()
if not asked then print(why) end -- such as "allowed already" or "the player said no"
```

After a yes, FasterMP loads its pages again with the new access, so the page
starts fresh. Every site is shown; a list too long to fit is refused and left
to the console.

The resulting approval is saved in `nui-network-approvals.json` in FasterMP's
mod data folder. Players can also edit that local file to approve an exact
subset of destinations. Server and resource scripts cannot write it:

```json
{
  "version": 1,
  "approvals": [
    {
      "server": "<64 lowercase hex digits from nui net status>",
      "resource": "my-phone",
      "hosts": [
        "www.youtube.com",
        "*.googlevideo.com",
        "*.ytimg.com"
      ]
    }
  ]
}
```

Each server-and-resource pair appears once. Host entries are names or an
explicit `*.` wildcard, never an address, port, path or URL. FasterMP
canonicalizes case, then grants only the exact intersection of this file and
the current request. Approving `*.googlevideo.com` does not approve a new
exact entry or another wildcard, and a server that adds a host later gets no
access to it. A reconnect re-reads the same identity-scoped approval; another
certificate or resource cannot inherit it.

After editing the file manually, type `nui net reload` in F9. A malformed file fails
closed and revokes active page networking. `nui net revoke my-phone` removes
that resource's approval for the connected server; `nui net revoke all`
removes all of that server's approvals. Revocation, a changed request,
resource stop or server change restarts the isolated helper when necessary,
closing existing tunnels before loaded pages are remounted. Only FasterMP's
trusted local console or player-edited settings file can create consent.
A server can have the question asked, never answered, and there is no automatic permission on join.

Approved pages may load pictures, fonts, audio, video, `fetch` responses and
frames from those hosts. This is intended for players who explicitly want an
external embed such as YouTube and approve every host it needs. Requests are
HTTPS port 443 only, DNS must resolve to a public address, permissions such as
camera, microphone, location and clipboard stay denied, and scripts from an
external frame do not run in the resource page. The destination sees the
player's public address. A WebView2 runtime too old to isolate subframe
requests fails an approved network mount closed; remove the local approval to
use the bundled page offline, or update WebView2. Native Linux/PengVIn pages
remain offline. Older clients ignore the versioned request and load the local
page offline; current helpers also ignore legacy server-grant messages.

## Try the demo

On a separate test server, copy `examples/nui_demo` into its resources folder.
Refresh and start `nui_demo` in the server console if needed. Join with a
NUI-enabled FasterMP client in windowed/borderless mode. Run `/nuidemo` in chat
(or F9 `execute nuidemo` then close F9). Type a short phrase and click **Send**;
the output should echo it from Luau. Press Esc or click × and confirm the game
gets its controls back. Repeat after restarting the resource, resizing the
window, and reconnecting. F9 `nui status` reports loaded pages and focus.
A host-side game-frame capture may omit the browser because it is composited
over the game window.

## Building an NUI-enabled client

Use `tools/build_nui.ps1` from a Rust/MSVC shell. To build manually from the
repository root on Windows:

```powershell
cargo build --release --locked -p sixm-nui-host
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$env:SIXM_NUI_HOST_EXE = (Resolve-Path (Join-Path $target 'release/sixm-nui-host.exe')).Path
cargo build --release --locked -p sixm --lib --features nui-release
Remove-Item Env:SIXM_NUI_HOST_EXE
```

The helper is embedded in the DLL, so the existing signed updater and normal
mod install don't need a separate download. Never package a production NUI
release without building the helper first. An ordinary developer build without
the env variable intentionally doesn't launch a separate executable.

## Linux (Proton/Wine)

Under Wine a page's child window cannot be seen over the game: the game's
Vulkan output covers it, and without DirectComposition its background is not
transparent. There the helper renders each view (the shared stage, the
console and the server browser) in a window off screen, reads its pixels
through the DevTools protocol (`Page.captureScreenshot`, with a transparent
background) and sends them to the mod as PNG, with where the view lies in the
game's window; the mod draws them with egui under its own interface, the
stage below the others. A view is captured up to 30 times a second while it
changes or the player works it, and less often, down to twice a second, while
it stays the same. What a page draws in answer to input therefore shows a
little later than on Windows (about 50 to 90 ms at 2560x1440); FasterMP's own
pointer is drawn at once.

Input reaches a captured page the same way. While a page has the focus
(`SetNuiFocus`), the mod records the game window's messages as they leave its
queue (key presses and releases, typed characters, mouse buttons, the wheel)
and the pointer's position once a frame, and sends them to the helper (the
keys if the page took the keyboard, the mouse if it took the cursor), which
hands them to the focused view in order with `Input.dispatchMouseEvent` and
`Input.dispatchKeyEvent`: a key press comes with its key code, its `code`
from the scan code and its `key` from the character it types (with Alt held
it types nothing, as on Windows), Ctrl+A, C, V,
X, Z and Y run the editing commands, and a second click soon and near is a
double click. The page acts focused (`Emulation.setFocusEmulationEnabled`)
though its window never is. Each view has one sequence for its input and
for the scripts that change which page gets it (the shared view's focus, and
pages mounted, removed or shown), so a press and its release reach the page
they were meant for. The helper keeps what each page was handed down, and
lets go of it before anything else reaches the page: when the focus moves to
another page or load, when the page gives up the keyboard or the cursor, is
hidden or removed, when the game's window goes behind another or is
minimized, and when input could not keep up (the mod's queue or the page's
backlog overflowed). Input that arrives meanwhile is dropped. A release that
fails is tried again; a page that turns its releases down five times in a
row is unloaded, as is a page whose renderer fails. A call that has not come
back after two seconds counts as failed. FasterMP draws the
pointer when the page asked for one. A page that lets the game keep the input
(`SetNuiFocusKeepInput`) gets it as well, as on Windows. Not handed on: input
method editors and the page's pointer shapes.

The helper finds Wine itself. `SIXM_NUI_CAPTURE=1` turns capturing on
elsewhere (to try it on Windows), `SIXM_NUI_CAPTURE=0` turns it off.

## Linux (PengVIn, native)

On [PengVIn](docs/players/linux-pengvin.md) the helper is the same program
built for Linux, `sixm-nui-host` beside `libsixm.so`, and it uses
**WebKitGTK** (`libwebkit2gtk-4.1`, or the older `4.0`) instead of WebView2.
It speaks the same wire as on Windows, so pages, messages, callbacks,
`SetNuiFocus`, `SetNuiFocusKeepInput`, the camera's look held while a page has
the focus, pages loaded on use, `SetNuiPersistent` and the stuck-focus watcher
work as described above. PengVIn starts it (a program the game starts itself
would hang on the graphics card's file); it ends when FasterMP closes its pipe.

- **What players need:** WebKitGTK for GTK 3. FasterMP opens it when the
  first page loads and does not link it, so FasterMP itself starts without
  it. When it is missing, FasterMP says once on screen which package to
  install and writes it to its log; resource pages then stay off and
  everything else works. Packages: Ubuntu, Debian, Mint, Pop!_OS
  `libwebkit2gtk-4.1-0`; Fedora `webkit2gtk4.1`; Arch, Manjaro, SteamOS
  `webkit2gtk-4.1`; openSUSE `libwebkit2gtk-4_1-0`.
- **How pages are shown:** every page has a view of its own (no shared
  stage) in a GTK offscreen window of the game's size, or its `rect`'s. It is
  captured like a page under Wine (above), at the same pace, with WebKit's
  snapshot, sent as PNG and drawn by the mod under its own menus.
- **Input:** PengVIn's key and mouse callbacks are recorded while a page has
  the focus and handed to the view as GDK events: keys with their `key` and
  `code`, the character typed (PengVIn's typed text where it has it, else the
  US layout), mouse buttons, the wheel by notches, and the pointer once a
  frame. The page has GTK's focus meanwhile (caret, `document.hasFocus()`).
- **Each page is kept apart** as on Windows: it is served from memory under
  an origin of its own (`sixmnui://`), with the same content security policy,
  and a proxy that isn't there keeps it off the network.
- **Finding a page's errors:** start the game with `SIXM_NUI_DEBUG=1` and the
  pages' console goes to FasterMP's log with the helper's other lines
  (`nui helper:`).
- **Not on Linux yet:** FasterMP's own panes (the F8 server browser and the
  F9 console) keep their native menus; input method editors; the pages'
  pointer shapes; pinned pages drawn above full-window ones.

## FiveM compatibility

The page of a FiveM resource works from its own `fxmanifest.lua` (`ui_page` and
`files`); it needs no `resource.toml` ([porting guide](docs/modding/fivem.md)).
What a page written for FiveM finds here:

- **Callbacks:** `fetch`, `XMLHttpRequest` and jQuery's `$.post` all reach
  `RegisterNUICallback`, by `POST` to `https://<resource>/<name>` (the name
  `GetParentResourceName()` gives) or `/<name>`. The body is JSON text, at most
  32 KiB. The page's own resource only.
- **Files:** `nui://<resource>/...` and `https://cfx-nui-<resource>/...` in its
  HTML, CSS and JavaScript files lead to the resource's own files, and
  `nui://game/ui/jquery.js` is jQuery 3.6.0. The address must be written out
  in the file: one a script puts together isn't recognised, so use a relative
  one there. Files of other resources can't be reached.

It is not a Cfx runtime: replace the game natives and APIs that the
[script reference](docs/modding/reference.md) doesn't have.
Neither in-world DUI textures, a Cfx loading screen, nor the FiveM C#/JS game
script runtimes are included. Browser-side JavaScript is supported.

## The built-in server browser
F8 opens the full-screen directory and first-join name setup in windowed or
borderless mode. Search names/tags, filter Story or Free Roam, and sort by
population or name. Joins still go through the certificate-pinned native client.
A mode change needs separate confirmation and applies on the next game launch.

Choose **Classic view** or type F9 `menu classic` to fall back to the native
menu. If the browser cannot initialize, the classic view is automatic. To
always use the classic view, put an empty `no-nui-browser.txt` in FasterMP's mod data
folder. Ctrl+Shift+F8 releases the browser if it is holding input.
FasterMP preloads the built-in browser as a hidden, unfocused pane, so it stays
ready for F8 during play. To avoid the idle WebView process and use the shorter
warm-reopen window instead, put an empty no-nui-preload.txt in FasterMP's mod data folder.

## Shared shell for built-in menus

The browser, welcome screen, and Player Guide use one HTML shell. A new screen
declares a data-menu-screen name; designate its initial keyboard target with
data-menu-focus. Load menu-kit.css and menu-kit.js before your screen scripts.
Use SixMMenu.createShell(root) with setBase for authoritative screens and push
and back for temporary pages. Back restores the control that opened the page.
Native FasterMP still owns focus capture; opening a subpage does not reacquire it.

Use SixMMenu.createActions for bounded route names and serialized callbacks.
Call reset when parking a page, so a late result cannot overwrite a reopened
screen. Keep gameplay actions in the native route allowlist. Share only
presentational state through the browser. assets.rs is the trusted bundle
allowlist for both built-in browser backends. Resource NUI APIs are unchanged.

In F8, Guide or controller Y opens the Player Guide. Esc or controller
B returns to the previous page without discarding an unfinished name or filter.
The normal F8 binding or close button closes the whole menu. Classic remains
available if the browser is unavailable. The F9 console is unchanged.

## Author a mod menu in Luau

Use [examples/nui_mod_menu](examples/nui_mod_menu), a regular client resource.
It includes a Lua menu builder, one generic browser UI, and a /modmenu example.
Define pages and rows in client.luau: buttons, toggles, choices, and submenus.
Handlers can return a success or error reason; the builder validates the active
page, row ID, revision and option value before calling the handler. No HTML or
JavaScript edits are needed unless you want a different theme or renderer.


### Controller navigation

FasterMP sends a message of shape { type: "sixm-controller", action: "up" } only
to the ready, foreground NUI pane with keyboard focus. Directions come from
D-pad or left stick; actions are up/down/left/right, accept (A), back (B),
secondary (X), and tertiary (Y). The shared SixMPad.bind(element, options)
helper handles focus, buttons, selects and text fields; pass a back callback
or a handle(action, activeElement) function that returns true if handled.
The helper never grants game-focus or network privileges. Use SetNuiFocus
as before and do not set keep-input for modal menus.

Built-in shortcuts: RB + D-pad Up for the directory, LB + D-pad Left for
the spawn menu, LB + D-pad Right for server chat. On a focused text field
press A to open the controller keyboard. In chat, X sends. F9 remains the
native keyboard recovery console. Keyboard and mouse still work.

Luau resources can use input.pad_pressed("lb+left") or input.pad_pressed("a") for local shortcuts. Check this function exists if supporting older clients.

### Personal controls

Use /rebinds from FasterMP chat, or rebinds in the native FasterMP console.
Click a shortcut's or menu action's key and press the one you want, or choose a
controller button/chord from its list. It is saved at once; if something else
had that key, the two swap. Changes are local to your FasterMP installation, and the
server is not sent your profile. Reset defaults brings the original controls back.
FasterMP does not change the base game's driving or movement bindings. Standard
text-entry keys, the left stick for menu navigation and Ctrl+Shift+F8 recovery
remain available. Editable controls apply to FasterMP's supplied UI and server
resources; third-party scripts can opt in via input.action_pressed(action).

### F9 console

F9 paints the regular FasterMP console across the top quarter of the game window.
Input and command execution still run in the native console. Page Up and Page
Down scroll back; Up and Down recall commands. Esc closes. Ctrl+Shift+F8 opens
the native recovery panel without needing the browser. You can place
no-nui-console.txt in FasterMP's data directory to always use the native panel.
