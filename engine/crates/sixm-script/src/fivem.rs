//! FiveM's resources, as sixm runs them: the manifest (`fxmanifest.lua`),
//! Lua 5.4's few words Luau does not have, and the functions and events a
//! FiveM script expects ([`Vm::enable_fivem`], `fivem/prelude.luau`), made
//! from sixm's own.
//!
//! A FiveM resource stays in the same sandbox as any other: it gets the
//! functions its host gives it and no more. What sixm has no answer for is
//! named when the resource starts ([`Vm::fivem_missing`]).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use mlua::{Function, LuaSerdeExt, Table, Value, Variadic};
use serde::{Deserialize, Serialize};

use crate::{Json, Limits, Vm, err, to_lua};

/// The bundle's file that says its scripts are FiveM's: an [`Info`] as JSON.
pub const INDEX: &str = ".sixm-fivem-v1";
/// What a resource may keep with `SetResourceKvp`.
const KVP_MOST: usize = 1024 * 1024;

const PRELUDE: &str = include_str!("fivem/prelude.luau");
/// Where the prelude's `run_file` is kept, out of the scripts' reach.
const RUN_FILE: &str = "sixm:fivem:run_file";

/// Whether `name` is one of the FiveM functions the layer gives FiveM
/// resources (a capitalised name the prelude makes, such as `GetPlayerPed`;
/// not its upper-case constants).
pub(crate) fn is_fivem_function(name: &str) -> bool {
    static NAMES: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| translate(PRELUDE).1.made.into_iter().filter(|n| n.starts_with(|c: char| c.is_ascii_uppercase()) && n.contains(|c: char| c.is_ascii_lowercase())).collect())
        .contains(name)
}

/// A word naming this start of a resource, different for every start in this
/// process and, with the time the process began, from other processes' too.
/// The layer puts it in what it asks of the other side, so an answer meant
/// for a resource's earlier start is not taken by the next one.
fn instance_word() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    static BORN: OnceLock<u64> = OnceLock::new();
    static STARTS: AtomicU64 = AtomicU64::new(0);
    let born = *BORN.get_or_init(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
    });
    format!("{born:x}.{}", STARTS.fetch_add(1, Ordering::Relaxed) + 1)
}
const MANIFEST: &str = include_str!("fivem/manifest.luau");

/// What a script may ask about its resource.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Info {
    /// The manifest's lines: a name (singular) and its values in order.
    pub meta: BTreeMap<String, Vec<String>>,
    /// The globals this side exports.
    pub exports: Vec<String>,
    /// The server's settings this side may read (`GetConvar`). A client's
    /// copy holds only the host's `[convars_players]`, never `[convars]`.
    #[serde(default)]
    pub convars: BTreeMap<String, String>,
}

/// A FiveM resource's manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub meta: BTreeMap<String, Vec<String>>,
}

impl Manifest {
    /// Runs the manifest's own code, which can do nothing but name things.
    pub fn read(source: &str) -> Result<Manifest, String> {
        let vm = Vm::new("fxmanifest", Limits { memory: 8 << 20, per_call: Duration::from_millis(200) }, |_| {})?;
        let lua = vm.lua();
        let (source, _) = translate(source);
        let lines: Vec<(String, String)> = vm.guarded(|| {
            let (env, out) = (lua.create_table()?, lua.create_table()?);
            crate::text(lua, MANIFEST).set_name("=manifest").call::<()>((env.clone(), lua.globals(), out.clone()))?;
            crate::text(lua, &source).set_name("@fxmanifest.lua").set_environment(env).exec()?;
            out.sequence_values::<Table>().map(|t| t.and_then(|t| Ok((t.raw_get(1)?, t.raw_get(2)?)))).collect()
        })?;
        let mut meta: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (k, v) in lines {
            meta.entry(k).or_default().push(v);
        }
        Ok(Manifest { meta })
    }

    /// The values under `name` (singular).
    pub fn list(&self, name: &str) -> &[String] {
        self.meta.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn one(&self, name: &str) -> Option<&str> {
        self.list(name).first().map(String::as_str)
    }

    /// The scripts of a side (`"client"` or `"server"`), the shared ones first.
    pub fn scripts(&self, side: &str) -> Vec<String> {
        self.list("shared_script").iter().chain(self.list(&format!("{side}_script"))).cloned().collect()
    }

    pub fn info(&self, side: &str) -> Info {
        let exports = if side == "server" {
            self.list("server_export")
        } else {
            self.list("export")
        };
        Info {
            meta: self.meta.clone(),
            exports: exports.to_vec(),
            convars: BTreeMap::new(),
        }
    }
}

/// Whether `path` (with `/`) is one `pattern` names: `*` is any part of a
/// name, `**` any folders.
pub fn matches(pattern: &str, path: &str) -> bool {
    fn part(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => part(&p[1..], s) || (!s.is_empty() && part(p, &s[1..])),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && part(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn parts(p: &[&str], s: &[&str]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(&"**"), _) => parts(&p[1..], s) || (!s.is_empty() && parts(p, &s[1..])),
            (Some(a), Some(b)) => part(a.as_bytes(), b.as_bytes()) && parts(&p[1..], &s[1..]),
            _ => false,
        }
    }
    // A name is short: no pattern here backtracks for long.
    let (p, s): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    pattern.len() <= 240 && pattern.matches('*').count() <= 8 && parts(&p, &s)
}

/// The game's hash of a name (`GetHashKey`), as scripts see it.
pub fn joaat(name: &str) -> i32 {
    let mut h = 0u32;
    for b in name.bytes() {
        h = h.wrapping_add(b.to_ascii_lowercase().into());
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15) as i32
}

/// The bundled list of people's models (`category|name|model`), names from
/// Kerosene's ped list (MIT, credited in the file).
const PEDS: &str = include_str!("../../../apps/sixm-server/resources/peds/peds.txt");

/// Each listed model by its name.
fn listed_peds() -> impl Iterator<Item = (&'static str, u64)> {
    PEDS.lines().filter(|l| !l.starts_with('#')).filter_map(|line| {
        let mut parts = line.split('|');
        let (_, name, model) = (parts.next()?, parts.next()?, parts.next()?);
        Some((name, u64::from_str_radix(model.trim(), 16).ok()?))
    })
}

/// A person's model as a script names it: up to 16 hex digits (`0x` allowed,
/// not 0), or a name from the bundled ped list, in any case.
pub fn ped_model(text: &str) -> Option<u64> {
    let digits = text.strip_prefix("0x").unwrap_or(text);
    if !digits.is_empty() && digits.len() <= 16 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return u64::from_str_radix(digits, 16).ok().filter(|m| *m != 0);
    }
    listed_peds().find(|(name, _)| name.eq_ignore_ascii_case(text)).map(|(_, m)| m)
}

/// The listed model whose name has FiveM's hash `hash` (`GetHashKey(name)`):
/// FiveM's 32-bit model numbers, for the names this game has.
pub fn ped_model_of_hash(hash: i32) -> Option<u64> {
    listed_peds().find(|(name, _)| joaat(name) == hash).map(|(_, m)| m)
}

/// The listed (or hex) person's model a script's value names: FiveM's
/// number for a listed name (`GetHashKey`), the name itself, or hex digits.
fn ped_model_named(v: &Value) -> Option<u64> {
    match v {
        Value::Integer(n) => i32::try_from(*n).ok().or_else(|| u32::try_from(*n).ok().map(|u| u as i32)).and_then(ped_model_of_hash),
        Value::Number(n) if n.fract() == 0. && (f64::from(i32::MIN)..=f64::from(u32::MAX)).contains(n) => {
            ped_model_of_hash(if *n < 0. { *n as i32 } else { *n as u32 as i32 })
        }
        Value::String(s) => ped_model(&s.to_string_lossy()),
        _ => None,
    }
}

/// The bundled list of cars (`category|name|model`), names from Kerosene's
/// vehicle list (MIT, credited in the file).
const CARS: &str = include_str!("../../../apps/sixm-server/resources/peds/vehicles.txt");
/// The part of a 64-bit model hash a script's number holds, as the game's
/// functions give a model.
const MODEL_BITS: u64 = (1 << 53) - 1;

/// The listed car a script's model number names, by its name: the model as
/// the game gives it (`GetEntityModel`: its low 53 bits), or FiveM's hash of
/// the name (`GetHashKey`). The first name listed for a model.
pub fn car_name(model: f64) -> Option<&'static str> {
    if !model.is_finite() || model.fract() != 0.0 {
        return None;
    }
    let cars = || {
        CARS.lines().filter(|l| !l.starts_with('#')).filter_map(|line| {
            let mut parts = line.split('|');
            let (_, name, model) = (parts.next()?, parts.next()?, parts.next()?);
            Some((name, u64::from_str_radix(model.trim(), 16).ok()?))
        })
    };
    if (0.0..=MODEL_BITS as f64).contains(&model) {
        let m = model as u64;
        if let Some((name, _)) = cars().find(|(_, h)| h & MODEL_BITS == m) {
            return Some(name);
        }
    }
    if (f64::from(i32::MIN)..=f64::from(u32::MAX)).contains(&model) {
        let hash = if model < 0.0 { model as i32 } else { model as u32 as i32 };
        return cars().find(|(name, _)| joaat(name) == hash).map(|(name, _)| name);
    }
    None
}

/// What a script calls by a plain name, and the plain names it makes.
#[derive(Default)]
pub(crate) struct Names {
    called: BTreeSet<String>,
    made: BTreeSet<String>,
}

/// CfxLua's source as Luau's: C's block comments go ([`uncommented`]),
/// `` `name` `` is the name's hash, `<const>` and `<close>` go too, and safe
/// navigation (`a?.b`, `a?[k]`, `a?:m()`) becomes
/// [`safe_helper`]'s `(__safe.set(a) and __safe.v.b)`: `a` is read once, and a
/// false or nil `a` is the value of the whole chain after it, as in CfxLua.
/// A chain that is a statement of its own (`a?:m()`) becomes
/// `if __safe.set(a) and __safe.v:m() then end`. The helper is named
/// `__safe`, or `__safe1`, `__safe2`... when the file spells that anywhere,
/// so it hides none of the file's own names. A `goto` becomes what
/// [`jumps`] finds for it, and Lua's bit operators and `local a, b in t` calls
/// ([`bits`]). Lines stay where they are, for errors.
pub(crate) fn translate(source: &str) -> (String, Names) {
    let source = &*uncommented(source);
    let source = &*jumps(source);
    let source = &*bits(source);
    let b = source.as_bytes();
    let mut helper = String::from("__safe");
    for n in 1.. {
        if !source.contains(&helper) {
            break;
        }
        helper = format!("__safe{n}");
    }
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut names = Names::default();
    let mut i = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    // The last word or mark before this one, blanks and comments aside.
    let mut last = String::new();
    // In `function a.b(c, d)`: 1 before the bracket, 2 within it.
    let mut heading = 0;
    // Where the expression at each bracket depth began in `out`, and whether
    // it begins a statement; the blocks open at each depth; the safe chains
    // still open (their depth, where their last link begins, and whether
    // they are statements); where the last token ended.
    let mut starts: Vec<(usize, bool)> = vec![(0, true)];
    let mut blocks: Vec<usize> = vec![0];
    let mut chains: Vec<(usize, usize, bool)> = Vec::new();
    let (mut tail, mut token, mut safe) = (0, false, false);
    // `?` before `.`, `[`, `:` or a call's arguments.
    let safe_at = |at: usize| {
        let mut rest = b[at + 1..].iter().copied().filter(|c| !c.is_ascii_whitespace());
        match rest.next() {
            Some(b'.') => rest.next() != Some(b'.'),
            Some(b':') => rest.next() != Some(b':'),
            next => matches!(next, Some(b'[' | b'(' | b'{' | b'"' | b'\'')),
        }
    };
    // Whether the token at `at` goes on with the expression before it.
    let goes_on = |at: usize, last: &str| {
        let next = b.get(at + 1).copied();
        matches!(last, "." | ":" | "?")
            || match b[at] {
                b'.' => next != Some(b'.'),
                b':' => next != Some(b':'),
                b'?' => safe_at(at),
                c => matches!(c, b'[' | b'(' | b'{' | b'"' | b'\''),
            }
    };
    // Whether `last` ends a value, so a bracket after it calls or indexes it.
    let value = |last: &str| {
        matches!(last, ")" | "]" | "}" | "\"" | "?")
            || last.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && !KEYWORDS.contains(&last)
    };
    // Whether an expression after `last` begins a statement: after a value,
    // or a word that ends one statement or opens a block. A `;` is one
    // inside a block, not between a table's fields.
    let statement = |last: &str, depth: usize, blocks: &[usize]| match last {
        "" | "do" | "then" | "else" | "end" | "repeat" | "break" | "nil" | "true" | "false" | "..." => true,
        ";" => depth == 0 || blocks[depth] > 0,
        _ => value(last) || last.starts_with(|c: char| c.is_ascii_digit()),
    };
    while i < b.len() {
        let c = b[i];
        let from = i;
        if token {
            tail = out.len();
        }
        token = !c.is_ascii_whitespace() && !(c == b'-' && b.get(i + 1) == Some(&b'-'));
        // A safe chain ends before the first token that doesn't go on with it.
        if token
            && chains.last().is_some_and(|&(d, ..)| d == starts.len() - 1)
            && !goes_on(i, &last)
        {
            let (.., alone) = chains.pop().unwrap();
            out.splice(
                tail..tail,
                if alone { &b" then end"[..] } else { b")" }.iter().copied(),
            );
        }
        if c == b'-' && b.get(i + 1) == Some(&b'-') {
            i = comment_end(b, i);
            out.extend_from_slice(&b[from..i]);
            continue;
        }
        if c.is_ascii_whitespace() {
            out.push(c);
            i += 1;
            continue;
        }
        if c == b'"' || c == b'\'' || c == b'`' {
            let closed;
            (i, closed) = quoted_end(b, i);
            let inner = &b[from + 1..(i - 1).max(from + 1)];
            // A hash is a plain name: anything else is left to Luau.
            if c == b'`' && closed && !inner.iter().any(|c| matches!(c, b'{' | b'\n' | b'\\')) {
                out.extend_from_slice(format!("({})", joaat(&String::from_utf8_lossy(inner))).as_bytes());
            } else {
                out.extend_from_slice(&b[from..i]);
            }
            last = "\"".into();
            continue;
        }
        if c == b'[' && let Some(n) = long(b, i) {
            i = long_end(b, i + 2 + n, n);
            out.extend_from_slice(&b[from..i]);
            last = "\"".into();
            continue;
        }
        if c == b'<' && !last.is_empty() && let Some(w) = [&b"<const>"[..], b"<close>"].iter().find(|w| b[i..].starts_with(w)) {
            i += w.len();
            continue;
        }
        if c == b'?' && safe_at(i) {
            let depth = starts.len() - 1;
            let link = match chains.last() {
                Some(&(d, link, _)) if d == depth => link,
                _ => {
                    let (at, alone) = starts[depth];
                    let open: &[u8] = if alone { b"if " } else { b"(" };
                    out.splice(at..at, open.iter().copied());
                    chains.push((depth, at + open.len(), alone));
                    at + open.len()
                }
            };
            out.splice(link..link, format!("{helper}.set(").bytes());
            out.extend_from_slice(b") and ");
            chains.last_mut().unwrap().1 = out.len();
            out.extend_from_slice(format!("{helper}.v").as_bytes());
            safe = true;
            last = "?".into();
            i += 1;
            continue;
        }
        if word(c) {
            let depth = starts.len() - 1;
            if last != "." && last != ":" {
                starts[depth] = (out.len(), statement(&last, depth, &blocks));
            }
            while i < b.len() && word(b[i]) {
                i += 1;
            }
            let w = String::from_utf8_lossy(&b[from..i]).into_owned();
            let next = b[i..].iter().copied().find(|c| !c.is_ascii_whitespace());
            let after = |n: usize| b[i..].iter().copied().filter(|c| !c.is_ascii_whitespace()).nth(n);
            let free = last != "." && last != ":" && !c.is_ascii_digit();
            if w == "function" {
                heading = 1;
            }
            if last != "." && last != ":" {
                match w.as_str() {
                    "function" | "if" | "do" | "repeat" => blocks[depth] += 1,
                    "end" | "until" => blocks[depth] = blocks[depth].saturating_sub(1),
                    _ => {}
                }
            }
            if free && (heading == 2 || matches!(last.as_str(), "function" | "local" | "for" | ",") || (next == Some(b'=') && after(1) != Some(b'='))) {
                names.made.insert(w.clone());
            } else if free && matches!(next, Some(b'(' | b'"' | b'\'')) {
                names.called.insert(w.clone());
            }
            out.extend_from_slice(&b[from..i]);
            last = w;
            continue;
        }
        if c == b'(' && !value(&last) {
            let depth = starts.len() - 1;
            starts[depth] = (out.len(), statement(&last, depth, &blocks));
        }
        out.push(c);
        match c {
            b'(' | b'[' | b'{' => {
                starts.push((out.len(), false));
                blocks.push(0);
            }
            b')' | b']' | b'}' if starts.len() > 1 => {
                starts.pop();
                blocks.pop();
            }
            _ => {}
        }
        heading = match (heading, c) {
            (1, b'(') => 2,
            (1, b'.' | b':') | (2, b',' | b'.') => heading,
            _ => 0,
        };
        // `..` and `...` are no field: what follows a vararg starts afresh.
        last = match (c, last.as_str()) {
            (b'.', ".") => "..".into(),
            (b'.', "..") => "...".into(),
            _ => (c as char).to_string(),
        };
        i += 1;
    }
    if token {
        tail = out.len();
    }
    for (.., alone) in chains.drain(..) {
        out.splice(
            tail..tail,
            if alone { &b" then end"[..] } else { b")" }.iter().copied(),
        );
    }
    if safe {
        out.splice(0..0, safe_helper(&helper).bytes());
    }
    // What goes between whole characters is ASCII: this holds.
    (String::from_utf8_lossy(&out).into_owned(), names)
}

/// `source` without the `goto`s that Luau, which has none and no labels, says
/// in another way: to a label at the end of the loop it stands in it is
/// `do continue end`, to one at the end of its function or of the file
/// `do return end`. To any other label further down it is `do break end`, out
/// of a `repeat ... until true` around what it passes over; no code after the
/// label misses a `local` of that, as Lua refuses a `goto` into the scope of
/// one. A label that is only jumped to from further down starts a
/// `repeat ... until not` its own flag, to the end of its block: a jump back
/// sets the flag and goes on with `continue`. A jump out of `for` and `while`
/// loops sets the label's flag and leaves each with `break`; after the
/// outermost of them the flag says the same `continue` or `break` again.
/// Those labels go. A jump out of a `repeat`, and one back up or past a
/// `break` or another `goto` out of the same lines, stays for Luau to refuse,
/// at its line.
fn jumps(source: &str) -> Cow<'_, str> {
    if !source.contains("::") {
        return Cow::Borrowed(source);
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        /// The file is one too: a jump leaves neither.
        Function,
        Loop,
        /// A `for` or `while` before its `do`.
        Head,
        Other,
    }
    struct Label<'a> {
        name: &'a str,
        parts: [Range<usize>; 3],
        /// Nothing after it in its block so far.
        ends: bool,
        /// It is the end of a `repeat` its jumps leave.
        shuts: bool,
        /// It is the start of a `repeat` its jumps go back to.
        back: bool,
        /// A jump to it has no other word.
        stays: bool,
        /// What its jumps set, once one needs it, and where it is made.
        flag: Option<(String, usize)>,
    }
    struct Jump<'a> {
        name: &'a str,
        parts: [Range<usize>; 2],
        /// Where its statement in the block being looked at begins.
        from: usize,
        /// It can't leave as it is: it is out of a `repeat`, or would leave
        /// one put around other lines.
        inner: bool,
        /// Just after the `end` of each loop it leaves, the innermost first.
        crossed: Vec<usize>,
    }
    struct Block<'a> {
        kind: Kind,
        /// Where its own statement begins.
        from: usize,
        labels: Vec<Label<'a>>,
        jumps: Vec<Jump<'a>>,
        /// Its `break`s out of a loop around it.
        breaks: Vec<usize>,
    }
    fn open<'a>(kind: Kind, from: usize) -> Block<'a> {
        Block {
            kind,
            from,
            labels: Vec::new(),
            jumps: Vec::new(),
            breaks: Vec::new(),
        }
    }
    /// The block on top ends at `shut`, an `until` if `until`.
    fn close(
        blocks: &mut Vec<Block>,
        edits: &mut Vec<(Range<usize>, String)>,
        shut: Range<usize>,
        until: bool,
        flags: &mut usize,
    ) {
        let Some(mut block) = blocks.pop() else { return };
        let mut flag = |at: usize| {
            *flags += 1;
            (format!("__goto{flags}"), at)
        };
        for i in 0..block.labels.len() {
            let label = &block.labels[i];
            let (name, at) = (label.name, label.parts[0].start);
            if label.ends && matches!(block.kind, Kind::Loop | Kind::Function) {
                continue;
            }
            let to_it = block.jumps.iter().filter(|j| j.name == name);
            let Some(from) = to_it.clone().map(|j| j.from).min() else {
                continue;
            };
            if from > at {
                // What repeats is all there is after it in its block, so
                // nothing in there may leave another way.
                let past = at..shut.start;
                if !until
                    && to_it.clone().all(|j| !j.inner)
                    && !block.breaks.iter().any(|b| past.contains(b))
                    && !block.jumps.iter().any(|j| j.name != name && past.contains(&j.from))
                    && !block.labels.iter().any(|l| l.name != name && past.contains(&l.parts[0].start))
                {
                    block.labels[i].back = true;
                    block.labels[i].flag = Some(flag(at));
                }
                continue;
            }
            let past = from..at;
            if to_it.clone().any(|j| j.inner || j.from > at)
                || block.breaks.iter().any(|b| past.contains(b))
            {
                continue;
            }
            // Any other jump in there has to leave the `repeat` as well,
            // unless its label is in there too.
            for jump in &mut block.jumps {
                if jump.name != name && past.contains(&jump.from) {
                    let mut labels = block.labels.iter().filter(|l| l.name == jump.name);
                    jump.inner |= !labels.any(|l| past.contains(&l.parts[0].start));
                }
            }
            edits.push((from..from, "repeat ".into()));
            block.labels[i].shuts = true;
        }
        for mut jump in block.jumps {
            let Some(label) = block.labels.iter_mut().find(|l| l.name == jump.name) else {
                if let Some(outer) = blocks.last_mut().filter(|_| block.kind != Kind::Function) {
                    if block.kind == Kind::Loop {
                        if until {
                            jump.inner = true;
                        } else {
                            jump.crossed.push(shut.end);
                        }
                    }
                    jump.from = block.from;
                    outer.jumps.push(jump);
                }
                continue;
            };
            let then = match block.kind {
                Kind::Function if label.ends => "return",
                _ if label.shuts => "break",
                Kind::Loop if label.ends && !jump.inner => "continue",
                _ if label.back => "continue",
                _ => {
                    label.stays = true;
                    continue;
                }
            };
            let [word, name] = jump.parts;
            edits.push((name, String::new()));
            if then == "return" || (jump.crossed.is_empty() && !label.back) {
                edits.push((word, format!("do {then} end")));
                continue;
            }
            let (set, made) = label.flag.get_or_insert_with(|| flag(jump.from));
            *made = (*made).min(jump.from);
            let leave = if jump.crossed.is_empty() { then } else { "break" };
            edits.push((word, format!("do {set} = true {leave} end")));
            if let Some((last, inner)) = jump.crossed.split_last() {
                for &after in inner {
                    edits.push((after..after, format!(" if {set} then break end")));
                }
                edits.push((*last..*last, format!(" if {set} then {then} end")));
            }
        }
        for label in block.labels {
            let [first, name, last] = label.parts;
            let instead = match label.flag {
                Some((set, _)) if label.back => {
                    edits.push((shut.start..shut.start, format!(" until not {set} ")));
                    format!("local {set} repeat {set} = false ")
                }
                Some((set, at)) => {
                    edits.push((at..at, format!("local {set} = false ")));
                    if label.shuts { " until true ".into() } else { String::new() }
                }
                None if label.shuts => " until true ".into(),
                None if label.ends && !label.stays => String::new(),
                None => continue,
            };
            if label.stays {
                continue;
            }
            edits.extend([(first, instead), (name, String::new()), (last, String::new())]);
        }
        if let Some(outer) = blocks.last_mut().filter(|_| block.kind == Kind::Other) {
            outer.breaks.append(&mut block.breaks);
        }
    }
    let b = source.as_bytes();
    let mut blocks = vec![open(Kind::Function, 0)];
    let mut edits = Vec::new();
    let mut flags = 0;
    let mut at = 0;
    let mut last: &[u8] = b"";
    loop {
        let here = token(b, at);
        if here.is_empty() {
            break;
        }
        at = here.end;
        let text = &b[here.clone()];
        let field = matches!(std::mem::replace(&mut last, text), b"." | b":");
        let next = token(b, at);
        let name = source.get(next.clone()).unwrap_or_default();
        let named = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        let top = blocks.len() - 1;
        match text {
            b"::" if named => {
                let shut = token(b, next.end);
                if &b[shut.clone()] == b"::" {
                    at = shut.end;
                    blocks[top].labels.push(Label {
                        name,
                        parts: [here, next, shut],
                        ends: true,
                        shuts: false,
                        back: false,
                        stays: false,
                        flag: None,
                    });
                    continue;
                }
            }
            b";" => continue,
            b"end" | b"until" | b"else" | b"elseif" if !field => {
                let from = blocks[top].from;
                if top > 0 {
                    close(&mut blocks, &mut edits, here.clone(), text == b"until", &mut flags);
                }
                if text.starts_with(b"else") {
                    blocks.push(open(Kind::Other, from));
                }
                continue;
            }
            _ => {}
        }
        blocks[top].labels.iter_mut().for_each(|l| l.ends = false);
        if field {
            continue;
        }
        match text {
            b"for" | b"while" => blocks.push(open(Kind::Head, here.start)),
            b"do" if blocks[top].kind == Kind::Head => blocks[top].kind = Kind::Loop,
            b"repeat" => blocks.push(open(Kind::Loop, here.start)),
            b"function" => blocks.push(open(Kind::Function, here.start)),
            b"do" | b"if" => blocks.push(open(Kind::Other, here.start)),
            b"break" => blocks[top].breaks.push(here.start),
            b"goto" if named => {
                at = next.end;
                blocks[top].jumps.push(Jump {
                    name,
                    from: here.start,
                    parts: [here, next],
                    inner: false,
                    crossed: Vec::new(),
                });
            }
            _ => {}
        }
    }
    while !blocks.is_empty() {
        close(&mut blocks, &mut edits, b.len()..b.len(), false, &mut flags);
    }
    edits.sort_by_key(|(part, _)| part.start);
    let edits = edits.iter().map(|(part, instead)| (part.clone(), instead.as_str())).collect();
    Cow::Owned(edited(source, edits))
}

/// `source` with each part of `edits`, which are in order, put another way.
fn edited(source: &str, edits: Vec<(Range<usize>, &str)>) -> String {
    let mut out = String::with_capacity(source.len());
    let mut from = 0;
    for (part, instead) in edits {
        out.push_str(&source[from..part.start]);
        out.push_str(instead);
        from = part.end;
    }
    out.push_str(&source[from..]);
    out
}

/// `source` with Lua's bit operators, which Luau can't read, as calls of the
/// layer's own functions: `a & b | 1` is `__bor(__band(a , b) , 1)`. What each
/// takes in follows Lua's precedence. CfxLua's `local a, b in t` becomes a call
/// too, one that gives `t.a, t.b`: `t` is read once, before the new names are
/// there. Lines stay where they are.
fn bits(source: &str) -> Cow<'_, str> {
    let b = source.as_bytes();
    let mut tokens: Vec<(Range<usize>, &str)> = Vec::new();
    loop {
        let here = token(b, tokens.last().map_or(0, |t| t.0.end));
        if here.is_empty() {
            break;
        }
        tokens.push((here.clone(), &source[here]));
    }
    let text = |i: usize| tokens.get(i).map_or("", |t| t.1);
    // Each `local a, b in t`: from its first name to its `in`.
    let fields: Vec<Range<usize>> = (0..tokens.len())
        .filter(|&i| text(i) == "local")
        .filter_map(|i| {
            let past = (i + 2..).step_by(2).find(|&at| text(at) != ",")?;
            (text(past) == "in").then_some(i + 1..past)
        })
        .collect();
    let operator = |t: &(Range<usize>, &str)| matches!(t.1, "&" | "|" | "~" | "<<" | ">>");
    if fields.is_empty() && !tokens.iter().any(operator) {
        return Cow::Borrowed(source);
    }
    // For the token a bracket or a block begins or ends with, the other one.
    let mut mate = vec![None; tokens.len()];
    let mut open = Vec::new();
    for (i, (_, text)) in tokens.iter().enumerate() {
        match *text {
            "(" | "[" | "{" | "function" | "if" | "do" | "repeat" => open.push(i),
            ")" | "]" | "}" | "end" | "until" => {
                if let Some(from) = open.pop() {
                    (mate[from], mate[i]) = (Some(i), Some(from));
                }
            }
            _ => {}
        }
    }
    let quoted = |i: usize| text(i).starts_with(['"', '\'', '`']) || text(i).starts_with("[[") || text(i).starts_with("[=");
    // Whether a value ends with token `i`: an operator after it has two sides.
    let value = |i: usize| match text(i) {
        ")" | "]" | "}" | "end" | "nil" | "true" | "false" | "..." => true,
        t => quoted(i) || t.bytes().next().is_some_and(word) && !KEYWORDS.contains(&t),
    };
    let unary = |i: usize| match text(i) {
        "not" | "#" => true,
        "-" | "~" => i == 0 || !value(i - 1),
        _ => false,
    };
    const UNARY: u8 = 12;
    // How tight the operator at token `i` binds, from Lua's manual; 0 if it is none.
    let binds = |i: usize| match text(i) {
        _ if unary(i) => UNARY,
        "or" => 1,
        "and" => 2,
        "<" | ">" | "<=" | ">=" | "~=" | "==" => 3,
        "|" => 4,
        "~" => 5,
        "&" => 6,
        "<<" | ">>" => 7,
        ".." => 9,
        "+" | "-" => 10,
        "*" | "/" | "//" | "%" => 11,
        "^" => 14,
        _ => 0,
    };
    // The first token of what stands left of the operator at token `i`.
    let left = |i: usize| -> Option<usize> {
        let mut first = i;
        while first > 0 {
            let before = first - 1;
            first = match text(before) {
                ")" | "]" | "}" | "end" => mate[before]?,
                // `a: number | string` is one of Luau's types, not a value.
                ":" if !matches!(text(first + 1), "(" | "{") && !quoted(first + 1) => return None,
                "." | ":" | "?" => before,
                _ if value(before) || binds(before) >= binds(i) => before,
                _ => break,
            };
        }
        value(i.checked_sub(1)?).then_some(first)
    };
    // Past the last token of the value that begins at token `i`, with the
    // operators after it that bind tighter than `than`.
    let right = |mut i: usize, than: u8| -> Option<usize> {
        loop {
            while unary(i) {
                i += 1;
            }
            i = match text(i) {
                "(" | "{" | "function" => mate[i]? + 1,
                _ if value(i) => i + 1,
                _ => return None,
            };
            // Its fields, indexes and calls.
            loop {
                i = match text(i) {
                    "." | ":" => i + 2,
                    "?" => i + 1,
                    "(" | "[" | "{" => mate[i]? + 1,
                    _ if quoted(i) => i + 1,
                    _ => break,
                };
            }
            if binds(i) <= than {
                return Some(i.min(tokens.len()));
            }
            i += 1;
        }
    };
    // Each edit with where the call it opens ends.
    let mut edits: Vec<(Range<usize>, &str, usize)> = Vec::new();
    for i in 0..tokens.len() {
        let call = match text(i) {
            "~" if unary(i) => "__bnot(",
            "&" => "__band(",
            "|" => "__bor(",
            "~" => "__bxor(",
            "<<" => "__shl(",
            ">>" => "__shr(",
            _ => continue,
        };
        let sign = tokens[i].0.clone();
        let Some(end) = right(i + 1, binds(i)).map(|past| tokens[past - 1].0.end) else { continue };
        if unary(i) {
            edits.push((sign, call, end));
        } else if let Some(first) = left(i) {
            let start = tokens[first].0.start;
            edits.extend([(start..start, call, end), (sign, ",", end)]);
        } else {
            continue;
        }
        edits.push((end..end, ")", end));
    }
    for names in fields {
        let sign = tokens[names.end].0.clone();
        // No operator belongs to what follows an `in`: it binds tighter than all.
        let Some(past) = right(names.end + 1, u8::MAX) else {
            continue;
        };
        let end = tokens[past - 1].0.end;
        let here = sign.end..sign.end;
        edits.push((sign, "= (function(t) return t.", end));
        for i in names.clone().step_by(2) {
            if i > names.start {
                edits.push((here.clone(), ", t.", end));
            }
            edits.push((here.clone(), text(i), end));
        }
        edits.extend([(here, " end)(", end), (end..end, ")", end)]);
    }
    // At one place: what ends there, then what begins there, the longest first.
    edits.sort_by_key(|(part, instead, end)| (part.start, *instead != ")", !part.is_empty(), usize::MAX - end));
    Cow::Owned(edited(source, edits.into_iter().map(|(part, instead, _)| (part, instead)).collect()))
}

/// The next word or mark from `at` on, blanks and comments aside; empty at the end.
fn token(b: &[u8], mut at: usize) -> Range<usize> {
    while at < b.len() {
        let from = at;
        at = match b[at] {
            c if c.is_ascii_whitespace() => at + 1,
            b'-' if b.get(at + 1) == Some(&b'-') => comment_end(b, at),
            b'"' | b'\'' | b'`' => return from..quoted_end(b, at).0,
            b'[' if let Some(n) = long(b, at) => return from..long_end(b, at + 2 + n, n),
            b'.' => return from..at + b[at..].iter().take_while(|c| **c == b'.').count(),
            // `5.` is a number to its end, not a field's dot.
            c if word(c) => {
                let number = c.is_ascii_digit();
                return from..at + b[at..].iter().take_while(|c| word(**c) || number && **c == b'.').count();
            }
            c => {
                let two = matches!((c, b.get(at + 1)), (b':' | b'<' | b'>' | b'=' | b'/', Some(n)) if *n == c)
                    || matches!((c, b.get(at + 1)), (b'<' | b'>' | b'~', Some(b'=')));
                // A character past ASCII stays whole.
                let long = b[at + 1..].iter().take_while(|c| **c & 0xC0 == 0x80).count();
                return from..at + 1 + two as usize + long;
            }
        };
    }
    b.len()..b.len()
}

/// What a word, a number included, is made of.
fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `[[`, `[=[`... at `at`: how many `=`.
fn long(b: &[u8], at: usize) -> Option<usize> {
    let n = b[at + 1..].iter().take_while(|c| **c == b'=').count();
    (b[at] == b'[' && b.get(at + 1 + n) == Some(&b'[')).then_some(n)
}

/// Past the `]]`, `]=]`... that ends the long text going on at `at`.
fn long_end(b: &[u8], at: usize, n: usize) -> usize {
    let close: Vec<u8> = [&b"]"[..], &vec![b'='; n], &b"]"[..]].concat();
    b[at..].windows(close.len()).position(|w| w == close).map_or(b.len(), |p| at + p + close.len())
}

/// Where the comment that begins at `at` ends.
fn comment_end(b: &[u8], at: usize) -> usize {
    match (b.get(at + 2) == Some(&b'[')).then(|| long(b, at + 2)).flatten() {
        Some(n) => long_end(b, at + 4 + n, n),
        None => b[at..].iter().position(|c| matches!(c, b'\r' | b'\n')).map_or(b.len(), |p| at + p),
    }
}

/// `source` without the block comments CfxLua has from C (`/* ... */`): a
/// blank and their line breaks stay in their place. One without an end is
/// left for Luau to refuse.
fn uncommented(source: &str) -> Cow<'_, str> {
    if !source.contains("/*") {
        return Cow::Borrowed(source);
    }
    let b = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let (mut from, mut at) = (0, 0);
    loop {
        let mark = token(b, at);
        if mark.is_empty() {
            break;
        }
        at = mark.end;
        if &b[mark.clone()] != b"/" || b.get(at) != Some(&b'*') {
            continue;
        }
        let Some(inside) = source[at + 1..].find("*/") else {
            break;
        };
        let end = at + 1 + inside + 2;
        out.push_str(&source[from..mark.start]);
        out.push(' ');
        let breaks = |c: &char| matches!(c, '\r' | '\n');
        out.extend(source[mark.start..end].chars().filter(breaks));
        (from, at) = (end, end);
    }
    out.push_str(&source[from..]);
    Cow::Owned(out)
}

/// Past the text in quotes (or a hash's backticks) that begins at `at`, and
/// whether its quote was closed.
fn quoted_end(b: &[u8], at: usize) -> (usize, bool) {
    let (c, mut i) = (b[at], at + 1);
    while i < b.len() && b[i] != c {
        if b[i] == b'\\' {
            i += 1;
            match b.get(i).copied() {
                Some(b'z') if c != b'`' => {
                    i += 1;
                    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
                        i += 1;
                    }
                }
                Some(first @ (b'\r' | b'\n')) => {
                    i += 1;
                    if b.get(i).is_some_and(|&next| matches!(next, b'\r' | b'\n') && next != first) {
                        i += 1;
                    }
                }
                Some(_) => i += 1,
                None => break,
            }
        } else if matches!(b[i], b'\r' | b'\n') && c != b'`' {
            break;
        } else {
            i += 1;
        }
    }
    ((i + 1).min(b.len()), b.get(i) == Some(&c))
}

/// What a file with safe navigation starts with, on its first line: the
/// helper, under the name `translate` chose for that file.
fn safe_helper(name: &str) -> String {
    format!("local {name} = {{}} function {name}.set(v) {name}.v = v return v end ")
}

/// Lua's reserved words.
const KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil", "not",
    "or", "repeat", "return", "then", "true", "until", "while",
];

/// Luau's own words that stand before a `(`.
const WORDS: &[&str] =
    &["and", "or", "not", "if", "elseif", "while", "until", "return", "in", "function", "then", "do", "else", "repeat", "end", "for", "local", "nil"];

impl Vm {
    /// Makes this VM one FiveM scripts can run in. The host's own functions
    /// for it are to be in the global `__fivem` already: `others(name, ...)`
    /// (an event for the other resources), `kvp_*` ([`Vm::fivem_kvp`]),
    /// `read(path)` and `write(path, text)` on the server, and `game` (the
    /// table of the game's functions) in the game.
    pub fn enable_fivem(&self, info: &Info) -> Result<(), String> {
        let host = self.api("__fivem");
        let lua = self.lua();
        let errors = self.errors.clone();
        (|| {
            host.raw_set("env", self.env.clone())?;
            host.raw_set("null", Value::NULL)?;
            // Luau has one empty table: this one says that it is a list.
            let empty = lua.create_table()?;
            empty.set_metatable(Some(lua.array_metatable()))?;
            empty.set_readonly(true);
            host.raw_set("empty_list", empty)?;
            // JSON text as a value that keeps its empty lists; null if it isn't any.
            host.raw_set(
                "json_value",
                lua.create_function(|lua, text: Value| {
                    let text = text
                        .as_string()
                        .and_then(|t| serde_json::from_slice::<Json>(&t.as_bytes()).ok());
                    lua.to_value(&text)
                })?,
            )?;
            // Its FiveM functions are its own: a name it lacks is not news.
            self.fivem_hint_done.set(true);
            host.raw_set("instance", instance_word())?;
            *self.fivem_meta.borrow_mut() = info.meta.clone();
            let meta = lua.create_table()?;
            for (k, v) in &info.meta {
                meta.raw_set(k.as_str(), lua.create_sequence_from(v.iter().map(String::as_str))?)?;
            }
            host.raw_set("meta", meta)?;
            host.raw_set("exports", lua.create_sequence_from(info.exports.iter().map(String::as_str))?)?;
            let convars = lua.create_table()?;
            for (k, v) in &info.convars {
                convars.raw_set(k.as_str(), v.as_str())?;
            }
            host.raw_set("convars", convars)?;
            // A listed person's or car's whole model (16 hex digits) a
            // script's name, FiveM hash or game number names, and its list
            // ("ped" or "car"), or nil.
            host.raw_set("listed_model", lua.create_function(|_, v: Value| {
                Ok(match models::listed_model(&v) {
                    Some((m, kind)) => (Some(format!("{m:016x}")), Some(kind.name())),
                    None => (None, None),
                })
            })?)?;
            // FiveM's kind of the listed car with this model (16 hex
            // digits), or nil (`GetVehicleType` on the server).
            host.raw_set("vehicle_type", lua.create_function(|_, hex: String| {
                Ok(u64::from_str_radix(hex.trim(), 16).ok().and_then(models::vehicle_type))
            })?)?;
            host.raw_set("report", lua.create_function(move |_, text: String| {
                let mut e = errors.borrow_mut();
                // A script failing on every frame is told of, not stored.
                if e.len() < 64 {
                    e.push(text);
                }
                Ok(())
            })?)?;
            // A FiveM model number (or text) as the 16 hex digits of the
            // listed model it names, or nil.
            host.raw_set("ped_model", lua.create_function(|_, v: Value| {
                Ok(ped_model_named(&v).map(|m| format!("{m:016x}")))
            })?)?;
            // The same model as the game's own reads give it
            // (`GetEntityModel`: its low 53 bits), or nil.
            host.raw_set("ped_token", lua.create_function(|_, v: Value| {
                Ok(ped_model_named(&v).map(|m| (m & MODEL_BITS) as f64))
            })?)?;
            // A car's model as `GetEntityModel` gives it, by a listed name,
            // FiveM's hash of one or that number (`models::car_token`).
            host.raw_set("car_token", lua.create_function(|_, v: Value| Ok(models::car_token(&v)))?)?;
            // The listed car a model number names (`car_name`), or nil.
            host.raw_set("car_name", lua.create_function(|_, v: Value| {
                Ok(match v {
                    Value::Integer(n) => car_name(n as f64),
                    Value::Number(n) => car_name(n),
                    _ => None,
                })
            })?)?;
            // One of the resource's own Lua files as a function, for `require`
            // and `lib.load`: CfxLua made Luau as its scripts are, run in its
            // globals (or the table `lib.load` is given). The prelude keeps it
            // and gives it only text it read from the resource's own files, so
            // no script gets a `load` of its own.
            let (env, me) = (self.env.clone(), self.name.clone());
            // `from`: the resource the file was read from (a name only, for
            // error messages), this one when not given.
            host.raw_set("compile", lua.create_function(move |lua, (path, source, own, from): (String, mlua::LuaString, Option<Table>, Option<String>)| {
                if !path.to_ascii_lowercase().ends_with(".lua") {
                    return Err(mlua::Error::runtime(format!("{path}: only .lua files are modules")));
                }
                let from = from.filter(|r| !r.is_empty() && r.len() <= 64 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
                let source = translate(&source.to_str()?).0;
                crate::text(lua, &source)
                    .set_name(format!("@{}/{path}", from.as_deref().unwrap_or(&me)))
                    .set_environment(own.unwrap_or_else(|| env.clone()))
                    .into_function()
            })?)?;
            // Where the function `level` calls up runs (0 is this one): its
            // chunk's name, line, first line and kind. Only names and lines,
            // which its own error messages show it anyway.
            host.raw_set(
                "where",
                lua.create_function(|lua, level: usize| {
                    Ok(lua
                        .inspect_stack(level, |d| {
                            let s = d.source();
                            (s.source.map(|c| c.into_owned()), d.current_line(), s.line_defined, s.what)
                        })
                        .map_or((None, None, None, None), |(source, line, defined, what)| {
                            (source, line, defined, Some(what))
                        }))
                })?,
            )?;
            // A table's `__pairs`, also where `__metatable` hides the rest.
            host.raw_set("pairs_method", lua.create_function(|_, t: Table| {
                t.metatable().map_or(Ok(Value::Nil), |m| m.raw_get("__pairs"))
            })?)?;
            host.raw_set("string_methods", lua.create_function(|lua, methods: Table| {
                let meta = lua.create_table()?;
                meta.raw_set("__index", methods)?;
                lua.set_type_metatable::<mlua::LuaString>(Some(meta));
                Ok(())
            })?)
        })().map_err(err)?;
        // `exports[res]:name(...)`: `call`, but a refusal is an error, as in FiveM.
        let me = self.refs.clone();
        let call = lua.create_function(
            move |lua, (resource, name, args): (String, String, Variadic<Value>)| {
                let hub = me.calls.borrow().clone();
                hub.call(lua, &me, &resource, &name, args)
                    .map_err(mlua::Error::runtime)
            },
        );
        host.raw_set("call", call.map_err(err)?).map_err(err)?;
        let (calls, me) = (self.calls.clone(), self.name.clone());
        host.raw_set(
            "invoking",
            lua.create_function(move |lua, ()| {
                let thread = lua.current_thread().to_pointer() as usize;
                Ok(calls.borrow().invoker_for(&me, thread))
            })
            .map_err(err)?,
        )
        .map_err(err)?;
        let calls = self.calls.clone();
        host.raw_set(
            "resource_state",
            lua.create_function(move |_, resource: String| {
                Ok(if calls.borrow().has(&resource) { "started" } else { "missing" })
            })
            .map_err(err)?,
        )
        .map_err(err)?;
        let calls_count = self.calls.clone();
        host.raw_set(
            "resource_count",
            lua.create_function(move |_, ()| Ok(calls_count.borrow().count())).map_err(err)?,
        )
        .map_err(err)?;
        let calls_index = self.calls.clone();
        host.raw_set(
            "resource_by_index",
            lua.create_function(move |_, index: isize| {
                Ok(usize::try_from(index).ok().and_then(|i| calls_index.borrow().by_index(i)))
            })
            .map_err(err)?,
        )
        .map_err(err)?;
        let calls_meta = self.calls.clone();
        host.raw_set(
            "resource_meta",
            lua.create_function(move |_, (res, key, index): (String, String, isize)| {
                Ok(usize::try_from(index)
                    .ok()
                    .and_then(|i| calls_meta.borrow().metadata(&res, &key, i)))
            })
            .map_err(err)?,
        )
        .map_err(err)?;
        let calls_meta_count = self.calls.clone();
        host.raw_set(
            "resource_meta_count",
            lua.create_function(move |_, (res, key): (String, String)| {
                Ok(calls_meta_count.borrow().metadata_count(&res, &key))
            })
            .map_err(err)?,
        )
        .map_err(err)?;
        self.load_built_in("sixm-fivem", PRELUDE)?;
        let run: Function = host.raw_get("run_file").map_err(err)?;
        host.raw_set("run_file", Value::Nil).map_err(err)?;
        lua.set_named_registry_value(RUN_FILE, run).map_err(err)
    }

    /// Runs one of a FiveM resource's files, its main chunk as a thread
    /// (`run_file` in the prelude), so it may wait at its top level.
    pub fn load_fivem(&self, path: &str, source: &str) -> Result<(), String> {
        let code = translate(source).0;
        let Ok(run) = self.lua.named_registry_value::<Function>(RUN_FILE) else {
            return self.load(path, &code);
        };
        self.guarded(|| {
            let chunk = crate::text(&self.lua, &code)
                .set_name(format!("@{}/{path}", self.name))
                .set_environment(self.env.clone())
                .into_function()?;
            run.call::<()>(chunk)
        })
    }

    /// The functions `sources` call that neither they nor sixm have.
    pub fn fivem_missing<'a>(&self, sources: impl Iterator<Item = &'a str>) -> Vec<String> {
        let mut all = Names::default();
        for s in sources {
            let n = translate(s).1;
            all.called.extend(n.called);
            all.made.extend(n.made);
        }
        all.called
            .into_iter()
            .filter(|n| !all.made.contains(n) && !WORDS.contains(&n.as_str()))
            .filter(|n| !self.has(n))
            .collect()
    }

    /// A plain resource whose file calls one of FiveM's functions (they exist
    /// only in FiveM resources) is told once in the log: called inside a
    /// pcall, it would fail without a word. Read from the source as it loads,
    /// so nothing is added to the scripts' own running time.
    pub(crate) fn tell_fivem_calls(&self, source: &str) {
        if self.fivem_hint_done.get() {
            return;
        }
        if let Some(name) = translate(source).1.called.into_iter().find(|n| is_fivem_function(n) && !self.has(n)) {
            self.fivem_hint_done.set(true);
            (self.log)(format!(
                "[{}] `{name}` is one of FiveM's functions: only FiveM resources (with an fxmanifest.lua) have them, so here it is nil. Told once.",
                self.name
            ));
        }
    }

    /// Whether the resource or sixm has `name`, by raw lookups only: this runs
    /// with no time limit, so none of the resource's own code (its `__index`
    /// on `_G`) may run in it. The built-ins are followed down their own
    /// `__index` tables, which are sixm's, never a function.
    fn has(&self, name: &str) -> bool {
        let found = |t: &Table| t.raw_get::<Value>(name).is_ok_and(|v| !v.is_nil());
        if found(&self.env) {
            return true;
        }
        // The chain is short: the env's `__index` is these globals, and in
        // sandbox mode they in turn lead by `__index` to the read-only
        // built-ins. 8 is only a bound, far past that, so a loop of tables
        // can't hang it.
        let mut t = self.lua.globals();
        for _ in 0..8 {
            if found(&t) {
                return true;
            }
            match t.metatable().map(|m| m.raw_get::<Value>("__index")) {
                Some(Ok(Value::Table(next))) => t = next,
                _ => return false,
            }
        }
        false
    }

    /// What the resource keeps between runs (`SetResourceKvp`), in `file`.
    pub fn fivem_kvp(&self, file: PathBuf) -> Result<(), String> {
        self.kvp(move || file.clone(), true)
    }

    /// [`Vm::fivem_kvp`] in the file that `file` says each time, for one that can be moved. Its
    /// folder isn't made: where it was deleted, the script is told that nothing was kept.
    pub fn fivem_kvp_at(&self, file: impl Fn() -> PathBuf + 'static) -> Result<(), String> {
        self.kvp(file, false)
    }

    fn kvp(&self, file: impl Fn() -> PathBuf + 'static, make: bool) -> Result<(), String> {
        let all: serde_json::Map<String, Json> = match std::fs::read(file()) {
            // A file that can't be read is not written over.
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("its kept values: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => return Err(format!("its kept values: {e}")),
        };
        let all = Rc::new(RefCell::new(all));
        let a = all.clone();
        self.function("__fivem", "kvp_get", move |lua, key: String| a.borrow().get(&key).map_or(Ok(Value::Nil), |v| to_lua(lua, v)))?;
        let a = all.clone();
        self.function("__fivem", "kvp_keys", move |_, ()| Ok(a.borrow().keys().cloned().collect::<Vec<_>>()))?;
        let set = move |_: &mlua::Lua, (key, value): (String, Value)| {
            let value = match value {
                Value::Nil => None,
                Value::String(s) => Some(Json::from(s.to_str()?.to_string())),
                Value::Integer(i) => Some(Json::from(i)),
                Value::Number(n) => Some(Json::from(n)),
                _ => return Err(mlua::Error::runtime("a kept value is text or a number")),
            };
            let mut all = all.borrow_mut();
            if all.get(&key) == value.as_ref() {
                return Ok(());
            }
            let before = match value {
                Some(v) => all.insert(key.clone(), v),
                None => all.remove(&key),
            };
            // Keep reads in step with the file. Otherwise a retry looks like
            // a no-op and the next unrelated save includes the failed change.
            if let Err(e) = save_kvp(&file(), &all, make) {
                match before {
                    Some(v) => all.insert(key, v),
                    None => all.remove(&key),
                };
                return Err(e);
            }
            Ok(())
        };
        self.function("__fivem", "kvp_set", set)
    }
}

/// `make`: its folder too, where there is none.
fn save_kvp(file: &Path, all: &serde_json::Map<String, Json>, make: bool) -> mlua::Result<()> {
    let text = serde_json::to_vec(all).map_err(mlua::Error::external)?;
    if text.len() > KVP_MOST {
        return Err(mlua::Error::runtime("this resource keeps too much"));
    }
    let not_kept = |e| mlua::Error::runtime(format!("not kept: {e}"));
    if let (true, Some(dir)) = (make, file.parent()) {
        std::fs::create_dir_all(dir).map_err(not_kept)?;
    }
    let new = file.with_extension("new");
    std::fs::write(&new, text).map_err(not_kept)?;
    std::fs::rename(&new, file).map_err(not_kept)
}

mod models;

#[cfg(test)]
mod tests;
