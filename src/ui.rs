use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::spring;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    spinner::Spinner,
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

const POWER_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2v10"/><path d="M18.36 6.64a9 9 0 1 1-12.73 0"/></svg>"#;
const ROW_HEIGHT: f32 = 38.0;
const WINDOW_CAPSULE_RIGHT: f32 = 6.0;
const WINDOW_CAPSULE_WIDTH: f32 = 98.0;
const WINDOW_CAPSULE_TOP: f32 = 4.0;
const WINDOW_CAPSULE_HEIGHT: f32 = 32.0;
const SIDEBAR_WIDTH: f32 = 228.0;
const PREVIEW_WIDTH: f32 = 324.0;

const RADIUS_SURFACE: f32 = 12.0;
const RADIUS_POPOVER: f32 = 10.0;

const MOTION_FADE: Duration = Duration::from_millis(120);
const MOTION_FAST: Duration = Duration::from_millis(160);
const MOTION_STANDARD: Duration = Duration::from_millis(240);
const MOTION_ENTER: Duration = Duration::from_millis(280);

fn ease_enter() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0)
}

fn ease_standard() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.4, 0.0, 0.2, 1.0)
}

fn animate_element<E>(
    animate: bool,
    id: impl Into<ElementId>,
    animation: Animation,
    element: E,
    animator: impl Fn(E, f32) -> E + 'static,
) -> AnyElement
where
    E: IntoElement + 'static,
{
    if animate {
        element
            .with_animation(id, animation, animator)
            .into_any_element()
    } else {
        element.into_any_element()
    }
}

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

fn card_base(palette: Palette) -> Div {
    div()
        .rounded(px(RADIUS_SURFACE))
        .bg(palette.panel)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
}

fn inner_card(palette: Palette) -> Div {
    div()
        .rounded(px(8.0))
        .bg(palette.card)
        .border_1()
        .border_color(palette.border)
}

fn icon_button(id: &'static str, icon: AppIcon, tip: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .compact()
        .icon(Icon::new(icon).size(px(16.0)))
        .tooltip(tip)
}

fn section_title(text: &str, palette: Palette) -> impl IntoElement {
    div()
        .text_size(px(11.0))
        .font_semibold()
        .text_color(palette.tertiary)
        .child(text.to_string())
}

fn tiny_pill(label: &str, bg: Hsla, fg: Hsla) -> impl IntoElement {
    div()
        .h(px(19.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .rounded(px(5.0))
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.0))
        .font_medium()
        .child(label.to_string())
}

fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_selected(selected)
        .h(px(30.0))
        .px(px(11.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(if selected {
            palette.control
        } else {
            palette.border
        })
        .bg(if selected {
            palette.control
        } else {
            palette.hover
        })
        .text_color(if selected {
            palette.control_foreground
        } else {
            palette.text
        })
        .text_size(px(12.0))
        .font_medium()
        .cursor_pointer()
        .hover(move |this| {
            if selected {
                this.bg(palette.control_hover)
            } else {
                this.bg(palette.selected)
            }
        })
        .active(move |this| {
            if selected {
                this.bg(palette.control_active)
            } else {
                this.bg(palette.selected).opacity(0.9)
            }
        })
        .on_click(on_click)
        .child(label)
}

fn switch_thumb_x(
    window: &mut Window,
    cx: &mut App,
    id: &'static str,
    enabled: bool,
) -> Pixels {
    let policy = cx.theme().motion_tokens().spring_control;
    spring(
        (id, "thumb"),
        if enabled { px(16.0) } else { px(0.0) },
        policy,
        window,
        cx,
    )
}

fn switch_control(
    id: &'static str,
    enabled: bool,
    label: &str,
    palette: Palette,
    thumb_x: Pixels,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .role(Role::Button)
        .aria_label(format!(
            "{label}，{}",
            if enabled { "已开启" } else { "已关闭" }
        ))
        .w(px(38.0))
        .h(px(22.0))
        .p(px(2.0))
        .items_center()
        .rounded(px(11.0))
        .bg(if enabled {
            palette.control
        } else {
            color(if palette.dark { 0xFFFFFF } else { 0x000000 }, 0.20)
        })
        .hover(|this| this.opacity(0.92))
        .active(|this| this.opacity(0.84))
        .cursor_pointer()
        .on_click(on_click)
        .child(
            div()
                .ml(thumb_x)
                .size(px(18.0))
                .rounded(px(9.0))
                .bg(color(0xFFFFFF, 1.0)),
        )
}

fn toggle_row(
    thumb_x: Pixels,
    id: &'static str,
    title: &str,
    description: &str,
    enabled: bool,
    palette: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .justify_between()
        .py(px(5.0))
        .child(
            v_flex()
                .flex_1()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_medium()
                        .text_color(palette.text)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.tertiary)
                        .child(description.to_string()),
                ),
        )
        .child(switch_control(id, enabled, title, palette, thumb_x, on_click))
}

fn meta_row(label: &str, value: impl Into<SharedString>, palette: Palette) -> impl IntoElement {
    let value: SharedString = value.into();
    h_flex()
        .w_full()
        .justify_between()
        .gap_3()
        .text_size(px(11.0))
        .child(
            div()
                .flex_shrink_0()
                .text_color(palette.tertiary)
                .child(label.to_string()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(palette.secondary)
                .child(value),
        )
}

fn modal_backdrop() -> Div {
    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(0.0))
}

fn modal_shell(
    palette: Palette,
    animate: bool,
    width: f32,
    viewport_h: Pixels,
    title: &str,
    subtitle: Option<String>,
    body: impl IntoElement,
    footer: impl IntoElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let max_h = (viewport_h - px(76.0)).max(px(300.0));
    let shell = v_flex()
        .w(px(width))
        .max_h(max_h)
        .rounded(px(RADIUS_SURFACE))
        .bg(color(if palette.dark { 0x1B1C22 } else { 0xFFFFFF }, 0.97))
        .border_1()
        .border_color(palette.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            v_flex()
                .gap(px(3.0))
                .px(px(20.0))
                .pt(px(17.0))
                .pb(px(13.0))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(15.0))
                                .font_semibold()
                                .text_color(palette.text)
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .id("modal-close")
                                .role(Role::Button)
                                .aria_label("关闭")
                                .size(px(26.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.0))
                                .hover(|this| this.bg(palette.hover))
                                .active(|this| this.bg(palette.selected))
                                .cursor_pointer()
                                .on_click(on_close)
                                .child(
                                    Icon::new(AppIcon::X)
                                        .size(px(14.0))
                                        .text_color(palette.secondary),
                                ),
                        ),
                )
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(palette.secondary)
                            .child(subtitle),
                    )
                }),
        )
        .child(
            div()
                .id("modal-body")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .px(px(20.0))
                .pb(px(16.0))
                .child(body),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .gap_2()
                .px(px(20.0))
                .py(px(12.0))
                .border_t_1()
                .border_color(palette.separator)
                .bg(color(if palette.dark { 0x000000 } else { 0xFFFFFF }, 0.10))
                .child(footer),
        );
    animate_element(
        animate,
        "modal-shell",
        Animation::new(MOTION_STANDARD).with_easing(ease_enter()),
        shell,
        |this, progress| this.opacity(progress).mt(px(10.0) * (1.0 - progress)),
    )
}

impl Render for ZipBoxApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let mut view = v_flex()
            .id("zipbox-root")
            .key_context("ZipBox")
            .size_full()
            .relative()
            .text_color(palette.text)
            .bg(linear_gradient(
                145.0,
                linear_color_stop(palette.window_top, 0.0),
                linear_color_stop(palette.window_bottom, 1.0),
            ))
            .child(self.render_titlebar(window, cx))
            .child(div().flex_1().min_h_0().child(self.render_main(window, cx)))
            .child(self.render_status_bar(cx));

        if self.job.is_some() {
            view = view.child(self.render_job_card(window, cx));
        }
        if self.toast.is_some() {
            view = view.child(self.render_toast(window, cx));
        }
        if self.hover.is_some() && self.quicklook.is_none() && self.modal.is_none() {
            view = view.child(self.render_hover_preview(window, cx));
        }
        if self.menu.is_some() {
            view = view.child(self.render_context_menu(window, cx));
        }
        if self.quicklook.is_some() {
            view = view.child(self.render_quicklook(window, cx));
        }
        if self.modal.is_some() {
            view = view.child(self.render_modal(window, cx));
        }

        view.on_action(cx.listener(|this, _: &OpenFile, window, cx| this.open_picker(window, cx)))
            .on_action(
                cx.listener(|this, _: &NewArchive, window, cx| this.open_new_archive(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ExtractAction, window, cx| {
                if let Some(tab) = this.active_tab() {
                    let tab_id = tab.id;
                    this.open_extract_dialog(tab_id, None, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TogglePreview, _window, cx| this.toggle_preview(cx)))
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SettingsAction, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if this.modal.is_none() {
                    if let Some(tab) = this.active_tab() {
                        let tab_id = tab.id;
                        this.close_tab(tab_id, window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAllFiles, _window, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &MoveSelectionUp, window, cx| {
                this.move_selection(-1, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveSelectionDown, window, cx| {
                this.move_selection(1, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveSelectionHome, window, cx| {
                this.move_selection_edge(false, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveSelectionEnd, window, cx| {
                this.move_selection_edge(true, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectionUp, window, cx| {
                this.move_selection(-1, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectionDown, window, cx| {
                this.move_selection(1, true, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenSelection, window, cx| {
                    this.open_selected_row(window, cx)
                }),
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
                cx.listener(|this, _: &EscapeAction, window, cx| {
                    this.close_top_overlay(window, cx)
                }),
            )
            .on_action(|_: &QuitZipBox, _window, cx| cx.quit())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.blur_search(window, cx);
                }),
            )
    }
}

impl ZipBoxApp {
    fn render_titlebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let title = self
            .active_tab()
            .map(|tab| tab.title())
            .unwrap_or_else(|| "ZipBox".to_string());
        let has_docs = !self.tabs.is_empty();
        let top_radius = if window.is_fullscreen() || window.is_maximized() {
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
            .bg(linear_gradient(
                180.0,
                linear_color_stop(
                    color(0xFFFFFF, if palette.dark { 0.035 } else { 0.14 }),
                    0.0,
                ),
                linear_color_stop(palette.toolbar, 1.0),
            ))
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
                    .size(px(22.0))
                    .rounded(px(5.5))
                    .flex()
                    .flex_shrink_0()
                    .window_control_area(WindowControlArea::Drag)
                    .items_center()
                    .justify_center()
                    .bg(linear_gradient(
                        145.0,
                        linear_color_stop(palette.accent, 0.0),
                        linear_color_stop(palette.accent_hover, 1.0),
                    ))
                    .child(
                        Icon::new(AppIcon::Archive)
                            .size(px(13.0))
                            .text_color(palette.on_accent),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(px(360.0))
                    .truncate()
                    .text_size(px(13.0))
                    .font_semibold()
                    .text_color(palette.text)
                    .window_control_area(WindowControlArea::Drag)
                    .child(title),
            )
            .when(has_docs, |this| {
                this.child(
                    h_flex()
                        .id("doc-menu-btn")
                        .role(Role::Button)
                        .aria_label("切换打开的压缩包")
                        .h(px(24.0))
                        .gap(px(3.0))
                        .px(px(5.0))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.0))
                        .hover(|this| this.bg(palette.hover))
                        .active(|this| this.bg(palette.selected))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.blur_search(window, cx);
                            if let Some(pos) = event.mouse_position() {
                                this.open_documents_menu(pos, cx);
                            }
                        }))
                        .child(
                            Icon::new(AppIcon::ChevronDown)
                                .size(px(13.0))
                                .text_color(palette.secondary),
                        )
                        .when(self.tabs.len() > 1, |this| {
                            this.child(
                                div()
                                    .text_size(px(10.0))
                                    .font_medium()
                                    .text_color(palette.tertiary)
                                    .child(format!("{}", self.tabs.len())),
                            )
                        }),
                )
            })
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .when(
                self.window_menu_open || self.window_menu_anim > 0.001,
                |this| this.child(self.render_window_controls_capsule(cx)),
            )
            .child(
                h_flex()
                    .id("titlebar-controls")
                    .items_center()
                    .gap(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .when(has_docs, |this| {
                        let search = div()
                            .w(px(250.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(
                                div().w(px(250.0)).child(
                                    Input::new(&self.search_input)
                                        .h(px(28.0))
                                        .cleanable(true)
                                        .prefix(
                                            Icon::new(AppIcon::Search)
                                                .size(px(13.0))
                                                .text_color(palette.tertiary),
                                        ),
                                ),
                            );
                        this.child(animate_element(
                            !cx.reduce_motion(),
                            "title-search",
                            Animation::new(MOTION_FAST).with_easing(ease_enter()),
                            search,
                            |this, t| this.w(px(250.0 * t)).opacity(t),
                        ))
                    })
                    .child(
                        Button::new("title-open")
                            .ghost()
                            .compact()
                            .icon(Icon::new(AppIcon::FolderOpen).size(px(15.0)))
                            .tooltip("打开压缩包  ⌘O")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.blur_search(window, cx);
                                this.open_picker(window, cx);
                            })),
                    )
                    .child(
                        Button::new("title-new")
                            .ghost()
                            .compact()
                            .icon(Icon::new(AppIcon::Plus).size(px(16.0)))
                            .tooltip("新建压缩包  ⌘N")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.blur_search(window, cx);
                                this.open_new_archive(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .bg(palette.separator),
            )
            .child(div().w(px(64.0 * self.window_menu_anim)).flex_shrink_0())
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
                    .bg(color(0xFF5F57, 1.0))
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
                    .on_click(cx.listener(|this, _, _window, cx| {
                        cx.stop_propagation();
                        this.hide_window_menu(cx);
                        cx.quit();
                    }))
                    .child(
                        Icon::default()
                            .data(POWER_ICON_SVG)
                            .size(px(14.0))
                            .text_color(color(0x4C0000, 0.78)),
                    ),
            )
            .when(
                self.window_menu_open || self.window_menu_anim > 0.001,
                |this| this.child(self.render_window_controls_menu(cx)),
            )
    }

    fn render_window_controls_capsule(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        div()
            .id("window-controls-capsule")
            .absolute()
            .top(px(WINDOW_CAPSULE_TOP))
            .right(px(WINDOW_CAPSULE_RIGHT))
            .w(px(WINDOW_CAPSULE_WIDTH))
            .h(px(WINDOW_CAPSULE_HEIGHT))
            .rounded(px(WINDOW_CAPSULE_HEIGHT / 2.0))
            .bg(color(if palette.dark { 0x2A2B30 } else { 0xE9E9EC }, 0.96))
            .border_1()
            .border_color(palette.border)
            .opacity(self.window_menu_anim)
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

    fn render_window_controls_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("window-controls-menu")
            .absolute()
            .top(px(7.0))
            .right(px(42.0))
            .h(px(26.0))
            .gap(px(6.0))
            .items_center()
            .opacity(self.window_menu_anim)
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
                    .bg(color(0xFEBC2E, 1.0))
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
                            .text_color(color(0x5C3A00, 0.78)),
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
                    .bg(color(0x28C840, 1.0))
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
                            .text_color(color(0x004A00, 0.78)),
                    ),
            )
    }

    fn render_main(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_tab = self.active_tab().is_some();
        let show_preview = has_tab && self.settings.show_preview;
        h_flex()
            .size_full()
            .min_h_0()
            .items_stretch()
            .gap(px(10.0))
            .px(px(10.0))
            .pt(px(10.0))
            .pb(px(9.0))
            .child(self.render_sidebar(window, cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .child(self.render_center(window, cx)),
            )
            .when(show_preview, |this| {
                this.child(self.render_preview_panel(window, cx))
            })
    }

    fn render_sidebar(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let shelf_empty = self.shelf.is_empty();
        let shelf_items = self.shelf.len();
        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .gap(px(10.0))
            .pr(px(1.0))
            .child(
                v_flex()
                    .id("file-box")
                    .flex_1()
                    .min_h_0()
                    .gap(px(9.0))
                    .p(px(11.0))
                    .rounded(px(12.0))
                    .bg(palette.sidebar)
                    .border_1()
                    .border_color(palette.border)
                    .on_drop::<ArchiveDragPayload>(cx.listener(
                        |this, payload: &ArchiveDragPayload, window, cx| {
                            this.add_archive_to_shelf_from_payload(payload.clone(), window, cx);
                        },
                    ))
                    .on_drop::<ExternalPaths>(cx.listener(
                        |this, paths: &ExternalPaths, _window, cx| {
                            this.shelf_add_external(paths.paths(), cx);
                        },
                    ))
                    .drag_over::<ArchiveDragPayload>(move |style, _, _, _| {
                        style.bg(palette.accent_soft)
                    })
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(palette.accent_soft))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                Icon::new(AppIcon::Inbox)
                                    .size(px(14.0))
                                    .text_color(palette.accent),
                            )
                            .child(div().text_size(px(12.0)).font_semibold().child("文件盒"))
                            .when(shelf_items > 0, |this| {
                                this.child(tiny_pill(
                                    &format!("{shelf_items}"),
                                    palette.accent_soft,
                                    palette.accent,
                                ))
                            })
                            .child(div().flex_1())
                            .when(!shelf_empty, |this| {
                                this.child(
                                    div()
                                        .id("shelf-clear")
                                        .role(Role::Button)
                                        .aria_label("清空文件盒")
                                        .size(px(24.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(5.0))
                                        .hover(|this| this.bg(palette.hover))
                                        .active(|this| this.bg(palette.selected))
                                        .cursor_pointer()
                                        .on_click(
                                            cx.listener(|this, _, _window, cx| {
                                                this.clear_shelf(cx)
                                            }),
                                        )
                                        .child(
                                            Icon::new(AppIcon::Trash)
                                                .size(px(12.0))
                                                .text_color(palette.tertiary),
                                        ),
                                )
                            }),
                    )
                    .when(shelf_empty, |this| {
                        this.child(
                            v_flex()
                                .flex_1()
                                .min_h(px(96.0))
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap(px(5.0))
                                .rounded(px(9.0))
                                .border_1()
                                .border_dashed()
                                .border_color(palette.border)
                                .bg(color(0xFFFFFF, if palette.dark { 0.02 } else { 0.22 }))
                                .child(
                                    Icon::new(AppIcon::ArchiveRestore)
                                        .size(px(26.0))
                                        .text_color(palette.tertiary),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_medium()
                                        .text_color(palette.secondary)
                                        .child("拖到这里暂存"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(palette.tertiary)
                                        .child("从压缩包拖入，稍后拖出到桌面"),
                                ),
                        )
                    })
                    .when(!shelf_empty, |this| {
                        this.child(
                            v_flex()
                                .id("shelf-items-scroll")
                                .flex_1()
                                .min_h_0()
                                .gap(px(3.0))
                                .overflow_y_scroll()
                                .children(self.shelf.iter().map(|item| {
                                    let item_id = item.id;
                                    let item_clone = item.clone();
                                    h_flex()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "shelf-{}",
                                            item_id
                                        ))))
                                        .h(px(38.0))
                                        .gap(px(7.0))
                                        .px(px(6.0))
                                        .rounded(px(8.0))
                                        .hover(|this| this.bg(palette.hover))
                                        .active(|this| this.bg(palette.selected))
                                        .group("shelf-item")
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(
                                                move |this, event: &MouseDownEvent, window, cx| {
                                                    cx.stop_propagation();
                                                    this.open_shelf_menu(
                                                        item_id,
                                                        event.position,
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            ),
                                        )
                                        .on_drag(
                                            ShelfDragPayload {
                                                path: item.path.clone(),
                                                name: item.name.clone(),
                                                is_dir: item.is_dir,
                                            },
                                            |payload, _, _, cx| {
                                                cx.new(|_| DragGhost {
                                                    label: payload.name.clone(),
                                                    count: 1,
                                                    is_dir: payload.is_dir,
                                                })
                                            },
                                        )
                                        .external_drag_payload(
                                            |payload: &ShelfDragPayload, _, _| {
                                                Some(ExternalDragPayload::Files(
                                                    FileDragPaths::new([(
                                                        payload.path.clone(),
                                                        payload.is_dir,
                                                    )]),
                                                ))
                                            },
                                        )
                                        .child(
                                            div()
                                                .size(px(26.0))
                                                .rounded(px(6.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(if item.is_dir {
                                                    palette.accent_soft
                                                } else {
                                                    palette.hover
                                                })
                                                .child(
                                                    Icon::new(if item.is_dir {
                                                        AppIcon::Folder
                                                    } else {
                                                        AppIcon::File
                                                    })
                                                    .size(px(13.0))
                                                    .text_color(if item.is_dir {
                                                        palette.accent
                                                    } else {
                                                        palette.secondary
                                                    }),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(1.0))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(11.0))
                                                        .font_medium()
                                                        .child(item.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(10.0))
                                                        .text_color(palette.tertiary)
                                                        .child(item.source.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "shelf-remove-{}",
                                                    item_id
                                                ))))
                                                .role(Role::Button)
                                                .aria_label("从文件盒移除")
                                                .size(px(22.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(5.0))
                                                .opacity(0.0)
                                                .hover(|this| this.bg(palette.hover))
                                                .active(|this| this.bg(palette.selected))
                                                .group_hover("shelf-item", |this| this.opacity(1.0))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |this, _, _window, cx| {
                                                        cx.stop_propagation();
                                                        this.remove_shelf_item(item_id, cx);
                                                    },
                                                ))
                                                .child(
                                                    Icon::new(AppIcon::X)
                                                        .size(px(10.0))
                                                        .text_color(palette.tertiary),
                                                ),
                                        )
                                        .child(drag_handle_hint(palette))
                                        .on_click(cx.listener(move |this, _, _window, _cx| {
                                            if let Some(item) =
                                                this.shelf.iter().find(|i| i.id == item_id)
                                            {
                                                reveal_in_file_manager(&item.path);
                                            }
                                            let _ = &item_clone;
                                        }))
                                })),
                        )
                        .child(
                            h_flex()
                                .gap(px(5.0))
                                .child(
                                    Button::new("shelf-export")
                                        .outline()
                                        .small()
                                        .label("导出")
                                        .icon(Icon::new(AppIcon::Download).size(px(12.0)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.shelf_export(window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("shelf-compress")
                                        .ghost()
                                        .small()
                                        .label("压缩")
                                        .icon(Icon::new(AppIcon::Archive).size(px(12.0)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.shelf_new_archive(window, cx)
                                        })),
                                ),
                        )
                    }),
            )
    }

    fn render_center(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let rows = tab.visible.clone();
        let selection = tab.selection.clone();
        let empty = rows.is_empty();
        let search_active = !tab.search.trim().is_empty();
        let compact = self.settings.show_preview && window.viewport_size().width < px(1160.0);
        let nav_id = ElementId::Name(SharedString::from(format!(
            "archive-rows-{}-{}-{}",
            tab_id,
            tab.current_dir,
            tab.stack.len()
        )));
        card_base(palette)
            .flex()
            .flex_col()
            .h_full()
            .on_drop::<ExternalPaths>(cx.listener(
                |this, paths: &ExternalPaths, window, cx| {
                    this.queue_open_paths(paths.paths().to_vec(), window, cx);
                },
            ))
            .child(self.render_toolbar(tab_id, window, cx))
            .child(self.render_column_header(tab_id, compact, cx))
            .child(
                div()
                    .id("archive-list")
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.list_focus)
                    .key_context("FileList")
                    .role(Role::List)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        this.list_focus.focus(window, cx);
                    }))
                    .when(empty, |this| this.child(self.render_empty_folder(tab_id, search_active, cx)))
                    .when(!empty, |this| {
                        let this_handle = cx.entity().downgrade();
                        let palette = self.palette;
                        let rows_for_list = rows.clone();
                        let selection_for_list = selection.clone();
                        let compact_columns = compact;
                        this.child(
                            animate_element(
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
                                                palette.accent_soft,
                                            );
                                            let drag_paths = if selection_for_list.contains(&row.path)
                                            {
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
                                                row.compressed.map(|compressed| {
                                                    format_ratio(row.size, compressed)
                                                })
                                            } else {
                                                None
                                            };
                                            let row_element = h_flex()
                                                .id(ElementId::Name(SharedString::from(format!(
                                                    "row-{}-{}",
                                                    tab_id, index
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
                                                .h(px(ROW_HEIGHT - 2.0))
                                                .my(px(1.0))
                                                .w_full()
                                                .px(px(8.0))
                                                .gap(px(8.0))
                                                .items_center()
                                                .rounded(px(6.0))
                                                .bg(if selected {
                                                    palette.selected
                                                } else {
                                                    color(0x000000, 0.0)
                                                })
                                                .hover(move |this| {
                                                    this.bg(if selected {
                                                        palette.accent_soft_strong
                                                    } else {
                                                        palette.hover
                                                    })
                                                })
                                                .active(move |this| {
                                                    this.bg(if selected {
                                                        palette.accent_soft_strong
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
                                                        this.on_row_mouse_move(
                                                            event.position, &path, cx,
                                                        );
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
                                                    move |payload: &ArchiveDragPayload,
                                                          _window,
                                                          cx| {
                                                        weak_drag_ext
                                                            .update(cx, |this, _cx| {
                                                                this.external_payload_for_drag(payload)
                                                            })
                                                            .ok()
                                                            .flatten()
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .size(px(26.0))
                                                        .flex_shrink_0()
                                                        .rounded(px(6.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .bg(visual.background)
                                                        .child(
                                                            Icon::new(visual.icon)
                                                                .size(px(14.0))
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
                                                                .child(
                                                                    div()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_size(px(12.5))
                                                                        .when(row.is_dir, |this| {
                                                                            this.font_medium()
                                                                        })
                                                                        .child(row.name.clone()),
                                                                )
                                                                .when(row.is_archive, |this| {
                                                                    this.child(tiny_pill(
                                                                        "内部压缩包",
                                                                        palette.hover,
                                                                        palette.tertiary,
                                                                    ))
                                                                }),
                                                        )
                                                        .when_some(
                                                            row.parent_hint.clone().filter(|p| {
                                                                !p.is_empty()
                                                            }),
                                                            |this, parent| {
                                                                this.child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_size(px(10.0))
                                                                        .text_color(palette.tertiary)
                                                                        .child(parent),
                                                                )
                                                            },
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(16.0))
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
                                                        .w(px(80.0))
                                                        .flex_shrink_0()
                                                        .text_right()
                                                        .text_size(px(11.0))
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
                                                            .w(px(76.0))
                                                            .flex_shrink_0()
                                                            .text_right()
                                                            .text_size(px(11.0))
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
                                                        .w(px(108.0))
                                                        .flex_shrink_0()
                                                        .text_right()
                                                        .text_size(px(11.0))
                                                        .text_color(palette.tertiary)
                                                        .child(format_date(row.modified)),
                                                )
                                                .when(!compact_columns, |this| {
                                                    this.child(
                                                        div()
                                                            .w(px(46.0))
                                                            .flex_shrink_0()
                                                            .text_right()
                                                            .text_size(px(11.0))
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
                                                .px(px(6.0))
                                                .child(row_element)
                                                .into_any_element()
                                        })
                                        .collect::<Vec<_>>()
                                },
                                )
                                .h_full()
                                .track_scroll(&tab.scroll),
                                |this, t| this.opacity(0.45 + 0.55 * t).mt(px(4.0) * (1.0 - t)),
                            ),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_welcome(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let content = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(16.0))
            .p(px(32.0))
            .child(
                div()
                    .size(px(86.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(linear_gradient(
                        145.0,
                        linear_color_stop(palette.accent, 0.0),
                        linear_color_stop(palette.accent_hover, 1.0),
                    ))
                    .child(
                        Icon::new(AppIcon::ArchiveRestore)
                            .size(px(42.0))
                            .text_color(palette.on_accent),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(25.0))
                            .font_semibold()
                            .text_color(palette.text)
                            .child("把压缩包拖进来"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(palette.secondary)
                            .child("打开、浏览、预览与解压，一次完成"),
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
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_new_archive(window, cx)
                                }),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(14.0))
                    .pt(px(10.0))
                    .text_size(px(10.5))
                    .text_color(palette.tertiary)
                    .child(hint_item(AppIcon::Search, "⌘F 搜索"))
                    .child(hint_item(AppIcon::Eye, "⌘P 预览栏"))
                    .child(hint_item(AppIcon::Download, "⌘E 解压")),
            );
        animate_element(
            !cx.reduce_motion(),
            "welcome-hero",
            Animation::new(MOTION_ENTER).with_easing(ease_enter()),
            content,
            |this, t| this.opacity(t).mt(px(12.0) * (1.0 - t)),
        )
    }

    fn render_toolbar(
        &self,
        tab_id: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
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
        h_flex()
            .h(px(50.0))
            .flex_shrink_0()
            .items_center()
            .gap(px(6.0))
            .px(px(11.0))
            .border_b_1()
            .border_color(palette.separator)
            .bg(color(0xFFFFFF, if palette.dark { 0.02 } else { 0.14 }))
            .child(
                Button::new("nav-back")
                    .ghost()
                    .compact()
                    .disabled(!can_back)
                    .icon(Icon::new(AppIcon::ChevronLeft).size(px(15.0)))
                    .tooltip("后退")
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_back(tab_id, window, cx)),
                    ),
            )
            .child(
                Button::new("nav-forward")
                    .ghost()
                    .compact()
                    .disabled(!can_forward)
                    .icon(Icon::new(AppIcon::ChevronRight).size(px(15.0)))
                    .tooltip("前进")
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.go_forward(tab_id, window, cx)),
                    ),
            )
            .child(
                Button::new("nav-up")
                    .ghost()
                    .compact()
                    .disabled(!can_up)
                    .icon(Icon::new(AppIcon::ArrowUp).size(px(14.0)))
                    .tooltip("上一级")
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
                        .rounded(px(6.0))
                        .bg(palette.hover)
                        .hover(|this| this.bg(palette.selected))
                        .active(|this| this.bg(palette.accent_soft_strong))
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .font_medium()
                        .text_color(palette.control)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pop_nested_level(tab_id, window, cx)
                        }))
                        .child(Icon::new(AppIcon::ArrowLeft).size(px(11.0)))
                        .child("返回外层"),
                )
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(2.0))
                    .items_center()
                    .when(search_active, |this| {
                        this.child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .px(px(7.0))
                                .h(px(24.0))
                                .rounded(px(6.0))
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
                                let is_last = index == 0 && current_dir.is_empty();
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
                                        .h(px(24.0))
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
                                        .when(!is_root || current_dir.is_empty(), |this| {
                                            this.child(div().truncate().child(label))
                                        })
                                        .when(is_root && !current_dir.is_empty(), |this| {
                                            this.child(
                                                div()
                                                    .truncate()
                                                    .text_color(palette.secondary)
                                                    .child("根目录"),
                                            )
                                        })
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
            .child(
                icon_button("toggle-preview", AppIcon::PanelRight, "显示/隐藏预览  ⌘P")
                    .toggled(self.settings.show_preview)
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_preview(cx))),
            )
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
            .child(
                icon_button("add-files", AppIcon::FolderPlus, "添加文件到压缩包")
                    .disabled(!editable)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.add_files_to_archive(window, cx)),
                    ),
            )
            .child(
                icon_button("more-actions", AppIcon::Ellipsis, "更多").on_click(cx.listener(
                    |this, event: &ClickEvent, _window, cx| {
                        let pos = event
                            .mouse_position()
                            .unwrap_or_else(|| point(px(0.0), px(0.0)));
                        this.open_more_menu(pos, cx);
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
            .h(px(29.0))
            .flex_shrink_0()
            .items_center()
            .mx(px(6.0))
            .px(px(8.0))
            .gap(px(8.0))
            .border_b_1()
            .border_color(palette.separator)
            .text_size(px(11.0))
            .font_semibold()
            .text_color(palette.secondary)
            .child(sort_header(
                "col-name",
                name_label,
                SortKey::Name,
                sort_key,
                sort_asc,
                true,
                0.0,
                palette,
                cx,
            ))
            .child(div().w(px(16.0)))
            .child(sort_header(
                "col-size",
                "大小",
                SortKey::Size,
                sort_key,
                sort_asc,
                false,
                80.0,
                palette,
                cx,
            ))
            .when(!compact, |this| {
                this.child(sort_header(
                    "col-packed",
                    "压缩后",
                    SortKey::Compressed,
                    sort_key,
                    sort_asc,
                    false,
                    76.0,
                    palette,
                    cx,
                ))
            })
            .child(sort_header(
                "col-modified",
                "修改日期",
                SortKey::Modified,
                sort_key,
                sort_asc,
                false,
                108.0,
                palette,
                cx,
            ))
            .when(!compact, |this| {
                this.child(div().w(px(46.0)).text_align(TextAlign::Right).child("比例"))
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
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = self.palette;
        let panel = div()
            .w(px(PREVIEW_WIDTH))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .child(
                v_flex().w(px(PREVIEW_WIDTH)).h_full().child(
                    card_base(palette)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_preview_header(window, cx))
                        .child(self.render_preview_body(window, cx))
                        .child(self.render_preview_footer(window, cx)),
                ),
            );
        animate_element(
            !cx.reduce_motion(),
            "preview-panel",
            Animation::new(MOTION_STANDARD).with_easing(ease_enter()),
            panel,
            |this, t| this.w(px(PREVIEW_WIDTH * t)).opacity(0.45 + 0.55 * t),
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
                        .max_w(px(220.0))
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
                        .text_size(px(10.5))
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
                    .text_size(px(10.5))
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
                        .text_size(px(10.5))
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
                        .text_size(px(10.5))
                        .text_color(palette.tertiary)
                        .child(Spinner::new().color(palette.accent))
                        .child("处理中"),
                )
            })
            .when(active.is_some(), |this| {
                this.child(
                    Button::new("status-reveal")
                        .ghost()
                        .compact()
                        .icon(Icon::new(AppIcon::SquareArrowOutUpRight).size(px(12.0)))
                        .tooltip("在文件管理器中显示")
                        .on_click(cx.listener(|this, _, _window, _cx| {
                            if let Some(tab) = this.active_tab() {
                                reveal_in_file_manager(&tab.archive().display_path);
                            }
                        })),
                )
            })
            .child(
                Button::new("status-settings")
                    .ghost()
                    .compact()
                    .icon(Icon::new(AppIcon::Settings).size(px(13.0)))
                    .tooltip("设置")
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            );
        h_flex()
            .h(px(30.0))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px(px(14.0))
            .gap(px(10.0))
            .border_t_1()
            .border_color(palette.separator)
            .bg(color(0xFFFFFF, if palette.dark { 0.02 } else { 0.10 }))
            .child(left)
            .child(right)
    }
}

fn drag_handle_hint(palette: Palette) -> impl IntoElement {
    div()
        .w(px(8.0))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .opacity(0.45)
        .child(v_flex().gap(px(2.0)).children((0..3).map(|_| {
            div()
                .size(px(2.0))
                .rounded(px(1.0))
                .bg(palette.tertiary)
                .into_any_element()
        })))
}

fn hint_item(icon: AppIcon, text: &str) -> impl IntoElement {
    h_flex()
        .gap(px(4.0))
        .items_center()
        .child(Icon::new(icon).size(px(11.0)))
        .child(text.to_string())
}

fn info_stat(label: &str, value: String, palette: Palette) -> impl IntoElement {
    v_flex()
        .gap(px(1.0))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(palette.tertiary)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(px(11.5))
                .font_semibold()
                .text_color(palette.text)
                .child(value),
        )
}

fn sort_header(
    id: &'static str,
    label: &str,
    key: SortKey,
    current: SortKey,
    asc: bool,
    is_flex: bool,
    width: f32,
    palette: Palette,
    cx: &mut Context<ZipBoxApp>,
) -> impl IntoElement {
    let active = key == current;
    h_flex()
        .id(id)
        .h_full()
        .items_center()
        .gap(px(3.0))
        .when(is_flex, |this| this.flex_1())
        .when(!is_flex, |this| this.w(px(width)).justify_end())
        .cursor_pointer()
        .hover(move |this| this.text_color(palette.secondary))
        .active(move |this| this.text_color(palette.text))
        .on_click(cx.listener(move |this, _, _window, cx| {
            if let Some(tab) = this.active_tab() {
                let tab_id = tab.id;
                this.set_sort(tab_id, key);
                cx.notify();
            }
        }))
        .child(label.to_string())
        .when(active, |this| {
            this.child(
                Icon::new(if asc {
                    AppIcon::ChevronUp
                } else {
                    AppIcon::ChevronDown
                })
                .size(px(11.0))
                .text_color(palette.control),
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
                    div()
                        .id("preview-quicklook")
                        .role(Role::Button)
                        .aria_label("快速预览")
                        .size(px(26.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .hover(|this| this.bg(palette.hover))
                        .active(|this| this.bg(palette.selected))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            let _ = this.quick_look_selected(window, cx);
                        }))
                        .child(
                            Icon::new(AppIcon::Maximize2)
                                .size(px(13.0))
                                .text_color(palette.secondary),
                        ),
                )
            })
            .child(
                div()
                    .id("preview-close")
                    .role(Role::Button)
                    .aria_label("关闭预览栏")
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .hover(|this| this.bg(palette.hover))
                    .active(|this| this.bg(palette.selected))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _window, cx| this.toggle_preview(cx)))
                    .child(
                        Icon::new(AppIcon::X)
                            .size(px(13.0))
                            .text_color(palette.tertiary),
                    ),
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
                        div()
                            .size(px(62.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(palette.accent_soft)
                            .child(
                                Icon::new(AppIcon::FolderOpen)
                                    .size(px(30.0))
                                    .text_color(palette.accent),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(220.0))
                            .truncate()
                            .text_size(px(13.0))
                            .font_semibold()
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
                        .rounded(px(6.0))
                        .bg(color(0x000000, if palette.dark { 0.22 } else { 0.035 }))
                        .p(px(8.0))
                        .child(
                            img(path.clone())
                                .object_fit(ObjectFit::Contain)
                                .w_full()
                                .max_h(px(330.0))
                                .rounded(px(6.0)),
                        ),
                )
                .into_any_element(),
            PreviewPayload::Text {
                content,
                truncated,
                bytes,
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
                    div()
                        .size(px(64.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(color(0xF2993D, 0.14))
                        .child(
                            Icon::new(AppIcon::FileArchive)
                                .size(px(30.0))
                                .text_color(color(0xF2993D, 1.0)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_semibold()
                        .child("内部压缩包"),
                )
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
                div()
                    .size(px(72.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(linear_gradient(
                        145.0,
                        linear_color_stop(palette.accent, 0.18),
                        linear_color_stop(color(0x7B61FF, 0.14), 1.0),
                    ))
                    .child(
                        Icon::new(AppIcon::Archive)
                            .size(px(34.0))
                            .text_color(palette.accent),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .font_semibold()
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
            .bg(color(0xFFFFFF, if palette.dark { 0.018 } else { 0.18 }))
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
                                palette.accent_soft,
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
                    .gap(px(6.0))
                    .p(px(10.0))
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
                                .label("加入文件盒")
                                .icon(Icon::new(AppIcon::Inbox).size(px(12.0)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_preview_to_shelf(window, cx)
                                })),
                        )
                    })
                    .when(entry.is_archive(), |this| {
                        this.child(
                            Button::new("preview-inner")
                                .ghost()
                                .small()
                                .label("浏览内部")
                                .icon(Icon::new(AppIcon::FolderOpen).size(px(12.0)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_folder_for_preview(window, cx)
                                })),
                        )
                    }),
            )
            .child(div().h(px(4.0)))
            .into_any_element()
    }

    fn render_job_card(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let viewport = window.viewport_size();
        let _ = viewport;
        let card = v_flex()
            .absolute()
            .right(px(14.0))
            .bottom(px(38.0))
            .w(px(330.0))
            .gap(px(7.0))
            .p(px(12.0))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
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
                            .font_semibold()
                            .child(job.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(palette.tertiary)
                            .child(if indeterminate {
                                String::new()
                            } else {
                                format!("{percent}%")
                            }),
                    )
                    .child(
                        div()
                            .id("job-cancel")
                            .h(px(20.0))
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .hover(|this| this.bg(palette.hover))
                            .active(|this| this.bg(palette.selected))
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .text_color(palette.secondary)
                            .on_click(cx.listener(|this, _, _window, cx| this.cancel_job(cx)))
                            .child(if job.cancelling {
                                "正在取消…".to_string()
                            } else {
                                "取消".to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .h(px(5.0))
                    .w_full()
                    .rounded(px(3.0))
                    .bg(color(0x000000, if palette.dark { 0.28 } else { 0.06 }))
                    .overflow_hidden()
                    .when(!indeterminate, |this| {
                        this.child(
                            div()
                                .h_full()
                                .w(relative(progress.fraction().max(0.02)))
                                .rounded(px(3.0))
                                .bg(palette.accent),
                        )
                    })
                    .when(indeterminate, |this| {
                        this.child(
                            div()
                                .h_full()
                                .w(px(90.0))
                                .rounded(px(3.0))
                                .bg(palette.accent)
                                .with_animation(
                                    "job-indeterminate",
                                    Animation::new(Duration::from_millis(1100))
                                        .repeat()
                                        .with_easing(ease_in_out),
                                    |this, t| this.ml(px(250.0) * t),
                                ),
                        )
                    }),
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
        let pill = h_flex()
            .max_w(px(520.0))
            .gap(px(8.0))
            .items_center()
            .px(px(13.0))
            .py(px(9.0))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
            .child(Icon::new(icon).size(px(15.0)).text_color(icon_color))
            .child(
                div()
                    .text_size(px(11.5))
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
        let visual = file_visual_for(&hover.path, false, palette.accent, palette.accent_soft);
        let entry = self
            .active_tab()
            .and_then(|tab| tab.archive().entry_by_path(&hover.path).cloned());
        let name = hover
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&hover.path)
            .to_string();
        let mut card = v_flex()
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .gap(px(8.0))
            .p(px(11.0))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .shadow_md()
            .opacity(0.97)
            .child(
                h_flex()
                    .gap(px(7.0))
                    .items_center()
                    .child(
                        div()
                            .size(px(25.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(visual.background)
                            .child(
                                Icon::new(visual.icon)
                                    .size(px(13.0))
                                    .text_color(visual.color),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .font_semibold()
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
                .rounded(px(6.0))
                .bg(color(0x000000, if palette.dark { 0.24 } else { 0.04 }))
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
                    .rounded(px(6.0))
                    .bg(color(0x000000, if palette.dark { 0.14 } else { 0.03 }))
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
                .rounded(px(6.0))
                .bg(color(0x000000, if palette.dark { 0.14 } else { 0.03 }))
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
                .rounded(px(6.0))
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
                .when(!hover.password_needed, |this| {
                    this.child(Spinner::new().color(palette.accent)).child(
                        div()
                            .text_size(px(10.5))
                            .text_color(palette.tertiary)
                            .child("正在载入…"),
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
        let menu_width = 222.0;
        let x = menu
            .pos
            .x
            .min(viewport.width - px(menu_width) - px(10.0))
            .max(px(8.0));
        let y = menu.pos.y.min(viewport.height - px(320.0)).max(px(40.0));
        let kind = menu.kind;
        let target = menu.target_path.clone();
        let mut items: Vec<AnyElement> = Vec::new();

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
                        Some("DBL"),
                        false,
                        true,
                        palette,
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
                    Some("⌘E"),
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, window, cx| this.menu_extract(window, cx)),
                ));
                items.push(context_item(
                    "ctx-shelf",
                    "加入文件盒",
                    AppIcon::Inbox,
                    None,
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, window, cx| this.menu_add_to_shelf(window, cx)),
                ));
                if is_archive {
                    items.push(context_item(
                        "ctx-inner",
                        "打开内部压缩包",
                        AppIcon::FolderOpen,
                        None,
                        false,
                        true,
                        palette,
                        cx.listener(|this, _, window, cx| this.menu_open_nested(window, cx)),
                    ));
                }
                items.push(menu_separator(palette).into_any_element());
                items.push(context_item(
                    "ctx-rename",
                    "重命名…",
                    AppIcon::Pencil,
                    Some("F2"),
                    false,
                    can_edit && row.entry_index.is_some(),
                    palette,
                    cx.listener(|this, _, window, cx| this.menu_rename(window, cx)),
                ));
                items.push(context_item(
                    "ctx-delete",
                    "删除",
                    AppIcon::Trash,
                    Some("Del"),
                    true,
                    can_edit,
                    palette,
                    cx.listener(|this, _, window, cx| this.menu_delete(window, cx)),
                ));
                items.push(menu_separator(palette).into_any_element());
                items.push(context_item(
                    "ctx-copy",
                    "复制路径",
                    AppIcon::Copy,
                    None,
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, _window, cx| this.menu_copy_path(cx)),
                ));
                items.push(context_item(
                    "ctx-reveal",
                    "在文件管理器中显示压缩包",
                    AppIcon::SquareArrowOutUpRight,
                    None,
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, _window, cx| this.menu_reveal_archive(cx)),
                ));
            }
            MenuKind::More => {
                let has_tab = self.active_tab().is_some();
                items.push(context_item(
                    "more-extract-all",
                    "解压全部",
                    AppIcon::Download,
                    Some("⌘E"),
                    false,
                    has_tab,
                    palette,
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
                    false,
                    self.active_tab().map(|tab| tab.editable()).unwrap_or(false),
                    palette,
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.save_archive_as(window, cx);
                    }),
                ));
                items.push(menu_separator(palette).into_any_element());
                items.push(context_item(
                    "more-select-all",
                    "全选",
                    AppIcon::Check,
                    Some("⌘A"),
                    false,
                    has_tab,
                    palette,
                    cx.listener(|this, _, _window, cx| {
                        this.menu = None;
                        this.select_all(cx);
                    }),
                ));
                items.push(context_item(
                    "more-preview",
                    if self.settings.show_preview {
                        "隐藏预览面板"
                    } else {
                        "显示预览面板"
                    },
                    AppIcon::PanelRight,
                    Some("⌘P"),
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, _window, cx| {
                        this.menu = None;
                        this.toggle_preview(cx);
                    }),
                ));
                items.push(context_item(
                    "more-settings",
                    "设置…",
                    AppIcon::Settings,
                    Some("⌘,"),
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.open_settings(window, cx);
                    }),
                ));
            }
            MenuKind::Documents => {
                items.push(
                    div()
                        .px(px(13.0))
                        .pt(px(3.0))
                        .pb(px(5.0))
                        .text_size(px(10.0))
                        .font_semibold()
                        .text_color(palette.tertiary)
                        .child("已打开的压缩包")
                        .into_any_element(),
                );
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
                        false,
                        true,
                        palette,
                        cx.listener(move |this, _, window, cx| {
                            this.menu = None;
                            let _ = this.set_active_tab(index, window, cx);
                        }),
                    ));
                }
                if let Some(tab_id) = self.active_tab().map(|tab| tab.id) {
                    items.push(menu_separator(palette).into_any_element());
                    items.push(context_item(
                        "doc-close",
                        "关闭当前压缩包",
                        AppIcon::X,
                        Some("⌘W"),
                        false,
                        true,
                        palette,
                        cx.listener(move |this, _, window, cx| {
                            this.menu = None;
                            this.close_tab(tab_id, window, cx);
                        }),
                    ));
                }
            }
            MenuKind::Shelf(id) => {
                items.push(context_item(
                    "shelf-reveal",
                    "在文件管理器中显示",
                    AppIcon::SquareArrowOutUpRight,
                    None,
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, _window, cx| this.reveal_shelf_item(cx)),
                ));
                items.push(context_item(
                    "shelf-remove",
                    "从文件盒移除",
                    AppIcon::X,
                    None,
                    false,
                    true,
                    palette,
                    cx.listener(|this, _, _window, cx| this.remove_shelf_from_menu(cx)),
                ));
                let _ = id;
            }
        }

        let panel = v_flex()
            .absolute()
            .left(x)
            .top(y)
            .w(px(menu_width))
            .py(px(5.0))
            .rounded(px(RADIUS_POPOVER))
            .bg(palette.card)
            .border_1()
            .border_color(palette.border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(items);
        div()
            .id("menu-backdrop")
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _window, cx| this.close_menu(cx)),
            )
            .child(animate_element(
                !cx.reduce_motion(),
                "context-menu",
                Animation::new(MOTION_FADE).with_easing(ease_enter()),
                panel,
                |this, t| this.opacity(t).mt(px(4.0) * (1.0 - t)),
            ))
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
        let visual = file_visual_for(&quicklook.path, false, palette.accent, palette.accent_soft);
        let quicklook_encrypted = self
            .tab_by_id(quicklook.tab_id)
            .and_then(|tab| tab.archive().entry_by_path(&quicklook.path).cloned())
            .map(|entry| entry.encrypted)
            .unwrap_or(false);
        let body =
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
                        div()
                            .size(px(92.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(color(0xF2993D, 0.15))
                            .child(
                                Icon::new(AppIcon::FileArchive)
                                    .size(px(48.0))
                                    .text_color(color(0xF2993D, 1.0)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_semibold()
                            .child("内部压缩包"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(palette.tertiary)
                            .child(format!("{}  ·  {}", format.label(), format_size(*size))),
                    )
                    .child(
                        Button::new("quicklook-open-inner")
                            .primary()
                            .label("浏览内部压缩包")
                            .icon(Icon::new(AppIcon::FolderOpen).size(px(14.0)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(quicklook) = this.quicklook.take() {
                                    this.open_nested(quicklook.tab_id, quicklook.path, window, cx);
                                }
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
                                .font_semibold()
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
                        this.child(error_state(error, palette))
                            .when(quicklook_encrypted, |this| {
                                this.child(
                                    Button::new("quicklook-retry-password")
                                        .primary()
                                        .small()
                                        .label("重新输入密码")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.unlock_quicklook(window, cx)
                                        })),
                                )
                            })
                    })
                    .into_any_element(),
            };
        div()
            .id("quicklook-backdrop")
            .track_focus(&self.quicklook_focus)
            .role(Role::Dialog)
            .aria_label("快速预览")
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .bg(color(0x000000, 0.34))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_quick_look(window, cx)),
            )
            .child(animate_element(
                !cx.reduce_motion(),
                "quicklook",
                Animation::new(MOTION_FAST).with_easing(ease_enter()),
                v_flex()
                    .w(width)
                    .h(height)
                    .rounded(px(RADIUS_SURFACE))
                    .bg(palette.card)
                    .border_1()
                    .border_color(palette.border)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                div()
                                    .size(px(30.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(visual.background)
                                    .child(
                                        Icon::new(visual.icon)
                                            .size(px(16.0))
                                            .text_color(visual.color),
                                    ),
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
                                            .font_semibold()
                                            .child(quicklook.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.0))
                                            .text_color(palette.tertiary)
                                            .child(quicklook.path.clone()),
                                    ),
                            )
                            .child(
                                Button::new("quicklook-reveal")
                                    .ghost()
                                    .compact()
                                    .icon(Icon::new(AppIcon::SquareArrowOutUpRight).size(px(14.0)))
                                    .tooltip("显示压缩包位置")
                                    .on_click(cx.listener(|this, _, _window, _cx| {
                                        if let Some(tab) = this.tab_by_id(
                                            this.quicklook.as_ref().map(|q| q.tab_id).unwrap_or(0),
                                        ) {
                                            reveal_in_file_manager(&tab.archive().display_path);
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .id("quicklook-close")
                                    .role(Role::Button)
                                    .aria_label("关闭快速预览")
                                    .size(px(26.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(6.0))
                                    .hover(|this| this.bg(palette.hover))
                                    .active(|this| this.bg(palette.selected))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_quick_look(window, cx)
                                    }))
                                    .child(
                                        Icon::new(AppIcon::X)
                                            .size(px(14.0))
                                            .text_color(palette.secondary),
                                    ),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(body))
                    .child(
                        h_flex()
                            .h(px(40.0))
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .px(px(16.0))
                            .border_t_1()
                            .border_color(palette.separator)
                            .text_size(px(10.5))
                            .text_color(palette.tertiary)
                            .child("双击文件打开快速预览  ·  Esc 关闭")
                            .child(
                                h_flex().gap(px(7.0)).child(
                                    Button::new("quicklook-extract")
                                        .primary()
                                        .small()
                                        .label("解压此文件")
                                        .icon(Icon::new(AppIcon::Download).size(px(12.0)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if let Some(quicklook) = &this.quicklook {
                                                let tab_id = quicklook.tab_id;
                                                let path = quicklook.path.clone();
                                                this.quicklook = None;
                                                this.open_extract_dialog(
                                                    tab_id,
                                                    Some(vec![path]),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })),
                                ),
                            ),
                    ),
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
            Modal::Confirm(modal) => self.render_confirm_modal(modal, viewport.height, window, cx),
            Modal::Settings => self.render_settings_modal(viewport.height, window, cx),
        };
        modal_backdrop()
            .id("modal-backdrop")
            .track_focus(&self.modal_focus)
            .role(Role::Dialog)
            .flex()
            .items_center()
            .justify_center()
            .child(animate_element(
                !cx.reduce_motion(),
                "modal-scrim",
                Animation::new(MOTION_FAST).with_easing(ease_standard()),
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .bg(palette.overlay),
                |this, progress| this.opacity(progress),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
            )
            .child(card)
            .into_any_element()
    }
}

fn error_state(message: String, palette: Palette) -> impl IntoElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .p(px(22.0))
        .child(
            Icon::new(AppIcon::CircleAlert)
                .size(px(28.0))
                .text_color(palette.danger),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(palette.secondary)
                .text_center()
                .child(message),
        )
}

fn text_preview(
    content: &str,
    truncated: bool,
    bytes: u64,
    large: bool,
    palette: Palette,
    mono_font: SharedString,
) -> AnyElement {
    v_flex()
        .id(if large {
            "quicklook-preview"
        } else {
            "text-preview"
        })
        .size_full()
        .overflow_y_scroll()
        .p(if large { px(24.0) } else { px(12.0) })
        .gap(px(4.0))
        .child(
            div()
                .font_family(mono_font)
                .text_size(if large { px(11.5) } else { px(9.5) })
                .line_height(if large { px(18.0) } else { px(14.0) })
                .text_color(palette.secondary)
                .child(content.to_string()),
        )
        .when(truncated, |this| this.child(truncated_hint(bytes, palette)))
        .into_any_element()
}

fn truncated_hint(bytes: u64, palette: Palette) -> impl IntoElement {
    div()
        .pt(px(5.0))
        .text_size(px(10.0))
        .text_color(palette.tertiary)
        .child(format!("预览已截断 · 完整文件 {}", format_size(bytes)))
}

fn menu_separator(palette: Palette) -> impl IntoElement {
    div()
        .h(px(1.0))
        .mx(px(6.0))
        .my(px(3.0))
        .bg(palette.separator)
}

fn context_item(
    id: impl Into<ElementId>,
    label: &str,
    icon: AppIcon,
    shortcut: Option<&'static str>,
    danger: bool,
    enabled: bool,
    palette: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let fg = if !enabled {
        palette.tertiary
    } else if danger {
        palette.danger
    } else {
        palette.text
    };
    let mut item = h_flex()
        .id(id)
        .h(px(28.0))
        .mx(px(5.0))
        .px(px(8.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(6.0))
        .text_size(px(11.5))
        .text_color(fg)
        .when(enabled, |this| {
            this.hover(move |style| {
                if danger {
                    style.bg(color(0xFF3B30, 0.12))
                } else {
                    style.bg(palette.hover)
                }
            })
            .active(move |style| {
                if danger {
                    style.bg(color(0xFF3B30, 0.22))
                } else {
                    style.bg(palette.selected)
                }
            })
            .cursor_pointer()
            .on_click(on_click)
        })
        .child(Icon::new(icon).size(px(13.0)).text_color(if enabled {
            if danger {
                palette.danger
            } else {
                palette.secondary
            }
        } else {
            palette.tertiary
        }))
        .child(div().flex_1().truncate().child(label.to_string()));
    if let Some(shortcut) = shortcut {
        item = item.child(
            div()
                .text_size(px(10.0))
                .text_color(palette.tertiary)
                .child(shortcut.to_string()),
        );
    }
    item.into_any_element()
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
                            v_flex()
                                .h(px(74.0))
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap(px(3.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_dashed()
                                .border_color(palette.border)
                                .bg(color(0x000000, if palette.dark { 0.08 } else { 0.018 }))
                                .child(
                                    Icon::new(AppIcon::Inbox)
                                        .size(px(19.0))
                                        .text_color(palette.tertiary),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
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
                                        .rounded(px(6.0))
                                        .bg(color(0x000000, if palette.dark { 0.08 } else { 0.025 }))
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
                                        .h(px(32.0))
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
                    .gap(px(20.0))
                    .items_start()
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(section_title("格式", palette))
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(chip(
                                        "new-fmt-zip",
                                        CreateFormat::Zip.label(),
                                        modal.format == CreateFormat::Zip,
                                        palette,
                                        cx.listener(|this, _, window, cx| {
                                            this.set_new_archive_format(
                                                CreateFormat::Zip,
                                                window,
                                                cx,
                                            )
                                        }),
                                    ))
                                    .child(chip(
                                        "new-fmt-7z",
                                        CreateFormat::SevenZ.label(),
                                        modal.format == CreateFormat::SevenZ,
                                        palette,
                                        cx.listener(|this, _, window, cx| {
                                            this.set_new_archive_format(
                                                CreateFormat::SevenZ,
                                                window,
                                                cx,
                                            )
                                        }),
                                    ))
                                    .child(chip(
                                        "new-fmt-tgz",
                                        CreateFormat::TarGz.label(),
                                        modal.format == CreateFormat::TarGz,
                                        palette,
                                        cx.listener(|this, _, window, cx| {
                                            this.set_new_archive_format(
                                                CreateFormat::TarGz,
                                                window,
                                                cx,
                                            )
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(6.0))
                            .child(section_title("压缩级别", palette))
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(level_chip(
                                        "level-store",
                                        CompressionLevel::Store,
                                        modal.level,
                                        palette,
                                        cx,
                                    ))
                                    .child(level_chip(
                                        "level-fast",
                                        CompressionLevel::Fast,
                                        modal.level,
                                        palette,
                                        cx,
                                    ))
                                    .child(level_chip(
                                        "level-normal",
                                        CompressionLevel::Normal,
                                        modal.level,
                                        palette,
                                        cx,
                                    ))
                                    .child(level_chip(
                                        "level-ultra",
                                        CompressionLevel::Ultra,
                                        modal.level,
                                        palette,
                                        cx,
                                    )),
                            ),
                    ),
            )
            .when(modal.format == CreateFormat::Zip, |this| {
                this.child(
                    v_flex()
                        .gap(px(6.0))
                        .child(section_title("ZIP 压缩方法", palette))
                        .child(
                            h_flex()
                                .gap(px(5.0))
                                .child(zip_method_chip(
                                    "method-deflate",
                                    ZipMethod::Deflate,
                                    modal.method,
                                    palette,
                                    cx,
                                ))
                                .child(zip_method_chip(
                                    "method-store",
                                    ZipMethod::Store,
                                    modal.method,
                                    palette,
                                    cx,
                                ))
                                .child(zip_method_chip(
                                    "method-zstd",
                                    ZipMethod::Zstd,
                                    modal.method,
                                    palette,
                                    cx,
                                )),
                        ),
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
                                            .h(px(32.0))
                                            .mask_toggle(),
                                    ),
                                )
                                .child(
                                    div().flex_1().child(
                                        Input::new(&modal.password_confirm)
                                            .h(px(32.0))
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
                        .rounded(px(6.0))
                        .bg(color(0x000000, if palette.dark { 0.07 } else { 0.02 }))
                        .p(px(10.0))
                        .child(toggle_row(
                            switch_thumb_x(window, cx, "split-toggle", modal.split_enabled),
                            "split-toggle",
                            "创建分卷压缩包",
                            "拆分为 .001 / .002 分卷，适合网盘与 U 盘",
                            modal.split_enabled,
                            palette,
                            cx.listener(|this, _, _window, cx| {
                                if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                    modal.split_enabled = !modal.split_enabled;
                                    modal.error = None;
                                }
                                cx.notify();
                            }),
                        ))
                        .when(modal.split_enabled, |this| {
                            this.child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(split_chip(
                                        "split-100",
                                        0,
                                        "100 MB",
                                        modal.split_preset,
                                        palette,
                                        cx,
                                    ))
                                    .child(split_chip(
                                        "split-700",
                                        1,
                                        "700 MB",
                                        modal.split_preset,
                                        palette,
                                        cx,
                                    ))
                                    .child(split_chip(
                                        "split-1g",
                                        2,
                                        "1 GB",
                                        modal.split_preset,
                                        palette,
                                        cx,
                                    ))
                                    .child(split_chip(
                                        "split-custom",
                                        3,
                                        "自定义",
                                        modal.split_preset,
                                        palette,
                                        cx,
                                    ))
                                    .when(modal.split_preset == 3, |this| {
                                        this.child(
                                            div().w(px(104.0)).child(
                                                Input::new(&modal.split_custom)
                                                    .h(px(30.0))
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
                        switch_thumb_x(window, cx, "opt-hidden", modal.include_hidden),
                        "opt-hidden",
                        "包含隐藏文件",
                        "包括以点开头的文件和文件夹",
                        modal.include_hidden,
                        palette,
                        cx.listener(|this, _, _window, cx| {
                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                modal.include_hidden = !modal.include_hidden;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(toggle_row(
                        switch_thumb_x(window, cx, "opt-junk", modal.exclude_junk),
                        "opt-junk",
                        "排除系统垃圾文件",
                        "忽略 .DS_Store、Thumbs.db、__MACOSX",
                        modal.exclude_junk,
                        palette,
                        cx.listener(|this, _, _window, cx| {
                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                modal.exclude_junk = !modal.exclude_junk;
                            }
                            cx.notify();
                        }),
                    ))
                    .child(toggle_row(
                        switch_thumb_x(window, cx, "opt-open-after", modal.open_after),
                        "opt-open-after",
                        "创建后打开",
                        "完成压缩后在新标签页中浏览",
                        modal.open_after,
                        palette,
                        cx.listener(|this, _, _window, cx| {
                            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                                modal.open_after = !modal.open_after;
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
            620.0,
            viewport_h,
            "新建压缩包",
            Some("支持 ZIP、7Z 与 TAR.GZ".to_string()),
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
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .child(chip(
                                "scope-all",
                                format!("全部 {}", archive.file_count()),
                                !modal.scope_selected,
                                palette,
                                cx.listener(|this, _, _window, cx| {
                                    if let Some(Modal::Extract(modal)) = &mut this.modal {
                                        modal.scope_selected = false;
                                    }
                                    cx.notify();
                                }),
                            ))
                            .when(selected_count > 0, |this| {
                                this.child(chip(
                                    "scope-selected",
                                    format!("选中的 {selected_count} 项"),
                                    modal.scope_selected,
                                    palette,
                                    cx.listener(|this, _, _window, cx| {
                                        if let Some(Modal::Extract(modal)) = &mut this.modal {
                                            modal.scope_selected = true;
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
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
                                div()
                                    .flex_1()
                                    .child(Input::new(&modal.dest).h(px(32.0)).cleanable(false)),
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
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .child(overwrite_chip(
                                "overwrite-replace",
                                OverwriteMode::Overwrite,
                                "覆盖",
                                modal.overwrite,
                                palette,
                                cx,
                            ))
                            .child(overwrite_chip(
                                "overwrite-skip",
                                OverwriteMode::Skip,
                                "跳过",
                                modal.overwrite,
                                palette,
                                cx,
                            ))
                            .child(overwrite_chip(
                                "overwrite-rename",
                                OverwriteMode::Rename,
                                "自动重命名",
                                modal.overwrite,
                                palette,
                                cx,
                            )),
                    ),
            )
            .when_some(modal.password.as_ref(), |this, password| {
                this.child(
                    v_flex()
                        .gap(px(6.0))
                        .child(section_title("密码", palette))
                        .child(Input::new(password).h(px(32.0)).mask_toggle()),
                )
            })
            .child(toggle_row(
                switch_thumb_x(window, cx, "extract-open-after", modal.open_after),
                "extract-open-after",
                "完成后打开文件夹",
                "解压完成后显示所在文件夹",
                modal.open_after,
                palette,
                cx.listener(|this, _, _window, cx| {
                    if let Some(Modal::Extract(modal)) = &mut this.modal {
                        modal.open_after = !modal.open_after;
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
            510.0,
            viewport_h,
            "解压",
            Some(format!("来自 {}", archive.display_name)),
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
                    .rounded(px(6.0))
                    .bg(color(0xFFD60A, 0.10))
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
            .child(Input::new(&modal.input).h(px(34.0)).mask_toggle())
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
            420.0,
            viewport_h,
            "输入密码",
            Some("密码仅保存在本次会话中".to_string()),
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
            .child(Input::new(&modal.input).h(px(34.0)))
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
            440.0,
            viewport_h,
            "重命名",
            None,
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
                div()
                    .size(px(38.0))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(color(
                        if palette.dark { 0xFFFFFF } else { 0x000000 },
                        if palette.dark { 0.12 } else { 0.06 },
                    ))
                    .child(
                        Icon::new(if modal.danger {
                            AppIcon::Trash
                        } else {
                            AppIcon::Info
                        })
                        .size(px(19.0))
                        .text_color(tone),
                    ),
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
            430.0,
            viewport_h,
            &modal.title,
            None,
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }

    fn render_settings_modal(
        &self,
        viewport_h: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let body = v_flex()
            .gap(px(17.0))
            .pt(px(3.0))
            .child(
                v_flex()
                    .gap(px(7.0))
                    .child(section_title("外观", palette))
                    .child(
                        h_flex()
                            .gap(px(5.0))
                            .child(chip(
                                "theme-system",
                                "跟随系统",
                                self.settings.appearance == AppearanceMode::System,
                                palette,
                                cx.listener(|this, _, window, cx| {
                                    this.set_appearance(AppearanceMode::System, window, cx)
                                }),
                            ))
                            .child(chip(
                                "theme-light",
                                "浅色",
                                self.settings.appearance == AppearanceMode::Light,
                                palette,
                                cx.listener(|this, _, window, cx| {
                                    this.set_appearance(AppearanceMode::Light, window, cx)
                                }),
                            ))
                            .child(chip(
                                "theme-dark",
                                "深色",
                                self.settings.appearance == AppearanceMode::Dark,
                                palette,
                                cx.listener(|this, _, window, cx| {
                                    this.set_appearance(AppearanceMode::Dark, window, cx)
                                }),
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(2.0))
                    .child(section_title("交互", palette))
                    .child(toggle_row(
                        switch_thumb_x(window, cx, "setting-hover", self.settings.hover_preview),
                        "setting-hover",
                        "悬浮预览",
                        "鼠标停留时显示文件预览",
                        self.settings.hover_preview,
                        palette,
                        cx.listener(|this, _, _window, cx| {
                            this.settings.hover_preview = !this.settings.hover_preview;
                            this.settings.save();
                            cx.notify();
                        }),
                    ))
                    .child(toggle_row(
                        switch_thumb_x(window, cx, "setting-preview-pane", self.settings.show_preview),
                        "setting-preview-pane",
                        "显示预览侧栏",
                        "在右侧显示所选文件的内容",
                        self.settings.show_preview,
                        palette,
                        cx.listener(|this, _, _window, cx| this.toggle_preview(cx)),
                    )),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(section_title("关于", palette))
                    .child(
                    inner_card(palette)
                        .p(px(11.0))
                        .gap(px(5.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(28.0))
                                        .rounded(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(linear_gradient(
                                            145.0,
                                            linear_color_stop(palette.accent, 1.0),
                                            linear_color_stop(color(0x7B61FF, 1.0), 1.0),
                                        ))
                                        .child(
                                            Icon::new(AppIcon::Archive)
                                                .size(px(15.0))
                                                .text_color(palette.on_accent),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(0.5))
                                        .child(
                                            div().text_size(px(12.5)).font_semibold().child(
                                                format!("ZipBox {}", env!("CARGO_PKG_VERSION")),
                                            ),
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
        let footer = h_flex().w_full().justify_end().child(
            Button::new("settings-done")
                .primary()
                .label("完成")
                .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
        );
        modal_shell(
            palette,
            !cx.reduce_motion(),
            560.0,
            viewport_h,
            "设置",
            None,
            body,
            footer,
            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
        )
        .into_any_element()
    }
}

fn level_chip(
    id: &'static str,
    level: CompressionLevel,
    current: CompressionLevel,
    palette: Palette,
    cx: &mut Context<ZipBoxApp>,
) -> AnyElement {
    chip(
        id,
        level.label(),
        level == current,
        palette,
        cx.listener(move |this, _, _window, cx| {
            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                modal.level = level;
                modal.error = None;
            }
            cx.notify();
        }),
    )
    .into_any_element()
}

fn zip_method_chip(
    id: &'static str,
    method: ZipMethod,
    current: ZipMethod,
    palette: Palette,
    cx: &mut Context<ZipBoxApp>,
) -> AnyElement {
    chip(
        id,
        method.label(),
        method == current,
        palette,
        cx.listener(move |this, _, _window, cx| {
            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                modal.method = method;
                modal.error = None;
            }
            cx.notify();
        }),
    )
    .into_any_element()
}

fn overwrite_chip(
    id: &'static str,
    mode: OverwriteMode,
    label: &'static str,
    current: OverwriteMode,
    palette: Palette,
    cx: &mut Context<ZipBoxApp>,
) -> AnyElement {
    chip(
        id,
        label,
        mode == current,
        palette,
        cx.listener(move |this, _, _window, cx| {
            if let Some(Modal::Extract(modal)) = &mut this.modal {
                modal.overwrite = mode;
            }
            cx.notify();
        }),
    )
    .into_any_element()
}

fn split_chip(
    id: &'static str,
    preset: usize,
    label: &'static str,
    current: usize,
    palette: Palette,
    cx: &mut Context<ZipBoxApp>,
) -> AnyElement {
    chip(
        id,
        label,
        preset == current,
        palette,
        cx.listener(move |this, _, _window, cx| {
            if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                modal.split_preset = preset;
                modal.error = None;
            }
            cx.notify();
        }),
    )
    .into_any_element()
}
