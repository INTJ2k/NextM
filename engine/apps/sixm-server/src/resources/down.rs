//! Players kept down: `down(id, on, opts?)` tells player `id`'s own game to
//! keep its character down (or let it up), which that game does with
//! `health.down` (see the client's `down`): lifted in place from a death
//! before the game's own respawn, kept lying, and sent as down (`"DN01"`), so
//! every other game keeps its copy where it fell until it is let up.
//!
//! The down state is the calling resource's: another resource can't let the
//! player up, and they are let up when it stops. A player who leaves is
//! forgotten. Games are told in the props' event ([`super::attached::EVENT`])
//! with a kind of its own, `("down", on, ragdoll)`, which an older game passes
//! over; the scripts hear `player_down(id, on)`.

use std::collections::BTreeMap;

use sixm_script::Json;

/// What to tell: player `id`'s game, and the scripts when `changed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tell {
    pub id: u32,
    pub on: bool,
    /// Their game keeps them lying with the fight's fall (else the script's own pose).
    pub ragdoll: bool,
    /// Down or up changed: the scripts hear `player_down`.
    pub changed: bool,
}

/// Who is kept down, by which resource copy and how, and what is still to be told.
#[derive(Default)]
pub struct Downs {
    by: BTreeMap<u32, (u64, bool)>,
    out: Vec<Tell>,
}

impl Downs {
    /// `down(id, on, {ragdoll})` from resource copy `owner`; `here`: player
    /// `id` is on the server. `Ok(true)` when down or up changed, `Ok(false)`
    /// when it already was so (a new `ragdoll` is still told), or why not.
    pub fn down(
        &mut self,
        owner: u64,
        id: u32,
        on: bool,
        ragdoll: bool,
        here: bool,
    ) -> Result<bool, &'static str> {
        if !here {
            return Err("no such player");
        }
        match (self.by.get(&id).copied(), on) {
            (Some((o, _)), _) if o != owner => Err("kept down by another resource"),
            (None, false) => Ok(false),
            (Some((_, was)), true) => {
                if was != ragdoll {
                    self.by.insert(id, (owner, ragdoll));
                    self.out.push(Tell {
                        id,
                        on,
                        ragdoll,
                        changed: false,
                    });
                }
                Ok(false)
            }
            (None, true) => {
                self.by.insert(id, (owner, ragdoll));
                self.out.push(Tell {
                    id,
                    on,
                    ragdoll,
                    changed: true,
                });
                Ok(true)
            }
            (Some(_), false) => {
                self.by.remove(&id);
                self.out.push(Tell {
                    id,
                    on,
                    ragdoll: false,
                    changed: true,
                });
                Ok(true)
            }
        }
    }

    /// Whether a resource here keeps player `id` down.
    pub fn held(&self, id: u32) -> bool {
        self.by.contains_key(&id)
    }

    /// A replacement game starts empty even when the player never left.
    /// A pending change (including one from player_joined) already tells it.
    pub fn joined(&mut self, id: u32) {
        if let Some(&(_, ragdoll)) = self.by.get(&id)
            && !self.out.iter().any(|t| t.id == id)
        {
            self.out.push(Tell {
                id,
                on: true,
                ragdoll,
                changed: false,
            });
        }
    }

    /// Resource copy `owner` stopped: whom it kept down is let up.
    pub fn stopped(&mut self, owner: u64) {
        let gone: Vec<u32> = self
            .by
            .iter()
            .filter(|(_, (o, _))| *o == owner)
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.by.remove(&id);
            self.out.push(Tell {
                id,
                on: false,
                ragdoll: false,
                changed: true,
            });
        }
    }

    /// Player `id` left: nothing to tell their game, nor the scripts (they
    /// hear `player_left`).
    pub fn left(&mut self, id: u32) {
        self.by.remove(&id);
        self.out.retain(|t| t.id != id);
    }

    /// Whether something waits to be told.
    pub fn pending(&self) -> bool {
        !self.out.is_empty()
    }

    /// What to tell, in order: each player's game gets [`args`], and the
    /// scripts `player_down(id, on)` for each change.
    pub fn take(&mut self) -> Vec<Tell> {
        std::mem::take(&mut self.out)
    }
}

/// The props' event's arguments that tell a game its player is down or up.
pub fn args(on: bool, ragdoll: bool) -> Vec<Json> {
    vec![Json::from("down"), Json::from(on), Json::from(ragdoll)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tell(id: u32, on: bool, ragdoll: bool, changed: bool) -> Tell {
        Tell {
            id,
            on,
            ragdoll,
            changed,
        }
    }

    #[test]
    fn a_resource_keeps_a_player_down_and_lets_them_up_once_each() {
        let mut d = Downs::default();
        assert_eq!(d.down(1, 7, true, true, true), Ok(true));
        assert_eq!(d.down(1, 7, true, true, true), Ok(false), "already down");
        assert!(d.held(7));
        assert_eq!(d.take(), [tell(7, true, true, true)]);
        // Another pose is told to the game, but it is no change for the scripts.
        assert_eq!(d.down(1, 7, true, false, true), Ok(false));
        assert_eq!(d.take(), [tell(7, true, false, false)]);
        assert_eq!(d.down(1, 7, false, true, true), Ok(true));
        assert_eq!(d.down(1, 7, false, true, true), Ok(false), "already up");
        assert!(!d.held(7));
        assert_eq!(d.take(), [tell(7, false, false, true)]);
        assert!(d.take().is_empty());
        assert_eq!(d.down(1, 9, true, true, false), Err("no such player"));
        assert!(d.take().is_empty());
        assert_eq!(
            args(true, false),
            [Json::from("down"), Json::from(true), Json::from(false)]
        );
    }

    #[test]
    fn a_returning_game_gets_the_current_hold_once_without_a_script_change() {
        let mut d = Downs::default();
        d.joined(7);
        assert!(d.take().is_empty());
        d.down(1, 7, true, true, true).unwrap();
        d.joined(7);
        assert_eq!(d.take(), [tell(7, true, true, true)]);
        d.down(1, 8, true, false, true).unwrap();
        d.joined(7);
        assert_eq!(
            d.take(),
            [tell(8, true, false, true), tell(7, true, true, false)]
        );
        d.down(1, 7, true, false, true).unwrap();
        d.joined(7);
        assert_eq!(d.take(), [tell(7, true, false, false)]);
        d.down(1, 7, false, false, true).unwrap();
        d.joined(7);
        assert_eq!(d.take(), [tell(7, false, false, true)]);
        d.left(8);
        d.joined(8);
        assert!(d.take().is_empty());
    }

    #[test]
    fn only_the_resource_that_put_a_player_down_lets_them_up() {
        let mut d = Downs::default();
        d.down(1, 7, true, true, true).unwrap();
        assert_eq!(
            d.down(2, 7, false, true, true),
            Err("kept down by another resource")
        );
        assert_eq!(
            d.down(2, 7, true, true, true),
            Err("kept down by another resource")
        );
        d.down(2, 8, true, true, true).unwrap();
        d.take();
        // Its stop lets its own up only.
        d.stopped(1);
        assert_eq!(d.take(), [tell(7, false, false, true)]);
        assert!(!d.held(7) && d.held(8));
    }

    #[test]
    fn a_player_who_leaves_is_forgotten_without_a_word() {
        let mut d = Downs::default();
        d.down(1, 7, true, true, true).unwrap();
        d.left(7);
        assert!(d.take().is_empty() && !d.held(7));
        d.stopped(1);
        assert!(d.take().is_empty());
    }
}
