//! FiveM-style permissions (ACE), kept in `permissions.txt` beside
//! `admins.txt`.
//!
//! A line is `add_ace <principal> <object> allow|deny` or
//! `add_principal <child> <parent>`. A principal is `identifier.<key>` (a
//! player's key, as in admins.txt), `identifier.fluxer:<id>` (a Fluxer
//! account, on a server that requires Fluxer), `group.<name>` or
//! `builtin.everyone`. An object is dot-separated, and a rule on `command`
//! also covers `command.kick` and `command.kick.extra`. Of the rules that
//! match, the most specific wins; at the same level, deny wins; nothing
//! matching is not allowed. Admins (admins.txt) are in `group.admin`, which
//! has `command` built in.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// The longest principal or object.
pub const MAX_NAME: usize = 128;
/// The most lines a file is read to (a typo should not fill the memory).
pub const MAX_LINES: usize = 10_000;

/// One rule: `principal` may (or may not) `object`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ace {
    pub principal: String,
    pub object: String,
    pub allow: bool,
}

/// What a line of the file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Ace(Ace),
    /// `child` has every rule of `parent`.
    Principal { child: String, parent: String },
}

impl std::fmt::Display for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Line::Ace(a) => write!(f, "add_ace {} {} {}", a.principal, a.object, if a.allow { "allow" } else { "deny" }),
            Line::Principal { child, parent } => write!(f, "add_principal {child} {parent}"),
        }
    }
}

/// Whether `s` may be a principal or an object: 1 to [`MAX_NAME`] of
/// `A-Z a-z 0-9 _ . : -`, with no empty part between dots.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
        && !s.split('.').any(str::is_empty)
}

fn name(s: &str, what: &str) -> Result<String, String> {
    if valid_name(s) {
        Ok(s.to_ascii_lowercase())
    } else {
        Err(format!("`{s}` is no {what}: 1 to {MAX_NAME} of A-Z a-z 0-9 _ . : - with no empty part between dots"))
    }
}

/// The rule of an `add_ace`/`remove_ace` line's words after the command.
pub fn ace(words: &[&str]) -> Result<Ace, String> {
    let [principal, object, verdict] = words else {
        return Err("<principal> <object> allow|deny".into());
    };
    let allow = match verdict.to_ascii_lowercase().as_str() {
        "allow" => true,
        "deny" => false,
        _ => return Err(format!("`{verdict}`: allow or deny")),
    };
    Ok(Ace { principal: name(principal, "principal")?, object: name(object, "object")?, allow })
}

/// The pair of an `add_principal`/`remove_principal` line's words.
pub fn principal(words: &[&str]) -> Result<(String, String), String> {
    let [child, parent] = words else {
        return Err("<child> <parent>".into());
    };
    let (child, parent) = (name(child, "principal")?, name(parent, "principal")?);
    if child == parent {
        return Err(format!("{child} can't be its own parent"));
    }
    Ok((child, parent))
}

/// One line of the file: nothing (blank or a comment), a rule, or why not.
pub fn parse_line(text: &str) -> Result<Option<Line>, String> {
    let text = text.split('#').next().unwrap_or("").trim();
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some((word, rest)) = words.split_first() else { return Ok(None) };
    match word.to_ascii_lowercase().as_str() {
        "add_ace" => ace(rest).map(|a| Some(Line::Ace(a))).map_err(|e| format!("add_ace {e}")),
        "add_principal" => {
            principal(rest).map(|(child, parent)| Some(Line::Principal { child, parent })).map_err(|e| format!("add_principal {e}"))
        }
        _ => Err(format!("`{word}`: a line is add_ace or add_principal")),
    }
}

/// The rules in force, and where each came from (for `test_ace`).
#[derive(Debug, Default)]
pub struct Permissions {
    aces: Vec<(Ace, String)>,
    parents: Vec<(String, String, String)>,
    /// The file the console's add and remove change (none in tests).
    pub file: Option<PathBuf>,
}

/// The permissions, shared by the console and the resources.
pub type Shared = Arc<RwLock<Permissions>>;

/// Where the rule admins have built in comes from.
pub const BUILT_IN: &str = "built in (admins.txt)";

impl Permissions {
    /// The rules in `text` (from `file`, named in what is said), and what
    /// was wrong with the lines that were ignored.
    pub fn parse(text: &str, file: &str) -> (Permissions, Vec<String>) {
        let mut p = Permissions::default();
        let mut warnings = Vec::new();
        for (n, line) in text.lines().take(MAX_LINES).enumerate() {
            let at = format!("{file}:{}", n + 1);
            match parse_line(line) {
                Ok(Some(l)) => {
                    p.insert(l, at);
                }
                Ok(None) => {}
                Err(e) => warnings.push(format!("{at}: ignored ({e})")),
            }
        }
        if text.lines().nth(MAX_LINES).is_some() {
            warnings.push(format!("{file}: only the first {MAX_LINES} lines are read"));
        }
        (p, warnings)
    }

    /// The rules in the file at `path` (none if it is missing), and what was
    /// wrong with the lines that were ignored.
    pub fn load(path: &Path) -> (Permissions, Vec<String>) {
        let shown = path.file_name().map_or_else(|| path.display().to_string(), |f| f.to_string_lossy().into_owned());
        let (mut p, mut warnings) = match std::fs::read_to_string(path) {
            Ok(text) => Permissions::parse(&text, &shown),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => (Permissions::default(), vec![format!("{}: not read ({e}): no permissions beyond the admins'", path.display())]),
        };
        warnings.truncate(50);
        p.file = Some(path.to_owned());
        (p, warnings)
    }

    /// Adds `line`'s rule (unless it is there); says whether it was new.
    pub fn insert(&mut self, line: Line, from: String) -> bool {
        match line {
            Line::Ace(a) => {
                if self.aces.iter().any(|(b, _)| *b == a) {
                    return false;
                }
                self.aces.push((a, from));
            }
            Line::Principal { child, parent } => {
                if self.parents.iter().any(|(c, p, _)| *c == child && *p == parent) {
                    return false;
                }
                self.parents.push((child, parent, from));
            }
        }
        true
    }

    /// Takes `line`'s rule out; says whether it was there.
    pub fn remove(&mut self, line: &Line) -> bool {
        let before = self.aces.len() + self.parents.len();
        match line {
            Line::Ace(a) => self.aces.retain(|(b, _)| b != a),
            Line::Principal { child, parent } => self.parents.retain(|(c, p, _)| c != child || p != parent),
        }
        before != self.aces.len() + self.parents.len()
    }

    /// Every principal of a player with `identifiers` (their key, and their
    /// Fluxer account as `fluxer:<id>`): those, `builtin.everyone`,
    /// `group.admin` for an admin, and every parent these lead to.
    pub fn principals(&self, identifiers: &[String], admin: bool) -> Vec<String> {
        let mut all: Vec<String> = identifiers.iter().map(|i| format!("identifier.{}", i.to_ascii_lowercase())).collect();
        all.push("builtin.everyone".into());
        if admin {
            all.push("group.admin".into());
        }
        self.with_parents(all)
    }

    /// `start` and every parent they lead to, each once (a loop ends).
    fn with_parents(&self, start: Vec<String>) -> Vec<String> {
        let mut seen: HashSet<String> = start.iter().cloned().collect();
        let mut all = start;
        let mut i = 0;
        while i < all.len() {
            for (child, parent, _) in &self.parents {
                if *child == all[i] && seen.insert(parent.clone()) {
                    all.push(parent.clone());
                }
            }
            i += 1;
        }
        all
    }

    /// The rule that decides `object` for `principals` (allow or deny, and
    /// where it came from), if any matches.
    pub fn decide(&self, principals: &[String], object: &str) -> Option<(bool, String)> {
        let object = object.to_ascii_lowercase();
        let built_in = Ace { principal: "group.admin".into(), object: "command".into(), allow: true };
        let rules = std::iter::once((&built_in, BUILT_IN)).chain(self.aces.iter().map(|(a, from)| (a, from.as_str())));
        rules
            .filter(|(a, _)| principals.contains(&a.principal) && covers(&a.object, &object))
            // The most parts first; at the same, deny before allow.
            .max_by_key(|(a, _)| (a.object.split('.').count(), !a.allow))
            .map(|(a, from)| (a.allow, format!("{from}: {}", Line::Ace(a.clone()))))
    }

    /// Whether `principals` may `object`.
    pub fn allowed(&self, principals: &[String], object: &str) -> bool {
        self.decide(principals, object).is_some_and(|(allow, _)| allow)
    }

    /// Whether `principal` (and what it leads to) may `object`.
    pub fn principal_allowed(&self, principal: &str, object: &str) -> bool {
        self.allowed(&self.with_parents(vec![principal.to_ascii_lowercase()]), object)
    }

    /// The rules, one a line, for `list_aces`.
    pub fn list_aces(&self) -> Vec<String> {
        std::iter::once(format!("add_ace group.admin command allow  # {BUILT_IN}"))
            .chain(self.aces.iter().map(|(a, from)| format!("{}  # {from}", Line::Ace(a.clone()))))
            .collect()
    }

    /// The parents, one a line, for `list_principals`.
    pub fn list_principals(&self) -> Vec<String> {
        self.parents.iter().map(|(c, p, from)| format!("add_principal {c} {p}  # {from}")).collect()
    }
}

/// Whether a rule on `rule` covers `object`: the same, or under it.
fn covers(rule: &str, object: &str) -> bool {
    object == rule || object.strip_prefix(rule).is_some_and(|rest| rest.starts_with('.'))
}

/// The identifiers of a player with `key` and Fluxer account `fluxer`, as
/// admins.txt counts them: none for a guest, who proved no key.
pub fn identifiers(key: &str, fluxer: Option<&larp_net::fluxer::Account>) -> Vec<String> {
    if key.starts_with("guest:") {
        return Vec::new();
    }
    let mut ids = vec![key.to_ascii_lowercase()];
    ids.extend(fluxer.map(|a| larp_net::server::fluxer_admin(&a.id)));
    ids
}

/// `line` with a player `#<id>` as the principal of `add_principal`,
/// `remove_principal` or `test_ace` replaced by their identifier
/// (`identifier` gives it: their key, or their Fluxer account where it
/// counts), as `admin add #<id>` does. Else `line` as it is.
pub fn with_player(line: &str, identifier: impl Fn(u32) -> Option<String>) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        [cmd @ ("add_principal" | "remove_principal" | "test_ace"), who, rest @ ..] if who.starts_with('#') => {
            match who[1..].parse::<u32>().ok().and_then(&identifier) {
                Some(id) => std::iter::once(cmd.to_string()).chain(std::iter::once(format!("identifier.{id}"))).chain(rest.iter().map(|w| w.to_string())).collect::<Vec<_>>().join(" "),
                None => line.to_owned(),
            }
        }
        _ => line.to_owned(),
    }
}

/// What `test_ace` says of `who`, whose principals are `principals`.
fn verdict(perms: &Permissions, who: &str, principals: &[String], object: &str) -> String {
    match perms.decide(principals, object) {
        Some((true, by)) => format!("{who} {object}: allowed, by {by}"),
        Some((false, by)) => format!("{who} {object}: denied, by {by}"),
        None => format!("{who} {object}: denied (no rule matches)"),
    }
}

/// `test_ace #<id> <object>`, for a player who is in: decided as the game
/// decides it for them. `player` gives their identifiers and whether they are
/// an admin. `None` for any other line, and for nobody's number.
pub fn test_player(shared: &Shared, line: &str, player: impl Fn(u32) -> Option<(Vec<String>, bool)>) -> Option<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let ["test_ace", who, object] = words.as_slice() else { return None };
    let (identifiers, admin) = player(who.strip_prefix('#')?.parse().ok()?)?;
    if !valid_name(object) {
        return None;
    }
    let perms = shared.read().unwrap_or_else(|e| e.into_inner());
    Some(verdict(&perms, who, &perms.principals(&identifiers, admin), object))
}

/// A console line of the permissions' own (`add_ace` and the rest), with
/// `file` changed by add and remove; `None` if it is not one of them.
pub fn console(shared: &Shared, line: &str) -> Option<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let (&cmd, rest) = words.split_first()?;
    let usage = |e: String| format!("{cmd} {e}");
    Some(match cmd {
        "add_ace" | "remove_ace" => match ace(rest) {
            Ok(a) => change(shared, cmd == "add_ace", Line::Ace(a)),
            Err(e) => usage(e),
        },
        "add_principal" | "remove_principal" => match principal(rest) {
            Ok((child, parent)) => change(shared, cmd == "add_principal", Line::Principal { child, parent }),
            Err(e) => usage(e),
        },
        "test_ace" => {
            let [p, o] = rest else { return Some(usage("<principal> <object>".into())) };
            if !valid_name(p) || !valid_name(o) {
                return Some(usage("<principal> <object>: 1 to 128 of A-Z a-z 0-9 _ . : -".into()));
            }
            let perms = shared.read().unwrap_or_else(|e| e.into_inner());
            let p = p.to_ascii_lowercase();
            let mut all = vec![p.clone()];
            // A player, whoever they are, is in it too.
            if p.starts_with("identifier.") {
                all.push("builtin.everyone".into());
            }
            verdict(&perms, &p, &perms.with_parents(all), o)
        }
        "list_aces" => shared.read().unwrap_or_else(|e| e.into_inner()).list_aces().join("\n"),
        "list_principals" => {
            let list = shared.read().unwrap_or_else(|e| e.into_inner()).list_principals();
            if list.is_empty() { "no add_principal lines".into() } else { list.join("\n") }
        }
        _ => return None,
    })
}

/// Adds or removes `line`, in force at once and in the file.
fn change(shared: &Shared, add: bool, line: Line) -> String {
    let mut perms = shared.write().unwrap_or_else(|e| e.into_inner());
    let file = perms.file.clone();
    let shown = file.as_ref().and_then(|f| f.file_name()).map_or_else(|| "permissions".into(), |f| f.to_string_lossy().into_owned());
    if add {
        if !perms.insert(line.clone(), format!("{shown}: console")) {
            return format!("{line}: there already");
        }
    } else if !perms.remove(&line) {
        return format!("no `{line}` to remove");
    }
    let Some(file) = file else { return format!("{line}: done (no file to save it in)") };
    let saved = if add { crate::config::add_permission(&file, &line) } else { crate::config::remove_permission(&file, &line) };
    let what = if add { line.to_string() } else { format!("removed {line}") };
    match saved {
        Ok(()) => format!("{what} (saved in {})", file.display()),
        Err(e) => format!("{what}, until the server stops: not saved ({e})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perms(text: &str) -> Permissions {
        let (p, warnings) = Permissions::parse(text, "permissions.txt");
        assert!(warnings.is_empty(), "{warnings:?}");
        p
    }

    fn player(p: &Permissions, key: &str) -> Vec<String> {
        p.principals(&[key.into()], false)
    }

    #[test]
    fn good_lines_are_read_and_bad_ones_ignored_with_a_warning() {
        let text = "\
# staff
add_ace group.moderator command.kick allow  # mods kick
add_principal identifier.abc group.moderator
ADD_ACE Group.Police police.Armory DENY
add_ace group.x command maybe
add_ace group.x command
add_ace group.x comm..and allow
add_ace group/x command allow
add_principal group.a group.a
give_ace group.x command allow
add_ace group.x command allow extra
";
        let (p, warnings) = Permissions::parse(text, "permissions.txt");
        assert_eq!(p.aces.len(), 2);
        assert_eq!(p.aces[1].0, Ace { principal: "group.police".into(), object: "police.armory".into(), allow: false });
        assert_eq!(p.aces[0].1, "permissions.txt:2");
        assert_eq!(p.parents.len(), 1);
        assert_eq!(warnings.len(), 7, "{warnings:?}");
        assert!(warnings[0].starts_with("permissions.txt:5: ignored"), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("give_ace")));
    }

    #[test]
    fn names_are_checked() {
        assert!(valid_name("identifier.fluxer:123"));
        assert!(valid_name("group.staff-2_b"));
        assert!(!valid_name(""));
        assert!(!valid_name(".command"));
        assert!(!valid_name("command."));
        assert!(!valid_name("a b"));
        assert!(!valid_name("a;b"));
        assert!(!valid_name(&"a".repeat(MAX_NAME + 1)));
        assert!(valid_name(&"a".repeat(MAX_NAME)));
    }

    #[test]
    fn a_rule_covers_its_object_and_what_is_under_it() {
        let p = perms("add_ace builtin.everyone command allow\nadd_ace builtin.everyone shop.buy allow");
        let me = player(&p, "k");
        assert!(p.allowed(&me, "command"));
        assert!(p.allowed(&me, "command.kick"));
        assert!(p.allowed(&me, "command.kick.extra"));
        assert!(!p.allowed(&me, "commandx"), "not a prefix of the text, of the parts");
        assert!(!p.allowed(&me, "shop"), "nothing above it");
        assert!(!p.allowed(&me, "garage"), "nothing matching is not allowed");
        assert!(p.allowed(&me, "SHOP.BUY"), "any case");
    }

    #[test]
    fn the_most_specific_wins_and_deny_wins_at_the_same_level() {
        let p = perms(
            "add_ace group.mod command allow\nadd_ace group.mod command.ban deny\nadd_ace group.mod command.ban.temp allow\n\
             add_ace group.a x allow\nadd_ace group.b x deny\nadd_principal identifier.k group.mod\n\
             add_principal identifier.k group.a\nadd_principal identifier.k group.b",
        );
        let me = player(&p, "k");
        assert!(p.allowed(&me, "command.kick"));
        assert!(!p.allowed(&me, "command.ban"));
        assert!(p.allowed(&me, "command.ban.temp"));
        assert!(!p.allowed(&me, "x"), "deny beats allow from another principal");
        let (allow, by) = p.decide(&me, "command.ban.permanent").unwrap();
        assert!(!allow);
        assert_eq!(by, "permissions.txt:2: add_ace group.mod command.ban deny");
    }

    #[test]
    fn principals_are_followed_through_and_loops_end() {
        let p = perms(
            "add_principal identifier.k group.mod\nadd_principal group.mod group.helper\n\
             add_principal group.helper group.mod\nadd_ace group.helper report allow",
        );
        let me = player(&p, "k");
        assert!(me.contains(&"group.helper".to_owned()));
        assert_eq!(me.iter().filter(|m| *m == "group.mod").count(), 1);
        assert!(p.allowed(&me, "report"));
        assert!(!p.allowed(&player(&p, "other"), "report"));
        assert!(p.principal_allowed("group.mod", "report"));
        assert!(!p.principal_allowed("group.other", "report"));
    }

    #[test]
    fn everyone_has_builtin_everyone() {
        let p = perms("add_ace builtin.everyone chat allow");
        assert!(p.allowed(&player(&p, "anyone"), "chat"));
        assert!(p.allowed(&p.principals(&[], false), "chat"), "a guest too");
    }

    #[test]
    fn an_admin_keeps_every_command_unless_a_rule_denies_one() {
        let p = Permissions::default();
        let admin = p.principals(&["k".into()], true);
        assert!(p.allowed(&admin, "command.kick"));
        assert!(p.allowed(&admin, "command"));
        assert!(!p.allowed(&admin, "police.armory"), "only commands are built in");
        assert!(!p.allowed(&player(&p, "k"), "command.kick"));
        let (_, by) = p.decide(&admin, "command.say").unwrap();
        assert!(by.starts_with(BUILT_IN));
    }

    #[test]
    fn identifiers_are_the_key_and_the_fluxer_account() {
        let account = larp_net::fluxer::Account { id: "123".into(), username: "u".into(), global_name: None, avatar: None };
        assert_eq!(identifiers("ABC", Some(&account)), ["abc", "fluxer:123"]);
        assert_eq!(identifiers("abc", None), ["abc"]);
        assert!(identifiers("guest:1", Some(&account)).is_empty());
        let p = perms("add_ace identifier.fluxer:123 command.kick allow");
        assert!(p.allowed(&p.principals(&identifiers("abc", Some(&account)), false), "command.kick"));
    }

    #[test]
    fn console_commands_change_the_rules_and_the_file() {
        let dir = std::env::temp_dir().join(format!("sixm-permissions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("permissions.txt");
        let _ = std::fs::remove_file(&file);
        let shared: Shared = Arc::new(RwLock::new(Permissions::load(&file).0));
        let run = |line: &str| console(&shared, line).unwrap();
        assert!(run("add_ace group.mod command.kick allow").contains("saved in"));
        assert!(run("add_ace group.mod command.kick allow").contains("there already"));
        assert!(run("add_principal identifier.abc group.mod").contains("saved in"));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# "), "a new file has the header");
        assert!(text.contains("\nadd_ace group.mod command.kick allow\n"));
        assert!(text.contains("\nadd_principal identifier.abc group.mod\n"));
        assert!(run("test_ace identifier.abc command.kick").starts_with("identifier.abc command.kick: allowed, by permissions.txt: console: add_ace group.mod command.kick allow"));
        assert!(run("test_ace identifier.abc command.ban").contains("denied (no rule matches)"));
        assert!(run("list_aces").contains("add_ace group.mod command.kick allow"));
        assert!(run("list_principals").contains("add_principal identifier.abc group.mod"));
        // Read back as a start would.
        let (again, warnings) = Permissions::load(&file);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(again.principal_allowed("identifier.abc", "command.kick"));
        assert!(run("remove_ace group.mod command.kick allow").contains("removed"));
        assert!(run("remove_ace group.mod command.kick allow").starts_with("no "));
        assert!(run("remove_principal identifier.abc group.mod").contains("removed"));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("\nadd_ace group.mod ") && !text.contains("\nadd_principal"), "{text}");
        assert!(text.contains("# add_ace group.moderator"), "the comments stay: {text}");
        assert!(!shared.read().unwrap().principal_allowed("identifier.abc", "command.kick"));
        // Checked before anything changes.
        assert!(run("add_ace group.mod command.kick maybe").contains("allow or deny"));
        assert!(run("add_ace group.mod command;rm allow").contains("is no object"));
        assert!(run("add_ace group.mod").contains("<principal> <object> allow|deny"));
        assert!(run("add_principal group.a group.a").contains("own parent"));
        assert!(run("test_ace a").contains("<principal> <object>"));
        // Every player is in builtin.everyone; a group is not.
        assert!(run("add_ace builtin.everyone command.say allow").contains("saved in"));
        assert!(run("test_ace identifier.abc command.say").contains("allowed, by permissions.txt: console: add_ace builtin.everyone"));
        assert!(run("test_ace group.mod command.say").contains("denied (no rule matches)"));
        assert_eq!(console(&shared, "admin add x"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_player_in_is_named_by_number() {
        let who = |id: u32| (id == 7).then(|| "abc".to_owned());
        assert_eq!(with_player("add_principal #7 group.mod", who), "add_principal identifier.abc group.mod");
        assert_eq!(with_player("test_ace #7 command.kick", who), "test_ace identifier.abc command.kick");
        assert_eq!(with_player("remove_principal #7 group.mod", who), "remove_principal identifier.abc group.mod");
        assert_eq!(with_player("add_principal #8 group.mod", who), "add_principal #8 group.mod", "nobody: refused as it is");
        assert_eq!(with_player("add_ace #7 command allow", who), "add_ace #7 command allow", "a rule names a group");
        let shared: Shared = Default::default();
        assert!(console(&shared, "add_principal #8 group.mod").unwrap().contains("is no principal"));
    }

    #[test]
    fn a_line_that_is_not_understood_stays_in_the_file() {
        let dir = std::env::temp_dir().join(format!("sixm-permissions-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("permissions.txt");
        std::fs::write(&file, "add_ace group.x command maybe\nadd_ace group.a b allow").unwrap();
        let (p, warnings) = Permissions::load(&file);
        assert_eq!(warnings.len(), 1);
        let shared: Shared = Arc::new(RwLock::new(p));
        assert!(console(&shared, "remove_ace group.a b allow").unwrap().contains("saved"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "add_ace group.x command maybe\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
