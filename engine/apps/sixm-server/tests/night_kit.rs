//! The FasterMP Night look: each in-game page opens its stylesheet with the
//! same shared block and carries the same fonts. A resource page can only load
//! its own files, so every page has its own copies. These tests fail when the
//! copies differ, on whatever pages have them.

use std::fs;
use std::path::{Path, PathBuf};

const START: &str = "/* FasterMP Night:";
const END: &str = "/* ---- End of the shared block ---- */";
/// The files a Night page carries beside its stylesheet, the same on every page.
const SHARED: &[&str] = &["fonts.css", "OFL-BarlowCondensed.txt", "OFL-Inter.txt"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A path as the repository names it, for messages.
fn shown(path: &Path) -> String {
    path.strip_prefix(root()).unwrap_or(path).display().to_string().replace('\\', "/")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", shown(path)))
        .replace("\r\n", "\n")
}

/// A folder's entries, in order.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", shown(dir)))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    out.sort();
    out
}

/// Every page folder: each bundled resource's `ui/`, and the F9 console's.
fn folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = entries(&root().join("apps/sixm-server/resources"))
        .into_iter()
        .map(|p| p.join("ui"))
        .filter(|p| p.is_dir())
        .collect();
    out.push(root().join("mods/sixm/src/console_ui"));
    out
}

/// The stylesheets that open with the Night block, and the block of each.
fn night_pages() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for dir in folders() {
        for css in entries(&dir).into_iter().filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "css")) {
            let text = read(&css);
            if !text.starts_with(START) {
                assert!(!text.contains(START), "{}: the Night block must open the stylesheet", shown(&css));
                continue;
            }
            let end = text.find(END).unwrap_or_else(|| panic!("{}: the Night block has no end line", shown(&css)));
            out.push((css, text[..end + END.len()].to_owned()));
        }
    }
    out
}

#[test]
fn every_night_page_has_the_same_block() {
    let pages = night_pages();
    let Some((first, block)) = pages.first() else { return };
    for (css, other) in &pages[1..] {
        assert!(
            other == block,
            "{}: its Night block differs from the one in {}; copy the changed block to every page",
            shown(&css),
            shown(first)
        );
    }
}

#[test]
fn every_night_page_carries_the_same_fonts() {
    let mut first: Option<(PathBuf, Vec<String>)> = None;
    for (css, _) in night_pages() {
        let dir = css.parent().unwrap();
        let index = read(&dir.join("index.html"));
        assert!(index.contains("href=\"fonts.css\""), "{}: index.html must link fonts.css", shown(dir));
        let copies: Vec<String> = SHARED.iter().map(|name| read(&dir.join(name))).collect();
        match &first {
            None => first = Some((dir.to_owned(), copies)),
            Some((seen, theirs)) => {
                for (i, name) in SHARED.iter().enumerate() {
                    assert!(
                        copies[i] == theirs[i],
                        "{}: {name} differs from the one in {}",
                        shown(dir),
                        shown(seen)
                    );
                }
            }
        }
    }
}
