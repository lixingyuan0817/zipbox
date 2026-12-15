use super::*;
use crate::theme::MOTION_SNAPPY;
use std::collections::BTreeSet;
use std::path::PathBuf;

const GRID_ROW_HEIGHT: f32 = 112.0;
const GRID_MIN_WIDTH: f32 = 104.0;
const GRID_MAX_WIDTH: f32 = 128.0;
const GRID_GAP: f32 = 12.0;
const GRID_PADDING: f32 = WORKSPACE_GUTTER;
const GRID_ROW_PADDING: f32 = 6.0;
const GRID_GLYPH_WELL: f32 = 72.0;
const MARQUEE_THRESHOLD: f64 = 3.0;
const MARQUEE_SCROLL_EDGE: f32 = 24.0;
const PREVIEW_SIDEBAR_WIDTH: f32 = 300.0;

pub(super) fn archive_list_row_height(search_active: bool) -> f32 {
    if search_active { 36.0 } else { 26.0 }
}

fn grid_tile_width(width: Pixels, columns: usize) -> Pixels {
    ((width - px(2.0 * GRID_PADDING + GRID_GAP * (columns - 1) as f32)) / columns as f32)
        .clamp(px(0.0), px(GRID_MAX_WIDTH))
}

pub(super) fn archive_focus_outline(color: Hsla, radius: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .border_1()
        .border_color(color)
}

#[derive(Clone, Copy)]
struct MarqueeLayout {
    viewport: Bounds<Pixels>,
    offset: Point<Pixels>,
    mode: ArchiveViewMode,
    columns: usize,
    row_height: f32,
}

impl MarqueeLayout {
    fn content_point(self, position: Point<Pixels>) -> Point<Pixels> {
        position.clamp(&self.viewport.origin, &self.viewport.bottom_right())
            - self.viewport.origin
            - self.offset
    }

    fn item_bounds(self, index: usize) -> Bounds<Pixels> {
        let row_top = px((index / self.columns) as f32 * self.row_height);
        match self.mode {
            ArchiveViewMode::List => Bounds::new(
                point(px(LIST_ROW_PADDING), row_top + px(LIST_ROW_MARGIN)),
                size(
                    self.viewport.size.width - px(2.0 * LIST_ROW_PADDING),
                    px(self.row_height - 2.0 * LIST_ROW_MARGIN),
                ),
            ),
            ArchiveViewMode::Icons => {
                let width = grid_tile_width(self.viewport.size.width, self.columns);
                let column = (index % self.columns) as f32;
                Bounds::new(
                    point(
                        px(GRID_PADDING) + (width + px(GRID_GAP)) * column,
                        row_top + px(GRID_ROW_PADDING),
                    ),
                    size(width, px(GRID_ROW_HEIGHT - 2.0 * GRID_ROW_PADDING)),
                )
            }
        }
    }

    fn item_at(self, position: Point<Pixels>, count: usize) -> Option<usize> {
        let row = (f32::from(position.y) / self.row_height).floor() as usize;
        let start = row.saturating_mul(self.columns).min(count);
        let end = start.saturating_add(self.columns).min(count);
        (start..end).find(|&index| self.item_bounds(index).contains(&position))
    }

    fn intersecting_items(
        self,
        rectangle: Bounds<Pixels>,
        count: usize,
    ) -> impl Iterator<Item = usize> {
        let height = self.row_height;
        let start = ((f32::from(rectangle.top()) / height).floor() as usize)
            .saturating_mul(self.columns)
            .min(count);
        let end = ((f32::from(rectangle.bottom()) / height).ceil() as usize)
            .saturating_mul(self.columns)
            .min(count);
        (start..end).filter(move |&index| self.item_bounds(index).intersects(&rectangle))
    }

    fn rectangle(self, origin: Point<Pixels>, current: Point<Pixels>) -> Bounds<Pixels> {
        let mut bounds = Bounds::from_corners(origin.min(&current), origin.max(&current));
        bounds.size.width = bounds.size.width.max(px(1.0));
        bounds.size.height = bounds.size.height.max(px(1.0));
        bounds
    }

    fn scroll_step(self, pointer: Point<Pixels>) -> Pixels {
        let edge = px(MARQUEE_SCROLL_EDGE);
        let top = (self.viewport.top() + edge - pointer.y).clamp(px(0.0), edge);
        let bottom = (pointer.y - self.viewport.bottom() + edge).clamp(px(0.0), edge);
        (top - bottom) * 0.5
    }
}

impl ZipBoxApp {
    fn update_archive_marquee(
        &mut self,
        tab_id: u64,
        mut layout: MarqueeLayout,
        pointer: Point<Pixels>,
        scroll_at_edges: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.active_tab_mut().filter(|tab| tab.id == tab_id) else {
            return false;
        };
        let Some(marquee) = tab.marquee.as_mut() else {
            return false;
        };
        if scroll_at_edges && marquee.dragging {
            let scroll = tab.scroll.0.borrow().base_handle.clone();
            let y = (layout.offset.y + layout.scroll_step(pointer))
                .clamp(-scroll.max_offset().y, px(0.0));
            if y != layout.offset.y {
                layout.offset.y = y;
                scroll.set_offset(layout.offset);
            }
        }
        let current = layout.content_point(pointer);
        let dragging =
            marquee.dragging || (current - marquee.origin).magnitude() >= MARQUEE_THRESHOLD;
        let changed = marquee.current != current
            || marquee.pointer != pointer
            || marquee.dragging != dragging;
        marquee.current = current;
        marquee.pointer = pointer;
        marquee.dragging = dragging;
        if !dragging || !changed {
            return true;
        }

        let rectangle = layout.rectangle(marquee.origin, current);
        let toggle = !marquee.modifiers.shift && marquee.modifiers.secondary(cx);
        let mut selection = if marquee.modifiers.shift || toggle {
            (*marquee.initial_selection).clone()
        } else {
            BTreeSet::new()
        };
        let mut last_selected = None;
        for index in layout.intersecting_items(rectangle, tab.visible.len()) {
            let path = &tab.visible[index].path;
            if toggle && selection.remove(path) {
                continue;
            }
            selection.insert(path.clone());
            last_selected = Some(path.clone());
        }
        let focus = last_selected
            .or_else(|| {
                tab.preview_path
                    .clone()
                    .filter(|path| selection.contains(path))
            })
            .or_else(|| selection.iter().next().cloned());
        if *tab.selection != selection {
            tab.selection = Arc::new(selection);
        }
        tab.last_clicked = focus.clone();
        tab.preview_path = focus;
        cx.notify();
        true
    }

    fn finish_archive_marquee(
        &mut self,
        tab_id: u64,
        layout: MarqueeLayout,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.update_archive_marquee(tab_id, layout, event.position, false, cx) {
            return false;
        }
        let tab = self.active_tab_mut().unwrap();
        let marquee = tab.marquee.take().unwrap();
        if !marquee.dragging && layout.viewport.contains(&event.position) {
            let released_on =
                layout.item_at(layout.content_point(event.position), tab.visible.len());
            if let Some(index) = marquee
                .press_index
                .filter(|&index| Some(index) == released_on)
            {
                let row = tab.visible[index].clone();
                self.on_row_click(
                    tab_id,
                    row,
                    marquee.modifiers,
                    event.click_count,
                    window,
                    cx,
                );
                return true;
            }
            if marquee.press_index.is_none()
                && !marquee.modifiers.shift
                && !marquee.modifiers.secondary(cx)
            {
                tab.selection = Arc::new(BTreeSet::new());
                tab.last_clicked = None;
                tab.preview_path = None;
            }
        }
        cx.notify();
        true
    }

    pub(super) fn render_archive_marquee(
        &self,
        tab: &TabState,
        mode: ArchiveViewMode,
        columns: usize,
        name_edges: Option<Rc<RefCell<BTreeMap<usize, Pixels>>>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab_id = tab.id;
        let count = tab.visible.len();
        let palette = self.palette;
        let scroll = tab.scroll.0.borrow().base_handle.clone();
        let row_height = match mode {
            ArchiveViewMode::List => archive_list_row_height(!tab.search.trim().is_empty()),
            ArchiveViewMode::Icons => GRID_ROW_HEIGHT,
        };
        let marquee = tab
            .marquee
            .as_ref()
            .map(|marquee| (marquee.origin, marquee.pointer, marquee.dragging));
        let weak = cx.entity().downgrade();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let layout = MarqueeLayout {
                    viewport: bounds,
                    offset: scroll.offset(),
                    mode,
                    columns,
                    row_height,
                };
                if let Some((origin, pointer, true)) = marquee {
                    let rectangle = layout.rectangle(origin, layout.content_point(pointer));
                    let rectangle = Bounds::new(
                        rectangle.origin + bounds.origin + layout.offset,
                        rectangle.size,
                    );
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        window.paint_quad(
                            outline(
                                rectangle,
                                palette.selection_indicator.opacity(0.85),
                                BorderStyle::default(),
                            )
                            .background(palette.selection_indicator.opacity(0.12)),
                        );
                    });
                    let weak = weak.clone();
                    let scroll = scroll.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let pointer = this
                                .active_tab()
                                .filter(|tab| tab.id == tab_id)
                                .and_then(|tab| tab.marquee.as_ref())
                                .filter(|marquee| marquee.dragging)
                                .map(|marquee| marquee.pointer);
                            if let Some(pointer) = pointer {
                                this.update_archive_marquee(
                                    tab_id,
                                    MarqueeLayout {
                                        offset: scroll.offset(),
                                        ..layout
                                    },
                                    pointer,
                                    true,
                                    cx,
                                );
                            }
                        });
                    });
                }

                let down = weak.clone();
                let down_scroll = scroll.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                        || cx.has_active_drag()
                    {
                        return;
                    }
                    let layout = MarqueeLayout {
                        offset: down_scroll.offset(),
                        ..layout
                    };
                    let origin = layout.content_point(event.position);
                    let press_index = layout.item_at(origin, count);
                    let text_right = press_index.and_then(|index| {
                        name_edges
                            .as_ref()
                            .and_then(|edges| edges.borrow().get(&index).copied())
                    });
                    let started = down
                        .update(cx, |this, cx| {
                            if press_index.is_some() {
                                if mode == ArchiveViewMode::Icons {
                                    return false;
                                }
                                let row_selected = press_index.is_some_and(|index| {
                                    this.active_tab()
                                        .filter(|tab| tab.id == tab_id)
                                        .is_some_and(|tab| {
                                            tab.visible.get(index).is_some_and(|row| {
                                                tab.selection.contains(&row.path)
                                            })
                                        })
                                });
                                if row_selected {
                                    return false;
                                }
                                if text_right.is_none_or(|right| origin.x <= right + px(6.0)) {
                                    return false;
                                }
                            }
                            this.begin_archive_marquee(
                                tab_id,
                                origin,
                                press_index,
                                event,
                                window,
                                cx,
                            )
                        })
                        .unwrap_or(false);
                    if started {
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                });

                let movement = weak.clone();
                let move_scroll = scroll.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if !event.dragging() {
                        return;
                    }
                    let handled = movement
                        .update(cx, |this, cx| {
                            this.update_archive_marquee(
                                tab_id,
                                MarqueeLayout {
                                    offset: move_scroll.offset(),
                                    ..layout
                                },
                                event.position,
                                false,
                                cx,
                            )
                        })
                        .unwrap_or(false);
                    if handled {
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                });

                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let handled = weak
                        .update(cx, |this, cx| {
                            this.finish_archive_marquee(
                                tab_id,
                                MarqueeLayout {
                                    offset: scroll.offset(),
                                    ..layout
                                },
                                event,
                                window,
                                cx,
                            )
                        })
                        .unwrap_or(false);
                    if handled {
                        cx.stop_propagation();
                        window.prevent_default();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    pub(crate) fn archive_grid_columns(&self, window: &Window) -> usize {
        if self
            .archive_window
            .as_ref()
            .is_none_or(|state| state.view_mode == ArchiveViewMode::List)
        {
            return 1;
        }
        let width = f32::from(window.viewport_size().width);
        ((width - 2.0 * GRID_PADDING + GRID_GAP) / (GRID_MIN_WIDTH + GRID_GAP))
            .floor()
            .max(1.0) as usize
    }

    fn archive_view_segment(
        id: &'static str,
        icon: AppIcon,
        tip: &'static str,
        active: bool,
        palette: Palette,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let mut segment = h_flex()
            .id(id)
            .role(Role::Button)
            .aria_label(tip)
            .aria_selected(active)
            .size(px(26.0))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_color(if active {
                palette.text
            } else {
                palette.secondary
            })
            .when(!active, move |this| {
                this.hover(move |style| style.bg(palette.accent_soft_strong))
                    .active(move |style| style.bg(palette.selected))
            })
            .focusable()
            .tab_stop(true)
            .focus_visible(move |style| style.bg(palette.hover))
            .cursor_pointer()
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .on_click(on_click)
            .child(Icon::new(icon).size(px(15.0)));
        segment.style().press_scale = Some((0.97, MOTION_SNAPPY));
        segment
    }

    pub(super) fn render_archive_view_controls(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self
            .archive_window
            .as_ref()
            .map_or(ArchiveViewMode::List, |state| state.view_mode);
        let palette = self.palette;
        let sort_tip = self
            .active_tab()
            .map(|tab| {
                zipbox_i18n::tf(
                    "排序：按{}，{}",
                    &[
                        &(tab.sort_key.label()).to_string()[..],
                        &(if tab.sort_asc {
                            zipbox_i18n::tr("升序")
                        } else {
                            zipbox_i18n::tr("降序")
                        })
                        .to_string()[..],
                    ],
                )
            })
            .unwrap_or_else(|| zipbox_i18n::tr("排序方式").to_string());
        let target = if mode == ArchiveViewMode::List {
            0.0
        } else {
            1.0
        };
        let offset = if cx.reduce_motion() {
            target
        } else {
            spring("archive-view-highlight", target, morph_spring(), window, cx).clamp(0.0, 1.0)
        };
        let thumb = if palette.dark {
            color(0x4A4A4C, 1.0)
        } else {
            color(0xFFFFFF, 1.0)
        };
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.0))
            .child(
                h_flex()
                    .relative()
                    .items_center()
                    .p(px(2.0))
                    .rounded_full()
                    .bg(palette.hover)
                    .child(
                        div()
                            .absolute()
                            .top(px(2.0))
                            .left(px(2.0 + 26.0 * offset))
                            .size(px(26.0))
                            .rounded_full()
                            .bg(thumb)
                            .shadow_xs(),
                    )
                    .child(Self::archive_view_segment(
                        "archive-view-list",
                        AppIcon::List,
                        zipbox_i18n::tr("列表视图"),
                        mode == ArchiveViewMode::List,
                        palette,
                        cx.listener(|this, _, window, cx| {
                            this.set_archive_view_mode(ArchiveViewMode::List, window, cx)
                        }),
                    ))
                    .child(Self::archive_view_segment(
                        "archive-view-icons",
                        AppIcon::LayoutGrid,
                        zipbox_i18n::tr("图标视图"),
                        mode == ArchiveViewMode::Icons,
                        palette,
                        cx.listener(|this, _, window, cx| {
                            this.set_archive_view_mode(ArchiveViewMode::Icons, window, cx)
                        }),
                    )),
            )
            .child(
                icon_button("archive-sort", AppIcon::ArrowUpDown, sort_tip)
                    .size(px(26.0))
                    .aria_expanded(
                        self.menu
                            .as_ref()
                            .is_some_and(|menu| menu.kind == MenuKind::Sort),
                    )
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.open_archive_sort_menu(event.position(), window, cx)
                    })),
            )
            .when(
                self.active_tab().is_some_and(|tab| tab.editable()),
                |this| {
                    this.child(
                        icon_button(
                            "archive-new-folder",
                            AppIcon::FolderPlus,
                            zipbox_i18n::tr("新建文件夹"),
                        )
                        .size(px(26.0))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(tab_id) = this.active_tab().map(|tab| tab.id) {
                                this.open_new_folder_dialog(tab_id, window, cx);
                            }
                        })),
                    )
                    .child(
                        icon_button(
                            "archive-add-files",
                            AppIcon::FilePlus,
                            zipbox_i18n::tr("添加文件…"),
                        )
                        .size(px(26.0))
                        .on_click(
                            cx.listener(|this, _, window, cx| {
                                this.add_files_to_archive(window, cx)
                            }),
                        ),
                    )
                },
            )
    }

    pub(super) fn render_archive_workspace(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let state = self.archive_window.as_ref().expect("archive window state");
        let active = self.active_tab();
        let toolbar = active.map(|tab| self.render_toolbar(tab, window, cx).into_any_element());
        let content =
            if let Some(tab) = active {
                let compact = window.viewport_size().width < px(COMPACT_VIEWPORT_WIDTH);
                match state.view_mode {
                    ArchiveViewMode::List => v_flex()
                        .size_full()
                        .min_h_0()
                        .when(!tab.visible.is_empty(), |this| {
                            this.child(self.render_column_header(tab.id, compact, cx))
                        })
                        .child(self.render_archive_list(tab, compact, window, cx))
                        .into_any_element(),
                    ArchiveViewMode::Icons => {
                        self.render_archive_grid(tab, window, cx).into_any_element()
                    }
                }
            } else {
                let opening = self.has_jobs() || self.modal.is_some();
                let message = state
                    .open_error
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| zipbox_i18n::tr("请重试或选择其他压缩包。").to_owned());
                let can_retry = !matches!(state.open_error, Some(EngineError::UnsupportedFormat));
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(16.0))
                    .p(px(24.0))
                    .child(
                        v_flex()
                            .id("archive-open-state")
                            .role(if opening { Role::Status } else { Role::Alert })
                            .w_full()
                            .max_w(px(440.0))
                            .items_center()
                            .gap(px(8.0))
                            .text_center()
                            .when(opening, |this| {
                                this.child(Spinner::new().color(palette.control))
                            })
                            .when(!opening, |this| {
                                this.child(
                                    Icon::new(AppIcon::CircleAlert)
                                        .size(px(28.0))
                                        .text_color(palette.error_text),
                                )
                            })
                            .child(div().text_size(px(TEXT_TITLE)).font_medium().child(
                                if opening {
                                    zipbox_i18n::tr("正在打开压缩包")
                                } else {
                                    zipbox_i18n::tr("无法打开压缩包")
                                },
                            ))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(TEXT_BODY))
                                    .text_color(palette.secondary)
                                    .child(state.source_name.clone()),
                            )
                            .when(!opening, |this| {
                                this.child(
                                    div()
                                        .w_full()
                                        .text_size(px(TEXT_CAPTION))
                                        .line_height(px(LEADING_CAPTION))
                                        .text_color(palette.secondary)
                                        .child(message),
                                )
                            }),
                    )
                    .when(!opening, |this| {
                        this.child(
                            h_flex()
                                .gap(px(8.0))
                                .when(can_retry, |this| {
                                    this.child(
                                        kit_button("archive-retry-open")
                                            .label(zipbox_i18n::tr("重试"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.retry_open_archive(window, cx)
                                            })),
                                    )
                                })
                                .child(
                                    kit_button("archive-choose-other")
                                        .primary()
                                        .label(zipbox_i18n::tr("打开其他文件…"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.choose_archive(window, cx)
                                        })),
                                ),
                        )
                    })
                    .into_any_element()
            };
        let sidebar_progress = if cx.reduce_motion() {
            if self.preview_sidebar_open { 1.0 } else { 0.0 }
        } else {
            spring(
                "preview-sidebar-reveal",
                if self.preview_sidebar_open { 1.0 } else { 0.0 },
                if self.preview_sidebar_open {
                    smooth_spring()
                } else {
                    Spring::new(MOTION_EXIT)
                },
                window,
                cx,
            )
            .clamp(0.0, 1.0)
        };
        v_flex()
            .size_full()
            .min_h_0()
            .when_some(toolbar, |this, toolbar| this.child(toolbar))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    .child(
                        div()
                            .id("archive-workspace-content")
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .bg(palette.panel)
                            .child(content),
                    )
                    .when(sidebar_progress > 0.001, |this| {
                        this.child(
                            div()
                                .id("preview-sidebar-clip")
                                .h_full()
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .justify_end()
                                .w(px(PREVIEW_SIDEBAR_WIDTH * sidebar_progress))
                                .border_l_1()
                                .border_color(palette.separator)
                                .child(self.render_preview_sidebar(cx)),
                        )
                    }),
            )
    }

    pub(super) fn render_file_drop_overlay(&self) -> AnyElement {
        let palette = self.palette;
        let count = self.file_drop_count.unwrap_or(0);
        let active = self.active_tab();
        let editable = active.is_some_and(|tab| tab.editable());
        let current_dir = active
            .map(|tab| tab.current_dir.clone())
            .unwrap_or_default();
        let location = if current_dir.is_empty() {
            zipbox_i18n::tr("根目录").to_string()
        } else {
            format!("“{current_dir}”")
        };
        let (icon, label, border, icon_color) = if active.is_none() {
            (
                AppIcon::CircleAlert,
                zipbox_i18n::tr("没有可添加文件的压缩包").to_string(),
                palette.border,
                palette.secondary,
            )
        } else if editable {
            (
                AppIcon::FolderPlus,
                if count > 1 {
                    zipbox_i18n::tf(
                        "松开以将 {} 个项目添加到{}",
                        &[&(count).to_string()[..], &(location).to_string()[..]],
                    )
                } else {
                    zipbox_i18n::tf("松开以添加到{}", &[&(location).to_string()[..]])
                },
                palette.control,
                palette.control,
            )
        } else {
            (
                AppIcon::Lock,
                zipbox_i18n::tr("此压缩包不支持编辑，无法添加文件").to_string(),
                palette.warning,
                palette.warning_text,
            )
        };
        div()
            .absolute()
            .top(px(TITLEBAR_HEIGHT + 8.0))
            .left(px(8.0))
            .right(px(8.0))
            .bottom(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(12.0))
            .border_2()
            .border_dashed()
            .border_color(border)
            .child(
                h_flex()
                    .px(px(14.0))
                    .h(px(36.0))
                    .gap(px(7.0))
                    .items_center()
                    .rounded_full()
                    .bg(palette.popover)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .child(Icon::new(icon).size(px(15.0)).text_color(icon_color))
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.text)
                            .child(label),
                    ),
            )
            .into_any_element()
    }

    fn render_preview_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette;
        let preview = self.sidebar_preview.as_ref();
        let current_dir = self
            .active_tab()
            .map(|tab| tab.current_dir.clone())
            .unwrap_or_default();
        let (header_icon, header_color, header_title, header_subtitle) = preview.map_or_else(
            || {
                (
                    AppIcon::PanelRight,
                    palette.secondary,
                    zipbox_i18n::tr("预览").to_string(),
                    String::new(),
                )
            },
            |preview| {
                let visual = file_visual_for(
                    &preview.row.path,
                    preview.row.is_dir,
                    palette.accent,
                    palette.dark,
                );
                (
                    visual.icon,
                    if preview.row.is_dir {
                        palette.selection_indicator
                    } else {
                        visual.color
                    },
                    preview.row.name.clone(),
                    preview
                        .row
                        .parent_hint
                        .clone()
                        .filter(|path| !path.is_empty())
                        .unwrap_or_else(|| {
                            if current_dir.is_empty() {
                                zipbox_i18n::tr("根目录").to_string()
                            } else {
                                current_dir.clone()
                            }
                        }),
                )
            },
        );
        let (selected_count, _) = self.selection_summary();
        let body_key = match preview {
            Some(preview) => format!(
                "preview-body-{}-{}-{}",
                preview.generation,
                preview.loading,
                preview.payload.is_some()
            ),
            None => format!("preview-body-empty-{selected_count}"),
        };
        let body: AnyElement = match preview {
            Some(preview) => sidebar_preview_body(preview, palette, cx),
            None if selected_count > 1 => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(16.0))
                .child(
                    Icon::new(AppIcon::PanelRight)
                        .size(px(28.0))
                        .text_color(palette.tertiary),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_medium()
                        .text_color(palette.secondary)
                        .child(zipbox_i18n::tf(
                            "已选择 {} 项",
                            &[&(format_count(selected_count)).to_string()[..]],
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(palette.tertiary)
                        .text_center()
                        .child(zipbox_i18n::tr("侧栏仅支持预览单个文件")),
                )
                .into_any_element(),
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(16.0))
                .child(
                    Icon::new(AppIcon::PanelRight)
                        .size(px(28.0))
                        .text_color(palette.tertiary),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_medium()
                        .text_color(palette.secondary)
                        .child(zipbox_i18n::tr("选择一个文件以查看预览")),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(palette.tertiary)
                        .text_center()
                        .child(zipbox_i18n::tr("支持文本、图片与内部压缩包")),
                )
                .into_any_element(),
        };
        let footer = preview
            .filter(|preview| !preview.row.is_dir)
            .map(|preview| {
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(palette.separator)
                    .text_size(px(10.5))
                    .text_color(palette.tertiary)
                    .child(if preview.row.is_archive {
                        zipbox_i18n::tr("内部压缩包").to_string()
                    } else {
                        format_size(preview.row.size)
                    })
                    .when_some(preview.row.modified, |this, modified| {
                        this.child("·").child(format_date(Some(modified)))
                    })
                    .child(div().flex_1())
                    .child(
                        icon_button(
                            "preview-sidebar-open",
                            AppIcon::SquareArrowOutUpRight,
                            zipbox_i18n::tr("用系统应用打开"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_sidebar_external(cx))),
                    )
            });
        v_flex()
            .id("preview-sidebar")
            .w(px(PREVIEW_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(palette.panel)
            .child(
                h_flex()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .border_b_1()
                    .border_color(palette.separator)
                    .child(
                        Icon::new(header_icon)
                            .size(px(18.0))
                            .text_color(header_color),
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
                                    .child(header_title),
                            )
                            .when(!header_subtitle.is_empty(), |this| {
                                this.child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .text_color(palette.secondary)
                                        .child(header_subtitle),
                                )
                            }),
                    )
                    .child(
                        icon_button(
                            "preview-sidebar-close",
                            AppIcon::X,
                            zipbox_i18n::tr("收起预览侧栏"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_preview_sidebar(cx))),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .p(px(12.0))
                    .child(animate_element(
                        !cx.reduce_motion(),
                        SharedString::from(body_key),
                        Animation::new(MOTION_FADE).with_easing(ease_standard()),
                        div().size_full().child(body),
                        |this, t| this.opacity(t),
                    )),
            )
            .children(footer)
            .into_any_element()
    }

    fn render_archive_grid(
        &self,
        tab: &TabState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let tab_id = tab.id;
        let rows = tab.visible.clone();
        let search_query = tab.search.trim().to_lowercase();
        let selection = tab.selection.clone();
        let selection_active = window.is_window_active() && self.list_focus.is_focused(window);
        let keyboard_focused = selection_active && window.last_input_was_keyboard();
        let focused_path = tab.preview_path.clone().filter(|_| keyboard_focused);
        let marquee_active = tab.marquee.is_some();
        let count = rows.len();
        let thumbnails = Arc::new(
            rows.iter()
                .map(|row| self.thumbnail_for(tab_id, &row.path))
                .collect::<Vec<_>>(),
        );
        let show_view_focus = keyboard_focused && (focused_path.is_none() || count == 0);
        let columns = self.archive_grid_columns(window);
        let tile_width = grid_tile_width(window.viewport_size().width, columns);
        let weak = cx.entity().downgrade();
        div()
            .id("archive-icon-grid")
            .size_full()
            .min_h_0()
            .relative()
            .track_focus(&self.list_focus)
            .key_context("FileList")
            .role(Role::List)
            .aria_label(zipbox_i18n::tr("压缩包图标视图"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.list_focus.focus(window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if !modifiers.control
                    && !modifiers.alt
                    && !modifiers.platform
                    && !modifiers.function
                {
                    let delta = match event.keystroke.key.as_str() {
                        "left" => -1,
                        "right" => 1,
                        _ => 0,
                    };
                    if delta != 0 {
                        this.move_selection(delta, modifiers.shift, window, cx);
                        cx.stop_propagation();
                        window.prevent_default();
                        return;
                    }
                }
                if event.keystroke.key != "f10" || !modifiers.shift {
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
                let row = row.clone();
                let tab_id = tab.id;
                let pos = {
                    let state = tab.scroll.0.borrow();
                    let bounds = state.base_handle.bounds();
                    let layout = MarqueeLayout {
                        viewport: bounds,
                        offset: state.base_handle.offset(),
                        mode: ArchiveViewMode::Icons,
                        columns,
                        row_height: GRID_ROW_HEIGHT,
                    };
                    let center = layout.item_bounds(index).center() + bounds.origin + layout.offset;
                    center.clamp(&bounds.origin, &bounds.bottom_right())
                };
                this.open_row_menu(tab_id, row, pos, window, cx);
                cx.stop_propagation();
                window.prevent_default();
            }))
            .when(count == 0, |this| {
                this.child(self.render_empty_folder(tab_id, cx))
            })
            .when(count > 0, |this| {
                this.child(
                    uniform_list(
                        "archive-icon-rows",
                        count.div_ceil(columns),
                        move |range, _, _| {
                            range
                                .map(|grid_row| {
                                    let start = grid_row * columns;
                                    let end = (start + columns).min(count);
                                    h_flex()
                                        .w_full()
                                        .h(px(GRID_ROW_HEIGHT))
                                        .gap(px(GRID_GAP))
                                        .px(px(GRID_PADDING))
                                        .py(px(GRID_ROW_PADDING))
                                        .children((start..end).map(|index| {
                                            render_archive_tile(
                                                &rows[index],
                                                index,
                                                count,
                                                tab_id,
                                                &selection,
                                                marquee_active,
                                                tile_width,
                                                palette,
                                                &search_query,
                                                selection_active,
                                                focused_path.as_ref() == Some(&rows[index].path),
                                                thumbnails[index].clone(),
                                                weak.clone(),
                                            )
                                        }))
                                        .into_any_element()
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .h_full()
                    .track_scroll(&tab.scroll),
                )
                .child(self.render_archive_marquee(
                    tab,
                    ArchiveViewMode::Icons,
                    columns,
                    None,
                    cx,
                ))
            })
            .when(show_view_focus, |this| {
                this.child(archive_focus_outline(palette.selection_indicator, 0.0))
            })
    }

    pub(super) fn render_archive_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let bar = h_flex()
            .h(px(30.0))
            .flex_shrink_0()
            .items_center()
            .gap(px(12.0))
            .px(px(WORKSPACE_GUTTER))
            .border_t_1()
            .border_color(palette.separator)
            .bg(palette.background)
            .text_size(px(TEXT_CAPTION))
            .text_color(palette.secondary);
        if self.quicklook.is_none()
            && let Some(job) = self.primary_job()
        {
            let others = self.jobs.len().saturating_sub(1);
            return bar
                .child(self.render_job_status(job, cx))
                .when(others > 0, |bar| {
                    bar.child(div().flex_shrink_0().text_color(palette.secondary).child(
                        zipbox_i18n::tf("另有 {} 个任务", &[&(others).to_string()[..]]),
                    ))
                })
                .child(
                    kit_button("jobs-toggle")
                        .ghost()
                        .small()
                        .label(if self.job_panel_open {
                            zipbox_i18n::tr("收起任务")
                        } else {
                            zipbox_i18n::tr("任务列表")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.job_panel_open = !this.job_panel_open;
                            cx.notify();
                        })),
                );
        }
        let Some(tab) = self.active_tab() else {
            return bar;
        };
        let tab_id = tab.id;
        let (selected, selected_size) = self.selection_summary();
        let filter_summary = match (tab.files_only, tab.encrypted_only) {
            (true, true) => zipbox_i18n::tr("筛选：仅文件、仅加密"),
            (true, false) => zipbox_i18n::tr("筛选：仅文件"),
            (false, true) => zipbox_i18n::tr("筛选：仅加密"),
            (false, false) => "",
        };
        let archive = tab.archive();
        let details = zipbox_i18n::tf(
            "{} · {} 文件，{} 文件夹 · 原始 {}，压缩包 {} · 压缩率 {}",
            &[
                &(archive.format.label()).to_string()[..],
                &(format_count(archive.file_count())).to_string()[..],
                &(format_count(archive.dir_count())).to_string()[..],
                &(format_size(archive.total_size)).to_string()[..],
                &(format_size(archive.physical_size)).to_string()[..],
                &(format_ratio(archive.total_size, archive.physical_size)).to_string()[..],
            ],
        );
        bar.child(
            div()
                .id("archive-selection-status")
                .role(Role::Status)
                .flex_shrink_0()
                .font_features(tabular_numbers())
                .when(selected > 0, |this| {
                    this.font_medium().text_color(palette.text)
                })
                .child(if selected > 0 {
                    zipbox_i18n::tf(
                        "已选 {} 项 · {}",
                        &[
                            &(format_count(selected)).to_string()[..],
                            &(format_size(selected_size)).to_string()[..],
                        ],
                    )
                } else {
                    zipbox_i18n::tf(
                        "{} 项",
                        &[&(format_count(tab.visible.len())).to_string()[..]],
                    )
                }),
        )
        .when(!filter_summary.is_empty(), |this| {
            this.child(
                h_flex()
                    .id("archive-filter-status")
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(4.0))
                    .child(Icon::new(AppIcon::Funnel).size(px(12.0)))
                    .child(filter_summary),
            )
        })
        .child(div().min_w_0().flex_1())
        .when(archive.encrypted, |this| {
            this.child(div().flex_shrink_0().child(zipbox_i18n::tr("已加密")))
        })
        .when(archive.is_split, |this| {
            this.child(div().flex_shrink_0().child(zipbox_i18n::tr("分卷")))
        })
        .when(!archive.warnings.is_empty(), |this| {
            let warnings = archive.warnings.join("\n");
            this.child(
                h_flex()
                    .id("archive-warnings")
                    .gap(px(4.0))
                    .flex_shrink_0()
                    .items_center()
                    .tooltip(move |window, cx| Tooltip::new(warnings.clone()).build(window, cx))
                    .child(
                        Icon::new(AppIcon::TriangleAlert)
                            .size(px(12.0))
                            .text_color(palette.warning),
                    )
                    .child(zipbox_i18n::tr("有警告")),
            )
        })
        .child(
            div()
                .id("archive-details")
                .min_w_0()
                .truncate()
                .font_features(tabular_numbers())
                .tooltip({
                    let details = details.clone();
                    move |window, cx| Tooltip::new(details.clone()).build(window, cx)
                })
                .child(details),
        )
        .child(
            icon_button("archive-info", AppIcon::Info, zipbox_i18n::tr("压缩包信息")).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.open_archive_properties(tab_id, window, cx);
                }),
            ),
        )
        .child(
            icon_button(
                "archive-reveal",
                AppIcon::SquareArrowOutUpRight,
                zipbox_i18n::tr("在文件管理器中显示"),
            )
            .on_click(cx.listener(|this, _, _, _| {
                if let Some(tab) = this.active_tab() {
                    reveal_in_file_manager(&tab.stack[0].archive.display_path);
                }
            })),
        )
        .when(
            !self.finished_jobs.is_empty() || self.job_panel_open,
            |bar| {
                bar.child(
                    kit_button("jobs-history-toggle")
                        .ghost()
                        .small()
                        .label(if self.job_panel_open {
                            zipbox_i18n::tr("收起任务")
                        } else {
                            zipbox_i18n::tr("任务记录")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.job_panel_open = !this.job_panel_open;
                            cx.notify();
                        })),
                )
            },
        )
    }
}

fn archive_tile_glyph(visual: FileVisual, is_dir: bool, palette: Palette) -> impl IntoElement {
    div()
        .relative()
        .w(px(56.0))
        .h(px(56.0))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let at = |x, y| bounds.origin + point(px(x), px(y));
                    if is_dir {
                        let mut folder = PathBuilder::fill();
                        folder.move_to(at(7.0, 15.0));
                        folder.line_to(at(20.0, 15.0));
                        folder.curve_to(at(25.0, 18.0), at(23.0, 15.0));
                        folder.line_to(at(28.0, 21.0));
                        folder.line_to(at(50.0, 21.0));
                        folder.curve_to(at(55.0, 26.0), at(55.0, 21.0));
                        folder.line_to(at(55.0, 49.0));
                        folder.line_to(at(1.0, 49.0));
                        folder.line_to(at(1.0, 21.0));
                        folder.curve_to(at(7.0, 15.0), at(1.0, 15.0));
                        folder.close();
                        if let Ok(path) = folder.build() {
                            window.paint_path(
                                path,
                                palette.info.blend(palette.control.opacity(0.60)),
                            );
                        }
                        window.paint_quad(
                            fill(
                                Bounds::new(at(1.0, 24.0), size(px(54.0), px(30.0))),
                                palette.info.blend(palette.control_foreground.opacity(0.20)),
                            )
                            .corner_radii(px(5.0)),
                        );
                    } else {
                        let mut page = PathBuilder::fill();
                        page.move_to(at(13.0, 5.0));
                        page.line_to(at(34.0, 5.0));
                        page.line_to(at(47.0, 18.0));
                        page.line_to(at(47.0, 49.0));
                        page.curve_to(at(42.0, 54.0), at(47.0, 54.0));
                        page.line_to(at(13.0, 54.0));
                        page.curve_to(at(8.0, 49.0), at(8.0, 54.0));
                        page.line_to(at(8.0, 10.0));
                        page.curve_to(at(13.0, 5.0), at(8.0, 5.0));
                        page.close();
                        let mut edge = PathBuilder::stroke(px(1.0));
                        edge.add_polygon(
                            &[
                                at(13.0, 5.0),
                                at(34.0, 5.0),
                                at(47.0, 18.0),
                                at(47.0, 49.0),
                                at(42.0, 54.0),
                                at(13.0, 54.0),
                                at(8.0, 49.0),
                                at(8.0, 10.0),
                            ],
                            true,
                        );
                        if let Ok(path) = page.build() {
                            window.paint_path(path, palette.popover.blend(palette.hover));
                        }
                        if let Ok(path) = edge.build() {
                            window.paint_path(path, palette.border);
                        }
                        let mut fold = PathBuilder::fill();
                        fold.add_polygon(&[at(34.0, 5.0), at(47.0, 18.0), at(34.0, 18.0)], true);
                        if let Ok(path) = fold.build() {
                            window.paint_path(path, palette.text.opacity(0.18));
                        }
                    }
                },
            )
            .size_full(),
        )
        .when(!is_dir, |this| {
            let mark = match visual.icon {
                AppIcon::FileArchive => AppIcon::Archive,
                AppIcon::FileImage => AppIcon::Image,
                AppIcon::FileVideoCamera => AppIcon::Video,
                AppIcon::FileMusic => AppIcon::Music,
                AppIcon::FileCode => AppIcon::Code,
                AppIcon::FileBraces => AppIcon::Braces,
                AppIcon::FileSpreadsheet => AppIcon::Table,
                AppIcon::FileBox => AppIcon::Package,
                _ => AppIcon::TextAlignStart,
            };
            this.child(
                div().absolute().left(px(18.0)).top(px(24.0)).child(
                    Icon::new(mark)
                        .size(px(20.0))
                        .text_color(visual.color.blend(palette.text.opacity(0.28))),
                ),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_archive_tile(
    row: &RowData,
    index: usize,
    count: usize,
    tab_id: u64,
    selection: &BTreeSet<String>,
    marquee_active: bool,
    tile_width: Pixels,
    palette: Palette,
    search_query: &str,
    selection_active: bool,
    focused: bool,
    thumbnail: Option<PathBuf>,
    weak: WeakEntity<ZipBoxApp>,
) -> AnyElement {
    let selected = selection.contains(&row.path);
    let on_accent = selected && selection_active;
    let (label_fill, label_text) = palette.table_selection(selection_active);
    let (name, parent) = archive_search_labels(row, search_query, palette, on_accent);
    let visual = file_visual_for(&row.path, row.is_dir, palette.accent, palette.dark);
    let drag_paths = if selected && !marquee_active {
        selection.iter().cloned().collect::<Vec<_>>()
    } else {
        vec![row.path.clone()]
    };
    let label = if drag_paths.len() == 1 {
        row.name.clone()
    } else {
        zipbox_i18n::tf("{} 个项目", &[&(drag_paths.len()).to_string()[..]])
    };
    let payload = ArchiveDragPayload {
        tab_id,
        paths: drag_paths,
        label,
    };
    let click = weak.clone();
    let right = weak.clone();
    let hover = weak.clone();
    let mouse_move = weak.clone();
    let drag_stage = weak.clone();
    let row_click = row.clone();
    let row_right = row.clone();
    let row_hover = row.clone();
    let path = row.path.clone();
    let is_dir = row.is_dir;
    v_flex()
        .id(ElementId::Name(SharedString::from(format!(
            "archive-tile-{tab_id}-{}",
            row.path
        ))))
        .role(Role::ListItem)
        .aria_selected(selected)
        .aria_label(format!(
            "{}{}{}，{}",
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
            format_size(row.size)
        ))
        .aria_position_in_set(index + 1)
        .aria_size_of_set(count)
        .h_full()
        .w(tile_width)
        .flex_shrink_0()
        .min_w_0()
        .group("archive-tile")
        .items_center()
        .gap(px(2.0))
        .px(px(4.0))
        .cursor_pointer()
        .on_click(move |event, window, cx| {
            let _ = click.update(cx, |this, cx| {
                this.on_row_click(
                    tab_id,
                    row_click.clone(),
                    event.modifiers(),
                    event.click_count(),
                    window,
                    cx,
                );
            });
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let _ = right.update(cx, |this, cx| {
                this.open_row_menu(tab_id, row_right.clone(), event.position, window, cx)
            });
        })
        .on_hover(move |hovered, window, cx| {
            let _ = hover.update(cx, |this, cx| {
                this.on_row_hover(tab_id, row_hover.clone(), *hovered, window, cx)
            });
        })
        .on_mouse_move(move |event, _window, cx| {
            let path = path.clone();
            let _ = mouse_move.update(cx, |this, cx| {
                this.on_row_mouse_move(event.position, &path, cx);
            });
        })
        .on_drag(payload, move |payload, _, _, cx| {
            let _ = drag_stage.update(cx, |this, cx| {
                this.begin_staging_drag(payload, cx);
            });
            cx.new(|_| DragGhost {
                label: payload.label.clone(),
                count: payload.count(),
                is_dir,
            })
        })
        .external_drag_payload(move |payload: &ArchiveDragPayload, _, cx| {
            weak.update(cx, |this, _| this.external_payload_for_drag(payload))
                .ok()
                .flatten()
        })
        .child(
            div()
                .relative()
                .w(px(GRID_GLYPH_WELL))
                .max_w_full()
                .h(px(66.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_INNER))
                .when(selected, |this| this.bg(palette.table_selection_inactive))
                .when(!selected, |this| {
                    this.group_hover("archive-tile", move |style| style.bg(palette.hover))
                })
                .child(if let Some(thumbnail) = thumbnail {
                    div()
                        .w(px(56.0))
                        .h(px(56.0))
                        .overflow_hidden()
                        .rounded(px(RADIUS_INNER))
                        .child(img(thumbnail).object_fit(ObjectFit::Contain).size_full())
                        .into_any_element()
                } else {
                    archive_tile_glyph(visual, row.is_dir, palette).into_any_element()
                })
                .when(row.encrypted, |this| {
                    this.child(
                        div()
                            .absolute()
                            .bottom(px(5.0))
                            .right(px(3.0))
                            .p(px(2.0))
                            .rounded(px(4.0))
                            .bg(palette.panel)
                            .child(
                                Icon::new(AppIcon::Lock)
                                    .size(px(12.0))
                                    .text_color(palette.warning_text),
                            ),
                    )
                })
                .when(focused, |this| {
                    this.child(archive_focus_outline(
                        palette.selection_indicator,
                        RADIUS_INNER,
                    ))
                }),
        )
        .child(
            div()
                .max_w_full()
                .truncate()
                .px(px(5.0))
                .py(px(1.0))
                .rounded_full()
                .text_center()
                .text_size(px(TEXT_CAPTION))
                .line_height(px(16.0))
                .when(selected, |this| this.bg(label_fill).text_color(label_text))
                .child(name),
        )
        .when_some(parent, |this, parent| {
            let parent = if on_accent {
                // The parent path is outside the blue filename label.
                archive_search_labels(row, search_query, palette, false)
                    .1
                    .unwrap_or(parent)
            } else {
                parent
            };
            this.child(
                div()
                    .w_full()
                    .truncate()
                    .text_center()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(palette.secondary)
                    .child(parent),
            )
        })
        .into_any_element()
}

fn sidebar_preview_body(preview: &SidebarPreview, palette: Palette, cx: &App) -> AnyElement {
    if preview.password_needed {
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(8.0))
            .child(
                Icon::new(AppIcon::Lock)
                    .size(px(26.0))
                    .text_color(palette.warning_text),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .font_medium()
                    .child(zipbox_i18n::tr("此文件已加密")),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(palette.secondary)
                    .text_center()
                    .child(zipbox_i18n::tr("双击列表中的文件以输入密码")),
            )
            .into_any_element();
    }
    if let Some(error) = &preview.error {
        return error_state(error.clone(), palette).into_any_element();
    }
    if preview.row.is_dir {
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(
                Icon::new(AppIcon::FolderOpen)
                    .size(px(34.0))
                    .text_color(palette.selection_indicator),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .font_medium()
                    .child(zipbox_i18n::tr("文件夹")),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.tertiary)
                    .child(zipbox_i18n::tr("双击进入文件夹")),
            )
            .into_any_element();
    }
    match &preview.payload {
        Some(PreviewPayload::Image { path }) => div()
            .size_full()
            .rounded(px(10.0))
            .bg(palette.hover)
            .overflow_hidden()
            .child(img(path.clone()).object_fit(ObjectFit::Contain).size_full())
            .into_any_element(),
        Some(PreviewPayload::Info(info)) => preview_info_view(info, palette, false),
        Some(PreviewPayload::Text { content, .. }) => div()
            .id("sidebar-preview-text")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.5))
                    .line_height(px(17.0))
                    .text_color(palette.text)
                    .child(content.clone()),
            )
            .into_any_element(),
        Some(PreviewPayload::Markdown { content, .. }) => div()
            .id("sidebar-preview-markdown")
            .size_full()
            .overflow_y_scroll()
            .child(
                TextView::markdown(
                    ElementId::Name(SharedString::from("sidebar-preview-markdown-content")),
                    content.clone(),
                )
                .selectable(true)
                .text_size(px(12.0)),
            )
            .into_any_element(),
        Some(PreviewPayload::Binary { hex, .. }) => div()
            .id("sidebar-preview-binary")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(palette.secondary)
                    .child(hex.clone()),
            )
            .into_any_element(),
        Some(PreviewPayload::Archive { format, size }) => v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(
                Icon::new(AppIcon::FileArchive)
                    .size(px(40.0))
                    .text_color(palette.secondary),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .font_medium()
                    .child(zipbox_i18n::tr("内部压缩包")),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.tertiary)
                    .child(format!("{} · {}", format.label(), format_size(*size))),
            )
            .into_any_element(),
        Some(PreviewPayload::Unsupported { reason }) => {
            error_state(reason.clone(), palette).into_any_element()
        }
        None if preview.loading => v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(Spinner::new().color(palette.accent))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(palette.secondary)
                    .child(zipbox_i18n::tr("正在载入…")),
            )
            .into_any_element(),
        None => v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.secondary)
                    .child(zipbox_i18n::tr("无法预览此文件")),
            )
            .into_any_element(),
    }
}
