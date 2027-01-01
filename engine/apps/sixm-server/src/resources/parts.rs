//! A big map's parts: area resources without server scripts. A 10 x 10 km city is a thousand of
//! them, and what one costs a server that only hands its files out has to be next to nothing: no
//! script runtime (each took 0.9 MiB and a turn 50 times a second, and every start told every
//! other one), no files in memory, and its client files kept once on disk, packed, as games are
//! sent them ([`larp_net::proto::pack`]).
//!
//! The build cache holds a part as two files: `<name>.json`, what the server says of it
//! ([`Sheet`]), and `<name>.<hash>.z`, its packed files. A restart reads the first and links the
//! second. What older games get instead is made the first time one asks: most servers never have
//! such a player near most parts.
use super::*;
use larp_net::proto::{pack, unpack};
use larp_net::server::Kept;
use super::lent::{self, Borrowed, Lending};

/// What the server says of a part's client files, without the files.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Sheet {
    picks: BTreeMap<String, u64>,
    large_models: bool,
    warnings: Vec<String>,
    area: sixm_script::content::Area,
    cost: [u64; 3],
    /// Why games from before uncapped content can't read it.
    past: Option<String>,
    main: Files,
    /// What older games get in its place, by kind.
    older: Vec<(Kind, Files)>,
    packed: Packed,
    /// What `SIXM_COMPACT_PARTS` was when it was built ([`Compacting`]).
    #[serde(default)]
    compacting: Compacting,
    #[serde(default)]
    compact: Option<Compact>,
    /// The pictures it wears of other resources ([`lent`]).
    #[serde(default)]
    worn: Vec<Borrowed>,
    /// Those are not in `packed`, but beside it in the build cache's [`PICTURES`]: what games that
    /// read no compact files get is put together when one asks.
    #[serde(default)]
    apart: bool,
}

/// The main files in the compact form (`sixm_script::compact`), for games that read it.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Compact {
    files: Files,
    packed: Packed,
    /// The pictures they name without holding them, by SHA-256: in the build cache's
    /// [`PICTURES`] once, however many parts wear them, and asked for by themselves.
    pictures: Vec<String>,
    /// What it costs a game that reads it ([`area_cost`]): what other resources lend, not counted.
    #[serde(default)]
    cost: Option<[u64; 3]>,
}

/// How much of a part is made compact: `SIXM_COMPACT_PARTS=0` nothing, `models` its models with
/// their pictures left inside, else (as usual) its pictures apart too. To compare one with another.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Compacting { #[default] Off, Models, All }

impl Compacting {
    fn now() -> Compacting {
        match std::env::var("SIXM_COMPACT_PARTS").as_deref() {
            Ok("0" | "off") => Compacting::Off,
            Ok("models") => Compacting::Models,
            _ => Compacting::All,
        }
    }
}

/// The build cache's folder of pictures, `<sha256>.png` each.
const PICTURES: &str = "pictures";

fn picture_file(cache: &Path, digest: &str) -> PathBuf {
    cache.join(PICTURES).join(format!("{digest}.png"))
}

/// A set of client files as games are told of it.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
struct Files {
    hash: String,
    size: usize,
}

impl Files {
    fn of(b: &Bundle) -> Files {
        Files { hash: b.hash.clone(), size: b.size() }
    }
}

/// The packed main files, as kept.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
struct Packed {
    len: usize,
    sum: String,
}

impl Packed {
    fn of(body: &[u8]) -> Packed {
        // SHA-256: the cache outlives the run, and the program, that wrote it.
        Packed { len: body.len(), sum: larp_net::update::sha256_hex(body) }
    }
}

/// Which older games a set of files is for ([`Variants`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind { Inline, Levelless, Legacy, Keyless }

impl Kind {
    const ALL: [Kind; 4] = [Kind::Inline, Kind::Levelless, Kind::Legacy, Kind::Keyless];

    fn name(self) -> &'static str {
        match self { Kind::Inline => "inline", Kind::Levelless => "levelless", Kind::Legacy => "legacy", Kind::Keyless => "keyless" }
    }

    fn take(self, v: &mut Variants) -> Option<Bundle> {
        match self {
            Kind::Inline => &mut v.inline,
            Kind::Levelless => &mut v.levelless,
            Kind::Legacy => &mut v.legacy,
            Kind::Keyless => &mut v.keyless,
        }.take()
    }
}

/// Where a part's packed files are until it runs.
enum Body {
    /// The main files, and the compact ones.
    Here(Vec<u8>, Option<Vec<u8>>),
    /// In the build cache, with the sheet beside it.
    Cached { file: PathBuf, sheet: PathBuf },
}

/// A part read, checked and built (or taken from the cache), not running yet.
pub(super) struct Ready {
    manifest: Manifest,
    sheet: Sheet,
    body: Body,
    cached: bool,
}

#[cfg(test)]
impl Ready {
    pub(super) fn cached(&self) -> bool { self.cached }
    pub(super) fn picks(&self) -> &BTreeMap<String, u64> { &self.sheet.picks }
}

/// A running part: what the console says of it. Its files are the network's ([`Held::Kept`]).
pub(super) struct Part {
    pub(super) version: String,
    pub(super) description: String,
    pub(super) wanted: Option<bool>,
    /// The pictures its compact files name and don't hold: its own, and those it wears of others.
    pictures: Vec<String>,
    worn: Vec<Borrowed>,
}

/// What a resource's start needs, made ahead: a part, or any other resource.
pub(super) enum Made {
    Part(Box<Ready>),
    Whole(Box<Prepared>),
}

/// The manifest of the resource in `dir` if it is a part: nothing of it runs on this server.
fn part_manifest(dir: &Path) -> Option<Manifest> {
    if fivem::file(dir).is_some() {
        return None;
    }
    toml::from_str::<Manifest>(&std::fs::read_to_string(dir.join("resource.toml")).ok()?).ok()
        .filter(|m| m.area && m.server_scripts.is_empty() && m.voice.is_none())
}

/// Reads, checks and builds resource `name` in `dir`, on any thread.
pub(super) fn make(name: &str, dir: &Path, convars: &BTreeMap<String, String>, page_net: &[String], cache: Option<&Path>) -> Result<Made, String> {
    match part_manifest(dir) {
        Some(m) => ready(name, dir, m, convars, page_net, cache).map(|r| Made::Part(Box::new(r))),
        None => prepare(name, dir, convars, page_net, cache).map(|p| Made::Whole(Box::new(p))),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Cached {
    key: String,
    part: Sheet,
}

fn ready(name: &str, dir: &Path, manifest: Manifest, convars: &BTreeMap<String, String>, page_net: &[String], cache: Option<&Path>) -> Result<Ready, String> {
    area_rules(&manifest, false)?;
    manifest.default_locale()?;
    let key = cache.and_then(|_| cache_key(dir, convars, page_net));
    let kept = cache.zip(key.as_deref());
    let compacting = Compacting::now();
    if let Some((sheet, body)) = kept.and_then(|(c, k)| from_cache(c, name, k, compacting, dir)) {
        return Ok(Ready { manifest, sheet, body, cached: true });
    }
    let mut warnings = Vec::new();
    let mut got = lent::Worn::new();
    let (part, picks, large_models) = client_bundle_net(name, dir, &manifest, None, convars, &mut warnings, page_net, &mut got)?;
    let cache = kept.map(|(c, _)| c);
    // One row a picture: two names may be of the same one.
    let lent: BTreeMap<String, (Borrowed, String)> = got.into_values().map(|(b, png)| (b.digest.clone(), (b, png))).collect();
    let mut worn: Vec<Borrowed> = lent.values().map(|(b, _)| b.clone()).collect();
    let apart = !worn.is_empty() && cache.is_some_and(|c| lent.iter().all(|(d, (_, png))| keep_picture(c, d, png).is_some()));
    // What games that read no compact files get: with the pictures it wears of others inside.
    let bundle = if worn.is_empty() { part.clone() } else {
        lent::whole(&part, &manifest.models, &mut worn, true, |d| Ok(lent[d].1.clone()))?
    };
    let out = worn.iter().filter(|b| !b.inside).count();
    if out > 0 {
        warnings.push(format!("{out} of the pictures it wears of other resources don't fit in what older games read of a map part: they show those models plain"));
    }
    let mut older = Variants::of(&bundle, &manifest, &picks);
    let body = packed(if apart { &part } else { &bundle })?;
    let (compact, small) = match compacting {
        Compacting::All if apart => compact(&part, compacting, cache, &worn, &manifest),
        _ => compact(&bundle, compacting, cache, &[], &manifest),
    }.unzip();
    let sheet = Sheet {
        area: bundle_area(&bundle, &manifest)?,
        cost: area_cost(&bundle, &manifest),
        past: sixm_script::content::within_released(&bundle.files).err(),
        main: Files::of(&bundle),
        older: Kind::ALL.into_iter().filter_map(|k| k.take(&mut older).map(|b| (k, Files::of(&b)))).collect(),
        packed: Packed::of(&body),
        picks, large_models, warnings, compacting, compact, worn, apart,
    };
    let body = match kept.and_then(|(c, k)| to_cache(c, name, k, &sheet, &body, small.as_deref())) {
        Some(cached) => cached,
        None => Body::Here(body, small),
    };
    Ok(Ready { manifest, sheet, body, cached: false })
}

fn packed(bundle: &Bundle) -> Result<Vec<u8>, String> {
    pack(&serde_json::to_vec(bundle).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// `bundle` in the compact form, and packed: `None` when it gets no shorter by it. Its pictures
/// go to the cache; with none to keep them in, or one that can't be written, they stay inside.
/// `worn`: pictures it wears of others and doesn't hold, each said by whom.
fn compact(bundle: &Bundle, how: Compacting, cache: Option<&Path>, worn: &[Borrowed], manifest: &Manifest) -> Option<(Compact, Vec<u8>)> {
    use sixm_script::compact as form;
    if how == Compacting::Off {
        return None;
    }
    let from: BTreeMap<&str, &str> = worn.iter().map(|b| (b.digest.as_str(), b.owner.as_str())).collect();
    let mut files = form::files(&bundle.files, &from)?;
    // Every one that names a picture of another says whose: only a compact file can.
    if !from.is_empty() && manifest.models.iter().filter_map(|m| files.get(&sixm_script::model_picture::sidecar_for(m)))
        .any(|t| !form::is(t) && from.keys().any(|d| t.contains(d))) {
        return None;
    }
    let mut pictures: Vec<String> = Vec::new();
    if let Some(cache) = cache.filter(|_| how == Compacting::All) {
        for (digest, text) in form::take_pictures(&mut files) {
            if keep_picture(cache, &digest, &text).is_some() {
                pictures.push(digest);
            } else {
                files.insert(sixm_script::model_picture::shared_for(&digest), text);
            }
        }
    }
    let small = Bundle::new(&bundle.name, bundle.scripts.clone(), files);
    let body = packed(&small).ok()?;
    let cost = (!worn.is_empty()).then(|| {
        let [models, _, own] = area_cost(bundle, manifest);
        [models, bundle.size() as u64, own]
    });
    Some((Compact { files: Files::of(&small), packed: Packed::of(&body), pictures, cost }, body))
}

/// Keeps a picture (base64) under its SHA-256, unless it is there already.
fn keep_picture(cache: &Path, digest: &str, text: &str) -> Option<()> {
    let at = picture_file(cache, digest);
    let png = sixm_script::compact::from_base64(text)?;
    if larp_net::update::sha256_hex(&png) != digest {
        return None;
    }
    if std::fs::metadata(&at).is_ok_and(|m| m.len() == png.len() as u64) {
        return Some(());
    }
    std::fs::create_dir_all(at.parent()?).ok()?;
    put(&at, &png).ok()
}

/// A picture as a game that asks for it gets it: read when asked, checked each time. A damaged one
/// is taken away, so that the parts that wear it are built again at the next start.
fn picture(cache: &Path, digest: &str) -> Held {
    let at = picture_file(cache, digest);
    let size = std::fs::metadata(&at).map_or(0, |m| m.len() as usize).div_ceil(3) * 4;
    let (digest, name) = (digest.to_owned(), format!("{}{digest}", larp_net::server::PICTURE));
    let read = {
        let (digest, name) = (digest.clone(), name.clone());
        move || -> Result<Vec<u8>, String> {
            let png = std::fs::read(&at).map_err(|e| format!("it can't be read ({e})"))?;
            if larp_net::update::sha256_hex(&png) != digest {
                let _ = std::fs::remove_file(&at);
                return Err("it changed on disk: restart its map parts".into());
            }
            let file = (sixm_script::model_picture::shared_for(&digest), sixm_script::compact::to_base64(&png));
            serde_json::to_vec(&Bundle::new(&name, vec![], [file].into())).map_err(|e| e.to_string())
        }
    };
    let json = read.clone();
    Held::Kept(Kept { name, hash: digest, size, body: Arc::new(json), compact: None,
        packed: Some(Arc::new(move || pack(&read()?).map_err(|e| e.to_string()))), cost: None })
}

/// Takes away the cache's pictures that none of its parts names any more, a day after they were
/// written (another server may be building the part that will name one).
pub(super) fn sweep_pictures(cache: &Path) {
    let Ok(all) = std::fs::read_dir(cache.join(PICTURES)) else { return };
    let mut named = HashSet::new();
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x == "json")
            && let Some(c) = std::fs::read(e.path()).ok().and_then(|t| serde_json::from_slice::<Cached>(&t).ok()) {
            named.extend(c.part.compact.into_iter().flat_map(|c| c.pictures));
            named.extend(c.part.worn.into_iter().map(|b| b.digest));
        }
    }
    let day = Duration::from_secs(24 * 3600);
    for e in all.flatten() {
        let at = e.path();
        let digest = at.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if at.extension().is_some_and(|x| x == "png") && sixm_script::model_picture::valid_digest(digest) && !named.contains(digest)
            && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t > day)) {
            let _ = std::fs::remove_file(&at);
        }
    }
}

fn compact_file(cache: &Path, name: &str, small: &Files) -> PathBuf {
    cache.join(format!("{name}.{}.zc", small.hash.get(..16).unwrap_or(&small.hash)))
}

fn body_file(cache: &Path, name: &str, main: &Files) -> PathBuf {
    cache.join(format!("{name}.{}.z", main.hash.get(..16).unwrap_or(&main.hash)))
}

/// `name`'s sheet and packed files, if the cache has both for `key`. The files are only measured
/// here; they are checked each time they are read.
/// `dir`: its folder, beside those whose pictures it wears: one written since, or lent no more,
/// and the part is built again.
fn from_cache(cache: &Path, name: &str, key: &str, compacting: Compacting, dir: &Path) -> Option<(Sheet, Body)> {
    let sheet = cache_file(cache, name);
    let kept: Cached = serde_json::from_slice(&std::fs::read(&sheet).ok()?).ok()?;
    let file = body_file(cache, name, &kept.part.main);
    let there = |at: &Path, p: &Packed| std::fs::metadata(at).is_ok_and(|m| m.len() == p.len as u64);
    let whole = kept.key == key && there(&file, &kept.part.packed) && kept.part.compacting == compacting
        && kept.part.compact.as_ref().is_none_or(|c| there(&compact_file(cache, name, &c.files), &c.packed)
            && c.pictures.iter().all(|d| picture_file(cache, d).exists()))
        && kept.part.worn.iter().all(|b| lent::same(dir, b) && (!kept.part.apart || picture_file(cache, &b.digest).exists()));
    whole.then_some((kept.part, Body::Cached { file, sheet }))
}

/// Keeps a part for the next start: its files first, then the sheet that names them.
fn to_cache(cache: &Path, name: &str, key: &str, sheet: &Sheet, body: &[u8], small: Option<&[u8]>) -> Option<Body> {
    std::fs::create_dir_all(cache).ok()?;
    let file = body_file(cache, name, &sheet.main);
    put(&file, body).ok()?;
    let small = sheet.compact.as_ref().zip(small).map(|(c, body)| (compact_file(cache, name, &c.files), body));
    if let Some((at, body)) = &small {
        put(at, body).ok()?;
    }
    let at = cache_file(cache, name);
    put(&at, &serde_json::to_vec(&Cached { key: key.to_owned(), part: sheet.clone() }).ok()?).ok()?;
    // What was built of it before.
    let mine = format!("{name}.");
    for e in std::fs::read_dir(cache).ok()?.flatten() {
        let other = e.file_name().to_string_lossy().into_owned();
        if other.starts_with(&mine) && (other.ends_with(".z") && e.path() != file
            || other.ends_with(".zc") && small.as_ref().is_none_or(|(at, _)| e.path() != *at)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Some(Body::Cached { file, sheet: at })
}

/// Writes `at` in one step: never seen half written.
fn put(at: &Path, body: &[u8]) -> std::io::Result<()> {
    let mut part = at.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    std::fs::write(&part, body)?;
    std::fs::rename(&part, at).inspect_err(|_| { let _ = std::fs::remove_file(&part); })
}

/// A part's packed files while it runs.
struct Store {
    name: String,
    manifest: Manifest,
    picks: BTreeMap<String, u64>,
    main: Files,
    raw: Raw,
    /// The pictures it wears of others, not in `raw`, and where they are.
    worn: Vec<Borrowed>,
    pictures: Option<PathBuf>,
    lending: Arc<Lending>,
    /// The main files with those pictures in them, kept packed once an older game has asked.
    whole: Option<PathBuf>,
    written: Mutex<Option<Packed>>,
}

/// Packed files as kept, checked each time they are read.
struct Raw {
    packed: Packed,
    at: At,
}

enum At {
    Here(Vec<u8>),
    /// This server's own file; the cache's sheet, taken away when the file turns out damaged, so
    /// that a restart builds the part again.
    File(PathBuf, Option<PathBuf>),
}

impl Raw {
    fn read(&self) -> Result<Vec<u8>, String> {
        let (at, sheet) = match &self.at {
            At::Here(body) => return Ok(body.clone()),
            At::File(at, sheet) => (at, sheet),
        };
        let body = std::fs::read(at).map_err(|e| format!("its kept files can't be read ({e}): restart it"))?;
        if Packed::of(&body) != self.packed {
            if let Some(sheet) = sheet {
                let _ = std::fs::remove_file(sheet);
            }
            return Err("its kept files changed on disk: restart it".into());
        }
        Ok(body)
    }

    fn json(&self) -> Result<Vec<u8>, String> {
        unpack(&self.read()?, larp_net::proto::MAX_BUNDLE_MESSAGE).map_err(|e| e.to_string())
    }
}

impl Store {
    /// The main files, with the pictures the part wears of others put in them.
    fn json(&self) -> Result<Vec<u8>, String> {
        if self.pictures.is_none() || self.worn.is_empty() {
            return self.raw.json();
        }
        unpack(&self.packed()?, larp_net::proto::MAX_BUNDLE_MESSAGE).map_err(|e| e.to_string())
    }

    /// Puts them together.
    fn made(&self, cache: &Path) -> Result<Vec<u8>, String> {
        if let Some(why) = self.worn.iter().find_map(|b| self.lending.refusal(b)) {
            return Err(why);
        }
        let part: Bundle = serde_json::from_slice(&self.raw.json()?).map_err(|e| e.to_string())?;
        let whole = lent::whole(&part, &self.manifest.models, &mut self.worn.clone(), false, |digest| {
            let png = std::fs::read(picture_file(cache, digest)).map_err(|e| format!("a picture it wears can't be read ({e}): restart it"))?;
            Ok(sixm_script::compact::to_base64(&png))
        })?;
        if Files::of(&whole) != self.main {
            return Err("a picture it wears changed on disk: restart it".into());
        }
        serde_json::to_vec(&whole).map_err(|e| e.to_string())
    }

    fn packed(&self) -> Result<Vec<u8>, String> {
        let Some(cache) = self.pictures.as_ref().filter(|_| !self.worn.is_empty()) else { return self.raw.read() };
        // One makes them, however many games ask at once; none is given them once who lends stopped.
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if self.worn.iter().all(|b| self.lending.has(b))
            && let (Some(at), Some(was)) = (&self.whole, &*written)
            && let Ok(body) = std::fs::read(at)
            && Packed::of(&body) == *was {
            return Ok(body);
        }
        let body = pack(&self.made(cache)?).map_err(|e| e.to_string())?;
        if let Some(at) = &self.whole {
            *written = put(at, &body).is_ok().then(|| Packed::of(&body));
        }
        Ok(body)
    }

    /// What games of `kind` get, made of the main files as at the part's start.
    fn older(&self, kind: Kind, files: &Files) -> Result<Vec<u8>, String> {
        let bundle: Bundle = serde_json::from_slice(&self.json()?).map_err(|e| e.to_string())?;
        let made = kind.take(&mut Variants::of(&bundle, &self.manifest, &self.picks)).filter(|b| Files::of(b) == *files)
            .ok_or("its files for older games came out different: restart it")?;
        serde_json::to_vec(&made).map_err(|e| e.to_string())
    }
}

/// An older game's files, kept packed beside the main ones once one has asked for them.
struct Older {
    of: Arc<Store>,
    kind: Kind,
    files: Files,
    /// Where they are kept, and what was written there.
    kept: Option<PathBuf>,
    written: Mutex<Option<Packed>>,
}

impl Older {
    fn json(&self) -> Result<Vec<u8>, String> {
        if let Some(why) = self.of.pictures.as_ref().and(self.of.worn.iter().find_map(|b| self.of.lending.refusal(b))) {
            return Err(why);
        }
        // One makes them, however many games ask at once.
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some(at), Some(was)) = (&self.kept, &*written)
            && let Ok(body) = std::fs::read(at)
            && Packed::of(&body) == *was {
            drop(written);
            return unpack(&body, larp_net::proto::MAX_BUNDLE_MESSAGE).map_err(|e| e.to_string());
        }
        let json = self.of.older(self.kind, &self.files)?;
        if let Some(at) = &self.kept {
            let body = pack(&json).map_err(|e| e.to_string())?;
            *written = put(at, &body).is_ok().then(|| Packed::of(&body));
        }
        Ok(json)
    }
}

impl HeldFiles {
    /// A part's files as held while it runs: its own link to the cache's (or a copy), or written
    /// from memory; in memory, packed, when neither can be (said once). With the files' paths.
    /// `cache`: the build cache; `lending`: what others lend it.
    pub(super) fn keep_part(&self, name: &str, r: Ready, cache: Option<PathBuf>, lending: &Arc<Lending>, say: &dyn Fn(String)) -> (Held, BTreeMap<&'static str, Held>, Vec<PathBuf>) {
        let short = |f: &Files| f.hash.get(..16).unwrap_or(&f.hash).to_owned();
        let place = |kind: &str, f: &Files| self.dir.as_ref().ok().map(|d| d.join(format!("{name}.{kind}.{}.z", short(f))));
        let (body, small, sheet) = match r.body {
            Body::Here(b, small) => (Ok(b), small.map(Ok), None),
            Body::Cached { file, sheet } => {
                let small = r.sheet.compact.as_ref().zip(file.parent()).map(|(c, dir)| Err(compact_file(dir, name, &c.files)));
                (Err(file), small, Some(sheet))
            }
        };
        let mut paths = Vec::new();
        let link = |body: &Result<Vec<u8>, PathBuf>, kind: &str, files: &Files| self.dir.as_ref().map_err(Clone::clone).and_then(|dir| {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let at = dir.join(format!("{name}.{kind}.{}.z", short(files)));
            match body {
                Ok(b) => put(&at, b),
                Err(file) => {
                    let _ = std::fs::remove_file(&at);
                    // The cache replaces its file whole, never writes into it: the link keeps
                    // what this server started with.
                    std::fs::hard_link(file, &at).or_else(|_| std::fs::copy(file, &at).map(|_| ()))
                }
            }.map_err(|e| e.to_string())?;
            Ok(at)
        });
        let at = match link(&body, "main", &r.sheet.main) {
            Ok(at) => {
                paths.push(at.clone());
                At::File(at, sheet.clone())
            }
            Err(e) => {
                if !self.told.replace(true) {
                    say(format!("area resources' client files are kept in memory: they can't be kept on disk ({e})"));
                }
                match body {
                    Ok(b) => At::Here(b),
                    Err(file) => At::File(file, sheet.clone()),
                }
            }
        };
        let compact = r.sheet.compact.zip(small).map(|(c, body)| {
            let at = match (link(&body, "compact", &c.files), body) {
                (Ok(at), _) => { paths.push(at.clone()); At::File(at, sheet) }
                (Err(_), Ok(b)) => At::Here(b),
                (Err(_), Err(file)) => At::File(file, sheet),
            };
            let raw = Arc::new(Raw { packed: c.packed, at });
            let json = raw.clone();
            Arc::new(Held::Kept(Kept { name: name.to_owned(), hash: c.files.hash, size: c.files.size, compact: None, cost: c.cost,
                body: Arc::new(move || json.json()), packed: Some(Arc::new(move || raw.read())) }))
        });
        let Sheet { main, older, picks, packed, worn, apart, .. } = r.sheet;
        let whole = (apart && matches!(at, At::File(..))).then(|| place("whole", &main)).flatten();
        paths.extend(whole.clone());
        let store = Arc::new(Store { name: name.to_owned(), manifest: r.manifest, picks, main, raw: Raw { packed, at },
            whole, written: Mutex::new(None), worn, pictures: cache.filter(|_| apart), lending: lending.clone() });
        let older = older.into_iter().map(|(kind, files)| {
            let kept = matches!(store.raw.at, At::File(..)).then(|| place(kind.name(), &files)).flatten();
            paths.extend(kept.clone());
            let o = Older { of: store.clone(), kind, files: files.clone(), kept, written: Mutex::new(None) };
            (kind.name(), Held::Kept(Kept { name: name.to_owned(), hash: files.hash, size: files.size, body: Arc::new(move || o.json()), packed: None, compact: None, cost: None }))
        }).collect();
        let (json, raw) = (store.clone(), store.clone());
        let main = Held::Kept(Kept {
            name: store.name.clone(), hash: store.main.hash.clone(), size: store.main.size,
            body: Arc::new(move || json.json()),
            packed: Some(Arc::new(move || raw.packed())),
            compact,
            cost: None,
        });
        (main, older, paths)
    }
}

impl Host {
    /// Starts part `name` (again, if running): players are told of it, and nothing else happens
    /// here until one asks for its files.
    pub(super) fn start_part(&mut self, name: &str, dir: &Path, r: Ready) -> String {
        if let Some(why) = r.sheet.worn.iter().find_map(|b| self.lending.refusal(b)) {
            return format!("{name} not started: {why}");
        }
        let store = self.handle.streams();
        let published = store.scan(name, dir, r.manifest.stream, r.manifest.stream_required)
            .and_then(|files| store.preflight(name, files)).and_then(|p| store.publish(p));
        if let Err(e) = published {
            return format!("{name} not started: {e}");
        }
        // It had scripts until now: they stop first.
        if self.running.contains_key(name) {
            let said = self.stop(name);
            self.say(said);
        }
        for w in &r.sheet.warnings {
            self.say(format!("[{name}] warning: {w}"));
        }
        let again = self.map_parts.contains_key(name);
        if again {
            self.tell_stopping(name);
        }
        let (sheet, cached) = (r.sheet.clone(), r.cached);
        let part = Part { version: r.manifest.version.clone(), description: r.manifest.description.clone(), wanted: r.manifest.wanted,
            pictures: sheet.compact.iter().flat_map(|c| &c.pictures).cloned().collect(),
            worn: if sheet.apart && sheet.compact.is_some() { sheet.worn.clone() } else { Vec::new() } };
        if let Some(why) = &sheet.past {
            self.say(format!("[{name}] past what games before uncapped content read per resource ({why}): \
                those players are told to update"));
        }
        self.handle.set_needs_uncapped(name, sheet.past.is_some());
        self.handle.set_area_cost(name, Some(sheet.cost));
        self.hand_out_pictures(name, &part);
        let (main, mut older, files) = self.held.keep_part(name, r, self.cache_dir(), &self.lending, &|l| self.say(l));
        let a = &sheet.area;
        let area = ([a.low[0].floor() as i32, a.low[1].floor() as i32, a.high[0].ceil() as i32, a.high[1].ceil() as i32], Some(a.reach.ceil() as u16));
        let mut kind = |k: Kind| older.remove(k.name());
        self.handle.start_resource_held(main, kind(Kind::Inline), kind(Kind::Legacy), kind(Kind::Keyless), kind(Kind::Levelless),
            sheet.large_models, true, Some(area));
        self.held.clear(name, &files);
        names::commit(name, &sheet.picks);
        let was = self.map_parts.insert(name.to_owned(), part);
        if was.is_some_and(|p| p.wanted.is_some()) || self.map_parts[name].wanted.is_some() {
            self.refresh_wanted();
        }
        self.calls.publish_scriptless(name);
        self.tell_others("other_resource_started", name);
        format!("{name} {}{}: map part, {} models{}", self.map_parts[name].version, if again { " restarted" } else { " started" }, sheet.cost[0],
            if cached { ", files as last built" } else { "" })
    }

    /// Stops part `name`, if it runs: whether it did.
    pub(super) fn stop_part(&mut self, name: &str) -> bool {
        let Some(part) = self.map_parts.remove(name) else { return false };
        names::release(name);
        self.handle.streams().remove(name);
        self.calls.withdraw(name);
        self.handle.stop_resource(name);
        self.held.clear(name, &[]);
        if part.wanted.is_some() {
            self.refresh_wanted();
        }
        self.tell_stopping(name);
        true
    }

    /// The pictures games may ask for while part `name` runs: its own, and those lent to it now.
    fn hand_out_pictures(&self, name: &str, part: &Part) {
        let Some(cache) = self.cache_dir() else { return self.handle.set_pictures(name, Vec::new()) };
        let lent = part.worn.iter().filter(|b| self.lending.has(b)).map(|b| &b.digest);
        self.handle.set_pictures(name, part.pictures.iter().chain(lent).map(|d| (d.clone(), picture(&cache, d))).collect());
    }

    /// Resource `owner` started and lends `pictures`, or stopped (none): the parts that wear them
    /// are given them, or wear plain grey from here on.
    pub(super) fn lend(&mut self, owner: &str, pictures: BTreeSet<String>) {
        if !self.lending.set(owner, pictures) {
            return;
        }
        let (mut wear, mut without) = (0, 0);
        for (name, part) in &self.map_parts {
            let mut worn = part.worn.iter().filter(|b| b.owner == owner).peekable();
            if worn.peek().is_none() {
                continue;
            }
            wear += 1;
            without += usize::from(worn.any(|b| !self.lending.has(b)));
            self.hand_out_pictures(name, part);
        }
        if without > 0 {
            self.say(format!("[{owner}] {without} of the {wear} map parts that wear its pictures don't have them now: those show plain grey \
                until {owner} lends them again, or they are restarted"));
        }
    }

    fn tell_stopping(&self, name: &str) {
        self.tell_others("other_resource_stopping", name);
    }

    pub(super) fn tell_others(&self, event: &str, name: &str) {
        let about = [Json::from(name)];
        for (other, r) in &self.running {
            for e in r.vm.fire(event, &about) {
                (self.log)(format!("[{other}] error: {e}"));
            }
        }
    }
}

#[cfg(test)]
#[path = "parts_tests.rs"]
pub(super) mod tests;
