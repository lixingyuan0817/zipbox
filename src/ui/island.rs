use std::time::{Duration, Instant};

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{Spring, Transition, TransitionState, animation::cubic_bezier, spring};
use gpui_kit::component::{
    Icon, StyledExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zipbox_engine::{CreateFormat, ProgressUpdate};

use super::components::{MOTION_FADE, MOTION_FAST, icon_button, kit_button};
use crate::platform;
use crate::staging::{
    self, HintKind, IslandMorph, IslandPresentation, StagingItem, StagingJob, StagingStore,
};
use crate::theme::{
    Palette, RADIUS_CONTROL, RADIUS_POPOVER, RADIUS_SURFACE, TEXT_BODY, TEXT_CAPTION,
};
use crate::util::{color, format_size};

const HEADER_HEIGHT: f32 = super::TITLEBAR_HEIGHT;
const FOOTER_HEIGHT: f32 = 42.0;
const ROW_HEIGHT: f32 = 32.0;

const FEED_BLACK: u32 = 0x0B0B0C;
const CAT_CREAM: u32 = 0xF6D8A8;

fn reveal(progress: f32, start: f32, end: f32) -> f32 {
    let t = ((progress - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn morph_opacities(progress: f32) -> (f32, f32, f32) {
    let feed = 1.0 - reveal(progress, 0.08, 0.50);
    let panel = reveal(progress, 0.20, 0.58);
    let list = reveal(progress, 0.28, 0.70);
    (feed, panel, list)
}

// GPUI draws SVGs as single-color masks. Keep the markings separate from
// the silhouette and animate the eyes and mouth in the same 40px coordinates.
const CAT_HEAD: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
    <path d="M7 14 6 3Q6 2 7 3L17 9ZM33 14 34 3Q34 2 33 3L23 9Z"/>
    <rect x="6" y="8" width="28" height="27" rx="13"/>
    <path d="M2 22l5 1M2 27l5-1M38 22l-5 1M38 27l-5-1" stroke="black" stroke-opacity=".7" stroke-width="1.3" stroke-linecap="round"/>
</svg>"#;
const CAT_MARKINGS: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
    <path d="M8 6l5 3-4 2ZM32 6l-5 3 4 2Z" opacity=".8"/>
    <ellipse cx="11" cy="25.5" rx="2.4" ry="1.5" opacity=".65"/>
    <ellipse cx="29" cy="25.5" rx="2.4" ry="1.5" opacity=".65"/>
    <path d="M18 24h4q-2 3.6-4 0"/>
</svg>"#;
const CAT_SMILE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
    <path d="M16.5 28q1.7 2.4 3.5 0 1.8 2.4 3.5 0" stroke="black" stroke-width="1.5" stroke-linecap="round" fill="none"/>
</svg>"#;
const CAT_SQUINT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
    <path d="M11.5 21q3-4 6 0M22.5 21q3-4 6 0" stroke="black" stroke-width="1.9" stroke-linecap="round" fill="none"/>
</svg>"#;

fn blink_amount(elapsed: Duration) -> f32 {
    let t = elapsed.as_secs_f32();
    reveal(t, 0.0, 0.055) - reveal(t, 0.075, 0.175)
}

fn gaze_direction(x: f32, y: f32, feeding: bool) -> (f32, f32) {
    // Both native monitors report coordinates relative to the window center.
    // The cat sits to the left and above that center in the pill.
    let (x, y) = if feeding {
        ((x + 0.50) * 2.2, (y + 0.30) * 1.2)
    } else {
        (x * 1.5, y)
    };
    let length = x.hypot(y).max(1.0);
    (x / length, y / length)
}

#[derive(Clone, Copy)]
struct CatMotion {
    gaze_x: f32,
    gaze_y: f32,
    blink: f32,
    attention: f32,
    bite: f32,
}

fn white(alpha: f32) -> Hsla {
    color(0xFFFFFF, alpha)
}

fn amber(alpha: f32) -> Hsla {
    color(0xF6C177, alpha)
}

fn island_button(id: impl Into<ElementId>, _cx: &App) -> Button {
    kit_button(id).ghost().compact().rounded_full()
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
    blink_started: Option<Instant>,
    feeding: bool,
    visibility: TransitionState<f32>,
    feed_size: Size<Pixels>,
    feed_appearance: f32,
    titlebar_drag_armed: bool,
    focus: FocusHandle,
}

impl IslandView {
    pub(crate) fn new(window: &mut Window, feeding: bool, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        if !feeding {
            window.focus(&focus, cx);
        }
        let store = staging::store(cx);
        let subscription = cx.observe(&store, |_, _, cx| cx.notify());
        let appearance = cx.entity().downgrade();
        let appearance_subscription = window.observe_window_appearance(move |_, cx| {
            let _ = appearance.update(cx, |_, cx| cx.notify());
        });
        let blink_task = cx.spawn_in(window, async move |this, cx| {
            for delay in [2600, 4300, 3700, 5100].into_iter().cycle() {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let store = staging::store(cx);
                    let state = store.read(cx);
                    let resting = match state.presentation {
                        IslandPresentation::Feeding => !state.feed_hover && !state.feed_chomp,
                        IslandPresentation::Panel => state.items.is_empty() && !state.drag_active,
                        IslandPresentation::Hidden => false,
                    };
                    if resting && !this.drop_over && !cx.reduce_motion() {
                        this.blink_started = Some(Instant::now());
                        cx.notify();
                    }
                });
            }
        });
        // GPUI adopts the first sample immediately. Seed it before the first draw.
        let visibility = TransitionState::default();
        visibility.sample(0.0, Transition::new(Duration::ZERO), window, cx);
        Self {
            _subscription: subscription,
            _appearance_subscription: appearance_subscription,
            _blink_task: blink_task,
            drop_over: false,
            blink_started: None,
            feeding,
            visibility,
            feed_size: size(px(172.0), px(46.0)),
            feed_appearance: 0.0,
            titlebar_drag_armed: false,
            focus,
        }
    }

    fn set_drop_over(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.drop_over != over {
            self.drop_over = over;
            cx.notify();
        }
    }

    fn request_close(&mut self, cx: &mut Context<Self>) {
        staging::request_close(cx);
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            store.compress_menu = false;
            cx.notify();
        });
        let (parent, name) = staging::suggested_destination(cx);
        let extension = format.extension();
        let mut destination = parent.join(format!("{name}.{extension}"));
        for index in 2.. {
            if !destination.exists() {
                break;
            }
            destination = parent.join(format!("{name} ({index}).{extension}"));
        }
        store.update(cx, |store, cx| {
            store.start_compression(format, destination, cx);
            staging::sync_island(cx, false);
        });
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

    fn cat_motion(
        &mut self,
        store: &Entity<StagingStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CatMotion {
        let state = store.read(cx);
        let biting =
            self.feeding && (state.feed_chomp || state.presentation == IslandPresentation::Panel);
        let hovered = if self.feeding {
            state.feed_hover
        } else {
            state.container_hover
        };
        let attentive = state.drag_active && (self.drop_over || hovered) && !biting;
        let cat_visible = if self.feeding {
            state.drag_active && !biting
        } else {
            state.items.is_empty()
        };
        let watching = cat_visible && !cx.reduce_motion();
        let (x, y) = if watching {
            gaze_direction(state.eye_x, state.eye_y, self.feeding)
        } else {
            (0.0, 0.0)
        };
        let attention = spring(
            "cat-attention",
            if attentive { 1.0 } else { 0.0 },
            Spring::new(Duration::from_millis(180)).with_damping(0.82),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let bite = spring(
            "cat-bite",
            if biting { 1.0 } else { 0.0 },
            Spring::new(Duration::from_millis(160)).with_damping(0.85),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let tracking = Spring::new(Duration::from_millis(125)).with_epsilon(0.003);
        let gaze_x = spring("cat-eye-x", x, tracking, window, cx);
        let gaze_y = spring("cat-eye-y", y, tracking, window, cx);
        let blink = match self.blink_started.map(|start| start.elapsed()) {
            Some(elapsed) if elapsed < Duration::from_millis(175) && !attentive && watching => {
                window.request_animation_frame();
                blink_amount(elapsed)
            }
            _ => {
                self.blink_started = None;
                0.0
            }
        };
        CatMotion {
            gaze_x,
            gaze_y,
            blink,
            attention,
            bite,
        }
    }

    fn cat_face(&self, size: f32, motion: CatMotion) -> AnyElement {
        let CatMotion {
            gaze_x,
            gaze_y,
            blink,
            attention,
            bite,
        } = motion;
        let scale = size / 40.0;
        let ink = color(0x241D20, 1.0);
        let layer = |data: &'static [u8], tint: Hsla| {
            svg()
                .data(data)
                .absolute()
                .top_0()
                .left_0()
                .size(px(size))
                .text_color(tint)
        };
        let open = (1.0 - blink) * (1.0 - bite);
        let eye = |center_x: f32| {
            let width = 6.5 + 0.8 * attention;
            let height = 1.5 + (5.5 + 1.1 * attention) * open;
            let x = center_x + 1.65 * gaze_x * open;
            let y = 20.0 + 1.35 * gaze_y * open;
            div()
                .absolute()
                .left(px((x - width / 2.0) * scale))
                .top(px((y - height / 2.0) * scale))
                .w(px(width * scale))
                .h(px(height * scale))
                .rounded_full()
                .bg(ink)
                .opacity(1.0 - bite)
                .child(
                    div()
                        .absolute()
                        .left(px(1.3 * scale))
                        .top(px(1.2 * scale))
                        .size(px((2.2 + 0.6 * attention) * scale))
                        .rounded_full()
                        .bg(white(reveal(open, 0.45, 1.0))),
                )
        };

        // Lift on approach and nod once as the bite settles.
        let nod = 4.0 * bite * (1.0 - bite);
        let mouth = attention * (1.0 - bite);
        div()
            .relative()
            .top(px((3.4 * nod - 1.6 * attention) * scale))
            .size(px(size))
            .flex_shrink_0()
            .child(layer(CAT_HEAD, color(CAT_CREAM, 1.0)))
            .child(layer(
                CAT_MARKINGS,
                color(0xE48080, 0.74 + 0.26 * attention),
            ))
            .child(eye(14.5))
            .child(eye(25.5))
            .child(layer(CAT_SQUINT, ink.opacity(bite)))
            .child(layer(CAT_SMILE, ink.opacity(1.0 - mouth)))
            .child(
                div()
                    .absolute()
                    .left(px(16.7 * scale))
                    .top(px(26.6 * scale))
                    .w(px(6.6 * scale))
                    .h(px((2.0 + 3.7 * mouth) * scale))
                    .rounded_full()
                    .bg(ink)
                    .opacity(mouth)
                    .child(
                        div()
                            .absolute()
                            .bottom(px(0.6 * scale))
                            .left(px(1.6 * scale))
                            .w(px(3.4 * scale))
                            .h(px(2.0 * mouth * scale))
                            .rounded_full()
                            .bg(color(0xF28C96, 1.0)),
                    ),
            )
            .into_any_element()
    }

    fn feed_top(&self) -> Pixels {
        px(4.0 - (1.0 - self.feed_appearance) * 6.0)
    }

    fn render_feeding(
        &mut self,
        store: &Entity<StagingStore>,
        motion: CatMotion,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = store.read(cx);
        let chomp = state.feed_chomp || state.presentation == IslandPresentation::Panel;
        let excited = state.drag_active && (self.drop_over || state.feed_hover);
        let hint = state.hint;
        let morphing = state.morph.is_some();
        let hover = motion.attention;
        let bite = motion.bite;
        let scale = 0.95 + 0.05 * self.feed_appearance;
        let width = (172.0 + 22.0 * hover - 8.0 * bite) * scale;
        let height = (46.0 + 8.0 * hover - 6.0 * bite) * scale;
        if !morphing {
            self.feed_size = size(px(width), px(height));
        }
        let cat_size = (34.0 + 5.0 * hover) * scale;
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
            .when(!morphing, |this| {
                this.rounded(px(height / 2.0))
                    .bg(color(FEED_BLACK, 1.0))
                    .border_1()
                    .border_color(white(1.0).blend(amber(hover)).alpha(0.10 + 0.50 * hover))
                    .shadow_lg()
            })
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drop_over = false;
                staging::drop_paths(cx, paths.paths().to_vec());
            }))
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    // Drag listeners fire for the whole window, so check the
                    // pill bounds to ignore the transparent padding.
                    this.set_drop_over(event.bounds.contains(&event.event.position), cx);
                },
            ))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.set_drop_over(false, cx);
                }
            }))
            .px(px(12.0))
            .gap(px(9.0))
            .items_center()
            .child(self.cat_face(cat_size, motion))
            .child(
                v_flex()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .font_medium()
                            .text_color(white(0.96).blend(amber(0.85 * hover)))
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

    fn render_morph(
        &mut self,
        morph: &IslandMorph,
        palette: Palette,
        store: &Entity<StagingStore>,
        motion: CatMotion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let linear = morph.progress(window, cx);
        let phase = cubic_bezier(0.25, 0.65, 0.25, 1.0)(linear);
        let from = Bounds::new(
            point(
                morph.source.origin.x + (morph.source.size.width - self.feed_size.width) / 2.0,
                morph.source.origin.y + self.feed_top(),
            ),
            self.feed_size,
        );
        let lerp = |from: Pixels, to: Pixels| from + (to - from) * phase;
        let rect = Bounds::new(
            point(
                lerp(from.origin.x, morph.target.origin.x),
                lerp(from.origin.y, morph.target.origin.y),
            ),
            size(
                lerp(from.size.width, morph.target.size.width),
                lerp(from.size.height, morph.target.size.height),
            ),
        );
        let radius = lerp(from.size.height / 2.0, px(RADIUS_SURFACE));
        let (feed_alpha, panel_alpha, list_alpha) = morph_opacities(linear);
        let color_phase = ((linear - 0.10) / 0.55).clamp(0.0, 1.0);
        let background = color(FEED_BLACK, 1.0).blend(palette.background.alpha(color_phase));
        let feed = (feed_alpha > 0.0).then(|| self.render_feeding(store, motion, cx));
        let panel = (panel_alpha > 0.0)
            .then(|| self.render_panel(palette, store, motion, radius, list_alpha, cx));
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .left(rect.origin.x)
                    .top(rect.origin.y)
                    .w(rect.size.width)
                    .h(rect.size.height)
                    .rounded(radius)
                    .bg(background)
                    .shadow_lg()
                    .overflow_hidden()
                    .when_some(feed, |this, feed| {
                        this.child(
                            div()
                                .absolute()
                                .top((rect.size.height - from.size.height) / 2.0)
                                .left((rect.size.width - from.size.width) / 2.0)
                                .opacity(feed_alpha)
                                .child(feed),
                        )
                    })
                    .when_some(panel, |this, panel| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .opacity(panel_alpha)
                                .child(panel),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_item_row(
        &self,
        item: &StagingItem,
        busy: bool,
        palette: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = item.id;
        let name = item.name.clone();
        let meta = if item.pending {
            "正在添加…".to_string()
        } else if item.missing {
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
            .flex_shrink_0()
            .w_full()
            .px(px(8.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .hover(|this| this.bg(palette.hover))
            .child(Icon::new(icon).size(px(14.0)).text_color(if item.is_dir {
                palette.control
            } else {
                palette.secondary
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_BODY))
                    .text_color(if item.missing {
                        palette.error_text
                    } else {
                        palette.text
                    })
                    .child(name),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(if item.missing {
                        palette.error_text
                    } else {
                        palette.secondary
                    })
                    .child(meta),
            )
            .when(!busy && !item.pending, |this| this.child(remove))
            .into_any_element()
    }

    fn render_progress(
        &self,
        job: &StagingJob,
        palette: Palette,
        radius: Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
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
            .flex_shrink_0()
            .w_full()
            .border_t_1()
            .border_color(palette.separator)
            .bg(palette.toolbar)
            .rounded_b(radius)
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
                                    .text_color(palette.secondary)
                                    .child(current),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(TEXT_CAPTION))
                                    .text_color(palette.tertiary)
                                    .child(format!("{:.0}%", ratio * 100.0)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(3.0))
                            .w_full()
                            .rounded_full()
                            .bg(palette.control_track)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(ratio))
                                    .rounded_full()
                                    .bg(palette.control),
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
        palette: Palette,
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
            .rounded(px(RADIUS_CONTROL))
            .bg(if success {
                palette.success.opacity(0.12)
            } else {
                palette.danger.opacity(0.12)
            })
            .child(
                Icon::new(if success {
                    AppIcon::Check
                } else {
                    AppIcon::CircleAlert
                })
                .size(px(14.0))
                .text_color(if success {
                    palette.success
                } else {
                    palette.error_text
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(if success {
                        palette.text
                    } else {
                        palette.error_text
                    })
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

    fn render_compress_menu(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let mut menu = v_flex()
            .id("island-format-menu")
            .absolute()
            .bottom(px(FOOTER_HEIGHT + 6.0))
            .right(px(10.0))
            .w(px(172.0))
            .p(px(4.0))
            .gap(px(1.0))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.popover)
            .border_1()
            .border_color(palette.border)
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
                    .rounded(px(RADIUS_CONTROL))
                    .cursor_pointer()
                    .hover(|this| this.bg(palette.hover))
                    .child(
                        Icon::new(AppIcon::FileArchive)
                            .size(px(14.0))
                            .text_color(palette.control),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(TEXT_BODY))
                            .text_color(palette.text)
                            .child(format.label()),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.tertiary)
                            .child(format!(".{}", format.extension())),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_compression(format, window, cx);
                    })),
            );
        }
        menu = menu
            .child(div().h(px(1.0)).w_full().my(px(3.0)).bg(palette.separator))
            .child(
                h_flex()
                    .id("island-format-more")
                    .h(px(30.0))
                    .w_full()
                    .px(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .rounded(px(RADIUS_CONTROL))
                    .cursor_pointer()
                    .hover(|this| this.bg(palette.hover))
                    .child(
                        Icon::new(AppIcon::SlidersHorizontal)
                            .size(px(14.0))
                            .text_color(palette.control),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(TEXT_BODY))
                            .text_color(palette.text)
                            .child("更多选项…"),
                    )
                    .on_click(cx.listener(|_this, _, _, cx| {
                        let store = staging::store(cx);
                        let paths = store
                            .read(cx)
                            .items
                            .iter()
                            .filter(|item| !item.missing)
                            .map(|item| item.path.clone())
                            .collect::<Vec<_>>();
                        if paths.is_empty() {
                            return;
                        }
                        store.update(cx, |store, cx| {
                            store.compress_menu = false;
                            cx.notify();
                        });
                        crate::open_compression_window(paths, None, cx);
                    })),
            );
        menu.into_any_element()
    }

    fn render_panel(
        &self,
        palette: Palette,
        store: &Entity<StagingStore>,
        motion: CatMotion,
        radius: Pixels,
        list_alpha: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = store.read(cx);
        let busy = state.job.is_some();
        let confirm = state.confirm_clear;
        let menu_open = state.compress_menu;
        let count = state.items.len();
        let pending = state.items.iter().any(|item| item.pending);
        let alone = cx.windows().len() <= 1;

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
                .rounded_t(radius)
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
                .rounded_t(radius)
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
                        .window_control_area(WindowControlArea::Drag)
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
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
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
                            .icon(Icon::default().data(super::POWER_ICON_SVG))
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

        let drag_banner = (motion.attention > 0.0).then(|| {
            h_flex()
                .h(px(26.0 * motion.attention))
                .overflow_hidden()
                .opacity(motion.attention)
                .mx(px(10.0))
                .px(px(10.0))
                .gap(px(6.0))
                .items_center()
                .rounded(px(RADIUS_CONTROL))
                .bg(palette.selected)
                .child(
                    Icon::new(AppIcon::Download)
                        .size(px(12.0))
                        .text_color(palette.control),
                )
                .child(
                    div()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(palette.control)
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
            .py(px(6.0))
            .overflow_hidden()
            .opacity(if busy || confirm {
                0.45 * list_alpha
            } else {
                list_alpha
            });
        if state.items.is_empty() {
            list = list.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .child(self.cat_face(46.0, motion))
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.secondary)
                            .child("暂存区为空"),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.secondary)
                            .child("把文件拖进来喂我"),
                    ),
            );
        } else {
            let store = store.clone();
            list = list.child(
                uniform_list(
                    "island-rows",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        let items = &store.read(cx).items;
                        range
                            .filter_map(|index| items.get(index))
                            .map(|item| {
                                div().pb(px(1.0)).child(this.render_item_row(
                                    item,
                                    busy || confirm,
                                    palette,
                                    cx,
                                ))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .size_full(),
            );
        }

        let result_row = self.render_result(store, palette, cx);

        let footer = if let Some(job) = state.job.as_ref() {
            self.render_progress(job, palette, radius, cx)
        } else {
            let compress = {
                let button = kit_button("island-compress")
                    .compact()
                    .icon(Icon::new(AppIcon::Package).size(px(14.0)))
                    .label("压缩")
                    .tooltip("压缩暂存文件")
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
                    .when(menu_open, |this| {
                        this.child(self.render_compress_menu(palette, cx))
                    })
                    .child(button)
            };
            h_flex()
                .h(px(FOOTER_HEIGHT))
                .flex_shrink_0()
                .w_full()
                .border_t_1()
                .border_color(palette.separator)
                .bg(palette.toolbar)
                .rounded_b(radius)
                .px(px(12.0))
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(TEXT_CAPTION))
                        .text_color(palette.secondary)
                        .child(if count == 0 {
                            "把文件拖进来喂我"
                        } else {
                            "拖入文件可继续添加"
                        }),
                )
                .when(!confirm && !pending && count > 0, |this| {
                    this.child(compress)
                })
                .into_any_element()
        };

        v_flex()
            .id("island-panel")
            .relative()
            .size_full()
            .bg(palette.background)
            .rounded(radius)
            .text_color(palette.text)
            .overflow_hidden()
            .child(
                div()
                    .id("staging-titlebar")
                    .flex_shrink_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, _| {
                            this.titlebar_drag_armed = !window.default_prevented();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.titlebar_drag_armed = false;
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            this.titlebar_drag_armed = false;
                        } else if this.titlebar_drag_armed {
                            this.titlebar_drag_armed = false;
                            window.start_window_move();
                        }
                    }))
                    .on_click(cx.listener(|_, event: &ClickEvent, window, _| {
                        if event.click_count() >= 2 && !window.default_prevented() {
                            platform::titlebar_double_click(window);
                        }
                    }))
                    .child(titlebar),
            )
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
        let appear = if self.feeding {
            let (target, duration) = if presentation == IslandPresentation::Hidden {
                self.drop_over = false;
                (0.0, staging::FEED_EXIT_DURATION)
            } else {
                (1.0, MOTION_FAST)
            };
            self.visibility
                .sample(target, Transition::new(duration), window, cx)
                .value
        } else if cfg!(target_os = "windows") {
            self.visibility
                .sample(1.0, Transition::new(MOTION_FADE), window, cx)
                .value
        } else {
            1.0
        };
        let motion = self.cat_motion(&store, window, cx);

        let palette = Palette::new(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let morph = store.read(cx).morph.clone();
        if self.feeding
            && let Some(morph) = morph
        {
            return self.render_morph(&morph, palette, &store, motion, window, cx);
        }
        let content = if self.feeding {
            self.feed_appearance = appear;
            self.render_feeding(&store, motion, cx)
        } else {
            let panel = self.render_panel(palette, &store, motion, px(0.0), 1.0, cx);
            div()
                .size_full()
                .opacity(appear)
                .child(panel)
                .into_any_element()
        };

        let mut root = div()
            .id("staging-island")
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .relative()
            .when(self.feeding, |this| {
                this.px(px(6.0)).top(self.feed_top()).opacity(appear)
            })
            .when(!self.feeding, |this| {
                this.bg(palette.background)
                    .key_context("ZipBox")
                    .track_focus(&self.focus)
                    .on_action(
                        cx.listener(|this, _: &crate::app::CloseTab, _, cx| this.request_close(cx)),
                    )
                    .on_action(|_: &crate::app::QuitZipBox, _, cx| cx.quit())
            })
            .when(!self.feeding, |this| {
                this.on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    this.drop_over = false;
                    staging::drop_paths(cx, paths.paths().to_vec());
                }))
                .on_drag_move::<ExternalPaths>(cx.listener(
                    |this, _event: &DragMoveEvent<ExternalPaths>, _, cx| {
                        this.set_drop_over(true, cx);
                    },
                ))
            })
            .on_file_drop_exit(cx.listener(|this, _event: &FileDropEvent, _, cx| {
                this.set_drop_over(false, cx);
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                let store = staging::store(cx);
                if cx.reduce_motion() || (!this.feeding && !store.read(cx).items.is_empty()) {
                    return;
                }
                let size = window.viewport_size();
                if size.width <= px(0.0) || size.height <= px(0.0) {
                    return;
                }
                let eye_x = ((event.position.x / size.width) * 2.0 - 1.0).clamp(-1.0, 1.0);
                let eye_y = ((event.position.y / size.height) * 2.0 - 1.0).clamp(-1.0, 1.0);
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
                        if !store.drag_active && store.items.is_empty() {
                            store.eye_x = 0.0;
                            store.eye_y = 0.0;
                            cx.notify();
                        }
                    });
                }
            }));
        }

        root.child(content).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{blink_amount, gaze_direction, morph_opacities};
    use std::time::Duration;

    #[test]
    fn gaze_tracks_from_the_face_and_stays_inside_the_eye_travel_limit() {
        assert_eq!(gaze_direction(-0.5, -0.3, true), (0.0, 0.0));
        assert_eq!(gaze_direction(0.0, 0.0, false), (0.0, 0.0));
        assert!(gaze_direction(-0.25, -0.3, true).0 > 0.0);
        for feeding in [true, false] {
            for x in [-1.0, 1.0] {
                for y in [-1.0, 1.0] {
                    let (dx, dy) = gaze_direction(x, y, feeding);
                    assert!(dx * x > 0.0 && dy * y > 0.0);
                    assert!(dx.hypot(dy) <= 1.0 + f32::EPSILON);
                }
            }
        }
    }

    #[test]
    fn blink_closes_briefly_then_reopens_even_after_a_skipped_frame() {
        let blink = |ms| blink_amount(Duration::from_millis(ms));
        assert_eq!(blink(0), 0.0);
        assert!(blink(30) > 0.0 && blink(30) < 1.0);
        assert_eq!(blink(65), 1.0);
        assert!(blink(120) > 0.0 && blink(120) < 1.0);
        assert_eq!(blink(175), 0.0);
        assert_eq!(blink(400), 0.0);
    }

    #[test]
    fn morph_never_fades_both_layers_out() {
        assert_eq!(morph_opacities(0.0), (1.0, 0.0, 0.0));
        assert_eq!(morph_opacities(1.0), (0.0, 1.0, 1.0));
        for step in 0..=420 {
            let (feed, panel, list) = morph_opacities(step as f32 / 420.0);
            assert!(feed.max(panel) >= 0.30);
            assert!(list <= panel);
        }
    }
}
