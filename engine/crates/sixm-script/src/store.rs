//! The resources' `store.json` files, written on a thread of their own: a
//! write on a busy disk (a game loading on the same PC) took longer than the
//! 500 ms a script's call may, which stopped the script half way. The server
//! and the game both keep them here ([`crate::Vm::store`]).
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mlua::{Lua, Value, Variadic};

use crate::{Json, Vm, to_json, to_lua};

/// How long until a write that failed is tried again.
const AGAIN: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Waiting {
    /// What each file is to hold, until it does. Only the newest counts.
    files: BTreeMap<PathBuf, Arc<Vec<u8>>>,
    /// Why the last write of a file failed, until a script is told.
    failed: BTreeMap<PathBuf, String>,
    /// [`end`] was called: the thread is to stop.
    end: bool,
}

/// The thread, until [`end`] takes it.
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

static WAITING: LazyLock<(Mutex<Waiting>, Condvar)> = LazyLock::new(|| {
    let thread = std::thread::Builder::new()
        .name("sixm-store".into())
        .spawn(writer)
        .expect("the stores' thread");
    *THREAD.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread);
    Default::default()
});

fn waiting() -> MutexGuard<'static, Waiting> {
    WAITING.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `file` holds, or will once written.
pub fn read(file: &Path) -> std::io::Result<Vec<u8>> {
    match waiting().files.get(file) {
        Some(text) => Ok(text.to_vec()),
        None => std::fs::read(file),
    }
}

/// Has `file` written soon. An error is the last write's: that one is tried
/// again, with this text.
pub fn write(file: &Path, text: Vec<u8>) -> Result<(), String> {
    let mut w = waiting();
    if w.end {
        return Err("not written: the stores' thread has ended".into());
    }
    w.files.insert(file.to_owned(), Arc::new(text));
    WAITING.1.notify_all();
    w.failed.remove(file).map_or(Ok(()), Err)
}

/// What waits to be written to `from` is written to `to` instead: the host
/// moved the folder it is in. The run that started there shares what it holds
/// with the next one, which starts where the folder is now.
pub fn moved(from: &Path, to: &Path) {
    if from != to {
        let mut stores = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if stores.get(to).is_none_or(|s| s.strong_count() == 0)
            && let Some(shared) = stores.remove(from)
        {
            stores.insert(to.to_owned(), shared);
        }
    }
    let mut w = waiting();
    if from != to
        && let Some(text) = w.files.remove(from)
    {
        w.failed.remove(from);
        w.files.insert(to.to_owned(), text);
        WAITING.1.notify_all();
    }
}

/// What waits to be written to `file` is given up: its folder is gone for good.
/// Whether something waited.
pub fn forget(file: &Path) -> bool {
    let mut w = waiting();
    w.failed.remove(file);
    let waited = w.files.remove(file).is_some();
    WAITING.1.notify_all();
    waited
}

/// Waits until everything is written, `most` at most: whether it is.
pub fn flush(most: Duration) -> bool {
    let until = Instant::now() + most;
    let mut w = waiting();
    while !w.files.is_empty() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        w = WAITING.1.wait_timeout(w, left).unwrap_or_else(PoisonError::into_inner).0;
    }
    true
}

/// Writes what waits, `most` at most, then ends the thread: in the game,
/// before the mod's code goes, since a thread left in it would wake in freed
/// code. Returns within `most` and the write under way, if any. Whether all
/// was written; what wasn't is not written later.
pub fn end(most: Duration) -> bool {
    let thread = THREAD.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(thread) = thread else { return true };
    let done = flush(most);
    waiting().end = true;
    WAITING.1.notify_all();
    let _ = thread.join();
    done
}

fn writer() {
    // A new value replaces the pending text without resetting the file's
    // retry delay. Other files can still be written while it waits.
    let mut retry_at = BTreeMap::<PathBuf, Instant>::new();
    loop {
        let files = {
            let mut w = waiting();
            loop {
                if w.end {
                    return;
                }
                let now = Instant::now();
                let mut files = Vec::new();
                for (file, text) in &w.files {
                    if retry_at.get(file).is_some_and(|when| *when > now) {
                        continue;
                    }
                    files.push((file.clone(), text.clone()));
                }
                if !files.is_empty() {
                    break files;
                }
                // One that [`moved`] or [`forget`] took away is not waited for.
                retry_at.retain(|file, _| w.files.contains_key(file));
                w = if let Some(when) = retry_at.values().min() {
                    WAITING
                        .1
                        .wait_timeout(w, when.saturating_duration_since(Instant::now()))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                } else {
                    WAITING.1.wait(w).unwrap_or_else(PoisonError::into_inner)
                };
            }
        };
        for (file, text) in files {
            if waiting().end {
                return;
            }
            // Whole or not at all.
            let new = file.with_extension("new");
            let done = std::fs::write(&new, &*text).and_then(|()| std::fs::rename(&new, &file));
            let mut w = waiting();
            match done {
                Ok(()) => {
                    retry_at.remove(&file);
                    w.failed.remove(&file);
                    // Newer text, set while this was written, goes next.
                    if w.files.get(&file).is_some_and(|now| Arc::ptr_eq(now, &text)) {
                        w.files.remove(&file);
                    }
                }
                Err(e) => {
                    retry_at.insert(file.clone(), Instant::now() + AGAIN);
                    w.failed.insert(file, e.to_string());
                }
            }
            WAITING.1.notify_all();
        }
    }
}

type Kept = Mutex<serde_json::Map<String, Json>>;

/// What each store in use holds. A resource that restarts has its new run
/// loaded before the old one stops: with a copy each, the new run's first write
/// would undo what the old one kept as it stopped.
static KEPT: Mutex<BTreeMap<PathBuf, Weak<Kept>>> = Mutex::new(BTreeMap::new());

/// What `file` holds now, shared with whoever else uses it.
fn kept(file: &Path) -> Result<Arc<Kept>, String> {
    let mut stores = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let all: serde_json::Map<String, Json> = match read(file) {
        // A file that can't be read is not written over.
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("store.json: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(format!("store.json: {e}")),
    };
    stores.retain(|_, s| s.strong_count() > 0);
    if let Some(shared) = stores.get(file).and_then(Weak::upgrade) {
        *shared.lock().unwrap_or_else(PoisonError::into_inner) = all;
        return Ok(shared);
    }
    let new = Arc::new(Mutex::new(all));
    stores.insert(file.to_owned(), Arc::downgrade(&new));
    Ok(new)
}

fn store_bytes(all: &serde_json::Map<String, Json>, most: usize) -> mlua::Result<Vec<u8>> {
    let text = serde_json::to_vec(all).map_err(|e| mlua::Error::runtime(e.to_string()))?;
    if text.len() > most {
        return Err(mlua::Error::runtime("the store is full"));
    }
    Ok(text)
}

impl Vm {
    /// What a resource keeps between runs: `store.get(key)` and
    /// `store.set(key, value)` (nil removes), in `file`, up to `most` bytes
    /// of JSON. The server's, in its folder (4 MiB), and the game's, beside
    /// its FiveM KVP (1 MiB); written on a thread of their own (here).
    pub fn store(&self, file: PathBuf, most: usize) -> Result<(), String> {
        let all = kept(&file)?;
        let read = all.clone();
        self.function("store", "get", move |lua, key: String| {
            match read
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&key)
            {
                Some(v) => to_lua(lua, v),
                None => Ok(Value::Nil),
            }
        })?;
        let set = move |lua: &Lua, (key, value): (String, Variadic<Value>)| {
            let value = to_json(lua, value)?
                .into_iter()
                .next()
                .unwrap_or(Json::Null);
            let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
            let before = if value.is_null() {
                all.remove(&key)
            } else {
                all.insert(key.clone(), value)
            };
            // A rejected edit must not appear in reads or in the next save.
            let text = store_bytes(&all, most).inspect_err(|_| {
                if let Some(old) = before {
                    all.insert(key, old);
                } else {
                    all.remove(&key);
                }
            })?;
            // An error here is from an earlier write. This one is already queued.
            write(&file, text).map_err(|e| mlua::Error::runtime(format!("store.json: {e}")))
        };
        self.function("store", "set", set)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Json, Limits, Vm};

    #[test]
    fn the_newest_text_is_read_at_once_and_written() {
        let dir = std::env::temp_dir().join(format!("sixm-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("store.json");
        for i in 0..200 {
            write(&file, format!("{i}").into_bytes()).unwrap();
            assert_eq!(read(&file).unwrap(), format!("{i}").into_bytes());
        }
        // Other tests' files share the thread: wait for ours.
        let until = Instant::now() + Duration::from_secs(20);
        while std::fs::read(&file).ok().as_deref() != Some(b"199") && Instant::now() < until {
            flush(Duration::from_millis(100));
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"199");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_write_is_told_and_tried_again() {
        let dir = std::env::temp_dir().join(format!("sixm-store-late-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("store.json");
        write(&file, b"1".to_vec()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(write(&file, b"2".to_vec()).is_err());
        std::fs::create_dir_all(&dir).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while std::fs::read(&file).is_err() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_waits_for_a_folder_that_moved_is_written_where_it_is_now() {
        let dir = std::env::temp_dir().join(format!("sixm-store-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new) = (
            dir.join("old").join("store.json"),
            dir.join("new").join("store.json"),
        );
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        write(&old, b"1".to_vec()).unwrap();
        // Tried where it was at least once.
        std::thread::sleep(Duration::from_millis(300));
        moved(&old, &new);
        assert!(waiting().files.keys().all(|f| *f != old));
        let until = Instant::now() + Duration::from_secs(20);
        while std::fs::read(&new).is_err() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read(&new).unwrap(), b"1");
        // Nothing waits: what is there stays.
        assert!(!forget(&old));
        moved(&old, &new);
        assert_eq!(read(&new).unwrap(), b"1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A restart loads the new run before the old one stops.
    #[test]
    fn a_new_run_keeps_what_the_old_one_stored_as_it_stopped() {
        let dir = std::env::temp_dir().join(format!("sixm-store-runs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("store.json");
        let run = || {
            let vm = Vm::new("runs", Limits::SERVER, |_| {}).unwrap();
            vm.store(file.clone(), 1 << 20).unwrap();
            vm
        };
        let old = run();
        old.eval("store.set('last', 1) return 1").unwrap();
        let new = run();
        old.eval("store.set('last', 2) return 1").unwrap();
        drop(old);
        assert_eq!(new.eval("return store.get('last')").unwrap(), json!(2));
        new.eval("store.set('other', 1) return 1").unwrap();
        assert_eq!(
            serde_json::from_slice::<Json>(&read(&file).unwrap()).unwrap(),
            json!({"last": 2, "other": 1})
        );
        flush(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same where the host moved the resource's folder before the restart.
    #[test]
    fn a_new_run_in_a_moved_folder_keeps_what_the_old_one_stored_as_it_stopped() {
        let dir = std::env::temp_dir().join(format!("sixm-store-went-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("old")).unwrap();
        let (was, now) = (
            dir.join("old").join("store.json"),
            dir.join("new").join("store.json"),
        );
        let run = |file: &Path| {
            let vm = Vm::new("went", Limits::SERVER, |_| {}).unwrap();
            vm.store(file.to_owned(), 1 << 20).unwrap();
            vm
        };
        let old = run(&was);
        old.eval("store.set('last', 1) return 1").unwrap();
        // Other tests' files share the thread: wait for ours.
        let until = Instant::now() + Duration::from_secs(20);
        while waiting().files.contains_key(&was) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::rename(dir.join("old"), dir.join("new")).unwrap();
        // As the server does: before the new run reads, and after the old one's last call.
        moved(&was, &now);
        let new = run(&now);
        old.eval("store.set('last', 2) return 1").unwrap();
        moved(&was, &now);
        drop(old);
        new.eval("store.set('other', 1) return 1").unwrap();
        assert_eq!(
            serde_json::from_slice::<Json>(&read(&now).unwrap()).unwrap(),
            json!({"last": 2, "other": 1})
        );
        let until = Instant::now() + Duration::from_secs(20);
        while waiting().files.contains_key(&now) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `store` as a player's game has it (1 MiB, beside the FiveM KVP): the
    /// server's, any JSON value, in the resource's own file from one run to the
    /// next, written on this thread.
    #[test]
    fn a_games_store_keeps_values_between_runs() {
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("sixm-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let scratch = Scratch(dir);
        let dir = &scratch.0;
        let file = dir.join("hud.store.json");
        let run = |name: &str, file: &std::path::Path| {
            let vm = Vm::new(name, Limits::CLIENT, |_| {}).unwrap();
            vm.store(file.to_owned(), 1 << 20).unwrap();
            vm.fivem_kvp(file.with_file_name(format!("{name}.json")))
                .unwrap();
            vm
        };
        let on_disk = || {
            assert!(flush(Duration::from_secs(10)));
            serde_json::from_slice::<Json>(&std::fs::read(&file).unwrap()).unwrap()
        };
        let vm = run("hud", &file);
        assert_eq!(
            vm.eval("return store.get('pos')").unwrap(),
            json!(null),
            "nothing kept yet"
        );
        vm.load(
            "t",
            "store.set('pos', {x = 0.5, y = 0.25}) store.set('on', false) store.set('n', 3)
            store.set('list', {'a', 'b'}) store.set('gone', 1) store.set('gone', nil)
            store.set('also', 1) store.set('also') __fivem.kvp_set('pos', 'kvp')",
        )
        .unwrap();
        let pos = json!({"x": 0.5, "y": 0.25});
        let all = "return {store.get('pos'), store.get('on'), store.get('n'), store.get('list'),
            store.get('gone') == nil, store.get('also') == nil, __fivem.kvp_get('pos')}";
        let kept = json!([pos, false, 3, ["a", "b"], true, true, "kvp"]);
        assert_eq!(vm.eval(all).unwrap(), kept);
        // Past the most: refused, and the store is as it was.
        let full = vm
            .load("t", "store.set('big', string.rep('x', 2000000))")
            .unwrap_err();
        assert!(full.contains("the store is full"), "{full}");
        let n = vm
            .load("t", "store.set('n', string.rep('x', 2000000))")
            .unwrap_err();
        assert!(n.contains("the store is full"), "{n}");
        let after = "return {store.get('big') == nil, store.get('n')}";
        assert_eq!(vm.eval(after).unwrap(), json!([true, 3]));
        // Not JSON: refused.
        for bad in [
            "store.set('f', print)",
            "local t = {} t.t = t store.set('t', t)",
        ] {
            assert!(vm.load("t", bad).is_err(), "{bad}");
        }
        assert_eq!(
            on_disk(),
            json!({"pos": pos, "on": false, "n": 3, "list": ["a", "b"]})
        );
        drop(vm);

        // The next run reads both files again, each apart.
        let again = run("hud", &file);
        assert_eq!(again.eval(all).unwrap(), kept, "kept for the next run");
        let other = run("radar", &dir.join("radar.store.json"));
        let theirs = other.eval("return store.get('pos')").unwrap();
        assert_eq!(theirs, json!(null), "another resource's file is its own");

        // A file that can't be read: no store, and the file is not written over.
        std::fs::write(&file, "{no").unwrap();
        let broken = Vm::new("hud", Limits::CLIENT, |_| {}).unwrap();
        assert!(
            broken
                .store(file.clone(), 1 << 20)
                .unwrap_err()
                .starts_with("store.json: ")
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{no");

        // A write that fails is told on a later set. The values stay, and are
        // written once it can be.
        // The writer makes no folders: until this one is made, no write.
        let missing = dir.join("not-yet");
        let late = missing.join("hud.store.json");
        let vm = run("hud", &late);
        let until = Instant::now() + Duration::from_secs(10);
        let told = loop {
            match vm.load("t", "n = (n or 0) + 1 store.set('pos', n)") {
                Err(e) => break e,
                Ok(()) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                Ok(()) => panic!("a failed write was never told"),
            }
        };
        assert!(told.contains("store.json: "), "{told}");
        let n = vm.eval("return n").unwrap();
        assert_eq!(
            vm.eval("return store.get('pos')").unwrap(),
            n,
            "kept all the same"
        );
        std::fs::create_dir(&missing).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while std::fs::read(&late).is_err() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(flush(Duration::from_secs(10)));
        let written = serde_json::from_slice::<Json>(&std::fs::read(&late).unwrap()).unwrap();
        assert_eq!(written, json!({"pos": n}));
    }
}
