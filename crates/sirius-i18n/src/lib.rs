//! Windows display language and a per-user override shared by all executables.
//! Preferences are deliberately independent of workspace snapshots and undo.
pub use sirius_i18n_macros::tf;
use std::sync::atomic::{AtomicU8, Ordering};
use windows_registry::CURRENT_USER as HKCU;
use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Language {
    ZhCn,
    En,
    ZhTw,
    Ja,
    Fr,
    De,
    Es,
    Ar,
}

impl Language {
    pub const ALL: [Self; 8] = [
        Self::ZhCn,
        Self::En,
        Self::ZhTw,
        Self::Ja,
        Self::Fr,
        Self::De,
        Self::Es,
        Self::Ar,
    ];

    pub const fn name(self) -> &'static str {
        [
            "简体中文",
            "English",
            "繁體中文",
            "日本語",
            "Français",
            "Deutsch",
            "Español",
            "العربية",
        ][self as usize]
    }
    pub const fn code(self) -> &'static str {
        ["zh-CN", "en", "zh-TW", "ja", "fr", "de", "es", "ar"][self as usize]
    }
    pub fn from_tag(tag: &str) -> Option<Self> {
        let tag = tag.trim().to_ascii_lowercase();
        let mut parts = tag.split(['-', '_']);
        Some(match parts.next()? {
            "zh" => match parts.next() {
                Some("hant" | "tw" | "hk" | "mo") => Self::ZhTw,
                _ => Self::ZhCn,
            },
            "en" => Self::En,
            "ja" => Self::Ja,
            "fr" => Self::Fr,
            "de" => Self::De,
            "es" => Self::Es,
            "ar" => Self::Ar,
            _ => return None,
        })
    }
}

fn system_language() -> Language {
    let mut buf = [0u16; 85];
    // The UI language can differ from the user's date and number formats.
    let n = unsafe {
        LCIDToLocaleName(
            GetUserDefaultUILanguage() as u32,
            buf.as_mut_ptr(),
            buf.len() as i32,
            0,
        )
    };
    Language::from_tag(&String::from_utf16_lossy(
        &buf[..(n as usize).saturating_sub(1)],
    ))
    .unwrap_or(Language::En)
}

const KEY: &str = r"Software\SiriusWorkspace";
const VALUE: &str = "Language";
const FOLLOW_SYSTEM: u8 = 0x80;
// Before an executable calls init(), library callers get the original source language.
static LANGUAGE: AtomicU8 = AtomicU8::new(Language::ZhCn as u8 | FOLLOW_SYSTEM);

fn select(choice: Option<Language>) {
    let value = choice.map_or_else(
        || system_language() as u8 | FOLLOW_SYSTEM,
        |lang| lang as u8,
    );
    LANGUAGE.store(value, Ordering::Relaxed);
}

pub fn init() {
    let saved = HKCU.open(KEY).and_then(|k| k.get_string(VALUE)).ok();
    select(saved.as_deref().and_then(Language::from_tag));
}

pub fn set_preference(choice: Option<Language>) -> windows_registry::Result<()> {
    HKCU.create(KEY)?
        .set_string(VALUE, choice.map_or("auto", Language::code))?;
    select(choice);
    Ok(())
}

#[cfg(any(test, feature = "test-locales"))]
thread_local! {
    static TEST_LOCALE: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) };
}

/// Exercise the real UI on an isolated test thread without touching account preferences.
#[cfg(any(test, feature = "test-locales"))]
pub fn with_language<R>(lang: Language, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<Language>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_LOCALE.set(self.0);
        }
    }
    let _reset = Reset(TEST_LOCALE.replace(Some(lang)));
    f()
}

pub fn current() -> Language {
    #[cfg(any(test, feature = "test-locales"))]
    if let Some(lang) = TEST_LOCALE.get() {
        return lang;
    }
    Language::ALL[(LANGUAGE.load(Ordering::Relaxed) & !FOLLOW_SYSTEM) as usize]
}

pub fn preference() -> Option<Language> {
    #[cfg(any(test, feature = "test-locales"))]
    if let Some(lang) = TEST_LOCALE.get() {
        return Some(lang);
    }
    let value = LANGUAGE.load(Ordering::Relaxed);
    Language::ALL.get(value as usize).copied()
}

static MESSAGES: &[[&str; 8]] = sirius_i18n_macros::catalog!();

/// Translate a source literal only. Never pass filenames, user content or formatted messages.
pub fn translate(lang: Language, key: &str) -> &str {
    MESSAGES
        .binary_search_by(|row| row[0].cmp(key))
        .map_or(key, |i| MESSAGES[i][lang as usize])
}

pub fn t(key: &str) -> &str {
    translate(current(), key)
}

#[cfg(test)]
extern crate self as sirius_i18n;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_tags() {
        for lang in Language::ALL {
            assert_eq!(Language::from_tag(lang.code()), Some(lang));
        }
        for tag in ["zh-TW", "zh_HK", "ZH-mo", "zh-Hant-CN"] {
            assert_eq!(Language::from_tag(tag), Some(Language::ZhTw));
        }
        for tag in ["zh-CN", "zh-SG", "zh-Hans-TW"] {
            assert_eq!(Language::from_tag(tag), Some(Language::ZhCn));
        }
        assert_eq!(Language::from_tag("es-MX"), Some(Language::Es));
        assert_eq!(Language::from_tag("ar-EG"), Some(Language::Ar));
        assert_eq!(Language::from_tag("fr-CA"), Some(Language::Fr));
        assert_eq!(Language::from_tag("pt-PT"), None);
        assert_eq!(Language::from_tag("auto"), None);
    }

    #[test]
    fn readme_languages_have_distinct_switcher_entries() {
        let readme = include_str!("../../../README.md");
        let names = readme
            .lines()
            .nth(2)
            .unwrap()
            .split('·')
            .collect::<Vec<_>>();
        assert_eq!(names.len(), Language::ALL.len());
        for lang in Language::ALL {
            assert_eq!(
                names
                    .iter()
                    .filter(|item| item.contains(lang.name()))
                    .count(),
                1
            );
            if lang != Language::En {
                assert!(readme.contains(&format!("(README.{}.md)", lang.code())));
            }
        }
    }

    #[test]
    fn formatting_preserves_values_and_evaluates_once() {
        for lang in Language::ALL {
            with_language(lang, || {
                let e = "{unchanged} / 测试 & أسماء";
                let mut calls = 0;
                let rendered = tf!("第 {} 条正则表达式无效\n{e}", {
                    calls += 1;
                    42
                });
                assert_eq!(calls, 1);
                assert!(rendered.contains("42") && rendered.contains(e));
                assert_eq!(preference(), Some(lang));
                assert_eq!(current(), lang);
            });
        }
        assert_eq!(preference(), None);
    }

    #[test]
    fn complete_catalog() {
        fn fields(text: &str) -> Vec<&str> {
            let mut fields = text
                .split('{')
                .skip(1)
                .map(|part| part.split_once('}').expect("unclosed field").0)
                .collect::<Vec<_>>();
            fields.sort_unstable();
            fields
        }
        for row in MESSAGES {
            let expected = fields(row[0]);
            for lang in Language::ALL {
                let text = translate(lang, row[0]);
                assert_eq!(text, row[lang as usize]);
                assert_eq!(fields(text), expected, "{text}");
                assert_eq!(
                    row[0].matches('\t').count(),
                    text.matches('\t').count(),
                    "{text}"
                );
            }
        }
        for lang in Language::ALL {
            assert_eq!(translate(lang, "unknown"), "unknown");
        }
    }
}
