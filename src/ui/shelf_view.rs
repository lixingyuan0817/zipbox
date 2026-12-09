use super::*;
use crate::shelf::ShelfRow;

impl ZipBoxApp {
    pub(super) fn render_sidebar(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let shelf_label = self.shelf_label();
        let busy = self.job.is_some();
        let empty = self.shelf.is_empty();
        let rows = Arc::new(self.shelf.visible_rows());
        let selected = self.shelf_selected;
        let weak = cx.entity().downgrade();
        let header = h_flex()
            .items_center()
            .gap(px(4.0))
            .child(div().text_size(px(13.0)).font_medium().child(shelf_label))
            .when(!empty, |this| {
                this.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.secondary)
                        .font_features(tabular_numbers())
                        .child(self.shelf.len().to_string()),
                )
            })
            .child(div().flex_1())
            .when(!empty, |this| {
                this.child(
                    icon_button("shelf-add", AppIcon::Plus, "添加文件或文件夹")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.shelf_pick_files(None, window, cx)
                        })),
                )
            })
            .child(
                icon_button("shelf-new-folder", AppIcon::FolderPlus, "新建文件夹")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_shelf_name_dialog(ShelfNameAction::Create(None), window, cx)
                    })),
            )
            .when(!empty, |this| {
                this.child(
                    icon_button("shelf-clear", AppIcon::Trash, format!("清空{shelf_label}"))
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.request_clear_shelf(window, cx)),
                        ),
                )
            });

        let panel = v_flex()
            .id("file-box")
            .track_focus(&self.shelf_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.shelf_key_down(event, window, cx)
            }))
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .p(px(12.0))
            .bg(palette.sidebar)
            .rounded(px(RADIUS_SURFACE))
            .border_1()
            .border_color(palette.border)
            .child(header)
            .when(empty, |this| {
                this.child(
                    dropzone_surface(palette)
                        .v_flex()
                        .flex_1()
                        .min_h(px(96.0))
                        .w_full()
                        .p(px(12.0))
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(
                            Icon::new(AppIcon::ArchiveRestore)
                                .size(px(26.0))
                                .text_color(palette.tertiary),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_medium()
                                .text_color(palette.text)
                                .child("拖入文件或文件夹"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(palette.secondary)
                                .text_center()
                                .child("整理多个压缩包中的文件"),
                        )
                        .child(
                            Button::new("shelf-add-empty")
                                .outline()
                                .small()
                                .label("添加文件")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.shelf_pick_files(None, window, cx)
                                })),
                        ),
                )
            })
            .when(!empty, |this| {
                let weak = weak.clone();
                this.child(
                    div()
                        .id("shelf-tree-container")
                        .role(Role::Tree)
                        .aria_label(format!("{shelf_label}目录树"))
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .child(
                            uniform_list("shelf-tree", rows.len(), move |range, _window, _cx| {
                                range
                                    .map(|index| {
                                        let row = &rows[index];
                                        render_shelf_row(
                                            row,
                                            selected == Some(row.id),
                                            busy,
                                            palette,
                                            weak.clone(),
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .size_full()
                            .track_scroll(&self.shelf_scroll),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .child(
                            Button::new("shelf-export")
                                .outline()
                                .small()
                                .flex_1()
                                .h(px(30.0))
                                .label("导出")
                                .icon(Icon::new(AppIcon::Download).size(px(12.0)))
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.shelf_export(window, cx)
                                    }),
                                ),
                        )
                        .child(
                            Button::new("shelf-compress")
                                .ghost()
                                .small()
                                .flex_1()
                                .h(px(30.0))
                                .label("压缩")
                                .icon(Icon::new(AppIcon::Archive).size(px(12.0)))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.shelf_new_archive(window, cx)
                                })),
                        ),
                )
            });
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(shelf_drop_target(
                panel,
                None,
                self.shelf.folder_path(None).unwrap(),
                busy,
                weak,
                palette,
            ))
    }

    pub(super) fn render_shelf_name_modal(
        &self,
        modal: &ShelfNameModal,
        viewport_h: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let (title, confirm) = match modal.action {
            ShelfNameAction::Create(_) => ("新建文件夹", "创建"),
            ShelfNameAction::Rename(_) => ("重命名", "重命名"),
        };
        let body = v_flex()
            .gap(px(9.0))
            .child(
                Input::new(&modal.input)
                    .h(px(34.0))
                    .aria_label("文件夹或文件名称"),
            )
            .when_some(modal.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.danger)
                        .child(error),
                )
            });
        let footer = h_flex()
            .w_full()
            .justify_end()
            .gap(px(7.0))
            .child(
                Button::new("shelf-name-cancel")
                    .outline()
                    .label("取消")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .child(
                Button::new("shelf-name-submit")
                    .primary()
                    .label(confirm)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.submit_shelf_name(window, cx)),
                    ),
            );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            viewport_h,
            DialogSpec {
                width: 380.0,
                title,
                subtitle: None,
            },
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
    }

    pub(super) fn shelf_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() || self.menu.is_some() {
            return;
        }
        let rows = self.shelf.visible_rows();
        if event.keystroke.key == "f10" && event.keystroke.modifiers.shift {
            if let Some((index, row)) = rows
                .iter()
                .enumerate()
                .find(|(_, row)| Some(row.id) == self.shelf_selected)
            {
                let pos = {
                    let state = self.shelf_scroll.0.borrow();
                    let bounds = state.base_handle.bounds();
                    let y = bounds.top()
                        + state.base_handle.offset().y
                        + px((index as f32 + 0.5) * 32.0);
                    point(
                        bounds.left() + px(18.0),
                        y.clamp(bounds.top(), bounds.bottom()),
                    )
                };
                self.open_shelf_menu(row.id, pos, window, cx);
                cx.stop_propagation();
                window.prevent_default();
            }
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        if rows.is_empty() {
            return;
        }
        let current = self
            .shelf_selected
            .and_then(|id| rows.iter().position(|row| row.id == id));
        let index = current.unwrap_or(0);
        let row = &rows[index];
        let target = match event.keystroke.key.as_str() {
            "up" => Some(index.saturating_sub(1)),
            "down" => Some(if current.is_none() {
                0
            } else {
                (index + 1).min(rows.len() - 1)
            }),
            "home" => Some(0),
            "end" => Some(rows.len() - 1),
            "left" => {
                if row.is_dir && row.expanded {
                    self.shelf.set_expanded(row.id, false);
                    Some(index)
                } else {
                    row.parent
                        .and_then(|id| rows.iter().position(|item| item.id == id))
                }
            }
            "right" => {
                if row.is_dir && !row.expanded {
                    self.shelf.set_expanded(row.id, true);
                    Some(index)
                } else if row.is_dir && row.child_count > 0 {
                    Some((index + 1).min(rows.len() - 1))
                } else {
                    None
                }
            }
            "enter" | "space" if row.is_dir => {
                self.toggle_shelf_folder(row.id, window, cx);
                None
            }
            "f2" if current.is_some() => {
                self.open_shelf_name_dialog(ShelfNameAction::Rename(row.id), window, cx);
                None
            }
            "delete" | "backspace" if current.is_some() => {
                self.request_remove_shelf_item(row.id, window, cx);
                None
            }
            _ => return,
        };
        if let Some(index) = target {
            self.shelf_selected = Some(rows[index].id);
            self.shelf_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn shelf_drop_target(
    element: Stateful<Div>,
    parent: Option<u64>,
    target_path: std::path::PathBuf,
    busy: bool,
    weak: WeakEntity<ZipBoxApp>,
    palette: Palette,
) -> Stateful<Div> {
    let archive = weak.clone();
    let external = weak.clone();
    element
        .can_drop(move |payload, _, _| {
            !busy
                && payload
                    .downcast_ref::<ShelfDragPayload>()
                    .is_none_or(|payload| {
                        payload.path.parent() != Some(target_path.as_path())
                            && !target_path.starts_with(&payload.path)
                    })
        })
        .on_drop::<ArchiveDragPayload>(move |payload, window, cx| {
            let _ = archive.update(cx, |this, cx| {
                this.add_archive_to_shelf_from_payload(payload.clone(), parent, window, cx)
            });
        })
        .on_drop::<ExternalPaths>(move |paths, window, cx| {
            let _ = external.update(cx, |this, cx| {
                this.shelf_add_external(paths.paths(), parent, window, cx)
            });
        })
        .on_drop::<ShelfDragPayload>(move |payload, _, cx| {
            let _ = weak.update(cx, |this, cx| this.move_shelf_item(payload.id, parent, cx));
        })
        .drag_over::<ArchiveDragPayload>(move |style, _, _, _| {
            style
                .bg(palette.selected)
                .border_color(palette.selection_indicator)
        })
        .drag_over::<ExternalPaths>(move |style, _, _, _| {
            style
                .bg(palette.selected)
                .border_color(palette.selection_indicator)
        })
        .drag_over::<ShelfDragPayload>(move |style, _, _, _| {
            style
                .bg(palette.selected)
                .border_color(palette.selection_indicator)
        })
}

fn render_shelf_row(
    row: &ShelfRow,
    selected: bool,
    busy: bool,
    palette: Palette,
    weak: WeakEntity<ZipBoxApp>,
) -> AnyElement {
    let id = row.id;
    let is_dir = row.is_dir;
    let expanded = row.expanded;
    let parent = if is_dir { Some(id) } else { row.parent };
    let click = weak.clone();
    let toggle = weak.clone();
    let context = weak.clone();
    let remove = weak.clone();
    let chevron = if is_dir {
        div()
            .id(ElementId::Name(SharedString::from(format!(
                "shelf-toggle-{id}"
            ))))
            .size(px(16.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label(if expanded {
                "折叠文件夹"
            } else {
                "展开文件夹"
            })
            .rounded(px(4.0))
            .hover(|this| this.bg(palette.hover))
            .active(|this| this.bg(palette.selected_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let _ = toggle.update(cx, |this, cx| this.toggle_shelf_folder(id, window, cx));
            })
            .child(
                Icon::new(if expanded {
                    AppIcon::ChevronDown
                } else {
                    AppIcon::ChevronRight
                })
                .size(px(11.0))
                .text_color(palette.secondary),
            )
            .into_any_element()
    } else {
        div().size(px(16.0)).flex_shrink_0().into_any_element()
    };
    let item = h_flex()
        .id(ElementId::Name(SharedString::from(format!("shelf-{id}"))))
        .role(Role::TreeItem)
        .aria_label(format!(
            "{}，{}，{}",
            row.name,
            if is_dir { "文件夹" } else { "文件" },
            row.source
        ))
        .aria_level(row.depth + 1)
        .aria_selected(selected)
        .when(is_dir, |this| {
            let accessibility = weak.clone();
            let action = if expanded {
                AccessibleAction::Collapse
            } else {
                AccessibleAction::Expand
            };
            this.aria_expanded(expanded)
                .on_a11y_action(action, move |_, window, cx| {
                    let _ = accessibility.update(cx, |this, cx| {
                        this.shelf.set_expanded(id, !expanded);
                        this.select_shelf_item(id, window, cx);
                    });
                })
        })
        .h(px(32.0))
        .w_full()
        .relative()
        .pl(px((row.depth.min(7) as f32) * 12.0 + 5.0))
        .pr(px(3.0))
        .gap(px(4.0))
        .rounded(px(RADIUS_CONTROL))
        .bg(if selected {
            palette.selected
        } else {
            color(0, 0.0)
        })
        .hover(|this| {
            this.bg(if selected {
                palette.selected_hover
            } else {
                palette.hover
            })
        })
        .active(move |this| this.bg(palette.selected_hover))
        .cursor_pointer()
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            let _ = click.update(cx, |this, cx| {
                if is_dir && event.click_count() == 2 {
                    this.toggle_shelf_folder(id, window, cx);
                } else {
                    this.select_shelf_item(id, window, cx);
                }
            });
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let _ = context.update(cx, |this, cx| {
                this.open_shelf_menu(id, event.position, window, cx)
            });
        })
        .when(!busy, |this| {
            this.on_drag(
                ShelfDragPayload {
                    id,
                    path: row.path.clone(),
                    name: row.name.clone(),
                    is_dir,
                },
                |payload, _, _, cx| {
                    cx.new(|_| DragGhost {
                        label: payload.name.clone(),
                        count: 1,
                        is_dir: payload.is_dir,
                    })
                },
            )
            .external_drag_payload(|payload: &ShelfDragPayload, _, _| {
                Some(ExternalDragPayload::Files(FileDragPaths::new([(
                    payload.path.clone(),
                    payload.is_dir,
                )])))
            })
        })
        .when(selected, |this| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(7.0))
                    .w(px(3.0))
                    .h(px(18.0))
                    .rounded(px(1.5))
                    .bg(palette.selection_indicator),
            )
        })
        .child(chevron)
        .child(
            Icon::new(if is_dir {
                if expanded {
                    AppIcon::FolderOpen
                } else {
                    AppIcon::Folder
                }
            } else {
                AppIcon::File
            })
            .size(px(14.0))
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
                .text_size(px(12.0))
                .when(is_dir, |this| this.font_medium())
                .child(row.name.clone()),
        )
        .when(!busy && selected, |this| {
            this.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "shelf-remove-{id}"
                    ))))
                    .role(Role::Button)
                    .aria_label(format!("移除 {}", row.name))
                    .size(px(22.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .hover(|this| this.bg(palette.hover))
                    .active(|this| this.bg(palette.selected_hover))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = remove.update(cx, |this, cx| {
                            this.request_remove_shelf_item(id, window, cx)
                        });
                    })
                    .child(
                        Icon::new(AppIcon::X)
                            .size(px(10.0))
                            .text_color(palette.tertiary),
                    ),
            )
        })
        .when(!busy && !selected, |this| {
            this.child(div().w(px(22.0)).flex_shrink_0())
        });
    let target_path = if is_dir {
        row.path.clone()
    } else {
        row.path.parent().unwrap().to_path_buf()
    };
    shelf_drop_target(item, parent, target_path, busy, weak, palette).into_any_element()
}
