//! Preferences that are not about one connection.

use std::{fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{files, preferences::Preferences};

/// Widths in the file list, in pixels. The name takes what they leave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileColumns {
    pub size: u16,
    pub modified: u16,
    pub permissions: u16,
    pub owner: u16,
}

impl Default for FileColumns {
    fn default() -> Self {
        Self { size: 72, modified: 120, permissions: 84, owner: 112 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Id of a look; none follows the system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// The file pane goes where the terminal goes.
    pub follow_terminal: bool,
    pub file_columns: FileColumns,
    pub preferences: Preferences,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: None,
            follow_terminal: true,
            file_columns: FileColumns::default(),
            preferences: Preferences::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// A damaged file is an error, so that saving cannot wipe it.
    pub fn load(&self) -> io::Result<Settings> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::from),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(error),
        }
    }

    /// Changes some of the settings and keeps the others.
    pub fn update(&self, change: impl FnOnce(Settings) -> Settings) -> io::Result<()> {
        let settings = change(self.load()?);
        files::write_private(&self.path, &serde_json::to_vec_pretty(&settings)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join("settings.json"));
        assert_eq!(store.load().unwrap(), Settings::default());
        store.update(|settings| Settings { theme: Some("nord".into()), ..settings }).unwrap();
        store.update(|settings| Settings { follow_terminal: false, ..settings }).unwrap();
        let preferences = Preferences { font_size: 17, ..Preferences::default() };
        store.update(|settings| Settings { preferences, ..settings }).unwrap();
        let settings = store.load().unwrap();
        assert_eq!((settings.theme.as_deref(), settings.follow_terminal), (Some("nord"), false));
        assert_eq!(settings.preferences.font_size, 17);
    }

    #[test]
    fn a_file_of_an_older_version_gets_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, r#"{"theme":"nord"}"#).unwrap();
        let settings = SettingsStore::new(path).load().unwrap();
        assert_eq!(settings, Settings { theme: Some("nord".into()), ..Settings::default() });
    }

    #[test]
    fn a_damaged_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{").unwrap();
        let store = SettingsStore::new(path.clone());
        assert!(store.load().is_err() && store.update(|settings| settings).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "{");
    }
}
