use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{FocusTrapElement as _, spring};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    progress::Progress,
    spinner::Spinner,
    switch::Switch,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::*;
use crate::engine::{
    ArchiveEntry, CompressionLevel, CreateFormat, OverwriteMode, PreviewPayload, ZipMethod,
};
use crate::settings::AppearanceMode;
use crate::theme::Palette;
use crate::util::*;

mod archive_window;
mod association_view;
mod components;
mod configuration_window;
mod shelf_view;
use components::*;

const POWER_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2v10"/><path d="M18.36 6.64a9 9 0 1 1-12.73 0"/></svg>"#;
const ROW_HEIGHT: f32 = 40.0;
const LIST_ROW_PADDING: f32 = 6.0;
const LIST_ROW_MARGIN: f32 = 1.0;
const COL_LOCK: f32 = 16.0;
const COL_SIZE: f32 = 88.0;
const COL_PACKED: f32 = 84.0;
const COL_MODIFIED: f32 = 122.0;
const COL_RATIO: f32 = 54.0;
const WORKSPACE_PADDING: f32 = 12.0;
const PANE_GAP: f32 = 12.0;
const WINDOW_CAPSULE_RIGHT: f32 = 6.0;
const WINDOW_CAPSULE_WIDTH: f32 = 98.0;
const WINDOW_CAPSULE_TOP: f32 = 4.0;
const WINDOW_CAPSULE_HEIGHT: f32 = 32.0;
const SIDEBAR_WIDTH: f32 = 228.0;
const PREVIEW_WIDTH: f32 = 324.0;

pub(crate) fn pointer_over_window_controls(window: &Window) -> bool {
    let position = window.mouse_position();
    let window_width = window.viewport_size().width;
    let left_edge = window_width - px(WINDOW_CAPSULE_WIDTH + WINDOW_CAPSULE_RIGHT);
    let right_edge = window_width - px(WINDOW_CAPSULE_RIGHT);
    position.x >= left_edge
        && position.x <= right_edge
        && position.y >= px(WINDOW_CAPSULE_TOP)
        && position.y <= px(WINDOW_CAPSULE_TOP + WINDOW_CAPSULE_HEIGHT)
}

impl Render for ZipBoxApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let mut view = v_flex()
            .id("zipbox-root")
            .when(self.quicklook.is_none(), |this| this.key_context("ZipBox"))
            .size_full()
            .relative()
            .text_color(palette.text)
            .bg(palette.background)
            .child(self.render_titlebar(window, cx));
        if self.configuration.is_some() {
            view = view.child(self.render_configuration_workspace(window, cx));
            if self.toast.is_some() {
                view = view.child(self.render_toast(window, cx));
            }
            return view
                .on_action(|_: &QuitZipBox, _window, cx| cx.quit())
                .on_action(cx.listener(|this, _: &SettingsAction, window, cx| {
                    this.open_settings(window, cx)
                }))
                .into_any_element();
        }
        if self.archive_window.is_some() {
            view = view
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_archive_workspace(window, cx)),
                )
                .child(self.render_archive_status(cx));
        } else {
            view = view
                .child(div().flex_1().min_h_0().child(self.render_main(window, cx)))
                .child(self.render_status_bar(cx));
        }

        if self.job.is_some() && self.quicklook.is_none() {
            view = view.child(self.render_job_card(window, cx));
        }
        if self.hover.as_ref().is_some_and(|hover| {
            !self.preview_visible()
                || self
                    .active_tab()
                    .and_then(|tab| tab.preview_path.as_deref())
                    != Some(hover.path.as_str())
        }) && self.quicklook.is_none()
            && self.modal.is_none()
            && self.menu.is_none()
        {
            view = view.child(self.render_hover_preview(window, cx));
        }
        if self.menu.is_some() {
            view = view.child(self.render_context_menu(window, cx));
        }
        if self.quicklook.is_some() {
            view = view.child(self.render_quicklook(window, cx));
        }
        if self.toast.is_some()
            && self
                .quicklook
                .as_ref()
                .is_none_or(|preview| preview.edit.is_none())
        {
            view = view.child(self.render_toast(window, cx));
        }
        if self.modal.is_some() {
            view = view.child(self.render_modal(window, cx));
        }

        view.when(self.archive_window.is_none(), |this| {
            this.on_action(
                cx.listener(|this, _: &OpenFile, window, cx| this.open_picker(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NewArchive, window, cx| this.open_new_archive(window, cx)),
            )
            .on_action(cx.listener(|this, _: &TogglePreview, _, cx| this.toggle_preview(cx)))
            .on_action(
                cx.listener(|this, _: &SettingsAction, window, cx| this.open_settings(window, cx)),
            )
        })
        .on_action(cx.listener(|this, _: &ExtractAction, window, cx| {
            if let Some(tab) = this.active_tab() {
                let tab_id = tab.id;
                this.open_extract_dialog(tab_id, None, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)))
        .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
            if this.modal.is_some() {
                return;
            }
            if this.archive_window.is_some() {
                if cx.windows().len() > 1 {
                    window.remove_window();
                } else {
                    cx.quit();
                }
            } else if let Some(tab) = this.active_tab() {
                let tab_id = tab.id;
                this.close_tab(tab_id, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &SelectAllFiles, _window, cx| this.select_all(cx)))
        .on_action(cx.listener(|this, _: &MoveSelectionUp, window, cx| {
            let columns = this.archive_grid_columns(window) as isize;
            this.move_selection(-columns, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &MoveSelectionDown, window, cx| {
            let columns = this.archive_grid_columns(window) as isize;
            this.move_selection(columns, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &MoveSelectionHome, window, cx| {
            this.move_selection_edge(false, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &MoveSelectionEnd, window, cx| {
            this.move_selection_edge(true, false, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ExtendSelectionUp, window, cx| {
            let columns = this.archive_grid_columns(window) as isize;
            this.move_selection(-columns, true, window, cx)
        }))
        .on_action(cx.listener(|this, _: &ExtendSelectionDown, window, cx| {
            let columns = this.archive_grid_columns(window) as isize;
            this.move_selection(columns, true, window, cx)
        }))
        .on_action(
            cx.listener(|this, _: &OpenSelection, window, cx| this.open_selected_row(window, cx)),
        )
        .on_action(
            cx.listener(|this, _: &GoParent, window, cx| this.go_parent_directory(window, cx)),
        )
        .on_action(cx.listener(|this, _: &DeleteSelection, window, cx| {
            this.delete_selected_entries(window, cx)
        }))
        .on_action(cx.listener(|this, _: &QuickLookAction, window, cx| {
            let _ = this.quick_look_selected(window, cx);
        }))
        .on_action(
            cx.listener(|this, _: &EscapeAction, window, cx| this.close_top_overlay(window, cx)),
        )
        .on_action(|_: &QuitZipBox, _window, cx| cx.quit())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.blur_search(window, cx);
            }),
        )
        .into_any_element()
    }
}

impl ZipBoxApp {
    fn render_titlebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let title = self
            .active_tab()
            .map(|tab| tab.title())
            .or_else(|| {
                self.archive_window
                    .as_ref()
                    .map(|state| state.source_name.clone())
            })
            .unwrap_or_else(|| "ZipBox".to_string());
        let has_docs = !self.tabs.is_empty();
        let workspace = self.uses_viewer_preferences();
        let progress = spring(
            "window-controls-reveal",
            if self.window_menu_open { 1.0 } else { 0.0 },
            cx.theme().motion_tokens().spring_move.with_epsilon(0.002),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let top_radius = if workspace || window.is_fullscreen() || window.is_maximized() {
            px(0.0)
        } else {
            px(10.0)
        };
        div()
            .id("custom-titlebar")
            .flex()
            .h(px(40.0))
            .flex_shrink_0()
            .items_center()
            .gap(px(7.0))
            .pl(px(12.0))
            .pr(px(10.0))
            .relative()
            .rounded_tl(top_radius)
            .rounded_tr(top_radius)
            .border_b_1()
            .border_color(palette.separator)
            .bg(palette.toolbar)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _cx| {
                    this.titlebar_drag_armed = !window.default_prevented();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _window, _cx| {
                    this.titlebar_drag_armed = false;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    this.titlebar_drag_armed = false;
                    return;
                }
                if this.titlebar_drag_armed {
                    this.titlebar_drag_armed = false;
                    window.start_window_move();
                }
            }))
            .on_click(cx.listener(|_this, event: &ClickEvent, window, _cx| {
                if event.click_count() >= 2 && !window.default_prevented() {
                    #[cfg(target_os = "macos")]
                    window.titlebar_double_click();
                    // Windows toggles maximize natively through the drag areas.
                    #[cfg(target_os = "linux")]
                    window.zoom_window();
                }
            }))
            .child(
                div()
                    .size(px(24.0))
                    .flex()
                    .flex_shrink_0()
                    .window_control_area(WindowControlArea::Drag)
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(AppIcon::Archive)
                            .size(px(18.0))
                            .text_color(palette.accent),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(px(360.0))
                    .truncate()
                    .text_size(px(if workspace { 14.0 } else { 13.0 }))
                    .font_medium()
                    .text_color(palette.text)
                    .window_control_area(WindowControlArea::Drag)
                    .child(title),
            )
            .when(has_docs && self.archive_window.is_none(), |this| {
                this.child(
                    div()
                        .id("documents-control")
                        .flex_shrink_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Button::new("doc-menu-btn")
                                .ghost()
                                .small()
                                .compact()
                                .h(px(28.0))
                                .icon(Icon::new(AppIcon::ChevronDown))
                                .accessibility_label(format!(
                                    "切换压缩包，已打开 {} 个",
                                    self.tabs.len()
                                ))
                                .tooltip("切换打开的压缩包")
                                .when(self.tabs.len() > 1, |this| {
                                    this.label(self.tabs.len().to_string())
                                })
                                .aria_expanded(
                                    self.menu
                                        .as_ref()
                                        .is_some_and(|menu| menu.kind == MenuKind::Documents),
                                )
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.blur_search(window, cx);
                                    this.open_documents_menu(event.position(), window, cx);
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .when(progress > 0.002, |this| {
                this.child(self.render_window_controls_capsule(progress, cx))
            })
            .child(
                h_flex()
                    .id("titlebar-controls")
                    .items_center()
                    .gap(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .when(has_docs, |this| {
                        this.child(
                            div()
                                .w(px(if workspace { 280.0 } else { 250.0 }))
                                .flex_shrink_0()
                                .child(
                                    Input::new(&self.search_input)
                                        .h(px(28.0))
                                        .when(workspace, |input| {
                                            input.bg(palette.panel).border_color(palette.border)
                                        })
                                        .aria_label("搜索文件")
                                        .cleanable(true)
                                        .prefix(
                                            Icon::new(AppIcon::Search)
                                                .size(px(14.0))
                                                .text_color(palette.tertiary),
                                        ),
                                ),
                        )
                    })
                    .when(!workspace, |this| {
                        this.child(
                            icon_button(
                                "title-open",
                                AppIcon::FolderOpen,
                                format!("打开压缩包  {}", primary_shortcut("O")),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.blur_search(window, cx);
                                    this.open_picker(window, cx);
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                "title-new",
                                AppIcon::Plus,
                                format!("新建压缩包  {}", primary_shortcut("N")),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.blur_search(window, cx);
                                    this.open_new_archive(window, cx)
                                },
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .bg(palette.separator),
            )
            .child(div().w(px(64.0 * progress)).flex_shrink_0())
            .child(
                div()
                    .id("window-close")
                    .role(Role::Button)
                    .aria_label("关闭")
                    .size(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(13.0))
                    .bg(palette.danger)
                    .hover(|this| this.opacity(0.82))
                    .active(|this| this.opacity(0.66))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_hover(cx.listener(|this, hovered, window, cx| {
                        if *hovered {
                            this.show_window_menu(window, cx);
                        } else if !pointer_over_window_controls(window) {
                            this.schedule_window_menu_close(cx);
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.hide_window_menu(cx);
                        if cx.windows().len() > 1 {
                            window.remove_window();
                        } else {
                            cx.quit();
                        }
                    }))
                    .child(
                        Icon::default()
                            .data(POWER_ICON_SVG)
                            .size(px(14.0))
                            .text_color(color(0x000000, 0.75)),
                    ),
            )
            .when(progress > 0.002, |this| {
                this.child(self.render_window_controls_menu(progress, cx))
            })
    }

    fn render_window_controls_capsule(
        &self,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        div()
            .id("window-controls-capsule")
            .absolute()
            .top(px(WINDOW_CAPSULE_TOP))
            .right(px(WINDOW_CAPSULE_RIGHT))
            .w(px(WINDOW_CAPSULE_HEIGHT
                + (WINDOW_CAPSULE_WIDTH - WINDOW_CAPSULE_HEIGHT)
                    * progress))
            .h(px(WINDOW_CAPSULE_HEIGHT))
            .rounded(px(WINDOW_CAPSULE_HEIGHT / 2.0))
            .bg(palette.popover)
            .border_1()
            .border_color(palette.border)
            .opacity(progress)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|this, hovered, window, cx| {
                if *hovered {
                    this.show_window_menu(window, cx);
                } else if !pointer_over_window_controls(window) {
                    this.schedule_window_menu_close(cx);
                }
            }))
            .on_click(cx.listener(|this, _, _window, cx| {
                cx.stop_propagation();
                this.hide_window_menu(cx);
            }))
    }

    fn render_window_controls_menu(
        &self,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        h_flex()
            .id("window-controls-menu")
            .absolute()
            .top(px(7.0))
            .right(px(42.0))
            .h(px(26.0))
            .gap(px(6.0))
            .items_center()
            .opacity(progress)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|this, hovered, window, cx| {
                if *hovered {
                    this.show_window_menu(window, cx);
                } else if !pointer_over_window_controls(window) {
                    this.schedule_window_menu_close(cx);
                }
            }))
            .child(
                div()
                    .id("window-minimize")
                    .role(Role::Button)
                    .aria_label("最小化")
                    .size(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(13.0))
                    .bg(palette.warning)
                    .hover(|this| this.opacity(0.82))
                    .active(|this| this.opacity(0.66))
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, hovered, window, cx| {
                        if *hovered {
                            this.show_window_menu(window, cx);
                        } else if !pointer_over_window_controls(window) {
                            this.schedule_window_menu_close(cx);
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.hide_window_menu(cx);
                        window.minimize_window();
                    }))
                    .child(
                        Icon::new(AppIcon::Minus)
                            .size(px(14.0))
                            .text_color(color(0x000000, 0.75)),
                    ),
            )
            .child(
                div()
                    .id("window-maximize")
                    .role(Role::Button)
                    .aria_label("最大化或还原")
                    .size(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(13.0))
                    .bg(palette.success)
                    .hover(|this| this.opacity(0.82))
                    .active(|this| this.opacity(0.66))
                    .cursor_pointer()
                    .on_hover(cx.listener(|this, hovered, window, cx| {
                        if *hovered {
                            this.show_window_menu(window, cx);
                        } else if !pointer_over_window_controls(window) {
                            this.schedule_window_menu_close(cx);
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.hide_window_menu(cx);
                        window.zoom_window();
                    }))
                    .child(
                        Icon::new(AppIcon::Maximize2)
                            .size(px(13.0))
                            .text_color(color(0x000000, 0.75)),
                    ),
            )
    }

    fn render_main(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_tab = self.active_tab().is_some();
        let preview_target = if has_tab && self.preview_visible() {
            px(PREVIEW_WIDTH)
        } else {
            px(0.0)
        };
        let animated_width = spring(
            "preview-panel-width",
            preview_target,
            cx.theme().motion_tokens().spring_move,
            window,
            cx,
        )
        .clamp(px(0.0), px(PREVIEW_WIDTH));
        let preview_width = if has_tab { animated_width } else { px(0.0) };
        let preview_gap = px(PANE_GAP * f32::from(preview_width) / PREVIEW_WIDTH);
        let center_width = window.viewport_size().width
            - px(2.0 * WORKSPACE_PADDING + SIDEBAR_WIDTH + PANE_GAP)
            - preview_width
            - preview_gap;
        let compact = center_width < px(640.0);
        h_flex()
            .size_full()
            .min_h_0()
            .items_stretch()
            .px(px(WORKSPACE_PADDING))
            .py(px(WORKSPACE_PADDING))
            .child(
                div()
                    .flex_shrink_0()
                    .mr(px(PANE_GAP))
                    .child(self.render_sidebar(window, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .child(self.render_center(window, compact, cx)),
            )
            .when(preview_width > px(0.1), |this| {
                this.child(
                    div()
                        .w(preview_width + preview_gap)
                        .h_full()
                        .flex_shrink_0()
                        .pl(preview_gap)
                        .child(self.render_preview_panel(window, preview_width, cx)),
                )
            })
    }

    fn render_center(
        &self,
        window: &mut Window,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let Some(tab) = self.active_tab() else {
            return card_base(palette)
                .h_full()
                .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                    this.queue_open_paths(paths.paths().to_vec(), window, cx);
                }))
                .drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style.border_color(palette.accent)
                })
                .child(self.render_welcome(window, cx))
                .into_any_element();
        };
        let tab_id = tab.id;
        card_base(palette)
            .flex()
            .flex_col()
            .h_full()
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.queue_open_paths(paths.paths().to_vec(), window, cx);
            }))
            .child(self.render_toolbar(tab_id, window, cx))
            .child(self.render_column_header(tab_id, compact, cx))
            .child(self.render_archive_list(tab, compact, cx))
            .into_any_element()
    }

    fn render_archive_list(
        &self,
        tab: &TabState,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab_id = tab.id;
        let rows = tab.visible.clone();
        let selection = tab.selection.clone();
        let marquee_active = tab.marquee.is_some();
        let selection_bar = self.archive_window.is_none();
        let empty = rows.is_empty();
        let search_active = !tab.search.trim().is_empty();
        let name_edges = self
            .archive_window
            .is_some()
            .then(|| Rc::new(RefCell::new(BTreeMap::new())));
        let nav_id = ElementId::Name(SharedString::from(format!(
            "archive-rows-{}-{}-{}",
            tab_id,
            tab.current_dir,
            tab.stack.len()
        )));
        div()
            .id("archive-list")
            .flex_1()
            .min_h_0()
            .relative()
            .track_focus(&self.list_focus)
            .key_context("FileList")
            .role(Role::List)
            .aria_label("压缩包文件列表")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "f10" || !event.keystroke.modifiers.shift {
                    return;
                }
                let Some(tab) = this.active_tab() else {
                    return;
                };
                let Some((index, row)) = tab
                    .visible
                    .iter()
                    .enumerate()
                    .find(|(_, row)| tab.preview_path.as_ref() == Some(&row.path))
                    .or_else(|| tab.visible.iter().enumerate().next())
                else {
                    return;
                };
                let tab_id = tab.id;
                let row = row.clone();
                let pos = {
                    let state = tab.scroll.0.borrow();
                    let bounds = state.base_handle.bounds();
                    let y = bounds.top()
                        + state.base_handle.offset().y
                        + px((index as f32 + 0.5) * ROW_HEIGHT);
                    point(
                        bounds.left() + px(28.0),
                        y.clamp(bounds.top(), bounds.bottom()),
                    )
                };
                this.open_row_menu(tab_id, row, pos, window, cx);
                cx.stop_propagation();
                window.prevent_default();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.list_focus.focus(window, cx);
                }),
            )
            .when(empty, |this| {
                this.child(self.render_empty_folder(tab_id, search_active, cx))
            })
            .when(!empty, |this| {
                let this_handle = cx.entity().downgrade();
                let palette = self.palette;
                let rows_for_list = rows.clone();
                let selection_for_list = selection.clone();
                let name_edges_for_rows = name_edges.clone();
                let compact_columns = compact;
                this.child(animate_element(
                    !cx.reduce_motion(),
                    nav_id.clone(),
                    Animation::new(MOTION_FAST).with_easing(ease_standard()),
                    uniform_list(
                        "archive-rows",
                        rows_for_list.len(),
                        move |range, _window, _cx| {
                            range
                                .map(|index| {
                                    let row = rows_for_list[index].clone();
                                    let selected = selection_for_list.contains(&row.path);
                                    let weak = this_handle.clone();
                                    let weak_hover = weak.clone();
                                    let weak_move = weak.clone();
                                    let weak_right = weak.clone();
                                    let weak_click = weak.clone();
                                    let weak_drag_ext = weak.clone();
                                    let row_for_click = row.clone();
                                    let row_for_hover = row.clone();
                                    let row_for_right = row.clone();
                                    let path_for_move = row.path.clone();
                                    let visual = file_visual_for(
                                        &row.path,
                                        row.is_dir,
                                        palette.accent,
                                        palette.dark,
                                    );
                                    let drag_paths = if selected && !marquee_active {
                                        selection_for_list.iter().cloned().collect::<Vec<_>>()
                                    } else {
                                        vec![row.path.clone()]
                                    };
                                    let drag_label = if drag_paths.len() == 1 {
                                        row.name.clone()
                                    } else {
                                        format!("{} 个项目", drag_paths.len())
                                    };
                                    let drag_payload = ArchiveDragPayload {
                                        tab_id,
                                        paths: drag_paths.clone(),
                                        label: drag_label.clone(),
                                    };
                                    let row_is_dir = row.is_dir;
                                    let ratio = if row.size > 0 {
                                        row.compressed
                                            .map(|compressed| format_ratio(row.size, compressed))
                                    } else {
                                        None
                                    };
                                    let row_element = h_flex()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "row-{}-{}",
                                            tab_id, row.path
                                        ))))
                                        .role(Role::ListItem)
                                        .aria_selected(selected)
                                        .aria_label(format!(
                                            "{}{}，{}，{}",
                                            row.name,
                                            if row.is_dir { "，文件夹" } else { "" },
                                            format_size(row.size),
                                            format_date(row.modified)
                                        ))
                                        .aria_position_in_set(index + 1)
                                        .aria_size_of_set(rows_for_list.len())
                                        .h(px(ROW_HEIGHT - 2.0 * LIST_ROW_MARGIN))
                                        .my(px(LIST_ROW_MARGIN))
                                        .w_full()
                                        .px(px(8.0))
                                        .gap(px(8.0))
                                        .items_center()
                                        .relative()
                                        .rounded(px(RADIUS_CONTROL))
                                        .bg(if selected {
                                            palette.selected
                                        } else {
                                            color(0x000000, 0.0)
                                        })
                                        .hover(move |this| {
                                            this.bg(if selected {
                                                palette.selected_hover
                                            } else {
                                                palette.hover
                                            })
                                        })
                                        .active(move |this| {
                                            this.bg(if selected {
                                                palette.selected_hover
                                            } else {
                                                palette.selected
                                            })
                                        })
                                        .cursor_pointer()
                                        .on_click(move |event, window, cx| {
                                            let modifiers = event.modifiers();
                                            let click_count = event.click_count();
                                            let row = row_for_click.clone();
                                            let _ = weak_click.update(cx, |this, cx| {
                                                this.on_row_click(
                                                    tab_id,
                                                    row,
                                                    modifiers,
                                                    click_count,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        })
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            move |event, window, cx| {
                                                cx.stop_propagation();
                                                let row = row_for_right.clone();
                                                let _ = weak_right.update(cx, |this, cx| {
                                                    this.open_row_menu(
                                                        tab_id,
                                                        row,
                                                        event.position,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            },
                                        )
                                        .on_hover(move |hovered, window, cx| {
                                            let row = row_for_hover.clone();
                                            let _ = weak_hover.update(cx, |this, cx| {
                                                this.on_row_hover(
                                                    tab_id, row, *hovered, window, cx,
                                                );
                                            });
                                        })
                                        .on_mouse_move(move |event, _window, cx| {
                                            let path = path_for_move.clone();
                                            let _ = weak_move.update(cx, |this, cx| {
                                                this.on_row_mouse_move(event.position, &path, cx);
                                            });
                                        })
                                        .on_drag(drag_payload, move |payload, _, _, cx| {
                                            cx.new(|_| DragGhost {
                                                label: payload.label.clone(),
                                                count: payload.count(),
                                                is_dir: row_is_dir,
                                            })
                                        })
                                        .external_drag_payload(
                                            move |payload: &ArchiveDragPayload, _window, cx| {
                                                weak_drag_ext
                                                    .update(cx, |this, _cx| {
                                                        this.external_payload_for_drag(payload)
                                                    })
                                                    .ok()
                                                    .flatten()
                                            },
                                        )
                                        .when(selected && selection_bar, |this| {
                                            this.child(
                                                div()
                                                    .absolute()
                                                    .left_0()
                                                    .top(px(8.0))
                                                    .w(px(3.0))
                                                    .h(px(22.0))
                                                    .rounded(px(1.5))
                                                    .bg(palette.selection_indicator),
                                            )
                                        })
                                        .child(
                                            div()
                                                .w(px(22.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .justify_center()
                                                .child(
                                                    Icon::new(visual.icon)
                                                        .size(px(18.0))
                                                        .text_color(visual.color),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(0.5))
                                                .child(
                                                    h_flex()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .when_some(
                                                            name_edges_for_rows.clone(),
                                                            |this, edges| {
                                                                this.on_children_prepainted(
                                                                    move |children, _, _| {
                                                                        if let Some(right) =
                                                                            children
                                                                                .iter()
                                                                                .map(|bounds| {
                                                                                    bounds.right()
                                                                                })
                                                                                .max()
                                                                        {
                                                                            let mut edges =
                                                                                edges.borrow_mut();
                                                                            let entry = edges
                                                                                .entry(index)
                                                                                .or_insert(right);
                                                                            *entry =
                                                                                (*entry).max(right);
                                                                        }
                                                                    },
                                                                )
                                                            },
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(13.0))
                                                                .when(row.is_dir, |this| {
                                                                    this.font_medium()
                                                                })
                                                                .child(row.name.clone()),
                                                        )
                                                        .when(
                                                            row.is_archive && !compact_columns,
                                                            |this| {
                                                                this.child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .text_size(px(11.0))
                                                                        .text_color(
                                                                            palette.tertiary,
                                                                        )
                                                                        .child("内部压缩包"),
                                                                )
                                                            },
                                                        ),
                                                )
                                                .when_some(
                                                    row.parent_hint
                                                        .clone()
                                                        .filter(|p| !p.is_empty()),
                                                    |this, parent| {
                                                        this.child(
                                                            div()
                                                                .truncate()
                                                                .text_size(px(11.0))
                                                                .text_color(palette.tertiary)
                                                                .child(parent),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w(px(COL_LOCK))
                                                .flex_shrink_0()
                                                .flex()
                                                .justify_center()
                                                .when(row.encrypted, |this| {
                                                    this.child(
                                                        Icon::new(AppIcon::Lock)
                                                            .size(px(11.0))
                                                            .text_color(palette.warning),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w(px(COL_SIZE))
                                                .flex_shrink_0()
                                                .text_right()
                                                .font_features(tabular_numbers())
                                                .text_size(px(12.0))
                                                .text_color(palette.secondary)
                                                .child(if row.is_dir {
                                                    "—".to_string()
                                                } else {
                                                    format_size(row.size)
                                                }),
                                        )
                                        .when(!compact_columns, |this| {
                                            this.child(
                                                div()
                                                    .w(px(COL_PACKED))
                                                    .flex_shrink_0()
                                                    .text_right()
                                                    .font_features(tabular_numbers())
                                                    .text_size(px(12.0))
                                                    .text_color(palette.tertiary)
                                                    .child(if row.is_dir {
                                                        "—".to_string()
                                                    } else {
                                                        format_size_opt(row.compressed)
                                                    }),
                                            )
                                        })
                                        .child(
                                            div()
                                                .w(px(COL_MODIFIED))
                                                .flex_shrink_0()
                                                .text_right()
                                                .font_features(tabular_numbers())
                                                .text_size(px(12.0))
                                                .text_color(palette.tertiary)
                                                .child(format_date(row.modified)),
                                        )
                                        .when(!compact_columns, |this| {
                                            this.child(
                                                div()
                                                    .w(px(COL_RATIO))
                                                    .flex_shrink_0()
                                                    .text_right()
                                                    .font_features(tabular_numbers())
                                                    .text_size(px(12.0))
                                                    .text_color(palette.tertiary)
                                                    .child(if row.is_dir {
                                                        String::new()
                                                    } else {
                                                        ratio.unwrap_or_else(|| "—".to_string())
                                                    }),
                                            )
                                        })
                                        .into_any_element();
                                    div()
                                        .w_full()
                                        .px(px(LIST_ROW_PADDING))
                                        .child(row_element)
                                        .into_any_element()
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .h_full()
                    .track_scroll(&tab.scroll),
                    |this, t| this.opacity(0.6 + 0.4 * t),
                ))
            })
            .when_some(name_edges.filter(|_| !empty), |this, edges| {
                this.child(self.render_archive_marquee(
                    tab,
                    ArchiveViewMode::List,
                    1,
                    Some(edges),
                    cx,
                ))
            })
            .into_any_element()
    }

    fn render_welcome(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let content =
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(16.0))
                .p(px(32.0))
                .child(
                    Icon::new(AppIcon::ArchiveRestore)
                        .size(px(52.0))
                        .text_color(palette.secondary),
                )
                .child(
                    v_flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(24.0))
                                .font_medium()
                                .text_color(palette.text)
                                .child("打开压缩包"),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(palette.secondary)
                                .text_center()
                                .child("将压缩包拖到此处，或从本机选择文件。"),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .child(
                            Button::new("welcome-open")
                                .primary()
                                .label("打开压缩包")
                                .icon(Icon::new(AppIcon::FolderOpen).size(px(15.0)))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_picker(window, cx)),
                                ),
                        )
                        .child(
                            Button::new("welcome-new")
                                .outline()
                                .label("新建压缩包")
                                .icon(Icon::new(AppIcon::Plus).size(px(15.0)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_archive(window, cx)
                                })),
                        ),
                );
        animate_element(
            !cx.reduce_motion(),
            "welcome-hero",
            Animation::new(MOTION_ENTER).with_easing(ease_enter()),
            content,
            |this, t| this.opacity(0.5 + 0.5 * t),
        )
    }

    fn render_toolbar(
        &self,
        tab_id: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let workspace = self.archive_window.is_some();
        let Some(tab) = self.tab_by_id(tab_id) else {
            return div().into_any_element();
        };
        let current_dir = tab.current_dir.clone();
        let can_back = !tab.back_stack.is_empty();
        let can_forward = !tab.forward_stack.is_empty();
        let can_up = !current_dir.is_empty();
        let editable = tab.editable();
        let search_active = !tab.search.trim().is_empty();
        let result_count = tab.visible.len();
        let mut crumbs: Vec<(String, String)> = Vec::new();
        crumbs.push((tab.archive().display_name.clone(), String::new()));
        if !current_dir.is_empty() {
            let mut path = String::new();
            for segment in current_dir.split('/') {
                if segment.is_empty() {
                    continue;
                }
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(segment);
                crumbs.push((segment.to_string(), path.clone()));
            }
        }
        let crumb_count = crumbs.len();
        h_flex()
            .h(px(if workspace { 44.0 } else { 52.0 }))
            .flex_shrink_0()
            .items_center()
            .gap(px(4.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(palette.separator)
            .child(
                icon_button("nav-back", AppIcon::ChevronLeft, "后退")
                    .disabled(!can_back)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_back(tab_id, window, cx)),
                    ),
            )
            .child(
                icon_button("nav-forward", AppIcon::ChevronRight, "前进")
                    .disabled(!can_forward)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_forward(tab_id, window, cx)),
                    ),
            )
            .child(
                icon_button("nav-up", AppIcon::ArrowUp, "上一级")
                    .disabled(!can_up)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_up(tab_id, window, cx)),
                    ),
            )
            .when(tab.stack.len() > 1, |this| {
                this.child(
                    div()
                        .id("pop-nested")
                        .h(px(26.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(palette.hover)
                        .hover(|this| this.bg(palette.selected))
                        .active(|this| this.bg(palette.accent_soft_strong))
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .font_medium()
                        .text_color(palette.selection_indicator)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pop_nested_level(tab_id, window, cx)
                        }))
                        .child(Icon::new(AppIcon::ArrowLeft).size(px(11.0)))
                        .child("返回外层"),
                )
            })
            .child(
                h_flex()
                    .id("archive-breadcrumbs")
                    .flex_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .gap(px(2.0))
                    .items_center()
                    .when(search_active, |this| {
                        this.child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .px(px(7.0))
                                .h(px(24.0))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(palette.hover)
                                .child(
                                    Icon::new(AppIcon::Search)
                                        .size(px(12.0))
                                        .text_color(palette.accent),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_medium()
                                        .text_color(palette.secondary)
                                        .child(format!("搜索结果 {result_count}")),
                                ),
                        )
                    })
                    .when(!search_active, |this| {
                        this.children(crumbs.into_iter().enumerate().flat_map(
                            |(index, (label, path))| {
                                let is_last = index + 1 == crumb_count;
                                let mut elements: Vec<AnyElement> = Vec::new();
                                if index > 0 {
                                    elements.push(
                                        Icon::new(AppIcon::ChevronRight)
                                            .size(px(10.0))
                                            .text_color(palette.tertiary)
                                            .into_any_element(),
                                    );
                                }
                                let is_root = index == 0;
                                elements.push(
                                    h_flex()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "crumb-{}-{}",
                                            tab_id, index
                                        ))))
                                        .h(px(28.0))
                                        .flex_shrink_0()
                                        .max_w(px(if is_root && current_dir.is_empty() {
                                            180.0
                                        } else {
                                            140.0
                                        }))
                                        .px(px(5.0))
                                        .items_center()
                                        .gap(px(4.0))
                                        .rounded(px(5.0))
                                        .hover(|this| this.bg(palette.hover))
                                        .active(|this| this.bg(palette.selected))
                                        .cursor_pointer()
                                        .text_size(px(11.0))
                                        .font_medium()
                                        .text_color(if is_last || is_root {
                                            palette.text
                                        } else {
                                            palette.secondary
                                        })
                                        .when(is_root, |this| {
                                            this.child(
                                                Icon::new(AppIcon::FileArchive)
                                                    .size(px(11.0))
                                                    .text_color(palette.accent),
                                            )
                                        })
                                        .when(
                                            !is_root || (!workspace && current_dir.is_empty()),
                                            |this| this.child(div().truncate().child(label)),
                                        )
                                        .when(
                                            is_root && (workspace || !current_dir.is_empty()),
                                            |this| {
                                                this.child(
                                                    div()
                                                        .truncate()
                                                        .text_color(palette.secondary)
                                                        .child("根目录"),
                                                )
                                            },
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.navigate_to(tab_id, path.clone(), window, cx)
                                        }))
                                        .into_any_element(),
                                );
                                elements
                            },
                        ))
                    }),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(16.0))
                    .mx(px(2.0))
                    .flex_shrink_0()
                    .bg(palette.separator),
            )
            .when(workspace, |this| {
                this.child(self.render_archive_view_controls(cx))
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(16.0))
                            .mx(px(3.0))
                            .flex_shrink_0()
                            .bg(palette.separator),
                    )
                    .child(
                        Switch::new("archive-hover-preview")
                            .small()
                            .label("悬浮预览")
                            .checked(self.hover_preview_enabled())
                            .accessibility_label("当前窗口悬浮预览")
                            .tooltip("仅当前压缩包窗口生效")
                            .on_change(cx.listener(|this, enabled: &bool, _, cx| {
                                this.set_hover_preview(*enabled, cx)
                            })),
                    )
            })
            .when(!workspace, |this| {
                this.child(
                    icon_button(
                        "toggle-preview",
                        AppIcon::PanelRight,
                        format!("显示/隐藏预览  {}", primary_shortcut("P")),
                    )
                    .toggled(self.preview_visible())
                    .selected(self.preview_visible())
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_preview(cx))),
                )
            })
            .child(
                Button::new("extract")
                    .primary()
                    .small()
                    .label("解压")
                    .icon(Icon::new(AppIcon::Download).size(px(13.0)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_extract_dialog(tab_id, None, window, cx)
                    })),
            )
            .when(!workspace, |this| {
                this.child(
                    icon_button("add-files", AppIcon::FolderPlus, "添加文件到压缩包")
                        .disabled(!editable)
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.add_files_to_archive(window, cx)
                            }),
                        ),
                )
            })
            .child(
                icon_button("more-actions", AppIcon::Ellipsis, "更多").on_click(cx.listener(
                    |this, event: &ClickEvent, window, cx| {
                        this.open_more_menu(event.position(), window, cx);
                    },
                )),
            )
            .into_any_element()
    }

    fn render_column_header(
        &self,
        tab_id: u64,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let Some(tab) = self.tab_by_id(tab_id) else {
            return div().into_any_element();
        };
        let sort_key = tab.sort_key;
        let sort_asc = tab.sort_asc;
        let search_active = !tab.search.trim().is_empty();
        let name_label = if search_active {
            "搜索结果"
        } else {
            "名称"
        };
        h_flex()
            .h(px(32.0))
            .flex_shrink_0()
            .items_center()
            .mx(px(6.0))
            .px(px(8.0))
            .gap(px(8.0))
            .border_b_1()
            .border_color(palette.separator)
            .text_size(px(12.0))
            .font_medium()
            .text_color(palette.secondary)
            .child(sort_header(
                "col-name",
                name_label,
                SortKey::Name,
                (sort_key == SortKey::Name).then_some(sort_asc),
                None,
                palette,
                cx,
            ))
            .child(div().w(px(COL_LOCK)))
            .child(sort_header(
                "col-size",
                "大小",
                SortKey::Size,
                (sort_key == SortKey::Size).then_some(sort_asc),
                Some(px(COL_SIZE)),
                palette,
                cx,
            ))
            .when(!compact, |this| {
                this.child(sort_header(
                    "col-packed",
                    "压缩后",
                    SortKey::Compressed,
                    (sort_key == SortKey::Compressed).then_some(sort_asc),
                    Some(px(COL_PACKED)),
                    palette,
                    cx,
                ))
            })
            .child(sort_header(
                "col-modified",
                "修改日期",
                SortKey::Modified,
                (sort_key == SortKey::Modified).then_some(sort_asc),
                Some(px(COL_MODIFIED)),
                palette,
                cx,
            ))
            .when(!compact, |this| {
                this.child(
                    div()
                        .w(px(COL_RATIO))
                        .text_align(TextAlign::Right)
                        .child("比例"),
                )
            })
            .into_any_element()
    }

    fn render_empty_folder(
        &self,
        tab_id: u64,
        search_active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let tab = self.tab_by_id(tab_id);
        let at_root = tab.map(|tab| tab.current_dir.is_empty()).unwrap_or(true);
        let archive_empty = tab
            .map(|tab| tab.archive().entries.is_empty())
            .unwrap_or(false);
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(
                Icon::new(if search_active {
                    AppIcon::Search
                } else {
                    AppIcon::FolderOpen
                })
                .size(px(30.0))
                .text_color(palette.tertiary),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .font_medium()
                    .text_color(palette.secondary)
                    .child(if search_active {
                        "没有找到匹配的文件"
                    } else if archive_empty {
                        "压缩包是空的"
                    } else {
                        "这个文件夹是空的"
                    }),
            )
            .when(search_active, |this| {
                this.child(
                    Button::new("empty-clear-search")
                        .ghost()
                        .small()
                        .label("清空搜索")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.search_input
                                .update(cx, |input, cx| input.set_value(String::new(), window, cx));
                        })),
                )
            })
            .when(!search_active && !at_root, |this| {
                this.child(
                    Button::new("empty-up")
                        .ghost()
                        .small()
                        .label("返回上一级")
                        .icon(Icon::new(AppIcon::ArrowUp).size(px(12.0)))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.go_up(tab_id, window, cx)),
                        ),
                )
            })
    }

    fn render_preview_panel(
        &self,
        window: &mut Window,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let surface = card_base(palette);
        div()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .child(
                surface
                    .w(px(PREVIEW_WIDTH))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(self.render_preview_header(window, cx))
                    .child(self.render_preview_body(window, cx))
                    .child(self.render_preview_footer(window, cx)),
            )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let (selected, selected_size) = self.selection_summary();
        let active = self.active_tab();
        let mut left = h_flex().flex_1().min_w_0().items_center().gap(px(7.0));
        if let Some(tab) = active {
            let archive = tab.archive();
            let ratio = format_ratio(archive.total_size, archive.physical_size);
            left = left
                .child(
                    Icon::new(AppIcon::FileArchive)
                        .size(px(12.0))
                        .text_color(palette.accent),
                )
                .child(
                    div()
                        .max_w(px(180.0))
                        .truncate()
                        .text_size(px(11.0))
                        .font_medium()
                        .text_color(palette.secondary)
                        .child(archive.display_name.clone()),
                )
                .child(tiny_pill(
                    archive.format.label(),
                    palette.accent_soft,
                    palette.accent,
                ))
                .when(archive.encrypted, |this| {
                    this.child(
                        Icon::new(AppIcon::Lock)
                            .size(px(10.0))
                            .text_color(palette.warning),
                    )
                })
                .when(archive.is_split, |this| {
                    this.child(
                        Icon::new(AppIcon::Layers)
                            .size(px(10.0))
                            .text_color(palette.tertiary),
                    )
                })
                .when(archive.encrypted_headers, |this| {
                    this.child(tiny_pill("隐藏文件名", palette.hover, palette.tertiary))
                })
                .when(!archive.warnings.is_empty(), |this| {
                    this.child(
                        Icon::new(AppIcon::TriangleAlert)
                            .size(px(10.0))
                            .text_color(palette.warning),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_features(tabular_numbers())
                        .text_size(px(11.5))
                        .text_color(palette.tertiary)
                        .child(format!(
                            "{} 文件 · {} 目录 · {} · 压缩率 {}",
                            format_count(archive.file_count()),
                            format_count(archive.dir_count()),
                            format_size(archive.total_size),
                            ratio
                        )),
                );
        } else {
            left = left.child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.tertiary)
                    .child("就绪"),
            );
        }
        let right = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.0))
            .when(selected > 0, |this| {
                this.child(
                    div()
                        .text_size(px(11.5))
                        .font_medium()
                        .text_color(palette.secondary)
                        .child(format!(
                            "已选择 {} 项 · {}",
                            selected,
                            format_size(selected_size)
                        )),
                )
            })
            .when(self.job.is_some(), |this| {
                this.child(
                    h_flex()
                        .gap(px(5.0))
                        .items_center()
                        .text_size(px(11.5))
                        .text_color(palette.tertiary)
                        .child(Spinner::new().color(palette.accent))
                        .child("处理中"),
                )
            })
            .when(active.is_some(), |this| {
                this.child(
                    icon_button(
                        "status-reveal",
                        AppIcon::SquareArrowOutUpRight,
                        "在文件管理器中显示",
                    )
                    .on_click(cx.listener(|this, _, _window, _cx| {
                        if let Some(tab) = this.active_tab() {
                            reveal_in_file_manager(&tab.archive().display_path);
                        }
                    })),
                )
            })
            .child(
                icon_button("status-settings", AppIcon::Settings, "设置")
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            );
        h_flex()
            .h(px(34.0))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px(px(14.0))
            .gap(px(10.0))
            .border_t_1()
            .border_color(palette.separator)
            .bg(palette.toolbar)
            .child(left)
            .child(right)
    }
}

fn sort_header(
    id: &'static str,
    label: &str,
    key: SortKey,
    direction: Option<bool>,
    width: Option<Pixels>,
    palette: Palette,
    cx: &mut Context<ZipBoxApp>,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(format!(
            "按{label}排序{}",
            match direction {
                Some(true) => "，当前升序",
                Some(false) => "，当前降序",
                None => "",
            }
        ))
        .focusable()
        .tab_stop(true)
        .h_full()
        .items_center()
        .gap(px(3.0))
        .when(width.is_none(), |this| this.flex_1().min_w_0())
        .when_some(width, |this, width| this.w(width).justify_end())
        .cursor_pointer()
        .hover(move |this| this.text_color(palette.text))
        .focus_visible(move |this| this.bg(palette.selected))
        .active(move |this| this.text_color(palette.selection_indicator))
        .on_click(cx.listener(move |this, _, _window, cx| {
            if let Some(tab) = this.active_tab() {
                let tab_id = tab.id;
                this.set_sort(tab_id, key);
                cx.notify();
            }
        }))
        .child(label.to_string())
        .when_some(direction, |this, asc| {
            this.child(
                Icon::new(if asc {
                    AppIcon::ChevronUp
                } else {
                    AppIcon::ChevronDown
                })
                .size(px(11.0))
                .text_color(palette.selection_indicator),
            )
        })
}

impl ZipBoxApp {
    fn preview_selection(&self) -> Option<(u64, Arc<crate::engine::OpenedArchive>, ArchiveEntry)> {
        let tab = self.active_tab()?;
        let path = tab.preview_path.clone()?;
        let archive = tab.archive().clone();
        let entry = archive.entry_by_path(&path)?.clone();
        Some((tab.id, archive, entry))
    }

    fn render_preview_header(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let name = self
            .preview_selection()
            .map(|(_, _, entry)| entry.name().to_string())
            .unwrap_or_else(|| "预览".to_string());
        let can_quicklook = self
            .preview_selection()
            .map(|(_, _, entry)| !entry.is_dir)
            .unwrap_or(false);
        h_flex()
            .h(px(42.0))
            .flex_shrink_0()
            .items_center()
            .gap(px(7.0))
            .px(px(12.0))
            .border_b_1()
            .border_color(palette.separator)
            .child(
                Icon::new(AppIcon::Eye)
                    .size(px(13.0))
                    .text_color(palette.tertiary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5))
                    .font_medium()
                    .text_color(palette.secondary)
                    .child(name),
            )
            .when(can_quicklook, |this| {
                this.child(
                    icon_button("preview-quicklook", AppIcon::Maximize2, "快速预览").on_click(
                        cx.listener(|this, _, window, cx| {
                            let _ = this.quick_look_selected(window, cx);
                        }),
                    ),
                )
            })
            .child(
                icon_button("preview-close", AppIcon::X, "关闭预览栏")
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_preview(cx))),
            )
    }

    fn render_preview_body(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let body = div()
            .id("preview-scroll")
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        let Some((tab_id, archive, entry)) = self.preview_selection() else {
            return body.child(self.render_preview_empty(cx));
        };
        if self.preview.loading {
            return body.child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(9.0))
                    .child(Spinner::new().color(palette.accent))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(palette.tertiary)
                            .child("正在准备预览…"),
                    ),
            );
        }
        if self.preview.password_needed {
            return body.child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(9.0))
                    .p(px(20.0))
                    .child(
                        Icon::new(AppIcon::Lock)
                            .size(px(30.0))
                            .text_color(palette.warning),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_medium()
                            .child("此文件已加密"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(palette.tertiary)
                            .text_center()
                            .child("输入密码后即可预览内容"),
                    )
                    .child(
                        Button::new("preview-unlock")
                            .primary()
                            .small()
                            .label("解锁预览")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.unlock_preview(window, cx)),
                            ),
                    ),
            );
        }
        if let Some(error) = &self.preview.error {
            if entry.encrypted {
                return body.child(
                    v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px(9.0))
                        .p(px(20.0))
                        .child(
                            Icon::new(AppIcon::Lock)
                                .size(px(28.0))
                                .text_color(palette.warning),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(palette.secondary)
                                .text_center()
                                .child(error.clone()),
                        )
                        .child(
                            Button::new("preview-retry-password")
                                .primary()
                                .small()
                                .label("重新输入密码")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.unlock_preview(window, cx)
                                })),
                        ),
                );
            }
            return body.child(error_state(error.clone(), palette));
        }
        if entry.is_dir {
            let count = archive
                .entries
                .iter()
                .filter(|other| other.path.starts_with(&format!("{}/", entry.path)))
                .count();
            return body.child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(9.0))
                    .child(
                        Icon::new(AppIcon::FolderOpen)
                            .size(px(40.0))
                            .text_color(palette.secondary),
                    )
                    .child(
                        div()
                            .max_w(px(220.0))
                            .truncate()
                            .text_size(px(13.0))
                            .font_medium()
                            .child(entry.name().to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(palette.tertiary)
                            .child(format!("包含 {} 个项目", format_count(count))),
                    )
                    .child(
                        Button::new("preview-open-folder")
                            .outline()
                            .small()
                            .label("打开文件夹")
                            .icon(Icon::new(AppIcon::Folder).size(px(12.0)))
                            .on_click(cx.listener({
                                let dir = entry.path.clone();
                                move |this, _, window, cx| {
                                    this.navigate_to(tab_id, dir.clone(), window, cx)
                                }
                            })),
                    ),
            );
        }
        let Some(payload) = &self.preview.payload else {
            return body.child(self.render_preview_empty(cx));
        };
        let entry_path_for_action = entry.path.clone();
        let content = match payload {
            PreviewPayload::Image { path } => div()
                .id("preview-image")
                .size_full()
                .overflow_y_scroll()
                .p(px(12.0))
                .child(
                    div()
                        .w_full()
                        .rounded(px(RADIUS_CONTROL))
                        .bg(palette.hover)
                        .p(px(8.0))
                        .child(
                            img(path.clone())
                                .object_fit(ObjectFit::Contain)
                                .w_full()
                                .max_h(px(330.0))
                                .rounded(px(RADIUS_CONTROL)),
                        ),
                )
                .into_any_element(),
            PreviewPayload::Text {
                content,
                truncated,
                bytes,
                ..
            } => text_preview(
                content,
                *truncated,
                *bytes,
                false,
                palette,
                cx.theme().mono_font_family.clone(),
            ),
            PreviewPayload::Markdown {
                content,
                truncated,
                bytes,
                ..
            } => {
                let mut boxed = v_flex().size_full().p(px(12.0)).gap(px(6.0)).child(
                    TextView::markdown(
                        ElementId::Name(SharedString::from(format!(
                            "preview-md-{}",
                            self.preview.generation
                        ))),
                        content.clone(),
                    )
                    .selectable(true)
                    .text_size(px(12.0)),
                );
                if *truncated {
                    boxed = boxed.child(truncated_hint(*bytes, palette));
                }
                boxed.into_any_element()
            }
            PreviewPayload::Binary {
                hex,
                bytes,
                truncated,
            } => v_flex()
                .id("preview-binary")
                .size_full()
                .overflow_y_scroll()
                .p(px(12.0))
                .gap(px(4.0))
                .child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(10.5))
                        .line_height(px(14.0))
                        .text_color(palette.secondary)
                        .child(hex.clone()),
                )
                .when(*truncated, |this| {
                    this.child(truncated_hint(*bytes, palette))
                })
                .into_any_element(),
            PreviewPayload::Archive { format, size } => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .p(px(24.0))
                .child(
                    Icon::new(AppIcon::FileArchive)
                        .size(px(40.0))
                        .text_color(palette.secondary),
                )
                .child(div().text_size(px(13.0)).font_medium().child("内部压缩包"))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.tertiary)
                        .child(format!("{}  ·  {}", format.label(), format_size(*size))),
                )
                .child(
                    Button::new("preview-open-nested")
                        .primary()
                        .small()
                        .label("浏览内部压缩包")
                        .icon(Icon::new(AppIcon::FolderOpen).size(px(12.0)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_nested(tab_id, entry_path_for_action.clone(), window, cx)
                        })),
                )
                .into_any_element(),
            PreviewPayload::Unsupported { reason } => {
                error_state(reason.clone(), palette).into_any_element()
            }
        };
        body.child(animate_element(
            !cx.reduce_motion(),
            ElementId::Name(SharedString::from(format!(
                "preview-content-{}",
                self.preview.generation
            ))),
            Animation::new(MOTION_FADE).with_easing(ease_standard()),
            div().size_full().child(content),
            |this, t| this.opacity(0.5 + 0.5 * t),
        ))
    }

    fn render_preview_empty(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(tab) = self.active_tab() else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child("没有打开的压缩包")
                .into_any_element();
        };
        let archive = tab.archive();
        let ratio = format_ratio(archive.total_size, archive.physical_size);
        v_flex()
            .size_full()
            .id("preview-empty-scroll")
            .overflow_y_scroll()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .p(px(22.0))
            .child(
                Icon::new(AppIcon::Archive)
                    .size(px(44.0))
                    .text_color(palette.secondary),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .font_medium()
                    .max_w(px(260.0))
                    .truncate()
                    .child(archive.display_name.clone()),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.tertiary)
                    .child(format!(
                        "{} 个文件  ·  {}",
                        format_count(archive.file_count()),
                        format_size(archive.total_size)
                    )),
            )
            .child(
                h_flex()
                    .gap(px(18.0))
                    .pt(px(4.0))
                    .child(info_stat(
                        "格式",
                        archive.format.label().to_string(),
                        palette,
                    ))
                    .child(info_stat("压缩率", ratio, palette))
                    .child(info_stat(
                        "条目",
                        format_count(archive.entries.len()),
                        palette,
                    )),
            )
            .child(
                div()
                    .pt(px(8.0))
                    .text_size(px(10.5))
                    .text_color(palette.tertiary)
                    .text_center()
                    .child("选择文件查看内容预览\n双击压缩包可继续浏览内部"),
            )
            .into_any_element()
    }

    fn render_preview_footer(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let Some((tab_id, archive, entry)) = self.preview_selection() else {
            return div().h(px(0.0)).into_any_element();
        };
        let path = entry.path.clone();
        let encrypted = entry.encrypted;
        v_flex()
            .flex_shrink_0()
            .border_t_1()
            .border_color(palette.separator)
            .bg(palette.hover)
            .child(
                v_flex()
                    .gap(px(4.0))
                    .px(px(12.0))
                    .pt(px(8.0))
                    .child(meta_row(
                        "类型",
                        {
                            let visual = file_visual_for(
                                &entry.path,
                                entry.is_dir,
                                palette.accent,
                                palette.dark,
                            );
                            visual.label.to_string()
                        },
                        palette,
                    ))
                    .child(meta_row(
                        "大小",
                        if entry.is_dir {
                            "—".to_string()
                        } else {
                            format_size(entry.size)
                        },
                        palette,
                    ))
                    .child(meta_row(
                        "压缩后",
                        if entry.is_dir {
                            "—".to_string()
                        } else {
                            format_size_opt(entry.compressed_size)
                        },
                        palette,
                    ))
                    .child(meta_row("修改", format_date_full(entry.modified), palette))
                    .when_some(entry.crc, |this, crc| {
                        this.child(meta_row("CRC32", format!("{crc:08X}"), palette))
                    })
                    .when(encrypted, |this| {
                        this.child(meta_row("状态", "已加密", palette))
                    }),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .when(!entry.is_dir, |this| {
                        this.child(
                            Button::new("preview-extract")
                                .primary()
                                .small()
                                .label("解压此文件")
                                .icon(Icon::new(AppIcon::Download).size(px(12.0)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let _ = &archive;
                                    this.open_extract_dialog(
                                        tab_id,
                                        Some(vec![path.clone()]),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("preview-shelf")
                                .outline()
                                .small()
                                .label(format!("加入{}", self.shelf_label()))
                                .icon(Icon::new(AppIcon::Inbox).size(px(12.0)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_preview_to_shelf(window, cx)
                                })),
                        )
                    })
                    .when(entry.is_archive(), |this| {
                        this.child(
                            icon_button("preview-inner", AppIcon::FolderOpen, "浏览内部压缩包")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_folder_for_preview(window, cx)
                                })),
                        )
                    }),
            )
            .child(div().h(px(4.0)))
            .into_any_element()
    }

    fn render_job_card(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(job) = &self.job else {
            return div().into_any_element();
        };
        let progress = job
            .progress
            .lock()
            .map(|value| value.clone())
            .unwrap_or_default();
        let percent = (progress.fraction() * 100.0).round() as u32;
        let indeterminate = progress.total == 0;
        let card = popover_surface(palette)
            .v_flex()
            .absolute()
            .right(px(14.0))
            .bottom(px(38.0))
            .w(px(330.0))
            .gap(px(7.0))
            .p(px(12.0))
            .child(
                h_flex()
                    .gap(px(7.0))
                    .items_center()
                    .child(Spinner::new().color(palette.accent))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.5))
                            .font_medium()
                            .child(job.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_features(tabular_numbers())
                            .text_color(palette.secondary)
                            .child(if indeterminate {
                                String::new()
                            } else {
                                format!("{percent}%")
                            }),
                    )
                    .child(
                        Button::new("job-cancel")
                            .ghost()
                            .small()
                            .disabled(job.cancelling)
                            .label(if job.cancelling {
                                "正在取消…"
                            } else {
                                "取消"
                            })
                            .on_click(cx.listener(|this, _, _window, cx| this.cancel_job(cx))),
                    ),
            )
            .child(
                Progress::new(("job-progress", job.id))
                    .small()
                    .color(palette.control)
                    .value(progress.fraction() * 100.0)
                    .loading(indeterminate)
                    .accessibility_label(job.title.clone()),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(10.5))
                    .text_color(palette.tertiary)
                    .child({
                        let mut text = String::new();
                        if progress.files_total > 0 {
                            text.push_str(&format!(
                                "{}/{}  ",
                                progress.files_done, progress.files_total
                            ));
                        }
                        if progress.current.is_empty() {
                            text.push_str("处理中…");
                        } else {
                            text.push_str(&progress.current);
                        }
                        text
                    }),
            );
        animate_element(
            !cx.reduce_motion(),
            "job-card",
            Animation::new(MOTION_FAST).with_easing(ease_enter()),
            card,
            |this, t| this.opacity(t).bottom(px(38.0 - 6.0 * (1.0 - t))),
        )
    }

    fn render_toast(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(toast) = &self.toast else {
            return div().into_any_element();
        };
        let (icon, icon_color) = match toast.kind {
            ToastKind::Info => (AppIcon::Info, palette.info),
            ToastKind::Success => (AppIcon::Check, palette.success),
            ToastKind::Warning => (AppIcon::TriangleAlert, palette.warning),
            ToastKind::Error => (AppIcon::CircleAlert, palette.danger),
        };
        let generation = toast.generation;
        let pill = popover_surface(palette)
            .h_flex()
            .id("toast-pill")
            .role(if matches!(toast.kind, ToastKind::Error) {
                Role::Alert
            } else {
                Role::Status
            })
            .max_w(px(520.0))
            .gap(px(8.0))
            .items_center()
            .px(px(16.0))
            .py(px(10.0))
            .child(Icon::new(icon).size(px(15.0)).text_color(icon_color))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_medium()
                    .text_color(palette.text)
                    .child(toast.message.clone()),
            );
        h_flex()
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(41.0))
            .justify_center()
            .child(animate_element(
                !cx.reduce_motion(),
                ElementId::Name(SharedString::from(format!("toast-{}", generation))),
                Animation::new(MOTION_FAST).with_easing(ease_enter()),
                pill,
                |this, t| this.opacity(t).mt(px(8.0) * (1.0 - t)),
            ))
            .into_any_element()
    }

    fn render_hover_preview(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let Some(hover) = &self.hover else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let width = px(300.0);
        let x = (hover.pos.x + px(18.0))
            .min(viewport.width - width - px(14.0))
            .max(px(12.0));
        let y = (hover.pos.y + px(14.0))
            .min(viewport.height - px(250.0))
            .max(px(54.0));
        let visual = file_visual_for(&hover.path, false, palette.accent, palette.dark);
        let entry = self
            .active_tab()
            .and_then(|tab| tab.archive().entry_by_path(&hover.path).cloned());
        let name = hover
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&hover.path)
            .to_string();
        let mut card = popover_surface(palette)
            .v_flex()
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .gap(px(8.0))
            .p(px(11.0))
            .opacity(0.97)
            .child(
                h_flex()
                    .gap(px(7.0))
                    .items_center()
                    .child(
                        Icon::new(visual.icon)
                            .size(px(18.0))
                            .text_color(visual.color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .font_medium()
                            .child(name),
                    )
                    .when(hover.password_needed, |this| {
                        this.child(
                            Icon::new(AppIcon::Lock)
                                .size(px(11.0))
                                .text_color(palette.warning),
                        )
                    }),
            );
        card = card.child(match &hover.payload {
            Some(PreviewPayload::Image { path }) => div()
                .w_full()
                .h(px(128.0))
                .rounded(px(RADIUS_CONTROL))
                .bg(palette.hover)
                .overflow_hidden()
                .child(img(path.clone()).object_fit(ObjectFit::Contain).size_full())
                .into_any_element(),
            Some(PreviewPayload::Text { content, .. })
            | Some(PreviewPayload::Markdown { content, .. }) => {
                let snippet: String = content.chars().take(360).collect();
                let truncated = content.chars().count() > 360;
                div()
                    .h(px(104.0))
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(RADIUS_CONTROL))
                    .bg(palette.hover)
                    .p(px(8.0))
                    .text_size(px(10.0))
                    .line_height(px(13.0))
                    .text_color(palette.secondary)
                    .child(if truncated {
                        format!("{snippet}…")
                    } else {
                        snippet
                    })
                    .into_any_element()
            }
            Some(PreviewPayload::Binary { hex, .. }) => div()
                .max_h(px(96.0))
                .overflow_hidden()
                .rounded(px(RADIUS_CONTROL))
                .bg(palette.hover)
                .p(px(7.0))
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(9.5))
                .line_height(px(12.0))
                .text_color(palette.secondary)
                .child(hex.clone())
                .into_any_element(),
            Some(PreviewPayload::Archive { format, .. }) => h_flex()
                .gap(px(7.0))
                .items_center()
                .rounded(px(RADIUS_CONTROL))
                .bg(palette.hover)
                .p(px(9.0))
                .child(
                    Icon::new(AppIcon::Archive)
                        .size(px(18.0))
                        .text_color(palette.accent),
                )
                .child(
                    v_flex()
                        .gap(px(1.0))
                        .child(div().text_size(px(11.0)).font_medium().child("内部压缩包"))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(palette.tertiary)
                                .child(format.label()),
                        ),
                )
                .into_any_element(),
            Some(PreviewPayload::Unsupported { reason }) => div()
                .text_size(px(10.5))
                .text_color(palette.tertiary)
                .p(px(6.0))
                .child(reason.clone())
                .into_any_element(),
            None => h_flex()
                .gap(px(7.0))
                .items_center()
                .justify_center()
                .h(px(56.0))
                .when(hover.password_needed, |this| {
                    this.child(
                        Icon::new(AppIcon::Lock)
                            .size(px(16.0))
                            .text_color(palette.warning),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(palette.tertiary)
                            .child("已加密，双击后输入密码"),
                    )
                })
                .when(!hover.password_needed && hover.loading, |this| {
                    this.child(Spinner::new().color(palette.accent)).child(
                        div()
                            .text_size(px(11.0))
                            .text_color(palette.secondary)
                            .child("正在载入…"),
                    )
                })
                .when(!hover.password_needed && !hover.loading, |this| {
                    this.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(palette.secondary)
                            .child("无法预览此文件"),
                    )
                })
                .into_any_element(),
        });
        if let Some(entry) = entry {
            card = card.child(
                h_flex()
                    .gap(px(8.0))
                    .text_size(px(10.0))
                    .text_color(palette.tertiary)
                    .child(format_size(entry.size))
                    .child("·")
                    .child(format_date(entry.modified)),
            );
        }
        animate_element(
            !cx.reduce_motion(),
            ElementId::Name(SharedString::from(format!("hover-{}", hover.generation))),
            Animation::new(MOTION_FADE).with_easing(ease_standard()),
            card,
            |this, t| this.opacity(0.97 * t),
        )
    }

    fn render_context_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(menu) = &self.menu else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let menu_width = 276.0;
        let x = menu
            .pos
            .x
            .min(viewport.width - px(menu_width) - px(10.0))
            .max(px(8.0));
        let kind = menu.kind;
        let target = menu.target_path.clone();
        let mut items: Vec<MenuRow> = Vec::new();

        match kind {
            MenuKind::Row => {
                let row = target.as_ref().and_then(|path| {
                    self.active_tab()
                        .and_then(|tab| tab.visible.iter().find(|row| &row.path == path).cloned())
                });
                let Some(row) = row else {
                    return div().into_any_element();
                };
                let is_archive = row.is_archive;
                let can_edit = self.active_tab().map(|tab| tab.editable()).unwrap_or(false);
                if !row.is_dir {
                    items.push(context_item(
                        "ctx-quicklook",
                        "快速预览",
                        AppIcon::Eye,
                        Some("空格"),
                        MenuItemState::Enabled,
                        cx.listener(|this, _, window, cx| {
                            this.menu = None;
                            let _ = this.quick_look_selected(window, cx);
                        }),
                    ));
                }
                items.push(context_item(
                    "ctx-extract",
                    if row.is_dir {
                        "解压文件夹"
                    } else {
                        "解压到…"
                    },
                    AppIcon::Download,
                    Some(&primary_shortcut("E")),
                    MenuItemState::Enabled,
                    cx.listener(|this, _, window, cx| this.menu_extract(window, cx)),
                ));
                if self.archive_window.is_none() {
                    items.push(context_item(
                        "ctx-shelf",
                        &format!("加入{}", self.shelf_label()),
                        AppIcon::Inbox,
                        None,
                        MenuItemState::Enabled,
                        cx.listener(|this, _, window, cx| this.menu_add_to_shelf(window, cx)),
                    ));
                }
                if is_archive {
                    items.push(context_item(
                        "ctx-inner",
                        "打开内部压缩包",
                        AppIcon::FolderOpen,
                        None,
                        MenuItemState::Enabled,
                        cx.listener(|this, _, window, cx| this.menu_open_nested(window, cx)),
                    ));
                }
                items.push(menu_separator(palette));
                items.push(context_item(
                    "ctx-rename",
                    "重命名…",
                    AppIcon::Pencil,
                    None,
                    MenuItemState::enabled(can_edit && row.entry_index.is_some()),
                    cx.listener(|this, _, window, cx| this.menu_rename(window, cx)),
                ));
                items.push(context_item(
                    "ctx-delete",
                    "删除",
                    AppIcon::Trash,
                    Some("Del"),
                    MenuItemState::danger(can_edit),
                    cx.listener(|this, _, window, cx| this.menu_delete(window, cx)),
                ));
                items.push(menu_separator(palette));
                items.push(context_item(
                    "ctx-copy",
                    "复制路径",
                    AppIcon::Copy,
                    None,
                    MenuItemState::Enabled,
                    cx.listener(|this, _, _window, cx| this.menu_copy_path(cx)),
                ));
                if self.archive_window.is_none() {
                    items.push(context_item(
                        "ctx-reveal",
                        "在文件管理器中显示压缩包",
                        AppIcon::SquareArrowOutUpRight,
                        None,
                        MenuItemState::Enabled,
                        cx.listener(|this, _, _window, cx| this.menu_reveal_archive(cx)),
                    ));
                }
            }
            MenuKind::More => {
                let has_tab = self.active_tab().is_some();
                if self.archive_window.is_some() {
                    items.push(context_item(
                        "more-add-files",
                        "添加文件到压缩包…",
                        AppIcon::FolderPlus,
                        None,
                        MenuItemState::enabled(self.active_tab().is_some_and(|tab| tab.editable())),
                        cx.listener(|this, _, window, cx| {
                            this.menu = None;
                            this.add_files_to_archive(window, cx);
                        }),
                    ));
                    items.push(menu_separator(palette));
                }
                items.push(context_item(
                    "more-extract-all",
                    "解压全部",
                    AppIcon::Download,
                    Some(&primary_shortcut("E")),
                    MenuItemState::enabled(has_tab),
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        if let Some(tab) = this.active_tab() {
                            let tab_id = tab.id;
                            this.open_extract_dialog(tab_id, Some(Vec::new()), window, cx);
                        }
                    }),
                ));
                items.push(context_item(
                    "more-save-as",
                    "另存为副本…",
                    AppIcon::Copy,
                    None,
                    MenuItemState::enabled(
                        self.active_tab().map(|tab| tab.editable()).unwrap_or(false),
                    ),
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.save_archive_as(window, cx);
                    }),
                ));
                items.push(menu_separator(palette));
                items.push(context_item(
                    "more-select-all",
                    "全选",
                    AppIcon::Check,
                    Some(&primary_shortcut("A")),
                    MenuItemState::enabled(has_tab),
                    cx.listener(|this, _, _window, cx| {
                        this.menu = None;
                        this.select_all(cx);
                    }),
                ));
                if self.archive_window.is_none() {
                    items.push(context_item(
                        "more-preview",
                        if self.preview_visible() {
                            "隐藏预览面板"
                        } else {
                            "显示预览面板"
                        },
                        AppIcon::PanelRight,
                        Some(&primary_shortcut("P")),
                        MenuItemState::Enabled,
                        cx.listener(|this, _, _window, cx| {
                            this.menu = None;
                            this.toggle_preview(cx);
                        }),
                    ));
                }
                if self.archive_window.is_none() {
                    items.push(context_item(
                        "more-settings",
                        "设置…",
                        AppIcon::Settings,
                        Some(&primary_shortcut(",")),
                        MenuItemState::Enabled,
                        cx.listener(|this, _, window, cx| {
                            this.menu = None;
                            this.open_settings(window, cx);
                        }),
                    ));
                }
            }
            MenuKind::Documents => {
                items.push(MenuRow::Decoration {
                    height: px(24.0),
                    element: h_flex()
                        .h(px(24.0))
                        .flex_shrink_0()
                        .items_center()
                        .px(px(13.0))
                        .text_size(px(12.0))
                        .text_color(palette.secondary)
                        .child("已打开的压缩包")
                        .into_any_element(),
                });
                for (index, tab) in self.tabs.iter().enumerate() {
                    let tab_id = tab.id;
                    let title = tab.title();
                    let is_active = self.active == Some(index);
                    let nested = tab.stack.len() > 1;
                    items.push(context_item(
                        ElementId::Name(SharedString::from(format!("doc-menu-{}", tab_id))),
                        &title,
                        if is_active {
                            AppIcon::Check
                        } else if nested {
                            AppIcon::Layers
                        } else {
                            AppIcon::FileArchive
                        },
                        if is_active { Some("当前") } else { None },
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.menu = None;
                            this.set_active_tab(index, window, cx);
                        }),
                    ));
                }
                if let Some(tab_id) = self.active_tab().map(|tab| tab.id) {
                    items.push(menu_separator(palette));
                    items.push(context_item(
                        "doc-close",
                        "关闭当前压缩包",
                        AppIcon::X,
                        Some(&primary_shortcut("W")),
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.menu = None;
                            this.close_tab(tab_id, window, cx);
                        }),
                    ));
                }
            }
            MenuKind::Sort => {
                let Some(tab) = self.active_tab() else {
                    return div().into_any_element();
                };
                let tab_id = tab.id;
                for (id, label, key) in [
                    ("sort-name", "按名称", SortKey::Name),
                    ("sort-size", "按大小", SortKey::Size),
                    ("sort-packed", "按压缩后大小", SortKey::Compressed),
                    ("sort-modified", "按修改日期", SortKey::Modified),
                ] {
                    let selected = tab.sort_key == key;
                    items.push(context_item(
                        id,
                        label,
                        if selected {
                            AppIcon::Check
                        } else {
                            AppIcon::ArrowUpDown
                        },
                        selected.then_some(if tab.sort_asc { "升序" } else { "降序" }),
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.set_sort(tab_id, key);
                            this.list_focus.focus(window, cx);
                            cx.notify();
                        }),
                    ));
                }
            }
            MenuKind::Shelf(id) => {
                let Some(item) = self.shelf.get(id) else {
                    return div().into_any_element();
                };
                let enabled = MenuItemState::enabled(self.job.is_none());
                if item.is_dir {
                    items.push(context_item(
                        "shelf-toggle-folder",
                        if item.expanded {
                            "折叠文件夹"
                        } else {
                            "展开文件夹"
                        },
                        if item.expanded {
                            AppIcon::ChevronRight
                        } else {
                            AppIcon::ChevronDown
                        },
                        None,
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.menu = None;
                            this.toggle_shelf_folder(id, window, cx);
                        }),
                    ));
                    items.push(context_item(
                        "shelf-create-child",
                        "新建子文件夹",
                        AppIcon::FolderPlus,
                        None,
                        enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.open_shelf_name_dialog(
                                ShelfNameAction::Create(Some(id)),
                                window,
                                cx,
                            )
                        }),
                    ));
                    items.push(context_item(
                        "shelf-add-child",
                        "添加文件或文件夹…",
                        AppIcon::Plus,
                        None,
                        enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.shelf_pick_files(Some(id), window, cx)
                        }),
                    ));
                    items.push(menu_separator(palette));
                }
                items.push(context_item(
                    "shelf-rename",
                    "重命名",
                    AppIcon::Pencil,
                    Some("F2"),
                    enabled,
                    cx.listener(move |this, _, window, cx| {
                        this.open_shelf_name_dialog(ShelfNameAction::Rename(id), window, cx)
                    }),
                ));
                items.push(context_item(
                    "shelf-remove",
                    &format!("从{}移除", self.shelf_label()),
                    AppIcon::X,
                    None,
                    MenuItemState::enabled(self.job.is_none()),
                    cx.listener(|this, _, window, cx| this.remove_shelf_from_menu(window, cx)),
                ));
            }
        }

        let menu_height = (items.iter().map(MenuRow::height).sum::<Pixels>() + px(14.0))
            .min(px(384.0))
            .min(viewport.height - px(16.0));
        let y = if menu.pos.y + menu_height <= viewport.height - px(8.0) {
            menu.pos.y
        } else {
            menu.pos.y - menu_height
        }
        .clamp(px(8.0), viewport.height - menu_height - px(8.0));
        let scroll = window
            .use_keyed_state("context-menu-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let mut focus_handles = Vec::new();
        let rendered_items = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let (element, focus) = item.render(window, cx, menu.return_focus.clone(), palette);
                if let Some(focus) = focus {
                    focus_handles.push((index, focus));
                }
                element
            })
            .collect::<Vec<_>>();
        if self.menu_focus.is_focused(window) {
            scroll.set_offset(point(px(0.0), px(0.0)));
            if let Some((_, first)) = focus_handles.first().cloned() {
                let container = self.menu_focus.clone();
                window.on_next_frame(move |window, cx| {
                    if container.is_focused(window) {
                        window.focus(&first, cx);
                    }
                });
            }
        }
        let panel = popover_surface(palette)
            .v_flex()
            .absolute()
            .left(x)
            .top(y)
            .w(px(menu_width))
            .max_h(menu_height)
            .id("context-menu-content")
            .role(Role::Menu)
            .aria_label("操作菜单")
            .py(px(6.0))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rendered_items);
        modal_backdrop()
            .id("menu-backdrop")
            .occlude()
            .tab_group()
            .track_focus(&self.menu_focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let count = focus_handles.len();
                if event.keystroke.key == "escape" {
                    this.close_menu(window, cx);
                } else if count > 0 {
                    let current = focus_handles
                        .iter()
                        .position(|(_, handle)| handle.is_focused(window));
                    let next = match event.keystroke.key.as_str() {
                        "down" => current.map_or(0, |i| (i + 1) % count),
                        "up" => current.map_or(count - 1, |i| (i + count - 1) % count),
                        "home" => 0,
                        "end" => count - 1,
                        _ => return,
                    };
                    let (index, handle) = &focus_handles[next];
                    scroll.scroll_to_item(*index);
                    window.focus(handle, cx);
                } else {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
            )
            .child(animate_element(
                !cx.reduce_motion(),
                "context-menu",
                Animation::new(MOTION_FADE).with_easing(ease_enter()),
                panel,
                |this, t| this.opacity(0.5 + 0.5 * t),
            ))
            .focus_trap("context-menu-focus-trap", &self.menu_focus)
            .into_any_element()
    }

    fn render_quicklook(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(quicklook) = &self.quicklook else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let width = (viewport.width - px(92.0)).min(px(980.0));
        let height = (viewport.height - px(112.0)).min(px(760.0));
        let visual = file_visual_for(&quicklook.entry.path, false, palette.accent, palette.dark);
        let edit = quicklook.edit.as_ref();
        let saving = edit.is_some_and(|edit| edit.saving);
        let can_edit = quicklook.can_edit();
        let body = if let Some(edit) = edit {
            div()
                .size_full()
                .p(px(14.0))
                .child(
                    Textarea::new(&edit.input)
                        .aria_label("文件内容")
                        .readonly(saving)
                        .w_full()
                        .h(relative(1.0))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_size(px(13.0))
                        .line_height(px(20.0)),
                )
                .into_any_element()
        } else {
            match &quicklook.payload {
                Some(PreviewPayload::Image { path }) => div()
                    .size_full()
                    .p(px(18.0))
                    .child(img(path.clone()).object_fit(ObjectFit::Contain).size_full())
                    .into_any_element(),
                Some(PreviewPayload::Text { content, .. }) => div()
                    .id("quicklook-text")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(28.0))
                    .child(
                        div()
                            .max_w(px(800.0))
                            .mx_auto()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.text)
                            .child(content.clone()),
                    )
                    .into_any_element(),
                Some(PreviewPayload::Markdown { content, .. }) => div()
                    .id("quicklook-md")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(30.0))
                    .child(
                        div().max_w(px(760.0)).mx_auto().child(
                            TextView::markdown(
                                ElementId::Name(SharedString::from("quicklook-markdown")),
                                content.clone(),
                            )
                            .selectable(true)
                            .text_size(px(13.0)),
                        ),
                    )
                    .into_any_element(),
                Some(PreviewPayload::Binary { hex, .. }) => div()
                    .id("quicklook-binary")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(26.0))
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(11.0))
                            .line_height(px(15.0))
                            .text_color(palette.secondary)
                            .child(hex.clone()),
                    )
                    .into_any_element(),
                Some(PreviewPayload::Archive { format, size }) => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(12.0))
                    .child(
                        Icon::new(AppIcon::FileArchive)
                            .size(px(52.0))
                            .text_color(palette.secondary),
                    )
                    .child(div().text_size(px(18.0)).font_medium().child("内部压缩包"))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(palette.tertiary)
                            .child(format!("{}  ·  {}", format.label(), format_size(*size))),
                    )
                    .child(
                        Button::new("quicklook-open-inner")
                            .primary()
                            .label("关闭预览并浏览")
                            .disabled(self.job.is_some())
                            .icon(Icon::new(AppIcon::FolderOpen).size(px(14.0)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse_quick_look_archive(window, cx)
                            })),
                    )
                    .into_any_element(),
                Some(PreviewPayload::Unsupported { reason }) => {
                    error_state(reason.clone(), palette).into_any_element()
                }
                None => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .when(quicklook.loading, |this| {
                        this.child(Spinner::new().color(palette.accent)).child(
                            div()
                                .text_size(px(11.5))
                                .text_color(palette.tertiary)
                                .child("正在准备快速预览…"),
                        )
                    })
                    .when(quicklook.password_needed, |this| {
                        this.child(
                            Icon::new(AppIcon::Lock)
                                .size(px(34.0))
                                .text_color(palette.warning),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_medium()
                                .child("此文件已加密"),
                        )
                        .child(
                            Button::new("quicklook-unlock")
                                .primary()
                                .label("输入密码")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.unlock_quicklook(window, cx)
                                })),
                        )
                    })
                    .when_some(quicklook.error.clone(), |this, error| {
                        this.child(error_state(error, palette)).when(
                            quicklook.entry.encrypted,
                            |this| {
                                this.child(
                                    Button::new("quicklook-retry-password")
                                        .primary()
                                        .small()
                                        .label("重新输入密码")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.unlock_quicklook(window, cx)
                                        })),
                                )
                            },
                        )
                    })
                    .into_any_element(),
            }
        };
        let dirty = quicklook.dirty(cx);
        let busy = self.job.is_some();
        let (status, status_color) = if saving {
            ("正在保存到压缩包…".into(), palette.secondary)
        } else if busy {
            ("正在解压…".into(), palette.secondary)
        } else if let Some(edit) = edit {
            if let Some(error) = &edit.error {
                (error.clone(), palette.danger)
            } else if dirty {
                ("有未保存的修改".into(), palette.warning)
            } else {
                ("保存将更新压缩包中的原文件".into(), palette.secondary)
            }
        } else if quicklook.saved {
            ("已保存到压缩包".into(), palette.success)
        } else {
            match &quicklook.payload {
                Some(PreviewPayload::Text {
                    truncated: true,
                    bytes,
                    ..
                })
                | Some(PreviewPayload::Markdown {
                    truncated: true,
                    bytes,
                    ..
                }) => (
                    format!("文件大小 {}，仅显示部分内容", format_size(*bytes)),
                    palette.secondary,
                ),
                Some(PreviewPayload::Text { encoding: None, .. })
                | Some(PreviewPayload::Markdown { encoding: None, .. }) => {
                    ("此编码仅支持预览".into(), palette.secondary)
                }
                Some(PreviewPayload::Text { .. } | PreviewPayload::Markdown { .. })
                    if !can_edit =>
                {
                    ("此文件只读".into(), palette.secondary)
                }
                _ => ("点击右上角关闭预览".into(), palette.tertiary),
            }
        };
        let footer = h_flex()
            .min_h(px(46.0))
            .flex_shrink_0()
            .items_center()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(palette.separator)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.5))
                    .text_color(status_color)
                    .child(status),
            )
            .child(if let Some(job) = &self.job {
                Button::new("quicklook-cancel-job")
                    .outline()
                    .small()
                    .disabled(job.cancelling)
                    .label(if job.cancelling {
                        "正在取消…"
                    } else {
                        "取消任务"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_job(cx)))
                    .into_any_element()
            } else if edit.is_some() {
                h_flex()
                    .gap(px(8.0))
                    .child(
                        Button::new("quicklook-cancel-edit")
                            .outline()
                            .small()
                            .label("取消编辑")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.leave_quick_look(false, window, cx)
                            })),
                    )
                    .child(
                        Button::new("quicklook-save")
                            .primary()
                            .small()
                            .disabled(!dirty)
                            .label("保存")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_quick_look(window, cx)),
                            ),
                    )
                    .into_any_element()
            } else {
                let extract = Button::new("quicklook-extract")
                    .small()
                    .label("解压此文件")
                    .icon(Icon::new(AppIcon::Download).size(px(12.0)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(quicklook) = &this.quicklook {
                            this.open_extract_dialog(
                                quicklook.tab_id,
                                Some(vec![quicklook.entry.path.clone()]),
                                window,
                                cx,
                            );
                        }
                    }));
                h_flex()
                    .gap(px(8.0))
                    .child(if can_edit {
                        extract.outline()
                    } else {
                        extract.primary()
                    })
                    .when(can_edit, |this| {
                        this.child(
                            Button::new("quicklook-edit")
                                .primary()
                                .small()
                                .label("编辑")
                                .icon(Icon::new(AppIcon::Pencil).size(px(12.0)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit_quick_look(window, cx)
                                })),
                        )
                    })
                    .into_any_element()
            });
        modal_backdrop()
            .id("quicklook-backdrop")
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(animate_element(
                !cx.reduce_motion(),
                "quicklook-scrim",
                Animation::new(MOTION_FAST).with_easing(ease_standard()),
                modal_backdrop().bg(palette.preview_scrim),
                |this, t| this.opacity(t),
            ))
            .child(animate_element(
                !cx.reduce_motion(),
                "quicklook",
                Animation::new(MOTION_FAST).with_easing(ease_enter()),
                dialog_surface(palette)
                    .v_flex()
                    .id("quicklook-panel")
                    .track_focus(&self.quicklook_focus)
                    .tab_group()
                    .key_context("QuickLook")
                    .role(Role::Dialog)
                    .aria_label("快速预览")
                    .on_action(cx.listener(|this, _: &SaveQuickLook, window, cx| {
                        this.save_quick_look(window, cx)
                    }))
                    .w(width)
                    .h(height)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .h(px(52.0))
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(9.0))
                            .px(px(16.0))
                            .border_b_1()
                            .border_color(palette.separator)
                            .child(
                                Icon::new(visual.icon)
                                    .size(px(22.0))
                                    .text_color(visual.color),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_medium()
                                            .child(quicklook.entry.name().to_owned()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.0))
                                            .text_color(palette.tertiary)
                                            .child(quicklook.entry.path.clone()),
                                    ),
                            )
                            .when(self.archive_window.is_none(), |this| {
                                this.child(
                                    Button::new("quicklook-reveal")
                                        .ghost()
                                        .compact()
                                        .icon(
                                            Icon::new(AppIcon::SquareArrowOutUpRight)
                                                .size(px(14.0)),
                                        )
                                        .tooltip("显示压缩包位置")
                                        .accessibility_label("显示压缩包位置")
                                        .on_click(cx.listener(|this, _, _, _| {
                                            if let Some(quicklook) = &this.quicklook {
                                                reveal_in_file_manager(
                                                    &quicklook.archive.display_path,
                                                );
                                            }
                                        })),
                                )
                            })
                            .child(
                                Button::new("quicklook-close")
                                    .ghost()
                                    .compact()
                                    .accessibility_label("关闭快速预览")
                                    .tooltip("关闭快速预览")
                                    .disabled(busy)
                                    .icon(Icon::new(AppIcon::X).size(px(14.0)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.leave_quick_look(true, window, cx)
                                    })),
                            ),
                    )
                    .child(div().flex_1().min_h_0().overflow_hidden().child(body))
                    .child(footer)
                    .focus_trap("quicklook-focus-trap", &self.quicklook_focus),
                |this, t| this.opacity(t).mt(px(10.0) * (1.0 - t)),
            ))
            .into_any_element()
    }

    fn render_modal(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(modal) = &self.modal else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let card: AnyElement = match modal {
            Modal::NewArchive(modal) => {
                self.render_new_archive_modal(modal, viewport.height, window, cx)
            }
            Modal::Extract(modal) => self.render_extract_modal(modal, viewport.height, window, cx),
            Modal::Password(modal) => {
                self.render_password_modal(modal, viewport.height, window, cx)
            }
            Modal::Rename(modal) => self.render_rename_modal(modal, viewport.height, window, cx),
            Modal::ShelfName(modal) => self.render_shelf_name_modal(modal, viewport.height, cx),
            Modal::Confirm(modal) => self.render_confirm_modal(modal, viewport.height, window, cx),
            Modal::Settings => self.render_settings_modal(viewport.height, window, cx),
            Modal::Associations(state) => {
                self.render_associations_modal(state, viewport.height, cx)
            }
        };
        let title = match modal {
            Modal::NewArchive(_) => "新建压缩包",
            Modal::Extract(_) => "解压",
            Modal::Password(_) => "输入密码",
            Modal::Rename(_) => "重命名",
            Modal::ShelfName(_) => "文件盒名称",
            Modal::Confirm(modal) => modal.title.as_str(),
            Modal::Settings => "设置",
            Modal::Associations(_) => "文件关联",
        };
        modal_backdrop()
            .id("modal-backdrop")
            .track_focus(&self.modal_focus)
            .tab_group()
            .role(Role::Dialog)
            .aria_label(title.to_owned())
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(animate_element(
                !cx.reduce_motion(),
                "modal-scrim",
                Animation::new(MOTION_FAST).with_easing(ease_standard()),
                modal_backdrop().bg(if self.quicklook.is_some() {
                    palette
                        .preview_scrim
                        .alpha(if palette.dark { 0.34 } else { 0.16 })
                } else {
                    palette.overlay
                }),
                |this, progress| this.opacity(progress),
            ))
            .when(self.quicklook.is_none(), |this| {
                this.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                )
            })
            .child(card)
            .focus_trap("modal-focus-trap", &self.modal_focus)
            .into_any_element()
    }
}

impl ZipBoxApp {
    fn render_new_archive_modal(
        &self,
        modal: &NewArchiveModal,
        viewport_h: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let dest_value = modal.dest.read(cx).value().to_string();
        let dest_exists = !dest_value.is_empty() && Path::new(&dest_value).exists();
        let password_enabled = modal.format.supports_password();
        let split_supported = modal.format.supports_split();

        let body = v_flex()
            .gap(px(16.0))
            .pt(px(4.0))
            .on_drop::<ExternalPaths>(cx.listener(
                |this, paths: &ExternalPaths, window, cx| {
                    this.add_sources_to_new_modal(paths.paths().to_vec(), window, cx);
                },
            ))
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.bg(palette.accent_soft)
            })
            .child(
                v_flex()
                    .gap(px(7.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(section_title("要压缩的内容", palette))
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(
                                        Button::new("new-add-files")
                                            .ghost()
                                            .small()
                                            .label("添加文件")
                                            .icon(Icon::new(AppIcon::FilePlus).size(px(12.0)))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_new_sources(false, window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("new-add-folder")
                                            .ghost()
                                            .small()
                                            .label("添加文件夹")
                                            .icon(Icon::new(AppIcon::FolderPlus).size(px(12.0)))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.pick_new_sources(true, window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .when(modal.sources.is_empty(), |this| {
                        this.child(
                            dropzone_surface(palette)
                                .v_flex()
                                .h(px(84.0))
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .child(
                                    Icon::new(AppIcon::Inbox)
                                        .size(px(19.0))
                                        .text_color(palette.tertiary),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_medium()
                                        .text_color(palette.secondary)
                                        .child("添加文件，或直接拖入文件"),
                                ),
                        )
                    })
                    .when(!modal.sources.is_empty(), |this| {
                        this.child(
                            v_flex()
                                .id("new-sources-scroll")
                                .gap(px(3.0))
                                .max_h(px(128.0))
                                .overflow_y_scroll()
                                .children(modal.sources.iter().enumerate().map(|(index, source)| {
                                    let name = source
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_else(|| source.display().to_string());
                                    let is_dir = source.is_dir();
                                    h_flex()
                                        .h(px(32.0))
                                        .gap(px(7.0))
                                        .px(px(8.0))
                                        .rounded(px(RADIUS_CONTROL))
                                        .bg(palette.hover)
                                        .child(
                                            Icon::new(if is_dir {
                                                AppIcon::Folder
                                            } else {
                                                AppIcon::File
                                            })
                                            .size(px(13.0))
                                            .text_color(if is_dir {
                                                palette.accent
                                            } else {
                                                palette.secondary
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.0))
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .max_w(px(250.0))
                                                .truncate()
                                                .text_size(px(10.0))
                                                .text_color(palette.tertiary)
                                                .child(source.display().to_string()),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "new-source-remove-{}",
                                                    index
                                                ))))
                                                .size(px(18.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(4.0))
                                                .hover(|this| this.bg(palette.hover))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.remove_new_source(index, window, cx)
                                                }))
                                                .child(
                                                    Icon::new(AppIcon::X)
                                                        .size(px(10.0))
                                                        .text_color(palette.tertiary),
                                                ),
                                        )
                                })),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title("保存到", palette))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                div().flex_1().child(
                                    Input::new(&modal.dest)
                                        .h(px(34.0))
                                        .aria_label("压缩包保存位置")
                                        .cleanable(false),
                                ),
                            )
                            .child(
                                Button::new("new-browse-dest")
                                    .outline()
                                    .small()
                                    .label("浏览…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_new_dest(window, cx)
                                    })),
                            ),
                    )
                    .when(dest_exists, |this| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(palette.warning)
                                .child("目标文件已存在，创建时将覆盖"),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap(px(16.0))
                    .items_start()
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .child(section_title("格式", palette))
                            .child(choice_group(
                                ChoiceGroupSpec { id: "new-format", label: "压缩格式", segment_width: 66.0 },
                                [
                                    ("new-fmt-zip", CreateFormat::Zip, CreateFormat::Zip.label()),
                                    ("new-fmt-7z", CreateFormat::SevenZ, CreateFormat::SevenZ.label()),
                                    ("new-fmt-tgz", CreateFormat::TarGz, CreateFormat::TarGz.label()),
                                ],
                                modal.format, palette,
                                cx.listener(|this, format: &CreateFormat, window, cx| {
                                    this.set_new_archive_format(*format, window, cx)
                                }),
                                window, cx,
                            )),
                    )
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .child(section_title("压缩级别", palette))
                            .child(choice_group(
                                ChoiceGroupSpec { id: "new-level", label: "压缩级别", segment_width: 64.0 },
                                [
                                    ("level-store", CompressionLevel::Store, CompressionLevel::Store.label()),
                                    ("level-fast", CompressionLevel::Fast, CompressionLevel::Fast.label()),
                                    ("level-normal", CompressionLevel::Normal, CompressionLevel::Normal.label()),
                                    ("level-ultra", CompressionLevel::Ultra, CompressionLevel::Ultra.label()),
                                ],
                                modal.level, palette,
                                cx.listener(|this, level: &CompressionLevel, _, cx| {
                                    if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                        modal.level = *level;
                                        modal.error = None;
                                    }
                                    cx.notify();
                                }),
                                window, cx,
                            )),
                    ),
            )
            .when(modal.format == CreateFormat::Zip, |this| {
                this.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(section_title("ZIP 压缩方法", palette))
                        .child(choice_group(
                            ChoiceGroupSpec { id: "new-method", label: "ZIP 压缩方法", segment_width: 92.0 },
                            [
                                ("method-deflate", ZipMethod::Deflate, ZipMethod::Deflate.label()),
                                ("method-store", ZipMethod::Store, ZipMethod::Store.label()),
                                ("method-zstd", ZipMethod::Zstd, ZipMethod::Zstd.label()),
                            ],
                            modal.method, palette,
                            cx.listener(|this, method: &ZipMethod, _, cx| {
                                if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                    modal.method = *method;
                                    modal.error = None;
                                }
                                cx.notify();
                            }),
                            window, cx,
                        )),
                )
            })
            .when(password_enabled, |this| {
                this.child(
                    v_flex()
                        .gap(px(6.0))
                        .child(section_title("加密", palette))
                        .child(
                            h_flex()
                                .gap(px(7.0))
                                .child(
                                    div().flex_1().child(
                                        Input::new(&modal.password)
                                            .h(px(34.0))
                                            .aria_label("密码（可选）")
                                            .mask_toggle(),
                                    ),
                                )
                                .child(
                                    div().flex_1().child(
                                        Input::new(&modal.password_confirm)
                                            .h(px(34.0))
                                            .aria_label("确认密码")
                                            .mask_toggle(),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(palette.tertiary)
                                .child(if modal.format == CreateFormat::Zip {
                                    "ZIP 使用 AES-256。Windows 资源管理器可能无法打开加密 ZIP，建议使用 7-Zip / WinRAR / Keka。"
                                } else {
                                    "7Z 使用 AES-256 并加密文件名，兼容 7-Zip / WinRAR。"
                                }),
                        ),
                )
            })
            .when(split_supported, |this| {
                this.child(
                    v_flex()
                        .gap(px(7.0))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(palette.hover)
                        .p(px(10.0))
                        .child(toggle_row(
                            "split-toggle",
                            "创建分卷压缩包",
                            "拆分为 .001 / .002 分卷，适合网盘与 U 盘",
                            modal.split_enabled,
                            palette,
                            cx.listener(|this, enabled: &bool, _window, cx| {
                                if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                    modal.split_enabled = *enabled;
                                    modal.error = None;
                                }
                                cx.notify();
                            }),
                        ))
                        .when(modal.split_enabled, |this| {
                            this.child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(choice_group(
                                        ChoiceGroupSpec { id: "split-size", label: "分卷大小", segment_width: 76.0 },
                                        [
                                            ("split-100", 0_usize, "100 MB"),
                                            ("split-700", 1, "700 MB"),
                                            ("split-1g", 2, "1 GB"),
                                            ("split-custom", 3, "自定义"),
                                        ],
                                        modal.split_preset, palette,
                                        cx.listener(|this, preset: &usize, _, cx| {
                                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                                modal.split_preset = *preset;
                                                modal.error = None;
                                            }
                                            cx.notify();
                                        }),
                                        window, cx,
                                    ))
                                    .when(modal.split_preset == 3, |this| {
                                        this.child(
                                            div().w(px(104.0)).child(
                                                Input::new(&modal.split_custom)
                                                    .h(px(32.0))
                                                    .aria_label("自定义分卷大小（MB）")
                                                    .cleanable(false),
                                            ),
                                        )
                                    }),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(palette.tertiary)
                                .child("ZIP / 7Z 分卷均兼容 7-Zip；7Z 分卷同时兼容 WinRAR。"),
                        ),
                )
            })
            .child(
                v_flex()
                    .gap(px(3.0))
                    .child(section_title("选项", palette))
                    .child(toggle_row(
                        "opt-hidden",
                        "包含隐藏文件",
                        "包括以点开头的文件和文件夹",
                        modal.include_hidden,
                        palette,
                        cx.listener(|this, enabled: &bool, _window, cx| {
                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                modal.include_hidden = *enabled;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(toggle_row(
                        "opt-junk",
                        "排除系统垃圾文件",
                        "忽略 .DS_Store、Thumbs.db、__MACOSX",
                        modal.exclude_junk,
                        palette,
                        cx.listener(|this, enabled: &bool, _window, cx| {
                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                modal.exclude_junk = *enabled;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(toggle_row(
                        "opt-open-after",
                        "创建后打开",
                        "完成压缩后在新标签页中浏览",
                        modal.open_after,
                        palette,
                        cx.listener(|this, enabled: &bool, _window, cx| {
                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                modal.open_after = *enabled;
                            }
                            cx.notify();
                        }),
                    )),
            )
            .when_some(modal.error.clone(), |this, error| {
                this.child(
                    h_flex()
                        .gap(px(6.0))
                        .items_center()
                        .child(
                            Icon::new(AppIcon::CircleAlert)
                                .size(px(12.0))
                                .text_color(palette.danger),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(palette.danger)
                                .child(error),
                        ),
                )
            });

        let footer =
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(palette.tertiary)
                        .child(if password_enabled {
                            "AES-256 · 跨平台"
                        } else {
                            "TAR.GZ · 通用 Linux 格式"
                        }),
                )
                .child(
                    h_flex()
                        .gap(px(7.0))
                        .child(Button::new("new-cancel").outline().label("取消").on_click(
                            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                        ))
                        .child(
                            Button::new("new-create")
                                .primary()
                                .label(if dest_exists {
                                    "覆盖并创建"
                                } else {
                                    "创建压缩包"
                                })
                                .icon(Icon::new(AppIcon::Archive).size(px(14.0)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_new_archive(window, cx)
                                })),
                        ),
                );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 620.0,
                title: "新建压缩包",
                subtitle: Some("支持 ZIP、7Z 与 TAR.GZ".to_string()),
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_extract_modal(
        &self,
        modal: &ExtractModal,
        viewport_h: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let dest_text = modal.dest.read(cx).value().to_string();
        let Some(tab) = self.tab_by_id(modal.tab_id) else {
            return div().into_any_element();
        };
        let archive = tab.archive();
        let selected_count = modal.selected.len();
        let dest_exists = Path::new(&dest_text).exists();
        let body = v_flex()
            .gap(px(16.0))
            .pt(px(4.0))
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title("解压范围", palette))
                    .when(selected_count > 0, |this| {
                        this.child(choice_group(
                            ChoiceGroupSpec {
                                id: "extract-scope",
                                label: "解压范围",
                                segment_width: 144.0,
                            },
                            [
                                (
                                    "scope-all",
                                    false,
                                    format!("全部 {} 项", archive.file_count()),
                                ),
                                (
                                    "scope-selected",
                                    true,
                                    format!("选中的 {selected_count} 项"),
                                ),
                            ],
                            modal.scope_selected,
                            palette,
                            cx.listener(|this, selected: &bool, _, cx| {
                                if let Some(Modal::Extract(modal)) = &mut this.modal {
                                    modal.scope_selected = *selected;
                                }
                                cx.notify();
                            }),
                            window,
                            cx,
                        ))
                    })
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(palette.tertiary)
                            .child(if modal.scope_selected {
                                format!("将解压选中的 {} 个项目", selected_count)
                            } else {
                                format!(
                                    "将解压全部 {} 个文件，共 {}",
                                    archive.file_count(),
                                    format_size(archive.total_size)
                                )
                            }),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title("解压到", palette))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                div().flex_1().child(
                                    Input::new(&modal.dest)
                                        .h(px(34.0))
                                        .aria_label("解压到")
                                        .cleanable(false),
                                ),
                            )
                            .child(
                                Button::new("extract-browse")
                                    .outline()
                                    .small()
                                    .label("浏览…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_extract_dest(window, cx)
                                    })),
                            ),
                    )
                    .when(dest_exists, |this| {
                        this.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(palette.tertiary)
                                .child("目标文件夹已存在，文件将合并到其中"),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title("同名文件", palette))
                    .child(choice_group(
                        ChoiceGroupSpec {
                            id: "extract-overwrite",
                            label: "同名文件",
                            segment_width: 88.0,
                        },
                        [
                            ("overwrite-replace", OverwriteMode::Overwrite, "覆盖"),
                            ("overwrite-skip", OverwriteMode::Skip, "跳过"),
                            ("overwrite-rename", OverwriteMode::Rename, "自动重命名"),
                        ],
                        modal.overwrite,
                        palette,
                        cx.listener(|this, mode: &OverwriteMode, _, cx| {
                            if let Some(Modal::Extract(modal)) = &mut this.modal {
                                modal.overwrite = *mode;
                            }
                            cx.notify();
                        }),
                        window,
                        cx,
                    )),
            )
            .when_some(modal.password.as_ref(), |this, password| {
                this.child(
                    v_flex()
                        .gap(px(6.0))
                        .child(section_title("密码", palette))
                        .child(
                            Input::new(password)
                                .h(px(34.0))
                                .aria_label("解压密码")
                                .mask_toggle(),
                        ),
                )
            })
            .child(toggle_row(
                "extract-open-after",
                "完成后打开文件夹",
                "解压完成后显示所在文件夹",
                modal.open_after,
                palette,
                cx.listener(|this, enabled: &bool, _window, cx| {
                    if let Some(Modal::Extract(modal)) = &mut this.modal {
                        modal.open_after = *enabled;
                    }
                    cx.notify();
                }),
            ))
            .when_some(modal.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(palette.danger)
                        .child(error),
                )
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                Button::new("extract-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                Button::new("extract-run")
                    .primary()
                    .label("开始解压")
                    .icon(Icon::new(AppIcon::Download).size(px(14.0)))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_extract(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 510.0,
                title: "解压",
                subtitle: Some(format!("来自 {}", archive.display_name)),
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_password_modal(
        &self,
        modal: &PasswordModal,
        viewport_h: Pixels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let body = v_flex()
            .gap(px(10.0))
            .pt(px(2.0))
            .child(
                h_flex()
                    .gap(px(9.0))
                    .items_center()
                    .p(px(10.0))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(palette.warning.alpha(0.10))
                    .child(
                        Icon::new(AppIcon::Lock)
                            .size(px(17.0))
                            .text_color(palette.warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.0))
                            .text_color(palette.secondary)
                            .child(modal.message.clone()),
                    ),
            )
            .child(
                Input::new(&modal.input)
                    .h(px(34.0))
                    .aria_label("密码")
                    .mask_toggle(),
            )
            .when_some(modal.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(palette.danger)
                        .child(error),
                )
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                Button::new("password-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                Button::new("password-unlock")
                    .primary()
                    .label("解锁")
                    .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 420.0,
                title: "输入密码",
                subtitle: Some("密码仅保存在本次会话中".to_string()),
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_rename_modal(
        &self,
        modal: &RenameModal,
        viewport_h: Pixels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let old_name = modal
            .old_path
            .rsplit('/')
            .next()
            .unwrap_or(&modal.old_path)
            .to_string();
        let body = v_flex()
            .gap(px(9.0))
            .pt(px(2.0))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(palette.tertiary)
                    .child(format!("当前名称：{old_name}")),
            )
            .child(Input::new(&modal.input).h(px(34.0)).aria_label("新名称"))
            .when(modal.is_dir, |this| {
                this.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(palette.tertiary)
                        .child("文件夹内的所有条目会一起重命名"),
                )
            })
            .when_some(modal.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(palette.danger)
                        .child(error),
                )
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                Button::new("rename-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                Button::new("rename-run")
                    .primary()
                    .label("重命名")
                    .on_click(cx.listener(|this, _, window, cx| this.submit_rename(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 440.0,
                title: "重命名",
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_confirm_modal(
        &self,
        modal: &ConfirmModal,
        viewport_h: Pixels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let tone = if modal.danger {
            palette.danger
        } else {
            palette.accent
        };
        let body = h_flex()
            .w_full()
            .gap(px(12.0))
            .items_start()
            .pt(px(4.0))
            .child(
                Icon::new(if modal.danger {
                    AppIcon::TriangleAlert
                } else {
                    AppIcon::Info
                })
                .size(px(24.0))
                .text_color(tone),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.5))
                    .line_height(px(17.0))
                    .text_color(palette.secondary)
                    .child(modal.message.clone()),
            );
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                Button::new("confirm-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child({
                let button = Button::new("confirm-run")
                    .label(&modal.confirm_label)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_confirm(window, cx)));
                if modal.danger {
                    button.danger()
                } else {
                    button.primary()
                }
            });
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 430.0,
                title: &modal.title,
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_settings_content(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette;
        let body = v_flex()
            .gap(px(17.0))
            .pt(px(3.0))
            .child(
                v_flex()
                    .gap(px(7.0))
                    .child(section_title("外观", palette))
                    .child(choice_group(
                        ChoiceGroupSpec {
                            id: "appearance",
                            label: "外观",
                            segment_width: 104.0,
                        },
                        [
                            ("theme-system", AppearanceMode::System, "跟随系统"),
                            ("theme-light", AppearanceMode::Light, "浅色"),
                            ("theme-dark", AppearanceMode::Dark, "深色"),
                        ],
                        self.settings.appearance,
                        palette,
                        cx.listener(|this, appearance: &AppearanceMode, window, cx| {
                            this.set_appearance(*appearance, window, cx)
                        }),
                        window,
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(section_title("交互", palette))
                    .child(toggle_row(
                        "setting-hover",
                        if self.configuration.is_some() {
                            "默认悬浮预览"
                        } else {
                            "悬浮预览"
                        },
                        if self.configuration.is_some() {
                            "新打开的压缩包窗口使用此默认值"
                        } else {
                            "鼠标停留时显示文件预览"
                        },
                        self.hover_preview_enabled(),
                        palette,
                        cx.listener(|this, enabled: &bool, _window, cx| {
                            this.set_hover_preview(*enabled, cx);
                        }),
                    ))
                    .when(!self.uses_viewer_preferences(), |this| {
                        this.child(div().h(px(1.0)).bg(palette.separator))
                            .child(toggle_row(
                                "setting-preview-pane",
                                "显示预览侧栏",
                                "在右侧显示所选文件的内容",
                                self.preview_visible(),
                                palette,
                                cx.listener(|this, _, _window, cx| this.toggle_preview(cx)),
                            ))
                    }),
            )
            .when(self.configuration.is_none(), |this| {
                this.child(
                    v_flex()
                        .gap(px(8.0))
                        .child(section_title("文件关联", palette))
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(12.0))
                                        .text_color(palette.secondary)
                                        .child("配置压缩包的默认打开方式"),
                                )
                                .child(
                                    Button::new("setting-associations")
                                        .outline()
                                        .small()
                                        .label("管理关联格式")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_associations(window, cx)
                                        })),
                                ),
                        ),
                )
            })
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title("关于", palette))
                    .child(
                    v_flex()
                        .gap(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    Icon::new(AppIcon::Archive)
                                        .size(px(24.0))
                                        .text_color(palette.secondary),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(0.5))
                                        .child(
                                            div().text_size(px(12.5)).font_medium().child(format!(
                                                "ZipBox {}",
                                                env!("CARGO_PKG_VERSION")
                                            )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.0))
                                                .text_color(palette.tertiary)
                                                .child("GPUI · Rust · 跨平台压缩管理器"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .pt(px(3.0))
                                .text_size(px(10.0))
                                .line_height(px(15.0))
                                .text_color(palette.secondary)
                                .child(format!(
                                    "支持浏览与解压 {}\n可创建 ZIP / 7Z，支持 AES-256 加密与分卷。",
                                    supported_formats_text()
                                )),
                        ),
                ),
            );
        body.into_any_element()
    }

    fn render_settings_modal(
        &self,
        viewport_h: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let body = self.render_settings_content(window, cx);
        let footer = h_flex().w_full().justify_end().child(
            Button::new("settings-done")
                .primary()
                .label("完成")
                .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
        );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 560.0,
                title: "设置",
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }
}
