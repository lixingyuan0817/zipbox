use std::future::Future;
use std::path::Path;

use gpui_kit::{App, BackgroundExecutor, Window};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use raw_window_handle::HasWindowHandle;
#[cfg(target_os = "macos")]
use zipbox_platform_macos as backend;
#[cfg(target_os = "windows")]
use zipbox_platform_windows as backend;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod unsupported;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use unsupported as backend;

pub(crate) use backend::{
    InstanceGuard, TrayHandle, autostart_status, claim_instance, launched_at_login, set_autostart,
    start_tray,
};
pub(crate) use zipbox_platform::{
    EXTENSIONS, FormatAssociation, INSTANCE_MAX_REQUEST, InstanceClaim, IslandDragEvent,
    MONO_FONT_FAMILY, PRIMARY_SHORTCUT_MODIFIER, SUPPORTS_FILE_ASSOCIATIONS, ShellExtraction,
    ShellMenuAction, ShellMenuLocation, TrayAction, default_apps_hint,
};

pub(crate) const SHOW_ARCHIVE_ON_CREATE: bool = !cfg!(target_os = "macos");

pub(crate) struct ShellMenuState {
    enabled: Vec<(ShellMenuLocation, ShellMenuAction)>,
    pub error: Option<String>,
}

impl ShellMenuState {
    pub(crate) fn load() -> Self {
        let mut enabled = Vec::new();
        for &location in ShellMenuLocation::ALL {
            for action in ShellMenuAction::ALL {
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

    pub(crate) fn enabled(&self, location: ShellMenuLocation, action: ShellMenuAction) -> bool {
        self.enabled.contains(&(location, action))
    }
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
    _window: &Window,
) -> Result<impl Future<Output = Result<bool, String>> + use<>, String> {
    #[cfg(target_os = "macos")]
    return backend::request_default(extension);
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::RawWindowHandle;

        let parent = HasWindowHandle::window_handle(_window)
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            })
            .unwrap_or(0);
        backend::request_default(extension, parent)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    backend::request_default(extension, _window)
}

pub(crate) async fn set_context_menu(
    location: ShellMenuLocation,
    action: ShellMenuAction,
    enabled: bool,
    _executor: &BackgroundExecutor,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::set_context_menu(location, action, enabled, |delay| _executor.timer(delay))
        .await;
    #[cfg(target_os = "windows")]
    return backend::set_context_menu(location, action, enabled);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    backend::set_context_menu(location, action, enabled, _executor).await
}

pub(crate) fn upgrade_context_menu() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return backend::upgrade_context_menu();
    #[cfg(not(target_os = "windows"))]
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) use backend::compression_command_paths;

pub(crate) fn open_default_apps() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return backend::open_default_apps();
    #[cfg(not(target_os = "windows"))]
    Err(zipbox_i18n::tr("当前平台请通过系统文件管理器设置默认打开方式。").to_string())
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
    _window.defer(_cx, |window, cx| {
        let native_window = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(backend::ArchiveWindow::from_handle);
        let Some(native_window) = native_window else {
            window.activate_window();
            return;
        };
        let animate = !cx.reduce_motion();
        let handle = Window::window_handle(window);
        cx.spawn(async move |cx| {
            if handle.update(cx, |_, _, _| ()).is_ok() {
                native_window.show(animate);
            }
        })
        .detach();
    });
}

#[cfg(target_os = "windows")]
fn island_handle(window: &Window) -> Option<isize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn island_handle(window: &Window) -> Option<usize> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        raw_window_handle::RawWindowHandle::AppKit(handle) => {
            Some(handle.ns_view.as_ptr() as usize)
        }
        _ => None,
    }
}

pub(crate) fn island_attach(window: &Window, feeding: bool) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Some(handle) = island_handle(window) {
        backend::attach_island(handle, feeding);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, feeding);
    }
}

pub(crate) fn island_present(window: &Window, feeding: bool, on_cursor_monitor: bool) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Some(handle) = island_handle(window) {
        #[cfg(target_os = "windows")]
        backend::present_island(
            handle,
            feeding,
            on_cursor_monitor,
            (crate::staging::FEED_WIDTH, crate::staging::FEED_HEIGHT),
        );
        #[cfg(target_os = "macos")]
        backend::present_island(handle, feeding, on_cursor_monitor);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (window, feeding, on_cursor_monitor);
    }
}

pub(crate) fn prepare_island_morph(
    source: gpui_kit::AnyWindowHandle,
    target: gpui_kit::AnyWindowHandle,
    cx: &mut App,
) -> Option<(
    gpui_kit::Bounds<gpui_kit::Pixels>,
    gpui_kit::Bounds<gpui_kit::Pixels>,
)> {
    #[cfg(target_os = "macos")]
    {
        use gpui_kit::{Bounds, point, px, size};
        let source = source
            .update(cx, |_, window, _| island_handle(window))
            .ok()
            .flatten()?;
        let target = target
            .update(cx, |_, window, _| island_handle(window))
            .ok()
            .flatten()?;
        let (from, to) = backend::prepare_island_morph(source, target)?;
        let bounds = |[x, y, width, height]: [f32; 4]| {
            Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
        };
        Some((bounds(from), bounds(to)))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (source, target, cx);
        None
    }
}

pub(crate) fn island_hide(window: &Window) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Some(handle) = island_handle(window) {
        backend::hide_island(handle);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = window;
    }
}

pub(crate) fn start_island_drag_monitor(
    callback: Box<dyn Fn(IslandDragEvent) + Send + Sync>,
) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    return backend::start_drag_monitor(callback);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = callback;
        Err(zipbox_i18n::tr("当前平台暂不支持全局拖动监听").to_string())
    }
}

pub(crate) fn autostart_pending_approval() -> bool {
    #[cfg(target_os = "macos")]
    {
        backend::autostart_pending_approval()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub(crate) fn stop_island_drag_monitor() {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    backend::stop_drag_monitor();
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

pub(crate) fn open_path(path: &Path) -> Result<(), String> {
    open::that(path)
        .map_err(|error| zipbox_i18n::tf("无法用默认应用打开：{}", &[&(error).to_string()[..]]))
}

pub(crate) fn system_language() -> zipbox_i18n::Language {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        backend::system_language()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let locale = std::env::var("LANG")
            .or_else(|_| std::env::var("LC_ALL"))
            .ok();
        zipbox_i18n::Language::from_locale(locale.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use zipbox_engine::ArchiveFormat;

    use super::EXTENSIONS;

    #[test]
    fn registered_extensions_are_supported_by_the_engine_and_macos_bundle() {
        let plist = include_str!("../../packaging/Info.plist");
        for extension in EXTENSIONS {
            let filename = if *extension == "001" {
                "archive.zip.001".to_owned()
            } else {
                format!("archive.{extension}")
            };
            assert!(ArchiveFormat::from_name(&filename).is_some(), "{extension}");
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
        for (extension, identifier) in super::backend::DECLARED_TYPES {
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
