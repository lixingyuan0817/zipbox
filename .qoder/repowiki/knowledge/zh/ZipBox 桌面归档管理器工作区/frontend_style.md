## 概述

本项目为 Rust + GPUI 驱动的桌面归档管理器，不使用传统 CSS/SCSS/Tailwind 技术栈。前端样式完全由 Rust 代码内联构建：通过 `gpui_kit` 的组件 API、主题系统以及自维护的调色板 (`Palette`) 来统一控制颜色、圆角、阴影、字体与动效。

## 关键文件

- `src/theme.rs` — 主题定义核心，包含 `Palette` 结构体及 `apply()` 函数。
- `src/ui.rs` — 主界面视图组装层，使用 `gpui_kit` 组件链式 API 绘制 UI，集中定义了布局常量、动画缓动、卡片/按钮/pill/芯片等局部样式辅助函数。
- `Cargo.toml` — 声明依赖 `gpui_kit` 作为 UI 框架。

## 架构与设计约定

1. **样式载体**：无 CSS 文件；所有视觉样式以 `Div::rounded(px(…)).bg(palette.panel).border_1().border_color(palette.border)` 这类链式 FluentBuilder 调用描述，集中在 `src/ui.rs` 中。
2. **设计令牌**：`Palette`（在 `src/theme.rs`）是唯一的颜色语义源，字段按用途分组：前景/背景（`text`, `secondary`, `tertiary`, `background`）、强调色（`accent`, `control`, `control_hover`, `control_active`, `on_accent`）、表面层级（`window_top/bottom`, `sidebar`, `panel`, `card`, `toolbar`）、边框/分隔（`border`, `separator`）、交互态（`hover`, `selected`）、反馈色（`danger`, `success`, `warning`, `info`）、遮罩/骨架屏（`overlay`, `skeleton`）。
3. **明暗模式**：`Palette::new(dark: bool)` 依据 `dark` 分支为同一字段赋不同 `Hsla` 值，`apply(cx, dark)` 通过 `Theme::change(ThemeMode::Dark|Light, …)` 并批量覆写 `theme.colors.*`、`font_size`、`radius`、`radius_lg`、`window_radius`、`shadow`、`mono_font_family` 等全局 theme 属性。
4. **字体策略**：`theme.mono_font_family` 按平台选择：macOS 用 `SF Mono`、Windows 用 `Cascadia Mono`、其他平台回退到 `JetBrains Mono`（`cfg!` 编译期判断）。
5. **尺寸与圆角令牌**：除 `theme.radius` 等全局外，`src/ui.rs` 顶部定义常量如 `ROW_HEIGHT = 38.0`、`SIDEBAR_WIDTH = 228.0`、`PREVIEW_WIDTH = 324.0`、`RADIUS_SURFACE = 12.0`、`RADIUS_POPOVER = 10.0`、`WINDOW_CAPSULE_*` 等硬编码像素值。
6. **动效规范**：`src/ui.rs` 定义 `MOTION_FADE / FAST / STANDARD / ENTER` 等时长常量及 `ease_enter()`、`ease_standard()` 两组 cubic-bezier 曲线，通过 `animate_element()` 包装复用；开关滑块则用 `cx.theme().motion_tokens().spring_control` 与 `spring(...)` 实现。
7. **组件风格封装**：`src/ui.rs` 提供 `card_base`、`inner_card`、`icon_button`、`section_title`、`tiny_pill`、`chip`、`switch_control` 等闭包/函数，把重复的颜色与尺寸落盘，避免在各处散落魔法数字。

## 观察到的约束（非强制规则，仅描述事实）

- 颜色全部经由 `crate::util::color(r, g, b, a)` 构建并注入 `Palette`，再由 `apply()` 映射到 `theme.colors.*`；组件直接消费 `palette.*` 字段。
- 字号基线由 `theme.font_size = px(13.0)` 设定，标题小标签使用 `text_size(px(11.0))`，芯片文字使用 `px(12.0)`，形成 11/12/13 三级字阶。
- 圆角以 `px(6.0)` (theme)、`px(8.0)`、`px(10.0)`、`px(12.0)` 为主，不出现任意数值。
- 动效只使用 `cubic_bezier` + `spring`，未见第三方动画库或自定义 easing。
- 不存在 `.css` / `.scss` / `.tailwind.config.*` / 组件库主题扩展文件——样式职责集中在 `src/theme.rs` 与 `src/ui.rs`。

## 结论

本仓库的“前端样式”是一套基于 GPUI 组件 API 的 Rust-side 样式方案，而非 CSS 生态；样式令牌集中于 `Palette`，主题切换在 `apply()` 中完成，布局/组件级样式集中在 `ui.rs` 的辅助函数与顶部常量中。