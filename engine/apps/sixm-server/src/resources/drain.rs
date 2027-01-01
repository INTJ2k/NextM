//! The resources' thread takes the messages that wait together, and runs the
//! rest of its pass (timers, flushes, samples) once after them, not once after
//! each. It goes on to the next message only while the last one left nothing
//! that the rest of the pass would do: no timer due, no deferred event, no
//! change waiting to be sent. So the scripts see the same order and the same
//! timer times as with a pass per message; a burst of events that leave
//! nothing behind costs one pass, not one each.
use super::{Host, In};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// At most this many messages are taken in one pass.
pub(super) const MOST: usize = 256;
/// A pass takes messages for at most this long: the rest of it never waits longer.
pub(super) const MOST_TIME: Duration = Duration::from_millis(2);

/// Whether the thread may go on to the next message after `i`. Only messages
/// that change nothing on the server's side but through the scripts: joins,
/// leaves, deaths, console lines, commands and the games' own `sixm:` events
/// change state the rest of the pass sends, and `Wake` is for the callbacks
/// that run before it.
fn passes(i: &In) -> bool {
    match i {
        In::Event { name, .. } => !name.starts_with("sixm:"),
        In::Fired { .. }
        | In::Impact { .. }
        | In::Explosion { .. }
        | In::WantedChanged { .. }
        | In::WantedReconcile(_)
        | In::Arrest { .. }
        | In::Busted { .. }
        | In::PedKilled { .. }
        | In::ShopRobbery { .. }
        | In::Respawned(_) => true,
        In::Wake
        | In::Joined(..)
        | In::ConnectEnded(_)
        | In::Left(..)
        | In::Died { .. }
        | In::Command { .. }
        | In::Console(..)
        | In::Settle(_)
        | In::Announce(..)
        | In::Connecting { .. } => false,
    }
}

impl Host {
    /// Takes `first`, then the messages waiting after it, while each left
    /// nothing for the rest of the pass ([`Host::quiet`]), up to [`MOST`] of
    /// them or for [`MOST_TIME`]. Whether a `Settle` was taken: the thread
    /// ends.
    pub(super) fn take_waiting(&mut self, first: In, rx: &mpsc::Receiver<In>) -> bool {
        let start = Instant::now();
        let mut i = first;
        for n in 1.. {
            let more = passes(&i);
            self.take(i);
            if !more || n >= MOST || start.elapsed() >= MOST_TIME || !self.quiet() {
                break;
            }
            i = match rx.try_recv() {
                Ok(i @ In::Settle(_)) => {
                    self.take(i);
                    return true;
                }
                Ok(i) => i,
                Err(_) => break,
            };
        }
        false
    }

    /// Whether the rest of the pass has nothing to do for what was taken: no
    /// timer due, no event put off ([`Host::do_later`]: `take` runs those
    /// already, so this only guards that), nothing the scripts
    /// changed waiting to be sent or told. What it does on its own (samples of
    /// the players, the throttled looks) waits for the end of the pass. A
    /// step of the rest that sends what the scripts changed needs its check
    /// here.
    pub(super) fn quiet(&self) -> bool {
        self.later.borrow().is_empty()
            && !self.running.values().any(|r| r.vm.due())
            && !self.player_data.borrow().pending()
            && !self.entity_data.borrow().pending()
            && !self.downs.borrow().pending()
            && !self.holds.borrow().pending()
            && !self.watches.borrow().pending()
            && !self.npcs.borrow().pending()
            && !(self.world_peds.borrow().has_ready() && self.handle.world_ped_updates_pending())
            && !self.targets.borrow().pending()
            && !self.systems.borrow().pending()
            && !self.doors.borrow().pending()
            && !self.props.borrow().pending()
    }
}
