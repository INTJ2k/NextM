# nextm_phone

A phone in the hand, with a number of its own: calls by voice, messages and groups, the bank, one's cars and homes, bills, a
market, and the way to every shop.

It needs [`nextm_core`](/docs/core-overview). There is nothing to put on the map.

## Getting a phone

New characters are born with one. If you took it out of [`start.items`](/docs/core-config-main), or someone lost theirs:

- The general shops of [`nextm_shops`](/docs/nextm_shops) sell six, one at a time. They look different and do the same.
- Staff hands one out: `/giveitem <player> phone`.

| Item | Price in the shop |
|---|---|
| `phone_classic` | 300 |
| `phone` | 350 |
| `phone_blue` | 400 |
| `phone_slim` | 550 |
| `phone_edge` | 700 |
| `phone_pro` | 950 |

The number belongs to the character, not to the device. A new phone has the same number, contacts and messages.

## Opening it

Press **P**, use the phone in the inventory, or choose it in the quick menu (F1). It has no command of its own. Each player
changes P in NextM under **In Game Settings**.

It needs a phone in the pockets, and doesn't open for someone who is down or in handcuffs. If that happens, or the phone is
lost, it goes away and a call ends.

| Key | What it does |
|---|---|
| Esc | Puts it away, as a click on the bar at the bottom of its screen does |
| Y | Home screen |
| Left arrow, Backspace | One step back |
| Enter | Chooses, or sends |
| U | Notifications |
| T | Unfolds and folds the phone |
| Enter, Backspace | While it rings and the phone is put away: answer, refuse |

The letters do nothing while you are typing.

## Calling and writing

1. Open **People**, then **My number**, and share it with who stands next to you. Or tell it: ten digits, starting with
   `prefix`.
2. Add theirs in **People**.
3. Press **Call** or **Message** on their card.

In a call, hold your talk key to speak, **N** unless you changed it.

## The apps

### Dial

The phone: the keypad, the last 40 calls, and the favourites. In a call: mute, loudspeaker, hold, add the number to the contacts,
and hide the screen while the call goes on.

- A call is between two people. Someone who is in a call is busy.
- Nobody answers within `ring` seconds: it is a missed call, and stays in the list.
- With the loudspeaker on, people within `speaker` metres hear the other side. They can't speak to it.

### Pings

Messages, to one number or a group, up to 300 characters, and your place on the map if you share it.

- Someone who is away or has no phone on them finds them later.
- A group has up to `groupSize` people, chosen from the contacts when it is made. Nobody can be added later; anyone can leave.
- Deleting a conversation deletes it for you only.

### People

The contacts, up to `contacts`. A card has **Call**, **Message**, favourite, **Send money** and **Block**. A blocked number can
neither call nor write, and isn't told so. **My number** shares yours with people within 3 metres who carry a phone.

### Settings

Airplane mode, do not disturb, hide my number, 24-hour clock, the wallpaper, the volume, which apps may notify, and the blocked
numbers.

In airplane mode there are no calls and no messages can be sent. With the number hidden, others read "Unknown number".

### Coral

The bank: the balance, the cash on you and the last 25 movements. **Send money** goes from bank to bank by phone number, up to
`transferMax` at once, with a note if you like. It reaches someone who is away too.

### Valet

Your own vehicles, their plates, and where each is: in which garage, out, or impounded. **Show the way** sets the GPS route.

### Doormat

Your homes, from the script `nextm_homes`: lock them, find the way, see the cars there, and look at the homes for sale or rent. When
that script isn't running, the app says it is closed.

### Clock In

Your job, grade and salary, who is on duty with you, and the last 10 paychecks. You go on and off duty here too, unless
`duty` is `false`.

### LeoPass

Your papers: name, date of birth, sex, nationality, citizen ID, job and licences. To show a card to someone, use
[`/id`](/docs/nextm_id#id).

### Roam

Banks, shops, garages, fuel and the other kinds in `places`, the nearest first. A click sets the GPS route.

### On Call

Help: police, ambulance, mechanic and taxi, and how many of each are on duty. Write what happened, up to 200 characters.
Those on duty who carry a phone get it as a message with your place, 15 at most. The police and the ambulance also get it as an
[alert](/docs/nextm_jobs#alerts-the-dispatch). With nobody on duty, it isn't sent.

### Pay Up

Your unpaid bills from [`nextm_bills`](/docs/nextm_bills), police citations too. They are paid from the bank.

### Flipside

The market. An ad has a title, a text and a price; without a price it says "Ask". Others call or write to the seller from it.
Each may have `adsEach` ads, for `adDays` days.

### Palmy

Posts for the whole city, up to 280 characters, and likes.

### Dayly, Scribble and Tally

A calendar with up to 100 events, up to 30 notes, and a calculator. Only you see them.

## Configuration

`resources/nextm_phone/config.luau`. After a change: `restart nextm_phone`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `key` | string | `"p"` | Takes the phone out. `""`: only the item and the quick menu |
| `items` | list | the six [items](#getting-a-phone) | Any of these is a phone |
| `prefix` | string | `"555"` | Every number starts with it, seven digits follow |
| `ring` | number | `30` | Seconds before nobody answers |
| `speaker` | number | `4` | Metres around at which others hear a loudspeaker. `0`: no loudspeaker |
| `contacts` | number | `100` | Contacts each may keep |
| `groupSize` | number | `20` | People in one group |
| `keepDays` | number | `30` | Days that messages, calls and posts are kept |
| `transferMax` | number | `1000000` | The most one can send in one go |
| `adDays` | number | `7` | Days an ad stands in the market |
| `adsEach` | number | `5` | Ads one person may have |
| `duty` | boolean | `true` | Going on and off duty in **Clock In** |
| `staff` | string | `"admin"` | This [group](/docs/core-config-groups) and those above may delete anyone's ads and posts |
| `services` | list | police, medical, mechanic, taxi | Who one can ask for help (below) |
| `serviceWait` | number | `30` | Seconds between two calls for help by one player |
| `places` | table | 11 kinds | The kinds of [place](/docs/core-places) in **Roam**, each with its name there. A kind that isn't in it is never shown |

### services

```lua
{ id = "tow", label = "Tow truck", job = "tow" },
```

| In a line | What it does |
|---|---|
| `id` | A name of its own |
| `label` | What players read |
| `type` or `job` | Who gets it: a type of job, or the name of one, as in [`config/jobs.luau`](/docs/core-config-jobs) |
| `alert` | `true`: also an alert on their map, through [`nextm_jobs`](/docs/nextm_jobs). Only with `type` |

## For scripts

On the server:

```lua
local number = call("nextm_phone", "number", player.citizenid) -- the ten digits, or nil

local shown = call("nextm_phone", "notify", player.citizenid, {
	app = "bank", title = "Salary", text = "Your pay has arrived.",
})
```

`notify` gives `true` when it was shown: they are playing, carry a phone and aren't in airplane mode. The title has up to 60
characters, the text 200. `app` is the one it comes from: `phone`, `messages`, `contacts`, `settings`, `bank`, `garage`, `homes`,
`work`, `id`, `places`, `services`, `bills`, `market`, `feed`, `calendar`, `notes` or `calculator`.

## Good to know

- Calls need the `voice` script running.
- Everything is saved in the server's database, in tables that start with `nextm_phone_`: numbers, contacts, messages, calls,
  notes, events, ads and posts.
- "The phone has no signal." for everyone means the database couldn't be read or written: the server's window says why.
  Restart the script once it is right.
- Each app uses its own script: without `nextm_bills`, `nextm_homes` or `nextm_jobs`, the rest of the phone goes on working.
- The phone is in English.
