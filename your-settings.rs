// The addresses and the key of your own NextM. As they are here, nothing is asked of any address:
// the launcher hosts and joins by address, and the server list and the updates stay empty.

/// Your site (site/), where players sign in. Without a slash at the end.
pub const SITE: &str = "https://nextm.example.invalid";
/// Your hub (hub/): the server list and the updates. With a slash at the end.
pub const HUB: &str = "https://hub.example.invalid/";
/// The public half of the key that signs your updates, 64 hex digits. All zeros: no update is taken.
pub const KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// The invite of your Discord, or nothing.
pub const DISCORD: &str = "";
