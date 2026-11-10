//! UI language (UI-07, NFR-11): Russian is the primary language. Source strings in QML are
//! English (`qsTr`); `i18n/orpheus_ru.ts` carries the Russian translation and
//! `orpheus_en.ts` is the (identity) English catalogue. Both are compiled by `build.rs`
//! with `lrelease` and embedded.

use std::sync::atomic::{AtomicU8, Ordering};

static RU: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/orpheus_ru.qm"));
static EN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/orpheus_en.qm"));

/// Compiled catalogue for a language code (`ru`, `en`); empty if unknown/unavailable.
pub fn catalogue(lang: &str) -> &'static [u8] {
    match lang {
        "ru" => RU,
        "en" => EN,
        _ => &[],
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The UI language in use (`ru` / `en`); Russian until [`set_current`] is called.
pub fn current() -> &'static str {
    match CURRENT.load(Ordering::Relaxed) {
        1 => "en",
        _ => "ru",
    }
}

/// Switch the language in use (the QML side re-translates, see `bridge::native`).
pub fn set_current(lang: &str) {
    CURRENT.store(u8::from(lang == "en"), Ordering::Relaxed);
}

fn normalize(code: &str) -> Option<&'static str> {
    let c = code.trim().to_ascii_lowercase();
    if c.starts_with("ru") {
        Some("ru")
    } else if c.starts_with("en") {
        Some("en")
    } else {
        None
    }
}

/// Pick the language: `--lang` > settings > Russian if the OS lists Russian among the user's
/// languages > English if the OS lists English > Russian (primary language).
pub fn choose_language(forced: Option<&str>, setting: &str, system: &[String]) -> &'static str {
    if let Some(l) = forced.and_then(normalize) {
        return l;
    }
    if let Some(l) = normalize(setting) {
        return l;
    }
    if system.iter().any(|s| normalize(s) == Some("ru")) {
        return "ru";
    }
    if system.iter().any(|s| normalize(s) == Some("en")) {
        return "en";
    }
    "ru"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nfr_11_language_choice() {
        let sys = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(choose_language(Some("en"), "ru", &sys(&["ru"])), "en");
        assert_eq!(choose_language(None, "en", &sys(&["ru-RU"])), "en");
        assert_eq!(choose_language(None, "", &sys(&["en-US", "ru-US"])), "ru");
        assert_eq!(choose_language(None, "", &sys(&["en-GB"])), "en");
        assert_eq!(choose_language(None, "", &sys(&["de-DE"])), "ru");
        assert_eq!(catalogue("de"), &[] as &[u8]);
    }
}
