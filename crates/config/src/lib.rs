//! Settings and keybindings.
//!
//! Phase 5: port the existing keybinding definitions and preference
//! schema from the Electron app.
//!
//! Preferences are persisted as pretty-printed JSON at [`config_path`].
//! Loading never fails: a missing, unreadable or corrupt file simply yields
//! [`Preferences::default`].

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// Environment variable naming the config directory.
///
/// When set it overrides the platform default entirely, which is handy for
/// tests and portable installs.
pub const CONFIG_DIR_ENV: &str = "COLAMD_CONFIG_DIR";

/// Name of the preferences file inside the config directory.
const CONFIG_FILE_NAME: &str = "preferences.json";

/// User-configurable editor settings.
///
/// Fields missing from the stored JSON fall back to [`Preferences::default`]
/// and unknown fields are ignored, so the file survives both upgrades and
/// downgrades.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Theme preset name, e.g. `"Light"`, `"Dark"` or `"Dracula"`.
    pub theme: String,
    /// Editor font size in points.
    pub font_size: f32,
    /// Interface zoom factor, where `1.0` is 100%.
    pub zoom_factor: f32,
    /// Line height as a multiple of the font size.
    pub line_height: f32,
    /// Width of the document column in points.
    pub content_width: f32,
    /// Whether edited documents are saved in the background.
    pub autosave: bool,
    /// Interface language code.
    pub lang: String,
    /// Whether the sidebar is visible.
    pub sidebar_visible: bool,
    /// Recently opened files, newest first.
    #[serde(default)]
    pub recent_files: Vec<String>,
    /// Last window size in points, restored on the next run.
    #[serde(default)]
    pub window_size: Option<(f32, f32)>,
    /// Files that were open when the app last exited, reopened on startup.
    #[serde(default)]
    pub session: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "Light".to_owned(),
            // The design tokens' body size and line height, so a fresh
            // install opens exactly like the unconfigured shell.
            font_size: 16.0,
            zoom_factor: 1.0,
            line_height: 1.75,
            content_width: 820.0,
            autosave: false,
            lang: "en".to_owned(),
            sidebar_visible: true,
            recent_files: Vec::new(),
            window_size: None,
            session: Vec::new(),
        }
    }
}

/// Directory holding the preferences file, or `None` if none can be resolved.
///
/// [`CONFIG_DIR_ENV`] wins when set; otherwise the platform default is used:
/// `%APPDATA%\colamd-rs` on Windows, then `$XDG_CONFIG_HOME/colamd-rs`, then
/// `~/.config/colamd-rs`. The `-rs` suffix keeps the Rust rewrite away from
/// the original Electron app's own preferences file in `%APPDATA%\colamd`.
fn config_dir() -> Option<PathBuf> {
    resolve_config_dir(
        non_empty(std::env::var_os(CONFIG_DIR_ENV)),
        platform_config_dir(),
        non_empty(std::env::var_os("XDG_CONFIG_HOME")),
        non_empty(std::env::var_os("HOME")),
    )
}

/// Applies the documented precedence: explicit override, platform directory,
/// `$XDG_CONFIG_HOME`, then `~/.config`.
fn resolve_config_dir(
    explicit: Option<OsString>,
    platform: Option<PathBuf>,
    xdg: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(PathBuf::from(dir));
    }
    platform
        .or_else(|| xdg.map(|base| PathBuf::from(base).join("colamd-rs")))
        .or_else(|| home.map(|home| PathBuf::from(home).join(".config").join("colamd-rs")))
}

/// An empty variable (e.g. `COLAMD_CONFIG_DIR=`) would resolve to the current
/// directory, so it counts as unset.
fn non_empty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| !value.is_empty())
}

#[cfg(windows)]
fn platform_config_dir() -> Option<PathBuf> {
    non_empty(std::env::var_os("APPDATA")).map(|base| PathBuf::from(base).join("colamd-rs"))
}

#[cfg(not(windows))]
fn platform_config_dir() -> Option<PathBuf> {
    None
}

/// Path of the preferences file, or `None` when no config directory can be
/// determined.
pub fn config_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(CONFIG_FILE_NAME))
}

/// Load preferences from [`config_path`], falling back to defaults.
///
/// Never panics: an unresolvable config directory, a missing file and
/// malformed JSON all yield [`Preferences::default`].
pub fn load() -> Preferences {
    config_path().map_or_else(Preferences::default, |path| load_from(&path))
}

/// Load preferences from `path`, falling back to defaults on any error.
pub fn load_from(path: &Path) -> Preferences {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| {
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            serde_json::from_str(text).ok()
        })
        .unwrap_or_default()
}

/// Persist `prefs` to [`config_path`].
///
/// Best effort: errors (including an unresolvable config directory) are
/// deliberately ignored, because a failed settings write must not take the
/// editor down. Use [`save_to`] when the caller needs to observe failures.
pub fn save(prefs: &Preferences) {
    if let Some(path) = config_path() {
        let _ = save_to(&path, prefs);
    }
}

/// Write `prefs` as pretty JSON to `path`, creating parent directories.
///
/// The write is atomic: the JSON goes to a temporary file in the same
/// directory, which is then renamed over `path`, so a crash never leaves a
/// half-written preferences file behind.
pub fn save_to(path: &Path, prefs: &Preferences) -> io::Result<()> {
    let json = serde_json::to_string_pretty(prefs)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }

    let tmp = temp_path(path);
    if let Err(err) = fs::write(&tmp, json.as_bytes()) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Sibling temporary path used for the atomic write.
fn temp_path(path: &Path) -> PathBuf {
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scratch directory unique to one test, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("colamd-config-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create scratch dir");
            Self(path)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> Preferences {
        Preferences {
            theme: "Dark".to_owned(),
            font_size: 18.5,
            zoom_factor: 1.25,
            line_height: 1.2,
            content_width: 960.0,
            autosave: true,
            lang: "zh-CN".to_owned(),
            sidebar_visible: false,
            recent_files: vec!["D:\\notes\\a.md".to_owned()],
            window_size: Some((800.0, 600.0)),
            session: vec!["D:\\notes\\b.md".to_owned()],
        }
    }

    #[test]
    fn defaults_match_documented_values() {
        let prefs = Preferences::default();
        assert_eq!(prefs.theme, "Light");
        assert_eq!(prefs.font_size, 16.0);
        assert_eq!(prefs.zoom_factor, 1.0);
        assert_eq!(prefs.line_height, 1.75);
        assert_eq!(prefs.content_width, 820.0);
        assert!(!prefs.autosave);
        assert_eq!(prefs.lang, "en");
        assert!(prefs.sidebar_visible);
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = TempDir::new("round-trip");
        // A nested path also proves save_to creates missing parent directories.
        let path = dir.join("nested").join("preferences.json");

        save_to(&path, &sample()).expect("save preferences");
        assert_eq!(load_from(&path), sample());

        // The second save replaces the existing file (rename over it).
        let mut updated = sample();
        updated.theme = "Light".to_owned();
        save_to(&path, &updated).expect("save updated preferences");
        assert_eq!(load_from(&path), updated);
    }

    #[test]
    fn saved_json_is_pretty_printed() {
        let dir = TempDir::new("pretty");
        let path = dir.join("preferences.json");

        save_to(&path, &Preferences::default()).expect("save preferences");

        let text = fs::read_to_string(&path).expect("read preferences");
        assert!(text.starts_with("{\n"), "pretty JSON expected, got: {text}");
        let parsed: Preferences = serde_json::from_str(&text).expect("valid JSON");
        assert_eq!(parsed, Preferences::default());
    }

    #[test]
    fn missing_file_falls_back_to_default() {
        let dir = TempDir::new("missing");
        assert_eq!(
            load_from(&dir.join("preferences.json")),
            Preferences::default()
        );
    }

    #[test]
    fn corrupt_file_falls_back_to_default() {
        let dir = TempDir::new("corrupt");
        let path = dir.join("preferences.json");
        fs::write(&path, b"{ this is not json").expect("write corrupt file");

        assert_eq!(load_from(&path), Preferences::default());
    }

    #[test]
    fn wrong_field_type_falls_back_to_default() {
        let dir = TempDir::new("wrong-type");
        let path = dir.join("preferences.json");
        fs::write(&path, br#"{"font_size": "large"}"#).expect("write invalid file");

        assert_eq!(load_from(&path), Preferences::default());
    }

    #[test]
    fn unknown_extra_fields_are_tolerated() {
        let dir = TempDir::new("unknown-fields");
        let path = dir.join("preferences.json");
        fs::write(
            &path,
            br#"{
                "theme": "Dark",
                "font_size": 16.0,
                "line_height": 1.4,
                "lang": "fr",
                "sidebar_visible": false,
                "future_option": true
            }"#,
        )
        .expect("write extended file");

        let prefs = load_from(&path);
        assert_eq!(prefs.theme, "Dark");
        assert_eq!(prefs.font_size, 16.0);
        assert_eq!(prefs.zoom_factor, 1.0);
        assert_eq!(prefs.line_height, 1.4);
        assert_eq!(prefs.lang, "fr");
        assert!(!prefs.sidebar_visible);
    }

    #[test]
    fn missing_fields_get_defaults() {
        let dir = TempDir::new("missing-fields");
        let path = dir.join("preferences.json");
        fs::write(&path, br#"{"theme": "Dark"}"#).expect("write partial file");

        let prefs = load_from(&path);
        assert_eq!(prefs.theme, "Dark");
        assert_eq!(
            prefs,
            Preferences {
                theme: "Dark".to_owned(),
                ..Preferences::default()
            }
        );
    }

    #[test]
    fn config_path_ends_with_preferences_json() {
        if let Some(path) = config_path() {
            assert_eq!(
                path.file_name().and_then(|name| name.to_str()),
                Some(CONFIG_FILE_NAME)
            );
        }
    }

    #[test]
    fn utf8_bom_is_stripped_before_parsing() {
        let dir = TempDir::new("bom");
        let path = dir.join("preferences.json");
        fs::write(&path, "\u{feff}{\"theme\": \"Dark\"}").expect("write bom file");

        assert_eq!(load_from(&path).theme, "Dark");
    }

    #[test]
    fn temp_paths_are_unique_and_cleaned_up() {
        let dir = TempDir::new("temp-names");
        let path = dir.join("preferences.json");

        let first = temp_path(&path);
        let second = temp_path(&path);
        assert_ne!(first, second);
        assert_eq!(first.parent(), path.parent());

        save_to(&path, &sample()).expect("save preferences");
        let names: Vec<String> = fs::read_dir(&dir.0)
            .expect("read scratch dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["preferences.json".to_owned()]);
    }

    #[test]
    fn empty_env_values_are_treated_as_unset() {
        let home = OsString::from("/home/user");
        let xdg = non_empty(Some(OsString::new()));
        assert_eq!(xdg, None);
        assert_eq!(
            resolve_config_dir(None, None, xdg, Some(home.clone())),
            Some(
                PathBuf::from(home.clone())
                    .join(".config")
                    .join("colamd-rs")
            )
        );
        assert_eq!(
            resolve_config_dir(Some(OsString::from("/portable")), None, Some(home), None),
            Some(PathBuf::from("/portable"))
        );
    }
}
