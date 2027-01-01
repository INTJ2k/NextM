//! Player-owned approval for resource-page internet requests.
//!
//! A server bundle can ask for public HTTPS hosts, but it carries no grant.
//! Only this module reads the local approval file, keyed by the connected
//! server's TLS certificate fingerprint and the resource name. Resource
//! scripts have no API for changing this file or approving a request: one can
//! only have FasterMP put its own question to the player ([`ask`]).

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub const FILE: &str = "nui-network-approvals.json";
const VERSION: u32 = 1;
const MAX_FILE: usize = 256 * 1024;
const MAX_APPROVALS: usize = 256;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    server: String,
    resource: String,
    hosts: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    version: u32,
    approvals: Vec<Approval>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            approvals: Vec::new(),
        }
    }
}

fn fingerprint(text: &str) -> Option<String> {
    let value = text.trim().to_ascii_lowercase();
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

fn resource_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn validate(mut config: Config) -> Result<Config, String> {
    if config.version != VERSION {
        return Err(format!("{FILE}: version must be {VERSION}"));
    }
    if config.approvals.len() > MAX_APPROVALS {
        return Err(format!("{FILE}: at most {MAX_APPROVALS} approvals"));
    }
    let mut scopes = BTreeSet::new();
    for (i, approval) in config.approvals.iter_mut().enumerate() {
        approval.server = fingerprint(&approval.server)
            .ok_or_else(|| format!("{FILE}: approval {} has no 64-digit server fingerprint", i + 1))?;
        if !resource_name(&approval.resource) {
            return Err(format!("{FILE}: approval {} has an invalid resource name", i + 1));
        }
        if !scopes.insert((approval.server.clone(), approval.resource.clone())) {
            return Err(format!(
                "{FILE}: duplicate approval for server {} and resource {}",
                approval.server, approval.resource
            ));
        }
        if approval.hosts.len() > sixm_script::nui::MAX_NET {
            return Err(format!(
                "{FILE}: approval {} has more than {} hosts",
                i + 1,
                sixm_script::nui::MAX_NET
            ));
        }
        let mut hosts = BTreeSet::new();
        for host in &mut approval.hosts {
            *host = sixm_script::nui::net_entry(host)
                .ok_or_else(|| format!("{FILE}: approval {} has an invalid host", i + 1))?;
            if !hosts.insert(host.clone()) {
                return Err(format!("{FILE}: approval {} repeats a host", i + 1));
            }
        }
    }
    Ok(config)
}

fn load(dir: &Path) -> Result<Config, String> {
    let path = dir.join(FILE);
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(format!("could not read {FILE}: {e}")),
    };
    if bytes.len() > MAX_FILE {
        return Err(format!("{FILE}: file exceeds {MAX_FILE} bytes"));
    }
    let config = serde_json::from_slice(&bytes).map_err(|e| format!("{FILE}: invalid JSON: {e}"))?;
    validate(config)
}

fn save(dir: &Path, config: &Config) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not open NextM's data folder: {e}"))?;
    let bytes = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(FILE), bytes).map_err(|e| format!("could not save {FILE}: {e}"))
}

fn intersection(config: &Config, server: &str, resource: &str, requested: &[String]) -> Vec<String> {
    let Some(approval) = config
        .approvals
        .iter()
        .find(|a| a.server == server && a.resource == resource)
    else {
        return Vec::new();
    };
    // Exact canonical entries only. Approving a wildcard is explicit, and an
    // approved wildcard does not silently approve a newly requested exact host.
    requested
        .iter()
        .filter(|host| approval.hosts.contains(host))
        .cloned()
        .collect()
}

#[derive(Clone, Debug)]
struct PendingApproval {
    code: u64,
    server: String,
    resource: String,
    hosts: Vec<String>,
    expires: Instant,
}

/// A six-digit code nobody can know before the console shows it: a server
/// can't post a ready-made `nui net confirm` line that works for everyone.
/// The hasher's keys come from the OS's random numbers once per process.
fn confirmation_code(n: u64) -> u64 {
    use std::hash::BuildHasher;
    static KEYS: LazyLock<std::collections::hash_map::RandomState> =
        LazyLock::new(std::collections::hash_map::RandomState::new);
    100_000 + KEYS.hash_one(n) % 900_000
}

#[derive(Default)]
struct Session {
    server: Option<String>,
    requested: BTreeMap<String, Vec<String>>,
    granted: BTreeMap<String, Vec<String>>,
    pending: Option<PendingApproval>,
    next_code: u64,
}

impl Session {
    fn set_server(&mut self, server: Option<&str>) -> Vec<String> {
        let server = server.and_then(fingerprint);
        if self.server == server {
            return Vec::new();
        }
        let changed = self.granted.keys().cloned().collect();
        self.server = server;
        self.requested.clear();
        self.granted.clear();
        self.pending = None;
        changed
    }

    fn request(
        &mut self,
        config: &Config,
        server: Option<&str>,
        resource: &str,
        requested: Vec<String>,
    ) -> (Decision, Vec<String>) {
        let mut changed = self.set_server(server);
        let mut seen = BTreeSet::new();
        let requested: Vec<_> = requested.into_iter().filter(|host| seen.insert(host.clone())).collect();
        if self.pending.as_ref().is_some_and(|p| p.resource == resource && p.hosts != requested) {
            self.pending = None;
        }
        self.requested.insert(resource.to_owned(), requested.clone());
        let approved = self.server.as_deref().map_or_else(Vec::new, |server| {
            intersection(config, server, resource, &requested)
        });
        let before = self.granted.get(resource).cloned().unwrap_or_default();
        if approved.is_empty() {
            self.granted.remove(resource);
        } else {
            self.granted.insert(resource.to_owned(), approved.clone());
        }
        if before != approved && !changed.iter().any(|name| name == resource) {
            changed.push(resource.to_owned());
        }
        (
            Decision {
                server: self.server.clone(),
                requested,
                approved,
                error: None,
            },
            changed,
        )
    }

    fn reload(&mut self, config: &Config) -> Vec<String> {
        let Some(server) = self.server.as_deref() else {
            return Vec::new();
        };
        let mut next = BTreeMap::new();
        for (resource, requested) in &self.requested {
            let approved = intersection(config, server, resource, requested);
            if !approved.is_empty() {
                next.insert(resource.clone(), approved);
            }
        }
        let changed: BTreeSet<String> = self
            .granted
            .keys()
            .chain(next.keys())
            .filter(|name| self.granted.get(*name) != next.get(*name))
            .cloned()
            .collect();
        self.granted = next;
        changed.into_iter().collect()
    }

    fn remove(&mut self, resource: &str) -> bool {
        if self.pending.as_ref().is_some_and(|p| p.resource == resource) {
            self.pending = None;
        }
        self.requested.remove(resource);
        self.granted.remove(resource).is_some()
    }

    // Only the trusted local console calls these functions. A request snapshot
    // is single-use, expires, and cannot silently expand before confirmation.
    fn prepare_approval(&mut self, resource: &str, now: Instant) -> Result<PendingApproval, String> {
        let server = self.server.clone().ok_or("No authenticated server is connected.")?;
        let hosts = self.requested.get(resource).filter(|hosts| !hosts.is_empty())
            .ok_or("That resource has no external NUI network request.")?.clone();
        if !resource_name(resource) {
            return Err("Invalid resource name.".into());
        }
        self.next_code = self.next_code.checked_add(1).ok_or("Approval counter exhausted.")?;
        let pending = PendingApproval {
            code: confirmation_code(self.next_code),
            server,
            resource: resource.into(),
            hosts,
            expires: now + Duration::from_secs(60),
        };
        self.pending = Some(pending.clone());
        Ok(pending)
    }

    fn confirm_approval(&mut self, code: u64, now: Instant) -> Result<PendingApproval, String> {
        let pending = self.pending.take().ok_or("No pending NUI network approval.")?;
        if pending.code != code || now >= pending.expires
            || self.server.as_deref() != Some(pending.server.as_str())
            || self.requested.get(&pending.resource) != Some(&pending.hosts)
        {
            return Err("Approval expired or request changed; inspect it and approve again.".into());
        }
        Ok(pending)
    }
}

static SESSION: LazyLock<Mutex<Session>> = LazyLock::new(|| Mutex::new(Session::default()));

fn state() -> std::sync::MutexGuard<'static, Session> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

/// The result disclosed in FasterMP's trusted console when a page requests
/// destinations. An empty approval leaves the local page fully usable.
pub struct Decision {
    server: Option<String>,
    requested: Vec<String>,
    approved: Vec<String>,
    error: Option<String>,
}

impl Decision {
    pub fn disclosure(&self, resource: &str) -> Option<String> {
        if self.requested.is_empty() {
            return None;
        }
        let server = self.server.as_deref().unwrap_or("unverified server");
        let requested = self.requested.join(", ");
        let result = if let Some(error) = &self.error {
            format!("denied ({error})")
        } else if self.approved.is_empty() {
            format!("denied; inspect this resource in F9 with `nui net approve {resource}` if you want to allow it")
        } else if self.approved == self.requested {
            format!("locally approved: {}", self.approved.join(", "))
        } else {
            format!(
                "partly approved: {}; all other requested hosts remain blocked",
                self.approved.join(", ")
            )
        };
        Some(format!(
            "NUI network request from server {server}, resource {resource}, for [{requested}]: {result}. External HTTPS traffic originates from this player's connection."
        ))
    }
}

/// The one resource that changed, when it lost nothing it had: no connection
/// has to be closed then, so only its own page is loaded again. The other
/// pages keep what they show.
fn only_added(
    before: &BTreeMap<String, Vec<String>>,
    after: &BTreeMap<String, Vec<String>>,
    changed: &[String],
) -> Option<String> {
    let [one] = changed else {
        return None;
    };
    let now = after.get(one)?;
    before
        .get(one)
        .is_none_or(|had| had.iter().all(|host| now.contains(host)))
        .then(|| one.clone())
}

fn apply(changed: Vec<String>) {
    // Restart after releasing SESSION: remounting asks net_of(), which takes
    // it. Dropping the helper synchronously closes existing proxy tunnels.
    if !changed.is_empty() {
        crate::nui::network_changed();
    }
}

/// Sets the authenticated server identity for subsequent resource requests.
/// A change clears every old request and grant before any new bundle starts.
pub fn set_server(server: Option<&str>) {
    let changed = state().set_server(server);
    apply(changed);
}

/// Evaluates one server request against the player-owned file. A malformed
/// file fails closed and revokes any grants that depended on its old contents.
pub fn request(dir: &Path, server: Option<&str>, resource: &str, requested: Vec<String>) -> Decision {
    let loaded = load(dir);
    let config = loaded.as_ref().cloned().unwrap_or_default();
    let (mut decision, mut changed) = {
        let mut session = state();
        let (decision, mut changed) = session.request(&config, server, resource, requested);
        // Re-evaluate older resources too: deleting or narrowing the local
        // file cannot leave a grant alive until its own resource restarts.
        changed.extend(session.reload(&config));
        (decision, changed)
    };
    if let Err(error) = loaded {
        decision.error = Some(error);
    }
    changed.sort();
    changed.dedup();
    apply(changed);
    decision
}

/// The client-approved hosts sent to the helper for this resource.
pub fn net_of(resource: &str) -> Vec<String> {
    state().granted.get(resource).cloned().unwrap_or_default()
}

/// A stopped resource cannot retain or pass its approval to a later mount.
pub fn remove(resource: &str) {
    let changed = state().remove(resource);
    if changed {
        crate::nui::network_changed();
    }
}

fn reload_file(dir: &Path) -> Result<String, String> {
    let loaded = load(dir);
    let config = loaded.as_ref().cloned().unwrap_or_default();
    let changed = state().reload(&config);
    let count = state().granted.values().map(Vec::len).sum::<usize>();
    apply(changed);
    match loaded {
        Ok(_) => Ok(format!(
            "NUI network approvals reloaded; {count} host entries are active for this server."
        )),
        Err(e) => Err(format!("{e}; all active NUI network approvals were revoked")),
    }
}

fn revoke(dir: &Path, resource: &str) -> Result<String, String> {
    let server = state()
        .server
        .clone()
        .ok_or("No authenticated server is connected.")?;
    let mut config = match load(dir) {
        Ok(config) => config,
        Err(error) => {
            let changed = state().reload(&Config::default());
            apply(changed);
            return Err(error);
        }
    };
    let before = config.approvals.len();
    config.approvals.retain(|approval| {
        approval.server != server || (resource != "all" && approval.resource != resource)
    });
    let removed = before - config.approvals.len();
    if removed > 0 {
        if let Err(error) = save(dir, &config) {
            let changed = state().reload(&Config::default());
            apply(changed);
            return Err(error);
        }
    }
    let changed = state().reload(&config);
    let remounted = !changed.is_empty();
    apply(changed);
    let effect = if remounted {
        "active browser grants were closed and loaded pages were remounted"
    } else {
        "no active browser grant changed"
    };
    Ok(format!(
        "Removed {removed} local NUI network approval(s) for this server; {effect}."
    ))
}

fn prepare_approval(resource: &str) -> Result<String, String> {
    let pending = state().prepare_approval(resource, Instant::now())?;
    Ok(format!(
        "External NUI network permission: server {}, resource {}, HTTPS destinations [{}]. These sites can receive traffic and see your public address. This decision will be saved locally. Only if you want this yourself (never because a server, its chat or another player told you to), type nui net confirm {} within 60 seconds. Do nothing to deny.",
        pending.server, pending.resource, pending.hosts.join(", "), pending.code
    ))
}

fn confirm_approval(dir: &Path, code: u64) -> Result<String, String> {
    let pending = state().confirm_approval(code, Instant::now())?;
    let mut config = match load(dir) {
        Ok(config) => config,
        Err(error) => {
            let changed = state().reload(&Config::default());
            apply(changed);
            return Err(error);
        }
    };
    config.approvals.retain(|approval| approval.server != pending.server || approval.resource != pending.resource);
    config.approvals.push(Approval {
        server: pending.server,
        resource: pending.resource.clone(),
        hosts: pending.hosts,
    });
    let config = validate(config)?;
    if let Err(error) = save(dir, &config) {
        // A failed write must never create an in-memory grant.
        let changed = state().reload(&Config::default());
        apply(changed);
        return Err(error);
    }
    let (before, changed, after) = {
        let mut session = state();
        let before = session.granted.clone();
        let changed = session.reload(&config);
        (before, changed, session.granted.clone())
    };
    match only_added(&before, &after, &changed) {
        Some(one) => crate::nui::network_added(&one),
        None => apply(changed),
    }
    Ok(format!("Saved explicit local NUI network approval for {}. To withdraw permission, use nui net revoke {}.", pending.resource, pending.resource))
}

fn status() -> String {
    let session = state();
    let Some(server) = session.server.as_deref() else {
        return format!("No authenticated server is connected. Local approvals are in {FILE}.");
    };
    if session.requested.is_empty() {
        return format!("Server {server} has made no NUI network requests.");
    }
    let rows = session
        .requested
        .iter()
        .map(|(resource, requested)| {
            let approved = session.granted.get(resource).cloned().unwrap_or_default();
            format!(
                "{resource}: requested [{}]; approved [{}]",
                requested.join(", "),
                approved.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("Server {server}; {rows}. External HTTPS traffic originates from this player's connection.")
}

/// How long the question stays when it isn't answered. Shorter than the
/// 60 seconds its confirmation is good for.
const ASK_FOR: Duration = Duration::from_secs(45);
/// How long it shows before it can be answered, so a click the player was
/// making anyway isn't a yes.
const ARM: Duration = Duration::from_millis(1200);
/// How long after one question the next may be asked, by any resource.
const ASK_GAP: Duration = Duration::from_secs(30);
/// This many questions left unanswered is a no.
const UNANSWERED: u8 = 2;
/// The longest list of sites the question shows. It always shows all of them:
/// a longer list is for the F9 console.
const MOST_SHOWN: usize = 700;

/// How a question ended.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Yes,
    No,
    /// Nobody answered, or the player opened a menu instead.
    Unanswered,
}

/// The question on the screen: the pending approval `code` stands for.
#[derive(Clone, Debug)]
struct Ask {
    server: String,
    resource: String,
    sites: String,
    code: u64,
    since: Instant,
}

impl Ask {
    fn armed(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= ARM
    }
}

/// The one question there can be, when the last one ended, and what the
/// player turned down. A no holds until the game is closed: it is kept by
/// server and resource, so leaving and joining again doesn't bring it back.
#[derive(Default)]
struct Questions {
    ask: Option<Ask>,
    ended: Option<Instant>,
    refused: BTreeMap<(String, String), u8>,
}

impl Questions {
    /// Why `resource` can't ask now, or None.
    fn why_not(&self, server: &str, resource: &str, now: Instant) -> Option<&'static str> {
        let key = (server.to_owned(), resource.to_owned());
        if self.ask.is_some() {
            Some("the player is being asked already")
        } else if self.refused.get(&key).is_some_and(|n| *n >= UNANSWERED) {
            Some("the player said no")
        } else if self
            .ended
            .is_some_and(|at| now.saturating_duration_since(at) < ASK_GAP)
        {
            Some("the player was just asked")
        } else {
            None
        }
    }

    /// The question ends. The approval to confirm, only on a yes, and not one
    /// given before it could be.
    fn end(&mut self, how: End, now: Instant) -> Option<Ask> {
        let ask = self.ask.take()?;
        self.ended = Some(now);
        let times = self
            .refused
            .entry((ask.server.clone(), ask.resource.clone()))
            .or_default();
        match how {
            End::Yes if ask.armed(now) => {
                *times = 0;
                return Some(ask);
            }
            End::No => *times = UNANSWERED,
            End::Yes | End::Unanswered => *times = times.saturating_add(1),
        }
        None
    }
}

static QUESTIONS: Mutex<Questions> = Mutex::new(Questions {
    ask: None,
    ended: None,
    refused: BTreeMap::new(),
});
/// Whether there is a question: read many times a frame.
static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn questions<R>(f: impl FnOnce(&mut Questions) -> R) -> R {
    let mut held = QUESTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let out = f(&mut held);
    ASKING.store(held.ask.is_some(), std::sync::atomic::Ordering::Relaxed);
    out
}

/// Whether the player is being asked: the question has the input then, as a
/// menu of ours does.
pub fn asking() -> bool {
    ASKING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Puts the question for `resource`'s own request, the one `[network.pages]`
/// made for it. The script says nothing that is shown: no words, no sites.
fn put(
    session: &mut Session,
    q: &mut Questions,
    resource: &str,
    now: Instant,
) -> Result<(), String> {
    let server = session
        .server
        .clone()
        .ok_or("no authenticated server is connected")?;
    let sites = session
        .requested
        .get(resource)
        .filter(|hosts| !hosts.is_empty())
        .ok_or("this resource has no [network.pages] sites on this server")?;
    if session.granted.get(resource) == Some(sites) {
        return Err("allowed already".into());
    }
    if let Some(why) = q.why_not(&server, resource, now) {
        return Err(why.into());
    }
    if session.pending.as_ref().is_some_and(|p| now < p.expires) {
        return Err("the player is answering in the F9 console".into());
    }
    let sites = sites.join(", ");
    if sites.len() > MOST_SHOWN {
        return Err("too many sites to show: the player can allow them in the F9 console".into());
    }
    let pending = session.prepare_approval(resource, now)?;
    q.ask = Some(Ask {
        server,
        resource: pending.resource,
        sites,
        code: pending.code,
        since: now,
    });
    Ok(())
}

/// `RequestNuiNetwork()`: asks the player whether this resource's page may
/// reach the sites the server listed for it. Ok says they are asked, not what
/// they answer.
pub fn ask(m: &larp_mod_api::Mod, resource: &str) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("pages have no internet on this system".into());
    }
    if crate::menu::shown() || crate::console::is_open() {
        return Err("the player is in a NextM menu".into());
    }
    if crate::discord::asking() {
        return Err("the player is being asked already".into());
    }
    // Where our question can't be drawn nothing is allowed.
    if !crate::ui::usable(m) {
        return Err("the player can't be asked here".into());
    }
    questions(|q| put(&mut state(), q, resource, Instant::now()))
}

fn note(sites: &str) -> String {
    format!(
        "It wants to load pictures, music or video from: {sites}.\n\nThose sites see your internet address, as when you open them in a browser. Say yes only if you want this yourself. NextM remembers a yes for this server."
    )
}

/// Once a frame: the question drawn, and the approval saved on the player's yes.
pub fn ask_tick(m: &larp_mod_api::Mod) {
    if !asking() {
        return;
    }
    let now = Instant::now();
    let Some(ask) = questions(|q| q.ask.clone()) else {
        return;
    };
    // The resource stopped, asks for other sites now, or the server changed:
    // what the player reads is no longer what a yes would allow.
    let stale = state().pending.as_ref().is_none_or(|p| p.code != ask.code);
    let gone = stale || crate::menu::shown() || crate::console::is_open() || !crate::ui::usable(m);
    let how = if gone || now.saturating_duration_since(ask.since) >= ASK_FOR {
        Some(End::Unanswered)
    } else if m.key_pressed(larp_mod_api::vk::ESCAPE) {
        Some(End::No)
    } else {
        let title = format!("Let this server's {} use the internet?", ask.resource);
        crate::ui::ask(m, &title, &note(&ask.sites), ask.armed(now))
            .map(|yes| if yes { End::Yes } else { End::No })
    };
    let Some(how) = how else { return };
    let allowed = questions(|q| q.end(how, now));
    let Some(ask) = allowed else {
        // Not allowed: what was prepared can't be confirmed later either.
        let mut session = state();
        if session.pending.as_ref().is_some_and(|p| p.code == ask.code) {
            session.pending = None;
        }
        drop(session);
        m.log(&format!(
            "nui net: {} was not allowed the internet ({how:?})",
            ask.resource
        ));
        return;
    };
    match confirm_approval(&m.data_dir(), ask.code) {
        Ok(said) => {
            m.log(&format!("nui net: {said}"));
            let text = format!(
                "{} may use the internet on this server. To take it back: F9, nui net revoke {}",
                ask.resource, ask.resource
            );
            crate::ui::notify(m, &text, 8000);
        }
        Err(e) => {
            m.log(&format!("nui net: {e}"));
            crate::ui::notify(m, &format!("Not allowed: {e}"), 8000);
        }
    }
}

pub fn command<'a>(
    dir: &Path,
    mut words: impl Iterator<Item = &'a str>,
) -> Result<String, String> {
    match words.next() {
        None | Some("status") => Ok(status()),
        Some("reload") if words.next().is_none() => {
            state().pending = None;
            reload_file(dir)
        }
        Some("approve") => {
            let resource = words.next().ok_or("nui net approve <resource>")?;
            if words.next().is_some() {
                return Err("nui net approve <resource>".into());
            }
            prepare_approval(resource)
        }
        Some("confirm") => {
            let code = words.next().and_then(|word| word.parse::<u64>().ok())
                .ok_or("nui net confirm <code>")?;
            if words.next().is_some() {
                return Err("nui net confirm <code>".into());
            }
            confirm_approval(dir, code)
        }
        Some("cancel") if words.next().is_none() => {
            state().pending = None;
            Ok("NUI network approval canceled.".into())
        }
        Some("revoke") => {
            let resource = words.next().ok_or("nui net revoke <resource|all>")?;
            if words.next().is_some() || (resource != "all" && !resource_name(resource)) {
                return Err("nui net revoke <resource|all>".into());
            }
            state().pending = None;
            revoke(dir, resource)
        }
        _ => Err("nui net [status|approve <resource>|confirm <code>|cancel|reload|revoke <resource|all>]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn config(server: &str, resource: &str, hosts: &[&str]) -> Config {
        validate(Config {
            version: VERSION,
            approvals: vec![Approval {
                server: server.into(),
                resource: resource.into(),
                hosts: hosts.iter().map(|host| (*host).into()).collect(),
            }],
        })
        .unwrap()
    }

    #[test]
    fn missing_or_wrong_scope_denies() {
        let server = fp('a');
        let requested = vec!["www.youtube.com".into()];
        assert!(intersection(&Config::default(), &server, "phone", &requested).is_empty());
        assert!(
            intersection(&config(&fp('b'), "phone", &["www.youtube.com"]), &server, "phone", &requested)
                .is_empty()
        );
        assert!(
            intersection(&config(&server, "other", &["www.youtube.com"]), &server, "phone", &requested)
                .is_empty()
        );
    }

    #[test]
    fn added_hosts_need_separate_approval() {
        let server = fp('a');
        let requested = vec!["www.youtube.com".into(), "new.example.com".into()];
        assert_eq!(
            intersection(&config(&server, "phone", &["www.youtube.com"]), &server, "phone", &requested),
            ["www.youtube.com"]
        );
    }

    #[test]
    fn youtube_embed_hosts_can_be_explicitly_allowed() {
        let server = fp('a');
        let requested = vec![
            "www.youtube.com".into(),
            "*.googlevideo.com".into(),
            "*.ytimg.com".into(),
        ];
        let config = config(
            &server,
            "phone",
            &["www.youtube.com", "*.googlevideo.com", "*.ytimg.com"],
        );
        assert_eq!(intersection(&config, &server, "phone", &requested), requested);
    }

    #[test]
    fn approval_confirmation_is_single_use_and_bound_to_the_disclosed_scope() {
        let now = Instant::now();
        let server = fp('a');
        let mut session = Session::default();
        let config = Config::default();
        session.request(&config, Some(&server), "phone", vec!["www.youtube.com".into()]);
        let pending = session.prepare_approval("phone", now).unwrap();
        assert!(session.granted.is_empty(), "preview must not grant access");
        session.request(&config, Some(&server), "phone", vec!["www.youtube.com".into(), "new.example.com".into()]);
        assert!(session.confirm_approval(pending.code, now).is_err(), "expanded request");
        let pending = session.prepare_approval("phone", now).unwrap();
        assert!(session.confirm_approval(pending.code, now + Duration::from_secs(60)).is_err());
        let pending = session.prepare_approval("phone", now).unwrap();
        assert_eq!(session.confirm_approval(pending.code, now).unwrap().hosts, pending.hosts);
        assert!(session.confirm_approval(pending.code, now).is_err(), "single use");
        let pending = session.prepare_approval("phone", now).unwrap();
        session.set_server(Some(&fp('b')));
        assert!(session.confirm_approval(pending.code, now).is_err(), "changed server");
    }

    #[test]
    fn confirmation_codes_are_six_digits_and_not_a_counter() {
        let codes: Vec<u64> = (1..=20).map(confirmation_code).collect();
        assert!(codes.iter().all(|c| (100_000..1_000_000).contains(c)));
        assert_ne!(codes[0], 1);
        assert!(codes.windows(2).any(|w| w[1] != w[0] + 1), "not a sequence a server can predict");
    }

    #[test]
    fn reconnect_rechecks_persistent_scope() {
        let server = fp('a');
        let config = config(&server, "phone", &["www.youtube.com"]);
        let requested = vec!["www.youtube.com".into()];
        let mut session = Session::default();
        let (first, _) = session.request(&config, Some(&server), "phone", requested.clone());
        assert_eq!(first.approved, requested);
        assert_eq!(session.set_server(None), ["phone"]);
        let (wrong, _) = session.request(&config, Some(&fp('b')), "phone", vec!["www.youtube.com".into()]);
        assert!(wrong.approved.is_empty());
        let (again, _) = session.request(&config, Some(&server), "phone", vec!["www.youtube.com".into()]);
        assert_eq!(again.approved, ["www.youtube.com"]);
    }

    #[test]
    fn reload_and_unmount_revoke_session_grants() {
        let server = fp('a');
        let config = config(&server, "phone", &["www.youtube.com"]);
        let mut session = Session::default();
        session.request(
            &config,
            Some(&server),
            "phone",
            vec!["www.youtube.com".into()],
        );
        assert_eq!(session.reload(&Config::default()), ["phone"]);
        assert!(session.granted.is_empty());
        session.request(
            &config,
            Some(&server),
            "phone",
            vec!["www.youtube.com".into()],
        );
        assert!(session.remove("phone"));
        assert!(!session.requested.contains_key("phone") && !session.granted.contains_key("phone"));
    }

    fn asked(hosts: &[&str]) -> Session {
        let mut session = Session::default();
        session.request(
            &Config::default(),
            Some(&fp('a')),
            "phone",
            hosts.iter().map(|h| (*h).into()).collect(),
        );
        session
    }

    #[test]
    fn a_script_only_asks_and_only_an_armed_yes_allows() {
        let now = Instant::now();
        let mut session = asked(&["www.youtube.com", "*.ytimg.com"]);
        let mut q = Questions::default();
        assert_eq!(
            q.end(End::Yes, now).map(|a| a.code),
            None,
            "nothing asked, nothing to allow"
        );
        put(&mut session, &mut q, "phone", now).unwrap();
        assert!(session.granted.is_empty(), "asking allows nothing");
        let ask = q.ask.clone().unwrap();
        assert_eq!(
            ask.sites, "www.youtube.com, *.ytimg.com",
            "every site is shown"
        );
        assert!(
            put(&mut session, &mut q, "phone", now).is_err(),
            "one question at a time"
        );
        assert!(!ask.armed(now) && ask.armed(now + ARM));
        let yes = q.end(End::Yes, now + ARM).expect("an armed yes");
        let allowed = session.confirm_approval(yes.code, now + ARM).unwrap();
        assert_eq!(
            (allowed.resource.as_str(), allowed.hosts.len()),
            ("phone", 2)
        );
        assert!(q.end(End::Yes, now + ARM).is_none(), "once");
    }

    #[test]
    fn a_yes_too_early_allows_nothing() {
        let now = Instant::now();
        let (mut session, mut q) = (asked(&["www.youtube.com"]), Questions::default());
        put(&mut session, &mut q, "phone", now).unwrap();
        assert!(q.end(End::Yes, now + ARM / 2).is_none());
    }

    #[test]
    fn a_no_holds_and_two_unanswered_are_a_no() {
        let now = Instant::now();
        let later = |n: u32| now + (ASK_GAP + ASK_FOR + Duration::from_secs(60)) * n;
        let (mut session, mut q) = (asked(&["www.youtube.com"]), Questions::default());
        put(&mut session, &mut q, "phone", now).unwrap();
        q.end(End::No, now + ARM);
        session.pending = None;
        assert_eq!(
            put(&mut session, &mut q, "phone", later(9)).unwrap_err(),
            "the player said no"
        );
        // Leaving and joining again, or another list of sites, doesn't bring it back.
        session.set_server(None);
        session.request(
            &Config::default(),
            Some(&fp('a')),
            "phone",
            vec!["new.example.com".into()],
        );
        assert!(put(&mut session, &mut q, "phone", later(10)).is_err());
        // It says nothing about another resource, or another server.
        session.request(
            &Config::default(),
            Some(&fp('a')),
            "radio",
            vec!["www.youtube.com".into()],
        );
        put(&mut session, &mut q, "radio", later(11)).unwrap();
        q.end(End::Unanswered, later(11));
        session.pending = None;
        assert_eq!(
            put(&mut session, &mut q, "radio", later(11) + ASK_GAP / 2).unwrap_err(),
            "the player was just asked"
        );
        put(&mut session, &mut q, "radio", later(12)).expect("unanswered once: asked again");
        q.end(End::Unanswered, later(12));
        session.pending = None;
        assert_eq!(
            put(&mut session, &mut q, "radio", later(13)).unwrap_err(),
            "the player said no"
        );
    }

    #[test]
    fn only_the_sites_the_server_listed_and_all_of_them_shown() {
        let now = Instant::now();
        let mut q = Questions::default();
        assert!(
            put(&mut Session::default(), &mut q, "phone", now).is_err(),
            "no server"
        );
        assert!(
            put(&mut asked(&["www.youtube.com"]), &mut q, "radio", now).is_err(),
            "it has no sites"
        );
        let long: Vec<String> = (0..20)
            .map(|i| format!("{}{i}.example.com", "a".repeat(40)))
            .collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        assert!(
            put(&mut asked(&long), &mut q, "phone", now)
                .unwrap_err()
                .contains("F9"),
            "never a cut list"
        );
        let server = fp('a');
        let mut session = Session::default();
        session.request(
            &config(&server, "phone", &["www.youtube.com"]),
            Some(&server),
            "phone",
            vec!["www.youtube.com".into()],
        );
        assert_eq!(
            put(&mut session, &mut q, "phone", now).unwrap_err(),
            "allowed already"
        );
        assert!(q.ask.is_none());
        // A request that changed while it was read can't be allowed by that yes.
        let mut session = asked(&["www.youtube.com"]);
        put(&mut session, &mut q, "phone", now).unwrap();
        session.request(
            &Config::default(),
            Some(&server),
            "phone",
            vec!["www.youtube.com".into(), "new.example.com".into()],
        );
        let yes = q.end(End::Yes, now + ARM).unwrap();
        assert!(session.confirm_approval(yes.code, now + ARM).is_err());
    }

    #[test]
    fn the_question_does_not_take_over_one_in_the_console() {
        let now = Instant::now();
        let (mut session, mut q) = (asked(&["www.youtube.com"]), Questions::default());
        let typed = session.prepare_approval("phone", now).unwrap();
        assert!(put(&mut session, &mut q, "phone", now).is_err());
        assert!(
            session.confirm_approval(typed.code, now).is_ok(),
            "the console's code still works"
        );
    }

    #[test]
    fn a_yes_reloads_only_its_own_page() {
        let map = |rows: &[(&str, &[&str])]| -> BTreeMap<String, Vec<String>> {
            rows.iter()
                .map(|(name, hosts)| (name.to_string(), hosts.iter().map(|h| h.to_string()).collect()))
                .collect()
        };
        let one = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let none = map(&[]);
        let phone = map(&[("phone", &["a.com"])]);
        let wider = map(&[("phone", &["a.com", "b.com"])]);
        assert_eq!(only_added(&none, &phone, &one(&["phone"])).as_deref(), Some("phone"));
        assert_eq!(only_added(&phone, &wider, &one(&["phone"])).as_deref(), Some("phone"));
        // Anything narrowed or taken away has connections to close: all restart.
        assert_eq!(only_added(&wider, &phone, &one(&["phone"])), None);
        assert_eq!(only_added(&phone, &none, &one(&["phone"])), None);
        assert_eq!(only_added(&none, &wider, &one(&["phone", "radio"])), None);
        assert_eq!(only_added(&phone, &phone, &[]), None);
    }
}
