#![recursion_limit = "512"]
#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

mod app;
mod engine;
mod settings;
mod shelf;
mod theme;
mod ui;
mod util;

use std::path::PathBuf;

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

fn main() {
    let initial_paths: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect();
    let settings = settings::Settings::load();
    let appearance = settings.appearance;

    let app = gpui_kit::application().with_assets(AllAssets);
    app.run(move |cx| {
        gpui_kit::init(cx);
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

        #[allow(unused_mut)]
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                None,
                size(px(1220.0), px(780.0)),
                cx,
            )),
            window_min_size: Some(size(px(1080.0), px(680.0))),
            window_background: window_background(),
            app_id: Some("zipbox".to_string()),
            ..TitleBar::window_options()
        };
        #[cfg(target_os = "linux")]
        {
            options.window_decorations = Some(WindowDecorations::Client);
        }

        let paths_for_window = initial_paths.clone();
        gpui_kit::open_window(options, cx, move |window, cx| {
            let view = cx.new(|cx| ZipBoxApp::new(window, cx));
            if !paths_for_window.is_empty() {
                let paths = paths_for_window.clone();
                view.update(cx, |this, cx| this.queue_open_paths(paths, window, cx));
            }
            view
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

fn window_background() -> WindowBackgroundAppearance {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        WindowBackgroundAppearance::Blurred
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        WindowBackgroundAppearance::Transparent
    }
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
