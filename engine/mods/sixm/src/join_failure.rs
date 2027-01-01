//! Why a join didn't work, in plain words, and a small "not connected" badge
//! that stays on screen until the player is in a server again.
//!
//! Players whose join failed sat in an empty free roam and took it for the
//! server: tickets said "I'm in but can't see anyone". The net layer already
//! says why a connection ended; [`classify`] turns that into one of a few
//! reasons, each with what to do, and [`observe`] keeps the last one until a
//! server lets the player in. Each failure is logged and counted
//! (`ev=joinfail why=<reason>`, sent with the stats once in a server again).

use std::sync::Mutex;

use larp_mod_api::Mod;
use larp_net::Event;

/// Why a join (or a connection) ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// Nothing came back: the server is down, or its port isn't open.
    NoAnswer,
    /// The invitation service couldn't put us through.
    Invite,
    /// This PC's network refused the game's socket.
    LocalNetwork,
    /// The server answered, but its certificate isn't the listed one.
    NotVerified,
    /// The server runs another FasterMP build (or protocol) than ours.
    WrongBuild,
    Full,
    Banned,
    /// Invited, listed or signed-in players only.
    NotAllowed,
    /// No name, a taken one, or the name service is down.
    Name,
    /// Turned away for another reason, in the server's words.
    Refused,
    Kicked,
    /// The same player joined again from elsewhere.
    Replaced,
    /// The server answered, then the join stopped before we got in.
    MidJoin,
    /// We were in, and the connection went.
    Lost,
}

impl Reason {
    /// One word for the log and the stats.
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::NoAnswer => "no_answer",
            Self::Invite => "invite",
            Self::LocalNetwork => "local_network",
            Self::NotVerified => "not_verified",
            Self::WrongBuild => "wrong_build",
            Self::Full => "full",
            Self::Banned => "banned",
            Self::NotAllowed => "not_allowed",
            Self::Name => "name",
            Self::Refused => "refused",
            Self::Kicked => "kicked",
            Self::Replaced => "replaced",
            Self::MidJoin => "mid_join",
            Self::Lost => "lost",
        }
    }
}

/// What the net layer saw of one connection, up to its end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen<'a> {
    /// The server's own words, when it turned us away.
    pub refused: Option<&'a str>,
    /// Why the connection ended (`Event::Disconnected`).
    pub why: &'a str,
    /// Whether this connection got in (a welcome) before it ended.
    pub admitted: bool,
}

fn refusal(reason: &str) -> Reason {
    let low = reason.to_ascii_lowercase();
    if larp_net::same_build::wanted(reason).is_some()
        || low.starts_with("your sixm is older") || low.starts_with("your nextm ")
        || low.starts_with("this server runs an older sixm")
        || low.starts_with("update sixm to join") || low.starts_with("update nextm to join")
        || (low.starts_with("your sixm") && low.contains("older than build"))
    {
        Reason::WrongBuild
    } else if low.contains("is full") {
        Reason::Full
    } else if low.starts_with("banned") || low.contains("you are banned") {
        Reason::Banned
    } else if low.contains("invited players only")
        || low.contains("not on the list")
        || low.contains("whitelist")
        || low.contains("password")
        || low.starts_with("fluxer sign-in required")
    {
        Reason::NotAllowed
    } else if low == "no name" || low.starts_with("character name") {
        Reason::Name
    } else {
        Reason::Refused
    }
}

/// The reason for what the net layer saw. Pure: the tests below cover it.
pub(crate) fn classify(seen: Seen) -> Reason {
    let why = seen.why;
    if let Some(r) = seen.refused.or_else(|| why.strip_prefix("refused: ")) {
        return refusal(r);
    }
    if why.starts_with("kicked") {
        return Reason::Kicked;
    }
    if why.contains("the same player connected again") || why == "replaced" {
        return Reason::Replaced;
    }
    if why.contains("not the listed") || why.contains("the introducer named another server") {
        return Reason::NotVerified;
    }
    if seen.admitted {
        return Reason::Lost;
    }
    if why.starts_with("This system's network refused NextM's socket") {
        return Reason::LocalNetwork;
    }
    if why.starts_with("the introducer") || why == "our own internet address could not be learnt" {
        return Reason::Invite;
    }
    if why.starts_with("the server didn't answer") || why == "that server isn't running, or isn't open to others" {
        return Reason::NoAnswer;
    }
    Reason::MidJoin
}

/// The UDP port a server address uses, if it is an address (not an invite code).
fn udp_port(server: &str) -> Option<u16> {
    if larp_net::meet::read_code(server).is_some() {
        return None;
    }
    match server.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => port.parse().ok(),
        // A bare IPv6 address or a name: the default port.
        _ => Some(larp_net::proto::DEFAULT_PORT),
    }
}

/// Cut to `most` characters, on a character boundary.
fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((i, _)) => format!("{}...", &text[..i]),
        None => text.to_owned(),
    }
}

/// The badge's title and its line: what happened, and what to do.
pub(crate) fn explain(reason: Reason, seen: Seen, server: Option<&str>) -> (&'static str, String) {
    let theirs = cut(seen.refused.or_else(|| seen.why.strip_prefix("refused: ")).unwrap_or(seen.why), 120);
    let title = match reason {
        Reason::Lost => "CONNECTION LOST",
        _ => "NOT CONNECTED",
    };
    let line = match reason {
        Reason::NoAnswer => match server.and_then(udp_port) {
            Some(port) => format!(
                "The server isn't reachable. It may be down, or its owner may need to open UDP {port}. \
                 Pick another server with F8."
            ),
            None => "The server isn't reachable. It may be down, or its owner may need to open its UDP port. \
                     Pick another server with F8."
                .to_owned(),
        },
        Reason::Invite => "The invite service couldn't connect you. Check the invite code, or ask the host for the address.".to_owned(),
        Reason::LocalNetwork => "Your PC's network blocked the game. Let the game through your firewall or turn off a VPN.".to_owned(),
        Reason::NotVerified => "The server isn't the one listed. Don't rejoin; check with its owner.".to_owned(),
        Reason::WrongBuild => format!("The server runs another NextM build. {theirs}"),
        Reason::Full => "The server is full. Wait for a spot or pick another server with F8.".to_owned(),
        Reason::Banned => format!("You are banned from this server: {theirs}"),
        Reason::NotAllowed => format!("This server only lets in some players: {theirs}"),
        Reason::Name => format!("Name problem: {theirs}. Set a name with F8 or `name <your name>`."),
        Reason::Refused => format!("The server turned you away: {theirs}"),
        Reason::Kicked => format!("You were kicked: {}", cut(seen.why.strip_prefix("kicked: ").unwrap_or(seen.why), 120)),
        Reason::Replaced => "You joined again from somewhere else. Close the other copy of the game.".to_owned(),
        Reason::MidJoin => "The server answered, but the join stopped before you got in. Try again; if it keeps happening, tell its owner.".to_owned(),
        Reason::Lost => "The game tries to get back in by itself. Until then, nobody else sees you.".to_owned(),
    };
    (title, line)
}

struct State {
    /// The connection let in, if the newest one was.
    admitted: Option<u32>,
    /// The server's words for the newest connection, when it refused us.
    refused: Option<(u32, String)>,
    /// The last failure, for the badge: title, line, and its connection.
    failed: Option<(&'static str, String, u32)>,
}

static STATE: Mutex<State> = Mutex::new(State { admitted: None, refused: None, failed: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Each event of the connection in use, from the network tick, with the
/// server it is to. Never takes the net lock.
pub(crate) fn observe(m: &Mod, event: &Event, server: Option<&str>) {
    let connection = crate::net::connection();
    match event {
        Event::Connected { .. } => {
            let mut s = state();
            s.admitted = Some(connection);
            s.refused = None;
            s.failed = None;
        }
        Event::Refused(reason) => state().refused = Some((connection, reason.clone())),
        Event::Disconnected(why) => {
            let (admitted, refused) = {
                let mut s = state();
                let refused = s.refused.take().filter(|(c, _)| *c == connection).map(|(_, r)| r);
                (s.admitted.take() == Some(connection), refused)
            };
            let seen = Seen { refused: refused.as_deref(), why, admitted };
            let reason = classify(seen);
            let (title, line) = explain(reason, seen, server);
            m.log(&format!("net: join failed: {} ({}): {why}", reason.slug(), if admitted { "after getting in" } else { "while joining" }));
            crate::stats::event(format!("ev=joinfail why={} build={}", reason.slug(), crate::update::BUILD));
            state().failed = Some((title, line, connection));
        }
        _ => {}
    }
}

/// The badge to show, if the last connection failed and none got in since:
/// its title and line. Says so when the game is already trying again.
pub(crate) fn badge() -> Option<(String, String)> {
    let s = state();
    let (title, line, at) = s.failed.as_ref()?;
    let title = if crate::net::connection() != *at { format!("{title} · TRYING AGAIN") } else { (*title).to_owned() };
    Some((title, line.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen<'a>(why: &'a str, refused: Option<&'a str>, admitted: bool) -> Seen<'a> {
        Seen { refused, why, admitted }
    }

    #[test]
    fn nothing_back_is_no_answer_and_names_the_udp_port() {
        let s = seen("the server didn't answer: it may be off, or a router isn't letting you through", None, false);
        assert_eq!(classify(s), Reason::NoAnswer);
        let (title, line) = explain(Reason::NoAnswer, s, Some("example.org:30125"));
        assert_eq!(title, "NOT CONNECTED");
        assert!(line.contains("UDP 30125"), "{line}");
        // No port written: the default one.
        assert!(explain(Reason::NoAnswer, s, Some("example.org")).1.contains("UDP 30120"));
        // An invite code has no port to name.
        let (_, line) = explain(Reason::NoAnswer, s, Some("sixm-abcd-efgh-jkmn"));
        assert!(line.contains("its UDP port"), "{line}");
        assert_eq!(classify(seen("that server isn't running, or isn't open to others", None, false)), Reason::NoAnswer);
    }

    #[test]
    fn refusals_say_which() {
        let build = larp_net::same_build::refusal(195, Some(193));
        for (reason, want) in [
            (build.as_str(), Reason::WrongBuild),
            ("your sixm is older than this server's (protocol 1, the server 2): update sixm", Reason::WrongBuild),
            ("this server runs an older sixm (protocol 1, yours 2): it needs updating", Reason::WrongBuild),
            ("Your SixM (build 1) is older than build 2.", Reason::WrongBuild),
            ("Update sixm to join with your identity and permissions.", Reason::WrongBuild),
            ("the server is full", Reason::Full),
            ("Banned: griefing", Reason::Banned),
            ("This server is for invited players only.", Reason::NotAllowed),
            ("not on the list", Reason::NotAllowed),
            ("Fluxer sign-in required: link your account", Reason::NotAllowed),
            ("wrong password", Reason::NotAllowed),
            ("no name", Reason::Name),
            ("Character name taken: choose another", Reason::Name),
            ("bad signature", Reason::Refused),
        ] {
            // From the Refused event, and from the disconnect that follows alone.
            assert_eq!(classify(seen(&format!("refused: {reason}"), Some(reason), false)), want, "{reason}");
            assert_eq!(classify(seen(&format!("refused: {reason}"), None, false)), want, "{reason}");
        }
    }

    #[test]
    fn a_refusal_shows_the_servers_own_words() {
        let s = seen("refused: Banned: griefing", Some("Banned: griefing"), false);
        let (title, line) = explain(classify(s), s, Some("example.org:30120"));
        assert_eq!(title, "NOT CONNECTED");
        assert!(line.contains("banned") && line.contains("griefing"), "{line}");
        let s = seen("refused: closed for tonight", None, false);
        assert!(explain(classify(s), s, None).1.contains("closed for tonight"));
    }

    #[test]
    fn stopped_mid_join_is_told_from_lost_later() {
        let timed_out = "connection lost: timed out";
        assert_eq!(classify(seen(timed_out, None, false)), Reason::MidJoin);
        assert_eq!(classify(seen(timed_out, None, true)), Reason::Lost);
        assert_eq!(classify(seen("protocol: expected a welcome, got None", None, false)), Reason::MidJoin);
        assert_eq!(classify(seen("closed by peer: the server stopped (code 4)", None, true)), Reason::Lost);
        let s = seen(timed_out, None, true);
        assert_eq!(explain(Reason::Lost, s, None).0, "CONNECTION LOST");
    }

    #[test]
    fn the_rest_have_their_own_reason() {
        for (why, admitted, want) in [
            ("kicked: spamming", true, Reason::Kicked),
            ("the same player connected again", true, Reason::Replaced),
            ("tls: not the listed fingerprint", false, Reason::NotVerified),
            ("protocol: the introducer named another server", false, Reason::NotVerified),
            ("the introducer didn't answer", false, Reason::Invite),
            ("our own internet address could not be learnt", false, Reason::Invite),
            ("This system's network refused NextM's socket: access denied", false, Reason::LocalNetwork),
        ] {
            assert_eq!(classify(seen(why, None, admitted)), want, "{why}");
        }
    }

    #[test]
    fn every_line_is_short_enough_for_the_badge() {
        let long = "x".repeat(400);
        for reason in [
            Reason::NoAnswer, Reason::Invite, Reason::LocalNetwork, Reason::NotVerified, Reason::WrongBuild,
            Reason::Full, Reason::Banned, Reason::NotAllowed, Reason::Name, Reason::Refused, Reason::Kicked,
            Reason::Replaced, Reason::MidJoin, Reason::Lost,
        ] {
            let (_, line) = explain(reason, seen(&long, Some(&long), false), Some("example.org:30120"));
            assert!(line.len() <= 200, "{reason:?}: {} bytes", line.len());
            assert!(!reason.slug().contains(' '));
        }
    }
}
