//! Interface translations.
//!
//! Translations are JSON objects mapping the English text to the translated
//! text, one file per language in `i18n/`, embedded at build time. Missing
//! entries fall back to English, so a partial translation is always safe.

use std::collections::HashMap;
use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/translations.rs"));

struct Active {
    code: String,
    strings: HashMap<String, String>,
}

static ACTIVE: OnceLock<Active> = OnceLock::new();

/// Languages offered in the preferences: (code, native name).
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "العربية"),
    ("bg", "Български"),
    ("bn", "বাংলা"),
    ("ca", "Català"),
    ("cs", "Čeština"),
    ("da", "Dansk"),
    ("de", "Deutsch"),
    ("el", "Ελληνικά"),
    ("en", "English"),
    ("eo", "Esperanto"),
    ("es", "Español"),
    ("et", "Eesti"),
    ("eu", "Euskara"),
    ("fa", "فارسی"),
    ("fi", "Suomi"),
    ("fr", "Français"),
    ("ga", "Gaeilge"),
    ("gl", "Galego"),
    ("he", "עברית"),
    ("hi", "हिन्दी"),
    ("hr", "Hrvatski"),
    ("hu", "Magyar"),
    ("id", "Bahasa Indonesia"),
    ("is", "Íslenska"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("lt", "Lietuvių"),
    ("lv", "Latviešu"),
    ("mk", "Македонски"),
    ("ms", "Bahasa Melayu"),
    ("mt", "Malti"),
    ("nb", "Norsk bokmål"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("pt_BR", "Português (Brasil)"),
    ("ro", "Română"),
    ("ru", "Русский"),
    ("sk", "Slovenčina"),
    ("sl", "Slovenščina"),
    ("sq", "Shqip"),
    ("sr", "Српски"),
    ("sv", "Svenska"),
    ("th", "ไทย"),
    ("tr", "Türkçe"),
    ("uk", "Українська"),
    ("vi", "Tiếng Việt"),
    ("zh_CN", "简体中文"),
    ("zh_TW", "繁體中文"),
];

fn embedded(code: &str) -> Option<&'static str> {
    TRANSLATIONS
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, json)| *json)
}

/// Maps a POSIX locale such as `pt_BR.UTF-8@euro` to embedded codes to try.
fn candidates(locale: &str) -> Vec<String> {
    let base = locale
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .replace('-', "_");
    if base.is_empty() || base == "C" || base == "POSIX" {
        return vec!["en".into()];
    }
    let language = base.split('_').next().unwrap_or("").to_ascii_lowercase();
    let region = base.split('_').nth(1).map(str::to_ascii_uppercase);
    let mut list = Vec::new();
    match (language.as_str(), region.as_deref()) {
        ("zh", Some("TW" | "HK" | "MO")) => list.push("zh_TW".into()),
        ("zh", _) => list.push("zh_CN".into()),
        ("no" | "nn", _) => list.push("nb".into()),
        (lang, Some(region)) => {
            list.push(format!("{lang}_{region}"));
            list.push(lang.to_owned());
        }
        (lang, None) => list.push(lang.to_owned()),
    }
    list
}

/// Picks the interface language. Call once, before building any widget.
pub fn init(preferred: Option<&str>) {
    let mut wanted: Vec<String> = Vec::new();
    if let Some(code) = preferred {
        wanted.push(code.to_owned());
    }
    if let Ok(list) = std::env::var("LANGUAGE") {
        wanted.extend(
            list.split(':')
                .filter(|entry| !entry.is_empty())
                .flat_map(candidates),
        );
    }
    for variable in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(variable) {
            if !value.is_empty() {
                wanted.extend(candidates(&value));
                break;
            }
        }
    }
    let chosen = choose(wanted);
    let strings = embedded(&chosen)
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();
    let _ = ACTIVE.set(Active {
        code: chosen,
        strings,
    });
}

/// The first wanted language that is available.
fn choose(wanted: Vec<String>) -> String {
    wanted
        .into_iter()
        .find(|code| code == "en" || embedded(code).is_some())
        .unwrap_or_else(|| "en".into())
}

/// The active language code.
pub fn current() -> &'static str {
    ACTIVE.get().map(|a| a.code.as_str()).unwrap_or("en")
}

/// Whether the active language is written right to left.
pub fn is_rtl() -> bool {
    matches!(current(), "ar" | "he" | "fa")
}

/// Translates a text.
pub fn tr(text: &'static str) -> &'static str {
    ACTIVE
        .get()
        .and_then(|a| a.strings.get(text))
        .map(String::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or(text)
}

/// Translates a text and fills its `{placeholders}`.
pub fn trf(text: &'static str, values: &[(&str, &str)]) -> String {
    let mut out = tr(text).to_owned();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_candidates() {
        assert_eq!(candidates("pt_BR.UTF-8"), vec!["pt_BR", "pt"]);
        assert_eq!(candidates("zh_HK.UTF-8"), vec!["zh_TW"]);
        assert_eq!(candidates("zh_SG"), vec!["zh_CN"]);
        assert_eq!(candidates("C.UTF-8"), vec!["en"]);
        assert_eq!(candidates("nn_NO"), vec!["nb"]);
    }

    #[test]
    fn skips_unavailable_languages() {
        assert_eq!(choose(vec!["xx".into(), "it".into()]), "it");
        assert_eq!(choose(vec!["xx".into()]), "en");
    }

    #[test]
    fn every_embedded_file_is_valid_and_keeps_placeholders() {
        for (code, json) in TRANSLATIONS {
            let map: HashMap<String, String> =
                serde_json::from_str(json).unwrap_or_else(|e| panic!("{code}: {e}"));
            for (source, translated) in &map {
                for piece in source.split('{').skip(1) {
                    let name = piece.split('}').next().unwrap();
                    assert!(
                        translated.is_empty() || translated.contains(&format!("{{{name}}}")),
                        "{code}: placeholder {{{name}}} missing in {translated:?}"
                    );
                }
            }
        }
    }
}
