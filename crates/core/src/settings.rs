//! What the user prefers, remembered between runs.

use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path, time::Duration};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dark: bool,
    /// Whether the list of documents is open.
    pub show_list: bool,
    pub autosave: bool,
    pub autosave_minutes: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { dark: false, show_list: true, autosave: true, autosave_minutes: 5 }
    }
}

impl Settings {
    /// How long work may stay unsaved, unless autosave is off.
    pub fn autosave_after(&self) -> Option<Duration> {
        let minutes = self.autosave_minutes.clamp(1, 24 * 60);
        self.autosave.then(|| Duration::from_secs(60 * u64::from(minutes)))
    }

    /// Missing or damaged settings are the usual ones.
    pub fn load(file: &Path) -> Self {
        fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, serde_json::to_vec_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_and_new_ones_have_defaults() {
        let dir = std::env::temp_dir().join(format!("liquidnote-settings-{}", std::process::id()));
        let file = dir.join("settings.json");
        assert_eq!(Settings::load(&file), Settings::default());
        let s = Settings { dark: true, show_list: false, autosave: false, autosave_minutes: 9 };
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), s);
        assert_eq!(s.autosave_after(), None);
        fs::write(&file, r#"{"dark": true}"#).unwrap();
        let s = Settings::load(&file);
        assert!(s.dark && s.autosave_after() == Some(Duration::from_secs(300)));
        fs::remove_dir_all(&dir).unwrap();
    }
}
