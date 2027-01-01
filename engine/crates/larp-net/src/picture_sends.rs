//! Per-connection deduplication for immutable pictures on the large-file stream.
//! The request can time out on the client while it is still waiting for its turn.
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct PictureSends(Mutex<HashSet<String>>);

pub(super) struct Sending {
    queue: Arc<PictureSends>,
    digest: String,
}

impl PictureSends {
    pub(super) fn begin(self: &Arc<Self>, digest: &str) -> Option<Sending> {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !active.insert(digest.to_owned()) {
            return None;
        }
        Some(Sending { queue: self.clone(), digest: digest.to_owned() })
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.digest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_share_one_send_per_connection_until_finish_or_cancel() {
        let a = Arc::new(PictureSends::default());
        let b = Arc::new(PictureSends::default());
        let in_flight = a.begin("roof").unwrap();
        assert!(a.begin("roof").is_none());
        let other = b.begin("roof").unwrap();
        let wall = a.begin("wall").unwrap();
        drop(in_flight);
        assert!(a.begin("roof").is_some());
        assert!(a.begin("wall").is_none());
        assert!(b.begin("roof").is_none());
        drop((wall, other));
        assert!(b.begin("roof").is_some());
        assert!(a.begin("wall").is_some());
    }
}
