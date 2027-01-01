//! Letters egui's own type doesn't have, Korean, Japanese and Chinese ones first of all: taken
//! from the system's fonts the first time one is drawn. Nothing is shipped; a system without
//! them shows the box it showed before.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use sixm_egui::egui::epaint::text::{Blob, FallbackRequest, FontInsert, FontProvider};
use sixm_egui::egui::{Context, FontData, FontFamily};

/// A face in the system's fonts folder: its file, and its bold one's.
type Face = (&'static str, &'static str);

const KOREAN: Face = ("malgun.ttf", "malgunbd.ttf");
const JAPANESE: Face = ("YuGothM.ttc", "YuGothB.ttc");
const TRADITIONAL: Face = ("msjh.ttc", "msjhbd.ttc");
const SIMPLIFIED: Face = ("msyh.ttc", "msyhbd.ttc");
/// Older ones, for a system that lacks the above.
const JAPANESE_OLD: Face = ("msgothic.ttc", "msgothic.ttc");
const CHINESE_OLD: Face = ("simsun.ttc", "simsun.ttc");
/// Every other letter (Vietnamese, Georgian...), and signs.
const LATIN: Face = ("segoeui.ttf", "segoeuib.ttf");
const SIGNS: Face = ("seguisym.ttf", "seguisym.ttf");

/// The most faces tried for one letter.
const TRIES: usize = 6;

/// The faces that may have `c`, best first. A Chinese character has its own shape in each
/// language: the face of the one in use is asked first (egui draws it with a face it already
/// took for another letter, if that has it).
fn faces(c: char, language: &str) -> Vec<Face> {
    match c {
        '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7FF}' => vec![KOREAN],
        '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' => {
            vec![JAPANESE, JAPANESE_OLD, SIMPLIFIED, TRADITIONAL, CHINESE_OLD]
        }
        '\u{2E80}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE30}'..='\u{FE4F}'
        | '\u{FF00}'..='\u{FFEF}'
        | '\u{20000}'..='\u{3FFFF}' => {
            let mut all = vec![
                SIMPLIFIED,
                TRADITIONAL,
                JAPANESE,
                CHINESE_OLD,
                JAPANESE_OLD,
                KOREAN,
            ];
            // Windows gives a place's code (`ja-JP`).
            let first = match sixm_script::locale::base(language) {
                "ja" => JAPANESE,
                "ko" => KOREAN,
                _ if sixm_script::locale::game_id(language) == 9 => TRADITIONAL,
                _ => SIMPLIFIED,
            };
            all.retain(|f| *f != first);
            all.insert(0, first);
            all
        }
        _ => vec![LATIN, SIGNS],
    }
}

/// A file of the system's fonts folder, read once.
fn read(file: &'static str) -> Option<Blob> {
    static READ: Mutex<BTreeMap<&'static str, Option<Blob>>> = Mutex::new(BTreeMap::new());
    READ.lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(file)
        .or_insert_with(|| {
            let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
            let bytes =
                std::fs::read(std::path::Path::new(&windows).join("Fonts").join(file)).ok()?;
            Some(Arc::new(bytes))
        })
        .clone()
}

/// The `n`th face there is for the letter asked for. egui itself looks whether the letter is in
/// it, and asks for the next one when it isn't.
fn nth(n: usize, asked: &FallbackRequest<'_>) -> Option<FontInsert> {
    let letter = asked.cluster.chars().next()?;
    let (plain, bold) = *faces(letter, &crate::lang::current()).get(n)?;
    let wants_bold = matches!(asked.family, FontFamily::Name(name) if name.ends_with("bold"));
    let file = if wants_bold { bold } else { plain };
    Some(FontInsert::new(
        file,
        FontData::from_blob(read(file)?, 0),
        Vec::new(),
    ))
}

/// Lets `context` draw the letters its own type lacks.
pub fn install(context: &Context) {
    context.set_font_providers(
        (0..TRIES)
            .map(|n| {
                let provider: Arc<dyn FontProvider> =
                    Arc::new(move |asked: &FallbackRequest<'_>| nth(n, asked));
                provider
            })
            .collect(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use sixm_egui::egui::{FontId, RawInput};

    #[test]
    fn letters_egui_lacks_come_from_the_systems_fonts() {
        let context = Context::default();
        install(&context);
        context
            .run_ui(RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        let has = |family: FontFamily, text: &str| {
            context.fonts_mut(|f| f.has_glyphs(&FontId::new(14.0, family), text))
        };
        assert!(has(FontFamily::Proportional, "Name 3"));
        for ((file, _), text) in [
            (KOREAN, "세션 참가"),
            (JAPANESE, "セッションに参加"),
            (TRADITIONAL, "加入工作階段"),
            (SIMPLIFIED, "加入会话"),
            (LATIN, "Đường phố"),
        ] {
            // A system may have none for a script.
            if read(file).is_some() {
                assert!(has(FontFamily::Proportional, text), "{file}: {text}");
                assert!(has(FontFamily::Monospace, text), "{file}: {text}");
            }
        }
    }

    #[test]
    fn a_chinese_character_is_drawn_as_the_language_writes_it() {
        for (language, face) in [
            ("ja", JAPANESE),
            ("ja-JP", JAPANESE),
            ("ko", KOREAN),
            ("ko-KR", KOREAN),
            ("zh-Hant", TRADITIONAL),
            ("zh-TW", TRADITIONAL),
            ("zh-Hans", SIMPLIFIED),
            ("en", SIMPLIFIED),
        ] {
            let all = faces('直', language);
            assert_eq!(all[0], face, "{language}");
            assert_eq!(all.len(), TRIES, "{language}: each is tried once");
        }
        assert_eq!(faces('세', "ja"), [KOREAN]);
        assert_eq!(faces('セ', "ko")[0], JAPANESE);
        assert_eq!(faces('ế', "ko"), [LATIN, SIGNS]);
    }
}
