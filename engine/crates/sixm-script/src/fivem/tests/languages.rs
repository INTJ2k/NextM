//! Languages: the player's language as the game's number
//! (`GetCurrentLanguage`), ox_lib's `locale` and `lib.locale` and QBCore's
//! `Locale` class, on sixm's `locales/<code>.json`.

use std::rc::Rc;

use serde_json::json;

use super::helpers::*;
use crate::Vm;
use crate::fivem::Info;
use crate::locale::{Readers, Strings, bind};

const EN: &str = r#"{"greet": "Hello %s", "shop": {"title": "Shop", "full": "${shop.title} is full"}, "bye": "Bye"}"#;
const FR: &str = r#"{"greet": "Bonjour %s", "shop": {"title": "Boutique"}}"#;

fn words() -> Rc<Strings> {
    let (s, _) = Strings::load([("locales/en.json", EN), ("locales/fr.json", FR)], "en");
    Rc::new(s)
}

/// A FiveM resource's VM whose player reads `lang` (the server: its default).
fn vm_in(server: bool, lang: &'static str, convars: &[(&str, &str)]) -> Vm {
    let mut info = Info::default();
    info.convars = convars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let (vm, _) = vm_with("shop", server, &info, None, |vm, _| {
        let player = server.then(|| Rc::new(|_| None) as Rc<dyn Fn(i64) -> Option<String>>);
        bind(
            vm,
            words(),
            Readers {
                here: Rc::new(move || lang.to_owned()),
                player,
            },
        )
        .unwrap();
    });
    vm
}

#[test]
fn the_games_language_number_is_the_players() {
    for (lang, id) in [
        ("en", 0),
        ("fr", 1),
        ("fr-CA", 1),
        ("de", 2),
        ("pt-BR", 5),
        ("pt", 5),
        ("zh-Hant", 9),
        ("es-MX", 11),
        ("zh-Hans", 12),
        ("nl", 0),
    ] {
        let vm = vm_in(false, lang, &[]);
        vm.load_fivem("c.lua", "got = GetCurrentLanguage()")
            .unwrap();
        assert_eq!(vm.eval("return got").unwrap(), json!(id), "{lang}");
    }
    let vm = vm_in(true, "en", &[]);
    vm.load_fivem("s.lua", "got = GetCurrentLanguage == nil")
        .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!(true),
        "a client native"
    );
}

#[test]
fn ox_lib_locale_reads_the_players_language() {
    let vm = vm_in(false, "fr", &[]);
    vm.load_fivem(
        "c.lua",
        r#"
        lib.locale()
        got = { locale("greet", "Ann"), locale("shop.title"), locale("shop.full"), locale("bye"), locale("nope"),
            lib.getLocales()["shop.title"], GetConvar("ox:locale", "en"), GetConvar("qb_locale", "en") }
        lib.locale("en")
        got[9] = locale("greet", "Bo")
        got[10] = lib.locale("greet", "Cy")
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([
            "Bonjour Ann",
            "Boutique",
            "Boutique is full",
            "Bye",
            "nope",
            "Boutique",
            "fr",
            "fr",
            "Hello Bo",
            "Hello Cy"
        ])
    );
    // A printf value that doesn't fit gives the text as it is.
    vm.load_fivem("d.lua", r#"got = locale("greet", {})"#)
        .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!("Hello %s"));
}

#[test]
fn on_the_server_ox_locale_is_the_servers_setting() {
    let vm = vm_in(true, "en", &[("ox:locale", "fr")]);
    vm.load_fivem(
        "s.lua",
        r#"got = { locale("shop.title"), GetConvar("qb_locale", "none") }"#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!(["Boutique", "none"]),
        "no player's language on the server"
    );
    let vm = vm_in(true, "en", &[]);
    vm.load_fivem("s.lua", r#"got = locale("shop.title")"#)
        .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!("Shop"),
        "the resource's default"
    );
}

#[test]
fn qbcore_locale_class() {
    let vm = vm_in(false, "fr", &[]);
    vm.load_fivem(
        "locales/en.lua",
        r#"
        local Translations = { error = { no_money = "Not enough money: %{amount}" }, info = { open = "Open" } }
        Lang = Lang or Locale:new({ phrases = Translations, warnOnMissing = true })
        "#,
    )
    .unwrap();
    vm.load_fivem(
        "locales/fr.lua",
        r#"
        local Translations = { error = { no_money = "Pas assez d'argent : %{amount}" } }
        if GetConvar("qb_locale", "en") == "fr" then
            Lang = Locale:new({ phrases = Translations, warnOnMissing = true, fallbackLang = Lang })
        end
        got = { Lang:t("error.no_money", { amount = 5 }), Lang:t("info.open"), Lang:t("nope"), Lang:has("error.no_money"), Lang:has("info.open") }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!(["Pas assez d'argent : 5", "Open", "nope", true, false])
    );
}
