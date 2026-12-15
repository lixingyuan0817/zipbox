use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use gpui_kit::StatefulInteractiveElement;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{A11yDisabledExt as _, Radio, RadioGroup, animation::cubic_bezier, spring};
use gpui_kit::component::{
    Disableable as _, Icon, StyledExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{POWER_ICON_SVG, TITLEBAR_HEIGHT};
use crate::app::{RowData, ZipBoxApp};
use crate::theme::{
    LEADING_CAPTION, MOTION_SNAPPY, Palette, TEXT_BODY, TEXT_CAPTION, morph_spring,
};
pub(super) use crate::theme::{RADIUS_CONTROL, RADIUS_INNER, RADIUS_POPOVER, RADIUS_SURFACE};
use crate::util::{color, search_highlight_ranges};

const WINDOW_CAPSULE_RIGHT: f32 = 6.0;
const WINDOW_CAPSULE_WIDTH: f32 = 98.0;
const WINDOW_CAPSULE_HEIGHT: f32 = 32.0;
const WINDOW_CAPSULE_BORDER: f32 = 1.0;
const WINDOW_CAPSULE_GAP: f32 = 6.0;
const WINDOW_BUTTON_SIZE: f32 = 26.0;
pub(super) const TITLEBAR_RIGHT_PADDING: f32 = 10.0;

fn window_capsule_top(app: &ZipBoxApp) -> Pixels {
    let separator_height = if app.active_tab().is_none() { 1.0 } else { 0.0 };
    px((TITLEBAR_HEIGHT - separator_height - WINDOW_CAPSULE_HEIGHT) / 2.0)
}

pub(crate) fn pointer_over_window_controls(app: &ZipBoxApp, window: &Window) -> bool {
    let position = window.mouse_position();
    let window_width = window.viewport_size().width;
    let left_edge = window_width - px(WINDOW_CAPSULE_WIDTH + WINDOW_CAPSULE_RIGHT);
    let right_edge = window_width - px(WINDOW_CAPSULE_RIGHT);
    let top = window_capsule_top(app);
    position.x >= left_edge
        && position.x <= right_edge
        && position.y >= top
        && position.y <= top + px(WINDOW_CAPSULE_HEIGHT)
}

pub(super) fn window_controls(
    app: &ZipBoxApp,
    progress: f32,
    expanded: bool,
    focused: Option<usize>,
    window: &Window,
    cx: &mut Context<ZipBoxApp>,
) -> impl IntoElement {
    let palette = app.palette;
    let handles = &app.window_control_focus;
    let tab_stop = if expanded { focused.unwrap_or(2) } else { 2 };
    let control = |index: usize, id, label, icon: Icon| {
        kit_button(id)
            .ghost()
            .size(px(WINDOW_BUTTON_SIZE))
            .rounded_full()
            .icon(icon)
            .accessibility_label(label)
            .tooltip(label)
            .track_focus(&handles[index])
            .tab_stop(index == tab_stop)
    };
    let minimize = control(
        0,
        "window-minimize",
        zipbox_i18n::tr("最小化窗口"),
        Icon::new(AppIcon::Minus),
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.hide_window_menu(cx);
        window.minimize_window();
    }));
    let (zoom_label, zoom_icon) = if window.is_maximized() {
        (zipbox_i18n::tr("还原窗口"), AppIcon::Minimize2)
    } else {
        (zipbox_i18n::tr("最大化窗口"), AppIcon::Maximize2)
    };
    let maximize = control(1, "window-maximize", zoom_label, Icon::new(zoom_icon)).on_click(
        cx.listener(|this, _, window, cx| {
            this.hide_window_menu(cx);
            window.zoom_window();
        }),
    );
    let close = control(
        2,
        "window-close",
        zipbox_i18n::tr("关闭窗口"),
        Icon::default().data(POWER_ICON_SVG),
    )
    .tooltip(zipbox_i18n::tr("关闭窗口。方向键可切换窗口控件"))
    .custom(
        ButtonCustomVariant::new(cx)
            .color(palette.danger)
            .foreground(palette.error_text)
            .hover(palette.danger.opacity(0.24))
            .active(palette.danger.opacity(0.35)),
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.hide_window_menu(cx);
        window.remove_window();
    }));
    h_flex()
        .id("window-controls")
        .role(Role::Toolbar)
        .aria_label(zipbox_i18n::tr("窗口控制，使用左右方向键切换"))
        .relative()
        .h_full()
        .flex_shrink_0()
        .items_center()
        .on_hover(cx.listener(|this, hovered, window, cx| {
            if *hovered {
                this.show_window_menu(window, cx);
            } else if !pointer_over_window_controls(this, window) {
                this.schedule_window_menu_close(cx);
            }
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let handles = &this.window_control_focus;
            let Some(current) = handles.iter().position(|handle| handle.is_focused(window)) else {
                return;
            };
            let next = match event.keystroke.key.as_str() {
                "left" => (current + handles.len() - 1) % handles.len(),
                "right" => (current + 1) % handles.len(),
                "home" => 0,
                "end" => handles.len() - 1,
                _ => return,
            };
            handles[next].focus(window, cx);
            window.prevent_default();
            cx.stop_propagation();
        }))
        .when(expanded || progress > 0.002, |this| {
            this.child(
                div()
                    .absolute()
                    .top(window_capsule_top(app))
                    .right(px(WINDOW_CAPSULE_RIGHT - TITLEBAR_RIGHT_PADDING))
                    .w(px(WINDOW_CAPSULE_HEIGHT
                        + (WINDOW_CAPSULE_WIDTH - WINDOW_CAPSULE_HEIGHT)
                            * progress))
                    .h(px(WINDOW_CAPSULE_HEIGHT))
                    .rounded(px(WINDOW_CAPSULE_HEIGHT / 2.0))
                    .bg(palette.popover)
                    .border_1()
                    .border_color(palette.border)
                    .overflow_hidden()
                    .opacity((progress * 5.0).min(1.0))
                    .child(
                        h_flex()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            // 右侧偏移从胶囊边框内侧计算。
                            .right(px(TITLEBAR_RIGHT_PADDING - WINDOW_CAPSULE_RIGHT
                                + WINDOW_BUTTON_SIZE
                                + WINDOW_CAPSULE_GAP
                                - WINDOW_CAPSULE_BORDER))
                            .gap(px(WINDOW_CAPSULE_GAP))
                            .items_center()
                            .child(minimize.disabled(!expanded))
                            .child(maximize.disabled(!expanded)),
                    ),
            )
        })
        .child(div().w(px(64.0 * progress)).flex_shrink_0())
        .child(close)
}

pub(super) fn archive_search_labels(
    row: &RowData,
    lowercase_query: &str,
    palette: Palette,
    on_accent: bool,
) -> (StyledText, Option<StyledText>) {
    let mut name = StyledText::new(row.name.clone());
    let parent = row.parent_hint.as_ref().filter(|path| !path.is_empty());
    let ranges = search_highlight_ranges(&row.path, lowercase_query);
    if ranges.is_empty() {
        return (name, parent.map(|path| StyledText::new(path.clone())));
    }
    let highlight = HighlightStyle {
        color: Some(if on_accent {
            palette.control_foreground
        } else {
            palette.text
        }),
        background_color: Some(if on_accent {
            palette.control_active
        } else {
            palette.search_highlight
        }),
        ..Default::default()
    };
    let name_start = row.path.len() - row.name.len();
    name = name.with_highlights(ranges.iter().filter(|range| range.end > name_start).map(
        |range| {
            (
                range.start.saturating_sub(name_start)..range.end - name_start,
                highlight,
            )
        },
    ));
    let parent = parent.map(|path| {
        StyledText::new(path.clone()).with_highlights(
            ranges
                .into_iter()
                .filter(|range| range.start < path.len())
                .map(|range| (range.start..range.end.min(path.len()), highlight)),
        )
    });
    (name, parent)
}

pub(super) fn tabular_numbers() -> FontFeatures {
    static FEATURES: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    FEATURES.clone()
}

pub(super) const MOTION_FADE: Duration = Duration::from_millis(120);
pub(super) const MOTION_FAST: Duration = Duration::from_millis(160);
pub(super) const MOTION_EXIT: Duration = Duration::from_millis(180);
pub(super) const MOTION_STANDARD: Duration = Duration::from_millis(240);

pub(super) fn ease_enter() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.16, 1.0, 0.3, 1.0)
}

pub(super) fn ease_standard() -> impl Fn(f32) -> f32 {
    cubic_bezier(0.4, 0.0, 0.2, 1.0)
}

pub(super) fn animate_element<E>(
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

pub(super) fn popover_surface(palette: Palette) -> Div {
    div()
        .rounded(px(RADIUS_POPOVER))
        .bg(palette.popover)
        .border_1()
        .border_color(palette.border)
        .shadow_md()
}

pub(super) fn dialog_surface(palette: Palette) -> Div {
    div()
        .rounded(px(RADIUS_SURFACE))
        .bg(palette.dialog)
        .border_1()
        .border_color(palette.border)
        .shadow_lg()
}

pub(super) fn primary_shortcut(key: &str) -> String {
    let modifier = crate::platform::PRIMARY_SHORTCUT_MODIFIER;
    format!("{modifier}{key}")
}

pub(super) fn kit_button(id: impl Into<ElementId>) -> Button {
    let mut button = Button::new(id).rounded_full();
    button.style().press_scale = Some((0.97, MOTION_SNAPPY));
    button
}

pub(super) fn icon_button(id: &'static str, icon: AppIcon, tip: impl Into<SharedString>) -> Button {
    let tip = tip.into();
    kit_button(id)
        .ghost()
        .compact()
        .size(px(28.0))
        .rounded_full()
        .icon(Icon::new(icon).size(px(16.0)))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

pub(super) fn section_title(text: &str, palette: Palette) -> impl IntoElement {
    div()
        .text_size(px(TEXT_BODY))
        .font_medium()
        .text_color(palette.text)
        .child(text.to_owned())
}

pub(super) fn form_input(
    input: &Entity<InputState>,
    label: &str,
    error: Option<&str>,
    palette: Palette,
) -> Input {
    Input::new(input)
        .h(px(30.0))
        .rounded_full()
        .bg(palette.background)
        .text_size(px(TEXT_BODY))
        .aria_label(match error {
            Some(message) => zipbox_i18n::tf(
                "{}，错误：{}",
                &[&(label).to_string()[..], &(message).to_string()[..]],
            ),
            None => label.to_owned(),
        })
        .when(error.is_some(), |this| {
            this.border_color(palette.error_text)
        })
}

pub(super) fn form_message(message: &str, color: Hsla) -> Div {
    div()
        .text_size(px(TEXT_CAPTION))
        .line_height(px(LEADING_CAPTION))
        .text_color(color)
        .child(message.to_owned())
}

pub(super) fn field_error(id: &'static str, message: &str, palette: Palette) -> impl IntoElement {
    form_message(message, palette.error_text)
        .id(id)
        .aria_label(message.to_owned())
        .role(Role::Alert)
}

pub(super) fn settings_section<E: IntoElement>(
    title: &str,
    body: E,
    palette: Palette,
) -> impl IntoElement {
    v_flex()
        .gap(px(7.0))
        .child(
            div()
                .px(px(4.0))
                .text_size(px(12.0))
                .font_medium()
                .text_color(palette.secondary)
                .child(title.to_owned()),
        )
        .child(
            div()
                .rounded(px(RADIUS_SURFACE))
                .border_1()
                .border_color(palette.separator)
                .bg(palette.card)
                .shadow_sm()
                .overflow_hidden()
                .child(div().px(px(16.0)).py(px(12.0)).child(body)),
        )
}

pub(super) struct ChoiceGroupSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub segment_width: f32,
}

pub(super) fn choice_group<T: Copy + PartialEq + 'static, L: Into<SharedString>>(
    spec: ChoiceGroupSpec,
    options: impl IntoIterator<Item = (&'static str, T, L)>,
    current: T,
    palette: Palette,
    on_change: impl Fn(&T, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> RadioGroup {
    let ChoiceGroupSpec {
        id,
        label,
        segment_width,
    } = spec;
    let options = options.into_iter().collect::<Vec<_>>();
    let count = options.len();
    let selected = options
        .iter()
        .position(|(_, value, _)| *value == current)
        .unwrap_or(0);
    let width = px(segment_width);
    let height = px(26.0);
    let inset = px(2.0);
    let offset = spring(
        (id, "selection"),
        width * selected as f32,
        morph_spring(),
        window,
        cx,
    )
    .clamp(Pixels::ZERO, width * count.saturating_sub(1) as f32);
    let on_change = Rc::new(on_change);
    RadioGroup::new(id)
        .axis(Axis::Horizontal)
        .aria_label(label.to_owned())
        .flex()
        .items_center()
        .relative()
        .flex_shrink_0()
        .w(width * count as f32 + inset * 2.0)
        .p(inset)
        .rounded_full()
        .bg(palette.hover)
        .child(
            div()
                .absolute()
                .top(inset)
                .left(inset + offset)
                .w(width)
                .h(height)
                .rounded_full()
                .bg(if palette.dark {
                    color(0x4A4A4C, 1.0)
                } else {
                    palette.popover
                })
                .border_1()
                .border_color(palette.separator)
                .shadow_xs(),
        )
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (id, value, label))| {
                    let label = label.into();
                    let checked = value == current;
                    let on_change = on_change.clone();
                    Radio::new(id)
                        .checked(checked)
                        .set_position(index + 1, count)
                        .accessibility_label(label.clone())
                        .w(width)
                        .h(height)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(transparent_black())
                        .text_size(px(12.0))
                        .font_medium()
                        .text_color(if checked {
                            palette.text
                        } else {
                            palette.secondary
                        })
                        .cursor_pointer()
                        .when(!checked, |this| {
                            this.hover(move |style| style.bg(palette.accent_soft_strong))
                        })
                        .active(move |style| style.bg(palette.selected))
                        .focus_visible(move |style| style.bg(palette.hover))
                        .on_change(move |_, _, window, cx| on_change(&value, window, cx))
                        .child(label)
                }),
        )
}

pub(super) fn toggle_row(
    id: &'static str,
    title: &str,
    description: &str,
    enabled: bool,
    disabled: bool,
    palette: Palette,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .justify_between()
        .py(px(8.0))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_medium()
                        .text_color(palette.text)
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(TEXT_CAPTION))
                        .line_height(px(LEADING_CAPTION))
                        .text_color(palette.secondary)
                        .child(description.to_string()),
                ),
        )
        .child(
            Switch::new(id)
                .flex_shrink_0()
                .checked(enabled)
                .disabled(disabled)
                .accessibility_label(format!("{title}，{description}"))
                .on_change(on_change),
        )
}

pub(super) fn modal_backdrop() -> Div {
    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(0.0))
}

pub(super) struct DialogSpec<'a> {
    pub(super) width: f32,
    pub(super) title: &'a str,
    pub(super) subtitle: Option<String>,
}

pub(super) fn modal_shell(
    palette: Palette,
    animate: bool,
    viewport_h: Pixels,
    spec: DialogSpec<'_>,
    body: impl IntoElement,
    footer: impl IntoElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let DialogSpec {
        width,
        title,
        subtitle,
    } = spec;
    let max_h = (viewport_h - px(76.0)).max(px(300.0));
    let shell = dialog_surface(palette)
        .v_flex()
        .w(px(width))
        .max_h(max_h)
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            v_flex()
                .flex_shrink_0()
                .gap(px(4.0))
                .px(px(20.0))
                .pt(px(18.0))
                .pb(px(14.0))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(16.0))
                                .font_medium()
                                .text_color(palette.text)
                                .child(title.to_string()),
                        )
                        .child(
                            icon_button("modal-close", AppIcon::X, zipbox_i18n::tr("关闭对话框"))
                                .on_click(on_close),
                        ),
                )
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .line_height(px(LEADING_CAPTION))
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
                .pb(px(18.0))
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

pub(super) fn error_state(message: String, palette: Palette) -> impl IntoElement {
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

type MenuClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(super) enum MenuRow {
    Action {
        id: ElementId,
        label: String,
        icon: AppIcon,
        shortcut: Option<String>,
        state: MenuItemState,
        on_click: MenuClick,
    },
    Decoration {
        height: Pixels,
        element: AnyElement,
    },
}

pub(super) fn menu_separator(palette: Palette) -> MenuRow {
    MenuRow::Decoration {
        height: px(7.0),
        element: div()
            .h(px(1.0))
            .flex_shrink_0()
            .mx(px(6.0))
            .my(px(3.0))
            .bg(palette.separator)
            .into_any_element(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuItemState {
    Enabled,
    Disabled,
    Danger,
}

impl MenuItemState {
    pub(super) fn enabled(enabled: bool) -> Self {
        if enabled {
            Self::Enabled
        } else {
            Self::Disabled
        }
    }

    pub(super) fn danger(enabled: bool) -> Self {
        if enabled {
            Self::Danger
        } else {
            Self::Disabled
        }
    }
}

pub(super) fn context_item(
    id: impl Into<ElementId>,
    label: &str,
    icon: AppIcon,
    shortcut: Option<&str>,
    state: MenuItemState,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> MenuRow {
    MenuRow::Action {
        id: id.into(),
        label: label.to_owned(),
        icon,
        shortcut: shortcut.map(str::to_owned),
        state,
        on_click: Box::new(on_click),
    }
}

impl MenuRow {
    pub(super) fn height(&self) -> Pixels {
        match self {
            Self::Action { .. } => px(26.0),
            Self::Decoration { height, .. } => *height,
        }
    }

    pub(super) fn render(
        self,
        window: &mut Window,
        cx: &mut App,
        return_focus: Option<FocusHandle>,
        palette: Palette,
        interactive: bool,
    ) -> (AnyElement, Option<FocusHandle>) {
        let (id, label, _icon, shortcut, state, on_click) = match self {
            Self::Action {
                id,
                label,
                icon,
                shortcut,
                state,
                on_click,
            } => (id, label, icon, shortcut, state, on_click),
            Self::Decoration { element, .. } => return (element, None),
        };
        let enabled = state != MenuItemState::Disabled;
        let focus = (interactive && enabled).then(|| {
            window
                .use_keyed_state((id.clone(), "menu-item-focus"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone()
        });
        let danger = state == MenuItemState::Danger;
        let fg = if !enabled {
            palette.inactive_label
        } else if danger {
            palette.error_text
        } else {
            palette.text
        };
        let mut item = h_flex()
            .id(id)
            .when(interactive, |this| {
                this.role(Role::MenuItem).aria_label(label.clone())
            })
            .h(px(26.0))
            .mx(px(4.0))
            .px(px(8.0))
            .gap(px(8.0))
            .items_center()
            .flex_shrink_0()
            .rounded_full()
            .text_size(px(13.0))
            .text_color(fg)
            .opacity(if enabled { 1.0 } else { 0.65 })
            .when_some(focus.clone(), |this, handle| {
                let this = this
                    .track_focus(&handle)
                    .tab_stop(true)
                    .focus_visible(move |style| {
                        style
                            .bg(palette.control)
                            .text_color(palette.control_foreground)
                    });
                this.hover(move |style| {
                    style
                        .bg(palette.control)
                        .text_color(palette.control_foreground)
                })
                .active(move |style| {
                    style
                        .bg(palette.control_active)
                        .text_color(palette.control_foreground)
                })
                .cursor_pointer()
                .on_click(move |event, window, cx| {
                    if let Some(handle) = &return_focus {
                        window.focus(handle, cx);
                    } else {
                        window.blur(cx);
                    }
                    on_click(event, window, cx);
                })
            })
            .child(div().flex_1().truncate().child(label.to_string()));
        if let Some(shortcut) = shortcut {
            item = item.child(
                div()
                    .flex_shrink_0()
                    .opacity(0.55)
                    .text_size(px(TEXT_CAPTION))
                    .child(shortcut.to_string()),
            );
        }
        (item.a11y_disabled(!enabled).into_any_element(), focus)
    }
}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod backdrop_tests {
    use gpui_kit::{
        BackdropBlur, Bounds, ContentMask, Corners, PrimitiveBatch, Quad, ScaledPixels, Scene,
        point, size,
    };

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(y)),
            size: size(ScaledPixels(w), ScaledPixels(h)),
        }
    }

    #[test]
    fn backdrop_orders_pixels_in_the_sampling_margin() {
        let mask = ContentMask {
            bounds: rect(0., 0., 100., 100.),
        };
        let quad = Quad {
            bounds: rect(4., 20., 8., 8.),
            content_mask: mask,
            ..Default::default()
        };
        let blur = BackdropBlur {
            order: 0,
            bounds: rect(20., 20., 20., 20.),
            content_mask: mask,
            corner_radii: Corners::default(),
            radius: ScaledPixels(12.),
            opacity: 1.,
        };
        let mut scene = Scene::default();
        scene.push_layer();
        scene.insert_primitive(quad);
        scene.insert_primitive(blur);
        scene.insert_primitive(quad);
        scene.pop_layer();
        scene.finish();

        let mut replay = Scene::default();
        replay.replay(0..scene.len(), &scene);
        replay.finish();
        for scene in [&scene, &replay] {
            let mut batches = scene.batches();
            assert!(
                matches!(batches.next(), Some(PrimitiveBatch::Quads(range)) if range == (0..1))
            );
            assert!(
                matches!(batches.next(), Some(PrimitiveBatch::BackdropBlurs(range)) if range == (0..1))
            );
            assert!(
                matches!(batches.next(), Some(PrimitiveBatch::Quads(range)) if range == (1..2))
            );
            assert!(batches.next().is_none());
        }
    }

    #[test]
    fn backdrop_dilates_only_its_visible_bounds() {
        let mut blur = BackdropBlur {
            order: 0,
            bounds: rect(20., 20., 30., 30.),
            content_mask: ContentMask {
                bounds: rect(25., 20., 10., 10.),
            },
            corner_radii: Corners::default(),
            radius: ScaledPixels(8.),
            opacity: 1.,
        };
        assert_eq!(blur.sample_bounds(), rect(9., 4., 42., 42.));
        blur.content_mask.bounds = rect(60., 60., 20., 20.);
        let mut scene = Scene::default();
        scene.insert_primitive(blur);
        scene.finish();
        assert!(scene.backdrop_blurs.is_empty());
    }
}
