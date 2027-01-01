//! A resource's own file store: `data.read`, `data.write`, `data.list`,
//! `data.remove`, `data.rename` and `data.exists`, under `<resource>/data/`.
//!
//! Paths are relative and `/`-separated, at most [`MAX_PARTS`] parts, each
//! `[A-Za-z0-9._-]{1,64}` and not `.` or `..` (nor a name Windows keeps for a
//! device, nor one ending in a dot, which Windows drops). Nothing outside the
//! folder is reached: a link inside it is refused. A file is at most
//! [`MAX_FILE`] bytes and the whole store at most [`MAX_TOTAL`].
//!
//! A write is whole or not at all: the text goes to a temporary file beside
//! the target, which then replaces it. The temporary file is always a new one
//! of our own: a name that is taken (a file, or a link put there) is passed
//! over, never opened or removed. It happens while the script waits, so the
//! script knows it succeeded.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use mlua::Value;
use sixm_script::Vm;

pub const MAX_PARTS: usize = 4;
pub const MAX_PART: usize = 64;
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
/// The most files and folders the store holds: each write walks them all.
pub const MAX_ENTRIES: u64 = 10_000;

/// Names Windows keeps for devices, with any extension.
const DEVICES: &[&str] = &["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];

/// A temporary file's names start with this; no valid name does.
const TEMP: &str = "~tmp-";
/// Names tried for a temporary file before a write gives up (one left over
/// by an earlier server with the same process id can take a name).
const TEMP_TRIES: u64 = 16;

/// Whether `part` may be a file's or folder's name.
pub fn valid_part(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").to_ascii_lowercase();
    (1..=MAX_PART).contains(&part.len())
        && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && part != "."
        && part != ".."
        && !part.ends_with('.')
        && !DEVICES.contains(&stem.as_str())
}

/// `path`'s parts, checked; "" is the root (no parts).
pub fn parts(path: &str) -> Result<Vec<&str>, String> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > MAX_PARTS || !parts.iter().all(|p| valid_part(p)) {
        return Err(format!("`{path}` is not a data path (up to {MAX_PARTS} parts of A-Z a-z 0-9 . _ -, at most {MAX_PART} each, `/` between)"));
    }
    Ok(parts)
}

/// One entry of `data.list`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    /// Unix milliseconds.
    pub modified: u64,
    pub dir: bool,
}

/// A resource's store, at `root`.
pub struct Store {
    root: PathBuf,
    /// The most the store may hold ([`MAX_TOTAL`]).
    total: u64,
    /// The most files and folders it may hold ([`MAX_ENTRIES`]).
    entries: u64,
}

fn io(path: &str, e: std::io::Error) -> String {
    format!("data `{path}`: {e}")
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    // Junctions count too (std reports Windows name surrogates as links).
    meta.file_type().is_symlink()
}

impl Store {
    pub fn new(root: PathBuf) -> Store {
        Store { root, total: MAX_TOTAL, entries: MAX_ENTRIES }
    }

    /// The file or folder at `path` ("" only where `root_ok`), refusing any
    /// link on the way (the root itself may be one).
    fn resolve(&self, path: &str, root_ok: bool) -> Result<PathBuf, String> {
        let parts = parts(path)?;
        if parts.is_empty() && !root_ok {
            return Err("give a path".into());
        }
        let mut at = self.root.clone();
        for p in parts {
            at.push(p);
            match std::fs::symlink_metadata(&at) {
                Ok(meta) if is_link(&meta) => return Err(format!("data `{path}`: a link is not followed")),
                Ok(_) => {}
                // What is not there yet has no links further on.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(path, e)),
            }
        }
        Ok(at)
    }

    /// Makes `dir` and the folders up to it (all inside the root, none a link).
    fn make_dirs(&self, path: &str, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| io(path, e))?;
        // Made in the meantime by someone else: checked again.
        let mut at = dir.to_path_buf();
        while at.starts_with(&self.root) && at != self.root {
            let meta = std::fs::symlink_metadata(&at).map_err(|e| io(path, e))?;
            if is_link(&meta) || !meta.is_dir() {
                return Err(format!("data `{path}`: a folder on the way is not one"));
            }
            at.pop();
        }
        Ok(())
    }

    /// `data.read(path)`: the file's text, `None` if there is none.
    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let file = self.resolve(path, false)?;
        let meta = match std::fs::metadata(&file) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(path, e)),
        };
        if !meta.is_file() {
            return Ok(None);
        }
        if meta.len() > MAX_FILE {
            return Err(format!("data `{path}`: over {MAX_FILE} bytes"));
        }
        match std::fs::read(&file) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(path, e)),
        }
    }

    /// How many bytes (temporary files aside) and entries the store holds;
    /// an error once it holds more entries than it may (the walk stops there).
    fn used(&self, path: &str) -> Result<(u64, u64), String> {
        fn walk(dir: &Path, bytes: &mut u64, count: &mut u64, cap: u64) -> bool {
            let Ok(entries) = std::fs::read_dir(dir) else { return true };
            for e in entries.flatten() {
                *count += 1;
                if *count > cap {
                    return false;
                }
                match e.metadata() {
                    Ok(m) if m.is_dir() && !is_link(&m) => {
                        if !walk(&e.path(), bytes, count, cap) {
                            return false;
                        }
                    }
                    Ok(m) if m.is_file() => *bytes += m.len(),
                    _ => {}
                }
            }
            true
        }
        let (mut bytes, mut count) = (0, 0);
        if !walk(&self.root, &mut bytes, &mut count, self.entries) {
            return Err(self.too_many(path));
        }
        Ok((bytes, count))
    }

    fn too_many(&self, path: &str) -> String {
        format!("data `{path}`: the store is full ({} files and folders)", self.entries)
    }

    /// How many files and folders making `at` adds: it and the folders up
    /// to it that are not there yet.
    fn missing(&self, at: &Path) -> u64 {
        let mut at = at.to_path_buf();
        let mut n = 0;
        while at.starts_with(&self.root) && at != self.root && std::fs::symlink_metadata(&at).is_err() {
            n += 1;
            at.pop();
        }
        n
    }

    /// Whether `path` may get `new` more entries.
    fn room_for(&self, path: &str, new: u64) -> Result<(), String> {
        if new == 0 {
            return Ok(());
        }
        let (_, count) = self.used(path)?;
        if count + new > self.entries {
            return Err(self.too_many(path));
        }
        Ok(())
    }

    /// `data.write(path, text)`: replaces the file whole, or not at all.
    pub fn write(&self, path: &str, text: &[u8]) -> Result<(), String> {
        let file = self.resolve(path, false)?;
        let len = text.len() as u64;
        if len > MAX_FILE {
            return Err(format!("data `{path}`: {len} bytes is over the {MAX_FILE} a file may have"));
        }
        let old = match std::fs::symlink_metadata(&file) {
            Ok(m) if m.is_dir() => return Err(format!("data `{path}` is a folder")),
            Ok(m) => m.len(),
            Err(_) => 0,
        };
        let (used, count) = self.used(path)?;
        if count + self.missing(&file) > self.entries {
            return Err(self.too_many(path));
        }
        if used.saturating_sub(old) + len > self.total {
            return Err(format!("data `{path}`: the store is full ({} bytes)", self.total));
        }
        let dir = file.parent().ok_or("no folder")?.to_path_buf();
        self.make_dirs(path, &dir)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let (temp, mut f) = new_temp(&dir, name, &NEXT).map_err(|e| io(path, e))?;
        let written = (|| -> std::io::Result<()> {
            use std::io::Write;
            f.write_all(text)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&temp, &file)
        })();
        if let Err(e) = written {
            // Ours: made new above.
            let _ = std::fs::remove_file(&temp);
            return Err(io(path, e));
        }
        Ok(())
    }

    /// `data.list(dir)`: what is in a folder ("" the root), by name; none
    /// for a folder that isn't there. Links and temporary files are left out.
    pub fn list(&self, path: &str) -> Result<Vec<Entry>, String> {
        let dir = self.resolve(path, true)?;
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(Vec::new()),
            Err(e) => {
                // A file named as a folder lists nothing.
                if dir.is_file() {
                    return Ok(Vec::new());
                }
                return Err(io(path, e));
            }
        };
        let mut out = Vec::new();
        for e in entries.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_owned) else { continue };
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { continue };
            if !valid_part(&name) || is_link(&meta) {
                continue;
            }
            let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            out.push(Entry { name, size: if meta.is_dir() { 0 } else { meta.len() }, modified, dir: meta.is_dir() });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// `data.remove(path)`: a file, or an empty folder; false if there is
    /// none, or the folder is not empty.
    pub fn remove(&self, path: &str) -> Result<bool, String> {
        let at = self.resolve(path, false)?;
        let Ok(meta) = std::fs::symlink_metadata(&at) else { return Ok(false) };
        let done = if meta.is_dir() { std::fs::remove_dir(&at) } else { std::fs::remove_file(&at) };
        Ok(done.is_ok())
    }

    /// `data.rename(from, to)`: replaces a file at `to`; false if `from` is
    /// not there or `to` is a folder.
    pub fn rename(&self, from: &str, to: &str) -> Result<bool, String> {
        let a = self.resolve(from, false)?;
        let b = self.resolve(to, false)?;
        let Ok(meta) = std::fs::symlink_metadata(&a) else { return Ok(false) };
        if a == b {
            return Ok(true);
        }
        if let Ok(target) = std::fs::symlink_metadata(&b) {
            // A folder is not replaced, nor one put over a file.
            if target.is_dir() || meta.is_dir() {
                return Ok(false);
            }
        }
        // A folder is not moved into itself.
        if meta.is_dir() && b.starts_with(&a) {
            return Ok(false);
        }
        // Nor so deep that what is in it can't be named any more.
        if meta.is_dir() && parts(to)?.len() + depth(&a) > MAX_PARTS {
            return Ok(false);
        }
        if let Some(dir) = b.parent() {
            self.room_for(to, self.missing(dir))?;
            self.make_dirs(to, dir)?;
        }
        Ok(std::fs::rename(&a, &b).is_ok())
    }

    /// `data.exists(path)`.
    pub fn exists(&self, path: &str) -> Result<bool, String> {
        let at = self.resolve(path, true)?;
        Ok(std::fs::symlink_metadata(at).is_ok())
    }
}

/// A new temporary file for `name` in `dir`, made by us (`create_new`): a
/// name that is taken, by a file or a link, is passed over and never opened.
/// `next` numbers the names.
fn new_temp(dir: &Path, name: &str, next: &AtomicU64) -> std::io::Result<(PathBuf, std::fs::File)> {
    let mut taken = None;
    for _ in 0..TEMP_TRIES {
        let temp = dir.join(format!("{TEMP}{}-{}-{name}", std::process::id(), next.fetch_add(1, Ordering::Relaxed)));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(f) => return Ok((temp, f)),
            // Windows says "access denied" for a folder there.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || std::fs::symlink_metadata(&temp).is_ok() => taken = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(taken.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))
}

/// How many levels of files and folders are under folder `dir` (0: empty).
fn depth(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match std::fs::symlink_metadata(e.path()) {
            Ok(m) if m.is_dir() && !is_link(&m) => 1 + depth(&e.path()),
            _ => 1,
        })
        .max()
        .unwrap_or(0)
}

/// The `data` functions of a resource's server VM, rooted at `data` in its folder, which `home`
/// says each time: the host may move it while the resource runs.
pub fn api(vm: &Vm, home: impl Fn() -> PathBuf + 'static) -> Result<(), String> {
    let home = std::rc::Rc::new(home);
    let store = move || Store::new(home().join("data"));
    let fail = mlua::Error::runtime;
    let s = store.clone();
    vm.function("data", "read", move |lua, path: String| match s().read(&path).map_err(fail)? {
        Some(bytes) => Ok(Value::String(lua.create_string(&bytes)?)),
        None => Ok(Value::Nil),
    })?;
    let s = store.clone();
    vm.function("data", "write", move |_, (path, text): (String, mlua::LuaString)| {
        let s = s();
        // Its folder was deleted: it is not made again for this.
        if !s.root.parent().is_some_and(Path::is_dir) {
            return Err(fail(format!("data `{path}`: the resource's folder is gone")));
        }
        s.write(&path, &text.as_bytes()).map_err(fail)?;
        Ok(true)
    })?;
    let s = store.clone();
    vm.function("data", "list", move |lua, dir: Option<String>| {
        let list = lua.create_table()?;
        for e in s().list(dir.as_deref().unwrap_or("")).map_err(fail)? {
            let t = lua.create_table()?;
            t.set("name", e.name)?;
            t.set("size", e.size)?;
            t.set("modified", e.modified)?;
            t.set("dir", e.dir)?;
            list.push(t)?;
        }
        Ok(list)
    })?;
    let s = store.clone();
    vm.function("data", "remove", move |_, path: String| s().remove(&path).map_err(fail))?;
    let s = store.clone();
    vm.function("data", "rename", move |_, (from, to): (String, String)| s().rename(&from, &to).map_err(fail))?;
    vm.function("data", "exists", move |_, path: String| store().exists(&path).map_err(fail))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sixm-data-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn paths_are_short_plain_and_relative() {
        for good in ["index.json", "maps/m-lq8x2k-4f9a.json", "backups/m-1/1765000000000.json", "a/b/c/d", "A_b-C.9", ".hidden"] {
            assert!(parts(good).is_ok(), "{good}");
        }
        assert_eq!(parts("").unwrap(), Vec::<&str>::new());
        let long = "x".repeat(65);
        for bad in [
            "/abs", "a//b", "a/", "../up", "a/../b", "./a", "a/./b", "a\\b", "C:", "c:/x", "a/b/c/d/e", "with space", "é", long.as_str(),
            "con", "CON.json", "nul.txt", "Com1", "lpt9.x", "trailing.", "a b", "a:b", "*", "?",
        ] {
            assert!(parts(bad).is_err(), "{bad:?}");
        }
        assert!(parts(&"x".repeat(64)).is_ok());
    }

    #[test]
    fn a_write_replaces_whole_and_reads_back() {
        let root = scratch("write");
        let s = Store::new(root.clone());
        assert_eq!(s.read("maps/a.json").unwrap(), None);
        assert!(!s.exists("maps").unwrap());
        s.write("maps/a.json", b"one").unwrap();
        s.write("maps/a.json", b"two, longer").unwrap();
        assert_eq!(s.read("maps/a.json").unwrap().as_deref(), Some(&b"two, longer"[..]));
        assert!(s.exists("maps").unwrap() && s.exists("maps/a.json").unwrap() && s.exists("").unwrap());
        // No temporary file is left behind.
        let names: Vec<String> = std::fs::read_dir(root.join("maps")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["a.json".to_owned()]);
        assert!(s.write("maps", b"x").is_err(), "a folder is not written over");
        assert!(s.write("", b"x").is_err());
        assert!(s.write("../escape.json", b"x").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn files_and_the_store_are_capped() {
        let root = scratch("quota");
        let s = Store { root: root.clone(), total: 1000, entries: MAX_ENTRIES };
        assert!(Store::new(root.clone()).write("big", &vec![0u8; MAX_FILE as usize + 1]).is_err());
        assert!(s.write("a/ok", &[0u8; 600]).is_ok());
        assert!(s.write("b", &[0u8; 401]).is_err(), "over the total");
        assert!(!s.exists("b").unwrap(), "nothing written");
        assert!(s.write("b", &[0u8; 400]).is_ok(), "up to the total");
        // Replacing a file counts only the difference.
        assert!(s.write("a/ok", &[1u8; 600]).is_ok());
        assert!(s.write("a/ok", &[1u8; 601]).is_err());
        assert!(s.remove("b").unwrap());
        assert!(s.write("a/ok", &[1u8; 1000]).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn list_remove_and_rename() {
        let root = scratch("list");
        let s = Store::new(root.clone());
        assert_eq!(s.list("").unwrap(), Vec::new(), "no folder yet: nothing");
        s.write("maps/b.json", b"bb").unwrap();
        s.write("maps/a.json", b"a").unwrap();
        s.write("index.json", b"{}").unwrap();
        std::fs::write(root.join("maps").join("~tmp-left-over"), b"x").unwrap();
        let top = s.list("").unwrap();
        assert_eq!(top.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(), vec![("index.json", false), ("maps", true)]);
        assert!(top[0].modified > 1_600_000_000_000, "unix ms");
        let maps = s.list("maps").unwrap();
        assert_eq!(maps.iter().map(|e| (e.name.as_str(), e.size)).collect::<Vec<_>>(), vec![("a.json", 1), ("b.json", 2)]);
        assert_eq!(s.list("index.json").unwrap(), Vec::new());
        assert_eq!(s.list("nothing").unwrap(), Vec::new());

        assert!(s.rename("maps/a.json", "maps/b.json").unwrap(), "replaces");
        assert_eq!(s.read("maps/b.json").unwrap().as_deref(), Some(&b"a"[..]));
        assert!(!s.exists("maps/a.json").unwrap());
        assert!(!s.rename("maps/a.json", "x.json").unwrap(), "nothing to move");
        assert!(s.rename("maps/b.json", "trash/b.json").unwrap(), "into a new folder");
        assert!(!s.rename("index.json", "trash").unwrap(), "not over a folder");

        assert!(!s.remove("trash").unwrap(), "not a folder with files");
        assert!(s.remove("trash/b.json").unwrap());
        assert!(s.remove("trash").unwrap());
        assert!(!s.remove("trash").unwrap(), "gone");
        assert!(s.remove("").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn files_and_folders_are_counted() {
        let root = scratch("entries");
        let s = Store { root: root.clone(), total: MAX_TOTAL, entries: 4 };
        s.write("a/b/one", b"").unwrap();
        s.write("a/two", b"").unwrap();
        assert!(s.write("a/three", b"").is_err(), "a, b, one, two: full");
        assert!(s.write("c/d", b"").is_err(), "two more is over too");
        assert!(!s.exists("c").unwrap(), "no folder left behind");
        s.write("a/two", b"replaced").unwrap();
        assert!(s.rename("a/two", "c/d").is_err(), "the new folder is over");
        assert!(s.remove("a/two").unwrap());
        s.write("a/three", b"").unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_is_not_moved_out_of_reach() {
        let root = scratch("depth");
        let s = Store::new(root.clone());
        s.write("x/y/z", b"1").unwrap();
        assert!(!s.rename("x", "p/q/x").unwrap(), "z would be a fifth part");
        assert!(s.exists("x/y/z").unwrap());
        assert!(s.rename("x", "p/x").unwrap(), "four parts still reach z");
        assert_eq!(s.read("p/x/y/z").unwrap().as_deref(), Some(&b"1"[..]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_temporary_file_is_always_a_new_one() {
        let dir = scratch("temp-new");
        std::fs::create_dir_all(&dir).unwrap();
        let pid = std::process::id();
        // The first two names are taken: a file someone left, and a folder.
        std::fs::write(dir.join(format!("{TEMP}{pid}-0-a.json")), b"theirs").unwrap();
        std::fs::create_dir(dir.join(format!("{TEMP}{pid}-1-a.json"))).unwrap();
        let next = AtomicU64::new(0);
        let (temp, f) = new_temp(&dir, "a.json", &next).unwrap();
        drop(f);
        assert_eq!(temp, dir.join(format!("{TEMP}{pid}-2-a.json")));
        assert_eq!(std::fs::read(dir.join(format!("{TEMP}{pid}-0-a.json"))).unwrap(), b"theirs", "never opened");
        // Every name taken: no file is made, and the write says why.
        let next = AtomicU64::new(0);
        for n in 0..TEMP_TRIES {
            let _ = std::fs::write(dir.join(format!("{TEMP}{pid}-{n}-b.json")), b"x");
        }
        assert_eq!(new_temp(&dir, "b.json", &next).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert!(!dir.join(format!("{TEMP}{pid}-{TEMP_TRIES}-b.json")).exists(), "no more tried");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A replacement the system refuses (the old file held open without
    /// letting it go) leaves the old text whole and no temporary file.
    #[cfg(windows)]
    #[test]
    fn a_failed_replacement_keeps_the_old_file_and_no_temporary() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = scratch("replace-fails");
        let s = Store::new(root.clone());
        s.write("maps/a.json", b"old").unwrap();
        // FILE_SHARE_READ alone: nobody may delete or replace it while it is open.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(root.join("maps").join("a.json")).unwrap();
        assert!(s.write("maps/a.json", b"new, longer").is_err());
        drop(held);
        assert_eq!(s.read("maps/a.json").unwrap().as_deref(), Some(&b"old"[..]));
        let names: Vec<String> = std::fs::read_dir(root.join("maps")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["a.json".to_owned()], "no temporary file left");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let root = scratch("link");
        let outside = scratch("link-outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
        let s = Store::new(root.clone());
        assert!(s.write("out/x.json", b"x").is_err());
        assert!(s.read("out/x.json").is_err());
        assert!(s.list("").unwrap().is_empty());
        assert!(!outside.join("x.json").exists());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn links_are_not_followed() {
        let root = scratch("link");
        let outside = scratch("link-outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        // A junction needs no rights a test may lack (a symbolic link does).
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(root.join("out"))
            .arg(&outside)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            let s = Store::new(root.clone());
            assert!(s.write("out/x.json", b"x").is_err());
            assert!(s.read("out/x.json").is_err());
            assert!(s.list("").unwrap().is_empty());
            assert!(!outside.join("x.json").exists());
            let _ = std::fs::remove_dir(root.join("out"));
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
