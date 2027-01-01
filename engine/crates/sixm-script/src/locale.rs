//! A resource's words in its players' languages: `locales/<code>.json` in
//! the resource (flat keys, or nested objects read as `a.b.c`), and the
//! language each player reads (`fr`, `en`, `pt-BR`, ...).
//!
//! A key is looked for in the player's language, then in the languages it
//! comes from (`pt-BR`, then `pt`), then in the resource's default
//! (`default_locale` in `resource.toml`, `en` if none) and its own; failing
//! all, the key itself is shown, so a missing word is seen and never an
//! error. `{name}` in a text takes the value `name` given with it; with a
//! number `count` other than 1, `<key>_plural` is used where there is one.
//!
//! The server reads the files from the resource's folder and sends them to
//! the players' games with its other files; [`INDEX`] carries the default.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use mlua::{Lua, Table, Value};

use crate::Vm;

/// The folder a resource's language files are in.
pub const DIR: &str = "locales/";
/// The bundle entry with the resource's default language (`{"default":"fr"}`).
pub const INDEX: &str = ".sixm-locale-v1";
/// The language when nothing else says.
pub const FALLBACK: &str = "en";
/// The most language files a resource may have, and the most bytes in one.
pub const MAX_FILES: usize = 64;
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// The most keys in one file, and the longest key and text kept.
const MAX_KEYS: usize = 8192;
const MAX_KEY: usize = 200;
const MAX_TEXT: usize = 8192;
/// Nested objects read at most this deep.
const MAX_DEPTH: usize = 8;

/// A language code as sixm writes it: `en`, `fr`, `pt-BR`, `zh-Hant`.
/// `fr_FR`, `FR-fr`, `fr-FR.UTF-8` and `fr-FR@euro` all read; a code that
/// is no language (`C`, `POSIX`, empty, digits) is None.
pub fn normalize(code: &str) -> Option<String> {
    let code = code.trim();
    let code = code.split(['.', '@']).next().unwrap_or_default();
    if code.is_empty() || code.len() > 35 {
        return None;
    }
    let mut parts = code.split(['-', '_']);
    let lang = parts.next()?;
    if !(2..=3).contains(&lang.len()) || !lang.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut out = lang.to_ascii_lowercase();
    let (mut script, mut region) = (false, false);
    for p in parts {
        if p.is_empty() {
            return None;
        }
        if !script && !region && p.len() == 4 && p.bytes().all(|b| b.is_ascii_alphabetic()) {
            script = true;
            out.push('-');
            out.push_str(&p[..1].to_ascii_uppercase());
            out.push_str(&p[1..].to_ascii_lowercase());
        } else if !region
            && ((p.len() == 2 && p.bytes().all(|b| b.is_ascii_alphabetic()))
                || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit())))
        {
            region = true;
            out.push('-');
            out.push_str(&p.to_ascii_uppercase());
        } else if p.bytes().all(|b| b.is_ascii_alphanumeric()) {
            // A variant (`fr-FR-1996`): not a language of its own here.
            break;
        } else {
            return None;
        }
    }
    Some(out)
}

/// The language a code is of: `pt` for `pt-BR`.
pub fn base(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

/// A code and the ones it comes from, most precise first: `zh-Hant-TW`,
/// `zh-Hant`, `zh`.
fn ancestors(code: &str) -> impl Iterator<Item = &str> {
    let mut next = Some(code);
    std::iter::from_fn(move || {
        let now = next?;
        next = now.rfind('-').map(|i| &now[..i]);
        Some(now)
    })
}

/// The two names a file in the script of `code`, a Chinese one, goes by:
/// the script's, and the place's that ox_lib and Windows use.
fn chinese(code: &str) -> [&'static str; 2] {
    match game_id(code) {
        9 => ["zh-Hant", "zh-TW"],
        _ => ["zh-Hans", "zh-CN"],
    }
}

/// The languages looked in for `lang`, in order: it, what it comes from,
/// then `default` and what that comes from. Each once. A Chinese code also
/// looks in the other names of its script: `zh-TW` in `zh-Hant`, and back.
pub fn chain(lang: &str, default: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for whole in [lang, default] {
        let mut codes: Vec<&str> = ancestors(whole).collect();
        if base(whole) == "zh" {
            // Before the bare `zh`, which may be either script, unless that was asked for.
            let at = (codes.len() - 1).max(1);
            codes.splice(at..at, chinese(whole));
        }
        for code in codes {
            if !code.is_empty() && !out.iter().any(|c| c == code) {
                out.push(code.to_owned());
            }
        }
    }
    out
}

/// The game's language numbers, as FiveM's `GetCurrentLanguage` gives
/// them (the older game's): 0 American English to 12 Simplified Chinese.
pub const GAME_LANGUAGES: [&str; 13] = [
    "en", "fr", "de", "it", "es", "pt-BR", "pl", "ru", "ko", "zh-Hant", "ja", "es-MX", "zh-Hans",
];

/// The code of the game's language number `id`; None for one not known.
pub fn from_game_id(id: i64) -> Option<&'static str> {
    usize::try_from(id)
        .ok()
        .and_then(|i| GAME_LANGUAGES.get(i))
        .copied()
}

/// `code` as the game's language number, for `GetCurrentLanguage`: the
/// exact one, else its language's (`fr-CA` is French, 1; `zh` is
/// Simplified Chinese, 12), else 0 (English).
pub fn game_id(code: &str) -> i64 {
    if let Some(i) = GAME_LANGUAGES.iter().position(|c| *c == code) {
        return i as i64;
    }
    match base(code) {
        "pt" => 5,
        "zh" if code.contains("Hant")
            || code.ends_with("-TW")
            || code.ends_with("-HK")
            || code.ends_with("-MO") =>
        {
            9
        }
        "zh" => 12,
        b => GAME_LANGUAGES
            .iter()
            .position(|c| *c == b)
            .map_or(0, |i| i as i64),
    }
}

/// `{name}` in `text` replaced by `vars[name]`; a name not given stays as
/// it is written.
pub fn interpolate(text: &str, vars: &BTreeMap<String, String>) -> String {
    if vars.is_empty() || !text.contains('{') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(['}', '{']) {
            Some(close) if after.as_bytes()[close] == b'}' => {
                let name = after[..close].trim();
                match vars.get(name) {
                    Some(v) => out.push_str(v),
                    None => out.push_str(&rest[open..open + 2 + close]),
                }
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether `vars` ask for the plural: a `count` that is a number other than 1.
fn plural(vars: &BTreeMap<String, String>) -> bool {
    vars.get("count")
        .and_then(|c| c.parse::<f64>().ok())
        .is_some_and(|n| n != 1.0)
}

/// A language file's keys: nested objects as `a.b.c`; strings, numbers and
/// true/false as text. Lists and nulls are left out (counted).
fn flatten(
    v: &serde_json::Value,
    prefix: &str,
    depth: usize,
    out: &mut HashMap<String, String>,
    skipped: &mut usize,
) {
    use serde_json::Value as J;
    let J::Object(map) = v else {
        *skipped += 1;
        return;
    };
    for (k, v) in map {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if out.len() >= MAX_KEYS || key.is_empty() || key.len() > MAX_KEY {
            *skipped += 1;
            continue;
        }
        match v {
            J::String(s) => {
                out.insert(key, s.chars().take(MAX_TEXT).collect());
            }
            J::Number(n) => {
                out.insert(key, n.to_string());
            }
            J::Bool(b) => {
                out.insert(key, b.to_string());
            }
            J::Object(_) if depth < MAX_DEPTH => flatten(v, &key, depth + 1, out, skipped),
            _ => *skipped += 1,
        }
    }
}

/// The language a file `path` is for: `locales/fr.json` is `fr`. None for
/// a path that is no language file (another folder, not `.json`).
pub fn file_code(path: &str) -> Option<Result<String, String>> {
    let name = path.strip_prefix(DIR)?;
    let stem = name
        .strip_suffix(".json")
        .or_else(|| name.strip_suffix(".JSON"))?;
    if stem.contains('/') {
        return None;
    }
    Some(normalize(stem).ok_or_else(|| {
        format!("{path}: `{stem}` is no language code (as en, fr or pt-BR): left out")
    }))
}

/// [`INDEX`]'s text for a resource whose default is `default`.
pub fn index(default: &str) -> String {
    serde_json::json!({ "default": default }).to_string()
}

/// The default [`INDEX`] says; [`FALLBACK`] without one.
pub fn index_default(text: Option<&str>) -> String {
    text.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| {
            v.get("default")
                .and_then(|d| d.as_str())
                .and_then(normalize)
        })
        .unwrap_or_else(|| FALLBACK.to_owned())
}

/// One resource's words, every language it has.
#[derive(Clone, Debug, Default)]
pub struct Strings {
    default: String,
    langs: BTreeMap<String, HashMap<String, String>>,
}

impl Strings {
    /// No words yet; `default` is the language used when the player's has
    /// none (`en` if it is no code).
    pub fn new(default: &str) -> Strings {
        Strings {
            default: normalize(default).unwrap_or_else(|| FALLBACK.to_owned()),
            langs: BTreeMap::new(),
        }
    }

    /// The language files among `files` (path, text): `locales/<code>.json`.
    /// What can't be read is left out, and why comes back (its keys then
    /// come from the other languages, or show as the key).
    pub fn load<'a>(
        files: impl IntoIterator<Item = (&'a str, &'a str)>,
        default: &str,
    ) -> (Strings, Vec<String>) {
        let mut s = Strings::new(default);
        let mut warnings = Vec::new();
        let mut count = 0;
        for (path, text) in files {
            let Some(code) = file_code(path) else {
                continue;
            };
            let code = match code {
                Ok(code) => code,
                Err(e) => {
                    warnings.push(e);
                    continue;
                }
            };
            count += 1;
            if count > MAX_FILES {
                warnings.push(format!(
                    "{path}: more than {MAX_FILES} language files: left out"
                ));
                continue;
            }
            if let Err(e) = s.add(&code, text) {
                warnings.push(format!(
                    "{path}: {e}; its keys fall back to the other languages"
                ));
            }
        }
        (s, warnings)
    }

    /// Adds language `code`'s words from the JSON `text`: the number of keys.
    pub fn add(&mut self, code: &str, text: &str) -> Result<usize, String> {
        let code = normalize(code).ok_or_else(|| format!("`{code}` is no language code"))?;
        if text.len() > MAX_FILE_BYTES {
            return Err(format!("more than {} KiB", MAX_FILE_BYTES / 1024));
        }
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("not valid JSON ({e})"))?;
        if !v.is_object() {
            return Err("not a JSON object of keys and texts".into());
        }
        let mut keys = HashMap::new();
        let mut skipped = 0;
        flatten(&v, "", 0, &mut keys, &mut skipped);
        let n = keys.len();
        self.langs.entry(code).or_default().extend(keys);
        Ok(n)
    }

    /// The language used when the player's has no word.
    pub fn default_locale(&self) -> &str {
        &self.default
    }

    /// The languages it has words in.
    pub fn languages(&self) -> Vec<String> {
        self.langs.keys().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.langs.values().all(HashMap::is_empty)
    }

    /// The text of `key` for a player reading `lang`, with no values put in;
    /// None when no language in the chain has it.
    pub fn get(&self, lang: &str, key: &str) -> Option<&str> {
        self.find(lang, key, false)
    }

    fn find(&self, lang: &str, key: &str, plural: bool) -> Option<&str> {
        let lang = normalize(lang).unwrap_or_else(|| self.default.clone());
        let plural_key = plural.then(|| format!("{key}_plural"));
        for code in chain(&lang, &self.default) {
            let Some(words) = self.langs.get(&code) else {
                continue;
            };
            if let Some(t) = plural_key.as_ref().and_then(|k| words.get(k)) {
                return Some(t);
            }
            if let Some(t) = words.get(key) {
                return Some(t);
            }
        }
        None
    }

    /// `key` for a player reading `lang`, with `vars` put in for `{name}`:
    /// the key itself when no language has it.
    pub fn t(&self, lang: &str, key: &str, vars: &BTreeMap<String, String>) -> String {
        match self.find(lang, key, plural(vars)) {
            Some(text) => interpolate(text, vars),
            None => key.to_owned(),
        }
    }

    /// Every key's text for a player reading `lang` (each from the first
    /// language in the chain that has it), as a page wants them at once.
    pub fn table(&self, lang: &str) -> BTreeMap<String, String> {
        let lang = normalize(lang).unwrap_or_else(|| self.default.clone());
        let mut out = BTreeMap::new();
        for code in chain(&lang, &self.default).iter().rev() {
            if let Some(words) = self.langs.get(code) {
                out.extend(words.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
        }
        out
    }
}

/// A script's values for `{name}`: a table of strings, numbers and
/// true/false (anything else is left out).
fn vars(v: Option<Table>) -> mlua::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let Some(t) = v else { return Ok(out) };
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        let Value::String(k) = k else { continue };
        let text = match v {
            Value::String(s) => s.to_str()?.to_string(),
            Value::Integer(n) => n.to_string(),
            Value::Number(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 => {
                format!("{}", n as i64)
            }
            Value::Number(n) => n.to_string(),
            Value::Boolean(b) => b.to_string(),
            _ => continue,
        };
        out.insert(k.to_str()?.to_string(), text);
    }
    Ok(out)
}

fn table(lua: &Lua, map: BTreeMap<String, String>) -> mlua::Result<Table> {
    let t = lua.create_table_with_capacity(0, map.len())?;
    for (k, v) in map {
        t.raw_set(k, v)?;
    }
    Ok(t)
}

/// Who reads: the language of the game the scripts run in (on the server,
/// the resource's default), and on the server each player's.
pub struct Readers {
    pub here: Rc<dyn Fn() -> String>,
    pub player: Option<Rc<dyn Fn(i64) -> Option<String>>>,
}

/// `locale.*` and `t` for a resource's scripts, with its `strings`:
/// - `locale.get()`: the language read here (a player's game: theirs; the
///   server: the resource's default);
/// - `locale.t(key, vars?)` and `t(key, vars?)`: `key` in that language;
/// - `locale.strings(lang?)`: every key's text in a language, for a page;
/// - `locale.languages()`, `locale.default()`;
/// - on the server, `locale.player(id)` / `player_locale(id)` (the
///   player's language, nil until their game says) and
///   `locale.t_for(id, key, vars?)` / `t_for(id, key, vars?)`.
pub fn bind(vm: &Vm, strings: Rc<Strings>, readers: Readers) -> Result<(), String> {
    let here = readers.here.clone();
    vm.function("locale", "get", move |_, ()| Ok(here()))?;
    let (s, here) = (strings.clone(), readers.here.clone());
    let t = move |_: &Lua, (key, v): (String, Option<Table>)| Ok(s.t(&here(), &key, &vars(v)?));
    vm.function("locale", "t", t.clone())?;
    vm.function("", "t", t)?;
    let (s, here) = (strings.clone(), readers.here.clone());
    vm.function("locale", "strings", move |lua, lang: Option<String>| {
        let lang = lang.and_then(|l| normalize(&l)).unwrap_or_else(|| here());
        table(lua, s.table(&lang))
    })?;
    let s = strings.clone();
    vm.function("locale", "languages", move |lua, ()| {
        lua.create_sequence_from(s.languages())
    })?;
    let s = strings.clone();
    vm.function("locale", "default", move |_, ()| {
        Ok(s.default_locale().to_owned())
    })?;
    if let Some(player) = readers.player {
        let p = player.clone();
        let of = move |_: &Lua, id: i64| Ok(p(id));
        vm.function("locale", "player", of.clone())?;
        vm.function("", "player_locale", of)?;
        let s = strings.clone();
        let t_for = move |_: &Lua, (id, key, v): (i64, String, Option<Table>)| {
            let lang = player(id).unwrap_or_else(|| s.default_locale().to_owned());
            Ok(s.t(&lang, &key, &vars(v)?))
        };
        vm.function("locale", "t_for", t_for.clone())?;
        vm.function("", "t_for", t_for)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn codes_read_as_sixm_writes_them() {
        for (raw, want) in [
            ("fr", "fr"),
            ("FR", "fr"),
            ("fr_FR", "fr-FR"),
            ("fr-fr", "fr-FR"),
            ("pt-br", "pt-BR"),
            ("zh-hant", "zh-Hant"),
            ("zh_hant_tw", "zh-Hant-TW"),
            ("es-419", "es-419"),
            ("fr_FR.UTF-8", "fr-FR"),
            ("de-DE@euro", "de-DE"),
            (" en-US ", "en-US"),
            ("de-DE-1996", "de-DE"),
        ] {
            assert_eq!(normalize(raw).as_deref(), Some(want), "{raw}");
        }
        for bad in ["", "C", "POSIX", "e", "english", "12", "fr--FR", "fr-F!"] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
        assert_eq!(base("pt-BR"), "pt");
        assert_eq!(base("en"), "en");
    }

    #[test]
    fn the_chain_goes_from_precise_to_the_default() {
        assert_eq!(chain("pt-BR", "en"), ["pt-BR", "pt", "en"]);
        assert_eq!(
            chain("zh-Hant-TW", "fr-CA"),
            ["zh-Hant-TW", "zh-Hant", "zh-TW", "zh", "fr-CA", "fr"]
        );
        assert_eq!(chain("en", "en"), ["en"]);
    }

    #[test]
    fn chinese_words_are_found_whichever_way_the_file_is_named() {
        let words = |file: &str, lang: &str| {
            let file = format!("locales/{file}.json");
            let files = [
                ("locales/en.json", r#"{"a": "English"}"#),
                (file.as_str(), r#"{"a": "Chinese"}"#),
            ];
            Strings::load(files, "en").0.t(lang, "a", &BTreeMap::new())
        };
        // Windows names a place, Settings a script; ox_lib's files are zh-tw and zh-cn.
        let traditional = ["zh-TW", "zh-HK", "zh-Hant"];
        let simplified = ["zh-CN", "zh-SG", "zh-Hans"];
        for (file, theirs, others) in [
            ("zh-Hant", traditional, simplified),
            ("zh-tw", traditional, simplified),
            ("zh-Hans", simplified, traditional),
            ("zh-cn", simplified, traditional),
        ] {
            for lang in theirs {
                assert_eq!(words(file, lang), "Chinese", "{lang} reads {file}.json");
            }
            for lang in others {
                assert_eq!(words(file, lang), "English", "{lang}, {file}.json");
            }
        }
    }

    #[test]
    fn a_file_for_the_very_place_comes_before_the_scripts() {
        assert_eq!(
            chain("zh-HK", "en"),
            ["zh-HK", "zh-Hant", "zh-TW", "zh", "en"]
        );
        assert_eq!(
            chain("zh", "zh-TW"),
            ["zh", "zh-Hans", "zh-CN", "zh-TW", "zh-Hant"]
        );
    }

    #[test]
    fn game_language_numbers_map_both_ways() {
        assert_eq!(from_game_id(0), Some("en"));
        assert_eq!(from_game_id(1), Some("fr"));
        assert_eq!(from_game_id(5), Some("pt-BR"));
        assert_eq!(from_game_id(12), Some("zh-Hans"));
        assert_eq!(from_game_id(13), None);
        assert_eq!(from_game_id(-1), None);
        for (i, code) in GAME_LANGUAGES.iter().enumerate() {
            assert_eq!(game_id(code), i as i64, "{code}");
        }
        assert_eq!(game_id("fr-CA"), 1);
        assert_eq!(game_id("pt"), 5);
        assert_eq!(game_id("pt-PT"), 5);
        assert_eq!(game_id("zh"), 12);
        assert_eq!(game_id("zh-TW"), 9);
        assert_eq!(game_id("nl"), 0, "not one of the game's: English");
    }

    #[test]
    fn values_go_in_by_name() {
        let v = vars(&[("name", "Ann"), ("n", "3")]);
        assert_eq!(interpolate("Hello {name}, {n} new", &v), "Hello Ann, 3 new");
        assert_eq!(interpolate("{ name }!", &v), "Ann!");
        assert_eq!(interpolate("{other} stays", &v), "{other} stays");
        assert_eq!(interpolate("a { b {name}", &v), "a { b Ann");
        assert_eq!(interpolate("open {", &v), "open {");
        assert_eq!(interpolate("{}", &v), "{}");
        assert_eq!(interpolate("plain", &BTreeMap::new()), "plain");
        assert_eq!(interpolate("café {name} ✓", &v), "café Ann ✓");
    }

    fn sample() -> Strings {
        let files = [
            (
                "locales/en.json",
                r#"{"hello": "Hello {name}", "bye": "Bye", "apples": "{count} apple", "apples_plural": "{count} apples", "menu": {"title": "Menu", "close": "Close"}}"#,
            ),
            (
                "locales/fr.json",
                r#"{"hello": "Bonjour {name}", "apples": "{count} pomme", "apples_plural": "{count} pommes", "menu": {"title": "Menu FR"}}"#,
            ),
            ("locales/pt-BR.json", r#"{"hello": "Olá {name}"}"#),
            ("locales/pt.json", r#"{"bye": "Tchau"}"#),
            ("client.luau", "not a language"),
        ];
        let (s, warnings) = Strings::load(files, "en");
        assert!(warnings.is_empty(), "{warnings:?}");
        s
    }

    #[test]
    fn a_key_falls_back_exact_then_base_then_default_then_itself() {
        let s = sample();
        let name = vars(&[("name", "Ann")]);
        assert_eq!(s.t("fr", "hello", &name), "Bonjour Ann");
        assert_eq!(
            s.t("fr-CA", "hello", &name),
            "Bonjour Ann",
            "the base language"
        );
        assert_eq!(s.t("fr", "bye", &name), "Bye", "the default");
        assert_eq!(s.t("pt-BR", "hello", &name), "Olá Ann");
        assert_eq!(s.t("pt-BR", "bye", &name), "Tchau", "pt-BR, then pt");
        assert_eq!(
            s.t("de", "hello", &name),
            "Hello Ann",
            "a language it doesn't have"
        );
        assert_eq!(s.t("fr", "nope", &name), "nope", "the key itself");
        assert_eq!(s.t("not a code", "bye", &name), "Bye");
        assert_eq!(s.t("fr", "menu.title", &name), "Menu FR", "nested keys");
        assert_eq!(s.t("fr", "menu.close", &name), "Close");
        assert_eq!(s.get("fr", "menu"), None, "an object is no text");
    }

    #[test]
    fn a_resource_default_other_than_english() {
        let (s, _) = Strings::load(
            [
                ("locales/en.json", r#"{"a": "A"}"#),
                ("locales/fr.json", r#"{"a": "Ah", "b": "Bé"}"#),
            ],
            "fr",
        );
        assert_eq!(s.default_locale(), "fr");
        assert_eq!(s.t("de", "a", &BTreeMap::new()), "Ah");
        assert_eq!(s.t("en", "b", &BTreeMap::new()), "Bé");
        assert_eq!(Strings::new("nonsense!").default_locale(), "en");
    }

    #[test]
    fn plurals_with_count() {
        let s = sample();
        assert_eq!(s.t("en", "apples", &vars(&[("count", "1")])), "1 apple");
        assert_eq!(s.t("en", "apples", &vars(&[("count", "3")])), "3 apples");
        assert_eq!(s.t("fr", "apples", &vars(&[("count", "0")])), "0 pommes");
        assert_eq!(
            s.t("en", "apples", &vars(&[("count", "many")])),
            "many apple",
            "not a number: the key"
        );
        assert_eq!(
            s.t("en", "bye", &vars(&[("count", "2")])),
            "Bye",
            "no plural: the key"
        );
    }

    #[test]
    fn the_whole_table_for_a_page() {
        let t = sample().table("fr");
        assert_eq!(t["hello"], "Bonjour {name}");
        assert_eq!(t["bye"], "Bye");
        assert_eq!(t["menu.title"], "Menu FR");
        assert_eq!(t["menu.close"], "Close");
    }

    #[test]
    fn bad_files_are_named_and_their_keys_fall_back() {
        let (s, warnings) = Strings::load(
            [
                (
                    "locales/en.json",
                    r#"{"a": "A", "list": [1, 2], "n": 3, "yes": true, "none": null}"#,
                ),
                ("locales/fr.json", r#"{"a": "Ah",,}"#),
                ("locales/de.json", r#"["a"]"#),
                ("locales/english.json", r#"{"a": "?"}"#),
                ("locales/sub/es.json", r#"{"a": "?"}"#),
                ("locales/es.txt", r#"{"a": "?"}"#),
            ],
            "en",
        );
        assert_eq!(warnings.len(), 3, "{warnings:?}");
        assert!(
            warnings[0].starts_with("locales/fr.json: not valid JSON (")
                && warnings[0].contains("fall back"),
            "{}",
            warnings[0]
        );
        assert!(
            warnings[1].starts_with("locales/de.json: not a JSON object"),
            "{}",
            warnings[1]
        );
        assert!(
            warnings[2].contains("`english` is no language code"),
            "{}",
            warnings[2]
        );
        assert_eq!(s.t("fr", "a", &BTreeMap::new()), "A");
        assert_eq!(s.get("en", "n"), Some("3"));
        assert_eq!(s.get("en", "yes"), Some("true"));
        assert_eq!(s.get("en", "list"), None);
        assert_eq!(s.languages(), ["en"]);
        // A byte-order mark, as Windows' Notepad may save one.
        let mut s = Strings::new("en");
        assert_eq!(s.add("fr", "\u{feff}{\"a\": \"Ah\"}"), Ok(1));
        assert!(
            s.add("fr", &"x".repeat(MAX_FILE_BYTES + 1))
                .unwrap_err()
                .contains("KiB")
        );
    }

    #[test]
    fn the_index_carries_the_default() {
        assert_eq!(index_default(Some(&index("fr"))), "fr");
        assert_eq!(index_default(None), "en");
        assert_eq!(index_default(Some("{")), "en");
        assert_eq!(index_default(Some(r#"{"default": "??"}"#)), "en");
    }

    #[test]
    fn scripts_read_their_words() {
        let vm = Vm::new("words", crate::Limits::SERVER, |_| {}).unwrap();
        let langs: Rc<std::cell::RefCell<BTreeMap<i64, String>>> = Rc::default();
        langs.borrow_mut().insert(3, "fr".into());
        let l = langs.clone();
        bind(
            &vm,
            Rc::new(sample()),
            Readers {
                here: Rc::new(|| "en".to_owned()),
                player: Some(Rc::new(move |id| l.borrow().get(&id).cloned())),
            },
        )
        .unwrap();
        vm.load(
            "t",
            r#"
            assert(locale.get() == "en")
            assert(t("hello", {name = "Ann"}) == "Hello Ann")
            assert(locale.t("apples", {count = 2}) == "2 apples")
            assert(locale.t("apples", {count = 1.0}) == "1 apple")
            assert(t_for(3, "hello", {name = "Léa"}) == "Bonjour Léa")
            assert(locale.t_for(4, "hello", {name = "Bo"}) == "Hello Bo", "unknown language: the default")
            assert(player_locale(3) == "fr" and locale.player(4) == nil)
            assert(t("missing.key") == "missing.key")
            local all = locale.strings("fr")
            assert(all.hello == "Bonjour {name}" and all["menu.close"] == "Close")
            assert(locale.strings().hello == "Hello {name}")
            assert(locale.default() == "en")
            assert(table.concat(locale.languages(), ",") == "en,fr,pt,pt-BR")
            "#,
        )
        .unwrap();
    }

    #[test]
    fn a_game_has_no_other_players_languages() {
        let vm = Vm::new("words", crate::Limits::CLIENT, |_| {}).unwrap();
        bind(
            &vm,
            Rc::new(sample()),
            Readers {
                here: Rc::new(|| "pt-BR".to_owned()),
                player: None,
            },
        )
        .unwrap();
        vm.load(
            "t",
            r#"assert(t("bye") == "Tchau"); assert(t_for == nil and player_locale == nil)"#,
        )
        .unwrap();
    }
}
