//! Persisted app preferences: language, appearance, shared default output
//! folder, and compression level. Keys: `language`, `theme`, `defaultFolder`,
//! `compressLevel`.
//!
//! The file is plain UTF-8 `key=value` text under the per-user config folder
//! (`%APPDATA%\PDF Toolkit\native\settings.txt` on Windows,
//! `$XDG_CONFIG_HOME` (default `~/.config`) `/PDF Toolkit/native/settings.txt`
//! on Linux).
//! Writes go to a temporary file in the same folder and are then renamed over
//! the destination, so a crash never leaves a half-written settings file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::compress::Level as CompressLevel;
use crate::i18n::Lang;
use crate::settings::ThemeChoice;

#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    pub language: Lang,
    pub theme: ThemeChoice,
    pub default_folder: Option<PathBuf>,
    pub compress_level: CompressLevel,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            language: Lang::Ar,
            theme: ThemeChoice::System,
            default_folder: None,
            compress_level: CompressLevel::Medium,
        }
    }
}

fn language_value(language: Lang) -> &'static str {
    match language {
        Lang::Ar => "ar",
        Lang::En => "en",
    }
}

fn theme_value(theme: ThemeChoice) -> &'static str {
    match theme {
        ThemeChoice::Light => "light",
        ThemeChoice::Dark => "dark",
        ThemeChoice::System => "system",
    }
}

fn level_value(level: CompressLevel) -> &'static str {
    match level {
        CompressLevel::Light => "light",
        CompressLevel::Medium => "medium",
        CompressLevel::Strong => "strong",
    }
}

/// Serializes preferences in a stable key order so the file is diffable.
pub fn format_prefs(prefs: &Prefs) -> String {
    let mut out = String::new();
    out.push_str("language=");
    out.push_str(language_value(prefs.language));
    out.push('\n');
    out.push_str("theme=");
    out.push_str(theme_value(prefs.theme));
    out.push('\n');
    out.push_str("compress_level=");
    out.push_str(level_value(prefs.compress_level));
    out.push('\n');
    if let Some(folder) = &prefs.default_folder {
        out.push_str("default_folder=");
        out.push_str(&folder.to_string_lossy());
        out.push('\n');
    }
    out
}

/// Parses a settings file. Unknown keys and malformed lines are ignored and
/// invalid values keep the defaults, so a damaged file never breaks startup.
pub fn parse_prefs(text: &str) -> Prefs {
    let mut prefs = Prefs::default();
    for raw in text.lines() {
        let line = raw
            .strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .trim_end_matches('\r');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "language" => match value.trim() {
                "ar" => prefs.language = Lang::Ar,
                "en" => prefs.language = Lang::En,
                _ => {}
            },
            "theme" => match value.trim() {
                "light" => prefs.theme = ThemeChoice::Light,
                "dark" => prefs.theme = ThemeChoice::Dark,
                "system" => prefs.theme = ThemeChoice::System,
                _ => {}
            },
            "compress_level" => match value.trim() {
                "light" => prefs.compress_level = CompressLevel::Light,
                "medium" => prefs.compress_level = CompressLevel::Medium,
                "strong" => prefs.compress_level = CompressLevel::Strong,
                _ => {}
            },
            "default_folder" => {
                // Keep the value verbatim (spaces in folder names are valid).
                prefs.default_folder = if value.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(value))
                };
            }
            _ => {}
        }
    }
    prefs
}

/// Per-user folder that holds the native app settings file.
pub fn settings_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("PDF Toolkit").join("native"))
}

pub fn settings_path() -> Option<PathBuf> {
    Some(settings_dir()?.join("settings.txt"))
}

pub fn load_from_path(path: &Path) -> Prefs {
    match fs::read(path) {
        Ok(bytes) => parse_prefs(&String::from_utf8_lossy(&bytes)),
        Err(_) => Prefs::default(),
    }
}

pub fn load_prefs() -> Prefs {
    settings_path()
        .map(|path| load_from_path(&path))
        .unwrap_or_default()
}

/// Writes `prefs` atomically: temp file in the same folder, then rename.
pub fn save_to_path(path: &Path, prefs: &Prefs) -> io::Result<()> {
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "settings path has no folder")
        })?;
    fs::create_dir_all(parent)?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.txt".to_owned());
    let temp = parent.join(format!("{file_name}.{}.{}.tmp", std::process::id(), seq));
    if let Err(error) = fs::write(&temp, format_prefs(prefs).as_bytes()) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

pub fn save_prefs(prefs: &Prefs) -> io::Result<()> {
    let path = settings_path().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "user config folder is unavailable")
    })?;
    save_to_path(&path, prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let seq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "pdf-toolkit-prefs-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_match_the_shipped_store() {
        let prefs = Prefs::default();
        assert_eq!(prefs.language, Lang::Ar);
        assert_eq!(prefs.theme, ThemeChoice::System);
        assert_eq!(prefs.default_folder, None);
        assert_eq!(prefs.compress_level, CompressLevel::Medium);
        assert_eq!(parse_prefs(""), prefs);
        assert_eq!(
            load_from_path(Path::new("Z:/does-not-exist/settings.txt")),
            prefs
        );
    }

    #[test]
    fn round_trip_supports_arabic_and_spaces_in_paths() {
        let prefs = Prefs {
            language: Lang::En,
            theme: ThemeChoice::Dark,
            default_folder: Some(PathBuf::from(
                "C:\\Users\\أحمد\\المستندات\\Default Project\\مجلد الحفظ",
            )),
            compress_level: CompressLevel::Strong,
        };
        let text = format_prefs(&prefs);
        assert!(text.contains("language=en\n"));
        assert!(text.contains("theme=dark\n"));
        assert!(text.contains("compress_level=strong\n"));
        assert!(text
            .contains("default_folder=C:\\Users\\أحمد\\المستندات\\Default Project\\مجلد الحفظ\n"));
        assert_eq!(parse_prefs(&text), prefs);
    }

    #[test]
    fn parses_crlf_bom_and_ignores_bad_lines() {
        let text = "\u{feff}language=en\r\n\r\ngarbage line\r\nunknown=value\r\n\
                    theme=light\r\ntheme=neon\r\ncompress_level=soft\r\n\
                    compress_level=light\r\ndefault_folder=\r\n";
        let prefs = parse_prefs(text);
        assert_eq!(prefs.language, Lang::En);
        assert_eq!(prefs.theme, ThemeChoice::Light);
        assert_eq!(prefs.compress_level, CompressLevel::Light);
        assert_eq!(prefs.default_folder, None);
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temp_files() {
        let dir = temp_dir("save");
        let path = dir.join("nested").join("settings.txt");
        let first = Prefs {
            language: Lang::En,
            theme: ThemeChoice::Light,
            default_folder: Some(PathBuf::from("D:\\مخرجات PDF")),
            compress_level: CompressLevel::Light,
        };
        save_to_path(&path, &first).expect("first save succeeds");
        assert_eq!(load_from_path(&path), first);

        let mut second = first.clone();
        second.theme = ThemeChoice::Dark;
        second.default_folder = None;
        second.compress_level = CompressLevel::Strong;
        save_to_path(&path, &second).expect("overwrite succeeds");
        assert_eq!(load_from_path(&path), second);

        // Only the final settings file remains next to the temp location.
        let parent = path.parent().expect("parent exists");
        let names: Vec<String> = fs::read_dir(parent)
            .expect("read nested folder")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["settings.txt".to_owned()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_path_lives_under_the_per_user_config_folder() {
        if let Some(path) = settings_path() {
            let parts: Vec<String> = path
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect();
            assert!(parts.ends_with(&[
                "PDF Toolkit".to_owned(),
                "native".to_owned(),
                "settings.txt".to_owned(),
            ]));
        }
    }
}
