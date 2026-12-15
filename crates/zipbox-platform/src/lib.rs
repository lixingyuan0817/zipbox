use std::path::Path;

pub const SUPPORTS_FILE_ASSOCIATIONS: bool = cfg!(any(target_os = "macos", target_os = "windows"));
pub fn default_apps_hint() -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some(zipbox_i18n::tr(
            "点击格式右侧的「设为默认」。需要 Windows 确认时，请选择 ZipBox 并点击「始终」。",
        ))
    } else {
        None
    }
}
pub const PRIMARY_SHORTCUT_MODIFIER: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};
pub const MONO_FONT_FAMILY: &str = if cfg!(target_os = "macos") {
    "SF Mono"
} else if cfg!(target_os = "windows") {
    "Cascadia Mono"
} else {
    "JetBrains Mono"
};

pub const EXTENSIONS: &[&str] = &[
    "zip", "7z", "rar", "tar", "tgz", "tbz2", "tbz", "txz", "tzst", "gz", "bz2", "xz", "zst",
    "iso", "cab", "xar", "pkg", "001",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellExtraction {
    Here,
    InFolder,
}

impl ShellExtraction {
    const HERE_FLAG: &str = "--extract-here";
    const FOLDER_FLAG: &str = "--extract-to-folder";

    pub fn from_flag(flag: &str) -> Option<Self> {
        match flag {
            Self::HERE_FLAG => Some(Self::Here),
            Self::FOLDER_FLAG => Some(Self::InFolder),
            _ => None,
        }
    }

    pub const ALL: [Self; 2] = [Self::Here, Self::InFolder];

    pub fn label(self) -> &'static str {
        match self {
            Self::Here => zipbox_i18n::tr("解压到此处"),
            Self::InFolder => zipbox_i18n::tr("解压到同名文件夹"),
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            Self::Here => Self::HERE_FLAG,
            Self::InFolder => Self::FOLDER_FLAG,
        }
    }

    pub fn supports(path: &Path) -> bool {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMenuAction {
    Extract(ShellExtraction),
    CompressZip,
    Compress7z,
    Compress,
}

impl ShellMenuAction {
    const COMPRESS_ZIP_FLAG: &str = "--compress-zip";
    const COMPRESS_7Z_FLAG: &str = "--compress-7z";
    const COMPRESS_FLAG: &str = "--compress";

    pub const ALL: [Self; 5] = [
        Self::Extract(ShellExtraction::Here),
        Self::Extract(ShellExtraction::InFolder),
        Self::CompressZip,
        Self::Compress7z,
        Self::Compress,
    ];

    pub fn from_flag(flag: &str) -> Option<Self> {
        match flag {
            Self::COMPRESS_ZIP_FLAG => Some(Self::CompressZip),
            Self::COMPRESS_7Z_FLAG => Some(Self::Compress7z),
            Self::COMPRESS_FLAG => Some(Self::Compress),
            _ => ShellExtraction::from_flag(flag).map(Self::Extract),
        }
    }

    pub fn flag(self) -> &'static str {
        match self {
            Self::Extract(action) => action.flag(),
            Self::CompressZip => Self::COMPRESS_ZIP_FLAG,
            Self::Compress7z => Self::COMPRESS_7Z_FLAG,
            Self::Compress => Self::COMPRESS_FLAG,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Extract(action) => action.label(),
            Self::CompressZip => zipbox_i18n::tr("添加到 ZIP"),
            Self::Compress7z => zipbox_i18n::tr("添加到 7z"),
            Self::Compress => zipbox_i18n::tr("添加到压缩包"),
        }
    }

    pub fn is_compression(self) -> bool {
        matches!(self, Self::CompressZip | Self::Compress7z | Self::Compress)
    }

    pub fn supports(self, path: &Path) -> bool {
        match self {
            Self::Extract(_) => ShellExtraction::supports(path),
            Self::CompressZip | Self::Compress7z | Self::Compress => path
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_file() || metadata.is_dir()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShellMenuLocation {
    #[cfg(target_os = "macos")]
    QuickActions,
    #[cfg(target_os = "macos")]
    Services,
    #[cfg(target_os = "windows")]
    Explorer,
}

impl ShellMenuLocation {
    pub const ALL: &'static [Self] = &[
        #[cfg(target_os = "macos")]
        Self::QuickActions,
        #[cfg(target_os = "macos")]
        Self::Services,
        #[cfg(target_os = "windows")]
        Self::Explorer,
    ];

    pub fn section(self) -> (&'static str, &'static str, Option<&'static str>) {
        match self {
            #[cfg(target_os = "macos")]
            Self::QuickActions => (
                "shell-menu-finder-quick-actions",
                zipbox_i18n::tr("Finder 快速操作"),
                None,
            ),
            #[cfg(target_os = "macos")]
            Self::Services => (
                "shell-menu-finder-services",
                zipbox_i18n::tr("Finder 服务"),
                None,
            ),
            #[cfg(target_os = "windows")]
            Self::Explorer => (
                "shell-menu-explorer",
                zipbox_i18n::tr("资源管理器"),
                Some(zipbox_i18n::tr("Windows 11 可在「显示更多选项」中查看。")),
            ),
        }
    }
}

pub struct FormatAssociation {
    pub extension: &'static str,
    pub application: Option<String>,
    pub is_default: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    OpenSettings,
    OpenStaging,
    ToggleStaging,
    Quit,
}

pub enum InstanceClaim<G> {
    Primary(G),
    Forwarded,
}

pub const INSTANCE_MAX_REQUEST: usize = 1024 * 1024;

#[test]
fn shell_menu_flags_round_trip() {
    use ShellMenuAction::*;
    for (action, flag, compression) in [
        (Extract(ShellExtraction::Here), "--extract-here", false),
        (
            Extract(ShellExtraction::InFolder),
            "--extract-to-folder",
            false,
        ),
        (CompressZip, "--compress-zip", true),
        (Compress7z, "--compress-7z", true),
        (Compress, "--compress", true),
    ] {
        assert!(ShellMenuAction::ALL.contains(&action));
        assert_eq!(action.flag(), flag);
        assert_eq!(ShellMenuAction::from_flag(flag), Some(action));
        assert_eq!(action.is_compression(), compression);
    }
    assert_eq!(ShellMenuAction::from_flag("--compress-rar"), None);
}

/// Events produced by the system-wide monitor that backs the staging island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IslandDragEvent {
    /// A drag that carries files has started anywhere on the desktop.
    FileDragStarted,
    /// The pointer moved while a button is held. `eye_x`/`eye_y` are the
    /// normalized (-1..=1) cursor position relative to the island window center,
    /// so the island's pet can follow the pointer.
    PointerMoved {
        over_island: bool,
        eye_x: f32,
        eye_y: f32,
    },
    /// The left mouse button was released. `over_island` reports whether the
    /// cursor was over the staging island when it happened.
    PointerUp { over_island: bool },
}
