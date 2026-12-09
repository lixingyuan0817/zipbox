use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use crate::util::color;

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub text: Hsla,
    pub secondary: Hsla,
    pub tertiary: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,
    pub accent_soft_strong: Hsla,
    pub on_accent: Hsla,
    pub control: Hsla,
    pub control_hover: Hsla,
    pub control_active: Hsla,
    pub control_foreground: Hsla,
    pub window_top: Hsla,
    pub window_bottom: Hsla,
    pub sidebar: Hsla,
    pub panel: Hsla,
    pub card: Hsla,
    pub toolbar: Hsla,
    pub input: Hsla,
    pub border: Hsla,
    pub separator: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub info: Hsla,
    pub overlay: Hsla,
    pub skeleton: Hsla,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                text: color(0xFAFAFA, 1.0),
                secondary: color(0xA1A1AA, 1.0),
                tertiary: color(0x8B8B93, 1.0),
                accent: color(0xFAFAFA, 1.0),
                accent_hover: color(0xE4E4E7, 1.0),
                accent_soft: color(0xFAFAFA, 0.10),
                accent_soft_strong: color(0xFAFAFA, 0.20),
                on_accent: color(0x18181B, 1.0),
                control: color(0x0A84FF, 1.0),
                control_hover: color(0x2F95FF, 1.0),
                control_active: color(0x0069D9, 1.0),
                control_foreground: color(0xFFFFFF, 1.0),
                window_top: color(0x09090B, 0.40),
                window_bottom: color(0x000000, 0.50),
                sidebar: color(0x18181B, 0.40),
                panel: color(0x18181B, 0.66),
                card: color(0x18181B, 0.94),
                toolbar: color(0x111113, 0.38),
                input: color(0x27272A, 0.85),
                border: color(0xFFFFFF, 0.16),
                separator: color(0xFFFFFF, 0.10),
                hover: color(0xFFFFFF, 0.06),
                selected: color(0xFFFFFF, 0.14),
                danger: color(0xEF4444, 1.0),
                success: color(0x4ADE80, 1.0),
                warning: color(0xFBBF24, 1.0),
                info: color(0x60A5FA, 1.0),
                overlay: color(0x0B0B0E, 0.76),
                skeleton: color(0xFFFFFF, 0.06),
            }
        } else {
            Self {
                dark,
                text: color(0x09090B, 1.0),
                secondary: color(0x52525B, 1.0),
                tertiary: color(0x71717A, 1.0),
                accent: color(0x18181B, 1.0),
                accent_hover: color(0x27272A, 1.0),
                accent_soft: color(0x18181B, 0.07),
                accent_soft_strong: color(0x18181B, 0.16),
                on_accent: color(0xFAFAFA, 1.0),
                control: color(0x007AFF, 1.0),
                control_hover: color(0x1A88FF, 1.0),
                control_active: color(0x0063D1, 1.0),
                control_foreground: color(0xFFFFFF, 1.0),
                window_top: color(0xFFFFFF, 0.28),
                window_bottom: color(0xFAFAFA, 0.38),
                sidebar: color(0xFFFFFF, 0.30),
                panel: color(0xFFFFFF, 0.64),
                card: color(0xFFFFFF, 0.94),
                toolbar: color(0xFFFFFF, 0.28),
                input: color(0xFFFFFF, 0.74),
                border: color(0x18181B, 0.14),
                separator: color(0x18181B, 0.09),
                hover: color(0x18181B, 0.05),
                selected: color(0x18181B, 0.12),
                danger: color(0xEF4444, 1.0),
                success: color(0x22C55E, 1.0),
                warning: color(0xF59E0B, 1.0),
                info: color(0x3B82F6, 1.0),
                overlay: color(0xF4F4F7, 0.64),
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
        theme.radius = px(6.0);
        theme.radius_lg = px(12.0);
        theme.window_radius = px(8.0);
        theme.shadow = true;
        theme.colors.background = palette.window_top;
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
        theme.colors.secondary_hover = palette.hover;
        theme.colors.secondary_active = palette.selected;
        theme.colors.secondary_foreground = palette.text;
        theme.colors.accent = palette.hover;
        theme.colors.accent_foreground = palette.text;
        theme.colors.selection = palette.control.opacity(0.24);
        theme.colors.ring = palette.control.opacity(0.55);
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
        theme.colors.popover = palette.card;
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
        theme.colors.switch = palette.control;
        theme.colors.switch_thumb = color(0xFFFFFF, 1.0);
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
