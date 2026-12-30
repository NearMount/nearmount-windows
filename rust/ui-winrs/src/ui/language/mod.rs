//! Interface localization. English is the default; Turkish is optional.
//! Shared keys live in `keys.rs`, language resources in `en.rs` and `tr.rs`.

mod en;
mod keys;
mod tr;

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    Turkish,
}

static ACTIVE: AtomicU8 = AtomicU8::new(0);

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::English => "en",
            Language::Turkish => "tr",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "tr" => Language::Turkish,
            _ => Language::English,
        }
    }

    pub fn activate(self) {
        ACTIVE.store(if self == Language::Turkish { 1 } else { 0 }, Ordering::Relaxed);
    }
}

pub fn active() -> Language {
    if ACTIVE.load(Ordering::Relaxed) == 1 { Language::Turkish } else { Language::English }
}

/// Translate a known Turkish UI literal into English; keep unknown text unchanged.
pub fn en<'a>(source: &'a str) -> &'a str {
    match keys::key_of(source) {
        Some(key) => en::en_by_key(key),
        None => source,
    }
}

pub fn translate<'a>(source: &'a str) -> &'a str {
    if active() == Language::English { en(source) } else { source }
}

/// Translate a canonical Turkish template, then substitute its placeholders in order.
/// Works with both positional (`{}`) and named (`{drive}`, `{label}`, …) placeholders.
pub fn format(template: &str, args: &[&str]) -> String {
    let text = translate(template);
    let mut out = String::with_capacity(text.len() + 32);
    let mut rest = text;
    let mut index = 0;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push('{');
            out.push_str(after);
            return out;
        };
        if let Some(value) = args.get(index) {
            out.push_str(value);
        }
        index += 1;
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Translate a canonical Turkish literal into an owned string.
pub fn t(source: &str) -> String {
    translate(source).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_templates_are_translated_before_substitution() {
        Language::English.activate();
        assert_eq!(
            format("{drive} sürücüsü bu cihazda kullanılabilir durumda.", &["Y:"]),
            "Drive Y: is available on this device."
        );
        assert_eq!(format("İndiriliyor… %{}", &["42"]), "Downloading… %42");
        assert_eq!(
            format("{label} cihazına kayıtlı bağlantı kuruluyor", &["Phone"]),
            "Establishing saved connection to Phone"
        );
        assert_eq!(t("Ayarlar"), "Settings");
        assert_eq!(t("Depolama"), "Storage");
        assert_eq!(t("Cihaz bekleniyor"), "Waiting for device");

        Language::Turkish.activate();
        assert_eq!(
            format("{drive} sürücüsü bu cihazda kullanılabilir durumda.", &["Y:"]),
            "Y: sürücüsü bu cihazda kullanılabilir durumda."
        );
        Language::English.activate();
    }
}
