# Blips

The marks of the game's map. These are the game's own pictures, photographed on its map one by one: click one to copy its
name, and give it to a kind of place in a script, or to a single place.

```lua
NextM.registerPlaceType("tattoos", {
	label = "Tattoo shop",
	prompt = "Get a tattoo",
	icon = "blip_store_tattoo",
}, function(player, place)
	player:notify(place.label)
end)
```

```text
/place set 12 icon blip_store_gun
```

## Blips made in game

Staff put marks on the map from `/admin`, under **Blips**: choose a family, then an icon by its picture, then a colour
it can take, then the name on the map and who sees it, everyone or one job. The blip goes where you stand.

- They show on the **whole map**, wherever the player is. They do nothing else: no key, no mark on the ground.
- The platform takes 100 marks from each resource (20 on older builds). Blips come first, nearest first, then the places
  near the player, as many as [`blips.max`](/docs/core-config-main#blips), 90 in all at most.
- Each one can be changed from its line: name and who sees it, icon, colour, moved where you stand, or removed.
- Who may: those who may use [`/place`](/docs/core-commands#place). They are places of the type `blip`, so `/place set` works on
  them too.

Scripts make the same kind of place with [`mapOnly = true`](/docs/core-places#registerplacetype).

## Which one to take

- **On a pin**: `blip_store_gun`, `blip_garage`, `blip_activity_golf`. These are for places.
- **Without a pin**: `blip_ambient_store_gun`, `blip_car`, the emojis. They are smaller. Before the platform had
  [colours](#colours) they came out black.
- **Unnamed**: only the game's code for it is known. Give the code in place of a name, `0x` included.

Many come as a pair: `blip_store_gun` is the pin, `blip_ambient_store_gun` the same drawing without it.

## All of them

<Blips />

*On GitHub this list is empty: see it on the site.*

## Colours

The first line is the colour of a pin, the second that of a drawing without one. Give it to a kind of place, or to one place:

```lua
NextM.registerPlaceType("pawnshop", {
	label = "Pawn shop",
	prompt = "Sell something",
	icon = "blip_store_pawn",
	colour = "green",
}, function(player, place)
	player:notify(place.label)
end)
```

```text
/place set 12 colour red
```

| | Colours |
|---|---|
| On a pin | `white`, `black`, `blue`, `green`, `pink`, `purple`, `red`, `teal`, `yellow` |
| Without a pin | `white`, `grey`, `blue`, `green`, `pink`, `purple`, `red`, `teal`, `yellow` |

White is what you get without a colour, and what shows the emojis as they are. These are the game's own colours: no other can be
made. NextM tells the two kinds apart by the name, so an unnamed blip without a pin stays black.

## In the list of the map

12 marks also have a row in the list beside the game's map, under *Personal*: a player picks one there and the
map goes to it. They are the nearest places, with room for up to four fuel stations among them, and the staff's blips take what is
left. The game keeps its other categories for its own places. In that list a coloured place can show another icon, its colour's.

## Zooming out

On the big map, some blips are still pictures when you zoom out, and others shrink to a small square until you zoom in.
It isn't the picture that decides. Each mark has a **style** too:

| Style | Zoomed out | The game uses it for |
|---|---|---|
| `blip_style_store_priority` | Picture | Barbers, clothes, tattoos, electronics |
| `blip_style_mission` | Picture, pink | Missions |
| `blip_style_center` | Picture, on black | |
| `blip_style_store` | Small square | Bars, petrol stations |
| `blip_style_store_robbable` | Small square | Food, convenience stores |
| `blip_style_activity` | Small square | Races |

The platform puts every blip of a script on `blip_style_store`. So **all of your places are small squares zoomed out**, whatever
their picture, and a script can't choose another style today.

## Where the names come from

The game keeps a code for each blip, not its name. We found the names by trying words until their code was the right one, so a
name here is the game's own. If you find another, tell us.
