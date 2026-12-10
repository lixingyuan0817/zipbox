use super::*;
use std::collections::BTreeSet;

const GRID_ROW_HEIGHT: f32 = 100.0;
const GRID_MIN_WIDTH: f32 = 120.0;
const GRID_GAP: f32 = 8.0;
const GRID_PADDING: f32 = WORKSPACE_GUTTER;
const GRID_ROW_PADDING: f32 = 4.0;
const MARQUEE_THRESHOLD: f64 = 3.0;
const MARQUEE_SCROLL_EDGE: f32 = 24.0;

fn grid_tile_width(width: Pixels, columns: usize) -> Pixels {
    (width - px(2.0 * GRID_PADDING + GRID_GAP * (columns - 1) as f32)) / columns as f32
}

#[derive(Clone, Copy)]
struct MarqueeLayout {
    viewport: Bounds<Pixels>,
    offset: Point<Pixels>,
    mode: ArchiveViewMode,
    columns: usize,
}

impl MarqueeLayout {
    fn row_height(self) -> f32 {
        match self.mode {
            ArchiveViewMode::List => ROW_HEIGHT,
            ArchiveViewMode::Icons => GRID_ROW_HEIGHT,
        }
    }

    fn content_point(self, position: Point<Pixels>) -> Point<Pixels> {
        position.clamp(&self.viewport.origin, &self.viewport.bottom_right())
            - self.viewport.origin
            - self.offset
    }

    fn item_bounds(self, index: usize) -> Bounds<Pixels> {
        let row_top = px((index / self.columns) as f32 * self.row_height());
        match self.mode {
            ArchiveViewMode::List => Bounds::new(
                point(px(LIST_ROW_PADDING), row_top + px(LIST_ROW_MARGIN)),
                size(
                    self.viewport.size.width - px(2.0 * LIST_ROW_PADDING),
                    px(ROW_HEIGHT - 2.0 * LIST_ROW_MARGIN),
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
        let row = (f32::from(position.y) / self.row_height()).floor() as usize;
        let start = row.saturating_mul(self.columns).min(count);
        let end = start.saturating_add(self.columns).min(count);
        (start..end).find(|&index| self.item_bounds(index).contains(&position))
    }

    fn intersecting_items(
        self,
        rectangle: Bounds<Pixels>,
        count: usize,
    ) -> impl Iterator<Item = usize> {
        let height = self.row_height();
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

    pub(super) fn render_archive_view_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self
            .archive_window
            .as_ref()
            .map_or(ArchiveViewMode::List, |state| state.view_mode);
        let palette = self.palette;
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.0))
            .child(
                h_flex()
                    .items_center()
                    .p(px(2.0))
                    .rounded(px(RADIUS_INNER))
                    .bg(palette.hover)
                    .child(
                        icon_button("archive-view-list", AppIcon::List, "列表视图")
                            .size(px(26.0))
                            .selected(mode == ArchiveViewMode::List)
                            .toggled(mode == ArchiveViewMode::List)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_archive_view_mode(ArchiveViewMode::List, window, cx)
                            })),
                    )
                    .child(
                        icon_button("archive-view-icons", AppIcon::LayoutGrid, "图标视图")
                            .size(px(26.0))
                            .selected(mode == ArchiveViewMode::Icons)
                            .toggled(mode == ArchiveViewMode::Icons)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_archive_view_mode(ArchiveViewMode::Icons, window, cx)
                            })),
                    ),
            )
            .child(
                icon_button("archive-sort", AppIcon::ArrowUpDown, "排序方式")
                    .aria_expanded(
                        self.menu
                            .as_ref()
                            .is_some_and(|menu| menu.kind == MenuKind::Sort),
                    )
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.open_archive_sort_menu(event.position(), window, cx)
                    })),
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
                        .child(self.render_archive_list(tab, compact, cx))
                        .into_any_element(),
                    ArchiveViewMode::Icons => {
                        self.render_archive_grid(tab, window, cx).into_any_element()
                    }
                }
            } else {
                let opening = self.job.is_some() || self.modal.is_some();
                let message = state
                    .open_error
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "请重试或选择其他压缩包。".to_owned());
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
                                    "正在打开压缩包"
                                } else {
                                    "无法打开压缩包"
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
                                        Button::new("archive-retry-open")
                                            .outline()
                                            .label("重试")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.retry_open_archive(window, cx)
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("archive-choose-other")
                                        .primary()
                                        .label("打开其他文件…")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.choose_archive(window, cx)
                                        })),
                                ),
                        )
                    })
                    .into_any_element()
            };
        v_flex()
            .size_full()
            .min_h_0()
            .when_some(toolbar, |this, toolbar| this.child(toolbar))
            .child(
                div()
                    .id("archive-workspace-content")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .bg(palette.panel)
                    .child(content),
            )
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
        let marquee_active = tab.marquee.is_some();
        let count = rows.len();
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
            .aria_label("压缩包图标视图")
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
                    let x = bounds.left()
                        + bounds.size.width * ((index % columns) as f32 + 0.5) / columns as f32;
                    let y = bounds.top()
                        + state.base_handle.offset().y
                        + px((index / columns) as f32 * GRID_ROW_HEIGHT + GRID_ROW_HEIGHT / 2.0);
                    point(x, y.clamp(bounds.top(), bounds.bottom()))
                };
                this.open_row_menu(tab_id, row, pos, window, cx);
                cx.stop_propagation();
                window.prevent_default();
            }))
            .when(count == 0, |this| {
                this.child(self.render_empty_folder(tab_id, !tab.search.trim().is_empty(), cx))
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
    }

    pub(super) fn render_archive_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let bar = h_flex()
            .h(px(32.0))
            .flex_shrink_0()
            .items_center()
            .gap(px(12.0))
            .px(px(WORKSPACE_GUTTER))
            .border_t_1()
            .border_color(palette.separator)
            .bg(palette.toolbar)
            .text_size(px(12.0))
            .text_color(palette.secondary);
        if self.quicklook.is_none()
            && let Some(job) = &self.job
        {
            return bar.child(self.render_job_status(job, cx));
        }
        let Some(tab) = self.active_tab() else {
            return bar;
        };
        let (selected, selected_size) = self.selection_summary();
        let archive = tab.archive();
        let details = format!(
            "{} · {} 文件，{} 文件夹 · 原始 {}，压缩包 {} · 压缩率 {}",
            archive.format.label(),
            format_count(archive.file_count()),
            format_count(archive.dir_count()),
            format_size(archive.total_size),
            format_size(archive.physical_size),
            format_ratio(archive.total_size, archive.physical_size),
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
                    format!(
                        "已选 {} 项 · {}",
                        format_count(selected),
                        format_size(selected_size)
                    )
                } else {
                    format!("{} 项", format_count(tab.visible.len()))
                }),
        )
        .child(div().min_w_0().flex_1())
        .when(archive.encrypted, |this| {
            this.child(div().flex_shrink_0().child("已加密"))
        })
        .when(archive.is_split, |this| {
            this.child(div().flex_shrink_0().child("分卷"))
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
                    .child("有警告"),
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
            icon_button(
                "archive-reveal",
                AppIcon::SquareArrowOutUpRight,
                "在文件管理器中显示",
            )
            .on_click(cx.listener(|this, _, _, _| {
                if let Some(tab) = this.active_tab() {
                    reveal_in_file_manager(&tab.stack[0].archive.display_path);
                }
            })),
        )
    }
}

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
    weak: WeakEntity<ZipBoxApp>,
) -> AnyElement {
    let (name, parent) = archive_search_labels(row, search_query, palette);
    let selected = selection.contains(&row.path);
    let visual = file_visual_for(&row.path, row.is_dir, palette.accent, palette.dark);
    let drag_paths = if selected && !marquee_active {
        selection.iter().cloned().collect::<Vec<_>>()
    } else {
        vec![row.path.clone()]
    };
    let label = if drag_paths.len() == 1 {
        row.name.clone()
    } else {
        format!("{} 个项目", drag_paths.len())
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
            if row.is_dir { "，文件夹" } else { "" },
            if row.encrypted { "，已加密" } else { "" },
            format_size(row.size)
        ))
        .aria_position_in_set(index + 1)
        .aria_size_of_set(count)
        .h_full()
        .w(tile_width)
        .flex_shrink_0()
        .min_w_0()
        .relative()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .p(px(8.0))
        .rounded(px(RADIUS_INNER))
        .border_1()
        .border_color(if selected {
            palette.selection_indicator.opacity(0.55)
        } else {
            transparent_black()
        })
        .bg(if selected {
            palette.selected
        } else {
            transparent_black()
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
                palette.accent_soft_strong
            })
        })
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
        .when(row.encrypted, |this| {
            this.child(
                div().absolute().top(px(8.0)).right(px(8.0)).child(
                    Icon::new(AppIcon::Lock)
                        .size(px(12.0))
                        .text_color(palette.warning_text),
                ),
            )
        })
        .child(
            Icon::new(visual.icon)
                .size(px(38.0))
                .text_color(visual.color),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .text_center()
                .text_size(px(12.0))
                .when(row.is_dir, |this| this.font_medium())
                .child(name),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .text_center()
                .text_size(px(11.0))
                .text_color(palette.tertiary)
                .child(parent.unwrap_or_else(|| {
                    StyledText::new(if row.is_dir {
                        "文件夹".to_string()
                    } else {
                        format_size(row.size)
                    })
                })),
        )
        .into_any_element()
}
