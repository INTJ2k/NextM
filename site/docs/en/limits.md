# Platform limits

What the platform doesn't let a script do today, and what NextM does about it. The platform moves fast, and several of these are
being worked on there. This page is about build 197 (release p11.202), the oldest NextM runs on.

| What isn't possible | What NextM does |
|---|---|
| **A call that changes something and answers at once** | A script can [ask the core directly](/docs/scripting#without-the-sdk), but such a call can't wait for the database. What changes something goes through the SDK, and answers within 10 seconds |
| **Dressing any body** | Only the two main characters of the game can be dressed. The other looks keep the clothes they came with |
| **Listing the parts and paints of a car** | A script can fit them (build 194), but not ask which ones a model takes, or which colour a paint is. [`nextm_mechanic`](/docs/nextm_mechanic) has a list made from the game's names, and notices what a model refuses |
| **Reading the revs or the gear of an engine** | The [speedometer](/docs/core-speedometer) measures the speed from the way the player goes, and works its band of revs out from that |
| **Hiding the game's mini-map** | A full screen can ask NextM's HUD to [go away](/docs/core-client-functions#a-screen-of-your-own), not the mini-map |
| **Plates on cars** | Plates are in the papers: menus, `/vehicleinfo`, scripts |
| **Keeping the door of a car shut** | [`nextm_keys`](/docs/nextm_keys#locking-the-doors) locks owned vehicles, on **L**: whoever gets into a locked one without its key is put out again. Cars nobody owns can't be locked |
| **Two vehicles out for one person** | When a script gives a player another car, the platform takes the empty one before away. NextM sends it back to its garage |
| **Reading a player's health on the server** | The server knows "down" and "not down", because the player's game says so. It can ask for full health, not read it |
| **Trusting who hurt whom** | The player's own game reports it. NextM passes it on as a hint |
| **More than one page per resource**, or adding to another resource's page | Menus and forms from the server, so that most scripts need no page |
| **Being hurt by the people of the game** | The platform stops the blows of passers-by while you are on a server. Falls, crashes and other players do hurt |
| **Places that show from afar on the map** | Zoomed out, every icon of a script is a small square: the platform gives them all the same [style](/docs/core-blips#zooming-out) |
| **More than 100 marks on the map from one resource** (500 from all together; 20 before build 194) | NextM shows the staff's [blips](/docs/core-blips#blips-made-in-game) first, then the nearest places, 90 unless you change [`blips.max`](/docs/core-config-main#blips), 90 in all at most |
| **Noclip keys that follow the keyboard** | The platform's noclip reads the letters W, A, S and D, not the keys in their places: on a French (AZERTY) keyboard forward is the key marked W, and Z does nothing. A script can't read a key by its place. [`/noclip`](/docs/core-commands#noclip) says so, and only counts Space and Ctrl to tell whether noclip is stuck |
| **The made body and face of a character, seen by the others** | On p11.202, a look made to measure (the character creator) shows only in its own player's game. The others see the plain body and face of the model, and some of the clothes may stay the model's own. It is the platform's to fix: the clothes are corrected in its code since, not released yet; the body and face are being worked on |
| **Names of characters** over heads and in the player list | Those are the platform's and show the name people have there. NextM shows the character's name in its chat, menus and messages |

## Limits worth knowing as an author

| | |
|---|---|
| A question from the game (`NextM.callback`) | 15 seconds to answer |
| Events and commands a player may send | 60 at once, then 20 a second. The rest is dropped |
| A message to the page, so a menu | 32 KB |
| One run of a script on the server | Half a second, then it is stopped. Waiting doesn't count |
| What one resource sends to players (scripts, page, pictures) | 6 MB |
| Vehicles and objects made for one player | 16 |

They are the platform's.

## Limits of NextM itself

- Handcuffs and ropes hold someone still as `/freeze` does: their own game keeps the controls from them, the server can't
  move them itself. What their game lets through anyway hurts nobody: the core cancels every hit of someone with the
  `cuffed` mark but a car's, and empties their hand when the mark comes. The pose, hands behind the back, is
  [`Config.gestures`](/docs/nextm_jobs#gestures)' `cuffed`, on foot and standing.
- [`/escort`](/docs/nextm_jobs#escort): the one who is led hangs on the officer, without a walk of their own.
- Handcuffs put on at the wheel don't stop that person from driving.
