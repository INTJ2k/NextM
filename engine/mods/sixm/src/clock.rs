//! The time the map streaming goes by: the computer's own clock, and in a test one the test moves
//! by hand (the streaming simulator runs minutes of driving in seconds, and says itself what each
//! call of the game costs).

use std::time::Instant;

#[cfg(test)]
thread_local! {
    static AT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Now.
#[inline]
pub(crate) fn now() -> Instant {
    #[cfg(test)]
    if let Some(at) = AT.get() { return at; }
    Instant::now()
}

/// How long ago `then` was.
#[inline]
pub(crate) fn since(then: Instant) -> std::time::Duration {
    now().saturating_duration_since(then)
}

/// This thread's clock stands at `at` from now on (`None`: the computer's again).
#[cfg(test)]
pub(crate) fn set(at: Option<Instant>) { AT.set(at); }

/// Moves this thread's clock on, when a test holds it.
#[cfg(test)]
pub(crate) fn pass(d: std::time::Duration) { AT.set(AT.get().map(|t| t + d)); }

#[cfg(test)]
#[test]
fn a_test_moves_its_own_clock() {
    use std::time::Duration;
    let t = Instant::now();
    set(Some(t));
    pass(Duration::from_secs(3));
    assert_eq!(since(t), Duration::from_secs(3));
    set(None);
    assert!(now() >= t);
}
