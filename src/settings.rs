use std::path::PathBuf;

use serde::{Deserialize, Serialize};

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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::System,
            show_preview: true,
            hover_preview: true,
        }
    }
}

impl Settings {
    pub fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("ZipBox").join("settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(data) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&data) else {
            return Self::default();
        };
        if value.get("appearance").is_none() {
            if let Some(dark) = value.get("dark_mode").and_then(|value| value.as_bool()) {
                value["appearance"] =
                    serde_json::Value::String(if dark { "dark" } else { "light" }.to_string());
            }
        }
        serde_json::from_value(value).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(data) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, data);
        }
    }
}
