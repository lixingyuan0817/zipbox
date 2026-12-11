use std::path::Path;

use gpui_kit::{BackgroundExecutor, Window};

use super::{FormatAssociation, ShellExtraction, ShellMenuLocation};

pub(super) fn is_registered() -> bool {
    false
}

pub(super) fn register() -> Result<(), String> {
    Err("当前平台请通过系统文件管理器设置默认打开方式。".to_string())
}

pub(super) fn format_status(extension: &'static str) -> FormatAssociation {
    FormatAssociation {
        extension,
        application: None,
        is_default: false,
    }
}

pub(super) fn request_default(
    _extension: &'static str,
    _window: &Window,
) -> Result<std::future::Ready<Result<bool, String>>, String> {
    Err("当前平台请通过系统文件管理器设置默认打开方式。".to_string())
}

pub(super) fn context_menu_present(location: ShellMenuLocation, _action: ShellExtraction) -> bool {
    match location {}
}

pub(super) async fn set_context_menu(
    location: ShellMenuLocation,
    _action: ShellExtraction,
    _enabled: bool,
    _executor: &BackgroundExecutor,
) -> Result<(), String> {
    match location {}
}

pub(super) fn reveal_in_file_manager(_path: &Path) {
    #[cfg(unix)]
    {
        let parent = _path.parent().unwrap_or(_path);
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}
