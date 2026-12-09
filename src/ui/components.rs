use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::assets::IconName as AppIcon;
use gpui_kit::base::{A11yDisabledExt as _, Radio, RadioGroup, animation::cubic_bezier, spring};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::Palette;
pub(super) use crate::theme::{RADIUS_CONTROL, RADIUS_INNER, RADIUS_POPOVER, RADIUS_SURFACE};
use crate::util::format_size;

pub(super) fn tabular_numbers() -> FontFeatures {
    static FEATURES: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    FEATURES.clone()
}

pub(super) const MOTION_FADE: Duration = Duration::from_millis(120);
pub(super) const MOTION_FAST: Duration = Duration::from_millis(160);
pub(super) const MOTION_STANDARD: Duration = Duration::from_millis(240);
pub(super) const MOTION_ENTER: Duration = Duration::from_millis(280);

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

pub(super) fn card_base(palette: Palette) -> Div {
    div()
        .rounded(px(RADIUS_SURFACE))
        .bg(palette.panel)
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
}

pub(super) fn dropzone_surface(palette: Palette) -> Div {
    div()
        .rounded(px(RADIUS_INNER))
        .bg(palette.hover)
        .border_1()
        .border_dashed()
        .border_color(palette.border)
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
    let modifier = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    };
    format!("{modifier}{key}")
}

pub(super) fn icon_button(id: &'static str, icon: AppIcon, tip: impl Into<SharedString>) -> Button {
    let tip = tip.into();
    Button::new(id)
        .ghost()
        .compact()
        .size(px(28.0))
        .icon(Icon::new(icon).size(px(16.0)))
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

pub(super) fn section_title(text: &str, palette: Palette) -> impl IntoElement {
    div()
        .text_size(px(12.0))
        .font_medium()
        .text_color(palette.text)
        .child(text.to_string())
}

pub(super) fn tiny_pill(label: &str, bg: Hsla, fg: Hsla) -> impl IntoElement {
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
    let offset = spring(
        (id, "selection"),
        width * selected as f32,
        cx.theme().motion_tokens().spring_move,
        window,
        cx,
    );
    let on_change = Rc::new(on_change);
    RadioGroup::new(id)
        .axis(Axis::Horizontal)
        .aria_label(label.to_owned())
        .flex()
        .items_center()
        .relative()
        .flex_shrink_0()
        .w(width * count as f32 + px(6.0))
        .p(px(3.0))
        .rounded(px(RADIUS_CONTROL + 3.0))
        .bg(palette.hover)
        .child(
            div()
                .absolute()
                .top(px(3.0))
                .left(px(3.0) + offset)
                .w(width)
                .h(px(28.0))
                .rounded(px(RADIUS_CONTROL))
                .bg(palette.card)
                .border_1()
                .border_color(palette.separator),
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
                        .h(px(28.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_CONTROL))
                        .border_1()
                        .border_color(transparent_black())
                        .text_size(px(12.0))
                        .font_medium()
                        .text_color(if checked {
                            palette.selection_indicator
                        } else {
                            palette.secondary
                        })
                        .cursor_pointer()
                        .when(!checked, |this| {
                            this.hover(move |style| style.bg(palette.hover))
                        })
                        .active(move |style| style.bg(palette.selected))
                        .focus_visible(move |style| style.border_color(palette.selection_indicator))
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
                        .text_size(px(12.0))
                        .text_color(palette.secondary)
                        .child(description.to_string()),
                ),
        )
        .child(
            Switch::new(id)
                .large()
                .flex_shrink_0()
                .checked(enabled)
                .accessibility_label(format!("{title}，{description}"))
                .on_change(on_change),
        )
}

pub(super) fn meta_row(
    label: &str,
    value: impl Into<SharedString>,
    palette: Palette,
) -> impl IntoElement {
    let value: SharedString = value.into();
    h_flex()
        .w_full()
        .justify_between()
        .gap_3()
        .text_size(px(12.0))
        .font_features(tabular_numbers())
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
                .px(px(24.0))
                .pt(px(20.0))
                .pb(px(16.0))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(18.0))
                                .font_medium()
                                .text_color(palette.text)
                                .child(title.to_string()),
                        )
                        .child(
                            icon_button("modal-close", AppIcon::X, "关闭对话框").on_click(on_close),
                        ),
                )
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_size(px(12.0))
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
                .px(px(24.0))
                .pb(px(20.0))
                .child(body),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .gap_2()
                .px(px(24.0))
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

pub(super) fn info_stat(label: &str, value: String, palette: Palette) -> impl IntoElement {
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
                .font_medium()
                .text_color(palette.text)
                .child(value),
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

pub(super) fn text_preview(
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
                .text_size(if large { px(13.0) } else { px(12.0) })
                .line_height(if large { px(20.0) } else { px(17.0) })
                .text_color(palette.text)
                .child(content.to_string()),
        )
        .when(truncated, |this| this.child(truncated_hint(bytes, palette)))
        .into_any_element()
}

pub(super) fn truncated_hint(bytes: u64, palette: Palette) -> impl IntoElement {
    div()
        .pt(px(5.0))
        .text_size(px(10.0))
        .text_color(palette.tertiary)
        .child(format!("预览已截断 · 完整文件 {}", format_size(bytes)))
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
            Self::Action { .. } => px(32.0),
            Self::Decoration { height, .. } => *height,
        }
    }

    pub(super) fn render(
        self,
        window: &mut Window,
        cx: &mut App,
        return_focus: Option<FocusHandle>,
        palette: Palette,
    ) -> (AnyElement, Option<FocusHandle>) {
        let (id, label, icon, shortcut, state, on_click) = match self {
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
        let focus = enabled.then(|| {
            window
                .use_keyed_state((id.clone(), "menu-item-focus"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone()
        });
        let danger = state == MenuItemState::Danger;
        let fg = if !enabled {
            palette.tertiary
        } else if danger {
            palette.danger
        } else {
            palette.text
        };
        let mut item = h_flex()
            .id(id)
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .h(px(32.0))
            .mx(px(5.0))
            .px(px(8.0))
            .gap(px(8.0))
            .items_center()
            .flex_shrink_0()
            .rounded(px(RADIUS_CONTROL))
            .text_size(px(13.0))
            .text_color(fg)
            .opacity(if enabled { 1.0 } else { 0.65 })
            .when_some(focus.clone(), |this, handle| {
                let this = this
                    .track_focus(&handle)
                    .tab_stop(true)
                    .focus_visible(move |style| style.bg(palette.selected));
                this.hover(move |style| {
                    if danger {
                        style.bg(palette.danger.alpha(0.12))
                    } else {
                        style.bg(palette.hover)
                    }
                })
                .active(move |style| {
                    if danger {
                        style.bg(palette.danger.alpha(0.22))
                    } else {
                        style.bg(palette.selected)
                    }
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
            .child(Icon::new(icon).size(px(14.0)).text_color(if enabled {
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
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .text_color(palette.tertiary)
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
