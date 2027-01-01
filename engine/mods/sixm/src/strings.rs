//! sixm's own words in the player's language ([`crate::lang`]): the
//! `lang` command and the F8 page's labels. They are in
//! `mods/sixm/locales/<code>.json`, read as a resource's are
//! ([`sixm_script::locale`]): a key missing in a language is English, and
//! a key missing in English shows as the key.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use sixm_script::locale::Strings;

/// Every language sixm has words in, as (code, file).
const FILES: &[(&str, &str)] = &[
    ("locales/en.json", include_str!("../locales/en.json")),
    ("locales/fr.json", include_str!("../locales/fr.json")),
    ("locales/de.json", include_str!("../locales/de.json")),
    ("locales/it.json", include_str!("../locales/it.json")),
    ("locales/es.json", include_str!("../locales/es.json")),
    ("locales/pt.json", include_str!("../locales/pt.json")),
    ("locales/pl.json", include_str!("../locales/pl.json")),
    ("locales/ru.json", include_str!("../locales/ru.json")),
    ("locales/ko.json", include_str!("../locales/ko.json")),
    (
        "locales/zh-Hant.json",
        include_str!("../locales/zh-Hant.json"),
    ),
    ("locales/ja.json", include_str!("../locales/ja.json")),
    (
        "locales/zh-Hans.json",
        include_str!("../locales/zh-Hans.json"),
    ),
];

fn strings() -> &'static Strings {
    static S: OnceLock<Strings> = OnceLock::new();
    S.get_or_init(|| Strings::load(FILES.iter().copied(), "en").0)
}

/// `key` in the player's language.
pub fn t(key: &str) -> String {
    t_with(key, &[])
}

/// `key` in the player's language, with `{name}` values put in.
pub fn t_with(key: &str, vars: &[(&str, &str)]) -> String {
    let vars: BTreeMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    strings().t(&crate::lang::current(), key, &vars)
}

/// The F8 page's labels (`page.*`) in the player's language, by key
/// without `page.`.
pub fn page() -> BTreeMap<String, String> {
    strings()
        .table(&crate::lang::current())
        .into_iter()
        .filter_map(|(k, v)| k.strip_prefix("page.").map(|k| (k.to_owned(), v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every language has every English key, and every file reads.
    #[test]
    fn every_language_is_complete() {
        let (s, warnings) = Strings::load(FILES.iter().copied(), "en");
        assert!(warnings.is_empty(), "{warnings:?}");
        let en = s.table("en");
        for code in s.languages() {
            let mut only = Strings::new(&code);
            let file = FILES
                .iter()
                .find(|(p, _)| p.ends_with(&format!("/{code}.json")))
                .unwrap();
            only.add(&code, file.1).unwrap();
            let have = only.table(&code);
            let missing: Vec<_> = en.keys().filter(|k| !have.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{code} lacks {missing:?}");
            // The same `{names}` in each, so no value goes missing.
            for (k, v) in &en {
                let names = |t: &str| {
                    t.split('{')
                        .skip(1)
                        .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_owned()))
                        .collect::<Vec<_>>()
                };
                assert_eq!(names(v), names(&have[k]), "{code} {k}");
            }
        }
    }

    /// Each language a game can be set to has words of its own: Spain and
    /// Mexico the same ones, and Portuguese those of Brazil.
    #[test]
    fn no_language_of_the_game_is_left_in_english() {
        let have = strings().languages();
        for code in sixm_script::locale::GAME_LANGUAGES {
            let own = sixm_script::locale::chain(code, code);
            assert!(own.iter().any(|c| have.contains(c)), "{code}");
        }
    }

    #[test]
    fn english_unless_told() {
        assert_eq!(t("lang.from_game"), "the game's");
        assert_eq!(t_with("lang.set", &[("code", "fr")]), "Language: fr. Server resources that have it show it too.");
        assert_eq!(page()["servers"], "Servers");
        assert_eq!(t("no.such.key"), "no.such.key");
    }
}
