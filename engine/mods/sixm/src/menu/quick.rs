//! Quick Play chooses from the live directory only. Never resolve arbitrary hostnames,
//! send a Fluxer identity, change mode or install another build to find a game.
use super::*;
use larp_net::counts::QuickResult;
use larp_net::ping::Answer;
use std::collections::HashMap;
use std::net::SocketAddr;

const LIMIT: usize = 3;

// Rank broad latency differences before familiar hosts. Nearby choices
// within one tier still benefit from a recent successful admission.
fn latency_tier(ms: u128) -> u8 {
    match ms {
        0..=100 => 0,
        101..=200 => 1,
        _ => 2,
    }
}

fn report(result: QuickResult) {
    #[cfg(windows)]
    crate::counts::quick_finished(result);
    #[cfg(not(windows))]
    let _ = result;
}
const MAX_AGE: u64 = 90;

fn restricted(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("18+")
        || text.contains("invite only")
        || text.contains("white list")
        || text.contains("allow list")
        || text.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word,
                "whitelist"
                    | "whitelisted"
                    | "allowlist"
                    | "allowlisted"
                    | "private"
                    | "password"
                    | "passworded"
                    | "invite"
                    | "locked"
                    | "closed"
                    | "staff"
                    | "adult"
                    | "nsfw"
                    | "maintenance"
            )
        })
}

fn public_target(s: &Listed) -> Option<String> {
    if let Ok(address) = s.join.parse::<SocketAddr>() {
        return (address.port() != 0 && larp_net::ping::is_public(address.ip()))
            .then(|| address.to_string());
    }
    // The project's own compatible free-roam entry uses a managed tunnel.
    // A display name or an "official" tag never grants this exception.
    let (hostname, port) = s.join.rsplit_once(':')?;
    let label = hostname.strip_suffix(".tun.ply.gg")?;
    (s.key == larp_net::meet::INTRODUCER
        && !label.is_empty()
        && label.len() <= 63
        && label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && port
            .parse::<u16>()
            .is_ok_and(|p| p != 0 && p == s.listing.port))
    .then(|| s.join.clone())
}

pub(super) fn eligible(s: &Listed, now: u64, story: bool) -> Option<String> {
    let l = &s.listing;
    let address = public_target(s)?;
    let hex = |v: &str| v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit());
    (hex(&s.key)
        && hex(&l.fingerprint)
        && s.seen.abs_diff(now) <= MAX_AGE
        && l.version == larp_net::proto::VERSION
        && l.occupancy() < l.max_players as usize
        && wants_story(&l.name) == story
        && !access::build_hint(&l.tags, larp_net::BUILD).1
        && !l.tags.iter().any(|t| t == "restarting")
        && !fluxer_required(s)
        && !restricted(&l.name)
        && access::summary(s).is_empty()
        && !restricted(&l.description)
        && !l.tags.iter().any(|t| restricted(t)))
    .then_some(address)
}

/// A response belongs to one listing, address and certificate together.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    key: String,
    pin: String,
    address: String,
    // A tagged ping cannot silently turn into an unverified legacy pick
    // when the directory refreshes during this search.
    needs_build_check: bool,
}

impl Identity {
    fn from_row(s: &Listed, address: String) -> Self {
        Self {
            key: s.key.to_ascii_lowercase(),
            pin: s.listing.fingerprint.to_ascii_lowercase(),
            address,
            needs_build_check: access::build_hint(&s.listing.tags, larp_net::BUILD)
                .0
                .is_none(),
        }
    }
    fn overlaps(&self, other: &Self) -> bool {
        self.key == other.key || self.pin == other.pin || self.address == other.address
    }
}

const CHECKS: usize = 8;
const WAIT: Duration = Duration::from_millis(1800);
const VALID: Duration = Duration::from_secs(20);

type Answers = Vec<(Identity, Option<Answer>)>;

pub(super) struct Search {
    worker: std::thread::JoinHandle<Answers>,
    started: Instant,
    story: bool,
    active: bool,
}

impl State {
    pub(super) fn remember_admission(&mut self, pin: &str, now: Instant) {
        if pin.is_empty() {
            return;
        }
        self.compatible
            .retain(|(p, _)| !p.eq_ignore_ascii_case(pin));
        if self.compatible.len() >= 64 {
            self.compatible.remove(0);
        }
        self.compatible.push((pin.to_ascii_lowercase(), now));
    }

    pub(super) fn skip_candidate(&mut self, wrong_build: bool, now: Instant) {
        let Some(join) = &self.joining else { return };
        let pin = join.server.listing.fingerprint.clone();
        if !pin.is_empty() {
            self.skip_pin(&pin, wrong_build, now);
        }
        if let Some(run) = &mut self.quick {
            run.advance = true;
            run.mismatch |= wrong_build;
        }
    }

    fn skip_pin(&mut self, pin: &str, wrong_build: bool, now: Instant) {
        // Refused and Disconnected may describe the same failure.
        self.skipped.retain(|(p, _)| !p.eq_ignore_ascii_case(pin));
        if self.skipped.len() >= 64 {
            self.skipped.remove(0);
        }
        self.skipped.push((pin.to_owned(), now));
        if wrong_build {
            self.compatible
                .retain(|(p, _)| !p.eq_ignore_ascii_case(pin));
        }
    }

    pub(super) fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(|job| job.active)
    }

    pub(super) fn cancel_search(&mut self) {
        if let Some(job) = &mut self.search
            && job.active
        {
            job.active = false;
            report(QuickResult::Cancelled);
        }
    }

    pub(super) fn finish_quick(&mut self, result: QuickResult) -> bool {
        let Some(run) = self.quick.take() else {
            return false;
        };
        report(run.outcome(result));
        run.mismatch
    }
}

#[derive(Default)]
pub(super) struct Run {
    verified: Vec<(Identity, Duration)>,
    admitted: Vec<(String, Instant)>,
    mismatch: bool,
    started: Option<Instant>,
    story: bool,
    tried: usize,
    pub(super) advance: bool,
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}

// Prefer hosts that have admitted this client recently, then hosts advertising
// a compatible policy. Eligibility is checked first, including explicit conflicts.
fn compatibility(s: &Listed, admitted: &[(String, Instant)]) -> u8 {
    if admitted.iter().any(|(pin, at)| {
        at.elapsed() < Duration::from_secs(1800) && pin.eq_ignore_ascii_case(&s.listing.fingerprint)
    }) {
        0
    } else if access::build_hint(&s.listing.tags, larp_net::BUILD)
        .0
        .is_some()
    {
        1
    } else {
        2
    }
}

/// A cached ping is only a hint for the shortlist. Even the project server
/// must answer the current search before it can be selected.
fn shortlist(
    servers: &[Listed],
    now: u64,
    story: bool,
    pings: &HashMap<String, u32>,
    skipped: &[(String, Instant)],
    admitted: &[(String, Instant)],
) -> Vec<Identity> {
    let mut choices: Vec<_> = servers
        .iter()
        .filter_map(|s| {
            let address = eligible(s, now, story)?;
            if skipped
                .iter()
                .any(|(pin, _)| pin.eq_ignore_ascii_case(&s.listing.fingerprint))
            {
                return None;
            }
            let n = s.listing.occupancy();
            let key = (
                // A missing cached measurement still gets a live check.
                pings.get(&s.key).is_some_and(|&ms| ms > 200),
                compatibility(s, admitted),
                s.key != larp_net::meet::INTRODUCER,
                n == 0,
                pings.get(&s.key).copied().unwrap_or(u32::MAX) / 40,
                std::cmp::Reverse(n),
                now.saturating_sub(s.seen),
            );
            Some((key, Identity::from_row(s, address)))
        })
        .collect();
    choices.sort_by_key(|(key, _)| *key);
    let mut targets: Vec<Identity> = Vec::new();
    for (_, id) in choices {
        if !targets.iter().any(|other| other.overlaps(&id)) {
            targets.push(id);
            if targets.len() == CHECKS {
                break;
            }
        }
    }
    targets
}

fn request(id: &Identity, build: u32) -> (larp_net::ping::Target, Option<u32>) {
    (
        larp_net::ping::Target {
            address: id.address.clone(),
            fingerprint: id.pin.clone(),
            private_ok: false,
        },
        id.needs_build_check.then_some(build),
    )
}

fn check(targets: Vec<Identity>) -> Answers {
    let requests: Vec<_> = targets
        .iter()
        .map(|id| request(id, crate::update::BUILD))
        .collect();
    let answers = larp_net::ping::check_targets(&requests, WAIT);
    targets.into_iter().zip(answers).collect()
}

impl Run {
    pub(super) fn pick_number(&self) -> usize {
        self.tried
    }

    fn outcome(&self, result: QuickResult) -> QuickResult {
        if self.tried > 1 && result == QuickResult::First {
            QuickResult::Recovered
        } else {
            result
        }
    }

    fn from_answers(answers: Answers, started: Instant, story: bool) -> Self {
        Self {
            verified: answers
                .into_iter()
                .filter_map(|(id, answer)| {
                    let rtt = match (id.needs_build_check, answer?) {
                        (true, Answer::Compatible(rtt)) | (false, Answer::Ping(rtt)) => rtt,
                        _ => return None,
                    };
                    Some((id, rtt))
                })
                .collect(),
            started: Some(started),
            story,
            ..Default::default()
        }
    }

    fn pick<'a>(&mut self, servers: &'a [Listed], now: u64, story: bool) -> Option<&'a Listed> {
        if self.tried >= LIMIT || self.story != story || self.started?.elapsed() > VALID {
            return None;
        }
        let (s, index, _) = servers
            .iter()
            .filter_map(|s| {
                let id = Identity::from_row(s, eligible(s, now, story)?);
                let (index, (_, ping)) = self
                    .verified
                    .iter()
                    .enumerate()
                    .find(|(_, (v, _))| v == &id)?;
                Some((s, index, *ping))
            })
            .min_by_key(|(s, _, ping)| {
                let n = s.listing.occupancy();
                (
                    // Every remaining untagged server passed a live build
                    // check. A tag alone shouldn't beat a much faster host.
                    latency_tier(ping.as_millis()),
                    self.tried + 1 == LIMIT && s.key != larp_net::meet::INTRODUCER,
                    n == 0,
                    compatibility(s, &self.admitted) != 0,
                    s.listing.max_players.saturating_sub(n as u32) <= 1,
                    ping.as_millis() / 40,
                    std::cmp::Reverse(n),
                    *ping,
                    now.saturating_sub(s.seen),
                )
            })?;
        self.verified.swap_remove(index);
        self.tried += 1;
        self.advance = false;
        Some(s)
    }
}

pub(super) fn start(m: &Mod, servers: &[Listed]) -> Result<(), &'static str> {
    if net::destination().is_some()
        || with(|s| s.joining.is_some() || s.quick.is_some() || s.searching())
        || crate::update::server::pending().is_some()
    {
        return Err("Finish your current join or disconnect first.");
    }
    if !valid_name(&net::name(m)) {
        set_setup(m, None, None);
        return Ok(());
    }
    let story = story::active(m);
    if story::must_switch(m, story) {
        return Err("Wait for your game mode to load first.");
    }
    let pings = if browse::pings_on(m) {
        browse::recent_pings(servers)
    } else {
        HashMap::new()
    };
    let skipped = with(|s| {
        s.skipped
            .retain(|(_, at)| at.elapsed() < Duration::from_secs(300));
        s.silent
            .retain(|(_, at)| at.elapsed() < Duration::from_secs(30));
        s.skipped
            .iter()
            .chain(&s.silent)
            .cloned()
            .collect::<Vec<_>>()
    });
    let targets = with(|s| {
        shortlist(
            servers,
            now_seconds(),
            story,
            &pings,
            &skipped,
            &s.compatible,
        )
    });
    if targets.is_empty() {
        browse::refresh(m);
        return Err("No open matches in this mode. Refreshing the list. Try again shortly.");
    }
    with(|s| {
        if let Some(job) = &s.search
            && !job.worker.is_finished()
        {
            return Err("Finishing the last search. Try again in a moment.");
        }
        if let Some(old) = s.search.take() {
            let _ = old.worker.join();
        }
        let started = Instant::now();
        let worker = std::thread::Builder::new()
            .name("quick-play".into())
            .spawn(move || check(targets))
            .map_err(|_| "Could not start Quick Play. Choose a server manually.")?;
        s.search = Some(Search {
            worker,
            started,
            story,
            active: true,
        });
        s.confirm = None;
        s.note = None;
        Ok(())
    })?;
    #[cfg(windows)]
    crate::counts::quick_search(false);
    Ok(())
}

pub(super) fn tick(m: &Mod, servers: &[Listed], list_error: bool) {
    let Some(job) = with(|s| {
        if s.search.as_ref().is_some_and(|j| j.worker.is_finished()) {
            s.search.take()
        } else {
            None
        }
    }) else {
        return;
    };
    let answers = job.worker.join().unwrap_or_default();
    if !job.active {
        return;
    }
    if !browser_open()
        || with(|s| s.setup.is_some() || s.joining.is_some())
        || net::destination().is_some()
        || crate::update::server::pending().is_some()
    {
        report(QuickResult::Cancelled);
        return;
    }
    let mismatch = answers
        .iter()
        .any(|(_, a)| matches!(a, Some(Answer::WrongBuild)));
    with(|s| {
        for (id, answer) in &answers {
            if matches!(answer, Some(Answer::WrongBuild)) {
                s.skip_pin(&id.pin, true, Instant::now());
            } else if answer.is_none() || matches!(answer, Some(Answer::Refused)) {
                if s.silent.len() >= 64 {
                    s.silent.remove(0);
                }
                s.silent.push((id.pin.clone(), Instant::now()));
            }
        }
        let mut run = Run::from_answers(answers, job.started, job.story);
        run.admitted.clone_from(&s.compatible);
        s.quick = Some(run);
    });
    if !list_error && next(m, servers) {
        return;
    }
    with(|s| {
        s.quick = None;
        s.note = Some((
            (if mismatch {
                "No reachable match for your build. Refreshing servers."
            } else {
                "No reachable match. Refreshing servers. Try again or choose one manually."
            })
            .into(),
            Tone::Warn,
        ));
    });
    #[cfg(windows)]
    crate::counts::quick_search(true);
    browse::refresh(m);
}

pub(super) fn shutdown() {
    if let Some(job) = with(|s| {
        s.cancel_search();
        s.finish_quick(QuickResult::Cancelled);
        s.search.take()
    }) {
        let _ = job.worker.join();
    }
}

fn next(m: &Mod, servers: &[Listed]) -> bool {
    let story = story::active(m);
    if story::must_switch(m, story) || crate::update::server::pending().is_some() {
        return false;
    }
    let choice = with(|s| {
        let server = s.quick.as_mut()?.pick(servers, now_seconds(), story)?;
        s.chosen = Some(server.key.clone());
        Some(server)
    });
    let Some(server) = choice else { return false };
    begin_listed(m, server, false);
    true
}

/// The old connection has already been cleared. Never follow a stale snapshot
/// through a manual cancellation or a file prompt.
pub(super) fn advance(m: &Mod) -> bool {
    if !with(|s| s.quick.as_ref().is_some_and(|q| q.advance)) {
        with(|s| s.finish_quick(QuickResult::Exhausted));
        return false;
    }
    let (servers, _, error) = browse::now();
    if error.is_none() && next(m, &servers) {
        return true;
    }
    let mismatch = with(|s| s.finish_quick(QuickResult::Exhausted));
    reopen(m);
    with(|s| {
        s.note = Some((
            if mismatch {
                "No more reachable matches for this build. Quick Play kept your current version."
            } else {
                "Quick Play found no more matches. Choose a server or refresh."
            }
            .into(),
            Tone::Warn,
        ))
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(i: u8, n: u32) -> Listed {
        Listed {
            join: format!("8.8.8.{i}:30120"),
            key: format!("{i:064x}"),
            seen: 1000,
            listing: larp_net::list::Listing {
                name: "Open".into(),
                max_players: 32,
                player_count: Some(n),
                version: larp_net::proto::VERSION,
                fingerprint: format!("{i:02x}").repeat(32),
                ..Default::default()
            },
        }
    }
    #[test]
    fn only_fresh_open_pinned_public_entries_in_this_mode() {
        let ok = row(1, 2);
        assert!(eligible(&ok, 1000, false).is_some());
        for tag in ["build-1", "restarting"] {
            let mut blocked = ok.clone();
            blocked.listing.tags.push(tag.into());
            assert!(eligible(&blocked, 1000, false).is_none());
        }
        assert!(eligible(&ok, 1000, true).is_none());
        assert!(eligible(&ok, 1091, false).is_none());
        assert!(eligible(&row(2, 32), 1000, false).is_none());
        for addr in [
            "127.0.0.1:1234",
            "[::1]:1234",
            "10.0.0.1:1234",
            "example.org:1234",
            "8.8.8.8:0",
        ] {
            assert!(
                eligible(
                    &Listed {
                        join: addr.into(),
                        ..ok.clone()
                    },
                    1000,
                    false
                )
                .is_none()
            );
        }
        for tag in [
            "fluxer-required",
            "Staff only",
            "wl",
            "password-required",
            "whitelist",
            "18+",
            "invite-only",
            "private",
        ] {
            let mut s = ok.clone();
            s.listing.tags.push(tag.into());
            assert!(eligible(&s, 1000, false).is_none());
        }
        let mut bad = ok.clone();
        bad.listing.version += 1;
        assert!(eligible(&bad, 1000, false).is_none());
        bad = ok;
        bad.listing.fingerprint.clear();
        assert!(eligible(&bad, 1000, false).is_none());
    }
    #[test]
    fn last_resort_is_the_compatible_service_only_when_eligible() {
        let mut official = row(9, 0);
        official.join = "test.tun.ply.gg:30120".into();
        official.listing.port = 30120;
        official.listing.tags.push("official".into());
        assert!(public_target(&official).is_none());
        official.key = larp_net::meet::INTRODUCER.to_string();
        let rows = [row(1, 20), row(2, 10), row(3, 5), official];
        let targets = shortlist(&rows, 1000, false, &HashMap::new(), &[], &[]);
        let mut run = responding(targets, &HashMap::new());
        for index in [0, 1, 3] {
            assert_eq!(run.pick(&rows, 1000, false), Some(&rows[index]));
        }
    }

    #[test]
    fn prefers_players_then_ping_and_bounds_distinct_attempts() {
        let mut rows = vec![
            row(1, 0),
            row(2, 14),
            row(3, 2),
            row(4, 1),
            row(5, 4),
            row(6, 1),
        ];
        let pings = HashMap::from([(rows[2].key.clone(), 23), (rows[1].key.clone(), 185)]);
        rows[4].listing.fingerprint = rows[2].listing.fingerprint.clone();
        let skipped = [(rows[3].listing.fingerprint.clone(), Instant::now())];
        let targets = shortlist(&rows, 1000, false, &pings, &skipped, &[]);
        let mut run = responding(targets, &pings);
        for index in [2, 5, 1] {
            assert_eq!(run.pick(&rows, 1000, false), Some(&rows[index]));
        }
        assert!(run.pick(&rows, 1000, false).is_none());
    }

    fn responding(ids: Vec<Identity>, pings: &HashMap<String, u32>) -> Run {
        Run::from_answers(
            ids.into_iter()
                .map(|id| {
                    let ms = pings.get(&id.key).copied().unwrap_or(150);
                    let d = Duration::from_millis(ms.into());
                    let a = if id.needs_build_check {
                        Answer::Compatible(d)
                    } else {
                        Answer::Ping(d)
                    };
                    (id, Some(a))
                })
                .collect(),
            Instant::now(),
            false,
        )
    }

    #[test]
    fn compatible_build_precedes_unknown_even_beyond_the_ping_cutoff() {
        let mut rows: Vec<_> = (1..=12).map(|i| row(i, 20)).collect();
        rows[9].listing.tags = vec![format!("build-{}", larp_net::BUILD)];
        rows[10].listing.tags = vec!["build-any".into()];
        rows[11].listing.tags = vec!["min-build-193".into()];
        for r in &mut rows[9..] {
            r.listing.player_count = Some(0);
        }
        let ids = shortlist(&rows, 1000, false, &HashMap::new(), &[], &[]);
        assert_eq!(ids.len(), CHECKS);
        let mut run = responding(ids, &HashMap::new());
        // Hints still reserve probe slots, but verified populated hosts
        // now beat empty hosts even when the empty hosts publish tags.
        for row in &rows[9..] {
            assert!(run.verified.iter().any(|(id, _)| id.key == row.key));
        }
        for _ in 0..LIMIT {
            assert!(run.pick(&rows, 1000, false).unwrap().listing.occupancy() > 0);
        }
        assert!(run.pick(&rows, 1000, false).is_none());
    }

    #[test]
    fn fresh_latency_and_room_beat_a_slow_return_or_last_seat() {
        let rows = [row(1, 23), row(2, 31), row(3, 7), row(4, 0)];
        let pins = [(rows[0].listing.fingerprint.clone(), Instant::now())];
        let ids = shortlist(&rows, 1000, false, &HashMap::new(), &[], &pins);
        let pings = HashMap::from([
            (rows[0].key.clone(), 312),
            (rows[1].key.clone(), 22),
            (rows[2].key.clone(), 25),
            (rows[3].key.clone(), 12),
        ]);
        let mut run = responding(ids, &pings);
        run.admitted = pins.to_vec();
        assert_eq!(run.pick(&rows, 1000, false), Some(&rows[2]));
        assert_eq!(run.outcome(QuickResult::First), QuickResult::First);
        assert_eq!(run.pick(&rows, 1000, false), Some(&rows[1]));
        assert_eq!(run.outcome(QuickResult::First), QuickResult::Recovered);
        assert_eq!(run.outcome(QuickResult::Exhausted), QuickResult::Exhausted);
        assert_eq!(run.outcome(QuickResult::Cancelled), QuickResult::Cancelled);
    }

    #[test]
    fn recent_success_on_untagged_host_expires_and_cannot_override_build_changes() {
        let mut rows = vec![row(1, 18), row(2, 3)];
        let pin = rows[1].listing.fingerprint.clone();
        let mut state = State::default();
        state.remember_admission(&pin, Instant::now());
        let preferred = |rows: &[Listed], s: &State| {
            let ids = shortlist(
                rows,
                1000,
                false,
                &HashMap::new(),
                &s.skipped,
                &s.compatible,
            );
            let mut run = responding(ids, &HashMap::new());
            run.admitted.clone_from(&s.compatible);
            run.pick(rows, 1000, false).unwrap().key.clone()
        };
        assert_eq!(preferred(&rows, &state), rows[1].key);
        rows[1].listing.tags = vec!["build-1".into()];
        assert_eq!(preferred(&rows, &state), rows[0].key);
        rows[1].listing.tags.clear();
        state.remember_admission(&pin, Instant::now() - Duration::from_secs(1801));
        assert_eq!(preferred(&rows, &state), rows[0].key);
        state.remember_admission(&pin, Instant::now());
        state.joining = Some(Join {
            server: rows[1].clone(),
            since: Instant::now(),
        });
        state.skip_candidate(true, Instant::now());
        state.skip_candidate(true, Instant::now());
        assert_eq!(state.skipped.len(), 1);
        assert!(state.compatible.is_empty());
    }

    #[test]
    fn untagged_needs_positive_build_evidence_even_after_a_refresh() {
        let mut s = row(1, 2);
        for tags in [
            vec![],
            vec!["build-bad".into()],
            vec!["build-any".into(), "build-198".into()],
        ] {
            s.listing.tags = tags;
            let id = Identity::from_row(&s, eligible(&s, 1000, false).unwrap());
            assert_eq!(request(&id, 211).1, Some(211));
            for answer in [
                None,
                Some(Answer::Ping(Duration::from_millis(1))),
                Some(Answer::Refused),
                Some(Answer::WrongBuild),
            ] {
                let mut run = Run::from_answers(vec![(id.clone(), answer)], Instant::now(), false);
                assert!(run.pick(std::slice::from_ref(&s), 1000, false).is_none());
                assert_eq!(run.tried, 0);
            }
        }
        s.listing.tags = vec!["build-any".into()];
        let id = Identity::from_row(&s, eligible(&s, 1000, false).unwrap());
        assert_eq!(request(&id, 211).1, None);
        let mut run = responding(vec![id], &HashMap::new());
        s.listing.tags.clear();
        assert!(run.pick(&[s], 1000, false).is_none());
    }

    #[test]
    fn three_untagged_locked_servers_leave_all_join_attempts_for_compatible_hosts() {
        use larp_net::server::{BuildPolicy, ServerOptions};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let hosts = [true, true, true, false].map(|same| {
            rt.block_on(larp_net::server::start(
                ServerOptions {
                    bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                    builds: BuildPolicy {
                        same,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                |_| {},
            ))
            .unwrap()
        });
        let mut rows = [row(1, 25), row(2, 22), row(3, 18), row(4, 2)];
        for (r, h) in rows.iter_mut().zip(&hosts) {
            r.listing.fingerprint.clone_from(&h.fingerprint);
        }
        let ids = shortlist(&rows, 1000, false, &HashMap::new(), &[], &[]);
        let offer = larp_net::BUILD + 1;
        let requests: Vec<_> = ids
            .iter()
            .map(|id| {
                let (mut t, b) = request(id, offer);
                assert_eq!(b, Some(offer));
                assert!(!t.private_ok);
                let h = hosts.iter().find(|h| h.fingerprint == id.pin).unwrap();
                t.address = h.addr.to_string();
                t.private_ok = true;
                (t, b)
            })
            .collect();
        let answers = larp_net::ping::check_targets(&requests, Duration::from_secs(4));
        assert!(
            matches!(
                answers.as_slice(),
                [
                    Some(Answer::WrongBuild),
                    Some(Answer::WrongBuild),
                    Some(Answer::WrongBuild),
                    Some(Answer::Compatible(_))
                ]
            ),
            "{answers:?}"
        );
        assert!(hosts.iter().all(|h| h.players().is_empty()));
        let mut run = Run::from_answers(
            ids.into_iter().zip(answers).collect(),
            Instant::now(),
            false,
        );
        assert_eq!(run.tried, 0);
        assert_eq!(run.pick(&rows, 1000, false), Some(&rows[3]));
        assert_eq!(run.tried, 1);
        assert!(run.pick(&rows, 1000, false).is_none());
    }

    #[test]
    fn a_lock_changed_after_the_check_still_falls_back_without_switching() {
        use larp_net::{
            Client, Event,
            server::{BuildPolicy, ServerOptions},
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let host = |same| {
            rt.block_on(larp_net::server::start(
                ServerOptions {
                    bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                    builds: BuildPolicy {
                        same,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                |_| {},
            ))
            .unwrap()
        };
        let hosts = [host(true), host(false)];
        // Only the test transport uses loopback. Selection still validates
        // the directory's public addresses, exact fingerprints and mode.
        let mut rows = [row(1, 12), row(2, 3)];
        for (r, h) in rows.iter_mut().zip(&hosts) {
            r.listing.fingerprint.clone_from(&h.fingerprint);
        }
        let ids = shortlist(&rows, 1000, false, &HashMap::new(), &[], &[]);
        let mut state = State {
            quick: Some(responding(ids, &HashMap::new())),
            ..Default::default()
        };
        let build = larp_net::BUILD + 1;
        for (i, server) in hosts.iter().enumerate() {
            let selected = state
                .quick
                .as_mut()
                .unwrap()
                .pick(&rows, 1000, false)
                .unwrap();
            assert_eq!(selected, &rows[i]);
            state.joining = Some(Join {
                server: selected.clone(),
                since: Instant::now(),
            });
            let client = Client::connect_listed(
                &server.addr.to_string(),
                "visitor",
                larp_net::Identity::generate().unwrap(),
                Some(&selected.listing.fingerprint),
                Some(build),
                false,
            )
            .unwrap();
            let start = Instant::now();
            let refused = 'wait: loop {
                for event in client.events() {
                    match event {
                        Event::Refused(reason) => break 'wait Some(reason),
                        Event::Connected { .. } => break 'wait None,
                        _ => {}
                    }
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "{}",
                    client.view().status
                );
                std::thread::sleep(Duration::from_millis(10));
            };
            if i == 0 {
                let reason = refused.unwrap();
                assert_eq!(larp_net::same_build::wanted(&reason), Some(larp_net::BUILD));
                assert!(server.players().is_empty());
                state.skip_candidate(true, Instant::now());
                state.refusal = Some(reason);
                assert!(state.take_refusal().is_some());
                assert!(
                    state
                        .quick
                        .as_ref()
                        .is_some_and(|q| q.advance && q.mismatch)
                );
                assert_eq!(state.skipped.len(), 1);
            } else {
                assert!(refused.is_none());
                assert!(client.joined());
                assert_eq!(server.players().len(), 1);
            }
        }
        assert!(
            state
                .quick
                .as_mut()
                .unwrap()
                .pick(&rows, 1000, false)
                .is_none()
        );
    }

    #[test]
    fn a_silent_popular_server_never_beats_an_answer_even_with_a_fast_cached_ping() {
        let rows = [row(1, 28), row(2, 2), row(3, 0)];
        let ids = shortlist(
            &rows,
            1000,
            false,
            &HashMap::from([(rows[0].key.clone(), 1)]),
            &[],
            &[],
        );
        let answers = ids
            .into_iter()
            .map(|id| {
                let ping = (id.key == rows[1].key).then_some(Duration::from_millis(240));
                (id, ping.map(Answer::Compatible))
            })
            .collect();
        let mut run = Run::from_answers(answers, Instant::now(), false);
        assert_eq!(run.pick(&rows, 1000, false), Some(&rows[1]));
        assert!(run.pick(&rows, 1000, false).is_none());
    }

    #[test]
    fn bounded_search_rechecks_address_pin_mode_capacity_and_age() {
        let rows: Vec<_> = (1..=20).map(|i| row(i, 1)).collect();
        let targets = shortlist(&rows, 1000, false, &HashMap::new(), &[], &[]);
        assert_eq!(targets.len(), CHECKS);
        let mut run = responding(targets, &HashMap::new());
        let mut changed = rows[0].clone();
        changed.join = rows[1].join.clone();
        assert!(run.pick(&[changed], 1000, false).is_none());
        let mut changed = rows[0].clone();
        changed.listing.fingerprint = rows[1].listing.fingerprint.clone();
        assert!(run.pick(&[changed], 1000, false).is_none());
        assert!(run.pick(&[row(1, 32)], 1000, false).is_none());
        assert!(run.pick(&rows, 1000, true).is_none());
        assert!(run.pick(&rows, 1100, false).is_none());
        run.started = Some(Instant::now() - VALID - Duration::from_secs(1));
        assert!(run.pick(&rows, 1000, false).is_none());
    }

    #[test]
    fn cancelling_or_closing_suppresses_results_even_when_the_worker_finishes() {
        let mut s = State::default();
        s.search = Some(Search {
            worker: std::thread::spawn(Vec::new),
            started: Instant::now(),
            story: false,
            active: true,
        });
        assert!(s.searching());
        s.forget_join();
        assert!(!s.searching());
        assert!(s.search.take().unwrap().worker.join().unwrap().is_empty());
    }
}
