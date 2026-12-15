use std::path::Path;

use gpui_kit::{BackgroundExecutor, Window};

use super::{FormatAssociation, InstanceClaim, ShellMenuAction, ShellMenuLocation, TrayAction};

pub struct InstanceGuard;
pub struct TrayHandle;

impl TrayHandle {
    pub fn set_staging_enabled(&self, _enabled: bool) {}
}

pub fn claim_instance(
    _request: &[u8],
    _callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> Result<InstanceClaim<InstanceGuard>, String> {
    Ok(InstanceClaim::Primary(InstanceGuard))
}

pub fn start_tray(
    _enabled: bool,
    _callback: Box<dyn Fn(TrayAction) + Send + Sync>,
) -> Result<TrayHandle, String> {
    Err(zipbox_i18n::tr("当前平台不支持系统托盘").to_string())
}

pub fn launched_at_login() -> bool {
    false
}

pub fn autostart_status() -> Result<bool, String> {
    Err(zipbox_i18n::tr("当前平台不支持登录时启动").to_string())
}

pub fn set_autostart(_enabled: bool) -> Result<(), String> {
    autostart_status().map(|_| ())
}

pub(super) fn is_registered() -> bool {
    false
}

pub(super) fn register() -> Result<(), String> {
    Err(zipbox_i18n::tr("当前平台请通过系统文件管理器设置默认打开方式。").to_string())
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
    Err(zipbox_i18n::tr("当前平台请通过系统文件管理器设置默认打开方式。").to_string())
}

pub(super) fn context_menu_present(location: ShellMenuLocation, _action: ShellMenuAction) -> bool {
    match location {}
}

pub(super) async fn set_context_menu(
    location: ShellMenuLocation,
    _action: ShellMenuAction,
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
