## 概述

ZipBox 的运行时配置采用 **单一 JSON 文件 + 内嵌结构体** 的方式实现，没有引入 `.env`、`.yaml`、环境变量或外部配置库。所有用户偏好通过 `src/settings.rs` 中的 `Settings` / `AppearanceMode` 结构体与 JSON 序列化完成读写。

## 核心机制

- 配置文件位置：由 `dirs::config_dir()` 推导 OS 默认配置目录，再拼接 `ZipBox/settings.json`（见 `Settings::config_path()`）。未命中路径时直接返回 `Self::default()`。
- 序列化方案：使用 `serde`（derive 模式）+ `serde_json`。`AppearanceMode` 用 `#[serde(rename_all = "lowercase")]` 序列化为字符串；`Settings` 上标记 `#[serde(default)]` 以允许部分字段缺失。
- 默认值：`Settings` 手动实现了 `Default`，初始为 `appearance=System, show_preview=true, hover_preview=true`。
- 向后兼容：`load()` 中会把旧键 `dark_mode` (bool) 迁移成新的 `appearance` 字段（"dark"/"light"），因此升级后仍可读取历史版本。失败回退策略是“任何一步 IO 或反序列化失败都静默回退到默认值”，并使用 `unwrap_or_default()` 作为最终兜底。
- 保存：`save()` 会 `create_dir_all` 父目录再写 `settings.json`，使用 `serde_json::to_string_pretty` 产生可读格式；IO 错误被忽略（`let _ = ...`）。

## 配置项（全部定义于 `src/settings.rs`）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `appearance` | `AppearanceMode`（"system"/"light"/"dark"） | 界面明暗模式，配合 `resolve_dark(system_dark)` 解析为布尔值 |
| `show_preview` | `bool` | 是否显示预览面板 |
| `hover_preview` | `bool` | 是否在鼠标悬停时显示预览 |

## 加载与使用链路

1. `src/main.rs`（第 30-31 行）在应用启动处调用 `Settings::load()`，取出 `appearance` 传给主题初始化。
2. `src/app.rs`（`ZipBoxApp`）持有 `settings: Settings` 字段，并构造时再次 `Settings::load()`；修改 `appearance` 时调用 `settings.save()`（约第 846-847 行），切换 `show_preview` 时同样保存（第 873-874 行）。
3. `src/ui.rs` 读取 `self.settings.*` 渲染开关按钮，点击后通过 `this.settings.save()` 落盘。
4. `theme.rs` 从 `Settings::load()` 获取 `appearance` 并交给 `Palette::new(...)` 生成配色。可见配置影响面：主题调色板、预览面板可见性、hover 预览行为。

## 约定与约束

- 配置文件始终存放在操作系统配置目录下，文件名固定为 `settings.json`，子目录为 `ZipBox`，不暴露其他位置选择入口。
- 配置格式无 schema 校验；反序列化失败（包括旧 `dark_mode` 字段残留、JSON 非法等）均静默降级为默认设置。
- `AppearanceMode` 的唯一合法取值即 `system` / `light` / `dark`（小写字符串），前端 UI 仅围绕这三个选项提供单选。
- 不存在环境变量注入、命令行参数覆盖、多环境配置文件等多级分层能力——当前配置系统是单源、单文件、扁平化的。
- 依赖关系：该模块仅依赖 `serde`、`serde_json`、`dirs`、`std::path::PathBuf`，属于纯 I/O + serde 层，对 gpui-kit 无强耦合（除上层调用外）。

## 关键文件

- `src/settings.rs` — 配置结构体定义、默认值、路径解析、加载与保存逻辑。
- `src/main.rs` — 应用启动处加载 `Settings` 并注入外观模式。
- `src/app.rs` — `ZipBoxApp` 持有一份 `settings`，响应设置变更并落盘。
- `src/ui.rs` — 设置相关 UI（设置模态框、预览开关、悬停预览开关）。
- `Cargo.toml` — 声明 `serde`、`serde_json`、`dirs` 三个与配置相关的依赖。
