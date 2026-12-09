#![recursion_limit = "512"]
#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

mod app;
mod associations;
mod engine;
mod settings;
mod shelf;
mod theme;
mod ui;
mod util;

use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::{cell::RefCell, rc::Rc};

use gpui_kit::assets::AllAssets;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

use app::{
    CloseTab, DeleteSelection, EscapeAction, ExtendSelectionDown, ExtendSelectionUp, ExtractAction,
    FocusSearch, GoParent, MoveSelectionDown, MoveSelectionEnd, MoveSelectionHome, MoveSelectionUp,
    NewArchive, OpenFile, OpenSelection, QuickLookAction, QuitZipBox, SaveQuickLook,
    SelectAllFiles, SettingsAction, TogglePreview, ZipBoxApp,
};
use settings::AppearanceMode;

struct ConfigurationWindowHandle(AnyWindowHandle);
impl Global for ConfigurationWindowHandle {}

fn main() {
    let mut demo = false;
    let initial_paths: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .filter_map(|argument| {
            if argument == "--demo" {
                demo = true;
                None
            } else {
                let path = PathBuf::from(argument);
                path.is_file().then_some(path)
            }
        })
        .collect();
    let settings = settings::Settings::initialize();
    associations::initialize();
    let appearance = settings.appearance;

    let app = gpui_kit::application().with_assets(AllAssets);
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
                        cx.update(|cx| open_archive_window(paths, cx));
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
        gpui_kit::init(cx);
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
        #[cfg(target_os = "macos")]
        let initial_paths = {
            let mut paths = initial_paths;
            paths.extend(pending_open.borrow_mut().drain(..));
            *launched.borrow_mut() = Some(cx.to_async());
            paths
        };
        if demo {
            open_demo_window(initial_paths, cx);
        } else if initial_paths.is_empty() {
            open_configuration_window(cx);
        } else {
            open_archive_window(initial_paths, cx);
        }
        cx.activate(true);
    });
}

pub(crate) fn open_configuration_window(cx: &mut App) {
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

fn open_demo_window(paths: Vec<PathBuf>, cx: &mut App) {
    #[allow(unused_mut)]
    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(px(1220.0), px(780.0)),
            cx,
        )),
        window_min_size: Some(size(px(1080.0), px(680.0))),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some("zipbox".to_string()),
        ..TitleBar::window_options()
    };
    #[cfg(target_os = "linux")]
    {
        options.window_decorations = Some(WindowDecorations::Client);
    }
    gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| ZipBoxApp::new(window, cx));
        if !paths.is_empty() {
            view.update(cx, |this, cx| this.queue_open_paths(paths, window, cx));
        }
        view
    })
    .detach_and_log_err(cx);
}

pub(crate) fn open_archive_window(paths: Vec<PathBuf>, cx: &mut App) {
    for path in paths {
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
            show: !cfg!(target_os = "macos"),
            ..TitleBar::window_options()
        };
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(WindowDecorations::Client);
        }
        gpui_kit::open_window(options, cx, move |window, cx| {
            let view = cx.new(|cx| ZipBoxApp::new_archive_window(&path, window, cx));
            view.update(cx, |this, cx| this.queue_open_paths(vec![path], window, cx));
            #[cfg(target_os = "macos")]
            window.defer(cx, show_archive_window_animated);
            view
        })
        .detach_and_log_err(cx);
    }
}

#[cfg(target_os = "macos")]
fn show_archive_window_animated(window: &mut Window, cx: &mut App) {
    use objc2_app_kit::{
        NSAnimatablePropertyContainer, NSAnimationContext, NSView, NSWindowAnimationBehavior,
        NSWorkspace,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let native_window = HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| {
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return None;
            };
            // SAFETY: The AppKit handle refers to a live NSView on the main thread.
            let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            view.setNeedsDisplay(true);
            view.window()
        });
    let Some(native_window) = native_window else {
        window.activate_window();
        return;
    };
    let animate = !cx.reduce_motion()
        && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    let handle = Window::window_handle(window);
    cx.spawn(async move |cx| {
        if handle.update(cx, |_, _, _| ()).is_err() {
            return;
        }
        let frame = native_window.frame();
        let behavior = native_window.animationBehavior();
        native_window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        if animate {
            let mut origin = frame.origin;
            origin.y -= 10.0;
            native_window.setFrameOrigin(origin);
            native_window.setAlphaValue(0.0);
        }
        native_window.makeKeyAndOrderFront(None);
        native_window.setAnimationBehavior(behavior);
        if animate {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.24);
            let animator = native_window.animator();
            animator.setFrame_display(frame, true);
            animator.setAlphaValue(1.0);
            NSAnimationContext::endGrouping();
        }
    })
    .detach();
}

fn register_keys(cx: &mut App) {
    let context = Some("ZipBox");
    let mut bindings = vec![
        KeyBinding::new("ctrl-o", OpenFile, context),
        KeyBinding::new("ctrl-n", NewArchive, context),
        KeyBinding::new("ctrl-f", FocusSearch, context),
        KeyBinding::new("ctrl-e", ExtractAction, context),
        KeyBinding::new("ctrl-p", TogglePreview, context),
        KeyBinding::new("ctrl-w", CloseTab, context),
        KeyBinding::new("ctrl-,", SettingsAction, context),
        KeyBinding::new("escape", EscapeAction, context),
        KeyBinding::new("ctrl-q", QuitZipBox, context),
    ];
    #[cfg(target_os = "macos")]
    bindings.extend([
        KeyBinding::new("cmd-o", OpenFile, context),
        KeyBinding::new("cmd-n", NewArchive, context),
        KeyBinding::new("cmd-f", FocusSearch, context),
        KeyBinding::new("cmd-e", ExtractAction, context),
        KeyBinding::new("cmd-p", TogglePreview, context),
        KeyBinding::new("cmd-w", CloseTab, context),
        KeyBinding::new("cmd-,", SettingsAction, context),
        KeyBinding::new("cmd-q", QuitZipBox, context),
    ]);
    bindings.push(KeyBinding::new("ctrl-s", SaveQuickLook, Some("QuickLook")));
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
        KeyBinding::new("cmd-up", GoParent, list_context),
        KeyBinding::new("ctrl-up", GoParent, list_context),
        KeyBinding::new("cmd-down", OpenSelection, list_context),
        KeyBinding::new("ctrl-down", OpenSelection, list_context),
    ]);
    cx.bind_keys(bindings);
}
