use std::future::Future;
use std::path::Path;

use gpui_kit::{App, BackgroundExecutor, Window};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as backend;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as backend;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod unsupported;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use unsupported as backend;

pub(crate) const SUPPORTS_FILE_ASSOCIATIONS: bool =
    cfg!(any(target_os = "macos", target_os = "windows"));
pub(crate) const DEFAULT_APPS_HINT: Option<&str> = if cfg!(target_os = "windows") {
    Some("点击格式右侧的「设为默认」。需要 Windows 确认时，请选择 ZipBox 并点击「始终」。")
} else {
    None
};
pub(crate) const SHOW_ARCHIVE_ON_CREATE: bool = !cfg!(target_os = "macos");
pub(crate) const PRIMARY_SHORTCUT_MODIFIER: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};
pub(crate) const MONO_FONT_FAMILY: &str = if cfg!(target_os = "macos") {
    "SF Mono"
} else if cfg!(target_os = "windows") {
    "Cascadia Mono"
} else {
    "JetBrains Mono"
};

pub(crate) const EXTENSIONS: &[&str] =
    &["zip", "7z", "rar", "tar", "tgz", "gz", "bz2", "xz", "zst"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShellExtraction {
    Here,
    InFolder,
}

impl ShellExtraction {
    const HERE_FLAG: &str = "--extract-here";
    const FOLDER_FLAG: &str = "--extract-to-folder";

    pub(crate) fn from_flag(flag: &str) -> Option<Self> {
        match flag {
            Self::HERE_FLAG => Some(Self::Here),
            Self::FOLDER_FLAG => Some(Self::InFolder),
            _ => None,
        }
    }

    pub(crate) const ALL: [Self; 2] = [Self::Here, Self::InFolder];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Here => "解压到此处",
            Self::InFolder => "解压到同名文件夹",
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn flag(self) -> &'static str {
        match self {
            Self::Here => Self::HERE_FLAG,
            Self::InFolder => Self::FOLDER_FLAG,
        }
    }

    pub(crate) fn supports(path: &Path) -> bool {
        path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    EXTENSIONS
                        .iter()
                        .any(|supported| supported.eq_ignore_ascii_case(ext))
                })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellMenuLocation {
    #[cfg(target_os = "macos")]
    QuickActions,
    #[cfg(target_os = "macos")]
    Services,
    #[cfg(target_os = "windows")]
    Explorer,
}

impl ShellMenuLocation {
    pub(crate) const ALL: &'static [Self] = &[
        #[cfg(target_os = "macos")]
        Self::QuickActions,
        #[cfg(target_os = "macos")]
        Self::Services,
        #[cfg(target_os = "windows")]
        Self::Explorer,
    ];

    pub(crate) fn section(self) -> (&'static str, &'static str, Option<&'static str>) {
        match self {
            #[cfg(target_os = "macos")]
            Self::QuickActions => ("shell-menu-finder-quick-actions", "Finder 快速操作", None),
            #[cfg(target_os = "macos")]
            Self::Services => ("shell-menu-finder-services", "Finder 服务", None),
            #[cfg(target_os = "windows")]
            Self::Explorer => (
                "shell-menu-explorer",
                "资源管理器",
                Some("Windows 11 可在「显示更多选项」中查看。"),
            ),
        }
    }
}

pub(crate) struct ShellMenuState {
    enabled: Vec<(ShellMenuLocation, ShellExtraction)>,
    pub error: Option<String>,
}

impl ShellMenuState {
    pub(crate) fn load() -> Self {
        let mut enabled = Vec::new();
        for &location in ShellMenuLocation::ALL {
            for action in ShellExtraction::ALL {
                if backend::context_menu_present(location, action) {
                    enabled.push((location, action));
                }
            }
        }
        Self {
            enabled,
            error: None,
        }
    }

    pub(crate) fn enabled(&self, location: ShellMenuLocation, action: ShellExtraction) -> bool {
        self.enabled.contains(&(location, action))
    }
}

pub(crate) struct FormatAssociation {
    pub extension: &'static str,
    pub application: Option<String>,
    pub is_default: bool,
}

pub(crate) struct AssociationState {
    pub registered: bool,
    pub formats: Vec<FormatAssociation>,
    pub error: Option<String>,
    pub pending: Option<&'static str>,
}

impl AssociationState {
    pub fn load() -> Self {
        Self {
            registered: backend::is_registered(),
            formats: EXTENSIONS
                .iter()
                .map(|extension| backend::format_status(extension))
                .collect(),
            error: None,
            pending: None,
        }
    }

    pub(crate) fn refresh_formats(&mut self) {
        for format in &mut self.formats {
            *format = backend::format_status(format.extension);
        }
    }
}

pub(crate) fn register() -> Result<(), String> {
    backend::register()
}

pub(crate) fn request_default(
    extension: &'static str,
    window: &Window,
) -> Result<impl Future<Output = Result<bool, String>> + use<>, String> {
    backend::request_default(extension, window)
}

pub(crate) async fn set_context_menu(
    location: ShellMenuLocation,
    action: ShellExtraction,
    enabled: bool,
    executor: &BackgroundExecutor,
) -> Result<(), String> {
    backend::set_context_menu(location, action, enabled, executor).await
}

pub(crate) fn open_default_apps() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return windows::open_default_apps();
    #[cfg(not(target_os = "windows"))]
    Err("当前平台请通过系统文件管理器设置默认打开方式。".to_string())
}

pub(crate) fn initialize_window(_window: &mut Window) {
    #[cfg(target_os = "macos")]
    _window.set_native_titlebar_visibility(false);
}

pub(crate) fn titlebar_double_click(_window: &mut Window) {
    #[cfg(target_os = "macos")]
    _window.titlebar_double_click();
    #[cfg(target_os = "linux")]
    _window.zoom_window();
}

pub(crate) fn show_archive_window(_window: &mut Window, _cx: &mut App) {
    #[cfg(target_os = "macos")]
    _window.defer(_cx, macos::show_archive_window_animated);
}

pub(crate) fn reveal_in_file_manager(path: &Path) {
    backend::reveal_in_file_manager(path);
}

pub(crate) fn open_in_file_manager(path: &Path) {
    let target = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let _ = open::that(target);
}

#[cfg(test)]
mod tests {
    use zipbox_engine::ArchiveFormat;

    use super::EXTENSIONS;

    #[test]
    fn registered_extensions_are_supported_by_the_engine_and_macos_bundle() {
        let plist = include_str!("../../packaging/Info.plist");
        for extension in EXTENSIONS {
            assert!(
                ArchiveFormat::from_name(&format!("archive.{extension}")).is_some(),
                "{extension}"
            );
            assert!(
                plist.contains(&format!("<string>{extension}</string>")),
                "{extension}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn declared_types_are_present_in_the_macos_bundle() {
        let plist = include_str!("../../packaging/Info.plist");
        for (extension, identifier) in super::macos::DECLARED_TYPES {
            assert!(EXTENSIONS.contains(extension), "{extension}");
            assert!(
                plist.contains(&format!("<string>{extension}</string>")),
                "{extension}"
            );
            assert!(
                plist.contains(&format!("<string>{identifier}</string>")),
                "{identifier}"
            );
        }
    }
}
