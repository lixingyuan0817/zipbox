use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearanceMode {
    pub fn resolve_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveViewMode {
    #[default]
    List,
    Icons,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    Compressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExtractOverwrite {
    Overwrite,
    Skip,
    #[default]
    Rename,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: AppearanceMode,
    pub archive_hover_preview: bool,
    pub preview_sidebar: bool,
    pub staging_monitor: bool,
    pub archive_view_mode: ArchiveViewMode,
    pub sort_key: SortKey,
    pub sort_asc: bool,
    pub extract_overwrite: ExtractOverwrite,
    pub extract_open_after: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::System,
            archive_hover_preview: false,
            preview_sidebar: false,
            staging_monitor: false,
            archive_view_mode: ArchiveViewMode::List,
            sort_key: SortKey::Name,
            sort_asc: true,
            extract_overwrite: ExtractOverwrite::Rename,
            extract_open_after: false,
        }
    }
}

impl Settings {
    pub fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("ZipBox").join("settings.json"))
    }

    fn decode(value: &Value) -> Self {
        let defaults = Self::default();
        Self {
            appearance: value
                .get("appearance")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .or_else(|| {
                    value.get("dark_mode").and_then(Value::as_bool).map(|dark| {
                        if dark {
                            AppearanceMode::Dark
                        } else {
                            AppearanceMode::Light
                        }
                    })
                })
                .unwrap_or(defaults.appearance),
            archive_hover_preview: value
                .get("archive_hover_preview")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.archive_hover_preview),
            preview_sidebar: value
                .get("preview_sidebar")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.preview_sidebar),
            staging_monitor: value
                .get("staging_monitor")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.staging_monitor),
            archive_view_mode: value
                .get("archive_view_mode")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or(defaults.archive_view_mode),
            sort_key: value
                .get("sort_key")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or(defaults.sort_key),
            sort_asc: value
                .get("sort_asc")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.sort_asc),
            extract_overwrite: value
                .get("extract_overwrite")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or(defaults.extract_overwrite),
            extract_open_after: value
                .get("extract_open_after")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.extract_open_after),
        }
    }

    fn merge_value(&self, previous: Value) -> Value {
        let mut fields = previous.as_object().cloned().unwrap_or_default();
        for obsolete in ["show_preview", "hover_preview"] {
            fields.remove(obsolete);
        }
        let current = serde_json::to_value(self).expect("serializable settings");
        fields.extend(current.as_object().expect("settings object").clone());
        Value::Object(fields)
    }

    fn write_config(path: &Path, value: &Value) -> io::Result<()> {
        let parent = path.parent().expect("settings directory");
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    fn load_at(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|value| Self::decode(&value))
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::config_path()
            .as_deref()
            .map(Self::load_at)
            .unwrap_or_default()
    }

    fn save_at(&self, path: &Path) -> io::Result<()> {
        let previous = match std::fs::read(path) {
            Ok(bytes) => {
                let value: Value = serde_json::from_slice(&bytes)?;
                if !value.is_object() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "设置内容不是 JSON 对象",
                    ));
                }
                value
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(error) => return Err(error),
        };
        let merged = self.merge_value(previous.clone());
        if merged != previous {
            Self::write_config(path, &merged)?;
        }
        Ok(())
    }

    pub fn try_save(&self) -> io::Result<()> {
        let path = Self::config_path().ok_or_else(|| io::Error::other("找不到用户设置目录"))?;
        self.save_at(&path)
    }

    pub fn save(&self) {
        if let Err(error) = self.try_save() {
            eprintln!("无法保存 ZipBox 设置：{error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_reads_partial_settings_without_rewriting_them() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original =
            br#"{"dark_mode":true,"show_preview":false,"hover_preview":"invalid","custom":42}"#;
        std::fs::write(&path, original).unwrap();
        let mut settings = Settings::load_at(&path);
        assert_eq!(settings.appearance, AppearanceMode::Dark);
        assert!(!settings.archive_hover_preview);
        assert!(!settings.preview_sidebar);
        assert!(!settings.staging_monitor);
        assert_eq!(settings.archive_view_mode, ArchiveViewMode::List);
        assert_eq!(settings.sort_key, SortKey::Name);
        assert!(settings.sort_asc);
        assert_eq!(settings.extract_overwrite, ExtractOverwrite::Rename);
        assert!(!settings.extract_open_after);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        settings.staging_monitor = true;
        settings.save_at(&path).unwrap();
        let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["appearance"], "dark");
        assert_eq!(value["staging_monitor"], true);
        assert_eq!(value["extract_overwrite"], "rename");
        assert_eq!(value["custom"], 42);
    }

    #[test]
    fn startup_leaves_missing_and_invalid_settings_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        assert!(!Settings::load_at(&path).staging_monitor);
        assert!(!path.exists());
        std::fs::write(&path, b"invalid settings").unwrap();
        let settings = Settings::load_at(&path);
        assert!(!settings.staging_monitor);
        assert!(settings.save_at(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"invalid settings");
    }
}
