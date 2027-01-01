//! Players' bags of stolen goods, passed on to those near them.
use super::{Hub, ServerMsg, dist};
use crate::stash_bag::{EVENT, told, worn};

impl Hub {
    /// `id` says which bag it wears, or that it wears none.
    pub(super) fn pass_bag(&self, id: u32, args: &[serde_json::Value]) {
        let Some(bag) = worn(args) else { return };
        let Some(me) = self.peers.get(&id).filter(|p| p.alive || bag.is_none()) else {
            return;
        };
        let Some(at) = me.pos else { return };
        for (other, p) in &self.peers {
            if *other != id
                && p.zone == me.zone
                && p.pos
                    .is_some_and(|there| dist(there, at) <= super::RELEVANT)
            {
                let _ = p.tx.send(ServerMsg::Event {
                    name: EVENT.into(),
                    args: told(id, bag),
                });
            }
        }
    }
}
