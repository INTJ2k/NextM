//! Display only. Text is never permission to send a player's Fluxer identity.
use larp_net::list::Listed;

pub(crate) fn summary(server: &Listed) -> String {
    let l = &server.listing;
    describe(&l.tags, &l.name, &l.description)
}

fn describe(tags: &[String], name: &str, description: &str) -> String {
    let mut labels = Vec::new();
    for (label, keys) in [
        ("Fluxer sign-in", &["fluxer-required"][..]),
        (
            "Allowlist",
            &[
                "whitelist",
                "whitelisted",
                "allowlist",
                "allowlisted",
                "wl",
                "whitelist-required",
            ],
        ),
        ("Invite only", &["invite-only", "invitation-only"]),
        (
            "Password required",
            &["password", "passworded", "password-required"],
        ),
        ("Private", &["private"]),
        ("Staff only", &["staff-only"]),
        ("18+", &["18+"]),
    ] {
        if tags
            .iter()
            .any(|t| keys.iter().any(|k| t.eq_ignore_ascii_case(k)))
        {
            labels.push(label);
        }
    }
    let mut notes = Vec::new();
    for part in [name, description]
        .into_iter()
        .flat_map(|s| s.split(['|', '•', '·', '.', '!', '\n', ';']))
    {
        let lower = part.to_lowercase().replace(['-', '_'], " ");
        let words = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if words.iter().any(|w| {
            matches!(
                *w,
                "no" | "not"
                    | "sem"
                    | "sans"
                    | "sin"
                    | "ohne"
                    | "kein"
                    | "non"
                    | "free"
                    | "optional"
                    | "removed"
                    | "disabled"
                    | "off"
            )
        }) {
            continue;
        }
        let phrase = format!(" {} ", words.join(" "));
        for (label, patterns) in [
            (
                "Allowlist",
                &[
                    "whitelist required",
                    "whitelist only",
                    "whitelist pelo discord",
                    "whitelist discord",
                    "whitelist e regras",
                    "allowlist required",
                    "player approval required",
                ][..],
            ),
            ("Invite only", &["invite only", "invitation only"]),
            (
                "Password required",
                &["password required", "password protected"],
            ),
            ("Staff only", &["staff only"]),
            (
                "Fluxer sign-in",
                &["fluxer required", "fluxer sign in required"],
            ),
        ] {
            let standalone = label == "Allowlist"
                && matches!(
                    phrase.as_str(),
                    " whitelisted " | " whitelist " | " allowlisted " | " allowlist "
                );
            if !labels.contains(&label)
                && !notes.contains(&label)
                && (standalone || patterns.iter().any(|p| phrase.contains(&format!(" {p} "))))
            {
                notes.push(label);
            }
        }
    }
    if !notes.is_empty() {
        let note = format!("Host note: {}", notes.join(" + "));
        return if labels.is_empty() {
            note
        } else {
            format!("{} · {note}", labels.join(" + "))
        };
    }
    labels.join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_tags_and_host_notes() {
        let tags = ["fluxer-required", "wl", "whitelist", "first-join-v1"].map(String::from);
        assert_eq!(
            describe(&tags, "RP | Whitelisted", "Invite-only."),
            "Fluxer sign-in + Allowlist · Host note: Invite only"
        );
        assert_eq!(
            describe(&[], "City | Whitelisted", "whitelist pelo Discord"),
            "Host note: Allowlist"
        );
        assert_eq!(
            describe(&[], "City", "Password required"),
            "Host note: Password required"
        );
    }

    #[test]
    fn ordinary_invites_jobs_and_negations_are_not_requirements() {
        for text in [
            "No whitelist yet",
            "Sem WL",
            "Sem whitelist",
            "No password required",
            "Whitelisted LCPD/EMS/Mechanic",
            "Fluxer: fluxer.gg/invite",
            "WL",
            "not invite-only",
        ] {
            assert_eq!(
                describe(&["first-join-v1".into()], "RP", text),
                "",
                "{text}"
            );
        }
    }
}

// Treat directory metadata as a hint. Only a handshake can request a switch.
pub(super) fn build_hint(tags: &[String], local: u32) -> (Option<String>, bool) {
    let mut hints = tags.iter().filter(|t| t.starts_with("build-") || t.starts_with("min-build-"));
    let Some(tag) = hints.next() else { return (None, false) };
    if hints.next().is_some() { return (None, false); }
    if tag == "build-any" { return (Some("No build lock".into()), false); }
    let minimum = tag.starts_with("min-");
    let raw = tag.strip_prefix("min-build-").or_else(|| tag.strip_prefix("build-")).unwrap_or("");
    let Ok(n) = raw.parse::<u32>() else { return (None, false) };
    if n == 0 || raw != n.to_string() {
        return (None, false);
    }
    if minimum { (Some(format!("Build {n}+")), local < n) }
    else { (Some(format!("Build {n}")), local != n) }
}

#[test]
fn build_hints_never_infer_a_switch_from_bad_metadata() {
    let hint = |tag: &str| build_hint(&[tag.into()], 211);
    assert_eq!(hint("build-210"), (Some("Build 210".into()), true));
    assert_eq!(hint("min-build-210"), (Some("Build 210+".into()), false));
    assert!(hint("min-build-212").1);
    assert!(!hint("build-any").1);
    for tag in ["build-0","build-0001","build-+42","build-build-1","min-build-a","build-4294967296"] {
        assert_eq!(hint(tag), (None, false));
    }
    assert_eq!(build_hint(&["build-212".into(), "build-any".into()], 211), (None, false));
}
