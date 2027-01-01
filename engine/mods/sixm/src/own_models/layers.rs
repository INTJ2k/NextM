//! The server's models as layers, one finder for each resource ([`super::key_stage`]): what comes
//! while a city arrives is added, what goes is taken out, and the others stay in use as they are:
//! their routes stay bound, a part's two halves load through the same finder whatever comes or
//! goes between them, and only a new layer's keys are made. Only where two resources want the same
//! stock part or key is everything staged again at once.
use super::hook::{Find, Found, Site};
use super::swaps::{Lazy, Pick};
use super::{Live, bounds};
use std::sync::Arc;

pub(super) struct Layers(pub(super) Vec<Arc<Lazy>>);

impl Layers {
    /// Who answers a block: a layer's model of its own key routed to the slot loading now, in
    /// any layer, before a stock part changed by one (as one finder prefers them). The first
    /// layer whose half is the block's answers, a deliberate pass-through (`Found::No`) too:
    /// no other layer's half for the same donor block is tried after it. A retiring layer only
    /// claims the triangle halves of its own loads in flight (their receipts, on this thread).
    fn find_with(&self, b: &[u8], writable: bool, at: &dyn Site, loading: Option<(u8, u32)>) -> Found<'_> {
        let sha = super::watch::digest(b);
        // A load's triangle half first goes where its corners went in (its receipt), in any layer.
        let picks = [Pick::Receipted].into_iter().chain(loading.map(Pick::Slot)).chain([Pick::Stock]);
        for pick in picks {
            for l in &self.0 {
                if let Some(found) = l.find_pick(b, &sha, writable, at, pick) {
                    return found;
                }
            }
        }
        Found::No
    }

    /// The layers in use (not retiring).
    fn live(&self) -> impl Iterator<Item = &Arc<Lazy>> {
        self.0.iter().filter(|l| !l.is_retiring())
    }

    fn owner_of(&self, key: u64) -> Option<&Arc<Lazy>> {
        self.live().find(|l| l.has_key(key))
    }
}

impl Find for Layers {
    fn wants(&self, len: usize) -> bool {
        self.0.iter().any(|l| l.wants(len))
    }
    fn find(&self, b: &[u8], writable: bool, at: &dyn Site) -> Found<'_> {
        self.find_with(b, writable, at, super::slots::loading())
    }
}

impl Live for Layers {
    fn disable(&self) {
        for l in &self.0 { l.disable(); }
    }
    fn status(&self) -> String {
        let parts: Vec<String> = self.0.iter().map(|l| l.status()).filter(|s| !s.is_empty()).collect();
        format!("{} layer(s): {}", self.0.len(), parts.join("; "))
    }
    fn shapes(&self) -> Vec<bounds::Shape> {
        self.live().flat_map(|l| l.shapes()).collect()
    }
    fn keyed_digests(&self, key: u64) -> Vec<u64> {
        self.owner_of(key).map_or_else(Vec::new, |l| l.keyed_digests(key))
    }
    fn keyed_pieces(&self, key: u64) -> Vec<(u64, Arc<Vec<super::collision::Piece>>)> {
        self.owner_of(key).map_or_else(Vec::new, |l| l.keyed_pieces(key))
    }
    fn keyed_grown(&self, key: Option<u64>) -> Vec<(u64, u64, bounds::Shape)> {
        match key {
            Some(k) => self.owner_of(k).map_or_else(Vec::new, |l| l.keyed_grown(Some(k))),
            None => self.live().flat_map(|l| l.keyed_grown(None)).collect(),
        }
    }
    fn each_key(&self, key: &mut dyn FnMut(u64)) {
        for l in self.live() { l.each_key(key); }
    }
    fn keyed_waiting(&self, key: u64) -> (usize, Vec<u64>) {
        self.owner_of(key).map_or((0, Vec::new()), |l| l.keyed_waiting(key))
    }
}
