#![recursion_limit = "512"]
#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

mod app;
mod desktop;
mod platform;
mod settings;
mod staging;
mod theme;
mod ui;
mod util;

use std::borrow::Cow;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::{cell::RefCell, rc::Rc};

use gpui_kit::assets::AllAssets;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

struct ZipBoxAssets;

impl AssetSource for ZipBoxAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "app-icon.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/AppIcon.png"))));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}

use app::{
    CloseTab, DeleteSelection, EscapeAction, ExtendSelectionDown, ExtendSelectionUp, ExtractAction,
    FocusSearch, GoParent, MoveSelectionDown, MoveSelectionEnd, MoveSelectionHome, MoveSelectionUp,
    NewFolderShortcut, OpenArchiveShortcut, OpenSelection, QuickLookAction, QuitZipBox,
    RenameSelection, SaveQuickLook, SelectAllFiles, SettingsAction, UndoEdit, ZipBoxApp,
};
use platform::{ShellExtraction, ShellMenuAction};
use settings::AppearanceMode;

struct ConfigurationWindowHandle(AnyWindowHandle);
impl Global for ConfigurationWindowHandle {}

#[allow(dead_code)]
struct WindowClosedSubscription(Subscription);
impl Global for WindowClosedSubscription {}

fn main() {
    let arguments = std::env::args_os().skip(1).peekable();
    #[cfg(target_os = "windows")]
    let arguments = {
        let mut arguments = arguments;
        match platform::compression_command_paths(arguments.peek().map(|flag| flag.as_os_str())) {
            Some(Ok((action, paths))) => std::iter::once(action.flag().into())
                .chain(paths.into_iter().map(PathBuf::into_os_string))
                .collect::<Vec<_>>(),
            Some(Err(error)) => {
                eprintln!(
                    "{}",
                    zipbox_i18n::tf("无法接收资源管理器的选中项：{}", &[&error.to_string()])
                );
                return;
            }
            None => arguments.collect(),
        }
        .into_iter()
        .peekable()
    };
    let mut arguments = arguments;
    let background = arguments.peek().is_some_and(|flag| flag == "--background");
    if background {
        arguments.next();
    }
    let action = arguments
        .peek()
        .and_then(|arg| arg.to_str())
        .and_then(ShellMenuAction::from_flag);
    if action.is_some() {
        arguments.next();
    }
    let initial_paths: Vec<PathBuf> = arguments
        .map(PathBuf::from)
        .filter_map(|path| std::path::absolute(path).ok())
        .filter(|path| match action {
            Some(action) => action.supports(path),
            None => path.is_file(),
        })
        .collect();
    if let Some(action) = action
        && initial_paths.is_empty()
    {
        eprintln!(
            "{}",
            zipbox_i18n::tf("{}：没有有效的选中项。", &[action.label()])
        );
        return;
    }
    let request = desktop::LaunchRequest::new(background, action, &initial_paths);
    let instance = match desktop::ResidentInstance::claim(&request) {
        Ok(Some(instance)) => instance,
        Ok(None) => return,
        Err(error) => {
            eprintln!(
                "{}",
                zipbox_i18n::tf("无法启动 ZipBox：{}", &[&error.to_string()])
            );
            return;
        }
    };
    let settings = settings::Settings::load();
    zipbox_i18n::set_language(settings.language.resolve(platform::system_language()));
    let appearance = settings.appearance;

    let app = gpui_kit::application().with_assets(ZipBoxAssets);
    #[cfg(target_os = "macos")]
    let (pending_open, launched) = {
        let pending_open = Rc::new(RefCell::new(Vec::<PathBuf>::new()));
        let launched = Rc::new(RefCell::new(None::<AsyncApp>));
        app.on_open_urls({
            let pending_open = pending_open.clone();
            let launched = launched.clone();
            move |urls| {
                let paths: Vec<_> = urls
                    .iter()
                    .filter_map(|url| url::Url::parse(url).ok()?.to_file_path().ok())
                    .collect();
                if paths.is_empty() {
                    return;
                }
                if let Some(cx) = launched.borrow().as_ref() {
                    cx.spawn(async move |cx| {
                        cx.update(|cx| {
                            open_archive_window(paths, cx);
                            cx.activate(true);
                        });
                    })
                    .detach();
                } else {
                    pending_open.borrow_mut().extend(paths);
                }
            }
        });
        app.on_reopen(|cx| {
            open_configuration_window(cx);
            cx.activate(true);
        });
        (pending_open, launched)
    };
    app.run(move |cx| {
        let launched_at_login = platform::launched_at_login();
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        cx.set_activation_policy(ActivationPolicy::Accessory);
        cx.set_global(settings);
        cx.set_window_appearance(match appearance {
            AppearanceMode::System => None,
            AppearanceMode::Light => Some(WindowAppearance::Light),
            AppearanceMode::Dark => Some(WindowAppearance::Dark),
        });
        let system_dark = matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        theme::apply(cx, appearance.resolve_dark(system_dark));
        register_keys(cx);
        staging::init(cx);
        cx.set_quit_mode(QuitMode::Explicit);
        desktop::init(cx);
        instance.receive(cx);
        let window_closed = cx.on_window_closed(staging::on_window_closed);
        cx.set_global(WindowClosedSubscription(window_closed));
        #[cfg(target_os = "macos")]
        let initial_paths = {
            let mut paths = initial_paths;
            paths.extend(pending_open.borrow_mut().drain(..));
            *launched.borrow_mut() = Some(cx.to_async());
            paths
        };
        let background = (background || launched_at_login) && desktop::resident(cx);
        dispatch_launch(action, initial_paths, background, cx);
    });
}

pub(crate) fn dispatch_launch(
    action: Option<ShellMenuAction>,
    paths: Vec<PathBuf>,
    background: bool,
    cx: &mut App,
) {
    if paths.is_empty() {
        if background {
            return;
        }
        open_configuration_window(cx);
    } else {
        match action {
            Some(ShellMenuAction::CompressZip) => {
                open_compression_window(paths, Some(zipbox_engine::CreateFormat::Zip), cx);
            }
            Some(ShellMenuAction::Compress7z) => {
                open_compression_window(paths, Some(zipbox_engine::CreateFormat::SevenZ), cx);
            }
            Some(ShellMenuAction::Compress) => open_compression_window(paths, None, cx),
            Some(ShellMenuAction::Extract(extraction)) => {
                open_archive_windows(paths, Some(extraction), cx);
            }
            None => open_archive_windows(paths, None, cx),
        }
    }
    cx.activate(true);
}

pub(crate) fn open_compression_window(
    paths: Vec<PathBuf>,
    quick_format: Option<zipbox_engine::CreateFormat>,
    cx: &mut App,
) {
    let height = if quick_format.is_none() { 620.0 } else { 240.0 };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(px(640.0), px(height)),
            cx,
        )),
        window_min_size: Some(size(px(540.0), px(220.0))),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some("zipbox".to_string()),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title(zipbox_i18n::tr("添加到压缩包"));
        let view = cx
            .new(|cx| ZipBoxApp::new_compression_window(paths, quick_format.is_none(), window, cx));
        if let Some(format) = quick_format {
            view.update(cx, |view, cx| {
                view.start_quick_compression(format, window, cx)
            });
        }
        view
    })
    .detach_and_log_err(cx);
}

pub(crate) fn open_configuration_window(cx: &mut App) {
    desktop::refresh_autostart(cx);
    let existing = cx
        .try_global::<ConfigurationWindowHandle>()
        .map(|state| state.0);
    if let Some(handle) = existing
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    #[allow(unused_mut)]
    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(800.0), px(640.0)), cx)),
        window_min_size: Some(size(px(680.0), px(480.0))),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some("zipbox".to_string()),
        ..TitleBar::window_options()
    };
    #[cfg(target_os = "linux")]
    {
        options.window_decorations = Some(WindowDecorations::Client);
    }
    gpui_kit::open_window(options, cx, |window, cx| {
        cx.set_global(ConfigurationWindowHandle(window.window_handle()));
        window.set_window_title("ZipBox");
        cx.new(|cx| ZipBoxApp::new_configuration_window(window, cx))
    })
    .detach_and_log_err(cx);
}

pub(crate) fn open_archive_window(paths: Vec<PathBuf>, cx: &mut App) {
    open_archive_windows(paths, None, cx);
}

fn open_archive_windows(paths: Vec<PathBuf>, extraction: Option<ShellExtraction>, cx: &mut App) {
    let mut opened = std::collections::HashSet::new();
    for path in paths {
        let path = zipbox_engine::first_volume_path(&path).unwrap_or(path);
        if !opened.insert(path.clone()) {
            continue;
        }
        #[allow(unused_mut)]
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1080.0), px(700.0)),
                cx,
            )),
            window_min_size: Some(size(px(900.0), px(520.0))),
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("zipbox".to_string()),
            show: platform::SHOW_ARCHIVE_ON_CREATE,
            ..TitleBar::window_options()
        };
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(WindowDecorations::Client);
        }
        gpui_kit::open_window(options, cx, move |window, cx| {
            let view = cx.new(|cx| ZipBoxApp::new_archive_window(&path, extraction, window, cx));
            view.update(cx, |this, cx| this.queue_open_paths(vec![path], window, cx));
            platform::show_archive_window(window, cx);
            view
        })
        .detach_and_log_err(cx);
    }
}

fn open_island_window(
    presentation: staging::IslandPresentation,
    show_panel: bool,
    cx: &mut App,
) -> Task<Result<AnyWindowHandle>> {
    let feeding = presentation == staging::IslandPresentation::Feeding;
    let options = if feeding {
        let window_size = size(px(staging::FEED_WIDTH), px(staging::FEED_HEIGHT));
        let bounds = cx
            .displays()
            .first()
            .map(|display| {
                let visible = display.visible_bounds();
                let x = visible.origin.x + (visible.size.width - px(staging::FEED_WIDTH)) / 2.0;
                let y = visible.origin.y + px(staging::TOP_MARGIN);
                WindowBounds::Windowed(Bounds::new(point(x, y), window_size))
            })
            .unwrap_or_else(|| WindowBounds::centered(None, window_size, cx));
        WindowOptions {
            window_bounds: Some(bounds),
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            focus: false,
            show: false,
            is_resizable: false,
            is_movable: false,
            is_minimizable: false,
            titlebar: None,
            app_id: Some("zipbox".to_string()),
            ..Default::default()
        }
    } else {
        WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(staging::PANEL_WIDTH), px(staging::PANEL_HEIGHT)),
                cx,
            )),
            window_min_size: Some(size(px(staging::PANEL_WIDTH), px(staging::PANEL_HEIGHT))),
            window_background: WindowBackgroundAppearance::Opaque,
            show: show_panel,
            focus: show_panel,
            app_id: Some("zipbox".to_string()),
            ..TitleBar::window_options()
        }
    };
    let task = cx.open_window(options, move |window, cx| {
        if !feeding {
            platform::initialize_window(window);
            window.set_window_title(zipbox_i18n::tr("暂存区"));
            window.on_window_should_close(cx, |_, cx| {
                staging::request_close(cx);
                false
            });
        }
        let view = cx.new(|cx| ui::island::IslandView::new(window, feeding, cx));
        cx.new(|cx| {
            let root = gpui_kit::base::Root::new(view, window, cx);
            if feeding {
                root.bg(transparent_black())
            } else {
                root
            }
        })
    });
    cx.spawn(async move |_| task.await.map(Into::into))
}

fn register_keys(cx: &mut App) {
    let context = Some("ZipBox");
    let mut bindings = vec![
        KeyBinding::new("ctrl-f", FocusSearch, context),
        KeyBinding::new("ctrl-e", ExtractAction, context),
        KeyBinding::new("ctrl-w", CloseTab, context),
        KeyBinding::new("ctrl-,", SettingsAction, context),
        KeyBinding::new("escape", EscapeAction, context),
        KeyBinding::new("ctrl-q", QuitZipBox, context),
    ];
    #[cfg(target_os = "macos")]
    bindings.extend([
        KeyBinding::new("cmd-f", FocusSearch, context),
        KeyBinding::new("cmd-e", ExtractAction, context),
        KeyBinding::new("cmd-w", CloseTab, context),
        KeyBinding::new("cmd-,", SettingsAction, context),
        KeyBinding::new("cmd-q", QuitZipBox, context),
    ]);
    bindings.extend([
        KeyBinding::new("ctrl-s", SaveQuickLook, Some("QuickLook")),
        KeyBinding::new("escape", EscapeAction, Some("QuickLook")),
        KeyBinding::new("escape", EscapeAction, Some("ArchiveDialog")),
        KeyBinding::new("escape", EscapeAction, Some("FilePicker")),
    ]);
    #[cfg(target_os = "macos")]
    bindings.push(KeyBinding::new("cmd-s", SaveQuickLook, Some("QuickLook")));
    let list_context = Some("FileList");
    bindings.extend([
        KeyBinding::new("up", MoveSelectionUp, list_context),
        KeyBinding::new("down", MoveSelectionDown, list_context),
        KeyBinding::new("home", MoveSelectionHome, list_context),
        KeyBinding::new("end", MoveSelectionEnd, list_context),
        KeyBinding::new("shift-up", ExtendSelectionUp, list_context),
        KeyBinding::new("shift-down", ExtendSelectionDown, list_context),
        KeyBinding::new("space", QuickLookAction, list_context),
        KeyBinding::new("enter", OpenSelection, list_context),
        KeyBinding::new("cmd-a", SelectAllFiles, list_context),
        KeyBinding::new("ctrl-a", SelectAllFiles, list_context),
        KeyBinding::new("delete", DeleteSelection, list_context),
        KeyBinding::new("backspace", DeleteSelection, list_context),
        KeyBinding::new("f2", RenameSelection, list_context),
        KeyBinding::new("cmd-z", UndoEdit, list_context),
        KeyBinding::new("ctrl-z", UndoEdit, list_context),
        KeyBinding::new("cmd-shift-n", NewFolderShortcut, list_context),
        KeyBinding::new("ctrl-shift-n", NewFolderShortcut, list_context),
        KeyBinding::new("cmd-up", GoParent, list_context),
        KeyBinding::new("ctrl-up", GoParent, list_context),
        KeyBinding::new("cmd-down", OpenSelection, list_context),
        KeyBinding::new("ctrl-down", OpenSelection, list_context),
    ]);
    bindings.extend([
        KeyBinding::new("cmd-o", OpenArchiveShortcut, context),
        KeyBinding::new("ctrl-o", OpenArchiveShortcut, context),
    ]);
    cx.bind_keys(bindings);
}
