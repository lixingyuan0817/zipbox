use std::time::Duration;

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{Spring, spring};
use gpui_kit::component::{
    Icon, StyledExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zipbox_engine::{CreateFormat, ProgressUpdate};

use super::components::{icon_button, kit_button};
use crate::platform;
use crate::staging::{
    self, HintKind, IslandPresentation, PANEL_HEIGHT, PANEL_WIDTH, StagingItem, StagingJob,
    StagingStore,
};
use crate::theme::{Palette, TEXT_CAPTION};
use crate::util::{color, format_size};

const SURFACE_RADIUS: f32 = 24.0;
const HEADER_HEIGHT: f32 = 40.0;
const FOOTER_HEIGHT: f32 = 42.0;
const ROW_HEIGHT: f32 = 32.0;
const VISIBLE_ROWS: usize = 5;

const FEED_BLACK: u32 = 0x0B0B0C;
const MENU_BLACK: u32 = 0x171719;
const CAT_CREAM: u32 = 0xF6D8A8;

const CAT_IDLE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><path d="M7 12 6 3l10 6z" fill="#F6D8A8"/><path d="M33 12l1-9-10 6z" fill="#F6D8A8"/><rect x="6" y="8" width="28" height="27" rx="13" fill="#F6D8A8"/><path d="M2 22h5M2 26h5M38 22h-5M38 26h-5" stroke="#F6D8A8" stroke-opacity=".5" stroke-width="1.2" stroke-linecap="round"/><circle cx="11.5" cy="26" r="1.6" fill="#F2A6A6" fill-opacity=".6"/><circle cx="28.5" cy="26" r="1.6" fill="#F2A6A6" fill-opacity=".6"/><circle cx="15.5" cy="20.5" r="3.6" fill="#141416"/><circle cx="24.5" cy="20.5" r="3.6" fill="#141416"/><path d="M20 24.5l-1.5 1.5h3z" fill="#F2A6A6"/><path d="M18 28.5c1 1 3 1 4 0" stroke="#141416" stroke-width="1.4" stroke-linecap="round" fill="none"/></svg>"##;

const CAT_HAPPY_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><path d="M7 12 6 3l10 6z" fill="#F6D8A8"/><path d="M33 12l1-9-10 6z" fill="#F6D8A8"/><rect x="6" y="8" width="28" height="27" rx="13" fill="#F6D8A8"/><path d="M2 22h5M2 26h5M38 22h-5M38 26h-5" stroke="#F6D8A8" stroke-opacity=".5" stroke-width="1.2" stroke-linecap="round"/><circle cx="11.5" cy="26" r="1.6" fill="#F2A6A6" fill-opacity=".6"/><circle cx="28.5" cy="26" r="1.6" fill="#F2A6A6" fill-opacity=".6"/><circle cx="15.5" cy="20.5" r="3.6" fill="#141416"/><circle cx="24.5" cy="20.5" r="3.6" fill="#141416"/><path d="M20 24.5l-1.5 1.5h3z" fill="#F2A6A6"/><ellipse cx="20" cy="29" rx="2.6" ry="3" fill="#141416"/><ellipse cx="20" cy="30.5" rx="1.4" ry="1.1" fill="#F2A6A6"/></svg>"##;

fn white(alpha: f32) -> Hsla {
    color(0xFFFFFF, alpha)
}

fn amber(alpha: f32) -> Hsla {
    color(0xF6C177, alpha)
}

fn danger(alpha: f32) -> Hsla {
    color(0xFF6B6B, alpha)
}

fn green(alpha: f32) -> Hsla {
    color(0x30D158, alpha)
}

fn island_button(id: impl Into<ElementId>, cx: &App) -> Button {
    kit_button(id).compact().rounded_full().custom(
        ButtonCustomVariant::new(cx)
            .foreground(white(0.80))
            .hover_foreground(white(0.96))
            .hover(white(0.10))
            .active(white(0.16)),
    )
}

fn island_icon_button(
    id: &'static str,
    icon: AppIcon,
    tip: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let tip = tip.into();
    island_button(id, cx)
        .size(px(28.0))
        .icon(Icon::new(icon).size(px(16.0)))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

fn island_text_button(id: &'static str, label: impl Into<SharedString>, cx: &App) -> Button {
    island_button(id, cx).label(label)
}

pub(crate) struct IslandView {
    _subscription: Subscription,
    _appearance_subscription: Subscription,
    _blink_task: Task<()>,
    drop_over: bool,
    blink: bool,
}

impl IslandView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = staging::store(cx);
        let subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let appearance = cx.entity().downgrade();
        let appearance_subscription = window.observe_window_appearance(move |_, cx| {
            let _ = appearance.update(cx, |_, cx| cx.notify());
        });
        let blink_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(4600))
                    .await;
                let visible = this
                    .update(cx, |this, cx| {
                        let store = staging::store(cx);
                        if store.read(cx).presentation == IslandPresentation::Hidden {
                            return false;
                        }
                        this.blink = true;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if visible {
                    cx.background_executor()
                        .timer(Duration::from_millis(130))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.blink = false;
                        cx.notify();
                    });
                }
            }
        });
        Self {
            _subscription: subscription,
            _appearance_subscription: appearance_subscription,
            _blink_task: blink_task,
            drop_over: false,
            blink: false,
        }
    }

    fn set_drop_over(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.drop_over != over {
            self.drop_over = over;
            cx.notify();
        }
    }

    fn request_close(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| store.request_clear(cx));
        staging::sync_island(cx, false);
        staging::quit_if_alone(cx);
    }

    fn confirm_close(&mut self, cx: &mut Context<Self>) {
        staging::close_island(cx);
    }

    fn cancel_clear(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| store.cancel_clear(cx));
    }

    fn remove_item(&mut self, id: u64, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        if store.read(cx).job.is_some() {
            return;
        }
        store.update(cx, |store, cx| store.remove_item(id, cx));
    }

    fn cancel_job(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| store.cancel_job(cx));
    }

    fn start_compression(
        &mut self,
        format: CreateFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            store.compress_menu = false;
            cx.notify();
        });
        let (parent, name) = staging::suggested_destination(cx);
        let suggested = format!("{name}.{}", format.extension());
        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let _ = this.update(cx, |_this, cx| {
                    let store = staging::store(cx);
                    store.update(cx, |store, cx| store.start_compression(format, path, cx));
                    staging::sync_island(cx, false);
                });
            }
        })
        .detach();
    }

    fn reveal_result(&mut self, path: &std::path::Path) {
        platform::reveal_in_file_manager(path);
    }

    fn open_result(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        crate::open_archive_window(vec![path], cx);
    }

    fn open_app(&mut self, cx: &mut Context<Self>) {
        crate::open_configuration_window(cx);
    }

    fn cat_face(
        &self,
        scale: f32,
        excited: bool,
        chomp: bool,
        blink: bool,
        eye_x: f32,
        eye_y: f32,
    ) -> AnyElement {
        let svg = if excited && !chomp {
            CAT_HAPPY_SVG
        } else {
            CAT_IDLE_SVG
        };
        let size = 40.0 * scale;
        let pupil = 3.0 * scale;
        let offset_x = eye_x * 1.6 * scale;
        let offset_y = eye_y * 1.4 * scale;
        let closed = chomp || blink;
        let eye = move |center_x: f32| {
            if closed {
                div()
                    .absolute()
                    .left(px((center_x - 1.5) * scale + offset_x * 0.4))
                    .top(px(20.5 * scale - 0.6 * scale))
                    .w(px(3.0 * scale))
                    .h(px(1.1 * scale))
                    .rounded_full()
                    .bg(color(CAT_CREAM, 1.0))
                    .into_any_element()
            } else {
                div()
                    .absolute()
                    .left(px((center_x - 1.5) * scale + offset_x))
                    .top(px((20.5 - 1.5) * scale + offset_y))
                    .size(px(pupil))
                    .rounded_full()
                    .bg(color(CAT_CREAM, 1.0))
                    .into_any_element()
            }
        };
        div()
            .relative()
            .w(px(size))
            .h(px(size))
            .flex_shrink_0()
            .child(Icon::default().data(svg).size(px(size)))
            .child(eye(15.5))
            .child(eye(24.5))
            .into_any_element()
    }

    fn render_feeding(
        &self,
        store: &Entity<StagingStore>,
        eye_x: f32,
        eye_y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (excited, chomp, hint) = {
            let state = store.read(cx);
            (
                self.drop_over || state.feed_hover,
                state.feed_chomp,
                state.hint,
            )
        };
        let hover = spring(
            "feed-hover",
            if excited && !chomp { 1.0 } else { 0.0 },
            Spring::new(Duration::from_millis(170))
                .with_damping(0.88)
                .with_epsilon(0.002),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let bite = spring(
            "feed-bite",
            if chomp { 1.0 } else { 0.0 },
            Spring::new(Duration::from_millis(120))
                .with_damping(0.7)
                .with_epsilon(0.002),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let width = 172.0 + 22.0 * hover - 8.0 * bite;
        let height = 46.0 + 8.0 * hover - 6.0 * bite;
        let cat_size = 34.0 + 5.0 * hover;
        let title = if chomp {
            "好吃！"
        } else if excited {
            "松手投喂"
        } else {
            "喂我"
        };
        let subtitle = if chomp {
            "正在打开暂存区…".to_string()
        } else if excited {
            match hint {
                Some(HintKind::Internal { count }) => format!("{count} 个项目"),
                _ => "把文件放下".to_string(),
            }
        } else {
            "拖动文件到我这里".to_string()
        };

        h_flex()
            .id("island-feed")
            .w(px(width))
            .h(px(height))
            .rounded(px(height / 2.0))
            .bg(color(FEED_BLACK, 1.0))
            .border_1()
            .border_color(if excited { amber(0.60) } else { white(0.10) })
            .shadow_lg()
            .px(px(12.0))
            .gap(px(9.0))
            .items_center()
            .child(self.cat_face(cat_size / 40.0, excited, chomp, self.blink, eye_x, eye_y))
            .child(
                v_flex()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .font_medium()
                            .text_color(white(0.96))
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(white(0.55))
                            .child(subtitle),
                    ),
            )
            .into_any_element()
    }

    fn render_item_row(&self, item: &StagingItem, busy: bool, cx: &Context<Self>) -> AnyElement {
        let id = item.id;
        let name = item.name.clone();
        let meta = if item.missing {
            "已失效".to_string()
        } else if item.is_dir {
            "文件夹".to_string()
        } else {
            format_size(item.size)
        };
        let icon = if item.is_dir {
            AppIcon::FolderOpen
        } else {
            AppIcon::FileBox
        };
        let remove = island_button(
            ElementId::Name(SharedString::from(format!("island-remove-{id}"))),
            cx,
        )
        .size(px(22.0))
        .icon(Icon::new(AppIcon::X).size(px(12.0)))
        .accessibility_label(format!("从暂存区移除 {name}"))
        .on_click(cx.listener(move |this, _, _, cx| this.remove_item(id, cx)));
        h_flex()
            .id(ElementId::Name(SharedString::from(format!(
                "island-item-{id}"
            ))))
            .h(px(ROW_HEIGHT))
            .w_full()
            .px(px(8.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(8.0))
            .hover(|this| this.bg(white(0.06)))
            .child(Icon::new(icon).size(px(14.0)).text_color(if item.is_dir {
                amber(0.9)
            } else {
                white(0.55)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(if item.missing {
                        danger(0.95)
                    } else {
                        white(0.90)
                    })
                    .child(name),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(if item.missing {
                        danger(0.95)
                    } else {
                        white(0.42)
                    })
                    .child(meta),
            )
            .when(!busy, |this| this.child(remove))
            .into_any_element()
    }

    fn render_progress(&self, job: &StagingJob, cx: &Context<Self>) -> AnyElement {
        let progress = job
            .progress
            .lock()
            .map(|progress| ProgressUpdate {
                done: progress.done,
                total: progress.total,
                current: progress.current.clone(),
                files_done: progress.files_done,
                files_total: progress.files_total,
            })
            .unwrap_or_default();
        let ratio = if progress.total == 0 {
            0.0
        } else {
            (progress.done as f32 / progress.total as f32).clamp(0.0, 1.0)
        };
        let current = if progress.current.is_empty() {
            job.title.clone()
        } else {
            progress.current.clone()
        };
        h_flex()
            .h(px(FOOTER_HEIGHT))
            .w_full()
            .px(px(12.0))
            .gap(px(10.0))
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(TEXT_CAPTION))
                                    .text_color(white(0.55))
                                    .child(current),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(TEXT_CAPTION))
                                    .text_color(white(0.35))
                                    .child(format!("{:.0}%", ratio * 100.0)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(3.0))
                            .w_full()
                            .rounded_full()
                            .bg(white(0.14))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(ratio))
                                    .rounded_full()
                                    .bg(amber(0.9)),
                            ),
                    ),
            )
            .child(
                island_icon_button("island-cancel-job", AppIcon::X, "取消任务", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_job(cx))),
            )
            .into_any_element()
    }

    fn render_result(
        &self,
        store: &Entity<StagingStore>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let result = store.read(cx).result.as_ref()?;
        let success = result.success;
        let message = result.message.clone();
        let path = result.path.clone();
        let mut row = h_flex()
            .h(px(34.0))
            .w_full()
            .mx(px(10.0))
            .px(px(10.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(9.0))
            .bg(if success { green(0.12) } else { danger(0.14) })
            .child(
                Icon::new(if success {
                    AppIcon::Check
                } else {
                    AppIcon::CircleAlert
                })
                .size(px(14.0))
                .text_color(if success { green(0.95) } else { danger(0.95) }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(if success { white(0.80) } else { danger(0.95) })
                    .child(message),
            );
        if let Some(path) = path {
            let reveal_path = path.clone();
            row = row
                .child(
                    island_text_button("island-result-reveal", "显示", cx).on_click(cx.listener(
                        move |this, _, _, _| {
                            this.reveal_result(&reveal_path);
                        },
                    )),
                )
                .child(
                    island_text_button("island-result-open", "打开", cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.open_result(path.clone(), cx);
                        },
                    )),
                );
        }
        Some(row.into_any_element())
    }

    fn render_compress_menu(&self, cx: &Context<Self>) -> AnyElement {
        let mut menu = v_flex()
            .id("island-format-menu")
            .absolute()
            .bottom(px(FOOTER_HEIGHT + 6.0))
            .right(px(10.0))
            .w(px(172.0))
            .p(px(4.0))
            .gap(px(1.0))
            .rounded(px(14.0))
            .bg(color(MENU_BLACK, 1.0))
            .border_1()
            .border_color(white(0.10))
            .shadow_lg();
        for format in [CreateFormat::Zip, CreateFormat::SevenZ, CreateFormat::TarGz] {
            menu = menu.child(
                h_flex()
                    .id(ElementId::Name(SharedString::from(format!(
                        "island-format-{}",
                        format.extension()
                    ))))
                    .h(px(30.0))
                    .w_full()
                    .px(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(|this| this.bg(white(0.08)))
                    .child(
                        Icon::new(AppIcon::FileArchive)
                            .size(px(14.0))
                            .text_color(amber(0.9)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(white(0.88))
                            .child(format.label()),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(white(0.38))
                            .child(format!(".{}", format.extension())),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_compression(format, window, cx);
                    })),
            );
        }
        menu.into_any_element()
    }

    fn render_panel(
        &self,
        palette: Palette,
        store: &Entity<StagingStore>,
        eye_x: f32,
        eye_y: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = store.read(cx);
        let busy = state.job.is_some();
        let confirm = state.confirm_clear;
        let drag_active = state.drag_active;
        let menu_open = state.compress_menu;
        let count = state.items.len();
        let alone = cx.windows().len() <= 1;
        let drop_target = self.drop_over || state.container_hover;
        let excited = drop_target && drag_active;

        let app_icon = div()
            .size(px(24.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .child(img("app-icon.png").size(px(18.0)).rounded(px(5.0)));

        let titlebar = if confirm {
            h_flex()
                .h(px(HEADER_HEIGHT))
                .w_full()
                .px(px(12.0))
                .gap(px(8.0))
                .items_center()
                .bg(palette.toolbar)
                .border_b_1()
                .border_color(palette.separator)
                .child(app_icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(14.0))
                        .font_medium()
                        .text_color(palette.text)
                        .child("清空暂存区？"),
                )
                .child(
                    kit_button("island-clear-cancel")
                        .ghost()
                        .compact()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_clear(cx))),
                )
                .child(
                    kit_button("island-clear-confirm")
                        .compact()
                        .label("清空")
                        .custom(
                            ButtonCustomVariant::new(cx)
                                .foreground(palette.error_text)
                                .hover(palette.danger.opacity(0.16))
                                .active(palette.danger.opacity(0.24)),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_close(cx))),
                )
                .into_any_element()
        } else {
            let title = state
                .job
                .as_ref()
                .map(|job| job.title.clone())
                .unwrap_or_else(|| "暂存区".to_string());
            h_flex()
                .h(px(HEADER_HEIGHT))
                .w_full()
                .px(px(12.0))
                .gap(px(8.0))
                .items_center()
                .bg(palette.toolbar)
                .border_b_1()
                .border_color(palette.separator)
                .child(app_icon)
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(260.0))
                        .truncate()
                        .text_size(px(14.0))
                        .font_medium()
                        .text_color(palette.text)
                        .child(title),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .h(px(17.0))
                        .rounded_full()
                        .bg(palette.control_track)
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(palette.secondary)
                        .child(format!("{count}")),
                )
                .child(div().flex_1())
                .when(!busy && alone, |this| {
                    this.child(
                        icon_button(
                            "island-open-app",
                            AppIcon::SquareArrowOutUpRight,
                            "打开 ZipBox",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_app(cx))),
                    )
                })
                .when(!busy, |this| {
                    this.child(
                        kit_button("island-close")
                            .compact()
                            .size(px(26.0))
                            .rounded_full()
                            .icon(Icon::new(AppIcon::X).size(px(14.0)))
                            .accessibility_label("关闭暂存区（清空）")
                            .tooltip("关闭暂存区（清空）")
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .color(palette.danger)
                                    .foreground(palette.error_text)
                                    .hover(palette.danger.opacity(0.24))
                                    .active(palette.danger.opacity(0.35)),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.request_close(cx))),
                    )
                })
                .into_any_element()
        };

        let drag_banner = (drag_active && drop_target).then(|| {
            h_flex()
                .h(px(26.0))
                .mx(px(10.0))
                .px(px(10.0))
                .gap(px(6.0))
                .items_center()
                .rounded(px(8.0))
                .bg(amber(0.12))
                .child(
                    Icon::new(AppIcon::Download)
                        .size(px(12.0))
                        .text_color(amber(0.95)),
                )
                .child(
                    div()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(amber(0.95))
                        .child(match state.hint {
                            Some(HintKind::Internal { count }) => {
                                format!("松开以继续添加 {count} 项")
                            }
                            _ => "松开以加入暂存区".to_string(),
                        }),
                )
        });

        let mut list = v_flex()
            .id("island-items")
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(10.0))
            .gap(px(1.0))
            .when(busy || confirm, |this| this.opacity(0.45));
        if state.items.is_empty() {
            list = list.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .child(self.cat_face(1.15, excited, false, self.blink, eye_x, eye_y))
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(white(0.55))
                            .child("暂存区为空"),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(white(0.32))
                            .child("把文件拖进来喂我"),
                    ),
            );
        } else {
            for item in state.items.iter().take(VISIBLE_ROWS) {
                list = list.child(self.render_item_row(item, busy || confirm, cx));
            }
            if count > VISIBLE_ROWS {
                list = list.child(
                    h_flex()
                        .h(px(24.0))
                        .w_full()
                        .px(px(8.0))
                        .items_center()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(white(0.38))
                        .child(format!("还有 {} 项", count - VISIBLE_ROWS)),
                );
            }
        }

        let result_row = self.render_result(store, cx);

        let footer = if let Some(job) = state.job.as_ref() {
            self.render_progress(job, cx)
        } else {
            let compress = {
                let button =
                    island_icon_button("island-compress", AppIcon::Package, "压缩暂存文件", cx)
                        .on_click(cx.listener(|_this, _, _, cx| {
                            let store = staging::store(cx);
                            store.update(cx, |store, cx| {
                                store.compress_menu = !store.compress_menu;
                                cx.notify();
                            });
                        }));
                div()
                    .id("island-compress-wrap")
                    .relative()
                    .on_hover(cx.listener(|_this, hovered: &bool, _, cx| {
                        if *hovered {
                            let store = staging::store(cx);
                            store.update(cx, |store, cx| {
                                if !store.compress_menu {
                                    store.compress_menu = true;
                                    cx.notify();
                                }
                            });
                        }
                    }))
                    .when(menu_open, |this| this.child(self.render_compress_menu(cx)))
                    .child(button)
            };
            h_flex()
                .h(px(FOOTER_HEIGHT))
                .w_full()
                .px(px(12.0))
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(white(0.32))
                        .child(if count == 0 {
                            "把文件拖进来喂我"
                        } else {
                            "拖入文件可继续添加"
                        }),
                )
                .when(!confirm && count > 0, |this| this.child(compress))
                .into_any_element()
        };

        v_flex()
            .id("island-panel")
            .relative()
            .w(px(PANEL_WIDTH - 12.0))
            .h(px(PANEL_HEIGHT - 10.0))
            .rounded(px(SURFACE_RADIUS))
            .bg(color(FEED_BLACK, 1.0))
            .border_1()
            .border_color(if drop_target {
                amber(0.60)
            } else {
                white(0.14)
            })
            .shadow_lg()
            .overflow_hidden()
            .child(titlebar)
            .when_some(drag_banner, |this, banner| this.child(banner))
            .when_some(result_row, |this, row| {
                this.child(div().py(px(3.0)).child(row))
            })
            .child(list)
            .child(footer)
            .into_any_element()
    }
}

impl Render for IslandView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = staging::store(cx);
        let presentation = store.read(cx).presentation;
        let appear = spring(
            "island-appear",
            if presentation == IslandPresentation::Hidden {
                0.0
            } else {
                1.0
            },
            Spring::new(Duration::from_millis(300)).with_epsilon(0.002),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let eye_x = spring(
            "cat-eye-x",
            store.read(cx).eye_x,
            Spring::new(Duration::from_millis(140)).with_epsilon(0.001),
            window,
            cx,
        )
        .clamp(-1.0, 1.0);
        let eye_y = spring(
            "cat-eye-y",
            store.read(cx).eye_y,
            Spring::new(Duration::from_millis(140)).with_epsilon(0.001),
            window,
            cx,
        )
        .clamp(-1.0, 1.0);

        let palette = Palette::new(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let content = match presentation {
            IslandPresentation::Hidden => div().into_any_element(),
            IslandPresentation::Feeding => self.render_feeding(&store, eye_x, eye_y, window, cx),
            IslandPresentation::Panel => self.render_panel(palette, &store, eye_x, eye_y, cx),
        };

        let mut root = div()
            .id("staging-island")
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(4.0))
            .px(px(6.0))
            .relative()
            .top(px((1.0 - appear) * 6.0))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drop_over = false;
                staging::drop_paths(cx, paths.paths().to_vec());
            }))
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, _event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    this.set_drop_over(true, cx);
                },
            ))
            .on_file_drop_exit(cx.listener(|this, _event: &FileDropEvent, _, cx| {
                this.set_drop_over(false, cx);
            }))
            .on_mouse_move(cx.listener(|_this, event: &MouseMoveEvent, window, cx| {
                let size = window.viewport_size();
                if size.width <= px(0.0) || size.height <= px(0.0) {
                    return;
                }
                let eye_x = ((event.position.x / size.width) * 2.0 - 1.0).clamp(-1.0, 1.0);
                let eye_y = ((event.position.y / size.height) * 2.0 - 1.0).clamp(-1.0, 1.0);
                let store = staging::store(cx);
                store.update(cx, |store, cx| {
                    if store.presentation == IslandPresentation::Hidden {
                        return;
                    }
                    if (store.eye_x - eye_x).abs() > 0.04 || (store.eye_y - eye_y).abs() > 0.04 {
                        store.eye_x = eye_x;
                        store.eye_y = eye_y;
                        cx.notify();
                    }
                });
            }));

        if presentation == IslandPresentation::Panel {
            root = root.on_hover(cx.listener(|_this, hovered: &bool, _, cx| {
                if !*hovered {
                    let store = staging::store(cx);
                    store.update(cx, |store, cx| {
                        if store.compress_menu {
                            store.compress_menu = false;
                            cx.notify();
                        }
                    });
                }
            }));
        }

        root.child(content)
    }
}
