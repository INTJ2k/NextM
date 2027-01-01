-- What the game's shops charge on this server, by item: the item's hash (8
-- hex digits) and its price in whole dollars. Items not listed keep the
-- game's own price. Every player's game is told when they join, and the
-- prices go back to the game's own when they leave.
--
-- To find an item's hash and the game's price for it, type /prices in the
-- game's chat on this server: prices.txt in FasterMP's folder
-- (%LOCALAPPDATA%\larp\mods-data\sixm) gets every item with a cash price.
-- `/prices <item>` says one item's price.
--
-- What the game reads these prices from is known for clothes; gun shops also
-- have their own overrides, not changed here; food,
-- tattoos, the mod shop, the barber and the phone may not use it. Not seen in
-- the game yet. A player's own game charges them, so a changed game can
-- still charge less: this is the price players see, not a check.
SHOP_PRICES = {
	-- ["1a2b3c4d"] = 150,
}
