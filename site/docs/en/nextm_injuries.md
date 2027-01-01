# nextm_injuries

Wounds with a place on the body. Being shot, hit, run over or falling hurts a part: head, body, an arm or a leg. A wound is
light, bad or severe, it may bleed, and it slows the player down until it is dressed and has healed.

It needs [`nextm_core`](/docs/core-overview). [`nextm_jobs`](/docs/nextm_jobs) gives the ambulance its part: without it, players
only have their own bandages.

## What a player does

1. **See it.** While something is wrong, a small body beside the health bars shows the parts that are hurt.
2. **Look closer.** The actions menu, **F5**, has **My injuries**: each wound, how bad it is, and whether it bleeds.
3. **Dress it.** Use a `bandage` from the inventory, or **Use a bandage** in that list. It takes five seconds and dresses the
   worst wound: one that bleeds first, then the biggest. One bandage for one wound.
4. **Or find a medic.** They dress wounds one by one, or treat everything at once.

A dressed wound stops bleeding and heals with time. A first aid kit (`medkit`) heals everything at once.

Nobody dresses a wound of their own while down or in handcuffs.

## Where bandages come from

The police and the ambulance take theirs from their [armoury](/docs/nextm_jobs#armouries). Everyone else buys them, 25 each, and
first aid kits, 400 each, in a shop of [`nextm_shops`](/docs/nextm_shops) whose `stock` is `clinic`. Put one down, standing
where it should be; `12` is the number the first line answers:

```text
/place add shop clinic Clinic
/place set 12 stock clinic
```

More on putting places down: [Places](/docs/core-places).

## How bad it is

The size goes by how much health was lost at once, in percent.

| Size | From | What it does |
|---|---|---|
| Light | `light`, 6 | Nothing but the mark. Heals by itself |
| Bad | `bad`, 16 | An open one bleeds for a while. A leg: no jumping. The head: the view darkens now and then |
| Severe | `severe`, 36 | An open one bleeds until it is dressed. A leg: they stumble when they run. An arm: their aim drops |

- A bullet is always a bad wound at least, once it takes `light` percent.
- A second wound on the same part makes it worse: two of the same size become the next size.
- Bad and severe wounds bleed. From a vehicle or a crash, only severe ones do. A fall never bleeds.
- What a vest stops makes no wound, but a vest doesn't stop bleeding.
- The hit that puts someone down leaves a severe wound at that part. Being brought back, or waking up at the hospital, clears all of
  them.

## What a medic does

With [`nextm_jobs`](/docs/nextm_jobs), an ambulance worker on duty, next to the patient:

1. opens the job menu (F5) and chooses **Examine**: the patient's wounds, one line each;
2. chooses one to dress it, with one `bandage` of their own, or **Treat wounds** for all of them, as
   [`/treat`](/docs/nextm_jobs#treat).

Someone who is down is [revived](/docs/nextm_jobs#rescue) first, which clears their wounds too.

## Commands

For staff, to try it out or to help someone.

### /injure

```text
/injure <player> <part> [size]
```

Gives someone a wound, as a gunshot would. `part` is `head`, `torso`, `larm`, `rarm`, `lleg` or `rleg`; `size` is `1` light,
`2` bad or `3` severe. Without a size it is a bad one, or one worse than what is there.

**Who may:** the group `group` and above (Admin)

**Example:** `/injure 12 lleg 3`

### /clearinjuries

```text
/clearinjuries <player>
```

Takes every wound off someone.

**Who may:** the group `group` and above (Admin)

**Example:** `/clearinjuries 12`

## Configuration

`resources/nextm_injuries/config.luau`. After a change: `restart nextm_injuries`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `light` | number | `6` | Percent of health lost at once that makes a light wound. Less leaves none |
| `bad` | number | `16` | The same for a bad one |
| `severe` | number | `36` | The same for a severe one |
| `bleed.every` | number | `5` | Seconds between two drops |
| `bleed.bad` | number | `0.5` | Percent of health a bad open wound takes each time |
| `bleed.severe` | number | `1.5` | The same for a severe one |
| `bleed.most` | number | `3` | The most all wounds together take each time |
| `bleed.clots` | number | `240` | Seconds after which a bad wound stops bleeding by itself. A severe one never does |
| `bleed.deadly` | boolean | `true` | Bleeding can put someone down. `false`: it stops just before |
| `heals.light` | number | `300` | Seconds until a light wound is gone |
| `heals.bad` | number | `600` | Seconds until a bad one becomes light, once it no longer bleeds |
| `heals.severe` | number | `900` | Seconds until a severe one becomes bad. Only once it is dressed |
| `effects.legs` | boolean | `true` | Hurt legs: no jumping, stumbling. `false`: none of it |
| `effects.arms` | boolean | `true` | Severely hurt arms: the aim drops |
| `effects.head` | boolean | `true` | A hurt head: the view darkens for a moment |
| `effects.stumble` | list | `{ 9, 16 }` | Seconds of running between two stumbles, at least and at most |
| `effects.aim` | list | `{ 5, 9 }` | Seconds between two drops of the aim |
| `effects.dark` | list | `{ 16, 28 }` | Seconds between two times the view darkens |
| `bandage.ms` | number | `5000` | How long dressing one's own wound takes, in thousandths of a second |
| `group` | string | `"admin"` | The [group](/docs/core-config-groups) from which staff may use the two commands |
| `parts`, `sizes`, `kinds`, `text` | table | | Every word players read. Change the words, not the names before them |

For something gentler: `bleed.deadly = false`, or `effects.legs = false`. How long a medic takes is `treat.ms` in
[`nextm_jobs`](/docs/nextm_jobs#configuration).

## For scripts

On the server, with a player's number:

```lua
local wounds = call("nextm_injuries", "list", source)
for _, w in wounds or {} do
	print(w.part, w.label, w.words, w.size, w.bleeding, w.dressed)
end

call("nextm_injuries", "dress", source, "lleg") -- true when a wound there is dressed now
```

To heal everything, heal the player: [`/heal`](/docs/core-commands#heal), a revive and an item with `health` clear the wounds
too.

## Good to know

- Wounds are saved with the character, in the metadata `wounds`: leaving and coming back changes nothing.
- Players who aren't hit by someone get wounds too: from a fall of more than 2.5 metres, or a crash in a vehicle.
- The texts are in English. There is no `locale` here: translate the words at the end of `config.luau`.
