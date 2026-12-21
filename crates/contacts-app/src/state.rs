//! Window state kept between runs in `$XDG_STATE_HOME/contacts/window.toml`.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The remembered window geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// Width in logical pixels.
    pub width: i32,
    /// Height in logical pixels.
    pub height: i32,
    /// Whether the window was maximized.
    pub maximized: bool,
    /// Whether the lists sidebar was shown (F9 toggles it).
    pub sidebar: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1100,
            height: 700,
            maximized: false,
            sidebar: true,
        }
    }
}

/// The smallest size we restore, matching the window's size request.
const MIN_WIDTH: i32 = 360;
const MIN_HEIGHT: i32 = 294;

impl WindowState {
    /// Parses the state file's text; anything unreadable gives the defaults.
    pub fn from_toml(text: &str) -> WindowState {
        let state: WindowState = toml::from_str(text).unwrap_or_default();
        WindowState {
            width: state.width.clamp(MIN_WIDTH, 16384),
            height: state.height.clamp(MIN_HEIGHT, 16384),
            maximized: state.maximized,
            sidebar: state.sidebar,
        }
    }

    /// Loads the state file; a missing or broken file gives the defaults.
    pub fn load(path: &Path) -> WindowState {
        std::fs::read_to_string(path)
            .map(|text| WindowState::from_toml(&text))
            .unwrap_or_default()
    }

    /// Writes the state file (creating its folder), replacing it atomically.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string(self)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sub/window.toml");
        assert_eq!(WindowState::load(&path), WindowState::default());
        let state = WindowState {
            width: 640,
            height: 480,
            maximized: true,
            sidebar: false,
        };
        state.save(&path)?;
        assert_eq!(WindowState::load(&path), state);
        Ok(())
    }

    #[test]
    fn broken_or_tiny_values() {
        assert_eq!(WindowState::from_toml("not toml ["), WindowState::default());
        let state = WindowState::from_toml("width = 10\nheight = -5\n");
        assert_eq!((state.width, state.height), (MIN_WIDTH, MIN_HEIGHT));
        assert_eq!(WindowState::from_toml("width = 900").height, 700);
        // A state file from before M9 has no sidebar key: the sidebar is shown.
        assert!(WindowState::from_toml("width = 900").sidebar);
    }
}
