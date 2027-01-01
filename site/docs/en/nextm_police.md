# nextm_police

The device of a police officer: the calls and who goes to them, a record of every person, who is wanted, and citations that
have to be paid. And a panic button that calls every officer to where one stands.

Handcuffs, searches, the armoury and service vehicles are in [`nextm_jobs`](/docs/nextm_jobs).

## What the server needs

| Script | What for |
|---|---|
| [`nextm_core`](/docs/core-overview) | Needed. A job with `type = "law"`, such as `police`, in [`config/jobs.luau`](/docs/core-config-jobs) |
| [`nextm_jobs`](/docs/nextm_jobs) | The calls and the panic button go through its [dispatch](/docs/nextm_jobs#alerts-the-dispatch). Without it: "Dispatch doesn't answer." |
| [`nextm_bills`](/docs/nextm_bills) | Citations are its bills. Without it none can be written |
| [`nextm_phone`](/docs/nextm_phone) | If it runs, a record shows the person's phone number |
| [`nextm_jail`](/docs/nextm_jail) | If it runs, a record shows how long someone still has in jail |

To start from nothing:

1. Make someone an officer: `/setjob 12 police 1`. The grade `1` may also take a wanted mark off.
2. They go on duty: `/duty`, or at a `duty` place.
3. They press **F7**. There is nothing to put on the map, and no item to carry.

## Keys

| Key | What it does |
|---|---|
| F7 | Opens the device |
| Esc | Closes it |
| F10 | The panic button, also while the device is open |

Each player changes F7 and F10 in NextM under **In Game Settings**. Both are lines of the [job menu](/docs/core-jobmenu) (F5)
too: **Police device** and **Panic button**.

The device closes by itself when the officer goes off duty, goes down or is handcuffed.

## Commands

### /mdt

```text
/mdt
```

Opens the device.

**Who may:** police on duty

### /panic

```text
/panic
```

The [panic button](#the-panic-button).

**Who may:** police on duty

## The device

### Calls

On one side the **units**: the police and the ambulance on duty, each with the call they go to, or **Available**. On the
other the calls, the same alerts as on everyone's map: the code, what it is, where, how long ago, and who goes.

- **Respond** sets the GPS route there and tells the others. **Set GPS** sets it again.
- **Leave** means they no longer go.
- **Close call** ends it for everyone, and takes it off the map.

The list renews itself every few seconds.

### People

Type a name, a citizen ID or a whole plate. With nothing typed, the list has the people within 10 metres. It shows 25 at
most.

A record has the name, date of birth, sex, nationality, job, phone number, citizen ID, licences, time left in jail, up to 20
vehicles and where each is, and the last 25 citations. From there:

- **Mark as wanted**, with a reason. The other officers on duty read it at once.
- **No longer wanted**.
- **Citation**: see [below](#citations).

A person can be found by name once they have joined with this script running. Someone who hasn't is found by plate only.

### Wanted

Everyone who is wanted, why, by whom and since when. "In the city" means they are playing now. The mark stays, through
restarts too, until an officer takes it off. It does nothing by itself: it is for the officers to know.

### Citations

The last 60 of the whole force: for whom, for what, how much, and whether it is paid, unpaid, cancelled or expired (its bill was forgotten, `keepDays` in [`nextm_bills`](/docs/nextm_bills)).

To write one, stand within `reach` metres of the person, open their record, choose **Citation**, then the offences. The sums
add up. They can't refuse it: they pay at once, or later in the [phone](/docs/nextm_phone#pay-up), at the bank or with
[`/bills`](/docs/nextm_bills#bills). The money goes to the account of the officer's job. Not for someone who is down.

## The panic button

F10, `/panic`, the job menu, or the button on the device. Every officer on duty hears an alarm and gets an urgent alert, *Officer
needs help*, code `10-13`, with a red mark on the map where the officer stands. It is asked before any other call that waits.

It works while down, not in handcuffs. Pressed again after `panic.pause` seconds, the mark moves to where they are now.

## Configuration

`resources/nextm_police/config.luau`. After a change: `restart nextm_police`. A grade is the lowest one allowed, from 0.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `type` | string | `"law"` | Jobs of this type have the device and the panic button, on duty |
| `units` | list | `{ "law", "medical" }` | Job types shown among the units |
| `key` | string | `"f7"` | Opens the device. `""`: only `/mdt` and the job menu |
| `panicKey` | string | `"f10"` | The panic button. `""`: only `/panic`, the job menu and the device |
| `panic.pause` | number | `45` | Seconds between two by the same officer |
| `panic.seconds` | number | `300` | How long its mark stays on the map |
| `grades.wanted` | number | `0` | Who may mark someone as wanted |
| `grades.clear` | number | `1` | Who may take the mark off |
| `grades.cite` | number | `0` | Who may write a citation |
| `reason` | number | `120` | Characters of why someone is wanted |
| `reach` | number | `5` | Metres between the officer and the one who gets a citation |
| `pause` | number | `10` | Seconds between two citations by the same officer |
| `most` | number | `6` | Offences on one citation |
| `max` | number | `10000` | The largest sum of one. No more than the `max` of the police in [`nextm_bills`](/docs/nextm_bills#configjobs) |
| `offences` | list | 3 groups | The [offences](#offences) and what each costs |

### offences

| Group | Offences |
|---|---|
| Traffic | Illegal parking 100, Running a red light 150, Speeding 250, Driving without a licence 400, Reckless driving 500, Hit and run 1000 |
| Public order | Disturbing the peace 200, Trespassing 300, Vandalism 400, Resisting arrest 750, Assault 1000 |
| Theft and weapons | Petty theft 500, Vehicle theft 1500, Weapon without a licence 1500, Firing in public 2000 |

To add your own, put a line in a group, or a whole group:

```lua
{ group = "Harbour", list = {
	{ id = "nolife", label = "No life jackets", amount = 150 },
	{ id = "nowake", label = "Too fast in the harbour", amount = 300 },
} },
```

Each `id` is used once only. `label` is what players read, `amount` is in whole dollars.

### A second police force

Any job with `type = "law"` has the device. For its citations, add it to `Config.jobs` of
[`nextm_bills`](/docs/nextm_bills#configjobs), with a `max`, and give the job `society = true`.

## For scripts

On the server:

```lua
local why = call("nextm_police", "wanted", player.citizenid)
if why then
	print(player.fullname .. " is wanted: " .. why)
end
```

It gives the reason, or `nil` for someone who isn't wanted. To raise a call of your own, use
[`alert` of `nextm_jobs`](/docs/nextm_jobs#for-scripts).

## Good to know

- Saved in the server's database: who has played (`nextm_police_people`), wanted marks, also the ones taken off
  (`nextm_police_warrants`), and citations (`nextm_police_citations`).
- Each wanted mark, put on or taken off, and each panic button is a line in the server's window.
- "The records can't be read now." means the database couldn't be read at the start: the server's window says why.
- The device is in English.
