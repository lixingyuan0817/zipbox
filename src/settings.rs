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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub appearance: AppearanceMode,
    pub show_preview: bool,
    pub hover_preview: bool,
    pub archive_hover_preview: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::System,
            show_preview: true,
            hover_preview: true,
            archive_hover_preview: false,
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
            show_preview: value
                .get("show_preview")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.show_preview),
            hover_preview: value
                .get("hover_preview")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.hover_preview),
            archive_hover_preview: value
                .get("archive_hover_preview")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.archive_hover_preview),
        }
    }

    fn merge_value(&self, previous: Value) -> Value {
        let mut fields = previous.as_object().cloned().unwrap_or_default();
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

    fn initialize_at(path: &Path) -> io::Result<Self> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let previous = bytes
            .as_ref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .filter(Value::is_object);
        let settings = previous.as_ref().map(Self::decode).unwrap_or_default();
        if let Some(bytes) = bytes.as_ref().filter(|_| previous.is_none()) {
            let mut backup = tempfile::Builder::new()
                .prefix("settings-invalid-")
                .suffix(".json")
                .tempfile_in(path.parent().expect("settings directory"))?;
            backup.write_all(bytes)?;
            backup.keep().map_err(|error| error.error)?;
        }
        let normalized = settings.merge_value(previous.clone().unwrap_or(Value::Null));
        if previous.as_ref() != Some(&normalized) {
            Self::write_config(path, &normalized)?;
        }
        Ok(settings)
    }

    pub fn initialize() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        Self::initialize_at(&path).unwrap_or_else(|error| {
            eprintln!("无法初始化 ZipBox 设置：{error}");
            Self::load()
        })
    }

    pub fn load() -> Self {
        Self::config_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map(|value| Self::decode(&value))
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        let previous = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null);
        if let Err(error) = Self::write_config(&path, &self.merge_value(previous)) {
            eprintln!("无法保存 ZipBox 设置：{error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_completes_partial_settings_without_losing_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"dark_mode":true,"show_preview":false,"hover_preview":"invalid","custom":42}"#,
        )
        .unwrap();
        let settings = Settings::initialize_at(&path).unwrap();
        assert_eq!(settings.appearance, AppearanceMode::Dark);
        assert!(!settings.show_preview);
        assert!(settings.hover_preview);
        assert!(!settings.archive_hover_preview);
        let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["appearance"], "dark");
        assert_eq!(value["archive_hover_preview"], false);
        assert_eq!(value["custom"], 42);
    }

    #[test]
    fn startup_creates_missing_settings_and_preserves_invalid_input() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        assert!(
            !Settings::initialize_at(&path)
                .unwrap()
                .archive_hover_preview
        );
        assert!(path.is_file());
        std::fs::write(&path, b"invalid settings").unwrap();
        Settings::initialize_at(&path).unwrap();
        assert!(serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).is_ok());
        let backup = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("settings-invalid-")
            })
            .unwrap();
        assert_eq!(std::fs::read(backup).unwrap(), b"invalid settings");
    }
}
