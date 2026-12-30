//! Shared locations for NearMount user data.
//!
//! The `NearMount` folder name is used consistently for saved devices,
//! settings and downloaded updates.

use std::path::{Path, PathBuf};

const DATA_FOLDER: &str = "NearMount";

/// Directory for persistent user data (`%APPDATA%\NearMount`).
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(DATA_FOLDER)
}

/// Path to a persistent user-data file such as `saved-devices.txt`.
pub fn data_file(name: &str) -> PathBuf {
    data_dir().join(name)
}

/// Directory for temporary downloads (`%TEMP%\NearMount`).
pub fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(DATA_FOLDER)
}

/// Creates the parent directory of `path` when needed.
pub fn ensure_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_file_lives_under_data_dir() {
        let path = data_file("settings.json");
        assert_eq!(path.parent(), Some(data_dir().as_path()));
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("settings.json")
        );
    }

    #[test]
    fn temp_dir_is_scoped_to_nearmount() {
        assert_eq!(
            temp_dir().file_name().and_then(|name| name.to_str()),
            Some(DATA_FOLDER)
        );
    }
}
