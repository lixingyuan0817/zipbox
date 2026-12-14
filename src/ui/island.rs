use std::path::Path;
use std::time::{Duration, Instant};

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{Spring, Transition, TransitionState, animation::cubic_bezier, spring};
use gpui_kit::component::{
    Disableable as _, Icon, StyledExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zipbox_engine::{CompressionLevel, CreateFormat, ProgressUpdate};

use super::components::{MOTION_FADE, MOTION_FAST, icon_button, kit_button};
use crate::platform;
use crate::staging::{
    self, HintKind, IslandMorph, IslandPresentation, StagingItem, StagingJob, StagingStore,
};
use crate::theme::{
    Palette, RADIUS_CONTROL, RADIUS_POPOVER, RADIUS_SURFACE, TEXT_BODY, TEXT_CAPTION, TEXT_TITLE,
};
use crate::util::{color, file_visual_for, format_size};

const HEADER_HEIGHT: f32 = super::TITLEBAR_HEIGHT;
const STAGE_HEIGHT: f32 = 252.0;
const MENU_BOTTOM: f32 = 85.0;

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
    _name_subscription: Subscription,
    drop_over: bool,
    blink_started: Option<Instant>,
    feeding: bool,
    renaming: bool,
    name_input: Entity<InputState>,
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
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("暂存文件名"));
        let name_subscription = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            match event {
                InputEvent::PressEnter { secondary: false, .. } | InputEvent::Blur => {
                    this.commit_name(cx)
                }
                _ => {}
            }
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
            _name_subscription: name_subscription,
            drop_over: false,
            blink_started: None,
            feeding,
            renaming: false,
            name_input,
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
            store.start_compression(format, cx);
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

    fn dismiss_result(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            store.result = None;
            cx.notify();
        });
    }

    fn add_files(&mut self, cx: &mut Context<Self>) {
        if staging::store(cx).read(cx).job.is_some() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("添加到暂存区".into()),
        });
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            cx.update(|cx| staging::drop_paths(cx, paths));
        })
        .detach();
    }

    fn copy_paths(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        let text = store
            .read(cx)
            .items
            .iter()
            .filter(|item| !item.missing)
            .map(|item| item.path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn reveal_staged(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        let path = store
            .read(cx)
            .items
            .iter()
            .find(|item| !item.missing)
            .map(|item| item.path.clone());
        if let Some(path) = path {
            platform::reveal_in_file_manager(&path);
        }
    }

    fn open_more_compression(&mut self, cx: &mut Context<Self>) {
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
            store.more_menu = false;
            cx.notify();
        });
        crate::open_compression_window(paths, None, cx);
    }

    fn preview_item(&mut self, id: u64, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            store.preview_id = Some(id);
            store.more_menu = false;
            store.title_menu = false;
            cx.notify();
        });
    }

    fn step_preview(&mut self, delta: isize, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            let Some(id) = store.preview_id else {
                return;
            };
            let Some(index) = store.items.iter().position(|item| item.id == id) else {
                store.preview_id = None;
                cx.notify();
                return;
            };
            let target = index as isize + delta;
            if target >= 0
                && let Some(item) = store.items.get(target as usize)
            {
                store.preview_id = Some(item.id);
                cx.notify();
            }
        });
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        let current = store.read(cx).archive_name();
        self.name_input.update(cx, |input, cx| {
            input.set_value(current, window, cx);
        });
        let focus = self.name_input.read(cx).focus_handle(cx);
        self.renaming = true;
        focus.focus(window, cx);
        cx.notify();
    }

    fn commit_name(&mut self, cx: &mut Context<Self>) {
        if !self.renaming {
            return;
        }
        self.renaming = false;
        let value = self.name_input.read(cx).value().to_string();
        let store = staging::store(cx);
        store.update(cx, |store, cx| store.set_name(&value, cx));
        cx.notify();
    }

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming {
            self.renaming = false;
            cx.notify();
        }
    }

    fn handle_escape(&mut self, cx: &mut Context<Self>) {
        if self.renaming {
            self.cancel_rename(cx);
            return;
        }
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            if store.preview_id.is_some() {
                store.preview_id = None;
            } else if store.confirm_clear
                || store.close_confirm
                || store.more_menu
                || store.title_menu
            {
                store.confirm_clear = false;
                store.close_confirm = false;
                store.more_menu = false;
                store.title_menu = false;
            } else {
                return;
            }
            cx.notify();
        });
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

    fn is_thumbnail(path: &Path) -> bool {
        matches!(
            path.extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase())
                .as_deref(),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
        )
    }

    fn popover_shell(palette: Palette, width: f32) -> Div {
        v_flex()
            .p(px(4.0))
            .gap(px(1.0))
            .w(px(width))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.popover)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
    }

    fn menu_row(
        id: &'static str,
        label: &'static str,
        danger: bool,
        palette: Palette,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        h_flex()
            .id(id)
            .h(px(30.0))
            .w_full()
            .px(px(8.0))
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .cursor_pointer()
            .hover(move |this| this.bg(palette.hover))
            .on_click(handler)
            .child(
                div()
                    .text_size(px(12.5))
                    .when(danger, |this| this.text_color(palette.error_text))
                    .child(label),
            )
            .into_any_element()
    }

    fn action_button(
        id: &'static str,
        label: &'static str,
        icon: AppIcon,
        enabled: bool,
        palette: Palette,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let mut square = div()
            .id(id)
            .role(Role::Button)
            .size(px(40.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.card)
            .hover(move |this| this.bg(palette.accent_soft_strong));
        if enabled {
            square = square.cursor_pointer().on_click(handler);
        } else {
            square = square.opacity(0.4);
        }
        v_flex()
            .flex_1()
            .items_center()
            .gap(px(6.0))
            .child(
                square.child(
                    Icon::new(icon)
                        .size(px(18.0))
                        .text_color(palette.secondary),
                ),
            )
            .child(
                div()
                    .line_height(px(14.0))
                    .text_size(px(TEXT_CAPTION))
                    .text_color(palette.secondary)
                    .when(!enabled, |this| this.opacity(0.55))
                    .child(label),
            )
            .into_any_element()
    }

    fn close_menus(&mut self, cx: &mut Context<Self>) {
        let store = staging::store(cx);
        store.update(cx, |store, cx| {
            store.more_menu = false;
            store.title_menu = false;
            store.confirm_clear = false;
            cx.notify();
        });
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
        let is_dir = item.is_dir;
        let meta = if item.pending {
            "正在添加…".to_string()
        } else if item.missing {
            "已失效".to_string()
        } else if is_dir {
            "文件夹".to_string()
        } else {
            format_size(item.size)
        };
        let path_str = item.path.to_string_lossy().into_owned();
        let visual = file_visual_for(&path_str, is_dir, palette.accent, palette.dark);
        let tint = if is_dir {
            palette.selection_indicator
        } else {
            visual.color
        };
        let thumb = (!is_dir && !item.pending && !item.missing && Self::is_thumbnail(&item.path))
            .then(|| item.path.clone());
        let icon_box = if let Some(path) = thumb {
            div()
                .size(px(20.0))
                .flex_shrink_0()
                .rounded(px(5.0))
                .overflow_hidden()
                .child(img(path).object_fit(ObjectFit::Cover).size_full())
                .into_any_element()
        } else {
            div()
                .size(px(20.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .bg(if item.missing {
                    palette.hover
                } else {
                    tint.opacity(0.13)
                })
                .child(
                    Icon::new(visual.icon)
                        .size(px(13.0))
                        .text_color(if item.missing { palette.tertiary } else { tint }),
                )
                .into_any_element()
        };
        let remove = island_button(
            ElementId::Name(SharedString::from(format!("island-remove-{id}"))),
            cx,
        )
        .size(px(20.0))
        .icon(Icon::new(AppIcon::X).size(px(10.0)))
        .accessibility_label(format!("从暂存区移除 {name}"))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.remove_item(id, cx);
        }));
        h_flex()
            .id(ElementId::Name(SharedString::from(format!(
                "island-item-{id}"
            ))))
            .role(Role::ListItem)
            .aria_label(format!("{name}，{meta}"))
            .h(px(34.0))
            .flex_shrink_0()
            .w_full()
            .px(px(8.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .hover(|this| this.bg(palette.hover))
            .when(!busy && !item.pending, |this| {
                this.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.preview_item(id, cx)))
            })
            .child(icon_box)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(TEXT_BODY))
                    .when(is_dir, |this| this.font_medium())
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

    fn render_chip(
        &self,
        item: &StagingItem,
        pos: (f32, f32),
        palette: Palette,
    ) -> AnyElement {
        let path_str = item.path.to_string_lossy().into_owned();
        let visual = file_visual_for(&path_str, item.is_dir, palette.accent, palette.dark);
        let tint = if item.is_dir {
            palette.selection_indicator
        } else {
            visual.color
        };
        let thumb = (!item.is_dir && !item.pending && Self::is_thumbnail(&item.path))
            .then(|| item.path.clone());
        let mut chip = div()
            .absolute()
            .left(px(pos.0))
            .top(px(pos.1))
            .size(px(72.0))
            .rounded(px(10.0))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        chip = if let Some(path) = thumb {
            chip.child(img(path).object_fit(ObjectFit::Cover).size_full())
        } else {
            chip.child(Icon::new(visual.icon).size(px(30.0)).text_color(tint))
        };
        chip.into_any_element()
    }

    fn render_stack(&self, state: &StagingStore, palette: Palette) -> AnyElement {
        let items = &state.items;
        let first = &items[0];
        let first_path = first.path.to_string_lossy().into_owned();
        let first_visual = file_visual_for(&first_path, first.is_dir, palette.accent, palette.dark);
        let first_tint = if first.is_dir {
            palette.selection_indicator
        } else {
            first_visual.color
        };
        let first_thumb = (!first.is_dir && !first.pending && Self::is_thumbnail(&first.path))
            .then(|| first.path.clone());
        let mut main = div()
            .absolute()
            .left(px(30.0))
            .top(px(14.0))
            .size(px(176.0))
            .rounded(px(12.0))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        main = if let Some(path) = first_thumb {
            main.child(img(path).object_fit(ObjectFit::Cover).size_full())
        } else {
            main.child(
                Icon::new(first_visual.icon)
                    .size(px(72.0))
                    .text_color(first_tint),
            )
        };
        let rest = &items[1..];
        let positions = [(158.0f32, 12.0f32), (182.0, 74.0), (154.0, 136.0)];
        let mut stack = div().relative().w(px(264.0)).h(px(212.0)).child(main);
        if rest.len() > 3 {
            for (index, item) in rest.iter().take(2).enumerate() {
                stack = stack.child(self.render_chip(item, positions[index], palette));
            }
            stack = stack.child(
                div()
                    .absolute()
                    .left(px(positions[2].0))
                    .top(px(positions[2].1))
                    .size(px(72.0))
                    .rounded(px(10.0))
                    .bg(palette.card)
                    .border_1()
                    .border_color(palette.border)
                    .shadow_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_semibold()
                            .text_color(palette.secondary)
                            .child(format!("+{}", rest.len().saturating_sub(2))),
                    ),
            );
        } else {
            for (index, item) in rest.iter().take(3).enumerate() {
                stack = stack.child(self.render_chip(item, positions[index], palette));
            }
        }
        stack.into_any_element()
    }

    fn render_cover(&self, state: &StagingStore, palette: Palette, cx: &Context<Self>) -> AnyElement {
        if state.items.is_empty() {
            v_flex()
                .id("island-cover-empty")
                .w_full()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.add_files(cx)))
                .child(
                    v_flex()
                        .w(px(176.0))
                        .h(px(176.0))
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .rounded(px(12.0))
                        .border_1()
                        .border_dashed()
                        .border_color(palette.border)
                        .child(
                            Icon::new(AppIcon::Plus)
                                .size(px(22.0))
                                .text_color(palette.tertiary),
                        )
                        .child(
                            div()
                                .text_size(px(TEXT_CAPTION))
                                .text_color(palette.secondary)
                                .child("拖入文件"),
                        ),
                )
                .into_any_element()
        } else {
            div()
                .id("island-cover")
                .w_full()
                .items_center()
                .cursor_pointer()
                .flex()
                .justify_center()
                .on_click(cx.listener(|_, _, _, cx| {
                    let store = staging::store(cx);
                    store.update(cx, |store, cx| {
                        store.list_open = true;
                        cx.notify();
                    });
                }))
                .child(self.render_stack(state, palette))
                .into_any_element()
        }
    }

    fn render_name_row(&self, state: &StagingStore, palette: Palette, cx: &Context<Self>) -> AnyElement {
        if self.renaming {
            v_flex()
                .h(px(36.0))
                .items_center()
                .justify_center()
                .child(
                    Input::new(&self.name_input)
                        .aria_label("暂存文件名")
                        .h(px(26.0))
                        .w(px(220.0))
                        .rounded(px(RADIUS_CONTROL)),
                )
                .into_any_element()
        } else {
            h_flex()
                .h(px(28.0))
                .mt(px(8.0))
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .child(
                    div()
                        .id("island-name")
                        .max_w(px(290.0))
                        .truncate()
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .text_size(px(TEXT_TITLE))
                        .font_semibold()
                        .text_color(palette.text)
                        .cursor_pointer()
                        .hover(|this| this.bg(palette.hover))
                        .on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx)))
                        .child(state.archive_name()),
                )
                .child(
                    island_button("island-rename", cx)
                        .size(px(22.0))
                        .icon(Icon::new(AppIcon::Pencil).size(px(13.0)))
                        .accessibility_label("重命名暂存文件")
                        .tooltip("重命名暂存文件")
                        .on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx))),
                )
                .into_any_element()
        }
    }

    fn render_meta_row(&self, state: &StagingStore, palette: Palette, cx: &Context<Self>) -> AnyElement {
        let total = state
            .items
            .iter()
            .map(|item| if item.is_dir { 0 } else { item.size })
            .sum::<u64>();
        let count = state.items.len();
        let meta = if count == 0 {
            "0 项".to_string()
        } else {
            format!("{count} 项 · {}", format_size(total))
        };
        let chevron = if state.list_open {
            AppIcon::ChevronUp
        } else {
            AppIcon::ChevronDown
        };
        h_flex()
            .h(px(22.0))
            .mt(px(2.0))
            .w_full()
            .items_center()
            .justify_center()
            .gap(px(7.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.secondary)
                    .child(meta),
            )
            .child(
                island_button("island-list-toggle", cx)
                    .size(px(20.0))
                    .icon(Icon::new(chevron).size(px(12.0)))
                    .accessibility_label("切换文件列表")
                    .tooltip("切换文件列表")
                    .on_click(cx.listener(|_, _, _, cx| {
                        let store = staging::store(cx);
                        store.update(cx, |store, cx| {
                            if store.items.is_empty() {
                                return;
                            }
                            store.list_open = !store.list_open;
                            cx.notify();
                        });
                    })),
            )
            .child(div().text_size(px(12.0)).text_color(palette.tertiary).child("·"))
            .child(
                div()
                    .id("island-settings")
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(palette.control)
                    .hover(|this| this.opacity(0.75))
                    .on_click(cx.listener(|this, _, _, cx| this.open_app(cx)))
                    .child("设置"),
            )
            .into_any_element()
    }

    fn render_level_row(&self, state: &StagingStore, palette: Palette) -> AnyElement {
        let level = state.level;
        let level_button = kit_button("island-level")
            .compact()
            .rounded_full()
            .label(level.label())
            .dropdown_caret(true)
            .accessibility_label("选择压缩级别")
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                let current = level;
                for option in [
                    CompressionLevel::Store,
                    CompressionLevel::Fast,
                    CompressionLevel::Normal,
                    CompressionLevel::Ultra,
                ] {
                    menu = menu.item(
                        PopupMenuItem::new(option.label())
                            .checked(current == option)
                            .on_click(move |_, _, cx| {
                                let store = staging::store(cx);
                                store.update(cx, |store, cx| {
                                    store.level = option;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        h_flex()
            .mt(px(8.0))
            .pt(px(10.0))
            .w_full()
            .border_t_1()
            .border_color(palette.separator)
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(TEXT_BODY))
                    .font_medium()
                    .text_color(palette.text)
                    .child("压缩级别"),
            )
            .child(level_button)
            .into_any_element()
    }

    fn render_progress(
        &self,
        job: &StagingJob,
        palette: Palette,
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
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(9.0))
            .child(
                div()
                    .max_w(px(320.0))
                    .truncate()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(palette.secondary)
                    .child(current),
            )
            .child(
                div()
                    .text_size(px(26.0))
                    .font_semibold()
                    .text_color(palette.text)
                    .child(format!("{:.0}%", ratio * 100.0)),
            )
            .child(
                div()
                    .w(px(140.0))
                    .h(px(4.0))
                    .rounded_full()
                    .bg(palette.control_track)
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded_full()
                            .bg(palette.control),
                    ),
            )
            .child(
                kit_button("island-cancel-job")
                    .ghost()
                    .compact()
                    .rounded_full()
                    .label("取消")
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
            .h(px(36.0))
            .w_full()
            .px(px(10.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(9.0))
            .bg(palette.hover)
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
                    .text_size(px(12.0))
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
                    island_text_button("island-result-reveal", "显示", cx).on_click(
                        cx.listener(move |this, _, _, _| {
                            this.reveal_result(&reveal_path);
                        }),
                    ),
                )
                .child(
                    island_text_button("island-result-open", "打开", cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.open_result(path.clone(), cx);
                        },
                    )),
                );
        }
        row = row.child(
            island_button("island-result-close", cx)
                .size(px(20.0))
                .icon(Icon::new(AppIcon::X).size(px(10.0)))
                .accessibility_label("关闭结果提示")
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_result(cx))),
        );
        Some(row.into_any_element())
    }

    fn render_title_menu(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        Self::popover_shell(palette, 188.0)
            .child(Self::menu_row(
                "island-title-open",
                "打开 ZipBox 应用",
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.close_menus(cx);
                    this.open_app(cx);
                }),
            ))
            .child(Self::menu_row(
                "island-title-settings",
                "压缩设置…",
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.close_menus(cx);
                    this.open_app(cx);
                }),
            ))
            .child(
                div()
                    .h(px(1.0))
                    .w_full()
                    .my(px(3.0))
                    .mx(px(6.0))
                    .bg(palette.separator),
            )
            .child(Self::menu_row(
                "island-title-clear",
                "清空暂存区",
                true,
                palette,
                cx.listener(|_, _, _, cx| {
                    let store = staging::store(cx);
                    store.update(cx, |store, cx| {
                        store.title_menu = false;
                        store.more_menu = false;
                        if store.items.is_empty() || store.job.is_some() {
                            return;
                        }
                        store.confirm_clear = true;
                        cx.notify();
                    });
                }),
            ))
            .into_any_element()
    }

    fn render_more_menu(&self, palette: Palette, cx: &Context<Self>) -> AnyElement {
        Self::popover_shell(palette, 176.0)
            .child(Self::menu_row(
                "island-more-reveal",
                "打开暂存文件夹",
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.close_menus(cx);
                    this.reveal_staged(cx);
                }),
            ))
            .child(Self::menu_row(
                "island-more-compress",
                "更多压缩选项…",
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.close_menus(cx);
                    this.open_more_compression(cx);
                }),
            ))
            .child(Self::menu_row(
                "island-more-add",
                "添加文件…",
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.close_menus(cx);
                    this.add_files(cx);
                }),
            ))
            .into_any_element()
    }

    fn render_clear_pop(&self, count: usize, palette: Palette, cx: &Context<Self>) -> AnyElement {
        v_flex()
            .w(px(196.0))
            .p(px(10.0))
            .gap(px(9.0))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.popover)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(palette.text)
                    .child(format!("清空全部 {count} 项？")),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(6.0))
                    .child(
                        kit_button("island-clear-cancel")
                            .compact()
                            .rounded_full()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_clear(cx))),
                    )
                    .child(
                        kit_button("island-clear-confirm")
                            .compact()
                            .rounded_full()
                            .label("清空")
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .color(palette.danger)
                                    .foreground(color(0xFFFFFF, 1.0))
                                    .hover(palette.danger.opacity(0.90))
                                    .active(palette.danger.opacity(0.80)),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_close(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_preview(
        &self,
        state: &StagingStore,
        palette: Palette,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let id = state.preview_id?;
        let index = state.items.iter().position(|item| item.id == id)?;
        let item = &state.items[index];
        let count = state.items.len();
        let path_str = item.path.to_string_lossy().into_owned();
        let visual = file_visual_for(&path_str, item.is_dir, palette.accent, palette.dark);
        let tint = if item.is_dir {
            palette.selection_indicator
        } else {
            visual.color
        };
        let thumb = (!item.is_dir && !item.pending && Self::is_thumbnail(&item.path))
            .then(|| item.path.clone());
        let meta = if item.is_dir {
            "文件夹".to_string()
        } else {
            format_size(item.size)
        };
        let body = if let Some(path) = thumb {
            div()
                .size_full()
                .p(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .child(img(path).object_fit(ObjectFit::Contain).size_full())
                .into_any_element()
        } else {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(118.0))
                        .rounded(px(22.0))
                        .bg(palette.hover)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(visual.icon).size(px(56.0)).text_color(tint)),
                )
                .into_any_element()
        };
        let header = h_flex()
            .h(px(40.0))
            .flex_shrink_0()
            .px(px(12.0))
            .gap(px(8.0))
            .items_center()
            .border_b_1()
            .border_color(palette.separator)
            .child(Icon::new(visual.icon).size(px(17.0)).text_color(tint))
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
                            .text_color(palette.text)
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(palette.secondary)
                            .child(meta),
                    ),
            )
            .child(
                island_button("island-preview-close", cx)
                    .size(px(24.0))
                    .icon(Icon::new(AppIcon::X).size(px(12.0)))
                    .accessibility_label("关闭预览")
                    .tooltip("关闭预览")
                    .on_click(cx.listener(|_, _, _, cx| {
                        let store = staging::store(cx);
                        store.update(cx, |store, cx| {
                            store.preview_id = None;
                            cx.notify();
                        });
                    })),
            );
        let footer = h_flex()
            .h(px(36.0))
            .flex_shrink_0()
            .px(px(12.0))
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(palette.separator)
            .child(
                div()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(palette.secondary)
                    .child(format!("{} / {count}", index + 1)),
            )
            .child(
                h_flex()
                    .gap(px(6.0))
                    .child(
                        island_button("island-preview-prev", cx)
                            .size(px(24.0))
                            .icon(Icon::new(AppIcon::ChevronLeft).size(px(12.0)))
                            .disabled(index == 0)
                            .accessibility_label("上一个文件")
                            .on_click(cx.listener(|this, _, _, cx| this.step_preview(-1, cx))),
                    )
                    .child(
                        island_button("island-preview-next", cx)
                            .size(px(24.0))
                            .icon(Icon::new(AppIcon::ChevronRight).size(px(12.0)))
                            .disabled(index + 1 >= count)
                            .accessibility_label("下一个文件")
                            .on_click(cx.listener(|this, _, _, cx| this.step_preview(1, cx))),
                    ),
            );
        let panel = v_flex()
            .id("island-preview-panel")
            .size_full()
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.dialog)
            .border_1()
            .border_color(palette.border)
            .shadow_lg()
            .overflow_hidden()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .child(footer);
        Some(
            div()
                .id("island-preview-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(px(RADIUS_SURFACE))
                .bg(palette.preview_scrim)
                .p(px(12.0))
                .on_click(cx.listener(|_, _, _, cx| {
                    let store = staging::store(cx);
                    store.update(cx, |store, cx| {
                        store.preview_id = None;
                        cx.notify();
                    });
                }))
                .child(panel)
                .into_any_element(),
        )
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
        let pending = state.items.iter().any(|item| item.pending);
        let count = state.items.len();
        let empty = count == 0;
        let enabled = !empty && !busy && !pending;
        let list_open = state.list_open && !empty;
        let alone = cx.windows().len() <= 1;

        let app_icon = div()
            .size(px(24.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .child(img("app-icon.png").size(px(18.0)).rounded(px(5.0)));

        let titlebar = if state.close_confirm {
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
                    kit_button("island-close-cancel")
                        .ghost()
                        .compact()
                        .label("取消")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_clear(cx))),
                )
                .child(
                    kit_button("island-close-confirm")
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
                        .max_w(px(300.0))
                        .truncate()
                        .text_size(px(14.0))
                        .font_medium()
                        .text_color(palette.text)
                        .window_control_area(WindowControlArea::Drag)
                        .child("暂存区"),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(
                    island_icon_button("island-title-menu", AppIcon::Ellipsis, "更多操作", cx)
                        .on_click(cx.listener(|_, _, _, cx| {
                            let store = staging::store(cx);
                            store.update(cx, |store, cx| {
                                store.title_menu = !store.title_menu;
                                store.more_menu = false;
                                store.confirm_clear = false;
                                store.close_confirm = false;
                                cx.notify();
                            });
                        })),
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

        let card_top = h_flex()
            .h(px(28.0))
            .w_full()
            .items_center()
            .child(
                island_icon_button("island-add", AppIcon::Plus, "添加文件…", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.add_files(cx))),
            )
            .child(div().flex_1())
            .child(
                island_icon_button("island-clear", AppIcon::Trash, "清空暂存区", cx)
                    .on_click(cx.listener(|_, _, _, cx| {
                        let store = staging::store(cx);
                        store.update(cx, |store, cx| {
                            if store.items.is_empty() || store.job.is_some() {
                                return;
                            }
                            store.confirm_clear = true;
                            store.close_confirm = false;
                            store.more_menu = false;
                            store.title_menu = false;
                            cx.notify();
                        });
                    })),
            );

        let drag_hint = (motion.attention > 0.0).then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .pt(px(8.0))
                .opacity(motion.attention)
                .child(
                    h_flex()
                        .h(px(26.0))
                        .px(px(10.0))
                        .gap(px(5.0))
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
                                .font_medium()
                                .text_color(palette.control)
                                .child(match state.hint {
                                    Some(HintKind::Internal { count }) => {
                                        format!("松开以继续添加 {count} 项")
                                    }
                                    _ => "松开以加入暂存区".to_string(),
                                }),
                        ),
                )
        });

        let stage_content = if let Some(job) = state.job.as_ref() {
            self.render_progress(job, palette, cx)
        } else if list_open {
            let store_for_rows = store.clone();
            let busy_for_rows = busy;
            v_flex()
                .size_full()
                .px(px(2.0))
                .py(px(2.0))
                .child(
                    uniform_list(
                        "island-rows",
                        count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            let items = &store_for_rows.read(cx).items;
                            range
                                .filter_map(|index| items.get(index))
                                .map(|item| {
                                    div()
                                        .pb(px(1.0))
                                        .child(this.render_item_row(
                                            item,
                                            busy_for_rows,
                                            palette,
                                            cx,
                                        ))
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .size_full(),
                )
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .items_center()
                .child(self.render_cover(state, palette, cx))
                .child(self.render_name_row(state, palette, cx))
                .into_any_element()
        };

        let stage = div()
            .id("island-stage")
            .relative()
            .mt(px(2.0))
            .h(px(STAGE_HEIGHT))
            .w_full()
            .overflow_hidden()
            .opacity(list_alpha)
            .child(stage_content);

        let actions = h_flex()
            .w_full()
            .items_start()
            .child(Self::action_button(
                "island-act-zip",
                "ZIP",
                AppIcon::Package,
                enabled,
                palette,
                cx.listener(|this, _, window, cx| this.start_compression(CreateFormat::Zip, window, cx)),
            ))
            .child(Self::action_button(
                "island-act-7z",
                "7Z",
                AppIcon::FileArchive,
                enabled,
                palette,
                cx.listener(|this, _, window, cx| {
                    this.start_compression(CreateFormat::SevenZ, window, cx)
                }),
            ))
            .child(Self::action_button(
                "island-act-targz",
                "TAR.GZ",
                AppIcon::FileArchive,
                enabled,
                palette,
                cx.listener(|this, _, window, cx| {
                    this.start_compression(CreateFormat::TarGz, window, cx)
                }),
            ))
            .child(Self::action_button(
                "island-act-copy",
                "复制路径",
                AppIcon::Copy,
                enabled,
                palette,
                cx.listener(|this, _, _, cx| this.copy_paths(cx)),
            ))
            .child(Self::action_button(
                "island-act-more",
                "更多",
                AppIcon::Ellipsis,
                !empty && !busy,
                palette,
                cx.listener(|_, _, _, cx| {
                    let store = staging::store(cx);
                    store.update(cx, |store, cx| {
                        store.more_menu = !store.more_menu;
                        store.title_menu = false;
                        store.confirm_clear = false;
                        store.close_confirm = false;
                        cx.notify();
                    });
                }),
            ));

        let result = self.render_result(store, palette, cx);

        let body = v_flex()
            .relative()
            .pt(px(12.0))
            .px(px(16.0))
            .pb(px(16.0))
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .rounded(px(RADIUS_SURFACE))
                    .border_1()
                    .border_color(if self.drop_over {
                        palette.control
                    } else {
                        palette.separator
                    })
                    .bg(if self.drop_over {
                        palette.selected
                    } else {
                        palette.hover
                    })
                    .pt(px(8.0))
                    .px(px(12.0))
                    .pb(px(12.0))
                    .child(card_top)
                    .child(stage)
                    .child(self.render_meta_row(state, palette, cx))
                    .child(self.render_level_row(state, palette))
                    .when_some(drag_hint, |this, hint| this.child(hint)),
            )
            .child(
                div()
                    .h(px(36.0))
                    .mt(px(10.0))
                    .mb(px(8.0))
                    .when_some(result, |this, row| this.child(row)),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .mb(px(8.0))
                    .pl(px(2.0))
                    .text_size(px(TEXT_BODY))
                    .font_medium()
                    .text_color(palette.text)
                    .child("压缩为"),
            )
            .child(actions)
            .when(state.more_menu, |this| {
                this.child(
                    div()
                        .absolute()
                        .bottom(px(MENU_BOTTOM))
                        .right(px(16.0))
                        .child(self.render_more_menu(palette, cx)),
                )
            })
            .when(state.confirm_clear, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(px(48.0))
                        .right(px(28.0))
                        .child(self.render_clear_pop(count, palette, cx)),
                )
            });

        let mut root = v_flex()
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
            .child(body);
        if state.title_menu {
            root = root.child(
                div()
                    .absolute()
                    .top(px(36.0))
                    .right(px(10.0))
                    .child(self.render_title_menu(palette, cx)),
            );
        }
        if let Some(preview) = self.render_preview(state, palette, cx) {
            root = root.child(preview);
        }
        root.into_any_element()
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
                    .on_action(
                        cx.listener(|this, _: &crate::app::EscapeAction, _, cx| {
                            this.handle_escape(cx)
                        }),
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
                        if store.more_menu || store.title_menu || store.confirm_clear {
                            store.more_menu = false;
                            store.title_menu = false;
                            store.confirm_clear = false;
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
