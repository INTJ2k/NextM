//! Pictures one resource lends the parts of its map. A whole city's parts wear the same few pages:
//! kept in each part they were a copy a part, on this server's disk, in its cache and on every
//! player's line. So they are kept once, in the resource every player has, whose manifest names
//! them (`pictures = ["models/atlas/walls.png"]`); a part's model wears one as
//! `"@town/models/atlas/walls.png"`.
//!
//! Only what a manifest's `pictures` names can be worn from outside: nothing else of a resource
//! is reached by such a name, whatever is in its folder. A part starts only while the resource it
//! borrows of runs and lends what it wears, and wears plain grey when that one stops.
use super::*;
use sixm_script::model_picture as pic;

/// The most pictures one resource lends.
const MOST: usize = 256;

/// A picture a part wears of another resource, as kept in its sheet.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Borrowed {
    pub(super) owner: String,
    pub(super) path: String,
    /// Its SHA-256.
    pub(super) digest: String,
    len: u64,
    written: u64,
    /// Whether older games' files, which hold their pictures, have room for it.
    pub(super) inside: bool,
}

/// What a part's models wear of others, by the name they give it, each with its base64.
pub(super) type Worn = BTreeMap<String, (Borrowed, String)>;

fn good_path(p: &str) -> bool {
    p.starts_with("models/") && p.ends_with(".png") && sixm_script::nui::valid_path(p)
}

/// `@town/models/atlas/walls.png` as (town, models/atlas/walls.png); `None`: no such name.
pub(super) fn split(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix('@')?.split_once('/').filter(|(owner, path)| good_name(owner) && good_path(path))
}

fn stamp(at: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(at).ok()?;
    let written = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some((m.len(), u64::try_from(written).ok()?))
}

/// One picture `dir` lends: checked as a model's own is, once per picture while the server runs.
fn read(dir: &Path, path: &str) -> Result<(String, Vec<u8>), String> {
    static CHECKED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let png = bounded_file(dir, path, pic::MAX_PNG_BYTES, "picture exceeds 8 MiB")?;
    let digest = larp_net::update::sha256_hex(&png);
    if !CHECKED.lock().unwrap_or_else(|e| e.into_inner()).contains(&digest) {
        pic::picture(&png)?;
        let mut checked = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
        if checked.len() >= 16 * MOST {
            checked.clear();
        }
        checked.insert(digest.clone());
    }
    Ok((digest, png))
}

/// The SHA-256 of every picture `manifest`'s resource lends: an error when one can't be lent.
pub(super) fn lends(dir: &Path, manifest: &Manifest) -> Result<BTreeSet<String>, String> {
    if manifest.pictures.is_empty() {
        return Ok(BTreeSet::new());
    }
    if manifest.pictures.len() > MOST {
        return Err(format!("pictures: at most {MOST}"));
    }
    manifest.pictures.iter().map(|p| {
        if !good_path(p) {
            return Err(format!("pictures: expected models/<name>.png, got {p:?}"));
        }
        read(dir, p).map(|(digest, _)| digest).map_err(|e| format!("pictures: {p}: {e}"))
    }).collect()
}

/// The folder of `owner`, a resource of the same server as the one in `dir`, if it lends `path`.
fn lender(dir: &Path, owner: &str, path: &str) -> Result<PathBuf, String> {
    let at = super::folders::place(super::folders::root_of(dir).ok_or("no resources beside it")?, owner);
    let text = std::fs::read_to_string(at.join("resource.toml")).map_err(|_| format!("there is no resource `{owner}` with a resource.toml"))?;
    let m: Manifest = toml::from_str(&text).map_err(|_| format!("`{owner}`'s resource.toml can't be read"))?;
    if m.area {
        return Err(format!("`{owner}` is an area resource, which lends nothing"));
    }
    if !m.pictures.iter().any(|p| p == path) {
        return Err(format!("`{owner}` doesn't lend {path} (its resource.toml's `pictures`)"));
    }
    Ok(at)
}

/// The picture a model of the resource in `dir` names as `name`, of another resource.
pub(super) fn borrow(dir: &Path, name: &str) -> Result<(Borrowed, String), String> {
    let (owner, path) = split(name).ok_or("expected @<resource>/models/<name>.png")?;
    let at = lender(dir, owner, path)?;
    let (len, written) = stamp(&at.join(path)).ok_or("no such file")?;
    let (digest, png) = read(&at, path)?;
    Ok((Borrowed { owner: owner.into(), path: path.into(), digest, len, written, inside: true }, sixm_script::compact::to_base64(&png)))
}

/// Whether `b`, borrowed by the resource in `dir`, is lent still and not written since.
pub(super) fn same(dir: &Path, b: &Borrowed) -> bool {
    lender(dir, &b.owner, &b.path).is_ok_and(|at| stamp(&at.join(&b.path)) == Some((b.len, b.written)))
}

/// A part's files with the pictures it borrows in them, for games that read no compact files: as
/// many as fit in what those read per resource, each `inside`; a model whose picture isn't, is
/// without one (plain, never refused). `png`: a picture's base64 by its SHA-256.
pub(super) fn whole(part: &Bundle, models: &[String], worn: &mut [Borrowed], choose: bool, png: impl Fn(&str) -> Result<String, String>) -> Result<Bundle, String> {
    let mut files = part.files.clone();
    let mut size = part.size();
    for b in worn.iter_mut().filter(|b| choose || b.inside) {
        let (at, text) = (pic::shared_for(&b.digest), png(&b.digest)?);
        if files.contains_key(&at) {
            continue;
        }
        if choose {
            b.inside = size + at.len() + text.len() <= larp_net::proto::MAX_BUNDLE;
        }
        if b.inside {
            size += at.len() + text.len();
            files.insert(at, text);
        }
    }
    let out: BTreeSet<&str> = worn.iter().filter(|b| !b.inside).map(|b| b.digest.as_str()).collect();
    if !out.is_empty() {
        for m in models {
            let at = pic::sidecar_for(m);
            let named = files.get(&at).and_then(|t| serde_json::from_str::<pic::Sidecar>(t).ok()).and_then(|s| s.picture);
            if named.is_some_and(|d| out.contains(d.as_str())) {
                files.remove(&at);
                files.remove(&sixm_script::model_material::sidecar_for(m));
            }
        }
    }
    Ok(Bundle::new(&part.name, part.scripts.clone(), files))
}

/// What the running resources lend, by resource: a stopped one's pictures are handed out no more.
#[derive(Default)]
pub(super) struct Lending(Mutex<BTreeMap<String, BTreeSet<String>>>);

impl Lending {
    /// `owner` runs and lends these (none: it lends nothing, or stopped). Whether that changed.
    pub(super) fn set(&self, owner: &str, pictures: BTreeSet<String>) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let was = if pictures.is_empty() { all.remove(owner) } else { all.insert(owner.into(), pictures.clone()) };
        was.unwrap_or_default() != pictures
    }

    pub(super) fn has(&self, b: &Borrowed) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&b.owner).is_some_and(|p| p.contains(&b.digest))
    }

    /// Why `b` can't be worn now, if it can't.
    pub(super) fn refusal(&self, b: &Borrowed) -> Option<String> {
        if self.has(b) {
            return None;
        }
        let runs = self.0.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&b.owner);
        Some(if runs {
            format!("it wears {} of `{}`, which changed since that started: restart `{}`", b.path, b.owner, b.owner)
        } else {
            format!("it wears {} of `{}`, which isn't running", b.path, b.owner)
        })
    }
}

#[cfg(test)]
#[path = "lent_tests.rs"]
mod tests;
