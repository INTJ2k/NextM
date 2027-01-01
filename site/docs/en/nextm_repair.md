# nextm_repair

Broken vehicles get whole again: with a repair kit by the road, or at a workshop, where mechanics earn their living.

Needs platform build 193 or later. Someone with an older one is told to update, and loses neither the kit nor any money.

## The repair kit

Use the item `repairkit` at the wheel, standing still. A bar fills, and the vehicle is repaired: body, windows and doors. The kit
is gone only if it worked.

It works on any vehicle one drives, with papers or without. `nextm_shops` sells kits in its list `hardware`.

## The workshop

| Type | What players do there |
|---|---|
| `repair_shop` | Have the vehicle they drive repaired |

| Setting | What it does |
|---|---|
| `company` | The job whose mechanics work there, such as `mechanic`. Without it, everyone whose job has the type `mechanic` |
| `radius` | How close one must be, in metres. 8 unless you change it |

```text
/place add repair_shop east East workshop
```

More on putting places down: [Places](/docs/core-places).

With [`nextm_mechanic`](/docs/nextm_mechanic), a mechanic on duty uses the same workshop to take charge of a vehicle: repair it, paint it, fit parts.

How it goes:

1. A driver stops there and presses the key.
2. Every mechanic on duty within 20 metres is asked for a price. The first to name one has the work.
3. The driver sees the price and chooses how to pay, or says no.
4. The mechanic works for a few seconds. Both stay there, and the vehicle doesn't move.
5. The driver pays, the vehicle is repaired. The company gets its share, the mechanic the rest.

If anything goes wrong before step 5, nobody pays. If the repair itself fails, the driver gets the money back.

**The workshop by itself:** it repairs without a mechanic too, for more. With a mechanic there, the driver chooses between the two.
**On duty, but somewhere else:** they are told that someone is waiting, and where, and the workshop can still do it by itself. With
`auto.always = false`, it does so only when no mechanic is on duty.

To go on duty, mechanics type [`/duty`](/docs/nextm_jobs#duty), which comes with `nextm_jobs`. The company account is the one
of [`nextm_society`](/docs/nextm_society). Salaries are paid as before, on top of this.

## Configuration

`resources/nextm_repair/config.luau`. After a change: `restart nextm_repair`. Times called `ms` are in thousandths of a second.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `reach` | number | `10` | Metres. A driver who goes further from the workshop is done |
| `accounts` | list | `{ "cash", "bank" }` | How a driver may pay, in the order shown |
| `kit.ms` | number | `15000` | How long it takes with a kit |
| `shop.type` | string | `"mechanic"` | Type of the jobs that do this work |
| `shop.distance` | number | `20` | Metres from the workshop a mechanic may be |
| `shop.min`, `shop.max` | number | `50`, `1500` | The limits of a mechanic's price |
| `shop.usual` | number | `300` | The price filled in at first |
| `shop.ms` | number | `10000` | How long the mechanic works |
| `shop.wait` | number | `45` | Seconds to answer: the mechanic, then the driver |
| `shop.pause` | number | `20` | Seconds before the same driver can call the mechanics again |
| `shop.share` | number | `50` | Percent of the price for the company. A job without a shared account gets none: all is the mechanic's |
| `shop.account` | string | `"bank"` | Where the mechanic's part goes |
| `auto.enabled` | boolean | `true` | The workshop works by itself when no mechanic is on duty |
| `auto.always` | boolean | `true` | Also when mechanics are on duty. `false`: only when none is |
| `auto.price` | number | `2000` | What that costs. Keep it above `shop.max`, or nobody needs a mechanic |
| `auto.ms` | number | `20000` | How long that takes |
| `failed.most`, `failed.minutes` | number | `3`, `30` | After this many repairs of one character that their game says failed, within this many minutes, no more until the oldest is past. Kits and workshops alike |
| `Config.text` | table | | Every text players read, by language |

## Good to know

- **Windows that aren't there:** to the game, a window that a model doesn't have is broken, even on a brand-new convertible. So a window counts
  once it was seen whole on a vehicle of that model, by any driver, and `nextm_repair` remembers it. Until then nobody pays for it.
- **The driver's game does the repair**, and says whether it worked. Someone who cheats with their game can repair without any of
  this, or say that a repair failed when it didn't, and get the kit or the money back. They can't get more than they paid.
- The platform repairs a vehicle only for the one whose game runs it, at the wheel. A mechanic can't do it from outside, so the driver
  stays in.
- The line `owed:` in the console means that money or a kit couldn't be given. It says how much, and to whom.
- Two mechanics can't be paid for one repair, and one mechanic has one repair at a time.
