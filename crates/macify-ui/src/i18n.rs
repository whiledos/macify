//! Interface languages: English, Russian and Ukrainian. The English text is the key. The tables are the ones of the
//! web pages that are still left (`ui/kit/lang-*.js`), read from the same files until those pages are removed.

use std::{collections::HashMap, sync::OnceLock};

use macify_core::settings::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    English,
    Russian,
    Ukrainian,
}

const RUSSIAN: &str = include_str!("../../../ui/kit/lang-ru.js");
const UKRAINIAN: &str = include_str!("../../../ui/kit/lang-uk.js");

/// The Windows interface language (`GetUserDefaultUILanguage`).
fn system() -> Lang {
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    primary(id)
}

fn primary(id: u16) -> Lang {
    match id & 0x3FF {
        0x19 => Lang::Russian,
        0x22 => Lang::Ukrainian,
        _ => Lang::English,
    }
}

impl Lang {
    pub fn of(setting: Language) -> Lang {
        match setting {
            Language::Auto => system(),
            Language::En => Lang::English,
            Language::Ru => Lang::Russian,
            Language::Uk => Lang::Ukrainian,
        }
    }

    fn table(self) -> Option<&'static HashMap<String, String>> {
        static RU: OnceLock<HashMap<String, String>> = OnceLock::new();
        static UK: OnceLock<HashMap<String, String>> = OnceLock::new();
        match self {
            Lang::English => None,
            Lang::Russian => Some(RU.get_or_init(|| parse(RUSSIAN))),
            Lang::Ukrainian => Some(UK.get_or_init(|| parse(UKRAINIAN))),
        }
    }

    /// The text in this language; a text without a translation stays English.
    pub fn text(self, english: &str) -> &str {
        match self.table().and_then(|table| table.get(english)) {
            Some(found) => found,
            None => english,
        }
    }

    /// Whether the language has a translation (English has every text).
    pub fn has(self, english: &str) -> bool {
        self.table().is_none_or(|table| table.contains_key(english))
    }
}

/// The `"key": "value"` pairs of a JavaScript dictionary file (comments allowed anywhere between strings).
fn parse(source: &str) -> HashMap<String, String> {
    let mut strings = Vec::new();
    let mut chars = source.chars().peekable();
    let mut depth = 0;
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
            }
            '{' => depth += 1,
            '}' => depth -= 1,
            '"' if depth > 0 => {
                let mut text = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => text.push('\n'),
                            Some('t') => text.push('\t'),
                            Some('u') => {
                                let code: String = (0..4).filter_map(|_| chars.next()).collect();
                                if let Some(decoded) = u32::from_str_radix(&code, 16).ok().and_then(char::from_u32) {
                                    text.push(decoded);
                                }
                            }
                            Some(other) => text.push(other),
                            None => break,
                        },
                        other => text.push(other),
                    }
                }
                strings.push(text);
            }
            _ => {}
        }
    }
    strings.as_chunks::<2>().0.iter().map(|[english, translated]| (english.clone(), translated.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_read_whole() {
        let (ru, uk) = (parse(RUSSIAN), parse(UKRAINIAN));
        assert!(ru.len() > 150, "{}", ru.len());
        let mut ru_keys: Vec<&String> = ru.keys().collect();
        let mut uk_keys: Vec<&String> = uk.keys().collect();
        ru_keys.sort();
        uk_keys.sort();
        assert_eq!(ru_keys, uk_keys, "both languages translate the same texts");
        assert_eq!(Lang::Russian.text("Open at login"), "Открывать при входе");
        assert_eq!(Lang::Ukrainian.text("No such text"), "No such text");
        assert_eq!(Lang::English.text("Open at login"), "Open at login");
    }

    #[test]
    fn strings_comments_and_escapes_are_understood() {
        let table = parse("// \"not\": \"this\"\nexport const x = { /* \"nor\": \"that\" */ \"a\\\"b\": \"c\\nd\", \"u\": \"\\u0041\" };");
        assert_eq!(table.len(), 2);
        assert_eq!(table["a\"b"], "c\nd");
        assert_eq!(table["u"], "A");
    }

    #[test]
    fn the_language_follows_the_setting_or_windows() {
        assert_eq!(Lang::of(Language::Uk), Lang::Ukrainian);
        assert_eq!((primary(0x0419), primary(0x0422), primary(0x0409)), (Lang::Russian, Lang::Ukrainian, Lang::English));
    }
}
