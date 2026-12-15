use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{FocusTrapElement as _, Spring, spring};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
    button::ButtonVariants as _,
    h_flex,
    input::{Input, Textarea},
    menu::{DropdownMenu as _, PopupMenuItem},
    progress::Progress,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    text::TextView,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zipbox_engine::{EngineError, InfoField, InfoKind, OverwriteMode, PreviewInfo, PreviewPayload};

use crate::app::*;
use crate::platform::{self, reveal_in_file_manager};
use crate::settings::{AppearanceMode, ExtractOverwrite, LanguageMode};
use crate::theme::{
    LEADING_CAPTION, Palette, TEXT_BODY, TEXT_CAPTION, TEXT_TITLE, morph_spring, smooth_spring,
};
use crate::util::*;

mod archive_window;
mod association_view;
mod components;
mod configuration_window;
pub(crate) mod island;
pub(crate) use components::pointer_over_window_controls;
use components::*;

const POWER_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2v10"/><path d="M18.36 6.64a9 9 0 1 1-12.73 0"/></svg>"#;
const WORKSPACE_GUTTER: f32 = 16.0;
const TITLEBAR_HEIGHT: f32 = 40.0;
const TOOLBAR_HEIGHT: f32 = 40.0;
const COMPACT_VIEWPORT_WIDTH: f32 = 1000.0;
const LIST_ROW_PADDING: f32 = 8.0;
const LIST_ROW_MARGIN: f32 = 1.0;
const LIST_CELL_PADDING: f32 = 8.0;
const LIST_CELL_GAP: f32 = 8.0;
const LIST_ICON_WIDTH: f32 = 18.0;
const COL_LOCK: f32 = 16.0;
const COL_SIZE: f32 = 84.0;
const COL_PACKED: f32 = 84.0;
const COL_MODIFIED: f32 = 120.0;
const COL_RATIO: f32 = 48.0;
const PICKER_ROW_HEIGHT: f32 = 30.0;

fn archive_crumbs(directory: &str) -> Vec<(&str, &str)> {
    let mut crumbs = vec![(zipbox_i18n::tr("根目录"), "")];
    if !directory.is_empty() {
        let mut start = 0;
        for end in directory
            .match_indices('/')
            .map(|(index, _)| index)
            .chain([directory.len()])
        {
            crumbs.push((&directory[start..end], &directory[..end]));
            start = end + 1;
        }
    }
    crumbs
}

impl Render for ZipBoxApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_sidebar_preview(window, cx);
        self.ensure_thumbnails(cx);
        let palette = self.palette;
        let mut view = v_flex()
            .id("zipbox-root")
            .when(self.quicklook.is_none(), |this| this.key_context("ZipBox"))
            .size_full()
            .relative()
            .text_color(palette.text)
            .bg(palette.background)
            .child(self.render_titlebar(window, cx));
        if let Some(compression) = &self.compression {
            view = view.child(self.render_compression_workspace(compression, window, cx));
            if self.toast.is_some() {
                view = view.child(self.render_toast(window, cx));
            }
            if self.file_picker.is_some() {
                view = view.child(self.render_file_picker(window, cx));
            }
            return view
                .on_action(|_: &QuitZipBox, _window, cx| cx.quit())
                .into_any_element();
        }
        if self.configuration.is_some() {
            view = view.child(self.render_configuration_workspace(window, cx));
            if self.toast.is_some() {
                view = view.child(self.render_toast(window, cx));
            }
            if self.file_picker.is_some() {
                view = view.child(self.render_file_picker(window, cx));
            }
            return view
                .on_action(|_: &QuitZipBox, _window, cx| cx.quit())
                .on_action(cx.listener(|this, _: &SettingsAction, window, cx| {
                    this.open_settings(window, cx)
                }))
                .on_action(cx.listener(|this, _: &OpenArchiveShortcut, window, cx| {
                    this.choose_archive(window, cx)
                }))
                .into_any_element();
        }
        view = view
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_archive_workspace(window, cx)),
            )
            .child(self.render_archive_status(cx))
            .when(self.archive_window.is_some(), |this| {
                this.on_drop::<ExternalPaths>(cx.listener(
                    |this, paths: &ExternalPaths, window, cx| {
                        this.drop_files_into_archive(paths.paths().to_vec(), window, cx);
                    },
                ))
                .on_drag_move::<ExternalPaths>(cx.listener(
                    |this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                        if this.can_accept_file_drop() {
                            this.set_file_drop_hover(Some(event.drag(cx).paths().len()), cx);
                        } else {
                            this.set_file_drop_hover(None, cx);
                        }
                    },
                ))
                .on_file_drop_exit(cx.listener(|this, _event: &FileDropEvent, _, cx| {
                    this.set_file_drop_hover(None, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.file_drop_count.is_some() {
                            this.set_file_drop_hover(None, cx);
                        }
                    }),
                )
            });

        if self.file_drop_count.is_some() && self.archive_window.is_some() {
            view = view.child(self.render_file_drop_overlay());
        }

        if self.hover.as_ref().is_some_and(|hover| hover.visible)
            && self.quicklook.is_none()
            && self.modal.is_none()
            && self.menu.is_none()
        {
            view = view.child(self.render_hover_preview(window, cx));
        }
        let menu_open = self.menu.is_some();
        let menu_progress = spring(
            "archive-menu-reveal",
            if menu_open { 1.0 } else { 0.0 },
            if menu_open {
                smooth_spring()
            } else {
                Spring::new(MOTION_EXIT)
            }
            .with_epsilon(0.002),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        if menu_open || menu_progress > 0.0 {
            view = view.child(self.render_context_menu(menu_progress, window, cx));
        } else {
            self.last_menu = None;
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
        if self.job_panel_open
            && self.quicklook.is_none()
            && self.modal.is_none()
            && self.file_picker.is_none()
        {
            view = view.child(self.render_job_panel(window, cx));
        }
        if self.modal.is_some() {
            view = view.child(self.render_modal(window, cx));
        }
        if self.file_picker.is_some() {
            view = view.child(self.render_file_picker(window, cx));
        }

        view.on_action(cx.listener(|this, _: &ExtractAction, window, cx| {
            if let Some(tab) = this.active_tab() {
                let tab_id = tab.id;
                this.open_extract_dialog(tab_id, None, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)))
        .on_action(cx.listener(|this, _: &CloseTab, window, _| {
            if this.modal.is_some() {
                return;
            }
            window.remove_window();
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
        .on_action(cx.listener(|this, _: &RenameSelection, window, cx| {
            this.rename_selected_entry(window, cx)
        }))
        .on_action(
            cx.listener(|this, _: &UndoEdit, window, cx| this.undo_edit_shortcut(window, cx)),
        )
        .on_action(cx.listener(|this, _: &NewFolderShortcut, window, cx| {
            this.new_folder_shortcut(window, cx)
        }))
        .on_action(
            cx.listener(|this, _: &OpenArchiveShortcut, window, cx| {
                this.choose_archive(window, cx)
            }),
        )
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

fn preview_info_icon(kind: InfoKind) -> AppIcon {
    match kind {
        InfoKind::Pdf => AppIcon::FileCode,
        InfoKind::Audio => AppIcon::FileMusic,
        InfoKind::Video => AppIcon::FileVideoCamera,
        InfoKind::Font => AppIcon::Braces,
    }
}

fn preview_info_kind_label(kind: InfoKind) -> &'static str {
    match kind {
        InfoKind::Pdf => zipbox_i18n::tr("PDF 文档"),
        InfoKind::Audio => zipbox_i18n::tr("音频"),
        InfoKind::Video => zipbox_i18n::tr("视频"),
        InfoKind::Font => zipbox_i18n::tr("字体"),
    }
}

fn preview_info_field_label(field: InfoField) -> &'static str {
    match field {
        InfoField::Format => zipbox_i18n::tr("格式"),
        InfoField::Version => zipbox_i18n::tr("版本"),
        InfoField::SampleRate => zipbox_i18n::tr("采样率"),
        InfoField::Channels => zipbox_i18n::tr("声道"),
        InfoField::BitDepth => zipbox_i18n::tr("位深"),
    }
}

fn preview_info_view(info: &PreviewInfo, palette: Palette, compact: bool) -> AnyElement {
    let row_text = if compact { 10.5 } else { TEXT_CAPTION };
    let mut rows = v_flex().w_full().gap(px(4.0)).child(
        h_flex()
            .w_full()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(row_text))
                    .text_color(palette.secondary)
                    .child(zipbox_i18n::tr("大小")),
            )
            .child(
                div()
                    .text_size(px(row_text))
                    .text_color(palette.text)
                    .child(format_size(info.bytes)),
            ),
    );
    for (field, value) in &info.details {
        rows = rows.child(
            h_flex()
                .w_full()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(row_text))
                        .text_color(palette.secondary)
                        .child(preview_info_field_label(*field)),
                )
                .child(
                    div()
                        .text_size(px(row_text))
                        .text_color(palette.text)
                        .child(value.clone()),
                ),
        );
    }
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(if compact { px(6.0) } else { px(12.0) })
        .p(if compact { px(10.0) } else { px(28.0) })
        .child(
            Icon::new(preview_info_icon(info.kind))
                .size(px(if compact { 30.0 } else { 54.0 }))
                .text_color(palette.accent),
        )
        .child(
            div()
                .text_size(px(if compact { 12.0 } else { 17.0 }))
                .font_medium()
                .text_color(palette.text)
                .child(preview_info_kind_label(info.kind)),
        )
        .child(
            div()
                .w_full()
                .max_w(px(if compact { 220.0 } else { 340.0 }))
                .p(px(if compact { 8.0 } else { 12.0 }))
                .rounded(px(RADIUS_CONTROL))
                .bg(palette.hover)
                .child(rows),
        )
        .when(!compact, |this| {
            this.child(form_message(
                zipbox_i18n::tr("使用系统应用打开以查看内容。"),
                palette.secondary,
            ))
        })
        .into_any_element()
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
            .unwrap_or_else(|| {
                if self.compression.is_some() {
                    zipbox_i18n::tr("添加到压缩包").to_string()
                } else {
                    zipbox_i18n::tr("ZipBox 设置").to_string()
                }
            });
        let has_docs = self.active_tab().is_some();
        let title_tab_id = self.active_tab().map(|tab| tab.id);
        let content_search_on = self.active_tab().is_some_and(|tab| tab.search_content);
        let (files_only, encrypted_only) = self
            .active_tab()
            .map(|tab| (tab.files_only, tab.encrypted_only))
            .unwrap_or((false, false));
        let filter_active = files_only || encrypted_only;
        let can_delete = self
            .active_tab()
            .is_some_and(|tab| tab.editable() && !tab.selection.is_empty());
        let can_convert = self.active_tab().is_some_and(|tab| tab.editable());
        let focused_control = self
            .window_control_focus
            .iter()
            .position(|handle| handle.is_focused(window));
        let reveal_controls = self.window_menu_open
            || (window.last_input_was_keyboard() && focused_control.is_some());
        let progress = spring(
            "window-controls-reveal",
            if reveal_controls { 1.0 } else { 0.0 },
            morph_spring().with_epsilon(0.002),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        div()
            .id("custom-titlebar")
            .flex()
            .h(px(TITLEBAR_HEIGHT))
            .flex_shrink_0()
            .items_center()
            .gap(px(8.0))
            .pl(px(12.0))
            .pr(px(TITLEBAR_RIGHT_PADDING))
            .relative()
            .when(!has_docs, |this| {
                this.border_b_1().border_color(palette.separator)
            })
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
                    platform::titlebar_double_click(window);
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
                    .child(img("app-icon.png").size(px(18.0)).rounded(px(5.0))),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(px(480.0))
                    .truncate()
                    .text_size(px(14.0))
                    .font_medium()
                    .text_color(palette.text)
                    .window_control_area(WindowControlArea::Drag)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                h_flex()
                    .id("titlebar-controls")
                    .items_center()
                    .gap(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .when(has_docs, |this| {
                        this.child(
                            div().w(px(260.0)).flex_shrink_0().child(
                                Input::new(&self.search_input)
                                    .h(px(28.0))
                                    .rounded_full()
                                    .bg(palette.panel)
                                    .border_color(palette.border)
                                    .aria_label(zipbox_i18n::tr("搜索文件"))
                                    .cleanable(true)
                                    .prefix(
                                        Icon::new(AppIcon::Search)
                                            .size(px(14.0))
                                            .text_color(palette.tertiary),
                                    ),
                            ),
                        )
                        .child(
                            kit_button("titlebar-content-search")
                                .ghost()
                                .compact()
                                .size(px(26.0))
                                .rounded_full()
                                .toggled(content_search_on)
                                .icon(if content_search_on {
                                    Icon::new(AppIcon::TextSearch)
                                        .size(px(16.0))
                                        .text_color(palette.control)
                                } else {
                                    Icon::new(AppIcon::TextSearch).size(px(16.0))
                                })
                                .tooltip(if content_search_on {
                                    zipbox_i18n::tr("搜索文件内容，已开启")
                                } else {
                                    zipbox_i18n::tr("搜索文件内容")
                                })
                                .accessibility_label(if content_search_on {
                                    zipbox_i18n::tr("搜索文件内容，已开启")
                                } else {
                                    zipbox_i18n::tr("搜索文件内容，已关闭")
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(tab_id) = title_tab_id {
                                        this.toggle_search_content(tab_id, window, cx);
                                    }
                                })),
                        )
                        .child({
                            let filter_weak = cx.entity().downgrade();
                            kit_button("titlebar-search-filter")
                                .ghost()
                                .compact()
                                .size(px(26.0))
                                .rounded_full()
                                .toggled(filter_active)
                                .icon(if filter_active {
                                    Icon::new(AppIcon::Funnel)
                                        .size(px(16.0))
                                        .text_color(palette.control)
                                } else {
                                    Icon::new(AppIcon::Funnel).size(px(16.0))
                                })
                                .tooltip(zipbox_i18n::tr("筛选列表"))
                                .accessibility_label(zipbox_i18n::tr("筛选列表"))
                                .dropdown_menu(move |menu, _, _| {
                                    let weak = filter_weak.clone();
                                    menu.item(
                                        PopupMenuItem::new(zipbox_i18n::tr("仅显示文件"))
                                            .checked(files_only)
                                            .on_click(move |_, _, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    if let Some(tab_id) =
                                                        this.active_tab().map(|tab| tab.id)
                                                    {
                                                        this.set_list_filters(
                                                            tab_id,
                                                            !files_only,
                                                            encrypted_only,
                                                            cx,
                                                        );
                                                    }
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new(zipbox_i18n::tr("仅显示加密项"))
                                            .checked(encrypted_only)
                                            .on_click({
                                                let weak = filter_weak.clone();
                                                move |_, _, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        if let Some(tab_id) =
                                                            this.active_tab().map(|tab| tab.id)
                                                        {
                                                            this.set_list_filters(
                                                                tab_id,
                                                                files_only,
                                                                !encrypted_only,
                                                                cx,
                                                            );
                                                        }
                                                    });
                                                }
                                            }),
                                    )
                                    .item(PopupMenuItem::separator())
                                    .item(
                                        PopupMenuItem::new(zipbox_i18n::tr("清除筛选"))
                                            .disabled(!filter_active)
                                            .on_click({
                                                let weak = filter_weak.clone();
                                                move |_, _, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        if let Some(tab_id) =
                                                            this.active_tab().map(|tab| tab.id)
                                                        {
                                                            this.set_list_filters(
                                                                tab_id, false, false, cx,
                                                            );
                                                        }
                                                    });
                                                }
                                            }),
                                    )
                                })
                        })
                        .child(
                            kit_button("titlebar-convert")
                                .ghost()
                                .compact()
                                .size(px(26.0))
                                .rounded_full()
                                .icon(Icon::new(AppIcon::ArrowUpDown).size(px(16.0)))
                                .disabled(!can_convert)
                                .tooltip(zipbox_i18n::tr("转换格式…"))
                                .accessibility_label(zipbox_i18n::tr("转换格式"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(tab_id) = title_tab_id {
                                        this.open_convert_dialog(tab_id, window, cx);
                                    }
                                })),
                        )
                        .child(
                            kit_button("titlebar-delete")
                                .ghost()
                                .compact()
                                .size(px(26.0))
                                .rounded_full()
                                .icon(Icon::new(AppIcon::Trash).size(px(16.0)))
                                .disabled(!can_delete)
                                .tooltip(zipbox_i18n::tr("删除选中项"))
                                .accessibility_label(zipbox_i18n::tr("删除选中项"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.delete_selected_entries(window, cx)
                                })),
                        )
                        .child(
                            kit_button("titlebar-extract")
                                .primary()
                                .compact()
                                .size(px(26.0))
                                .rounded_full()
                                .icon(Icon::new(AppIcon::Download).size(px(16.0)))
                                .tooltip(zipbox_i18n::tr("解压…"))
                                .accessibility_label(zipbox_i18n::tr("解压"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(tab_id) = title_tab_id {
                                        this.open_extract_dialog(tab_id, None, window, cx);
                                    }
                                })),
                        )
                    }),
            )
            .child(window_controls(
                self,
                progress,
                reveal_controls,
                focused_control,
                window,
                cx,
            ))
    }

    fn render_archive_list(
        &self,
        tab: &TabState,
        compact: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab_id = tab.id;
        let rows = tab.visible.clone();
        let selection = tab.selection.clone();
        let selection_active = window.is_window_active() && self.list_focus.is_focused(window);
        let keyboard_focused = selection_active && window.last_input_was_keyboard();
        let focused_path = tab.preview_path.clone().filter(|_| keyboard_focused);
        let show_view_focus = keyboard_focused && (focused_path.is_none() || rows.is_empty());
        let marquee_active = tab.marquee.is_some();
        let empty = rows.is_empty();
        let search_query = tab.search.trim().to_lowercase();
        let search_active = !search_query.is_empty();
        let row_height = archive_window::archive_list_row_height(search_active);
        let palette = self.palette;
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
            .aria_label(zipbox_i18n::tr("压缩包文件列表"))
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
                        + px((index as f32 + 0.5)
                            * archive_window::archive_list_row_height(
                                !tab.search.trim().is_empty(),
                            ));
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
                this.child(self.render_empty_folder(tab_id, cx))
            })
            .when(!empty, |this| {
                let this_handle = cx.entity().downgrade();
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
                                    let on_accent = selected && selection_active;
                                    let (fill, selected_text) =
                                        palette.table_selection(selection_active);
                                    let metadata = if on_accent {
                                        selected_text.opacity(0.92)
                                    } else {
                                        palette.secondary
                                    };
                                    let (name, parent) = archive_search_labels(
                                        &row,
                                        &search_query,
                                        palette,
                                        on_accent,
                                    );
                                    let weak = this_handle.clone();
                                    let weak_hover = weak.clone();
                                    let weak_move = weak.clone();
                                    let weak_right = weak.clone();
                                    let weak_click = weak.clone();
                                    let weak_drag_ext = weak.clone();
                                    let weak_drag_stage = weak.clone();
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
                                        zipbox_i18n::tf(
                                            "{} 个项目",
                                            &[&(drag_paths.len()).to_string()[..]],
                                        )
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
                                            "{}{}{}，{}，{}",
                                            row.name,
                                            if row.is_dir {
                                                zipbox_i18n::tr("，文件夹")
                                            } else {
                                                ""
                                            },
                                            if row.encrypted {
                                                zipbox_i18n::tr("，已加密")
                                            } else {
                                                ""
                                            },
                                            format_size(row.size),
                                            format_date(row.modified)
                                        ))
                                        .aria_position_in_set(index + 1)
                                        .aria_size_of_set(rows_for_list.len())
                                        .h(px(row_height - 2.0 * LIST_ROW_MARGIN))
                                        .my(px(LIST_ROW_MARGIN))
                                        .w_full()
                                        .px(px(LIST_CELL_PADDING))
                                        .gap(px(LIST_CELL_GAP))
                                        .items_center()
                                        .relative()
                                        .rounded(px(6.0))
                                        .when(selected, |this| {
                                            this.bg(fill).text_color(selected_text)
                                        })
                                        .hover(move |this| {
                                            this.bg(if on_accent {
                                                palette.control_hover
                                            } else if selected {
                                                fill
                                            } else {
                                                palette.accent_soft_strong
                                            })
                                        })
                                        .active(move |this| {
                                            this.bg(if on_accent {
                                                palette.control_active
                                            } else if selected {
                                                fill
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
                                            let _ = weak_drag_stage.update(cx, |this, cx| {
                                                this.begin_staging_drag(payload, cx);
                                            });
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
                                        .when(focused_path.as_ref() == Some(&row.path), |this| {
                                            this.child(archive_window::archive_focus_outline(
                                                if on_accent {
                                                    selected_text
                                                } else {
                                                    palette.selection_indicator
                                                },
                                                4.0,
                                            ))
                                        })
                                        .child(
                                            div()
                                                .w(px(LIST_ICON_WIDTH))
                                                .flex_shrink_0()
                                                .flex()
                                                .justify_center()
                                                .child(
                                                    Icon::new(visual.icon)
                                                        .size(px(16.0))
                                                        .text_color(if on_accent {
                                                            selected_text
                                                        } else if row_is_dir {
                                                            palette.selection_indicator
                                                        } else {
                                                            visual.color
                                                        }),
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
                                                        .line_height(px(16.0))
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
                                                                .child(name),
                                                        )
                                                        .when(
                                                            row.is_archive && !compact_columns,
                                                            |this| {
                                                                this.child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .text_size(px(11.0))
                                                                        .text_color(metadata)
                                                                        .child(zipbox_i18n::tr(
                                                                            "内部压缩包",
                                                                        )),
                                                                )
                                                            },
                                                        ),
                                                )
                                                .when_some(parent, |this, parent| {
                                                    this.child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(11.0))
                                                            .line_height(px(14.0))
                                                            .text_color(metadata)
                                                            .child(parent),
                                                    )
                                                }),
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
                                                            .text_color(if on_accent {
                                                                selected_text
                                                            } else {
                                                                palette.warning_text
                                                            }),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w(px(COL_SIZE))
                                                .flex_shrink_0()
                                                .text_right()
                                                .font_features(tabular_numbers())
                                                .text_size(px(TEXT_CAPTION))
                                                .text_color(metadata)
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
                                                    .text_color(metadata)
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
                                                .text_color(metadata)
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
                                                    .text_color(metadata)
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
            .when(show_view_focus, |this| {
                this.child(archive_window::archive_focus_outline(
                    palette.selection_indicator,
                    0.0,
                ))
            })
            .into_any_element()
    }

    fn render_toolbar(
        &self,
        tab: &TabState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let tab_id = tab.id;
        let breadcrumbs = self.render_archive_breadcrumbs(tab, window, cx);
        h_flex()
            .h(px(TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .items_center()
            .gap(px(12.0))
            .px(px(WORKSPACE_GUTTER))
            .bg(palette.toolbar)
            .border_b_1()
            .border_color(palette.separator)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.0))
                    .items_center()
                    .child(
                        icon_button("nav-back", AppIcon::ChevronLeft, zipbox_i18n::tr("后退"))
                            .disabled(tab.back_stack.is_empty())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.go_back(tab_id, window, cx)
                            })),
                    )
                    .child(
                        icon_button(
                            "nav-forward",
                            AppIcon::ChevronRight,
                            zipbox_i18n::tr("前进"),
                        )
                        .disabled(tab.forward_stack.is_empty())
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.go_forward(tab_id, window, cx),
                        )),
                    )
                    .child(
                        icon_button("nav-up", AppIcon::ArrowUp, zipbox_i18n::tr("上一级"))
                            .disabled(tab.current_dir.is_empty())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.go_up(tab_id, window, cx)
                            })),
                    )
                    .when(tab.stack.len() > 1, |this| {
                        this.child(
                            icon_button(
                                "pop-nested",
                                AppIcon::FileArchive,
                                zipbox_i18n::tr("返回外层"),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.pop_nested_level(tab_id, window, cx)
                                },
                            )),
                        )
                    }),
            )
            .child(breadcrumbs)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        kit_button("archive-hover-preview")
                            .ghost()
                            .compact()
                            .size(px(26.0))
                            .rounded_full()
                            .toggled(self.hover_preview_enabled())
                            .icon(if self.hover_preview_enabled() {
                                Icon::new(AppIcon::Eye)
                                    .size(px(16.0))
                                    .text_color(palette.control)
                            } else {
                                Icon::new(AppIcon::Eye).size(px(16.0))
                            })
                            .tooltip(zipbox_i18n::tr("悬浮预览，仅当前压缩包窗口生效"))
                            .accessibility_label(if self.hover_preview_enabled() {
                                zipbox_i18n::tr("悬浮预览，已开启")
                            } else {
                                zipbox_i18n::tr("悬浮预览，已关闭")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_hover_preview(!this.hover_preview_enabled(), cx)
                            })),
                    )
                    .child(self.render_archive_view_controls(window, cx))
                    .child(
                        kit_button("archive-preview-sidebar")
                            .ghost()
                            .compact()
                            .size(px(26.0))
                            .rounded_full()
                            .toggled(self.preview_sidebar_open)
                            .icon(if self.preview_sidebar_open {
                                Icon::new(AppIcon::PanelRight)
                                    .size(px(16.0))
                                    .text_color(palette.control)
                            } else {
                                Icon::new(AppIcon::PanelRight).size(px(16.0))
                            })
                            .tooltip(if self.preview_sidebar_open {
                                zipbox_i18n::tr("收起预览侧栏")
                            } else {
                                zipbox_i18n::tr("打开预览侧栏")
                            })
                            .accessibility_label(if self.preview_sidebar_open {
                                zipbox_i18n::tr("预览侧栏，已展开")
                            } else {
                                zipbox_i18n::tr("预览侧栏，已收起")
                            })
                            .on_click(
                                cx.listener(|this, _, _, cx| this.toggle_preview_sidebar(cx)),
                            ),
                    ),
            )
    }

    fn render_archive_breadcrumbs(
        &self,
        tab: &TabState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let tab_id = tab.id;
        let compact = window.viewport_size().width < px(COMPACT_VIEWPORT_WIDTH);
        if !tab.search.trim().is_empty() {
            let status = if tab.content_loading {
                zipbox_i18n::tr(" · 正在搜索内容")
            } else if tab.content_error.is_some() {
                zipbox_i18n::tr(" · 内容搜索失败")
            } else {
                ""
            };
            return div()
                .id("archive-search-count")
                .role(Role::Status)
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .font_features(tabular_numbers())
                .text_color(palette.secondary)
                .child(zipbox_i18n::tf(
                    "{} 个搜索结果{}",
                    &[
                        &(format_count(tab.visible.len())).to_string()[..],
                        &(status).to_string()[..],
                    ],
                ))
                .into_any_element();
        }
        let crumbs = archive_crumbs(&tab.current_dir);
        let count = crumbs.len();
        let first_visible = if count > 3 { count - 2 } else { 0 };
        let separator = || {
            Icon::new(AppIcon::ChevronRight)
                .size(px(12.0))
                .flex_shrink_0()
                .text_color(palette.tertiary)
        };
        h_flex()
            .id("archive-breadcrumbs")
            .role(Role::Navigation)
            .aria_label(zipbox_i18n::tr("压缩包目录"))
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(4.0))
            .when(first_visible > 0, |this| {
                let directory = tab.current_dir.clone();
                this.child(
                    icon_button(
                        "archive-ancestors",
                        AppIcon::Ellipsis,
                        zipbox_i18n::tr("查看上级目录"),
                    )
                    .flex_shrink_0()
                    .aria_expanded(
                        self.menu
                            .as_ref()
                            .is_some_and(|menu| menu.kind == MenuKind::Breadcrumbs),
                    )
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, window, cx| {
                            this.present_menu(
                                MenuKind::Breadcrumbs,
                                event.position(),
                                Some(directory.clone()),
                                window,
                                cx,
                            );
                        },
                    )),
                )
            })
            .children(crumbs.into_iter().enumerate().skip(first_visible).flat_map(
                |(index, (label, path))| {
                    let label = SharedString::from(label.to_owned());
                    let item = if index + 1 == count {
                        div()
                            .id("archive-current-directory")
                            .min_w_0()
                            .max_w(px(if compact { 160.0 } else { 220.0 }))
                            .truncate()
                            .font_medium()
                            .text_size(px(TEXT_CAPTION))
                            .tooltip({
                                let label = label.clone();
                                move |window, cx| Tooltip::new(label.clone()).build(window, cx)
                            })
                            .child(label)
                            .into_any_element()
                    } else {
                        let destination = path.to_owned();
                        kit_button(("archive-crumb", index))
                            .ghost()
                            .small()
                            .h(px(28.0))
                            .max_w(px(if compact { 104.0 } else { 144.0 }))
                            .flex_shrink_0()
                            .label(label.clone())
                            .accessibility_label(zipbox_i18n::tf(
                                "前往{}",
                                &[&(label).to_string()[..]],
                            ))
                            .tooltip(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.navigate_to(tab_id, destination.clone(), window, cx);
                            }))
                            .into_any_element()
                    };
                    [
                        (index > 0).then(|| separator().into_any_element()),
                        Some(item),
                    ]
                    .into_iter()
                    .flatten()
                },
            ))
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
        h_flex()
            .h(px(26.0))
            .flex_shrink_0()
            .items_center()
            .mx(px(LIST_ROW_PADDING))
            .pl(px(LIST_CELL_PADDING + LIST_ICON_WIDTH + LIST_CELL_GAP))
            .pr(px(LIST_CELL_PADDING))
            .gap(px(LIST_CELL_GAP))
            .border_b_1()
            .border_color(palette.separator)
            .text_size(px(TEXT_CAPTION))
            .text_color(palette.secondary)
            .child(sort_header(
                "col-name",
                zipbox_i18n::tr("名称"),
                SortKey::Name,
                (sort_key == SortKey::Name).then_some(sort_asc),
                None,
                palette,
                cx,
            ))
            .child(div().w(px(COL_LOCK)))
            .child(sort_header(
                "col-size",
                zipbox_i18n::tr("大小"),
                SortKey::Size,
                (sort_key == SortKey::Size).then_some(sort_asc),
                Some(px(COL_SIZE)),
                palette,
                cx,
            ))
            .when(!compact, |this| {
                this.child(sort_header(
                    "col-packed",
                    zipbox_i18n::tr("压缩后"),
                    SortKey::Compressed,
                    (sort_key == SortKey::Compressed).then_some(sort_asc),
                    Some(px(COL_PACKED)),
                    palette,
                    cx,
                ))
            })
            .child(sort_header(
                "col-modified",
                zipbox_i18n::tr("修改日期"),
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
                        .child(zipbox_i18n::tr("比例")),
                )
            })
            .into_any_element()
    }

    fn render_empty_folder(&self, tab_id: u64, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let tab = self.tab_by_id(tab_id);
        let search_active = tab.is_some_and(|tab| !tab.search.trim().is_empty());
        let filter_active = tab.is_some_and(|tab| tab.files_only || tab.encrypted_only);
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
                } else if filter_active {
                    AppIcon::Funnel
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
                        zipbox_i18n::tr("没有找到匹配的文件")
                    } else if filter_active {
                        zipbox_i18n::tr("没有符合筛选条件的项目")
                    } else if archive_empty {
                        zipbox_i18n::tr("压缩包是空的")
                    } else {
                        zipbox_i18n::tr("这个文件夹是空的")
                    }),
            )
            .when(search_active || filter_active, |this| {
                this.child(
                    h_flex()
                        .gap(px(8.0))
                        .when(filter_active, |this| {
                            this.child(
                                kit_button("empty-clear-filters")
                                    .ghost()
                                    .small()
                                    .label(zipbox_i18n::tr("清除筛选"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(tab_id) = this.active_tab().map(|tab| tab.id) {
                                            this.set_list_filters(tab_id, false, false, cx);
                                        }
                                    })),
                            )
                        })
                        .when(search_active, |this| {
                            this.child(
                                kit_button("empty-clear-search")
                                    .ghost()
                                    .small()
                                    .label(zipbox_i18n::tr("清空搜索"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search_input
                                            .update(cx, |input, cx| input.clean(window, cx));
                                        this.list_focus.focus(window, cx);
                                    })),
                            )
                        }),
                )
            })
            .when(!search_active && !filter_active && !at_root, |this| {
                this.child(
                    kit_button("empty-up")
                        .ghost()
                        .small()
                        .label(zipbox_i18n::tr("返回上一级"))
                        .icon(Icon::new(AppIcon::ArrowUp).size(px(12.0)))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.go_up(tab_id, window, cx)),
                        ),
                )
            })
    }
}

fn render_file_picker_row(
    entry: &FilePickerEntry,
    selected: bool,
    weak: WeakEntity<ZipBoxApp>,
    palette: Palette,
) -> AnyElement {
    let visual = file_visual_for(
        &entry.path.to_string_lossy(),
        entry.is_dir,
        palette.accent,
        palette.dark,
    );
    let row = entry.clone();
    h_flex()
        .id(ElementId::Name(SharedString::from(format!(
            "file-picker-row-{}",
            entry.path.display()
        ))))
        .role(Role::ListItem)
        .aria_selected(selected)
        .aria_label(format!(
            "{}{}",
            entry.name,
            if entry.is_dir {
                zipbox_i18n::tr("，文件夹")
            } else {
                ""
            }
        ))
        .h(px(PICKER_ROW_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.0))
        .px(px(14.0))
        .cursor_pointer()
        .when(selected, |this| {
            this.bg(palette.selected).text_color(palette.text)
        })
        .when(!selected, |this| {
            this.hover(move |style| style.bg(palette.hover))
        })
        .on_click(move |event, window, cx| {
            let row = row.clone();
            let _ = weak.update(cx, |this, cx| {
                this.on_picker_row_click(row, event.modifiers(), event.click_count(), window, cx);
            });
        })
        .child(
            Icon::new(visual.icon)
                .size(px(15.0))
                .flex_shrink_0()
                .text_color(visual.color),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(TEXT_BODY))
                .child(entry.name.clone()),
        )
        .child(
            div()
                .w(px(140.0))
                .flex_shrink_0()
                .text_size(px(TEXT_CAPTION))
                .text_color(palette.secondary)
                .child(format_date(entry.modified)),
        )
        .child(
            div()
                .w(px(84.0))
                .flex_shrink_0()
                .text_align(TextAlign::Right)
                .text_size(px(TEXT_CAPTION))
                .text_color(palette.secondary)
                .child(if entry.is_dir {
                    String::new()
                } else {
                    format_size(entry.size)
                }),
        )
        .into_any_element()
}

fn setting_format_item(
    weak: WeakEntity<ZipBoxApp>,
    format: zipbox_engine::CreateFormat,
    checked: bool,
) -> PopupMenuItem {
    PopupMenuItem::new(format.label())
        .checked(checked)
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.set_compression_default_format(format, cx);
            });
        })
}

fn convert_format_item(
    weak: WeakEntity<ZipBoxApp>,
    format: zipbox_engine::CreateFormat,
    checked: bool,
    disabled: bool,
) -> PopupMenuItem {
    PopupMenuItem::new(format.label())
        .checked(checked)
        .disabled(disabled)
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                if let Some(Modal::Convert(modal)) = &mut this.modal {
                    modal.format = format;
                    modal.error = None;
                    cx.notify();
                }
            });
        })
}

fn compression_format_item(
    weak: WeakEntity<ZipBoxApp>,
    format: zipbox_engine::CreateFormat,
    checked: bool,
    disabled: bool,
) -> PopupMenuItem {
    PopupMenuItem::new(format.label())
        .checked(checked)
        .disabled(disabled)
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                if let Some(draft) = this
                    .compression
                    .as_mut()
                    .and_then(|state| state.draft.as_mut())
                {
                    draft.format = format;
                    draft.format_touched = true;
                    draft.error = None;
                    cx.notify();
                }
            });
        })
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
        .aria_label(zipbox_i18n::tf(
            "按{}排序{}",
            &[
                &(label).to_string()[..],
                &(match direction {
                    Some(true) => zipbox_i18n::tr("，当前升序"),
                    Some(false) => zipbox_i18n::tr("，当前降序"),
                    None => "",
                })
                .to_string()[..],
            ],
        ))
        .focusable()
        .tab_stop(true)
        .h_full()
        .items_center()
        .gap(px(3.0))
        .when(direction.is_some(), |this| {
            this.font_medium().text_color(palette.text)
        })
        .when(width.is_none(), |this| this.flex_1().min_w_0())
        .when_some(width, |this, width| {
            this.w(width).flex_shrink_0().justify_end()
        })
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
    fn render_compression_workspace(
        &self,
        state: &CompressionWindowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let description = if state.sources.len() == 1 {
            state.sources[0].display().to_string()
        } else {
            zipbox_i18n::tf("已选择 {} 项", &[&(state.sources.len()).to_string()[..]])
        };
        let content = v_flex().flex_1().min_w_0().gap(px(14.0)).p(px(24.0)).child(
            div()
                .text_size(px(TEXT_BODY))
                .text_color(palette.secondary)
                .truncate()
                // Match the scrollable form's inset below, which leaves room
                // for control focus rings at the clipping edge.
                .pl(px(4.0))
                .child(description),
        );
        if let Some(job) = self.primary_job() {
            return content.child(self.render_job_status(job, cx));
        }
        if let Some(output) = &state.output {
            let path = output.path.clone();
            return content
                .child(
                    div()
                        .id("compression-result")
                        .role(Role::Status)
                        .truncate()
                        .child(zipbox_i18n::tf(
                            "已保存到 {}",
                            &[&(path.display()).to_string()[..]],
                        )),
                )
                .when_some(output.warnings.first(), |content, warning| {
                    content.child(form_message(
                        &zipbox_i18n::tf(
                            "{} 条提示 · {}",
                            &[
                                &(output.warnings.len()).to_string()[..],
                                &(warning).to_string()[..],
                            ],
                        ),
                        palette.warning_text,
                    ))
                })
                .child(
                    kit_button("compression-reveal")
                        .ghost()
                        .label(zipbox_i18n::tr("在文件管理器中显示"))
                        .on_click(move |_, _, _| {
                            reveal_in_file_manager(&path);
                        }),
                );
        }
        let Some(draft) = &state.draft else {
            return content.when_some(state.error.as_deref(), |content, error| {
                content.child(field_error("compression-job-error", error, palette))
            });
        };
        use zipbox_engine::{CompressionLevel, CreateFormat, ZipMethod};

        let single_source_ok = state.sources.len() == 1 && state.sources[0].is_file();
        let format_weak = cx.entity().downgrade();
        let current_format = draft.format;
        let format = kit_button("compression-format")
            .label(zipbox_i18n::tf(
                "格式：{}",
                &[&(current_format.label()).to_string()[..]],
            ))
            .dropdown_caret(true)
            .accessibility_label(zipbox_i18n::tr("选择压缩格式"))
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for format in [CreateFormat::Zip, CreateFormat::SevenZ] {
                    menu = menu.item(compression_format_item(
                        format_weak.clone(),
                        format,
                        current_format == format,
                        false,
                    ));
                }
                menu = menu.separator();
                for format in [
                    CreateFormat::Tar,
                    CreateFormat::TarGz,
                    CreateFormat::TarBz2,
                    CreateFormat::TarXz,
                    CreateFormat::TarZst,
                ] {
                    menu = menu.item(compression_format_item(
                        format_weak.clone(),
                        format,
                        current_format == format,
                        false,
                    ));
                }
                menu = menu.separator();
                for format in [
                    CreateFormat::Gzip,
                    CreateFormat::Bzip2,
                    CreateFormat::Xz,
                    CreateFormat::Zstd,
                ] {
                    menu = menu.item(compression_format_item(
                        format_weak.clone(),
                        format,
                        current_format == format,
                        !single_source_ok,
                    ));
                }
                menu
            });
        let level = choice_group(
            ChoiceGroupSpec {
                id: "compression-level",
                label: zipbox_i18n::tr("压缩级别"),
                segment_width: 64.0,
            },
            [
                ("store", CompressionLevel::Store, zipbox_i18n::tr("存储")),
                ("fast", CompressionLevel::Fast, zipbox_i18n::tr("快速")),
                ("normal", CompressionLevel::Normal, zipbox_i18n::tr("标准")),
                ("ultra", CompressionLevel::Ultra, zipbox_i18n::tr("极限")),
            ],
            draft.level,
            palette,
            cx.listener(|this, level: &CompressionLevel, _, cx| {
                if let Some(draft) = this
                    .compression
                    .as_mut()
                    .and_then(|state| state.draft.as_mut())
                {
                    draft.level = *level;
                    cx.notify();
                }
            }),
            window,
            cx,
        );
        let method = choice_group(
            ChoiceGroupSpec {
                id: "compression-method",
                label: zipbox_i18n::tr("ZIP 算法"),
                segment_width: 88.0,
            },
            [
                ("method-deflate", ZipMethod::Deflate, "Deflate"),
                ("method-zstd", ZipMethod::Zstd, "Zstandard"),
            ],
            draft.method,
            palette,
            cx.listener(|this, method: &ZipMethod, _, cx| {
                if let Some(draft) = this
                    .compression
                    .as_mut()
                    .and_then(|state| state.draft.as_mut())
                {
                    draft.method = *method;
                    cx.notify();
                }
            }),
            window,
            cx,
        );
        content
            .min_h_0()
            .overflow_hidden()
            .child(
                v_flex()
                    .id("compression-draft")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    // The focus ring paints outside the control, so keep an
                    // inset from the scroll container's clipping edge.
                    .px(px(4.0))
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(section_title(zipbox_i18n::tr("压缩包名称"), palette))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().min_w_0().flex_1().child(form_input(
                                        &draft.name,
                                        zipbox_i18n::tr("压缩包名称"),
                                        None,
                                        palette,
                                    )))
                                    .child(form_message(
                                        &format!(".{}", draft.format.extension()),
                                        palette.secondary,
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(section_title(zipbox_i18n::tr("存储位置"), palette))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(palette.secondary)
                                            .child(draft.folder.display().to_string()),
                                    )
                                    .child(
                                        kit_button("compression-folder")
                                            .ghost()
                                            .label(zipbox_i18n::tr("选择…"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.choose_compression_destination(window, cx)
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(12.0))
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(section_title(zipbox_i18n::tr("格式"), palette))
                                    .child(format),
                            )
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(section_title(zipbox_i18n::tr("压缩级别"), palette))
                                    .child(level),
                            )
                            .when(current_format == CreateFormat::Zip, |row| {
                                row.child(
                                    v_flex()
                                        .gap(px(4.0))
                                        .child(section_title(zipbox_i18n::tr("ZIP 算法"), palette))
                                        .child(method),
                                )
                            }),
                    )
                    .when(
                        current_format == CreateFormat::Zip && draft.method == ZipMethod::Zstd,
                        |form| {
                            form.child(form_message(
                                zipbox_i18n::tr("Zstandard 压缩的 ZIP 需要较新的解压工具。"),
                                palette.secondary,
                            ))
                        },
                    )
                    .when(
                        draft.format.supports_password() || draft.format.supports_split(),
                        |form| {
                            form.child(
                                h_flex()
                                    .gap(px(12.0))
                                    .when(draft.format.supports_password(), |row| {
                                        row.child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(section_title(
                                                    zipbox_i18n::tr("加密密码"),
                                                    palette,
                                                ))
                                                .child(form_input(
                                                    &draft.password,
                                                    zipbox_i18n::tr("加密密码"),
                                                    None,
                                                    palette,
                                                )),
                                        )
                                    })
                                    .when(draft.format.supports_split(), |row| {
                                        row.child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(section_title(
                                                    zipbox_i18n::tr("分卷大小（MiB）"),
                                                    palette,
                                                ))
                                                .child(form_input(
                                                    &draft.volume_mib,
                                                    zipbox_i18n::tr("分卷大小（MiB）"),
                                                    None,
                                                    palette,
                                                )),
                                        )
                                    }),
                            )
                        },
                    )
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(section_title(zipbox_i18n::tr("选项"), palette))
                            .child(
                                h_flex()
                                    .gap(px(16.0))
                                    .items_start()
                                    .child(div().flex_1().min_w_0().child(toggle_row(
                                        "compression-include-hidden",
                                        zipbox_i18n::tr("包含隐藏文件"),
                                        zipbox_i18n::tr("以 . 开头或带隐藏属性的条目"),
                                        draft.include_hidden,
                                        false,
                                        palette,
                                        cx.listener(|this, enabled: &bool, _, cx| {
                                            if let Some(draft) = this
                                                .compression
                                                .as_mut()
                                                .and_then(|state| state.draft.as_mut())
                                            {
                                                draft.include_hidden = *enabled;
                                                cx.notify();
                                            }
                                        }),
                                    )))
                                    .child(div().flex_1().min_w_0().child(toggle_row(
                                        "compression-exclude-junk",
                                        zipbox_i18n::tr("排除系统垃圾文件"),
                                        zipbox_i18n::tr(".DS_Store、__MACOSX 等"),
                                        draft.exclude_junk,
                                        false,
                                        palette,
                                        cx.listener(|this, enabled: &bool, _, cx| {
                                            if let Some(draft) = this
                                                .compression
                                                .as_mut()
                                                .and_then(|state| state.draft.as_mut())
                                            {
                                                draft.exclude_junk = *enabled;
                                                cx.notify();
                                            }
                                        }),
                                    ))),
                            )
                            .child(toggle_row(
                                "compression-overwrite",
                                zipbox_i18n::tr("覆盖同名压缩包"),
                                zipbox_i18n::tr("目标已存在时直接替换，不勾选则提示"),
                                draft.overwrite,
                                false,
                                palette,
                                cx.listener(|this, enabled: &bool, _, cx| {
                                    if let Some(draft) = this
                                        .compression
                                        .as_mut()
                                        .and_then(|state| state.draft.as_mut())
                                    {
                                        draft.overwrite = *enabled;
                                        draft.error = None;
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .when_some(draft.error.as_deref(), |form, error| {
                        form.child(field_error("compression-error", error, palette))
                    }),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        kit_button("compression-cancel")
                            .ghost()
                            .label(zipbox_i18n::tr("取消"))
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .child(
                        kit_button("compression-submit")
                            .primary()
                            .label(zipbox_i18n::tr("开始压缩"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_compression(window, cx)
                            })),
                    ),
            )
    }

    fn render_job_status(&self, job: &JobState, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let progress = job
            .progress
            .lock()
            .map(|value| value.clone())
            .unwrap_or_default();
        let queued = !job.running;
        let percent = progress.fraction() * 100.0;
        let job_id = job.id;
        let title = if job.cancelling {
            zipbox_i18n::tr("正在取消任务…").to_string()
        } else if queued {
            zipbox_i18n::tf("{}（等待中）", &[&(job.title).to_string()[..]])
        } else {
            job.title.clone()
        };
        h_flex()
            .id(("archive-job-status", job_id))
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .items_center()
            .text_size(px(12.0))
            .child(
                div()
                    .id("job-status-title")
                    .role(Role::Status)
                    .flex_shrink_0()
                    .max_w(px(200.0))
                    .truncate()
                    .font_medium()
                    .text_color(palette.text)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.secondary)
                    .font_features(tabular_numbers())
                    .child(if queued {
                        zipbox_i18n::tr("等待空闲任务槽…").to_string()
                    } else {
                        let current = if progress.current.is_empty() {
                            zipbox_i18n::tr("处理中…").to_string()
                        } else {
                            progress.current
                        };
                        if progress.files_total > 0 {
                            format!(
                                "{}/{} · {current}",
                                progress.files_done, progress.files_total
                            )
                        } else {
                            current
                        }
                    }),
            )
            .child(
                div().w(px(112.0)).flex_shrink_0().child(
                    Progress::new(("job-progress", job_id))
                        .small()
                        .color(palette.control)
                        .value(if queued { 0.0 } else { percent })
                        .loading(!queued && progress.total == 0)
                        .accessibility_label(job.title.clone()),
                ),
            )
            .child(
                div()
                    .w(px(36.0))
                    .flex_shrink_0()
                    .text_right()
                    .font_features(tabular_numbers())
                    .when(!queued && progress.total > 0, |this| {
                        this.child(format!("{percent:.0}%"))
                    }),
            )
            .child(
                kit_button(("job-cancel", job_id))
                    .ghost()
                    .small()
                    .disabled(job.cancelling)
                    .label(zipbox_i18n::tr("取消任务"))
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel_job_id(job_id, cx))),
            )
    }

    fn render_job_panel(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette;
        let mut body = v_flex().gap(px(8.0));
        if self.jobs.is_empty() && self.finished_jobs.is_empty() {
            body = body.child(form_message(
                zipbox_i18n::tr("暂无后台任务"),
                palette.secondary,
            ));
        }
        for job in &self.jobs {
            let progress = job
                .progress
                .lock()
                .map(|value| value.clone())
                .unwrap_or_default();
            let percent = progress.fraction() * 100.0;
            let status = if job.cancelling {
                zipbox_i18n::tr("正在取消…").to_string()
            } else if !job.running {
                zipbox_i18n::tr("等待中").to_string()
            } else if progress.total > 0 {
                format!("{percent:.0}%")
            } else {
                zipbox_i18n::tr("处理中…").to_string()
            };
            let job_id = job.id;
            let current = if !job.running {
                zipbox_i18n::tr("等待空闲任务槽…").to_string()
            } else if progress.current.is_empty() {
                zipbox_i18n::tr("处理中…").to_string()
            } else if progress.files_total > 0 {
                format!(
                    "{}/{} · {}",
                    progress.files_done, progress.files_total, progress.current
                )
            } else {
                progress.current
            };
            body = body.child(
                v_flex()
                    .id(("job-panel-item", job_id))
                    .gap(px(5.0))
                    .p(px(8.0))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(palette.hover)
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(TEXT_CAPTION))
                                    .font_medium()
                                    .text_color(palette.text)
                                    .child(job.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(TEXT_CAPTION))
                                    .text_color(palette.secondary)
                                    .child(status),
                            )
                            .child(
                                kit_button(("job-panel-cancel", job_id))
                                    .ghost()
                                    .small()
                                    .disabled(job.cancelling)
                                    .label(zipbox_i18n::tr("取消"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.cancel_job_id(job_id, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(palette.secondary)
                            .child(current),
                    )
                    .when(job.running && !job.cancelling, |item| {
                        item.child(
                            div().w_full().child(
                                Progress::new(("job-panel-progress", job_id))
                                    .small()
                                    .color(palette.control)
                                    .value(percent)
                                    .loading(progress.total == 0)
                                    .accessibility_label(job.title.clone()),
                            ),
                        )
                    }),
            );
        }
        if !self.finished_jobs.is_empty() {
            body = body.child(
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .pt(px(2.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.secondary)
                            .child(zipbox_i18n::tr("最近完成")),
                    )
                    .child(
                        kit_button("job-panel-clear")
                            .ghost()
                            .small()
                            .label(zipbox_i18n::tr("清除记录"))
                            .on_click(cx.listener(|this, _, _, cx| this.clear_finished_jobs(cx))),
                    ),
            );
            for job in &self.finished_jobs {
                let (icon, color) = match job.outcome {
                    JobOutcome::Success => (AppIcon::Check, palette.success),
                    JobOutcome::Failed => (AppIcon::CircleAlert, palette.danger),
                    JobOutcome::Cancelled => (AppIcon::X, palette.secondary),
                };
                body = body.child(
                    h_flex()
                        .gap(px(6.0))
                        .items_start()
                        .px(px(2.0))
                        .child(Icon::new(icon).size(px(12.0)).text_color(color))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(TEXT_CAPTION))
                                        .text_color(palette.text)
                                        .child(job.title.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(palette.secondary)
                                        .child(job.summary.clone()),
                                ),
                        ),
                );
            }
        }
        popover_surface(palette)
            .id("job-panel")
            .v_flex()
            .absolute()
            .right(px(WORKSPACE_GUTTER))
            .bottom(px(38.0))
            .w(px(374.0))
            .max_h(px(360.0))
            .p(px(10.0))
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .font_medium()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.text)
                            .child(zipbox_i18n::tf(
                                "后台任务（{}）",
                                &[&(self.jobs.len()).to_string()[..]],
                            )),
                    )
                    .child(
                        icon_button(
                            "job-panel-close",
                            AppIcon::X,
                            zipbox_i18n::tr("关闭任务面板"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.job_panel_open = false;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .id("job-panel-list")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_toast(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let progress = if cx.reduce_motion() {
            if toast.closing { 0.0 } else { 1.0 }
        } else {
            spring(
                SharedString::from(format!("toast-progress-{generation}")),
                if toast.closing { 0.0 } else { 1.0 },
                Spring::new(if toast.closing {
                    MOTION_FADE
                } else {
                    MOTION_FAST
                }),
                window,
                cx,
            )
            .clamp(0.0, 1.0)
        };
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
            .bottom(px(39.0))
            .justify_center()
            .child(pill.opacity(progress).mt(px(8.0) * (1.0 - progress)))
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
                                .text_color(palette.warning_text),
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
            Some(PreviewPayload::Info(info)) => preview_info_view(info, palette, true),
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
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_medium()
                                .child(zipbox_i18n::tr("内部压缩包")),
                        )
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
                            .text_color(palette.warning_text),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(palette.tertiary)
                            .child(zipbox_i18n::tr("已加密，双击后输入密码")),
                    )
                })
                .when(!hover.password_needed && hover.loading, |this| {
                    this.child(Spinner::new().color(palette.accent)).child(
                        div()
                            .text_size(px(11.0))
                            .text_color(palette.secondary)
                            .child(zipbox_i18n::tr("正在载入…")),
                    )
                })
                .when(!hover.password_needed && !hover.loading, |this| {
                    this.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(palette.secondary)
                            .child(zipbox_i18n::tr("无法预览此文件")),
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
            ElementId::Name(SharedString::from(format!(
                "hover-{}-{}",
                hover.generation, hover.path
            ))),
            Animation::new(MOTION_FADE).with_easing(ease_standard()),
            card,
            |this, t| this.opacity(0.97 * t),
        )
    }

    fn render_context_menu(
        &self,
        progress: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let open = self.menu.is_some();
        let Some(menu) = self.menu.as_ref().or(self.last_menu.as_ref()) else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let kind = menu.kind;
        let menu_width = if kind == MenuKind::Sort { 192.0 } else { 248.0 };
        let right_edge = viewport.width - px(menu_width + WORKSPACE_GUTTER);
        let x = menu.pos.x.min(right_edge).max(px(8.0));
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
                let selected_count = self
                    .active_tab()
                    .map(|tab| tab.selection.len())
                    .unwrap_or(0);
                let row_selected = self
                    .active_tab()
                    .is_some_and(|tab| tab.selection.contains(&row.path));
                let can_undo = self
                    .active_tab()
                    .is_some_and(|tab| !tab.undo_history.is_empty());
                if !row.is_dir {
                    items.push(context_item(
                        "ctx-quicklook",
                        zipbox_i18n::tr("快速预览"),
                        AppIcon::Eye,
                        Some(zipbox_i18n::tr("空格")),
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
                        zipbox_i18n::tr("解压文件夹")
                    } else {
                        zipbox_i18n::tr("解压到…")
                    },
                    AppIcon::Download,
                    Some(&primary_shortcut("E")),
                    MenuItemState::Enabled,
                    cx.listener(|this, _, window, cx| this.menu_extract(window, cx)),
                ));
                items.push(context_item(
                    "ctx-stage",
                    zipbox_i18n::tr("发送到暂存区"),
                    AppIcon::Package,
                    None,
                    MenuItemState::Enabled,
                    cx.listener(|this, _, _window, cx| this.menu_send_to_staging(cx)),
                ));
                if is_archive {
                    items.push(context_item(
                        "ctx-inner",
                        zipbox_i18n::tr("打开内部压缩包"),
                        AppIcon::FolderOpen,
                        None,
                        MenuItemState::Enabled,
                        cx.listener(|this, _, window, cx| this.menu_open_nested(window, cx)),
                    ));
                }
                items.push(menu_separator(palette));
                items.push(context_item(
                    "ctx-rename",
                    zipbox_i18n::tr("重命名…"),
                    AppIcon::Pencil,
                    Some("F2"),
                    MenuItemState::enabled(can_edit && row.entry_index.is_some()),
                    cx.listener(|this, _, window, cx| this.menu_rename(window, cx)),
                ));
                items.push(context_item(
                    "ctx-delete",
                    zipbox_i18n::tr("删除"),
                    AppIcon::Trash,
                    Some("Del"),
                    MenuItemState::danger(can_edit),
                    cx.listener(|this, _, window, cx| this.menu_delete(window, cx)),
                ));
                items.push(menu_separator(palette));
                items.push(context_item(
                    "ctx-copy-to",
                    zipbox_i18n::tr("复制到当前文件夹"),
                    AppIcon::Copy,
                    None,
                    MenuItemState::enabled(can_edit),
                    cx.listener(|this, _, window, cx| this.menu_copy_to_current_dir(window, cx)),
                ));
                items.push(context_item(
                    "ctx-move-to",
                    zipbox_i18n::tr("移动到当前文件夹"),
                    AppIcon::FolderInput,
                    None,
                    MenuItemState::enabled(can_edit),
                    cx.listener(|this, _, window, cx| this.menu_move_to_current_dir(window, cx)),
                ));
                items.push(context_item(
                    "ctx-batch-rename",
                    zipbox_i18n::tr("批量重命名…"),
                    AppIcon::Pencil,
                    None,
                    MenuItemState::enabled(can_edit && row_selected && selected_count > 1),
                    cx.listener(|this, _, window, cx| this.menu_batch_rename(window, cx)),
                ));
                items.push(context_item(
                    "ctx-new-folder",
                    zipbox_i18n::tr("新建文件夹…"),
                    AppIcon::FolderPlus,
                    None,
                    MenuItemState::enabled(can_edit),
                    cx.listener(|this, _, window, cx| this.menu_new_folder(window, cx)),
                ));
                items.push(context_item(
                    "ctx-undo-edit",
                    zipbox_i18n::tr("撤销上次编辑"),
                    AppIcon::Undo2,
                    Some(&primary_shortcut("Z")),
                    MenuItemState::enabled(can_edit && can_undo),
                    cx.listener(|this, _, window, cx| this.menu_undo_edit(window, cx)),
                ));
                items.push(menu_separator(palette));
                items.push(context_item(
                    "ctx-copy",
                    zipbox_i18n::tr("复制路径"),
                    AppIcon::Copy,
                    None,
                    MenuItemState::Enabled,
                    cx.listener(|this, _, _window, cx| this.menu_copy_path(cx)),
                ));
                items.push(menu_separator(palette));
                items.push(context_item(
                    "ctx-add-files",
                    zipbox_i18n::tr("添加文件到压缩包…"),
                    AppIcon::FolderPlus,
                    None,
                    MenuItemState::enabled(can_edit),
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.add_files_to_archive(window, cx);
                    }),
                ));
                items.push(context_item(
                    "ctx-convert",
                    zipbox_i18n::tr("转换格式…"),
                    AppIcon::ArrowUpDown,
                    None,
                    MenuItemState::enabled(can_edit),
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        if let Some(tab_id) = this.active_tab().map(|tab| tab.id) {
                            this.open_convert_dialog(tab_id, window, cx);
                        }
                    }),
                ));
                items.push(context_item(
                    "ctx-save-as",
                    zipbox_i18n::tr("另存为副本…"),
                    AppIcon::Copy,
                    None,
                    MenuItemState::enabled(can_edit),
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.save_archive_as(window, cx);
                    }),
                ));
            }
            MenuKind::Breadcrumbs => {
                let Some(tab) = self.active_tab() else {
                    return div().into_any_element();
                };
                let tab_id = tab.id;
                let directory = target.as_deref().unwrap_or(&tab.current_dir);
                let crumbs = archive_crumbs(directory);
                let hidden = crumbs.len().saturating_sub(2);
                for (index, (label, path)) in crumbs.into_iter().take(hidden).enumerate() {
                    let destination = path.to_owned();
                    items.push(context_item(
                        ("archive-ancestor", index),
                        label,
                        AppIcon::FolderOpen,
                        None,
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.navigate_to(tab_id, destination.clone(), window, cx);
                        }),
                    ));
                }
            }
            MenuKind::Sort => {
                let Some(tab) = self.active_tab() else {
                    return div().into_any_element();
                };
                let tab_id = tab.id;
                for key in [
                    SortKey::Name,
                    SortKey::Size,
                    SortKey::Compressed,
                    SortKey::Modified,
                    SortKey::Kind,
                ] {
                    let selected = tab.sort_key == key;
                    items.push(context_item(
                        ElementId::Name(SharedString::from(format!("sort-{}", key.label()))),
                        &zipbox_i18n::tf("按{}", &[&(key.label()).to_string()[..]]),
                        if selected {
                            AppIcon::Check
                        } else {
                            AppIcon::ArrowUpDown
                        },
                        selected.then_some(if tab.sort_asc {
                            zipbox_i18n::tr("升序")
                        } else {
                            zipbox_i18n::tr("降序")
                        }),
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.set_sort_key(tab_id, key);
                            this.list_focus.focus(window, cx);
                            cx.notify();
                        }),
                    ));
                }
                items.push(menu_separator(palette));
                for (id, label, asc, icon) in [
                    (
                        "sort-ascending",
                        zipbox_i18n::tr("升序"),
                        true,
                        AppIcon::ArrowUp,
                    ),
                    (
                        "sort-descending",
                        zipbox_i18n::tr("降序"),
                        false,
                        AppIcon::ArrowDown,
                    ),
                ] {
                    let selected = tab.sort_asc == asc;
                    items.push(context_item(
                        id,
                        label,
                        if selected { AppIcon::Check } else { icon },
                        None,
                        MenuItemState::Enabled,
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.set_sort_direction(tab_id, asc);
                            this.list_focus.focus(window, cx);
                            cx.notify();
                        }),
                    ));
                }
            }
        }

        let menu_height = (items.iter().map(MenuRow::height).sum::<Pixels>() + px(10.0))
            .min(px(384.0))
            .min(viewport.height - px(16.0));
        let anchor_y = if kind == MenuKind::Row {
            menu.pos.y
        } else {
            px(TITLEBAR_HEIGHT + TOOLBAR_HEIGHT)
        };
        let opens_below = anchor_y + menu_height <= viewport.height - px(8.0);
        let y = if opens_below {
            anchor_y
        } else {
            anchor_y - menu_height
        }
        .clamp(px(8.0), viewport.height - menu_height - px(8.0));
        let reveal_offset = px(if opens_below { -6.0 } else { 6.0 }) * (1.0 - progress);
        let scroll = window
            .use_keyed_state("context-menu-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let mut focus_handles = Vec::new();
        let rendered_items = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let (element, focus) =
                    item.render(window, cx, menu.return_focus.clone(), palette, open);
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
            .top(y + reveal_offset)
            .w(px(menu_width))
            .max_h(menu_height)
            .opacity(progress)
            .id("context-menu-content")
            .py(px(5.0))
            .overflow_hidden()
            .track_scroll(&scroll)
            .when(open, |this| {
                this.role(Role::Menu)
                    .aria_label(match kind {
                        MenuKind::Breadcrumbs => zipbox_i18n::tr("上级目录"),
                        MenuKind::Sort => zipbox_i18n::tr("排序方式"),
                        _ => zipbox_i18n::tr("操作菜单"),
                    })
                    .overflow_y_scroll()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .children(rendered_items);
        if !open {
            return panel.into_any_element();
        }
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
            .child(panel)
            .focus_trap("context-menu-focus-trap", &self.menu_focus)
            .into_any_element()
    }

    fn render_quicklook(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(quicklook) = &self.quicklook else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let width = (viewport.width - px(48.0)).min(px(980.0));
        let height = (viewport.height - px(48.0)).min(px(760.0));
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
                        .aria_label(zipbox_i18n::tr("文件内容"))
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
                Some(PreviewPayload::Image { path }) => {
                    let zoom = quicklook.image_zoom;
                    let avail_w = (width - px(36.0)).max(px(160.0));
                    let avail_h = (height - px(154.0)).max(px(160.0));
                    let scaled_w = avail_w * zoom;
                    let scaled_h = avail_h * zoom;
                    let display_path = quicklook
                        .image_rotated
                        .clone()
                        .unwrap_or_else(|| path.clone());
                    v_flex()
                        .id("quicklook-image-view")
                        .size_full()
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(18.0))
                                .pt(px(8.0))
                                .child(
                                    kit_button("quicklook-zoom-out")
                                        .ghost()
                                        .small()
                                        .label(zipbox_i18n::tr("缩小"))
                                        .disabled(zoom <= 0.25)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.quicklook_zoom(-0.25, cx)
                                        })),
                                )
                                .child(
                                    div()
                                        .text_size(px(TEXT_CAPTION))
                                        .text_color(palette.secondary)
                                        .child(format!("{}%", (zoom * 100.0).round() as i32)),
                                )
                                .child(
                                    kit_button("quicklook-zoom-in")
                                        .ghost()
                                        .small()
                                        .label(zipbox_i18n::tr("放大"))
                                        .disabled(zoom >= 4.0)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.quicklook_zoom(0.25, cx)
                                        })),
                                )
                                .child(
                                    kit_button("quicklook-zoom-fit")
                                        .ghost()
                                        .small()
                                        .label(zipbox_i18n::tr("适应窗口"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.quicklook_fit_image(cx)
                                        })),
                                )
                                .child(
                                    kit_button("quicklook-rotate")
                                        .ghost()
                                        .small()
                                        .label(zipbox_i18n::tr("旋转 90°"))
                                        .disabled(quicklook.image_rotating)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.quicklook_rotate_image(cx)
                                        })),
                                )
                                .when(quicklook.image_rotating, |row| {
                                    row.child(form_message(
                                        zipbox_i18n::tr("正在旋转…"),
                                        palette.secondary,
                                    ))
                                })
                                .when(quicklook.image_rotation != 0, |row| {
                                    row.child(
                                        div()
                                            .text_size(px(TEXT_CAPTION))
                                            .text_color(palette.secondary)
                                            .child(zipbox_i18n::tf(
                                                "已旋转 {}°",
                                                &[&(quicklook.image_rotation).to_string()[..]],
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("quicklook-image-scroll")
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .overflow_y_scroll()
                                .overflow_x_scroll()
                                .child(
                                    div()
                                        .w(scaled_w.max(avail_w))
                                        .h(scaled_h.max(avail_h))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            img(display_path)
                                                .object_fit(ObjectFit::Contain)
                                                .w(scaled_w)
                                                .h(scaled_h),
                                        ),
                                ),
                        )
                        .into_any_element()
                }
                Some(PreviewPayload::Info(info)) => preview_info_view(info, palette, false),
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
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_medium()
                            .child(zipbox_i18n::tr("内部压缩包")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(palette.tertiary)
                            .child(format!("{}  ·  {}", format.label(), format_size(*size))),
                    )
                    .child(
                        kit_button("quicklook-open-inner")
                            .primary()
                            .label(zipbox_i18n::tr("关闭预览并浏览"))
                            .disabled(self.has_jobs())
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
                                .child(zipbox_i18n::tr("正在准备快速预览…")),
                        )
                    })
                    .when(quicklook.password_needed, |this| {
                        this.child(
                            Icon::new(AppIcon::Lock)
                                .size(px(34.0))
                                .text_color(palette.warning_text),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_medium()
                                .child(zipbox_i18n::tr("此文件已加密")),
                        )
                        .child(
                            kit_button("quicklook-unlock")
                                .primary()
                                .label(zipbox_i18n::tr("输入密码"))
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
                                    kit_button("quicklook-retry-password")
                                        .primary()
                                        .small()
                                        .label(zipbox_i18n::tr("重新输入密码"))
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
        let quicklook_job = quicklook
            .save_job
            .and_then(|id| self.jobs.iter().find(|job| job.id == id));
        let dirty = quicklook.dirty(cx);
        let busy = quicklook_job.is_some();
        let (status, status_color) = if saving {
            (
                zipbox_i18n::tr("正在保存到压缩包…").into(),
                palette.secondary,
            )
        } else if busy {
            (zipbox_i18n::tr("正在处理…").into(), palette.secondary)
        } else if let Some(edit) = edit {
            if let Some(error) = &edit.error {
                (error.clone(), palette.danger)
            } else if dirty {
                (
                    zipbox_i18n::tr("有未保存的修改").into(),
                    palette.selection_indicator,
                )
            } else {
                (String::new(), palette.secondary)
            }
        } else if quicklook.saved {
            (zipbox_i18n::tr("已保存到压缩包").into(), palette.text)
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
                    zipbox_i18n::tf(
                        "文件大小 {}，仅显示部分内容",
                        &[&(format_size(*bytes)).to_string()[..]],
                    ),
                    palette.secondary,
                ),
                Some(PreviewPayload::Text { encoding: None, .. })
                | Some(PreviewPayload::Markdown { encoding: None, .. }) => (
                    zipbox_i18n::tr("此编码仅支持预览").into(),
                    palette.secondary,
                ),
                Some(PreviewPayload::Text { .. } | PreviewPayload::Markdown { .. })
                    if !can_edit =>
                {
                    (zipbox_i18n::tr("此文件只读").into(), palette.secondary)
                }
                Some(PreviewPayload::Info(info)) => (
                    format!(
                        "{} · {}",
                        preview_info_kind_label(info.kind),
                        format_size(info.bytes)
                    ),
                    palette.secondary,
                ),
                _ => (String::new(), palette.secondary),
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
                    .id("quicklook-status")
                    .role(Role::Status)
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(status_color)
                    .child(status),
            )
            .child(if let Some(job) = quicklook_job {
                let job_id = job.id;
                kit_button("quicklook-cancel-job")
                    .small()
                    .disabled(job.cancelling)
                    .label(if job.cancelling {
                        zipbox_i18n::tr("正在取消…")
                    } else {
                        zipbox_i18n::tr("取消任务")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel_job_id(job_id, cx)))
                    .into_any_element()
            } else if edit.is_some() {
                h_flex()
                    .gap(px(8.0))
                    .child(
                        kit_button("quicklook-cancel-edit")
                            .small()
                            .label(zipbox_i18n::tr("取消编辑"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.leave_quick_look(false, window, cx)
                            })),
                    )
                    .child(
                        kit_button("quicklook-save")
                            .primary()
                            .small()
                            .disabled(!dirty)
                            .label(zipbox_i18n::tr("保存"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_quick_look(window, cx)),
                            ),
                    )
                    .into_any_element()
            } else {
                let extract = kit_button("quicklook-extract")
                    .small()
                    .label(zipbox_i18n::tr("解压此文件"))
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
                let open_external = kit_button("quicklook-open-external")
                    .ghost()
                    .small()
                    .label(zipbox_i18n::tr("打开"))
                    .tooltip(zipbox_i18n::tr("用默认应用打开"))
                    .accessibility_label(zipbox_i18n::tr("用默认应用打开"))
                    .icon(Icon::new(AppIcon::SquareArrowOutUpRight).size(px(12.0)))
                    .on_click(cx.listener(|this, _, _, cx| this.open_quick_look_external(cx)));
                h_flex()
                    .gap(px(8.0))
                    .child(open_external)
                    .child(if can_edit { extract } else { extract.primary() })
                    .when(can_edit, |this| {
                        this.child(
                            kit_button("quicklook-edit")
                                .primary()
                                .small()
                                .label(zipbox_i18n::tr("编辑"))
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
                    .aria_label(zipbox_i18n::tr("快速预览"))
                    .on_action(cx.listener(|this, _: &EscapeAction, window, cx| {
                        this.leave_quick_look(true, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &SaveQuickLook, window, cx| {
                        this.save_quick_look(window, cx)
                    }))
                    .w(width)
                    .h(height)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .h(px(48.0))
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(8.0))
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
                                            .text_size(px(12.0))
                                            .text_color(palette.secondary)
                                            .child(if quicklook.entry.parent().is_empty() {
                                                format_size(quicklook.entry.size)
                                            } else {
                                                quicklook.entry.parent().to_string()
                                            }),
                                    ),
                            )
                            .when(self.archive_window.is_none(), |this| {
                                this.child(
                                    kit_button("quicklook-reveal")
                                        .ghost()
                                        .compact()
                                        .icon(
                                            Icon::new(AppIcon::SquareArrowOutUpRight)
                                                .size(px(14.0)),
                                        )
                                        .tooltip(zipbox_i18n::tr("显示压缩包位置"))
                                        .accessibility_label(zipbox_i18n::tr("显示压缩包位置"))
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
                                kit_button("quicklook-close")
                                    .ghost()
                                    .compact()
                                    .accessibility_label(zipbox_i18n::tr("关闭快速预览"))
                                    .tooltip(zipbox_i18n::tr("关闭快速预览"))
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

    fn render_file_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette;
        let Some(picker) = self.file_picker.as_ref() else {
            return div().into_any_element();
        };
        let purpose = picker.purpose;
        let entries = picker.entries.clone();
        let selected = picker.selected.clone();
        let current_dir = picker.current_dir.clone();
        let show_hidden = picker.show_hidden;
        let new_folder_open = picker.new_folder_open;
        let error = picker.error.clone();
        let selected_count = selected.len();
        let name_empty = picker.name_input.read(cx).value().trim().is_empty();
        let can_go_up = current_dir.parent().is_some();
        let confirm_disabled = match purpose {
            FilePickerPurpose::OpenArchives | FilePickerPurpose::AddFiles { .. } => {
                selected_count == 0
            }
            FilePickerPurpose::SaveArchiveAs { .. } => name_empty,
            FilePickerPurpose::ExtractDestination | FilePickerPurpose::CompressionDestination => {
                false
            }
        };
        let weak = cx.entity().downgrade();
        let list = if entries.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .child(
                    Icon::new(AppIcon::FolderOpen)
                        .size(px(28.0))
                        .text_color(palette.tertiary),
                )
                .child(
                    div()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(palette.secondary)
                        .child(zipbox_i18n::tr("此文件夹为空")),
                )
                .into_any_element()
        } else {
            let rows = entries.clone();
            let selection = selected.clone();
            let row_weak = weak.clone();
            uniform_list("file-picker-rows", rows.len(), move |range, _, _| {
                range
                    .map(|index| {
                        render_file_picker_row(
                            &rows[index],
                            selection.contains(&rows[index].path),
                            row_weak.clone(),
                            palette,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .flex_1()
            .h_full()
            .track_scroll(&picker.scroll)
            .into_any_element()
        };
        let footer_hint = match purpose {
            FilePickerPurpose::OpenArchives | FilePickerPurpose::AddFiles { .. } => {
                if selected_count == 0 {
                    zipbox_i18n::tr("未选择项目").to_string()
                } else {
                    zipbox_i18n::tf("已选择 {} 项", &[&(selected_count).to_string()[..]])
                }
            }
            FilePickerPurpose::SaveArchiveAs { .. } => current_dir.display().to_string(),
            FilePickerPurpose::ExtractDestination | FilePickerPurpose::CompressionDestination => {
                current_dir.display().to_string()
            }
        };
        let dialog = dialog_surface(palette)
            .v_flex()
            .w(px(720.0))
            .h(px(540.0))
            .max_h(px(f32::from(window.viewport_size().height) - 48.0))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .h(px(52.0))
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(18.0))
                    .border_b_1()
                    .border_color(palette.separator)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(16.0))
                            .font_medium()
                            .child(purpose.title()),
                    )
                    .child(
                        icon_button(
                            "file-picker-close",
                            AppIcon::X,
                            zipbox_i18n::tr("关闭选择器"),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.close_file_picker(window, cx)),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(16.0))
                    .border_b_1()
                    .border_color(palette.separator)
                    .child(
                        icon_button(
                            "file-picker-up",
                            AppIcon::ArrowUp,
                            zipbox_i18n::tr("上一级"),
                        )
                        .disabled(!can_go_up)
                        .on_click(cx.listener(|this, _, window, cx| this.picker_up(window, cx))),
                    )
                    .child(
                        icon_button(
                            "file-picker-home",
                            AppIcon::Folder,
                            zipbox_i18n::tr("主目录"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.picker_home(window, cx))),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&picker.path_input)
                                .h(px(28.0))
                                .rounded_full()
                                .bg(palette.background)
                                .border_color(palette.border)
                                .aria_label(zipbox_i18n::tr("当前路径")),
                        ),
                    )
                    .child(
                        kit_button("file-picker-go")
                            .small()
                            .label(zipbox_i18n::tr("前往"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate_picker_path(window, cx)
                            })),
                    )
                    .child(
                        kit_button("file-picker-hidden")
                            .ghost()
                            .compact()
                            .size(px(26.0))
                            .rounded_full()
                            .toggled(show_hidden)
                            .icon(if show_hidden {
                                Icon::new(AppIcon::Eye)
                                    .size(px(16.0))
                                    .text_color(palette.control)
                            } else {
                                Icon::new(AppIcon::EyeOff).size(px(16.0))
                            })
                            .tooltip(if show_hidden {
                                zipbox_i18n::tr("隐藏隐藏文件")
                            } else {
                                zipbox_i18n::tr("显示隐藏文件")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_picker_hidden(window, cx)
                            })),
                    )
                    .child(
                        icon_button(
                            "file-picker-new-folder",
                            AppIcon::FolderPlus,
                            zipbox_i18n::tr("新建文件夹"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.picker_open_new_folder(window, cx)
                        })),
                    ),
            )
            .when(new_folder_open, |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(16.0))
                        .py(px(8.0))
                        .border_b_1()
                        .border_color(palette.separator)
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&picker.new_folder_input)
                                    .h(px(28.0))
                                    .rounded_full()
                                    .bg(palette.background)
                                    .border_color(palette.border)
                                    .aria_label(zipbox_i18n::tr("新建文件夹名称")),
                            ),
                        )
                        .child(
                            kit_button("file-picker-create-folder")
                                .primary()
                                .small()
                                .label(zipbox_i18n::tr("创建"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.create_picker_folder(window, cx)
                                })),
                        )
                        .child(
                            kit_button("file-picker-cancel-folder")
                                .small()
                                .label(zipbox_i18n::tr("取消"))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.picker_cancel_new_folder(cx)),
                                ),
                        ),
                )
            })
            .when_some(error, |this, error| {
                this.child(div().px(px(16.0)).pt(px(8.0)).child(field_error(
                    "file-picker-error",
                    &error,
                    palette,
                )))
            })
            .child(list)
            .when(purpose.needs_filename(), |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(palette.separator)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(TEXT_CAPTION))
                                .text_color(palette.secondary)
                                .child(zipbox_i18n::tr("文件名")),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&picker.name_input)
                                    .h(px(30.0))
                                    .rounded_full()
                                    .bg(palette.background)
                                    .border_color(palette.border)
                                    .aria_label(zipbox_i18n::tr("文件名")),
                            ),
                        ),
                )
            })
            .child(
                h_flex()
                    .h(px(56.0))
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .border_t_1()
                    .border_color(palette.separator)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.secondary)
                            .child(footer_hint),
                    )
                    .child(
                        kit_button("file-picker-cancel")
                            .small()
                            .label(zipbox_i18n::tr("取消"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_file_picker(window, cx)
                            })),
                    )
                    .child(
                        kit_button("file-picker-confirm")
                            .primary()
                            .small()
                            .label(purpose.confirm_label())
                            .disabled(confirm_disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_file_picker(window, cx)
                            })),
                    ),
            );
        modal_backdrop()
            .id("file-picker-backdrop")
            .track_focus(&self.file_picker_focus)
            .tab_group()
            .key_context("FilePicker")
            .role(Role::Dialog)
            .aria_label(purpose.title())
            .bg(palette.overlay)
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_action(
                cx.listener(|this, _: &EscapeAction, window, cx| {
                    this.close_file_picker(window, cx)
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_picker_key_down(event, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_file_picker(window, cx)),
            )
            .child(animate_element(
                !cx.reduce_motion(),
                "file-picker-dialog",
                Animation::new(MOTION_FAST).with_easing(ease_enter()),
                dialog,
                |this, progress| this.opacity(progress).mt(px(8.0) * (1.0 - progress)),
            ))
            .focus_trap("file-picker-focus-trap", &self.file_picker_focus)
            .into_any_element()
    }

    fn render_modal(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let Some(modal) = &self.modal else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let card: AnyElement = match modal {
            Modal::Extract(modal) => self.render_extract_modal(modal, viewport.height, window, cx),
            Modal::Password(modal) => {
                self.render_password_modal(modal, viewport.height, window, cx)
            }
            Modal::Rename(modal) => self.render_rename_modal(modal, viewport.height, window, cx),
            Modal::Confirm(modal) => self.render_confirm_modal(modal, viewport.height, window, cx),
            Modal::Properties(modal) => {
                self.render_properties_modal(modal, viewport.height, window, cx)
            }
            Modal::NewFolder(modal) => {
                self.render_new_folder_modal(modal, viewport.height, window, cx)
            }
            Modal::BatchRename(modal) => {
                self.render_batch_rename_modal(modal, viewport.height, window, cx)
            }
            Modal::Convert(modal) => self.render_convert_modal(modal, viewport.height, window, cx),
        };
        let title = match modal {
            Modal::Extract(_) => zipbox_i18n::tr("解压"),
            Modal::Password(_) => zipbox_i18n::tr("输入密码"),
            Modal::Rename(_) => zipbox_i18n::tr("重命名"),
            Modal::Confirm(modal) => modal.title.as_str(),
            Modal::Properties(_) => zipbox_i18n::tr("压缩包信息"),
            Modal::NewFolder(_) => zipbox_i18n::tr("新建文件夹"),
            Modal::BatchRename(_) => zipbox_i18n::tr("批量重命名"),
            Modal::Convert(_) => zipbox_i18n::tr("转换格式"),
        };
        modal_backdrop()
            .id("modal-backdrop")
            .track_focus(&self.modal_focus)
            .tab_group()
            .key_context("ArchiveDialog")
            .on_action(
                cx.listener(|this, _: &EscapeAction, window, cx| this.close_modal(window, cx)),
            )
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
        let base_path = tab
            .stack
            .first()
            .map(|level| level.archive.display_path.clone())
            .unwrap_or_else(|| archive.display_path.clone());
        let base_parent = base_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let here_dir = base_parent.to_string_lossy().to_string();
        let folder_dir = unique_dir(&base_parent.join(archive_stem(&base_path)))
            .to_string_lossy()
            .to_string();
        let selected_count = modal.selected.len();
        let dest = Path::new(dest_text.trim());
        let dest_exists = dest.is_dir();
        let dest_error = (modal.error == Some(ExtractError::Destination)).then_some(
            zipbox_i18n::tr("请输入有效的目录路径，或点击「浏览」选择文件夹。"),
        );
        let password_error = match modal.error {
            Some(ExtractError::PasswordRequired) => {
                Some(zipbox_i18n::tr("此压缩包需要密码，请输入后再解压。"))
            }
            Some(ExtractError::WrongPassword) => Some(zipbox_i18n::tr("密码不正确，请重新输入。")),
            _ => None,
        };
        let space_error = match modal.error {
            Some(ExtractError::InsufficientSpace { needed, available }) => Some(zipbox_i18n::tf(
                "磁盘空间不足：需要 {}，当前可用 {}。请更换解压位置或释放空间。",
                &[
                    &(format_size(needed)).to_string()[..],
                    &(format_size(available)).to_string()[..],
                ],
            )),
            _ => None,
        };
        let ratio_warning = (archive.physical_size > 0
            && archive.total_size > 256 * 1024 * 1024
            && archive.total_size / archive.physical_size >= 100)
            .then(|| {
                zipbox_i18n::tf(
                    "解压后约 {}，是压缩包体积的 {} 倍，请确认来源可信并留意磁盘空间。",
                    &[
                        &(format_size(archive.total_size)).to_string()[..],
                        &(archive.total_size / archive.physical_size).to_string()[..],
                    ],
                )
            });
        let overwrite_message = match modal.overwrite {
            OverwriteMode::Overwrite => {
                Some((zipbox_i18n::tr("同名文件将被替换。"), palette.warning_text))
            }
            OverwriteMode::Rename if dest_exists => Some((
                zipbox_i18n::tr("同名文件将自动重命名，保留原文件。"),
                palette.secondary,
            )),
            OverwriteMode::Skip if dest_exists => Some((
                zipbox_i18n::tr("将跳过同名文件，保留原文件。"),
                palette.secondary,
            )),
            _ => None,
        };
        let body = v_flex()
            .gap(px(16.0))
            .pt(px(4.0))
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title(zipbox_i18n::tr("解压范围"), palette))
                    .when(selected_count > 0, |this| {
                        this.child(choice_group(
                            ChoiceGroupSpec {
                                id: "extract-scope",
                                label: zipbox_i18n::tr("解压范围"),
                                segment_width: 144.0,
                            },
                            [
                                (
                                    "scope-all",
                                    false,
                                    zipbox_i18n::tf(
                                        "全部 {} 项",
                                        &[&(archive.file_count()).to_string()[..]],
                                    ),
                                ),
                                (
                                    "scope-selected",
                                    true,
                                    zipbox_i18n::tf(
                                        "选中的 {} 项",
                                        &[&(selected_count).to_string()[..]],
                                    ),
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
                    .child(form_message(
                        &if modal.scope_selected {
                            zipbox_i18n::tf(
                                "将解压选中的 {} 个项目",
                                &[&(selected_count).to_string()[..]],
                            )
                        } else {
                            zipbox_i18n::tf(
                                "将解压全部 {} 个文件，共 {}",
                                &[
                                    &(archive.file_count()).to_string()[..],
                                    &(format_size(archive.total_size)).to_string()[..],
                                ],
                            )
                        },
                        palette.secondary,
                    )),
            )
            .when_some(ratio_warning, |this, warning| {
                this.child(form_message(&warning, palette.warning_text))
            })
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title(zipbox_i18n::tr("解压到"), palette))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(div().flex_1().min_w_0().child(form_input(
                                &modal.dest,
                                zipbox_i18n::tr("解压到"),
                                dest_error,
                                palette,
                            )))
                            .child(
                                kit_button("extract-browse")
                                    .small()
                                    .label(zipbox_i18n::tr("浏览…"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_extract_dest(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                kit_button("extract-preset-here")
                                    .ghost()
                                    .small()
                                    .label(zipbox_i18n::tr("压缩包所在目录"))
                                    .on_click(cx.listener({
                                        let directory = here_dir.clone();
                                        move |this, _, window, cx| {
                                            if let Some(Modal::Extract(modal)) = &mut this.modal {
                                                modal.dest.update(cx, |state, cx| {
                                                    state.set_value(directory.clone(), window, cx)
                                                });
                                                modal.error = None;
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                kit_button("extract-preset-folder")
                                    .ghost()
                                    .small()
                                    .label(zipbox_i18n::tr("同名文件夹"))
                                    .on_click(cx.listener({
                                        let directory = folder_dir.clone();
                                        move |this, _, window, cx| {
                                            if let Some(Modal::Extract(modal)) = &mut this.modal {
                                                modal.dest.update(cx, |state, cx| {
                                                    state.set_value(directory.clone(), window, cx)
                                                });
                                                modal.error = None;
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .when_some(dest_error, |this, error| {
                        this.child(field_error("extract-destination-error", error, palette))
                    })
                    .when_some(space_error.clone(), |this, error| {
                        this.child(field_error("extract-space-error", &error, palette))
                    }),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title(zipbox_i18n::tr("同名文件"), palette))
                    .child(choice_group(
                        ChoiceGroupSpec {
                            id: "extract-overwrite",
                            label: zipbox_i18n::tr("同名文件"),
                            segment_width: 88.0,
                        },
                        [
                            (
                                "overwrite-replace",
                                OverwriteMode::Overwrite,
                                zipbox_i18n::tr("覆盖"),
                            ),
                            (
                                "overwrite-skip",
                                OverwriteMode::Skip,
                                zipbox_i18n::tr("跳过"),
                            ),
                            (
                                "overwrite-rename",
                                OverwriteMode::Rename,
                                zipbox_i18n::tr("自动重命名"),
                            ),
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
                    ))
                    .when_some(overwrite_message, |this, (message, color)| {
                        this.child(
                            form_message(message, color)
                                .id("extract-collision-policy")
                                .role(Role::Status),
                        )
                    }),
            )
            .when_some(modal.password.as_ref(), |this, password| {
                this.child(
                    v_flex()
                        .gap(px(6.0))
                        .child(section_title(zipbox_i18n::tr("密码"), palette))
                        .child(
                            form_input(
                                password,
                                zipbox_i18n::tr("解压密码"),
                                password_error,
                                palette,
                            )
                            .mask_toggle(),
                        )
                        .when_some(password_error, |this, error| {
                            this.child(field_error("extract-password-error", error, palette))
                        }),
                )
            })
            .child(toggle_row(
                "extract-open-after",
                zipbox_i18n::tr("完成后打开文件夹"),
                zipbox_i18n::tr("解压完成后显示所在文件夹"),
                modal.open_after,
                false,
                palette,
                cx.listener(|this, enabled: &bool, _window, cx| {
                    if let Some(Modal::Extract(modal)) = &mut this.modal {
                        modal.open_after = *enabled;
                    }
                    cx.notify();
                }),
            ));
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                kit_button("extract-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                kit_button("extract-run")
                    .primary()
                    .label(zipbox_i18n::tr("开始解压"))
                    .icon(Icon::new(AppIcon::Download).size(px(14.0)))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_extract(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 510.0,
                title: zipbox_i18n::tr("解压"),
                subtitle: Some(zipbox_i18n::tf(
                    "来自 {}",
                    &[&(archive.display_name).to_string()[..]],
                )),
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
                            .text_color(palette.warning_text),
                    )
                    .child(
                        form_message(&modal.message, palette.secondary)
                            .flex_1()
                            .min_w_0(),
                    ),
            )
            .child(
                form_input(
                    &modal.input,
                    zipbox_i18n::tr("密码"),
                    modal.error.as_deref(),
                    palette,
                )
                .mask_toggle(),
            )
            .when_some(modal.error.as_deref(), |this, error| {
                this.child(field_error("password-error", error, palette))
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                kit_button("password-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                kit_button("password-unlock")
                    .primary()
                    .label(zipbox_i18n::tr("解锁"))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 420.0,
                title: zipbox_i18n::tr("输入密码"),
                subtitle: Some(zipbox_i18n::tr("密码仅保存在本次会话中").to_string()),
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
            .gap(px(8.0))
            .pt(px(2.0))
            .child(form_message(
                &zipbox_i18n::tf("当前名称：{}", &[&(old_name).to_string()[..]]),
                palette.secondary,
            ))
            .child(section_title(zipbox_i18n::tr("新名称"), palette))
            .child(form_input(
                &modal.input,
                zipbox_i18n::tr("新名称"),
                modal.error.as_deref(),
                palette,
            ))
            .when_some(modal.error.as_deref(), |this, error| {
                this.child(field_error("rename-error", error, palette))
            })
            .when(modal.is_dir, |this| {
                this.child(form_message(
                    zipbox_i18n::tr("文件夹内的所有条目会一起重命名。"),
                    palette.secondary,
                ))
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                kit_button("rename-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                kit_button("rename-run")
                    .primary()
                    .label(zipbox_i18n::tr("重命名"))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_rename(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 440.0,
                title: zipbox_i18n::tr("重命名"),
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_new_folder_modal(
        &self,
        modal: &NewFolderModal,
        viewport_h: Pixels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let body = v_flex()
            .gap(px(8.0))
            .pt(px(2.0))
            .child(section_title(zipbox_i18n::tr("文件夹名称"), palette))
            .child(form_input(
                &modal.input,
                zipbox_i18n::tr("文件夹名称"),
                modal.error.as_deref(),
                palette,
            ))
            .when_some(modal.error.as_deref(), |this, error| {
                this.child(field_error("new-folder-error", error, palette))
            })
            .child(form_message(
                zipbox_i18n::tr("文件夹会创建在当前压缩包目录中。"),
                palette.secondary,
            ));
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                kit_button("new-folder-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                kit_button("new-folder-run")
                    .primary()
                    .label(zipbox_i18n::tr("创建"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.submit_new_folder(window, cx)),
                    ),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 420.0,
                title: zipbox_i18n::tr("新建文件夹"),
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_convert_modal(
        &self,
        modal: &ConvertModal,
        viewport_h: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use zipbox_engine::{CompressionLevel, CreateFormat, ZipMethod};
        let palette = self.palette;
        let Some(tab) = self.tab_by_id(modal.tab_id) else {
            return div().into_any_element();
        };
        let archive = tab.archive().clone();
        let format = modal.format;
        let destination = convert_destination(&archive, format);
        let format_weak = cx.entity().downgrade();
        let format_button = kit_button("convert-format")
            .label(zipbox_i18n::tf(
                "格式：{}",
                &[&(format.label()).to_string()[..]],
            ))
            .dropdown_caret(true)
            .accessibility_label(zipbox_i18n::tr("选择目标格式"))
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for candidate in [CreateFormat::Zip, CreateFormat::SevenZ] {
                    menu = menu.item(convert_format_item(
                        format_weak.clone(),
                        candidate,
                        format == candidate,
                        false,
                    ));
                }
                menu = menu.separator();
                for candidate in [
                    CreateFormat::Tar,
                    CreateFormat::TarGz,
                    CreateFormat::TarBz2,
                    CreateFormat::TarXz,
                    CreateFormat::TarZst,
                ] {
                    menu = menu.item(convert_format_item(
                        format_weak.clone(),
                        candidate,
                        format == candidate,
                        false,
                    ));
                }
                menu = menu.separator();
                for candidate in [
                    CreateFormat::Gzip,
                    CreateFormat::Bzip2,
                    CreateFormat::Xz,
                    CreateFormat::Zstd,
                ] {
                    menu = menu.item(convert_format_item(
                        format_weak.clone(),
                        candidate,
                        format == candidate,
                        false,
                    ));
                }
                menu
            });
        let level = choice_group(
            ChoiceGroupSpec {
                id: "convert-level",
                label: zipbox_i18n::tr("压缩级别"),
                segment_width: 64.0,
            },
            [
                (
                    "convert-store",
                    CompressionLevel::Store,
                    zipbox_i18n::tr("存储"),
                ),
                (
                    "convert-fast",
                    CompressionLevel::Fast,
                    zipbox_i18n::tr("快速"),
                ),
                (
                    "convert-normal",
                    CompressionLevel::Normal,
                    zipbox_i18n::tr("标准"),
                ),
                (
                    "convert-ultra",
                    CompressionLevel::Ultra,
                    zipbox_i18n::tr("极限"),
                ),
            ],
            modal.level,
            palette,
            cx.listener(|this, level: &CompressionLevel, _, cx| {
                if let Some(Modal::Convert(modal)) = &mut this.modal {
                    modal.level = *level;
                    cx.notify();
                }
            }),
            window,
            cx,
        );
        let method = choice_group(
            ChoiceGroupSpec {
                id: "convert-method",
                label: zipbox_i18n::tr("ZIP 算法"),
                segment_width: 88.0,
            },
            [
                ("convert-method-deflate", ZipMethod::Deflate, "Deflate"),
                ("convert-method-zstd", ZipMethod::Zstd, "Zstandard"),
            ],
            modal.zip_method,
            palette,
            cx.listener(|this, method: &ZipMethod, _, cx| {
                if let Some(Modal::Convert(modal)) = &mut this.modal {
                    modal.zip_method = *method;
                    cx.notify();
                }
            }),
            window,
            cx,
        );
        let body = v_flex()
            .gap(px(12.0))
            .pt(px(2.0))
            .child(form_message(
                &zipbox_i18n::tf(
                    "当前压缩包：{} → {}",
                    &[
                        &(archive.display_name).to_string()[..],
                        &(destination.display()).to_string()[..],
                    ],
                ),
                palette.secondary,
            ))
            .when_some(modal.source_password.as_ref(), |this, input| {
                this.child(
                    v_flex()
                        .gap(px(4.0))
                        .child(section_title(zipbox_i18n::tr("源压缩包密码"), palette))
                        .child(form_input(
                            input,
                            zipbox_i18n::tr("源压缩包密码"),
                            None,
                            palette,
                        )),
                )
            })
            .child(
                v_flex()
                    .gap(px(4.0))
                    .child(section_title(zipbox_i18n::tr("目标格式"), palette))
                    .child(format_button),
            )
            .child(
                v_flex()
                    .gap(px(4.0))
                    .child(section_title(zipbox_i18n::tr("压缩级别"), palette))
                    .child(level),
            )
            .when(format == CreateFormat::Zip, |this| {
                this.child(
                    v_flex()
                        .gap(px(4.0))
                        .child(section_title(zipbox_i18n::tr("ZIP 算法"), palette))
                        .child(method),
                )
            })
            .when(format.supports_password(), |this| {
                this.child(
                    v_flex()
                        .gap(px(4.0))
                        .child(section_title(zipbox_i18n::tr("加密密码"), palette))
                        .child(form_input(
                            &modal.password,
                            zipbox_i18n::tr("加密密码"),
                            None,
                            palette,
                        )),
                )
            })
            .when(format.supports_split(), |this| {
                this.child(
                    v_flex()
                        .gap(px(4.0))
                        .child(section_title(zipbox_i18n::tr("分卷大小（MiB）"), palette))
                        .child(form_input(
                            &modal.volume_mib,
                            zipbox_i18n::tr("分卷大小（MiB）"),
                            None,
                            palette,
                        )),
                )
            })
            .child(toggle_row(
                "convert-overwrite",
                zipbox_i18n::tr("覆盖同名文件"),
                zipbox_i18n::tr("目标已存在时直接替换，不勾选则提示"),
                modal.overwrite,
                false,
                palette,
                cx.listener(|this, enabled: &bool, _, cx| {
                    if let Some(Modal::Convert(modal)) = &mut this.modal {
                        modal.overwrite = *enabled;
                        modal.error = None;
                        cx.notify();
                    }
                }),
            ))
            .when_some(modal.error.as_deref(), |this, error| {
                this.child(field_error("convert-error", error, palette))
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                kit_button("convert-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                kit_button("convert-run")
                    .primary()
                    .label(zipbox_i18n::tr("开始转换"))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_convert(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 480.0,
                title: zipbox_i18n::tr("转换格式"),
                subtitle: Some(archive.display_name.clone()),
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_batch_rename_modal(
        &self,
        modal: &BatchRenameModal,
        viewport_h: Pixels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let body = v_flex()
            .gap(px(8.0))
            .pt(px(2.0))
            .child(form_message(
                &zipbox_i18n::tf(
                    "将修改 {} 个条目的最后一级名称。",
                    &[&(modal.paths.len()).to_string()[..]],
                ),
                palette.secondary,
            ))
            .child(section_title(zipbox_i18n::tr("查找"), palette))
            .child(form_input(
                &modal.find,
                zipbox_i18n::tr("查找"),
                None,
                palette,
            ))
            .child(section_title(zipbox_i18n::tr("替换为"), palette))
            .child(form_input(
                &modal.replace,
                zipbox_i18n::tr("替换为"),
                None,
                palette,
            ))
            .when_some(modal.error.as_deref(), |this, error| {
                this.child(field_error("batch-rename-error", error, palette))
            })
            .child(form_message(
                zipbox_i18n::tr("文件夹内的所有条目会按相同规则一起重命名。"),
                palette.secondary,
            ));
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                kit_button("batch-rename-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                kit_button("batch-rename-run")
                    .primary()
                    .label(zipbox_i18n::tr("重命名"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.submit_batch_rename(window, cx)),
                    ),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 460.0,
                title: zipbox_i18n::tr("批量重命名"),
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
                kit_button("confirm-cancel")
                    .label(zipbox_i18n::tr("取消"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child({
                let button = kit_button("confirm-run")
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

    fn render_properties_modal(
        &self,
        modal: &PropertiesModal,
        viewport_h: Pixels,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let Some(tab) = self.tab_by_id(modal.tab_id) else {
            return div().into_any_element();
        };
        let archive = tab.archive();
        let tab_id = modal.tab_id;
        let path = archive.display_path.clone();
        let property_row = |label: &'static str, value: String| {
            h_flex()
                .w_full()
                .gap(px(16.0))
                .justify_between()
                .py(px(6.0))
                .border_b_1()
                .border_color(palette.separator)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(palette.secondary)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_align(TextAlign::Right)
                        .truncate()
                        .child(value),
                )
        };
        let status = match (archive.encrypted, archive.is_split) {
            (true, true) => zipbox_i18n::tr("已加密 · 分卷"),
            (true, false) => zipbox_i18n::tr("已加密"),
            (false, true) => zipbox_i18n::tr("分卷"),
            (false, false) => zipbox_i18n::tr("普通"),
        };
        let body = v_flex()
            .gap(px(2.0))
            .pt(px(4.0))
            .child(property_row(
                zipbox_i18n::tr("名称"),
                archive.display_name.clone(),
            ))
            .child(property_row(
                zipbox_i18n::tr("位置"),
                archive.display_path.display().to_string(),
            ))
            .child(property_row(
                zipbox_i18n::tr("格式"),
                archive.format.label().to_string(),
            ))
            .child(property_row(zipbox_i18n::tr("状态"), status.to_string()))
            .child(property_row(
                zipbox_i18n::tr("原始大小"),
                format_size(archive.total_size),
            ))
            .child(property_row(
                zipbox_i18n::tr("压缩后大小"),
                format_size(archive.physical_size),
            ))
            .child(property_row(
                zipbox_i18n::tr("压缩率"),
                format_ratio(archive.total_size, archive.physical_size),
            ))
            .child(property_row(
                zipbox_i18n::tr("内容"),
                zipbox_i18n::tf(
                    "{} 个文件，{} 个文件夹",
                    &[
                        &(format_count(archive.file_count())).to_string()[..],
                        &(format_count(archive.dir_count())).to_string()[..],
                    ],
                ),
            ))
            .when(!archive.warnings.is_empty(), |this| {
                this.child(property_row(
                    zipbox_i18n::tr("提示"),
                    zipbox_i18n::tf("{} 条", &[&(archive.warnings.len()).to_string()[..]]),
                ))
            })
            .when_some(
                archive
                    .comment
                    .as_ref()
                    .filter(|comment| !comment.trim().is_empty()),
                |this, comment| {
                    this.child(
                        v_flex()
                            .gap(px(6.0))
                            .pt(px(12.0))
                            .child(section_title(zipbox_i18n::tr("压缩包注释"), palette))
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(180.0))
                                    .overflow_y_scrollbar()
                                    .rounded(px(RADIUS_CONTROL))
                                    .bg(palette.hover)
                                    .p(px(10.0))
                                    .text_size(px(TEXT_CAPTION))
                                    .line_height(px(LEADING_CAPTION))
                                    .text_color(palette.secondary)
                                    .child(comment.clone()),
                            ),
                    )
                },
            );
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap(px(7.0))
            .child(
                kit_button("properties-test")
                    .small()
                    .label(zipbox_i18n::tr("测试完整性"))
                    .icon(Icon::new(AppIcon::Check).size(px(13.0)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.test_archive(tab_id, window, cx)
                    })),
            )
            .child(div().flex_1())
            .child(
                kit_button("properties-reveal")
                    .small()
                    .label(zipbox_i18n::tr("显示位置"))
                    .on_click({
                        let path = path.clone();
                        move |_, _, _| reveal_in_file_manager(&path)
                    }),
            )
            .child(
                kit_button("properties-close")
                    .small()
                    .primary()
                    .label(zipbox_i18n::tr("关闭"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 520.0,
                title: zipbox_i18n::tr("压缩包信息"),
                subtitle: Some(archive.display_name.clone()),
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_settings_content(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette;
        let quick_start = h_flex().gap(px(8.0)).child(
            kit_button("settings-open-archive")
                .primary()
                .label(zipbox_i18n::tr("打开压缩包…"))
                .icon(Icon::new(AppIcon::FolderOpen).size(px(14.0)))
                .on_click(cx.listener(|this, _, window, cx| {
                    let start = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
                    this.open_file_picker(FilePickerPurpose::OpenArchives, start, None, window, cx);
                })),
        );
        let appearance = choice_group(
            ChoiceGroupSpec {
                id: "appearance",
                label: zipbox_i18n::tr("外观"),
                segment_width: 104.0,
            },
            [
                (
                    "theme-system",
                    AppearanceMode::System,
                    zipbox_i18n::tr("跟随系统"),
                ),
                (
                    "theme-light",
                    AppearanceMode::Light,
                    zipbox_i18n::tr("浅色"),
                ),
                ("theme-dark", AppearanceMode::Dark, zipbox_i18n::tr("深色")),
            ],
            self.settings.appearance,
            palette,
            cx.listener(|this, appearance: &AppearanceMode, window, cx| {
                this.set_appearance(*appearance, window, cx)
            }),
            window,
            cx,
        );
        let language = choice_group(
            ChoiceGroupSpec {
                id: "language",
                label: zipbox_i18n::tr("界面语言"),
                segment_width: 104.0,
            },
            [
                (
                    "language-system",
                    LanguageMode::System,
                    zipbox_i18n::tr("跟随系统"),
                ),
                (
                    "language-chinese",
                    LanguageMode::Chinese,
                    zipbox_i18n::tr("简体中文"),
                ),
                ("language-english", LanguageMode::English, "English"),
            ],
            self.settings.language,
            palette,
            cx.listener(|this, mode: &LanguageMode, _, cx| this.set_language_mode(*mode, cx)),
            window,
            cx,
        );
        use zipbox_engine::{CompressionLevel, CreateFormat, ZipMethod};
        let current_format = self.settings.compression_format;
        let format_weak = cx.entity().downgrade();
        let setting_format = kit_button("setting-compression-format")
            .label(zipbox_i18n::tf(
                "默认格式：{}",
                &[&(current_format.label()).to_string()[..]],
            ))
            .dropdown_caret(true)
            .accessibility_label(zipbox_i18n::tr("选择默认压缩格式"))
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for candidate in [CreateFormat::Zip, CreateFormat::SevenZ] {
                    menu = menu.item(setting_format_item(
                        format_weak.clone(),
                        candidate,
                        current_format == candidate,
                    ));
                }
                menu = menu.separator();
                for candidate in [
                    CreateFormat::Tar,
                    CreateFormat::TarGz,
                    CreateFormat::TarBz2,
                    CreateFormat::TarXz,
                    CreateFormat::TarZst,
                ] {
                    menu = menu.item(setting_format_item(
                        format_weak.clone(),
                        candidate,
                        current_format == candidate,
                    ));
                }
                menu = menu.separator();
                for candidate in [
                    CreateFormat::Gzip,
                    CreateFormat::Bzip2,
                    CreateFormat::Xz,
                    CreateFormat::Zstd,
                ] {
                    menu = menu.item(setting_format_item(
                        format_weak.clone(),
                        candidate,
                        current_format == candidate,
                    ));
                }
                menu
            });
        let setting_level = choice_group(
            ChoiceGroupSpec {
                id: "setting-compression-level",
                label: zipbox_i18n::tr("默认压缩级别"),
                segment_width: 64.0,
            },
            [
                (
                    "setting-level-store",
                    CompressionLevel::Store,
                    zipbox_i18n::tr("存储"),
                ),
                (
                    "setting-level-fast",
                    CompressionLevel::Fast,
                    zipbox_i18n::tr("快速"),
                ),
                (
                    "setting-level-normal",
                    CompressionLevel::Normal,
                    zipbox_i18n::tr("标准"),
                ),
                (
                    "setting-level-ultra",
                    CompressionLevel::Ultra,
                    zipbox_i18n::tr("极限"),
                ),
            ],
            self.settings.compression_level,
            palette,
            cx.listener(|this, level: &CompressionLevel, _, cx| {
                this.set_compression_default_level(*level, cx);
            }),
            window,
            cx,
        );
        let setting_method = choice_group(
            ChoiceGroupSpec {
                id: "setting-compression-method",
                label: zipbox_i18n::tr("默认 ZIP 算法"),
                segment_width: 88.0,
            },
            [
                ("setting-method-deflate", ZipMethod::Deflate, "Deflate"),
                ("setting-method-zstd", ZipMethod::Zstd, "Zstandard"),
            ],
            self.settings.compression_method,
            palette,
            cx.listener(|this, method: &ZipMethod, _, cx| {
                this.set_compression_default_method(*method, cx);
            }),
            window,
            cx,
        );
        let compression = v_flex()
            .gap(px(10.0))
            .child(
                h_flex()
                    .gap(px(12.0))
                    .flex_wrap()
                    .items_end()
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(section_title(zipbox_i18n::tr("默认格式"), palette))
                            .child(setting_format),
                    )
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(section_title(zipbox_i18n::tr("默认压缩级别"), palette))
                            .child(setting_level),
                    )
                    .when(current_format == CreateFormat::Zip, |row| {
                        row.child(
                            v_flex()
                                .gap(px(4.0))
                                .child(section_title(zipbox_i18n::tr("默认 ZIP 算法"), palette))
                                .child(setting_method),
                        )
                    }),
            )
            .child(div().h(px(1.0)).w_full().bg(palette.separator))
            .child(toggle_row(
                "setting-compression-hidden",
                zipbox_i18n::tr("包含隐藏文件"),
                zipbox_i18n::tr("压缩时默认包含以 . 开头或带隐藏属性的条目"),
                self.settings.compression_include_hidden,
                false,
                palette,
                cx.listener(|this, enabled: &bool, _, cx| {
                    this.set_compression_default_include_hidden(*enabled, cx);
                }),
            ))
            .child(toggle_row(
                "setting-compression-junk",
                zipbox_i18n::tr("排除系统垃圾文件"),
                zipbox_i18n::tr("压缩时默认排除 .DS_Store、__MACOSX 等文件"),
                self.settings.compression_exclude_junk,
                false,
                palette,
                cx.listener(|this, enabled: &bool, _, cx| {
                    this.set_compression_default_exclude_junk(*enabled, cx);
                }),
            ))
            .child(form_message(
                zipbox_i18n::tr("这些选项会作为新压缩任务的默认值。"),
                palette.secondary,
            ));
        let preview = v_flex()
            .gap(px(4.0))
            .child(toggle_row(
                "setting-sidebar-preview",
                zipbox_i18n::tr("预览侧栏"),
                zipbox_i18n::tr("新打开的压缩包窗口默认展开右侧预览侧栏"),
                self.settings.preview_sidebar,
                false,
                palette,
                cx.listener(|this, enabled: &bool, _window, cx| {
                    this.set_preview_sidebar_default(*enabled, cx);
                }),
            ))
            .child(div().h(px(1.0)).w_full().bg(palette.separator))
            .child(toggle_row(
                "setting-hover",
                zipbox_i18n::tr("悬浮预览"),
                zipbox_i18n::tr("新打开的压缩包窗口默认启用悬浮预览"),
                self.hover_preview_enabled(),
                false,
                palette,
                cx.listener(|this, enabled: &bool, _window, cx| {
                    this.set_hover_preview(*enabled, cx);
                }),
            ));
        let desktop = cx.global::<crate::desktop::DesktopState>();
        let autostart_hint = match &desktop.autostart {
            Ok(_) if desktop.autostart_pending => {
                zipbox_i18n::tr("请在系统设置的「登录项与扩展」中允许 ZipBox 启动。")
            }
            Ok(_) => zipbox_i18n::tr("登录系统时启动 ZipBox，关闭窗口后仍可通过系统托盘打开。"),
            Err(reason) => reason,
        };
        let background = v_flex()
            .gap(px(4.0))
            .child(toggle_row(
                "setting-autostart",
                zipbox_i18n::tr("登录时启动"),
                autostart_hint,
                desktop.autostart.as_ref().is_ok_and(|enabled| *enabled),
                desktop.autostart.is_err(),
                palette,
                |enabled, _, cx| crate::desktop::set_autostart(*enabled, cx),
            ))
            .child(div().h(px(1.0)).w_full().bg(palette.separator))
            .child(toggle_row(
                "setting-staging-monitor",
                zipbox_i18n::tr("拖拽监听"),
                zipbox_i18n::tr("拖动文件时自动显示灵动岛。关闭后仍可手动打开暂存区。"),
                crate::staging::enabled(cx),
                !cfg!(any(target_os = "macos", target_os = "windows")),
                palette,
                |enabled, _, cx| crate::desktop::set_monitor(*enabled, cx),
            ))
            .when_some(desktop.error.as_deref(), |this, error| {
                this.child(field_error("desktop-error", error, palette))
            });
        let extraction = v_flex()
            .gap(px(10.0))
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title(zipbox_i18n::tr("同名文件"), palette))
                    .child(choice_group(
                        ChoiceGroupSpec {
                            id: "setting-extract-overwrite",
                            label: zipbox_i18n::tr("同名文件默认处理"),
                            segment_width: 88.0,
                        },
                        [
                            (
                                "overwrite-replace",
                                ExtractOverwrite::Overwrite,
                                zipbox_i18n::tr("覆盖"),
                            ),
                            (
                                "overwrite-skip",
                                ExtractOverwrite::Skip,
                                zipbox_i18n::tr("跳过"),
                            ),
                            (
                                "overwrite-rename",
                                ExtractOverwrite::Rename,
                                zipbox_i18n::tr("自动重命名"),
                            ),
                        ],
                        self.settings.extract_overwrite,
                        palette,
                        cx.listener(|this, value: &ExtractOverwrite, _, cx| {
                            this.set_extract_overwrite(*value, cx);
                        }),
                        window,
                        cx,
                    )),
            )
            .child(div().h(px(1.0)).w_full().bg(palette.separator))
            .child(toggle_row(
                "setting-extract-open-after",
                zipbox_i18n::tr("完成后打开文件夹"),
                zipbox_i18n::tr("解压完成后自动在文件管理器中显示目标文件夹"),
                self.settings.extract_open_after,
                false,
                palette,
                cx.listener(|this, enabled: &bool, _window, cx| {
                    this.set_extract_open_after(*enabled, cx);
                }),
            ))
            .child(form_message(
                zipbox_i18n::tr("这些选项会作为新解压对话框的默认值。"),
                palette.secondary,
            ));
        let about = v_flex()
            .gap(px(10.0))
            .child(
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .child(img("app-icon.png").size(px(24.0)).rounded(px(7.0)))
                    .child(
                        v_flex()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_medium()
                                    .child(format!("ZipBox {}", env!("CARGO_PKG_VERSION"))),
                            )
                            .child(form_message(
                                zipbox_i18n::tr("跨平台压缩包管理器"),
                                palette.secondary,
                            )),
                    ),
            )
            .child(form_message(
                &zipbox_i18n::tf(
                    "浏览和解压 {}\n支持编辑非分卷的外层 ZIP 与 7Z（含加密压缩包）。",
                    &[&(supported_formats_text()).to_string()[..]],
                ),
                palette.secondary,
            ));
        v_flex()
            .gap(px(20.0))
            .pt(px(4.0))
            .child(settings_section(
                zipbox_i18n::tr("快速开始"),
                quick_start,
                palette,
            ))
            .child(settings_section(
                zipbox_i18n::tr("外观"),
                appearance,
                palette,
            ))
            .child(settings_section(zipbox_i18n::tr("语言"), language, palette))
            .child(settings_section(
                zipbox_i18n::tr("后台运行"),
                background,
                palette,
            ))
            .child(settings_section(zipbox_i18n::tr("预览"), preview, palette))
            .child(settings_section(
                zipbox_i18n::tr("压缩"),
                compression,
                palette,
            ))
            .child(settings_section(
                zipbox_i18n::tr("解压"),
                extraction,
                palette,
            ))
            .child(settings_section(zipbox_i18n::tr("关于"), about, palette))
            .into_any_element()
    }
}
