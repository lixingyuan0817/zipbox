use gpui_kit::base::Spring;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::time::Duration;

use crate::util::color;

pub(crate) const RADIUS_CONTROL: f32 = 8.0;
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
    pub accent_soft_strong: Hsla,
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

#[derive(Clone, Copy)]
pub(crate) struct SystemColors {
    pub red: Hsla,
    pub green: Hsla,
    pub blue: Hsla,
    pub yellow: Hsla,
}

impl SystemColors {
    pub fn new(dark: bool) -> Self {
        Self {
            red: color(if dark { 0xFF4245 } else { 0xFF383C }, 1.0),
            green: color(if dark { 0x30D158 } else { 0x34C759 }, 1.0),
            blue: color(if dark { 0x0091FF } else { 0x0088FF }, 1.0),
            yellow: color(if dark { 0xFFD600 } else { 0xFFCC00 }, 1.0),
        }
    }
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let system = SystemColors::new(dark);
        let background = color(if dark { 0x1B1C1F } else { 0xFFFFFF }, 1.0);
        let chrome = color(if dark { 0x222328 } else { 0xF4F5F7 }, 1.0);
        let floating = color(if dark { 0x282A30 } else { 0xFFFFFF }, 1.0);
        let foreground = color(if dark { 0xF5F5F7 } else { 0x1C1E23 }, 1.0);
        let muted = color(if dark { 0xFFFFFF } else { 0x182338 }, 0.06);
        let border = color(if dark { 0xFFFFFF } else { 0x182338 }, 0.16);
        let separator = color(if dark { 0xFFFFFF } else { 0x182338 }, 0.10);
        let selection_indicator = color(if dark { 0x86BEFF } else { 0x005BBF }, 1.0);
        Self {
            dark,
            text: foreground,
            secondary: color(if dark { 0xC6C8D0 } else { 0x4A5060 }, 1.0),
            tertiary: color(if dark { 0xA2A6B0 } else { 0x626877 }, 1.0),
            accent: foreground,
            accent_soft_strong: color(if dark { 0xFFFFFF } else { 0x182338 }, 0.12),
            control: color(if dark { 0x1668D6 } else { 0x0666CB }, 1.0),
            control_hover: color(if dark { 0x2070DC } else { 0x005BBC }, 1.0),
            control_active: color(if dark { 0x095ABD } else { 0x004EAA }, 1.0),
            control_foreground: color(0xFFFFFF, 1.0),
            control_track: color(if dark { 0x535560 } else { 0xCED1D9 }, 1.0),
            selection_indicator,
            background,
            sidebar: chrome,
            panel: background,
            card: floating,
            popover: floating,
            dialog: floating,
            toolbar: chrome,
            input: border,
            border,
            separator,
            hover: muted,
            selected: selection_indicator.opacity(if dark { 0.18 } else { 0.10 }),
            selected_hover: selection_indicator.opacity(if dark { 0.25 } else { 0.16 }),
            danger: system.red,
            success: system.green,
            warning: system.yellow,
            info: system.blue,
            overlay: color(0x000000, if dark { 0.42 } else { 0.12 }),
            preview_scrim: color(0x000000, if dark { 0.48 } else { 0.14 }),
            skeleton: muted,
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
        theme.colors.muted_foreground = palette.tertiary;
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
        theme.colors.success = palette.success;
        theme.colors.warning = palette.warning;
        theme.colors.info = palette.info;
        theme.colors.caret = palette.text;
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
        theme.colors.sidebar_primary = palette.control;
        theme.colors.sidebar_primary_foreground = palette.control_foreground;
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
        theme.colors.button = palette.panel;
        theme.colors.button_hover = palette.hover;
        theme.colors.button_active = palette.accent_soft_strong;
        theme.colors.button_foreground = palette.text;
        theme.colors.button_primary = palette.control;
        theme.colors.button_primary_hover = palette.control_hover;
        theme.colors.button_primary_active = palette.control_active;
        theme.colors.button_primary_foreground = palette.control_foreground;
        theme.colors.button_secondary = palette.hover;
        theme.colors.button_secondary_hover = palette.accent_soft_strong;
        theme.colors.button_secondary_active = palette.accent_soft_strong;
        theme.colors.button_secondary_foreground = palette.text;
        let semantic_foreground = color(0x0A0A0A, 1.0);
        theme.colors.danger_foreground = semantic_foreground;
        theme.colors.danger_hover = palette.danger.opacity(0.90);
        theme.colors.danger_active = palette.danger.opacity(0.80);
        theme.colors.button_danger = palette.danger;
        theme.colors.button_danger_hover = theme.colors.danger_hover;
        theme.colors.button_danger_active = theme.colors.danger_active;
        theme.colors.button_danger_foreground = semantic_foreground;
        theme.colors.info_foreground = palette.control_foreground;
        theme.colors.info_hover = palette.info.opacity(0.90);
        theme.colors.info_active = palette.info.opacity(0.80);
        theme.colors.button_info = palette.info;
        theme.colors.button_info_hover = theme.colors.info_hover;
        theme.colors.button_info_active = theme.colors.info_active;
        theme.colors.button_info_foreground = palette.control_foreground;
        theme.colors.success_foreground = semantic_foreground;
        theme.colors.success_hover = palette.success.opacity(0.90);
        theme.colors.success_active = palette.success.opacity(0.80);
        theme.colors.button_success = palette.success;
        theme.colors.button_success_hover = theme.colors.success_hover;
        theme.colors.button_success_active = theme.colors.success_active;
        theme.colors.button_success_foreground = semantic_foreground;
        theme.colors.warning_foreground = semantic_foreground;
        theme.colors.warning_hover = palette.warning.opacity(0.90);
        theme.colors.warning_active = palette.warning.opacity(0.80);
        theme.colors.button_warning = palette.warning;
        theme.colors.button_warning_hover = theme.colors.warning_hover;
        theme.colors.button_warning_active = theme.colors.warning_active;
        theme.colors.button_warning_foreground = semantic_foreground;
        theme.colors.red = palette.danger;
        theme.colors.red_light = palette.danger.opacity(0.14);
        theme.colors.green = palette.success;
        theme.colors.green_light = palette.success.opacity(0.14);
        theme.colors.blue = palette.info;
        theme.colors.blue_light = palette.info.opacity(0.14);
        theme.colors.yellow = palette.warning;
        theme.colors.yellow_light = palette.warning.opacity(0.14);
        theme.colors.accordion = palette.card;
        theme.colors.group_box = palette.card;
        theme.colors.group_box_foreground = palette.text;
        theme.colors.description_list_label = palette.hover;
        theme.colors.description_list_label_foreground = palette.text;
        theme.colors.list_active_border = palette.selection_indicator;
        theme.colors.table_active = palette.selected;
        theme.colors.table_active_border = palette.selection_indicator;
        theme.colors.table_even = palette.panel;
        theme.colors.table_hover = palette.hover;
        theme.colors.table_head_foreground = palette.secondary;
        theme.colors.table_foot = palette.toolbar;
        theme.colors.table_foot_foreground = palette.secondary;
        theme.colors.table_row_border = palette.separator;
        theme.colors.tab_bar_segmented = palette.hover;
        theme.colors.status_bar = palette.toolbar;
        theme.colors.status_bar_border = palette.separator;
        theme.colors.overlay = palette.overlay;
        theme.colors.window_border = palette.border;
        theme.colors.scrollbar = palette.background;
        theme.colors.slider_bar = palette.control_track;
        theme.colors.slider_thumb = palette.control;
        theme.colors.link = palette.info;
        theme.colors.link_hover = palette.info.opacity(0.80);
        theme.colors.link_active = palette.info;
        theme.mono_font_family = if cfg!(target_os = "macos") {
            "SF Mono".into()
        } else if cfg!(target_os = "windows") {
            "Cascadia Mono".into()
        } else {
            "JetBrains Mono".into()
        };
    });
}
