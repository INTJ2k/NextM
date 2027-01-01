//! Pictures a map part's compact files name without holding them (`sixm_script::compact`): asked
//! of the server by their SHA-256, once however many parts wear them, and kept with the other
//! resource files on disk. Everything here works by the digest alone, so what comes is checked
//! against the name it was asked by. A picture that doesn't come never holds its models back:
//! they stand there in plain grey.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// These share the serial transfer queue with area meshes. Leave room for roads.
const AT_ONCE: usize = 6;
/// A quiet connection can retry sooner than one still delivering pictures.
const MAX_WAIT: Duration = Duration::from_secs(90);
const PATIENCE: Duration = Duration::from_secs(12);
const TRIES: u8 = 5;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    /// Named, not looked for yet.
    New(u64),
    /// The disk thread looks in the cache.
    Disk,
    /// Attempt, time sent and last progress on the shared transfer queue.
    Asked(u8, Instant, Instant),
}

static WANTED: Mutex<BTreeMap<String, State>> = Mutex::new(BTreeMap::new());

fn wanted() -> std::sync::MutexGuard<'static, BTreeMap<String, State>> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the resources do next for one picture.
#[derive(PartialEq, Debug)]
pub enum Next {
    /// Look in the cache ([`crate::resources`]' disk thread), then [`missing`] or [`came`].
    Look(String),
    /// Ask the server for it.
    Ask(String),
}

/// A model wears the picture of `digest`, and it isn't here (any thread).
pub fn need(digest: &str) {
    wanted().entry(digest.to_owned()).or_insert_with(new_request);
}

fn new_request() -> State {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    State::New(NEXT.fetch_add(1, Ordering::Relaxed))
}

/// What is due at `now`: `waits` says whether a model still waits for it (one that doesn't is
/// forgotten). Bounded: [`AT_ONCE`] on their way.
pub fn due(now: Instant, waits: impl Fn(&str) -> bool) -> Vec<Next> {
    due_ranked(&mut wanted(), now, waits, crate::own_models::picture_on_screen)
}

#[cfg(test)]
fn due_in(w: &mut BTreeMap<String, State>, now: Instant, waits: impl Fn(&str) -> bool) -> Vec<Next> {
    due_ranked(w, now, waits, |_| true)
}

fn overdue(now: Instant, tries: u8, sent: Instant, progress: Instant) -> bool {
    let quiet = PATIENCE.saturating_mul(1 << tries.saturating_sub(1).min(3));
    now.saturating_duration_since(sent) >= MAX_WAIT
        || now.saturating_duration_since(progress.max(sent)) >= quiet
}

fn due_ranked(
    w: &mut BTreeMap<String, State>,
    now: Instant,
    waits: impl Fn(&str) -> bool,
    on_screen: impl Fn(&str) -> bool,
) -> Vec<Next> {
    w.retain(|d, s| *s == State::Disk || waits(d));
    let going = w.values().filter(|s| match **s {
        State::New(_) => false,
        State::Disk => true,
        State::Asked(n, sent, progress) => !overdue(now, n, sent, progress),
    }).count();
    if going >= AT_ONCE {
        return Vec::new();
    }
    // An area can register hundreds of pictures for distant or hidden parts.
    // Keep their wishes until a shape actually needs the picture. This leaves
    // the serial network queue available for the player's current view.
    let mut ready: Vec<_> = w.iter_mut().filter_map(|(d, s)| {
        let order = match *s {
            State::New(seq) => (1, seq),
            State::Asked(n, sent, progress) if n < TRIES && overdue(now, n, sent, progress) => (0, 0),
            _ => return None,
        };
        on_screen(d).then_some((order, d, s))
    }).collect();
    ready.sort_by_key(|r| r.0);
    let mut out = Vec::new();
    for (_, d, s) in ready.into_iter().take(AT_ONCE - going) {
        match *s {
            State::New(_) => {
                *s = State::Disk;
                out.push(Next::Look(d.clone()));
            }
            State::Asked(n, ..) => {
                *s = State::Asked(n + 1, now, now);
                out.push(Next::Ask(d.clone()));
            }
            State::Disk => unreachable!(),
        }
    }
    out
}

/// The cache doesn't have it: whether the server is to be asked now.
pub fn missing(digest: &str, now: Instant) -> bool {
    match wanted().get_mut(digest) {
        Some(s @ State::Disk) => { *s = State::Asked(1, now, now); true }
        _ => false,
    }
}

/// It is here (or can't be used): not asked for again.
pub fn came(digest: &str) {
    delivered(&mut wanted(), digest, Instant::now());
}

fn delivered(w: &mut BTreeMap<String, State>, digest: &str, now: Instant) {
    // Disk hits aren't evidence of a healthy network. A server reply is.
    if let Some(State::Asked(..)) = w.remove(digest) {
        for state in w.values_mut() {
            if let State::Asked(_, _, progress) = state {
                *progress = now;
            }
        }
    }
}

/// Whether the server was asked for it, or is about to be.
pub fn asked(digest: &str) -> bool {
    wanted().contains_key(digest)
}

/// Another server: what was asked of the last one is asked anew.
pub fn new_server() {
    for s in wanted().values_mut() {
        if matches!(s, State::Asked(..)) { *s = new_request(); }
    }
}

/// How many are named and not here, and how many of those were given up on.
pub fn waiting() -> (usize, usize) {
    let w = wanted();
    let now = Instant::now();
    let failed = w.values().filter(|s| matches!(s, State::Asked(n, at, last)
        if *n >= TRIES && overdue(now, *n, *at, *last))).count();
    (w.len(), failed)
}

/// The PNG in what came for `digest` (`None`: not that picture).
pub fn checked(digest: &str, encoded: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    if encoded.len() > sixm_script::model_picture::MAX_PNG_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let png = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
    (larp_net::update::sha256_hex(&png) == digest).then_some(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_shapes_jump_a_full_batch_of_prefetch_without_reasking_in_flight() {
        let mut w: BTreeMap<_, _> = (0..AT_ONCE).map(|n| (format!("prefetch{n}"), new_request())).collect();
        w.insert("skyline".into(), new_request());
        let now = Instant::now();
        let batch = due_ranked(&mut w, now, |_| true, |d| d == "skyline");
        assert_eq!(batch, [Next::Look("skyline".into())]);
        assert!(due_ranked(&mut w, now, |_| true, |d| d == "skyline").is_empty());
        let turn = due_ranked(&mut w, now, |_| true, |d| d == "prefetch0");
        assert_eq!(turn, [Next::Look("prefetch0".into())]);
    }

    #[test]
    fn serialized_replies_do_not_queue_duplicates_but_a_lost_request_recovers() {
        let start = Instant::now();
        let asked = State::Asked(1, start, start);
        let mut w = BTreeMap::from([("first".into(), asked), ("last".into(), asked)]);
        delivered(&mut w, "first", start + Duration::from_secs(10));
        assert!(due_in(&mut w, start + Duration::from_secs(19), |_| true).is_empty());
        w.insert("disk".into(), State::Disk);
        delivered(&mut w, "disk", start + Duration::from_secs(20));
        assert_eq!(due_in(&mut w, start + Duration::from_secs(22), |_| true), [Next::Ask("last".into())]);
        assert!(due_in(&mut w, start + Duration::from_secs(35), |_| true).is_empty());
        assert!(overdue(start + MAX_WAIT, 1, start, start + MAX_WAIT));
    }

    #[test]
    fn earlier_models_get_their_pictures_before_later_hashes() {
        let mut w = BTreeMap::from([("z".to_owned(), new_request()), ("a".to_owned(), new_request())]);
        assert_eq!(due_in(&mut w, Instant::now(), |_| true), [Next::Look("z".into()), Next::Look("a".into())]);
    }

    #[test]
    fn a_picture_is_looked_for_then_asked_for_then_given_up_on() {
        let t = Instant::now();
        let mut w: BTreeMap<String, State> = (0..AT_ONCE + 4).map(|i| (format!("p{i:02}"), new_request())).collect();
        // One full batch. One nobody waits for any more is forgotten.
        let first = due_in(&mut w, t, |d| d != "p00");
        assert_eq!(first, (1..=AT_ONCE).map(|i| Next::Look(format!("p{i:02}"))).collect::<Vec<_>>());
        assert_eq!(due_in(&mut w, t, |_| true), []);
        // Not in the cache: asked, and the next ones wait for room.
        for i in 1..=AT_ONCE { w.insert(format!("p{i:02}"), State::Asked(1, t, t)); }
        assert_eq!(due_in(&mut w, t + PATIENCE / 2, |_| true), []);
        w.remove("p01");
        assert_eq!(due_in(&mut w, t + PATIENCE / 2, |_| true), [Next::Look(format!("p{:02}", AT_ONCE + 1))]);
        // Lost asks go again, a few times, then never: those behind them get their turn.
        w.retain(|d, _| d == "p02");
        let mut now = t;
        for n in 2..=TRIES {
            now += MAX_WAIT;
            assert_eq!(due_in(&mut w, now, |_| true), [Next::Ask("p02".into())]);
            assert_eq!(w["p02"], State::Asked(n, now, now));
        }
        for i in 20..20 + AT_ONCE { w.insert(format!("p{i}"), new_request()); }
        assert_eq!(due_in(&mut w, now + MAX_WAIT, |_| true).len(), AT_ONCE);
        assert_eq!(w["p02"], State::Asked(TRIES, now, now));
    }

    #[test]
    fn only_the_picture_asked_for_is_taken() {
        use base64::Engine as _;
        let png = b"some bytes".to_vec();
        let digest = larp_net::update::sha256_hex(&png);
        let text = base64::engine::general_purpose::STANDARD.encode(&png);
        assert_eq!(checked(&digest, &text), Some(png));
        assert_eq!(checked(&"ab".repeat(32), &text), None);
        assert_eq!(checked(&digest, "?"), None);
        assert_eq!(checked(&digest, &"A".repeat(12 << 20)), None);
    }
}
