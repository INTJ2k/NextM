//! Where each resource's folder is: right in the resources folder, or in a
//! category folder there, `[name]` as on FiveM's servers. Categories may hold
//! categories. A category only sorts folders: the resource keeps its own
//! folder's name, which stays unique over the whole resources folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// Categories within categories looked into.
const DEEPEST: usize = 8;

/// Whether a folder of this name is a category: `[gameplay]`.
pub(crate) fn is_category(name: &str) -> bool {
    name.len() > 2 && name.starts_with('[') && name.ends_with(']')
}

pub(crate) fn is_resource(dir: &Path) -> bool {
    dir.join("resource.toml").is_file() || super::fivem::file(dir).is_some()
}

/// What [`scan`] found.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    /// Every resource's name and folder, by name. Names are as on disk, not checked.
    pub list: Vec<(String, PathBuf)>,
    /// What was left out, and why.
    pub problems: Vec<String>,
}

/// The categories in `dir` (no links: one could lead back up), by name.
fn categories(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            is_category(&e.file_name().to_string_lossy()) && e.file_type().is_ok_and(|k| k.is_dir())
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// Every resource of the resources folder. Of two with one name, the one
/// nearest the top is used, then the first by its category's name: the same
/// one [`find`] gives.
pub(crate) fn scan(root: &Path) -> Scan {
    is_root(root);
    let mut out = Scan::default();
    let mut seen: BTreeMap<String, PathBuf> = BTreeMap::new();
    let shown = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .display()
            .to_string()
            .replace('\\', "/")
    };
    let mut level = vec![root.to_owned()];
    for depth in 0..=DEEPEST {
        let mut next = Vec::new();
        for dir in &level {
            let entries = match std::fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(e) => {
                    out.problems
                        .push(format!("resources: {}: {e}", dir.display()));
                    continue;
                }
            };
            let mut here = Vec::new();
            for e in entries {
                match e {
                    Ok(e) => here.push((e.file_name().to_string_lossy().into_owned(), e)),
                    Err(e) => out
                        .problems
                        .push(format!("resources: {}: {e}", dir.display())),
                }
            }
            here.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, e) in here {
                let path = e.path();
                if is_category(&name) {
                    match e.file_type() {
                        Ok(k) if k.is_symlink() => out.problems.push(format!(
                            "resources: {} is a link: category folders must be real folders",
                            shown(&path)
                        )),
                        Ok(k) if k.is_dir() && depth == DEEPEST => out.problems.push(format!(
                            "resources: {} is more than {DEEPEST} categories deep: not looked into",
                            shown(&path)
                        )),
                        _ => {}
                    }
                    continue;
                }
                if !is_resource(&path) {
                    continue;
                }
                // Names that differ in case only are one folder on Windows. Right in
                // the resources folder the disk itself decides that.
                let key = name.to_ascii_lowercase();
                if depth > 0
                    && let Some(first) = seen.get(&key)
                {
                    out.problems.push(format!(
                        "{name}: two resources have this name: {} is used, {} is not (rename one)",
                        shown(first),
                        shown(&path)
                    ));
                    continue;
                }
                seen.entry(key).or_insert_with(|| path.clone());
                out.list.push((name, path));
            }
            if depth < DEEPEST {
                next.extend(categories(dir));
            }
        }
        level = next;
    }
    out.list.sort();
    out
}

/// Which of a folder's resources has `name`, as [`scan`] counts them: names
/// that differ in case only are one name, whatever the disk says. `here` are
/// the folder's resources, `exact` whether the disk opens one called `name`.
#[derive(Debug, PartialEq, Eq)]
enum Named {
    /// This one, by the name it was asked for.
    This,
    /// Another one has the name already: `name` is not used.
    Taken,
    None,
}

fn named(here: &[String], name: &str, exact: bool, top: bool) -> Named {
    let mut same: Vec<&String> = here
        .iter()
        .filter(|n| n.eq_ignore_ascii_case(name))
        .collect();
    same.sort();
    match same[..] {
        [] => Named::None,
        // Right in the resources folder the disk itself decides.
        _ if top && exact => Named::This,
        // The disk opens it by another spelling (Windows), or it is this one.
        [only] if exact || only == name => Named::This,
        [first, ..] if first == name => Named::This,
        _ => Named::Taken,
    }
}

/// The resources right in `dir` whose name is `name` but for the case.
fn alike(dir: &Path, name: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .filter(|e| is_resource(&e.path()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// The folder of the resource called `name`, if there is one: the one
/// [`scan`] lists.
pub(crate) fn find(root: &Path, name: &str) -> Option<PathBuf> {
    // Nearly every resource, at no more than a look at its manifest.
    let at = root.join(name);
    if is_resource(&at) {
        return Some(at);
    }
    let mut level = vec![root.to_owned()];
    for depth in 0..=DEEPEST {
        for dir in &level {
            let at = dir.join(name);
            match named(&alike(dir, name), name, is_resource(&at), depth == 0) {
                Named::This => return Some(at),
                Named::Taken => return None,
                Named::None => {}
            }
        }
        level = level.iter().flat_map(|d| categories(d)).collect();
    }
    None
}

/// How the folder of the resource `name` opens is written on the disk: another
/// spelling than `name` only where the disk takes any (Windows).
pub(crate) fn spelled(root: &Path, name: &str) -> Option<String> {
    let mut all = alike(find(root, name)?.parent()?, name);
    match all.iter().position(|n| n == name) {
        Some(at) => Some(all.swap_remove(at)),
        None => all.pop(),
    }
}

/// Where the resource that started in `dir` is now: there, or where the host
/// moved its folder since. `dir` when it is nowhere.
pub(crate) fn now(dir: &Path) -> PathBuf {
    if is_resource(dir) {
        return dir.to_owned();
    }
    let name = dir.file_name().map(|n| n.to_string_lossy());
    root_of(dir)
        .zip(name)
        .and_then(|(root, name)| find(root, &name))
        .unwrap_or_else(|| dir.to_owned())
}

/// [`find`], or where it would be right in the resources folder: what is said
/// about a missing one names that place.
pub(crate) fn place(root: &Path, name: &str) -> PathBuf {
    find(root, name).unwrap_or_else(|| root.join(name))
}

/// The resources folders whose own name looks like a category's
/// (`--resources [server]`): [`root_of`] stops there.
static BRACKETED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// A server's resources folder, told before any of its resources loads.
pub(crate) fn is_root(dir: &Path) {
    if dir
        .file_name()
        .is_some_and(|n| is_category(&n.to_string_lossy()))
    {
        let mut all = BRACKETED.write().unwrap_or_else(|e| e.into_inner());
        if !all.iter().any(|d| d == dir) {
            all.push(dir.to_owned());
        }
    }
}

/// The resources folder a resource's folder is in: up past its categories,
/// and no further than a folder [`is_root`] was told of.
pub(crate) fn root_of(dir: &Path) -> Option<&Path> {
    let roots = BRACKETED.read().unwrap_or_else(|e| e.into_inner());
    // The same folder may be written another way (canonicalized, or in other
    // case). The disk is asked only where a folder named so was told of.
    let same = |r: &PathBuf, at: &Path| {
        r == at || matches!((r.canonicalize(), at.canonicalize()), (Ok(r), Ok(at)) if r == at)
    };
    let mut at = dir.parent()?;
    while at
        .file_name()
        .is_some_and(|n| is_category(&n.to_string_lossy()))
        && !roots.iter().any(|r| same(r, at))
    {
        at = at.parent()?;
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("sixm-folders-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn put(root: &Path, dir: &str, file: &str) {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::write(root.join(dir).join(file), "").unwrap();
    }

    #[test]
    fn only_bracketed_names_are_categories() {
        for yes in ["[jobs]", "[my jobs]", "[a]"] {
            assert!(is_category(yes), "{yes}");
        }
        for no in ["jobs", "[jobs", "jobs]", "[]", "", "["] {
            assert!(!is_category(no), "{no}");
        }
    }

    #[test]
    fn resources_are_found_in_categories_at_any_depth() {
        let root = temp("depth");
        put(&root, "chat", "resource.toml");
        put(&root, "[jobs]/police", "fxmanifest.lua");
        put(&root, "[jobs]/[ems]/medic", "resource.toml");
        // Not a category, so not looked into; no manifest, so no resource.
        put(&root, "plain/hidden", "resource.toml");
        put(&root, "[jobs]/notes", "read.txt");
        let s = scan(&root);
        let names: Vec<&str> = s.list.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["chat", "medic", "police"]);
        assert!(s.problems.is_empty(), "{:?}", s.problems);
        for (name, dir) in &s.list {
            assert_eq!(find(&root, name).as_ref(), Some(dir));
            assert_eq!(root_of(dir), Some(root.as_path()));
        }
        assert_eq!(find(&root, "hidden"), None);
        assert_eq!(place(&root, "hidden"), root.join("hidden"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What a case-sensitive disk (Linux) can hold, which Windows can't.
    #[test]
    fn names_that_differ_in_case_only_are_one_name() {
        let here = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        // Linux: only the very name opens.
        let linux =
            |names: &[&str], name: &str, top| named(&here(names), name, names.contains(&name), top);
        assert_eq!(linux(&["Shop"], "Shop", false), Named::This);
        // `shop` in a later category is not used, so it isn't found either.
        assert_eq!(linux(&["Shop"], "shop", false), Named::Taken);
        assert_eq!(linux(&["Shop"], "shop", true), Named::Taken);
        // Two in one category: the first, as the list has it.
        assert_eq!(linux(&["shop", "Shop"], "Shop", false), Named::This);
        assert_eq!(linux(&["shop", "Shop"], "shop", false), Named::Taken);
        // Right in the resources folder both are listed, and both are found.
        assert_eq!(linux(&["shop", "Shop"], "shop", true), Named::This);
        assert_eq!(linux(&["bank"], "shop", false), Named::None);
        // Windows opens it by any spelling.
        assert_eq!(named(&here(&["Shop"]), "shop", true, false), Named::This);
        assert_eq!(named(&here(&["Shop"]), "shop", true, true), Named::This);
    }

    /// On a disk that keeps them apart (Linux, a Windows folder set so).
    #[test]
    fn on_a_case_sensitive_disk_the_list_and_the_search_agree() {
        let root = temp("letters");
        put(&root, "[a]/Shop", "resource.toml");
        put(&root, "[b]/shop", "resource.toml");
        put(&root, "Bank", "resource.toml");
        if root.join("bank").exists() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        put(&root, "bank", "resource.toml");
        let s = scan(&root);
        let names: Vec<&str> = s.list.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Bank", "Shop", "bank"]);
        assert_eq!(s.problems.len(), 1, "{:?}", s.problems);
        for (name, dir) in &s.list {
            assert_eq!(find(&root, name).as_ref(), Some(dir));
            assert_eq!(spelled(&root, name).as_ref(), Some(name));
        }
        assert_eq!(find(&root, "shop"), None);
        assert_eq!(spelled(&root, "BANK"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_resources_folder_named_like_a_category_is_where_it_ends() {
        let above = temp("bracketed");
        let root = above.join("[server]");
        put(&above, "secret", "resource.toml");
        put(&root, "chat", "resource.toml");
        put(&root, "[jobs]/police", "resource.toml");
        is_root(&root);
        is_root(&root);
        for name in ["chat", "police"] {
            let dir = find(&root, name).unwrap();
            assert_eq!(root_of(&dir), Some(root.as_path()), "{name}");
            // Canonicalized (Windows puts a prefix before it) it is no other folder.
            let real = dir.canonicalize().unwrap();
            assert_eq!(
                root_of(&real).unwrap(),
                root.canonicalize().unwrap(),
                "{name}"
            );
        }
        assert_eq!(find(&root, "secret"), None);
        let _ = std::fs::remove_dir_all(&above);
    }

    #[test]
    fn of_two_with_one_name_the_nearest_the_top_is_used_and_it_is_said() {
        let root = temp("twice");
        put(&root, "[a]/[b]/police", "resource.toml");
        put(&root, "[z]/police", "resource.toml");
        put(&root, "[y]/Shop", "resource.toml");
        put(&root, "[z]/shop", "resource.toml");
        let s = scan(&root);
        assert_eq!(
            s.list.iter().find(|r| r.0 == "police").unwrap().1,
            root.join("[z]").join("police")
        );
        assert_eq!(find(&root, "police"), Some(root.join("[z]").join("police")));
        assert_eq!(s.list.len(), 2, "{:?}", s.list);
        assert_eq!(s.problems.len(), 2, "{:?}", s.problems);
        assert!(
            s.problems
                .iter()
                .any(|p| p.contains("[z]/police is used, [a]/[b]/police is not")),
            "{:?}",
            s.problems
        );
        // An empty folder of that name at the top is no resource and hides nothing.
        std::fs::create_dir_all(root.join("police")).unwrap();
        assert_eq!(find(&root, "police"), Some(root.join("[z]").join("police")));
        put(&root, "police", "resource.toml");
        assert_eq!(find(&root, "police"), Some(root.join("police")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
