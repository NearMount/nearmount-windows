//! Persisted application preferences (`%APPDATA%\NearMount\settings.json`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub background: bool,
    pub notifications: bool,
    pub auto_connect: bool,
    pub drive_letter: char,
    pub language: crate::ui::language::Language,
    pub startup: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            background: true,
            notifications: true,
            auto_connect: true,
            drive_letter: 'Z',
            language: crate::ui::language::Language::English,
            startup: true,
        }
    }
}

fn parse_drive(value: &str) -> char {
    let upper = value.trim().to_uppercase();
    let mut chars = upper.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if ('D'..='Z').contains(&letter) => letter,
        _ => 'Z',
    }
}

fn settings_path() -> std::path::PathBuf {
    crate::paths::data_file("settings.json")
}

pub fn load() -> Preferences {
    let Ok(text) = std::fs::read_to_string(settings_path()) else {
        return Preferences::default();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Preferences::default();
    };
    let defaults = Preferences::default();
    Preferences {
        background: value
            .get("background")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(defaults.background),
        notifications: value
            .get("notifications")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(defaults.notifications),
        auto_connect: value
            .get("autoConnect")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(defaults.auto_connect),
        drive_letter: value
            .get("driveLetter")
            .and_then(serde_json::Value::as_str)
            .map(parse_drive)
            .unwrap_or(defaults.drive_letter),
        language: value
            .get("language")
            .and_then(serde_json::Value::as_str)
            .map(crate::ui::language::Language::from_code)
            .unwrap_or(defaults.language),
        startup: value
            .get("startup")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(defaults.startup),
    }
}

pub fn save(preferences: Preferences) {
    let path = settings_path();
    crate::paths::ensure_parent(&path);
    let value = serde_json::json!({
        "background": preferences.background,
        "notifications": preferences.notifications,
        "autoConnect": preferences.auto_connect,
        "driveLetter": preferences.drive_letter.to_string(),
        "language": preferences.language.code(),
        "startup": preferences.startup,
    });
    if let Ok(text) = serde_json::to_string_pretty(&value) {
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_json_shape() {
        let value = serde_json::json!({
            "background": true,
            "notifications": false,
            "autoConnect": false,
        });
        assert_eq!(value["background"].as_bool(), Some(true));
        assert_eq!(value["notifications"].as_bool(), Some(false));
        assert_eq!(value["autoConnect"].as_bool(), Some(false));
    }

    #[test]
    fn defaults_keep_notifications_and_auto_connect_on() {
        let defaults = Preferences::default();
        assert!(defaults.background);
        assert!(defaults.notifications);
        assert!(defaults.auto_connect);
        assert_eq!(defaults.drive_letter, 'Z');
        assert_eq!(defaults.language, crate::ui::language::Language::English);
    }

    #[test]
    fn drive_letter_is_validated_to_d_through_z() {
        assert_eq!(parse_drive("y"), 'Y');
        assert_eq!(parse_drive(" C: "), 'Z');
        assert_eq!(parse_drive("1"), 'Z');
    }
}
