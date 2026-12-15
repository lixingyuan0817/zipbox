use std::ffi::OsString;
use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use gpui_kit::{App, Global, Subscription};
use serde::{Deserialize, Serialize};

use crate::platform::{
    self, InstanceClaim, InstanceGuard, ShellMenuAction, TrayAction, TrayHandle,
};
use crate::settings::Settings;
use crate::staging;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LaunchRequest {
    background: bool,
    action: Option<String>,
    paths: Vec<Vec<u8>>,
}

impl LaunchRequest {
    pub fn new(background: bool, action: Option<ShellMenuAction>, paths: &[PathBuf]) -> Self {
        Self {
            background,
            action: action.map(|action| action.flag().to_owned()),
            paths: paths.iter().map(|path| encode_path(path)).collect(),
        }
    }

    fn dispatch(self, cx: &mut App) {
        let action = match self.action.as_deref() {
            Some(flag) => match ShellMenuAction::from_flag(flag) {
                Some(action) => Some(action),
                None => return,
            },
            None => None,
        };
        let paths = self
            .paths
            .into_iter()
            .filter_map(decode_path)
            .filter(|path| {
                path.is_absolute()
                    && match action {
                        Some(action) => action.supports(path),
                        None => path.is_file(),
                    }
            })
            .collect::<Vec<_>>();
        if action.is_some() && paths.is_empty() {
            return;
        }
        crate::dispatch_launch(action, paths, self.background, cx);
    }
}

#[cfg(unix)]
fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt as _;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn decode_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt as _;
    (!bytes.contains(&0)).then(|| PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(windows)]
fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt as _;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn decode_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .collect::<Vec<_>>();
    (!units.contains(&0)).then(|| PathBuf::from(OsString::from_wide(&units)))
}

pub(crate) struct ResidentInstance {
    _guard: InstanceGuard,
    requests: futures::channel::mpsc::UnboundedReceiver<Vec<u8>>,
}

impl ResidentInstance {
    pub fn claim(request: &LaunchRequest) -> Result<Option<Self>, String> {
        let bytes = serde_json::to_vec(request).map_err(|error| error.to_string())?;
        if bytes.len() > platform::INSTANCE_MAX_REQUEST {
            return Err(zipbox_i18n::tr("选中的文件数量过多，无法转发给 ZipBox").to_string());
        }
        let (sender, requests) = futures::channel::mpsc::unbounded();
        match platform::claim_instance(
            &bytes,
            Box::new(move |bytes| {
                let _ = sender.unbounded_send(bytes);
            }),
        )? {
            InstanceClaim::Primary(guard) => Ok(Some(Self {
                _guard: guard,
                requests,
            })),
            InstanceClaim::Forwarded => Ok(None),
        }
    }

    pub fn receive(self, cx: &mut App) {
        let Self {
            _guard,
            mut requests,
        } = self;
        cx.set_global(InstanceLifetime(Some(_guard)));
        cx.spawn(async move |cx| {
            while let Some(bytes) = requests.next().await {
                if let Ok(request) = serde_json::from_slice::<LaunchRequest>(&bytes) {
                    cx.update(|cx| request.dispatch(cx));
                }
            }
        })
        .detach();
    }
}

struct InstanceLifetime(Option<InstanceGuard>);
impl Global for InstanceLifetime {}

pub(crate) struct DesktopState {
    tray: Option<TrayHandle>,
    pub autostart: Result<bool, String>,
    pub autostart_pending: bool,
    pub error: Option<String>,
    _quit: Subscription,
}
impl Global for DesktopState {}

pub(crate) fn init(cx: &mut App) {
    let monitor_requested = cx.global::<Settings>().staging_monitor;
    let mut error = None;
    if monitor_requested && let Err(reason) = staging::set_monitor(true, cx) {
        error = Some(reason);
    }
    let (sender, mut receiver) = futures::channel::mpsc::unbounded();
    let tray = match platform::start_tray(
        staging::enabled(cx),
        Box::new(move |action| {
            let _ = sender.unbounded_send(action);
        }),
    ) {
        Ok(tray) => Some(tray),
        Err(reason) => {
            error = Some(reason);
            None
        }
    };
    let quit = cx.on_app_quit(|cx| {
        platform::stop_island_drag_monitor();
        cx.global_mut::<DesktopState>().tray.take();
        cx.global_mut::<InstanceLifetime>().0.take();
        staging::shutdown(cx);
        futures::future::ready(())
    });
    cx.set_global(DesktopState {
        tray,
        autostart: platform::autostart_status(),
        autostart_pending: platform::autostart_pending_approval(),
        error,
        _quit: quit,
    });
    cx.spawn(async move |cx| {
        while let Some(action) = receiver.next().await {
            cx.update(|cx| match action {
                TrayAction::OpenSettings => {
                    crate::open_configuration_window(cx);
                    cx.activate(true);
                }
                TrayAction::OpenStaging => {
                    staging::open_panel(cx);
                    cx.activate(true);
                }
                TrayAction::ToggleStaging => {
                    let enabled = !staging::enabled(cx);
                    set_monitor(enabled, cx);
                }
                TrayAction::Quit => cx.quit(),
            });
        }
    })
    .detach();
}

pub(crate) fn resident(cx: &App) -> bool {
    cx.try_global::<DesktopState>()
        .is_some_and(|state| state.tray.is_some())
}

pub(crate) fn refresh_autostart(cx: &mut App) {
    if cx.try_global::<DesktopState>().is_some() {
        let state = cx.global_mut::<DesktopState>();
        state.autostart = platform::autostart_status();
        state.autostart_pending = platform::autostart_pending_approval();
    }
}

pub(crate) fn set_autostart(enabled: bool, cx: &mut App) {
    let result = platform::set_autostart(enabled);
    let status = platform::autostart_status();
    let state = cx.global_mut::<DesktopState>();
    state.autostart = status;
    state.autostart_pending = platform::autostart_pending_approval();
    state.error = result.err();
}

pub(crate) fn set_monitor(enabled: bool, cx: &mut App) {
    let result = staging::set_monitor(enabled, cx).and_then(|()| {
        let mut settings = cx.global::<Settings>().clone();
        settings.staging_monitor = enabled;
        let result = settings.try_save().map_err(|error| {
            zipbox_i18n::tf("无法保存拖拽监听设置：{}", &[&(error).to_string()[..]])
        });
        cx.set_global(settings);
        result
    });
    let enabled = staging::enabled(cx);
    let state = cx.global_mut::<DesktopState>();
    if let Some(tray) = &state.tray {
        tray.set_staging_enabled(enabled);
    }
    state.error = result.err();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_paths_preserve_native_path_encoding() {
        let path = std::env::temp_dir().join("文件 with spaces.zip");
        assert_eq!(decode_path(encode_path(&path)), Some(path));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt as _;
            let path = PathBuf::from(OsString::from_vec(vec![b'/', b't', 0xff]));
            assert_eq!(decode_path(encode_path(&path)), Some(path));
        }
    }
}
