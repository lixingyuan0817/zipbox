use gpui_kit::base::Spring;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::time::Duration;

use crate::util::color;

pub(crate) const RADIUS_CONTROL: f32 = 6.0;
pub(crate) const RADIUS_INNER: f32 = 8.0;
pub(crate) const RADIUS_POPOVER: f32 = 10.0;
pub(crate) const RADIUS_SURFACE: f32 = 12.0;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub text: Hsla,
    pub secondary: Hsla,
    pub tertiary: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_soft_strong: Hsla,
    pub on_accent: Hsla,
    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_active: Hsla,
    pub control_foreground: Hsla,
    pub control_track: Hsla,
    pub selection_indicator: Hsla,
    pub background: Hsla,
    pub sidebar: Hsla,
    pub panel: Hsla,
    pub card: Hsla,
    pub popover: Hsla,
    pub dialog: Hsla,
    pub toolbar: Hsla,
    pub input: Hsla,
    pub border: Hsla,
    pub separator: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub selected_hover: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub info: Hsla,
    pub overlay: Hsla,
    pub preview_scrim: Hsla,
    pub skeleton: Hsla,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                text: color(0xF4F4F5, 1.0),
                secondary: color(0xC2C2CA, 1.0),
                tertiary: color(0xA7A7B0, 1.0),
                accent: color(0xFAFAFA, 1.0),
                accent_soft: color(0xFAFAFA, 0.10),
                accent_soft_strong: color(0xFAFAFA, 0.16),
                on_accent: color(0x18181B, 1.0),
                control: color(0x116AD6, 1.0),
                control_hover: color(0x1465CB, 1.0),
                control_active: color(0x0954B4, 1.0),
                control_foreground: color(0xFFFFFF, 1.0),
                control_track: color(0x777780, 1.0),
                selection_indicator: color(0x79B5FF, 1.0),
                background: color(0x111115, 0.48),
                sidebar: color(0x202024, 0.78),
                panel: color(0x18181D, 0.90),
                card: color(0x34343B, 1.0),
                popover: color(0x202126, 0.94),
                dialog: color(0x1C1D22, 0.96),
                toolbar: color(0x18181D, 0.72),
                input: color(0x6B6B76, 1.0),
                border: color(0xFFFFFF, 0.15),
                separator: color(0xFFFFFF, 0.10),
                hover: color(0xFFFFFF, 0.07),
                selected: color(0x60A5FA, 0.18),
                selected_hover: color(0x60A5FA, 0.25),
                danger: color(0xFF7777, 1.0),
                success: color(0x4ADE80, 1.0),
                warning: color(0xFBBF24, 1.0),
                info: color(0x79B5FF, 1.0),
                overlay: color(0x09090B, 0.48),
                preview_scrim: color(0x09090B, 0.62),
                skeleton: color(0xFFFFFF, 0.08),
            }
        } else {
            Self {
                dark,
                text: color(0x18181B, 1.0),
                secondary: color(0x454550, 1.0),
                tertiary: color(0x5C5C66, 1.0),
                accent: color(0x18181B, 1.0),
                accent_soft: color(0x18181B, 0.07),
                accent_soft_strong: color(0x18181B, 0.12),
                on_accent: color(0xFAFAFA, 1.0),
                control: color(0x0064D6, 1.0),
                control_hover: color(0x005DC9, 1.0),
                control_active: color(0x0053B5, 1.0),
                control_foreground: color(0xFFFFFF, 1.0),
                control_track: color(0x82828C, 1.0),
                selection_indicator: color(0x005FC7, 1.0),
                background: color(0xF5F5F8, 0.42),
                sidebar: color(0xF1F1F5, 0.78),
                panel: color(0xFFFFFF, 0.91),
                card: color(0xFFFFFF, 1.0),
                popover: color(0xFAFAFC, 0.94),
                dialog: color(0xFFFFFF, 0.96),
                toolbar: color(0xF2F2F5, 0.76),
                input: color(0x8E8E99, 1.0),
                border: color(0x18181B, 0.14),
                separator: color(0x18181B, 0.09),
                hover: color(0x18181B, 0.06),
                selected: color(0x0064D6, 0.12),
                selected_hover: color(0x0064D6, 0.18),
                danger: color(0xB4232D, 1.0),
                success: color(0x167044, 1.0),
                warning: color(0x936000, 1.0),
                info: color(0x005FC7, 1.0),
                overlay: color(0x18181B, 0.26),
                preview_scrim: color(0x18181B, 0.30),
                skeleton: color(0x18181B, 0.06),
            }
        }
    }
}

pub fn apply(cx: &mut App, dark: bool) {
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let palette = Palette::new(dark);
    Theme::update(cx, |theme| {
        theme.font_size = px(13.0);
        theme.radius = px(RADIUS_CONTROL);
        theme.radius_lg = px(RADIUS_SURFACE);
        theme.window_radius = px(RADIUS_INNER);
        theme.shadow = false;
        theme.motion.spring_control = Spring::new(Duration::from_millis(200)).with_damping(1.0);
        theme.motion.spring_move = Spring::new(Duration::from_millis(300))
            .with_damping(1.0)
            .with_epsilon(0.1);
        theme.colors.background = palette.background;
        theme.colors.foreground = palette.text;
        theme.colors.muted = palette.hover;
        theme.colors.muted_foreground = palette.secondary;
        theme.colors.border = palette.border;
        theme.colors.input = palette.input;
        theme.colors.primary = palette.control;
        theme.colors.primary_hover = palette.control_hover;
        theme.colors.primary_active = palette.control_active;
        theme.colors.primary_foreground = palette.control_foreground;
        theme.colors.secondary = palette.hover;
        theme.colors.secondary_hover = palette.accent_soft_strong;
        theme.colors.secondary_active = palette.selected;
        theme.colors.secondary_foreground = palette.text;
        theme.colors.accent = palette.hover;
        theme.colors.accent_foreground = palette.text;
        theme.colors.selection = palette.selected_hover;
        theme.colors.ring = palette.selection_indicator.opacity(0.65);
        theme.colors.danger = palette.danger;
        theme.colors.danger_hover = palette.danger;
        theme.colors.danger_foreground = color(0xFFFFFF, 1.0);
        theme.colors.success = palette.success;
        theme.colors.warning = palette.warning;
        theme.colors.info = palette.info;
        theme.colors.caret = palette.text;
        theme.colors.link = palette.text;
        theme.colors.list = palette.panel;
        theme.colors.list_hover = palette.hover;
        theme.colors.list_active = palette.selected;
        theme.colors.list_even = palette.hover;
        theme.colors.list_head = palette.toolbar;
        theme.colors.list_highlight_foreground = palette.text;
        theme.colors.popover = palette.popover;
        theme.colors.popover_foreground = palette.text;
        theme.colors.sidebar = palette.sidebar;
        theme.colors.sidebar_foreground = palette.text;
        theme.colors.sidebar_border = palette.separator;
        theme.colors.sidebar_accent = palette.selected;
        theme.colors.sidebar_accent_foreground = palette.text;
        theme.colors.sidebar_primary = palette.accent;
        theme.colors.sidebar_primary_foreground = palette.on_accent;
        theme.colors.title_bar = palette.toolbar;
        theme.colors.title_bar_border = palette.separator;
        theme.colors.tab_bar = palette.toolbar;
        theme.colors.tab = palette.toolbar;
        theme.colors.tab_active = palette.card;
        theme.colors.tab_active_foreground = palette.text;
        theme.colors.tab_foreground = palette.secondary;
        theme.colors.table = palette.panel;
        theme.colors.table_head = palette.toolbar;
        theme.colors.scrollbar_thumb = color(if dark { 0xFFFFFF } else { 0x000000 }, 0.18);
        theme.colors.scrollbar_thumb_hover = color(if dark { 0xFFFFFF } else { 0x000000 }, 0.30);
        theme.colors.skeleton = palette.skeleton;
        theme.colors.switch = palette.control_track;
        theme.colors.switch_thumb = palette.control_foreground;
        theme.colors.progress_bar = palette.control;
        theme.colors.drop_target = palette.selected;
        theme.colors.drag_border = palette.accent;
        theme.colors.input = palette.input;
        theme.colors.button_primary = palette.control;
        theme.colors.button_primary_hover = palette.control_hover;
        theme.colors.button_primary_active = palette.control_active;
        theme.colors.button_primary_foreground = palette.control_foreground;
        theme.mono_font_family = if cfg!(target_os = "macos") {
            "SF Mono".into()
        } else if cfg!(target_os = "windows") {
            "Cascadia Mono".into()
        } else {
            "JetBrains Mono".into()
        };
    });
}
