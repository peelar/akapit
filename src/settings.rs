//! What the user sets (`settings.toml`, never written by the app) and what the app remembers
//! between runs (`state.toml`). Both live in the config folder, next to `themes/`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// `$AKAPIT_CONFIG_DIR`, else `$XDG_CONFIG_HOME/akapit`, else `~/.config/akapit`.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AKAPIT_CONFIG_DIR") {
        return dir.into();
    }
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(dir).join("akapit");
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/akapit")
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The theme used when the system is in light mode, and in dark mode.
    pub light: String,
    pub dark: String,
    /// The writing font, as a family name or a comma-separated list. Overrides the theme's.
    pub font: Option<String>,
    pub font_size: f32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// The widest a line of text gets, in points.
    pub width: f32,
    /// Save while typing, shortly after each pause.
    pub autosave: bool,
    /// In focus mode, keep the line being written in the middle of the window.
    pub typewriter: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { light: "paper".into(), dark: "ink".into(), font: None, font_size: 17.0, line_height: 1.65, width: 680.0, autosave: true, typewriter: true }
    }
}

impl Settings {
    /// Reads `settings.toml`. A missing file is the defaults; a broken one is the defaults plus
    /// the error to show.
    pub fn load(dir: &Path) -> (Settings, Option<String>) {
        let file = dir.join("settings.toml");
        let Ok(text) = std::fs::read_to_string(&file) else { return (Settings::default(), None) };
        match toml::from_str::<Settings>(&text) {
            Ok(settings) => (settings.clamped(), None),
            Err(e) => (Settings::default(), Some(format!("settings.toml: {}", e.message()))),
        }
    }

    fn clamped(mut self) -> Settings {
        self.font_size = self.font_size.clamp(10.0, 40.0);
        self.line_height = self.line_height.clamp(1.0, 2.5);
        self.width = self.width.clamp(320.0, 1400.0);
        self
    }
}

pub const SETTINGS_TEMPLATE: &str = r#"# Akapit settings. Saving this file applies it.

# The theme for light mode and for dark mode. `akapit theme` lists them.
# light = "paper"
# dark = "ink"

# The writing font: a family installed on this machine, or a list to try in order.
# font = "Iowan Old Style, Charter, Georgia"
# font_size = 17
# line_height = 1.65

# The widest a line of text gets, in points.
# width = 680

# Save while typing, shortly after each pause.
# autosave = true

# In focus mode, keep the line being written in the middle of the window.
# typewriter = true
"#;

/// Choices made in the app, restored at the next launch.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Session {
    /// `auto` follows the system; anything else is a theme id.
    pub theme: String,
    pub file: Option<PathBuf>,
    pub folder: Option<PathBuf>,
    pub view: String,
    pub sidebar: bool,
    /// Added to the font size by Bigger and Smaller.
    pub zoom: f32,
    /// Show Markdown marks (`**`, `#`, link addresses) only around the caret.
    pub hide_marks: bool,
    pub spellcheck: bool,
    /// The languages to check spelling in. Empty means the system's.
    pub spell_languages: Vec<String>,
}

impl Default for Session {
    fn default() -> Self {
        Session { theme: "auto".into(), file: None, folder: None, view: "write".into(), sidebar: true, zoom: 0.0, hide_marks: true, spellcheck: true, spell_languages: Vec::new() }
    }
}

impl Session {
    pub fn load(dir: &Path) -> Session {
        std::fs::read_to_string(dir.join("state.toml")).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join("state.toml"), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("akapit-settings-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_fill_in_what_the_file_leaves_out_and_stay_in_range() {
        let dir = temp_dir("partial");
        std::fs::write(dir.join("settings.toml"), "dark = \"graphite\"\nfont_size = 400\n").unwrap();
        let (settings, error) = Settings::load(&dir);
        assert_eq!(error, None);
        assert_eq!((settings.dark.as_str(), settings.light.as_str(), settings.font_size), ("graphite", "paper", 40.0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_misspelt_key_is_reported_and_the_defaults_are_used() {
        let dir = temp_dir("typo");
        std::fs::write(dir.join("settings.toml"), "fontsize = 20\n").unwrap();
        let (settings, error) = Settings::load(&dir);
        assert_eq!(settings, Settings::default());
        assert!(error.unwrap().contains("fontsize"));
        assert_eq!(Settings::load(&dir.join("missing")), (Settings::default(), None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_template_is_valid_and_changes_nothing() {
        assert_eq!(toml::from_str::<Settings>(SETTINGS_TEMPLATE).unwrap(), Settings::default());
        let uncommented: String = SETTINGS_TEMPLATE.lines().map(|l| l.strip_prefix("# ").filter(|rest| rest.contains(" = ")).unwrap_or(l)).collect::<Vec<_>>().join("\n");
        assert_eq!(toml::from_str::<Settings>(&uncommented).unwrap().font.as_deref(), Some("Iowan Old Style, Charter, Georgia"));
    }

    #[test]
    fn a_session_survives_a_round_trip() {
        let dir = temp_dir("session");
        let session = Session { theme: "ink".into(), file: Some("/a/b.md".into()), view: "site".into(), sidebar: false, zoom: 2.0, hide_marks: false, spell_languages: vec!["pl".into(), "en-US".into()], ..Session::default() };
        session.save(&dir).unwrap();
        assert_eq!(Session::load(&dir), session);
        assert_eq!(Session::load(&dir.join("missing")), Session::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
