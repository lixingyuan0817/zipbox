# 视图层（ui.rs）

<cite>
**本文引用的文件**
- [src/ui.rs](file://src/ui.rs)
- [src/ui/components.rs](file://src/ui/components.rs)
- [src/theme.rs](file://src/theme.rs)
- [src/settings.rs](file://src/settings.rs)
- [src/util.rs](file://src/util.rs)
- [src/app.rs](file://src/app.rs)
- [src/ui/archive_window.rs](file://src/ui/archive_window.rs)
- [src/ui/configuration_window.rs](file://src/ui/configuration_window.rs)
- [src/ui/association_view.rs](file://src/ui/association_view.rs)
</cite>

## 目录

1. [简介](#简介)
2. [模块结构](#模块结构)
3. [核心组件与常量](#核心组件与常量)
4. [架构总览](#架构总览)
5. [关键渲染流程](#关键渲染流程)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [排障指南](#排障指南)
9. [结论](#结论)
10. [附录：扩展字段、布局与响应式实操](#附录扩展字段布局与响应式实操)

## 简介

`src/ui.rs` 是 ZipBox 的 GPUI 视图实现层，负责窗口根视图、标题栏、侧边配置导航、工作区容器、压缩包列表、网格视图、预览面板、悬停预览、快速预览、上下文菜单和模态弹窗。它不承担压缩算法逻辑，而是把 `app.rs` 中的 `TabState`、`ArchiveWindowState`、`ArchiveEntry`、`PreviewPayload`、`HoverPreview` 等状态映射为界面元素，并通过 `theme.rs` 调色板、`settings.rs` 用户设置以及 `util.rs` 的文件视觉化工具获得颜色、文本格式、图标语义和辅助行为。

该文件的当前职责可以概括为：

- 构建自顶向下的视图树，按覆盖层次叠加任务卡片、悬停预览、上下文菜单、快速预览和模态框。
- 通过 `on_action` 把打开压缩包、搜索、切换预览、打开设置或配置页、关闭标签页、全选、选择移动、打开选中项、返回父目录、删除、快速预览和退出等操作路由到应用层处理函数。
- 调用 `uniform_list`、`animate_element` 和各处显式创建的弹簧完成虚拟化列表、行入场动画、列头排序方向指示、胶囊菜单展开、分段控件轨道滑动以及开关过渡。
- 使用 `Palette` Token 输出像素级背景、边框、前景、选择、悬浮、控件、警告和覆盖层颜色。
- 把用户偏好转换为条件渲染分支；其中 `show_preview` / `hover_preview` 的历史命名已由 JSON 迁移清理，当前有效状态为 `Settings::archive_hover_preview`。
- 利用 `file_visual_for` 生成统一图标与分类色块，用 `format_ratio`、`format_size`、`format_date`、`glob_or_contains` 完成数值、日期和搜索联动。

模块顶部统一引入 `gpui_kit`、引擎类型、`Palette`、`AppearanceMode`、`Settings`、应用状态及本地子模块：

| 类别 | 代表成员 |
|---|---|
| 工作区内边距 | `WORKSPACE_GUTTER = 16.0` |
| 标题栏高度 | `TITLEBAR_HEIGHT = 40.0` |
| 工具栏高度 | `TOOLBAR_HEIGHT = 40.0` |
| 紧凑判定宽度 | `COMPACT_VIEWPORT_WIDTH = 1000.0` |
| 行高 | `ROW_HEIGHT = 36.0` |
| 行内边距与边距 | `LIST_ROW_PADDING = 8.0`、`LIST_ROW_MARGIN = 1.0` |
| 列宽 | `COL_LOCK = 16.0`、`COL_SIZE = 84.0`、`COL_PACKED = 84.0`、`COL_MODIFIED = 120.0`、`COL_RATIO = 48.0` |
| 共享常量 | `components::RADIUS_CONTROL`、`WINDOW_CAPSULE_*`、`TITLEBAR_RIGHT_PADDING` |

## 模块结构

当前视图实现由主文件和三个子模块组成：

| 模块或区块 | 主要职责 |
|---|---|
| `src/ui.rs` | 挂载根视口、标题栏、配置文件工作区、压缩包工作区、状态栏、悬停预览、弹出菜单、快速预览、各对话框和全局动作绑定。 |
| `components` | 提供动画常量、缓动曲线、`animate_element`、胶囊化窗口控件、分段选择 `choice_group`、`toggle_row`、`settings_section`、`modal_shell`、`context_item` 等通用部件。 |
| `archive_window` | 提供归档窗口的网格尺寸计算、拖拽框选、列表/网格模式切换控制和档案网格渲染。 |
| `configuration_window` | 提供“通用 / 文件关联 / 右键菜单”配置页的左侧导航、滚动区和具体页面内容。 |
| `association_view` | 提供文件格式登记、默认应用提示、macOS 上“等待系统确认”和 Windows 上“打开系统默认应用”按钮。 |

```mermaid
graph TB
    Root["ZipBoxApp 根视图"] --> TitleBar["render_titlebar<br/>应用名、文档标题与搜索输入"]
    Root --> ConfigWorkspace["render_configuration_workspace<br/>通用、文件关联、右键菜单"]
    Root --> ArchiveWorkspace["render_archive_workspace<br/>工具栏、列头、列表或网格"]
    Root --> Status["render_archive_status<br/>作业与状态栏"]
    ArchiveWorkspace --> Sidebar["左侧侧边配置导航"]
    ArchiveWorkspace --> ColumnHeader["render_column_header<br/>名称/大小/压缩后/修改日期/比例"]
    ArchiveWorkspace --> FileList["uniform_list 或 grid<br/>RowData 可视化映射"]
    ArchiveWorkspace --> Preview["render_preview_panel<br/>图片/文本/目录/错误态"]
    Root --> Menu["render_context_menu<br/>弹簧驱动 reveal"]
    Root --> QuickLook["render_quicklook"]
    Root --> Hover["render_hover_preview"]
    Root --> Modal["render_modal<br/>共享 modal_shell 外壳"]
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)
- [src/ui/configuration_window.rs:11-145](file://src/ui/configuration_window.rs#L11-L145)
- [src/ui/archive_window.rs:411-490](file://src/ui/archive_window.rs#L411-L490)
- [src/ui.rs:2730-2794](file://src/ui.rs#L2730-L2794)

### 根视图与覆盖层装配

`ZipBoxApp::render` 先建立带 key context 的垂直根视图，并根据 `self.configuration` 是否包含配置页面分派两条主干：

1. **配置工作区**：渲染 `render_configuration_workspace`，仅在未处于编辑型快速预览时显示 Toast。
2. **归档工作区**：以 `flex_1 min_h_0` 包裹 `render_archive_workspace`，随后追加状态栏。

随后依次加入覆盖层：

- 当 `hover.visible` 为真、快速预览不存在、模态和上下文菜单均不活跃时显示悬停预览。
- 上下文菜单始终使用 `smooth_spring()` 或 `Spring::new(MOTION_EXIT).with_epsilon(0.002)` 驱动 `menu_progress`，并在退化为 0 时清空 `last_menu`。
- 全屏快速预览存在时挂载 `render_quicklook`。
- Toast 在非编辑型快速预览时显示。
- 模态存在时渲染 `render_modal`。

根视图最后注册 `ExtractAction`、`FocusSearch`、`CloseTab`、`SelectAllFiles`、`MoveSelectionUp/Down/Home/End`、`ExtendSelectionUp/Down`、`OpenSelection`、`GoParent`、`DeleteSelection`、`QuickLookAction`、`EscapeAction`、`SettingsAction`、`QuitZipBox` 等操作。

```mermaid
flowchart TD
    Root["ZIPBOX 根视口"] --> Configuration{"是否打开配置页"}
    Configuration -->|"是"| ConfigPane["配置工作区"]
    Configuration -->|"否"| ArchivePane["归档工作区 + 状态栏"]
    ConfigPane --> Toast1{"非编辑快速预览"}
    Toast1 -->|"是"| T1["Toast"]
    ArchivePane --> HoverCheck{"需要悬停预览"}
    HoverCheck -->|"是"| H["悬停预览"]
    ArchivePane --> MenuProgress["archive-menu-reveal 弹簧"]
    MenuProgress --> C{"可见"}
    C -->|"是"| M["上下文菜单"]
    ArchivePane --> QL{"全屏快速预览"}
    QL -->|"是"| Q["quicklook"]
    ArchivePane --> Toast2{"存在 Toast"}
    Toast2 -->|"是"| T2["Toast"]
    ArchivePane --> ModalC{"存在模态"}
    ModalC -->|"是"| S["modal_shell"]
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)

### 标题栏

标题栏高度为 `TITLEBAR_HEIGHT`，使用 `window_control_area(Drag)` 声明应用图标和空白中间区域为拖动区域；按住左键并松开前设置 `titlebar_drag_armed`，鼠标位移触发 `start_window_move`。双击在 macOS 走 `titlebar_double_click()`，在 Linux 走 `zoom_window()`。右侧显示应用图标、活动文档标题、搜索输入和胶囊化窗口控件组。

文档切换菜单中每个标签都包含归档名、嵌套标记和关闭按钮，点击后切换标签或关闭窗口；关闭前如果存在模态则被 `CloseTab` 守卫跳过。搜索输入使用 `Animation::new(MOTION_FAST)` 配合 `ease_enter()`，并把 `cx.reduce_motion()` 结果传给 `animate_element`。

窗口控件通过 `spring("window-controls-reveal", ...)` 由 `morph_spring()` 控制展开进度，胶囊容器宽度为 `WINDOW_CAPSULE_WIDTH`，最小宽度占满关闭按钮后的剩余空间；隐藏时使用 `opacity` 和固定宽度同时推进，而不是直接销毁节点。左右方向键可在最小化、最大化与关闭之间切换焦点，`tab_stop` 在胶囊展开后回到 2，收起后仍保留 2 作为初始 tab 顺序。

#### 窗口控制按钮按压反馈

窗口按钮使用 `kit_button(id).ghost().size(px(26.0)).rounded_full()`，关闭按钮额外使用红色自定义变体：默认 `palette.danger` + `error_text`，hover 为 `danger.opacity(0.24)`，active 为 `danger.opacity(0.35)`。这样保持原生危险语义的同时提供统一的按下缩放反馈。

**章节来源**
- [src/ui.rs:230-320](file://src/ui.rs#L230-L320)
- [src/ui/components.rs:50-220](file://src/ui/components.rs#L50-L220)

### 侧边栏与配置导航

配置窗口通过 `render_configuration_workspace` 渲染宽度为 144 像素的左侧导航，并分别加载“通用”“文件关联”“右键菜单”三个滚动区。当前主归档工作区的渲染位于 `render_archive_workspace`，其内部使用 `archive_grid_columns(window)` 决定列表或网格布局。若未来在主视图恢复独立的侧边栏，应复用 `SIDEBAR_WIDTH` 风格常量；目前左侧 228 像素旧占位已不再参与主工作区布局。

“右键菜单”页面根据目标平台只渲染对应位置：

- macOS：Finder 快速操作、Finder 服务。
- Windows：资源管理器。

每种位置的每项提取操作使用 `toggle_row` 展示，Windows 额外附加“Windows 11 可在「显示更多选项」中查看”提示。

**章节来源**
- [src/ui/configuration_window.rs:11-172](file://src/ui/configuration_window.rs#L11-L172)

### 文件列表、RowData 映射与 RowData 扩展

行数据来源是 `tab.visible`，每个 `RowData` 携带 `path`、`name`、`is_dir`、`entry_index`、`size`、`compressed`、`modified`、`encrypted`、`is_archive`、`parent_hint` 和可选的 `parent_hint`，视图还会根据 `is_archive` 决定是否进入内部压缩包模式。

视觉映射关系为：

| 视觉区域 | 数据来源 | 辅助函数 |
|---|---|---|
| 图标方块 | `file_visual_for(row.path, row.is_dir, palette.accent, palette.dark)` | `util.rs` |
| 名称 | `row.name` | 行文本，支持搜索高亮 |
| 大小 | `row.size` | `format_size` |
| 压缩后 | `row.compressed` | `format_size_opt` |
| 修改时间 | `row.modified` | `format_date` |
| 比例 | `row.size` 与 `row.compressed` | `format_ratio` |
| 选择状态 | `selection.contains(&row.path)` | `BTreeSet<String>` |
| 行 ID | `tab_id` 和 `path` | ElementId |

行使用 `Role::ListItem`、`aria_selected`、拼接后的 `aria_label`、`aria_position_in_set` 和 `aria_size_of_set`，使列表可以被读屏软件识别为有计数的列表项。行还实现了点击、右键菜单、悬停、鼠标移动、外部拖放负载、Shift/Ctrl 选择和 Shift 多选跳转。

新增一行显示的步骤是：在 `RowData` 补齐字段 → 在 `compute_rows` 构造行时赋值 → 在 `render_archive_list` 的行元素中插入列 → 如需要排序则在 `app.rs` 的 `SortKey` 与 `sort_rows` 添加分支 → 如用户可阅读，则把结果加入 `aria_label`。不要直接复制现有列的 `px(...)` 字面量，而应让数值参与 `h_flex()` 的 gap、`w(px(N))` 或 `truncate`。

**章节来源**
- [src/app.rs:120-160](file://src/app.rs#L120-L160)
- [src/app.rs:185-250](file://src/app.rs#L185-L250)
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/util.rs:28-57](file://src/util.rs#L28-L57)
- [src/util.rs:98-195](file://src/util.rs#L98-L195)

### 搜索过滤与排序

搜索由输入框驱动的变更事件触发。典型流程读取活动标签、清空选择、清空上次点击路径、清理预览路径、调用 `rebuild()`、重置滚动偏移、清理预览与悬停状态，然后刷新并通知更新。

`app.rs` 的 `compute_rows` 区分两种场景：

1. 搜索为空：先构造目录树和目录行，再对文件集合执行 `sort_rows`。
2. 搜索非空：跳过目录分组，直接使用 `glob_or_contains(entry.path, query) || glob_or_contains(entry.name(), query)` 匹配路径与名称。

`util.rs` 的 `glob_or_contains` 会把查询和目标全部转为小写；包含 `*` 或 `?` 时走 `glob_match`，否则使用 `contains`。搜索高亮通过 `search_highlight_ranges` 生成非重叠 `Range<usize>`，再由 `archive_search_labels` 转换为 `StyledText`。

当前四列排序键如下：

| 列 | SortKey | 特点 |
|---|---|---|
| 名称 | `Name` | 忽略大小写，搜索时列头改为“搜索结果” |
| 大小 | `Size` | 按原始字节排序 |
| 压缩后 | `Compressed` | 缺失时使用 0 |
| 修改日期 | `Modified` | 缺失时使用 0 |

`render_column_header` 输出名称、大小、压缩后、修改日期和比例；搜索非空时名称列显示“搜索结果”，这是产品体验和可读屏行为都需要保持一致的关键联动点。

```mermaid
flowchart TD
    Change["搜索输入变更"] --> Read["读取 activity tab.search"]
    Read --> Match{"与当前搜索相同"}
    Match -->|"相同"| Stop["提前返回"]
    Match -->|"不同"| Update["更新搜索并清空选择/预览"]
    Update --> Rebuild["tab.rebuild()"]
    Rebuild --> Filter["glob_or_contains 匹配路径与名称"]
    Filter --> Sort["sort_rows 目录优先并排序"]
    Sort --> Reset["重置 UniformList 滚动"]
    Reset --> Clean["清空预览与悬停"]
    Clean --> Notify["notify 触发视图刷新"]
```

**图示来源**
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/app.rs:185-250](file://src/app.rs#L185-L250)
- [src/util.rs:196-245](file://src/util.rs#L196-L245)

### 预览面板与快速预览

预览面板由 `render_main` 中的活跃标签决定 `preview_width`；没有活跃标签时为 0，有标签时为 `PREVIEW_WIDTH`。实际实现使用 `spring("preview-panel-width", ...)` 平滑过渡并用 `.clamp(px(0.0), px(PREVIEW_WIDTH))` 限制范围。外层容器以 `preview_width + preview_gap` 占据横向空间并使用 `pl(preview_gap)` 留出间隔，真实宽度仍在 `render_preview_panel` 的 `div.w(width)` 中确定。

预览头部通过眼睛图标和非目录判断控制“快速预览”按钮。预览主体依次检查 `loading`、`password_needed`、`error`、目录标志和 `payload`，不支持的内容、二进制数据和解密失败进入错误态，成功则输出文本、Markdown、Hex 或图片。底部元数据使用 `meta_row` 显示类型、大小、压缩后大小、修改时间和 CRC。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1375-1420](file://src/ui.rs#L1375-L1420)
- [src/ui.rs:1700-1740](file://src/ui.rs#L1700-L1740)

### 模态外壳与设置页

`render_modal` 统一处理新建、解压、密码、重命名、确认和设置六个对话框，所有对话框共享 `modal_backdrop`、`modal_shell`、对话框焦点、点击遮罩停止传播、Esc 关闭处理和动画参数。

`modal_shell` 接收 `viewport_h: Pixels`，计算 `max_h = (viewport_h - px(76.0)).max(px(300.0))`，因此对话框不会超出视口减去 76 像素，且至少保留 300 像素高度。外壳使用 `dialog_surface`，宽度由 `DialogSpec.width` 指定，头部承载标题、副标题和关闭按钮，中间是可纵向滚动的 `#modal-body`，页脚区域使用顶部分隔线。

设置内容位于 `render_settings_content`，现在分为“外观”“交互”“关于”三部分：

| 设置项 | 默认值 | 视图副作用 |
|---|---:|---|
| `appearance` | `System` | 通过 `set_appearance` 重新应用深色主题和标题栏外观 |
| `archive_hover_preview` | `false` | 新打开的压缩包窗口沿用该值；`Settings::initialize` 会清理过期的 `show_preview` 与 `hover_preview` |

`交互` 部分使用 `toggle_row("setting-hover", "默认悬浮预览", ...)`，调用 `set_hover_preview(enabled, cx)`。旧的 `show_preview`、`hover_preview` JSON 键在 `merge_value` 中被移除，不会继续写入配置文件。

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/ui.rs:2730-2794](file://src/ui.rs#L2730-L2794)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L<docs>
# 视图层（ui.rs）

<cite>
**本文引用的文件**
- [src/ui.rs](file://src/ui.rs)
- [src/ui/components.rs](file://src/ui/components.rs)
- [src/theme.rs](file://src/theme.rs)
- [src/settings.rs](file://src/settings.rs)
- [src/util.rs](file://src/util.rs)
- [src/app.rs](file://src/app.rs)
- [src/ui/archive_window.rs](file://src/ui/archive_window.rs)
- [src/ui/configuration_window.rs](file://src/ui/configuration_window.rs)
- [src/ui/association_view.rs](file://src/ui/association_view.rs)
</cite>

## 目录

1. [简介](#简介)
2. [模块结构](#模块结构)
3. [核心组件与常量](#核心组件与常量)
4. [架构总览](#架构总览)
5. [关键渲染流程](#关键渲染流程)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [排障指南](#排障指南)
9. [结论](#结论)
10. [附录：扩展字段、布局与响应式实操](#附录扩展字段布局与响应式实操)

## 简介

`src/ui.rs` 是 ZipBox 的 GPUI 视图实现层，负责窗口根视图、自定义标题栏、配置工作区、压缩包工作区、侧边导航、工具栏、列头、文件列表、网格视图、预览面板、悬停预览、快速预览、上下文菜单和模态弹窗。它不承担压缩算法逻辑，而是把 `app.rs` 中的 `TabState`、`ArchiveWindowState`、`ArchiveEntry`、`PreviewPayload`、`HoverPreview` 等状态映射为界面元素，并通过 `theme.rs` 调色板、`settings.rs` 用户设置以及 `util.rs` 的文件视觉化工具获得颜色、文本格式、图标语义和辅助行为。

该文件的当前职责可以概括为：

- 构建自顶向下的视图树，按覆盖层次叠加任务卡片、悬停预览、上下文菜单、快速预览和模态框。
- 通过 `on_action` 把打开压缩包、搜索、切换预览、打开设置或配置页、关闭标签页、全选、选择移动、打开选中项、返回父目录、删除、快速预览、退出等操作路由到应用层处理函数。
- 调用 `uniform_list`、`animate_element` 和各处显式创建的弹簧完成虚拟化列表、入场动画、胶囊菜单展开、分段控件轨道滑动以及开关过渡。
- 使用 `Palette` Token 输出像素级背景、边框、前景、选择、悬浮、控件、警告和覆盖层颜色。
- 把用户偏好转换为条件渲染分支；其中旧键 `show_preview` / `hover_preview` 已被 JSON 迁移清理，当前有效值为 `Settings::archive_hover_preview`。
- 利用 `file_visual_for` 生成统一图标与分类色块，并用 `format_ratio`、`format_size`、`format_date`、`glob_or_contains` 完成数值、日期和搜索高亮。

## 模块结构

当前视图实现由主文件和三个子模块组成：

| 模块或区块 | 主要职责 |
|---|---|
| `src/ui.rs` | 挂载根视口、标题栏、配置文件工作区、压缩包工作区、状态栏、悬停预览、弹出菜单、快速预览、各对话框和全局动作绑定。 |
| `components` | 提供动画常量、缓动曲线、`animate_element`、胶囊化窗口控件、分段选择 `choice_group`、`toggle_row`、`settings_section`、`modal_shell`、`context_item` 等通用部件。 |
| `archive_window` | 提供归档窗口的网格尺寸计算、拖拽框选、列表/网格模式切换控制和档案网格渲染。 |
| `configuration_window` | 提供“通用 / 文件关联 / 右键菜单”配置页左侧导航、滚动区和具体页面内容。 |
| `association_view` | 提供文件格式登记、默认应用提示、macOS 上“等待系统确认”和 Windows 上“打开系统默认应用”按钮。 |

```mermaid
graph TB
    Root["ZipBoxApp 根视图"] --> TitleBar["render_titlebar<br/>应用名、文档标题与搜索输入"]
    Root --> ConfigWorkspace["render_configuration_workspace<br/>通用、文件关联、右键菜单"]
    Root --> ArchiveWorkspace["render_archive_workspace<br/>工具栏、列头、列表或网格"]
    Root --> Status["render_archive_status<br/>作业与状态栏"]
    ArchiveWorkspace --> ColumnHeader["render_column_header<br/>名称/大小/压缩后/修改日期/比例"]
    ArchiveWorkspace --> FileList["uniform_list 或 grid<br/>RowData 可视化映射"]
    ArchiveWorkspace --> Preview["render_preview_panel<br/>图片/文本/目录/错误态"]
    Root --> Menu["render_context_menu<br/>archive-menu-reveal 弹簧"]
    Root --> QuickLook["render_quicklook"]
    Root --> Hover["render_hover_preview"]
    Root --> Modal["render_modal<br/>共享 modal_shell 外壳"]
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)
- [src/ui/configuration_window.rs:11-145](file://src/ui/configuration_window.rs#L11-L145)
- [src/ui/archive_window.rs:411-490](file://src/ui/archive_window.rs#L411-L490)
- [src/ui.rs:2730-2794](file://src/ui.rs#L2730-L2794)

### 根视图与覆盖层装配

`ZipBoxApp::render` 先建立带 key context 的垂直根视图，并根据 `self.configuration` 是否包含配置页面分派两条主干：

1. **配置工作区**：渲染 `render_configuration_workspace`，仅在未处于编辑型快速预览时显示 Toast。
2. **归档工作区**：以 `flex_1 min_h_0` 包裹 `render_archive_workspace`，随后追加状态栏。

随后依次加入覆盖层：

- 当 `hover.visible` 为真、快速预览不存在、模态和上下文菜单均不活跃时显示悬停预览。
- 上下文菜单始终使用 `smooth_spring()` 或 `Spring::new(MOTION_EXIT).with_epsilon(0.002)` 驱动 `menu_progress`，并在退化为 0 时清空 `last_menu`。
- 全屏快速预览存在时挂载 `render_quicklook`。
- Toast 在非编辑型快速预览时显示。
- 模态存在时渲染 `render_modal`。

根视图最后注册 `ExtractAction`、`FocusSearch`、`CloseTab`、`SelectAllFiles`、`MoveSelectionUp/Down/Home/End`、`ExtendSelectionUp/Down`、`OpenSelection`、`GoParent`、`DeleteSelection`、`QuickLookAction`、`EscapeAction`、`SettingsAction`、`QuitZipBox` 等操作。

```mermaid
flowchart TD
    Root["ZIPBOX 根视口"] --> Configuration{"是否打开配置页"}
    Configuration -->|"是"| ConfigPane["配置工作区"]
    Configuration -->|"否"| ArchivePane["归档工作区 + 状态栏"]
    ConfigPane --> Toast1{"非编辑快速预览"}
    Toast1 -->|"是"| T1["Toast"]
    ArchivePane --> HoverCheck{"需要悬停预览"}
    HoverCheck -->|"是"| H["悬停预览"]
    ArchivePane --> MenuProgress["archive-menu-reveal 弹簧"]
    MenuProgress --> C{"可见"}
    C -->|"是"| M["上下文菜单"]
    ArchivePane --> QL{"全屏快速预览"}
    QL -->|"是"| Q["quicklook"]
    ArchivePane --> Toast2{"存在 Toast"}
    Toast2 -->|"是"| T2["Toast"]
    ArchivePane --> ModalC{"存在模态"}
    ModalC -->|"是"| S["modal_shell"]
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)

### 标题栏

标题栏高度为 `TITLEBAR_HEIGHT`，使用 `window_control_area(Drag)` 声明应用图标和空白中间区域为拖动区域；按住左键并松开前设置 `titlebar_drag_armed`，鼠标位移触发 `start_window_move`。双击在 macOS 走 `titlebar_double_click()`，在 Linux 走 `zoom_window()`。右侧显示应用图标、活动文档标题、搜索输入和胶囊化窗口控件组。

文档切换菜单中每个标签都包含归档名、嵌套标记和关闭按钮，点击后切换标签或关闭窗口；关闭前如果存在模态则被 `CloseTab` 守卫跳过。搜索输入使用 `Animation::new(MOTION_FAST)` 配合 `ease_enter()`，并把 `cx.reduce_motion()` 结果传给 `animate_element`。

窗口控件通过 `spring("window-controls-reveal", ...)` 由 `morph_spring()` 控制展开进度，胶囊容器宽度为 `WINDOW_CAPSULE_WIDTH`，最小宽度占满关闭按钮后的剩余空间；隐藏时使用 `opacity` 和固定宽度同时推进，而不是直接销毁节点。左右方向键可在最小化、最大化与关闭之间切换焦点，`tab_stop` 在胶囊展开后回到 2，收起后仍保留 2 作为初始 tab 顺序。

#### 窗口控制按钮按压反馈

窗口按钮使用 `kit_button(id).ghost().size(px(26.0)).rounded_full()`，关闭按钮额外使用红色自定义变体：默认 `palette.danger` + `error_text`，hover 为 `danger.opacity(0.24)`，active 为 `danger.opacity(0.35)`。这样保持原生危险语义的同时提供统一的按下缩放反馈。

**章节来源**
- [src/ui.rs:230-320](file://src/ui.rs#L230-L320)
- [src/ui/components.rs:50-220](file://src/ui/components.rs#L50-L220)

### 侧边栏与配置导航

配置窗口通过 `render_configuration_workspace` 渲染宽度为 144 像素的左侧导航，并分别加载“通用”“文件关联”“右键菜单”三个滚动区。当前主归档工作区的渲染位于 `render_archive_workspace`，其内部使用 `archive_grid_columns(window)` 决定列表或网格布局。若未来在主视图恢复独立的侧边栏，应复用 `SIDEBAR_WIDTH` 风格常量；目前侧边 228 像素旧占位已不再参与主工作区布局。

“右键菜单”页面根据目标平台只渲染对应位置：

- macOS：Finder 快速操作、Finder 服务。
- Windows：资源管理器。

每种位置的每项提取操作使用 `toggle_row` 展示，Windows 额外附加“Windows 11 可在「显示更多选项」中查看”提示。

**章节来源**
- [src/ui/configuration_window.rs:11-172](file://src/ui/configuration_window.rs#L11-L172)

### 文件列表、RowData 映射与 RowData 扩展

行数据来源是 `tab.visible`，每个 `RowData` 携带 `path`、`name`、`is_dir`、`entry_index`、`size`、`compressed`、`modified`、`encrypted`、`is_archive`、`parent_hint`，视图还会根据 `is_archive` 决定是否进入内部压缩包模式。

视觉映射关系为：

| 视觉区域 | 数据来源 | 辅助函数 |
|---|---|---|
| 图标方块 | `file_visual_for(row.path, row.is_dir, palette.accent, palette.dark)` | `util.rs` |
| 名称 | `row.name` | 行文本，支持搜索高亮 |
| 大小 | `row.size` | `format_size` |
| 压缩后 | `row.compressed` | `format_size_opt` |
| 修改时间 | `row.modified` | `format_date` |
| 比例 | `row.size` 与 `row.compressed` | `format_ratio` |
| 选择状态 | `selection.contains(&row.path)` | `BTreeSet<String>` |
| 行 ID | `tab_id` 和 `path` | ElementId |

行使用 `Role::ListItem`、`aria_selected`、拼接后的 `aria_label`、`aria_position_in_set` 和 `aria_size_of_set`，使列表可以被读屏软件识别为有计数的列表项。行还实现了点击、右键菜单、悬停、鼠标移动、外部拖放负载、Shift/Ctrl 选择和 Shift 多选跳转。

新增一行显示的步骤是：在 `RowData` 补齐字段 → 在 `compute_rows` 构造行时赋值 → 在 `render_archive_list` 的行元素中插入列 → 如需要排序则在 `SortKey` 与 `sort_rows` 添加分支 → 如用户可阅读，则把结果加入 `aria_label`。不要直接复制现有列的 `px(...)` 字面量，而应让数值参与 `h_flex()` 的 gap、固定宽度和截断策略。

**章节来源**
- [src/app.rs:120-160](file://src/app.rs#L120-L160)
- [src/app.rs:185-250](file://src/app.rs#L185-L250)
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/util.rs:28-57](file://src/util.rs#L28-L57)
- [src/util.rs:98-195](file://src/util.rs#L98-L195)

### 搜索过滤与排序

搜索由输入框驱动的变更事件触发。典型流程读取活动标签、清空选择、清空上次点击路径、清理预览路径、调用 `rebuild()`、重置滚动偏移、清理预览与悬停状态，然后刷新并通知更新。

`app.rs` 的 `compute_rows` 区分两种场景：

1. 搜索为空：先构造目录树和目录行，再对文件集合执行 `sort_rows`。
2. 搜索非空：跳过目录分组，直接使用 `glob_or_contains(entry.path, query) || glob_or_contains(entry.name(), query)` 匹配路径与名称。

`util.rs` 的 `glob_or_contains` 会把查询和目标全部转为小写；包含 `*` 或 `?` 时走 `glob_match`，否则使用 `contains`。搜索高亮通过 `search_highlight_ranges` 生成非重叠 `Range<usize>`，再由 `archive_search_labels` 转换为 `StyledText`。

当前四列排序键如下：

| 列 | SortKey | 特点 |
|---|---|---|
| 名称 | `Name` | 忽略大小写，搜索时列头改为“搜索结果” |
| 大小 | `Size` | 按原始字节排序 |
| 压缩后 | `Compressed` | 缺失时使用 0 |
| 修改日期 | `Modified` | 缺失时使用 0 |

`render_column_header` 输出名称、大小、压缩后、修改日期和比例；搜索非空时名称列显示“搜索结果”，这是产品体验和可读屏行为都需要保持一致的关键联动点。

```mermaid
flowchart TD
    Change["搜索输入变更"] --> Read["读取 activity tab.search"]
    Read --> Match{"与当前搜索相同"}
    Match -->|"相同"| Stop["提前返回"]
    Match -->|"不同"| Update["更新搜索并清空选择/预览"]
    Update --> Rebuild["tab.rebuild()"]
    Rebuild --> Filter["glob_or_contains 匹配路径与名称"]
    Filter --> Sort["sort_rows 目录优先并排序"]
    Sort --> Reset["重置 UniformList 滚动"]
    Reset --> Clean["清空预览与悬停"]
    Clean --> Notify["notify 触发视图刷新"]
```

**图示来源**
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/app.rs:185-250](file://src/app.rs#L185-L250)
- [src/util.rs:196-245](file://src/util.rs#L196-L245)

### 预览面板与快速预览

预览面板由活跃标签决定预览宽度；没有活跃标签时为 0，有标签时为 `PREVIEW_WIDTH`。实际实现使用 `spring("preview-panel-width", ...)` 平滑过渡并用 `.clamp(px(0.0), px(PREVIEW_WIDTH))` 限制范围。外层容器以 `preview_width + preview_gap` 占据横向空间并使用内边距留出间隔，真实宽度仍在 `render_preview_panel` 的宽度样式中确定。

预览头部通过眼睛图标和非目录判断控制“快速预览”按钮。预览主体依次检查 `loading`、`password_needed`、`error`、目录标志和 `payload`，不支持的内容、二进制数据和解密失败进入错误态，成功则输出文本、Markdown、Hex 或图片。底部元数据使用 `meta_row` 显示类型、大小、压缩后大小、修改时间和 CRC。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1375-1420](file://src/ui.rs#L1375-L1420)
- [src/ui.rs:1700-1740](file://src/ui.rs#L1700-L1740)

### 模态外壳与设置页

`render_modal` 统一处理新建、解压、密码、重命名、确认和设置六个对话框，所有对话框共享 `modal_backdrop`、`modal_shell`、对话框焦点、点击遮罩停止传播、Esc 关闭处理和动画参数。

`modal_shell` 接收 `viewport_h: Pixels`，计算 `max_h = (viewport_h - px(76.0)).max(px(300.0))`，因此对话框不会超出视口减去 76 像素，且至少保留 300 像素高度。外壳使用 `dialog_surface`，宽度由 `DialogSpec.width` 指定，头部承载标题、副标题和关闭按钮，中间是可纵向滚动的 `#modal-body`，页脚区域使用顶部分隔线。

设置内容位于 `render_settings_content`，现在分为“外观”“交互”“关于”三部分：

| 设置项 | 默认值 | 视图副作用 |
|---|---:|---|
| `appearance` | `System` | 通过 `set_appearance` 重新应用深色主题和标题栏外观 |
| `archive_hover_preview` | `false` | 新打开的压缩包窗口沿用该值；JSON 初始化会清理旧键 |

`交互` 部分使用 `toggle_row("setting-hover", "默认悬浮预览", ...)`，回调调用 `set_hover_preview(enabled, cx)`。旧的 `show_preview` 与 `hover_preview` JSON 键在 `merge_value` 中被移除，不会继续写入配置文件。

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/ui.rs:2730-2794](file://src/ui.rs#L2730-L2794)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

### 文件视觉化与工具协作

`util.rs` 的 `file_visual_for(path, is_dir, accent, dark)` 是图标、颜色和中文标签的唯一事实源：

| 返回值 | 含义 |
|---|---|
| `icon` | `gpui_kit::assets::IconName`，包括 `Folder`、`FileArchive`、`FileImage`、`FileVideoCamera`、`FileMusic`、`FileCode`、`FileBraces`、`FileSpreadsheet`、`FileText`、`FileBox` 或兜底的 `File`。 |
| `color` | 针对浅色主题做了明度上限处理的分类色。 |
| `label` | “文件夹”“压缩包”“图像”“视频”“音频”“代码”“配置”“表格”“PDF”“文本”“文稿”“演示文稿”“安装包”“文件”。 |

配套函数还包括 `format_size`、`format_size_opt`、`format_count`、`format_ratio`、`format_date`、`glob_or_contains`、`search_highlight_ranges`、`archive_stem` 和 `unique_dir`。前者用于行大小、预览底部信息和比例显示；后者支持简单 glob 和普通子串匹配，并为搜索高亮提供基于字符编码的安全偏移映射。

**章节来源**
- [src/util.rs:28-57](file://src/util.rs#L28-L57)
- [src/util.rs:58-120](file://src/util.rs#L58-L120)
- [src/util.rs:121-195](file://src/util.rs#L121-L195)
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)

## 架构总览

视图层遵循单向数据流：状态变化来自 `app.rs`，UI 只转发事件；真正排序、重建可见列表、处理拖拽框选和清理任务由模型层承担。典型流程如下：

```mermaid
sequenceDiagram
    participant User as "用户"
    participant View as "ui.rs 视图"
    participant Components as "components.rs 共享组件"
    participant Model as "app.rs TabState"
    participant Util as "util.rs 工具"
    participant Theme as "theme.rs Palette"

    User->>View: "点击列头、输入搜索或切换预设"
    View->>Model: "set_sort / rebuild / search / set_appearance"
    Model->>Util: "sort_rows、glob_or_contains、file_visual_for"
    Model-->>View: "visible 更新并触发 notify"
    View->>Components: "card_base、animate_element、modal_shell"
    View->>Util: "format_ratio、format_size、search_highlight_ranges"
    View->>Theme: "palette.* 输出颜色"
    View-->>User: "新列表、排序方向或弹窗"
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/ui.rs:700-845](file://src/ui.rs#L700-L845)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

## 关键渲染流程

### 标题栏

标题栏高度固定为 `TITLEBAR_HEIGHT`，并在无活动文档时对底部增加分割线。左上角应用图标通过 `window_control_area(Drag)` 声明窗口拖动区域；整个标题栏在按住左键后启动 `start_window_move`，双击在非 Windows 平台调用原生双单击或 Linux 缩放窗口。右上角显示应用图标、活动文档标题、标签下拉按钮，并只在 `has_docs` 为真时渲染搜索输入。

文档切换菜单中的每个标签都包含归档名、嵌套标记和关闭按钮，点击时切换活跃标签或关闭标签。窗口控制区还通过 `pointer_over_window_controls(window)` 判断鼠标是否位于右侧圆角胶囊区域内，用于显示和关闭系统式窗口菜单。

#### 窗口控制按钮按压反馈

窗口最小化、最大化等操作按钮直接使用 `kit_button` + ghost 样式；关闭按钮则以 `ButtonCustomVariant` 显式定义 `danger` 色系及其 hover、active 不透明度，从而避免仅用 opacity 造成对比度不一致。

#### 搜索输入的减少动效与入场

搜索框宽度以 `Animation::new(MOTION_FAST).with_easing(ease_enter())` 驱动，并把 `cx.reduce_motion()` 的结果传递给 `animate_element`。当无活动标签时提前返回，可以避免把焦点注入空的标题栏搜索区域。

**章节来源**
- [src/ui.rs:230-320](file://src/ui.rs#L230-L320)
- [src/ui/components.rs:50-220](file://src/ui/components.rs#L50-L220)

### 文件列表行与 RowData 映射

行数据来源是 `tab.visible`。每个 `RowData` 包含路径、名称、目录标志、索引、原始大小、压缩大小、修改时间和加密标志，视图还会根据 `is_archive` 决定预览是否进入内部压缩包模式。

视觉映射关系为：

| 视觉区域 | 数据来源 | 辅助函数 |
|---|---|---|
| 图标方块 | `file_visual_for(row.path, row.is_dir, palette.accent, palette.dark)` | `util.rs` |
| 名称 | `row.name` | 行文本 |
| 大小 | `row.size` | `format_size` |
| 压缩后 | `row.compressed` | `format_size_opt` |
| 修改时间 | `row.modified` | `format_date` |
| 比例 | `row.size` 与 `row.compressed` | `format_ratio` |
| 选择状态 | `selection.contains(&row.path)` | `BTreeSet<String>` |
| 行 ID | `tab_id` 和 `path` | ElementId |

每行都会构造以下无障碍属性：

- `aria_selected`
- `aria_label`，内容为名称、目录描述、加密标志、格式化大小和格式化日期
- `aria_position_in_set`
- `aria_size_of_set`

此外，行还实现了点击、右键菜单、悬停、鼠标移动、外部拖放负载和基于 Shift/Ctrl 的选择跳转逻辑。

**章节来源**
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)

### 搜索过滤与排序

搜索由输入框驱动的 `Change` 事件触发。典型顺序为：读取活动标签、清空选择、清空上次点击路径、清空当前预览路径、调用 `rebuild()`、重置滚动偏移、清理预览和悬停状态、刷新预览并通知更新。

过滤逻辑由 `app.rs` 调用 `compute_rows` 完成。当搜索为空时，先建立目录树并附加目录行，再为文件集合执行 `sort_rows`。搜索非空时跳过目录分组，直接按 `glob_or_contains` 匹配 `entry.path` 和 `entry.name()`。

当前暴露四列排序键：

| 列 | SortKey | 特点 |
|---|---|---|
| 名称 | `Name` | 忽略大小写，搜索时改为“搜索结果排序” |
| 大小 | `Size` | 按原始字节排序 |
| 压缩后 | `Compressed` | 缺失时使用 0 |
| 修改日期 | `Modified` | 缺失时使用 0 |

排序始终保证目录优先于文件。当搜索活跃时，列头名称改为“搜索结果”，这是容易遗漏的表观联动点，需要在产品文档和用户提示中保持一致。

```mermaid
flowchart TD
    Change["搜索输入变更"] --> Read["读取 activity tab.search"]
    Read --> Match{"与当前搜索相同"}
    Match -->|"相同"| Stop["提前返回"]
    Match -->|"不同"| Update["更新搜索并清空选择/预览"]
    Update --> Rebuild["tab.rebuild()"]
    Rebuild --> Filter["glob_or_contains 匹配路径与名称"]
    Filter --> Sort["sort_rows 目录优先并排序"]
    Sort --> Reset["重置 UniformList 滚动"]
    Reset --> Clean["清空预览与悬停"]
    Clean --> Notify["notify 触发视图刷新"]
```

**图示来源**
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/util.rs:196-245](file://src/util.rs#L196-L245)

### 预览面板与快速预览

预览面板由活跃标签决定预览宽度；没有活跃标签时为 0，有活动标签时以 `PREVIEW_WIDTH` 为目标，并通过弹簧平滑过渡。真实渲染宽度落在 `render_preview_panel` 内的 `div.w(width)`，外层容器同时以 `preview_width + preview_gap` 和 `pl(preview_gap)` 保持间距。

预览头部包含眼睛图标、截断文件名、“快速预览”按钮和关闭按钮。主体依次检查是否有活动预览、加载态、需要密码态、错误态、目录标志和 `payload`，最后输出底部元数据，如类型、大小、压缩后大小、修改时间、CRC 以及解压或浏览内部压缩包的操作。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1375-1420](file://src/ui.rs#L1375-L1420)
- [src/ui.rs:1700-1740](file://src/ui.rs#L1700-L1740)

### 模态弹窗与设置页

`render_modal` 统一处理六个弹窗，并以 `modal_shell(palette, animate, viewport_h, spec, body, footer, on_close)` 创建外壳。新增对话框应复用这一结构，不要自行实现遮罩、滚动体边界或淡入上移动画。

设置页由 `render_settings_content` 提供，分为三部分：

1. **外观**：通过 `choice_group` 展示 `AppearanceMode`，`segment_width` 为 104 像素，回调调用 `set_appearance(appearance, window, cx)`。
2. **交互**：通过 `toggle_row` 暴露 `archive_hover_preview`，回调调用 `set_hover_preview(enabled, cx)`。
3. **关于**：展示应用图标、版本、运行平台和受支持格式数量。

新增布尔设置时应先在 `Settings` 增加字段、默认值和 JSON 序列化键，再通过 `toggle_row` 绑定保存逻辑，并把过时键加入 `merge_value` 的废弃字段列表。

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/ui.rs:2730-2794](file://src/ui.rs#L2730-L2794)
- [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)

### 无障碍访问

当前可访问性覆盖了常见桌面场景：

| 项 | 当前实现 |
|---|---|
| 角色 | 列表、`ListItem`、`Button`、`MenuItem`、`Dialog`、`Status`、`Toolbar`、`RadioGroup` |
| 可访问标签 | 图标按钮、切换开关、关闭按钮、菜单行、预览容器、快速预览、列表本身、窗口控件组和段落标题都有 `accessibility_label` 或 `aria_label` |
| 选择 | 行上设置 `aria_selected` |
| 列表计数 | 行上设置 `aria_position_in_set` 与 `aria_size_of_set` |
| 焦点上下文 | 根视图、`FileList`、输入框、模态体和快速预览各自拥有焦点句柄 |
| 语言 | 设置行、行标签、菜单行和平台相关提示均为中文 |
| 键盘导航 | 窗口控件组支持左右方向键和 home/end，模态菜单支持 tab stop |

需要注意的风险是：列头箭头和静态标签并不是独立焦点元素；行只是整行拼出 `aria_label`，没有逐列的可聚焦节点。Segmented control 虽然使用 `RadioGroup` 并设置 `aria_label`，但选中轨道和指示器本身不参与读屏语义。若未来要提升读屏体验，应为关键列值增加更清晰的无障碍描述策略，不要让选择状态完全依赖颜色或轨道偏移。

**章节来源**
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/ui/components.rs:387-450](file://src/ui/components.rs#L387-L450)
- [src/ui/components.rs:700-830](file://src/ui/components.rs#L700-L830)

### 响应式布局

当前响应式规则主要由多个条件构成：

1. **预览面板宽度**：没有活动标签时为 0，有活动标签时以 `PREVIEW_WIDTH` 为上限，并通过弹簧平滑过渡。
2. **紧凑布局判定**：`center_width` 是从窗口宽度减去两端工作区边距、侧边栏宽度、`PANE_GAP`、预览宽度及预览间距推导出来的；小于 `COMPACT_VIEWPORT_WIDTH` 即 1000 像素时启用更宽松的紧凑分支。
3. **全屏/最大化标题栏**：圆角从 10 像素变为 0，并可能显示底部分割线。
4. **平台相关功能**：macOS 显示 Finder 快速操作和服务，Windows 显示资源管理器和“打开系统默认应用”按钮。
5. **快速预览裁剪**：最大宽高取“视口减固定留白”与硬编码最大值的较小者。
6. **模态高度**：由 `viewport_h - 76` 与 300 的最小值决定。

若要适配更大或更小窗口，应扩展宽度分支或隐藏次要列，而不是无限缩小字号或固定列宽。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui/configuration_window.rs:110-172](file://src/ui/configuration_window.rs#L110-L172)

### 跨平台视觉一致性

跨平台一致性主要由三处保障：

1. 字体族在 `theme.rs` 的 `apply` 中按 `cfg!(target_os = ...)` 指定 `SF Mono`、`Cascadia Mono`、`JetBrains Mono`。
2. 颜色由 `Palette::new(dark)` 给出，视图只读取 Token。
3. `app.rs` 监听系统窗口外观，当 `AppearanceMode::System` 时自动切换 `system_dark` 并重新应用主题。

标题栏双击行为在不同平台上确实不同：macOS 走原生逻辑，Windows 主要通过拖拽区域配合系统按钮，Linux 显式调用 `zoom_window()`。这是符合平台习惯的差异，不是视觉缺陷。

**章节来源**
- [src/theme.rs:200-223](file://src/theme.rs#L200-L223)
- [src/theme.rs:295-317](file://src/theme.rs#L295-L317)
- [src/ui.rs:230-320](file://src/ui.rs#L230-L320)

## 依赖关系分析

```mermaid
graph LR
    Ui["ui.rs 视图"] --> Components["ui/components.rs 共享组件"]
    Ui --> App["app.rs TabState"]
    Ui --> Theme["theme.rs Palette"]
    Ui --> Util["util.rs 工具"]
    Ui --> Engine["engine 类型"]
    Ui --> Kit["gpui-kit 组件"]
    Settings["settings.rs Settings"] --> App
    Settings --> Theme
    App --> Settings
    App --> Engine
    Util --> Kit
    Theme --> Kit
    Components --> Theme
    Components --> Util
    Association["association_view.rs"] --> ConfigWindow["configuration_window.rs"]
    ConfigWindow --> Ui
    Archive["archive_window.rs"] --> Ui
```

**图示来源**
- [src/ui.rs:1-30](file://src/ui.rs#L1-L30)
- [src/ui/components.rs:1-30](file://src/ui/components.rs#L1-L30)
- [src/theme.rs:1-20](file://src/theme.rs#L1-L20)
- [src/settings.rs:1-12](file://src/settings.rs#L1-L12)

### 组件耦合评价

| 依赖方向 | 耦合程度 | 建议 |
|---|---|---|
| `ui.rs` → `components.rs` | 中 | 已通过子模块和共享 API 收敛通用 UI，新增公共视觉部件应继续放入此模块 |
| `ui.rs` → `app.rs` | 高 | 视图持有引用并对 `TabState` 发起更新，应保持公开 API 稳定 |
| `ui.rs` → `theme.rs` | 低 | 仅读取 `Palette`，不反向修改主题 |
| `ui.rs` → `util.rs` | 低 | 纯函数和轻量结构，适合在多个视图中复用 |
| `ui.rs` → `settings.rs` | 低 | 当前视图只读取配置，持久化由应用层触发 |
| `ui.rs` → `engine` | 中 | 引用 `ArchiveEntry`、`PreviewPayload`、`CreateFormat` 等类型，不应在此层解析归档 |
| `ui.rs` → `configuration_window` / `archive_window` / `association_view` | 中 | 子模块依赖主模块导出的常量与 `Palette`，应避免让主模块反向依赖页面状态的具体字段 |

`theme.rs` 和 `util.rs` 都不依赖 UI 层，是最干净的下游依赖。`components.rs` 对外部只暴露共享组件 API，不再散开动画常量、卡片基类和模态壳实现。

**章节来源**
- [src/ui.rs:1-30](file://src/ui.rs#L1-L30)
- [src/ui/components.rs:1-30](file://src/ui/components.rs#L1-L30)
- [src/theme.rs:1-20](file://src/theme.rs#L1-L20)
- [src/util.rs:1-12](file://src/util.rs#L1-L12)

## 性能考量

当前实现已经采用了几项性能友好实践：

- 文件列表通过 `uniform_list` 仅渲染可视范围的行。
- 列表元素使用基于 `tab_id` 和 `path` 的稳定 ID。
- 行数据、选择集和可见行使用可克隆或共享类型，减少闭包持有的生命周期复杂度。
- 动画通过 `animate_element` 包裹，并在 `cx.reduce_motion()` 为真时退化为静默渲染。
- 预览面板宽度通过弹簧动画平滑过渡，避免硬切引起的频繁完整重排。
- 悬停预览和快速预览任务调度避免了阻塞主线程。
- 窗口控制菜单使用 `menu_progress` 与 `last_menu` 同步，避免内存泄漏。

需要关注的问题：

- 每行调用 `file_visual_for` 和 `format_ratio`。对于大归档会产生字符串分配、哈希比较和十六进制解析；必要时可在 `RowData` 或行构建阶段缓存可视化结果。
- `compute_rows` 每次搜索或排序都重建整个可见行数组，属于线性重建。
- 行闭包捕获了大量弱引用和行副本；极端数量下应监控内存增长。
- 选择条高度使用绝对定位，与行高 `ROW_HEIGHT - 2 * LIST_ROW_MARGIN` 强耦合；调整任一高度时都应同步校验。
- `switch_control` 与 `switch_thumb_x` 相关的滑动已由 `components.rs` 中的 `Switch` 或共享开关组件接管，应在新增设置时沿用现有弹簧控制器。

**章节来源**
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

## 排障指南

| 现象 | 可能原因 | 排查位置 |
|---|---|---|
| 预览面板不出现 | `preview_width` 为 0 或活动标签不存在 | `render_main` 与 `render_preview_panel` |
| 搜索无结果 | 路径与名称都不匹配，或搜索值未触发 `rebuild()` | `app.rs` 的搜索处理与 `compute_rows` |
| 排序无变化 | 列头点击未命中活动标签 | `render_column_header` 与 `sort_header` |
| 文件大小为零 | 条目未提供大小或处于目录聚合阶段 | `RowData` 与 `compute_rows` |
| 压缩比为“—” | 原始大小或压缩大小为 0 | `util.rs` 的 `format_ratio` |
| 日期显示“—” | 时间为 `None` 或本地时间解析失败 | `util.rs` 的 `format_date` |
| 图标分类错误 | 扩展名为空、大写或非白名单 | `util.rs` 的 `file_visual_for` |
| 暗色对比度差 | 未在 `Palette::new(dark)` 中调整对应 token | `theme.rs` 的 `apply` |
| 名称列显示“搜索结果” | 搜索输入非空 | `render_column_header` |
| 设置修改无效 | 视图未读取最新配置或未保存 | `settings.rs` 的 `load` 与 `save` |
| 搜索框始终不出现 | `has_docs` 为假 | `render_titlebar` |
| 模态高度异常 | 未传入有效 `viewport_h` 或 `max_h` 被 clamp 到 300 | `components.rs` 的 `modal_shell` |
| 窗口控件未随键盘导航 | 未设置正确的 `tab_stop` | `components.rs` 的 `window_controls` |
| 预设选中轨道偏移错误 | 段宽、段数和 offset clamp 不一致 | `components.rs` 的 `choice_group` |
| 归档预览无法恢复 | 内部压缩包层缺少 `index`，导致 `preview_path` 定位失败 | `src/engine/read.rs` |

修复优先级通常为：工具函数 → 模型重建与通知 → 主题 Token → 视图条件 → 共享组件外壳 → 动作路由。

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/util.rs:76-195](file://src/util.rs#L76-L195)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

## 结论

`src/ui.rs` 完成了从单一大文件向“业务视图 + 子模块 + 共享组件模块”的结构收敛。`components.rs` 承担了动画常量、缓动曲线、`animate_element`、卡片与对话框外壳、图标按钮、切换行、段落标题、元数据行、遮罩、菜单行、窗口控件和 segmented control 等通用视觉职责；`archive_window.rs`、`configuration_window.rs` 和 `association_view.rs` 把复杂的网格交互、配置页内容和平台相关设置剥离出去；主文件专注于 ZipBox 的行布局、列头映射、预览面板、搜索联动和模态分发。

这次重构带来四个主要改进：

1. **尺寸与布局常量集中**。`ROW_HEIGHT` 调整为 36 像素，并新增 `WORKSPACE_GUTTER`、`TOOLBAR_HEIGHT`、`COMPACT_VIEWPORT_WIDTH`、`LIST_ROW_PADDING`、`LIST_ROW_MARGIN` 以及 `COL_*` 系列列宽，使文件行、列头和两侧面板具备统一度量基准。
2. **共享组件统一入口**。`card_base`、`modal_shell`、`meta_row`、`toggle_row`、`icon_button`、`menu_separator`、`context_item`、`DialogSpec`、`section_title`、`kit_button`、`settings_section`、`choice_group`、`form_input`、`field_error`、`error_state` 和动画封装集中到 `components.rs`，避免在业务视图中重复实现相同的圆角、阴影、对话框高度、预设轨道和压感动画。
3. **模态高度可控**。`modal_shell` 现在接收 `viewport_h`，确保对话框在任意屏幕分辨率下最多占据 `viewport_h - 76`，并至少有 300 像素。
4. **预设控件轨道对齐**。`choice_group` 通过 `spring((id, "selection"), width * selected, morph_spring())`、`clamp(Pixels::ZERO, width * count.saturating_sub(1))` 和固定 `inset` 保证指示器精确居中于选项；`segment_width` 由调用方指定，避免硬编码 104 像素扩散到解压范围、同名文件等其他预设。

此外，`title_bar_segmented`、`scrollbar`、`slider_bar`、`link_active`、`table_active_border`、`description_list_label`、`group_box`、`caret`、`popovers`、`tooltip`、`tab_bar`、`status_bar`、`overlay`、`window_border`、`progress_bar`、`drop_target` 和 `drag_border` 等调色板 token 都已映射到 `gpui-kit` 的 `theme.colors.*`，使组件库、表格、开关、滑块、链接、标签页和覆盖层都能一致反映当前 `Palette`。

后续仍应重点完善的地方包括：为每列补充明确的无障碍描述；缓存每行的视觉分类以降低大规模列表成本；扩展响应式分支让预览面板和列宽平滑过渡；持续把遗留的内联样式迁移为 `Palette` 或 `components.rs` 提供的共享组件；并在归档恢复场景中验证内部压缩包的 `index`、预览路径和文件列表能保持同步。

## 附录：扩展字段、布局与响应式实操

本节给出可直接执行的步骤，避免复制整段代码。所有路径都以仓库根相对 `src/ui.rs`、`src/ui/components.rs`、`src/theme.rs`、`src/settings.rs`、`src/util.rs` 和 `src/app.rs` 为准。

### 新增一列显示字段

1. 在 `RowData` 中补齐字段；若引擎尚未提供，需在 `compute_rows` 或 `archive` 读取路径生成。
   - 数据结构位于 [src/app.rs:120-160](file://src/app.rs#L120-L160)。
   - 行构造位于 [src/app.rs:185-250](file://src/app.rs#L185-L250)。

2. 在 `render_column_header` 中加入新的 `sort_header` 或静态列。如果需要固定宽度，请使用 `COL_*` 常量；如果希望按比例伸缩，请让它继承 Flex 主轴上的剩余空间。
   - 列头位于 [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)。

3. 在行元素中插入该列。行本身是 `h_flex()`，建议使用 `gap`、固定宽度、`truncate` 或 `flex_1` 管理排版。
   - 行元素位于 [src/ui.rs:350-600](file://src/ui.rs#L350-L600)。

4. 如果列参与排序，请在 `sort_rows` 中添加分支，并确保目录仍排在文件前面。
   - 排序逻辑位于 [src/app.rs:185-250](file://src/app.rs#L185-L250)。

5. 若该列对用户阅读重要，请把结果加入行的 `aria_label`，不要只靠悬浮提示。
   - 无障碍标签拼接位于 [src/ui.rs:350-600](file://src/ui.rs#L350-L600)。

### 新增一行行高以外的尺寸变化

如果只需要调整单行列高，不要改动 `ROW_HEIGHT`，因为它是列表整体高度基准。如果整行视觉都需要抬高，应先评估：

1. 图标是否仍是 18 像素。
2. 行高度是否同步使用 `ROW_HEIGHT - 2.0 * LIST_ROW_MARGIN`。
3. 行内 `my(px(LIST_ROW_MARGIN))` 和选中竖条高度是否仍能对齐。
4. 列表滚动偏移是否仍按 `ROW_HEIGHT * index` 估算坐标。
5. 快速预览或弹出菜单是否假设了行高。

**章节来源**
- [src/ui.rs:20-40](file://src/ui.rs#L20-L40)
- [src/ui.rs:350-600](file://src/ui.rs#L350-L600)

### 调整主工作区与预览面板布局

主容器宽度大致为：

```
窗口宽度 - 2 × WORKSPACE_GUTTER - SIDEBAR_WIDTH - PANE_GAP - preview_width - preview_gap
```

若要让面板随窗口自动缩放或隐藏次要列：

1. 先把 `16.0`、`1000.0`、`36.0`、`8.0`、`120.0`、`84.0` 这类数字改为对应的 `WORKSPACE_GUTTER`、`COMPACT_VIEWPORT_WIDTH`、`ROW_HEIGHT`、`LIST_ROW_PADDING`、`COL_MODIFIED`、`COL_SIZE` 常量。
2. 在 `render_main` 中基于窗口宽度和预设阈值切换紧凑分支，不要直接比较 `preview_width == 0`。
3. 在 `render_column_header` 中使用紧凑分支控制“压缩后”列，让“比例”只在足够空间时显示。
4. 检查预览底部元数据在窄面板下是否换行异常。
5. 如需进一步缩小宽度，优先隐藏次要列，而不是继续压缩圆角和间距。

**章节来源**
- [src/ui.rs:20-40](file://src/ui.rs#L20-L40)
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)

### 新增设置开关并双向联动

1. 在 `Settings` 中增加字段、默认值和 `serde` 标签；如有历史旧键，加入 `merge_value` 的废弃字段列表。
   - 配置结构位于 [src/settings.rs:1-77](file://src/settings.rs#L1-L77)。

2. 在 `render_main`、列头、预览或悬停预览中读取该字段。
   - 主面板条件参考 [src/ui.rs:535-610](file://src/ui.rs#L535-L610)。

3. 在设置弹窗中添加 `toggle_row`，并把点击回调写入保存路径。
   - 切换组件位于 [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)。
   - 设置壳层位于 [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)。

4. 为开关添加标题、描述和键盘焦点语义。

**章节来源**
- [src/settings.rs:40-77](file://src/settings.rs#L40-L77)
- [src/ui.rs:2730-2794](file://src/ui.rs#L2730-L2794)
- [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)

### 调整预设组件（Segmented Control）轨道与选择指示器

`choice_group` 已经通过 `spring((id, "selection"), width * selected, morph_spring())`、`clamp(Pixels::ZERO, width * count.saturating_sub(1))` 和固定 `inset` 实现轨道对齐。新增选项时应优先改变 `options` 而非手写 left/margin。

操作步骤：

1. 检查 `ChoiceGroupSpec.segment_width` 是否能容纳最长 label，必要时增大而不是缩小 `width`。
2. 确认 `options.len()` 大于 0，否则 `selected` 定位可能出现越界。
3. 若某预设宽度差异较大，改用各自的 `ChoiceGroupSpec`，不要把 104 像素复制到所有预设。
4. 保持 `offset.clamp(Pixels::ZERO, width * count.saturating_sub(1) as f32)`，使首项和第 N 项都能对齐到容器内边缘。
5. 保持 `border_1` 与 `separator` 配色，避免选中轨道与分组底色混淆。

示例用法见解压范围的“全部项 / 选中项”和“覆盖 / 跳过 / 自动重命名”两个 `ChoiceGroupSpec`：

- 范围预设：`segment_width = 144.0`，位于 [src/ui.rs:2358-2410](file://src/ui.rs#L2358-L2410)。
- 冲突策略预设：`segment_width = 88.0`，位于 [src/ui.rs:2432-2490](file://src/ui.rs#L2432-L2490)。
- 基础实现：[src/ui/components.rs:387-450](file://src/ui/components.rs#L387-L450)。

**章节来源**
- [src/ui/components.rs:387-450](file://src/ui/components.rs#L387-L450)
- [src/ui.rs:2358-2490](file://src/ui.rs#L2358-L2490)

### 新增文件分类或扩展名

1. 在 `file_visual_for` 的扩展名 match 分支中添加后缀。
2. 若需要全新图标，请先确认 `gpui_kit::assets::IconName` 中是否存在可用资源。
3. 若需要新语义颜色，先在 `Palette` 中扩展 Token，再由 `apply` 映射到 `gpui-kit` 的 `theme.colors.*`。
4. 中文标签必须与已有分类风格保持一致。
5. 在行列表、预览底部、快速预览和 Tooltip 中校验显示一致性。

**章节来源**
- [src/util.rs:98-195](file://src/util.rs#L98-L195)
- [src/theme.rs:20-223](file://src/theme.rs#L20-L223)

### 使用共享动画与入口示例

不要直接在业务视图中定义 `Duration`、`cubic_bezier`、`Motion*` 数值或 `animate_element` 实现。新增动画入口的步骤为：

1. 若时长不在 `MOTION_FADE`、`MOTION_FAST`、`MOTION_STANDARD`、`MOTION_ENTER` 范围内，先在 `components.rs` 追加常量。
2. 复用 `ease_enter()` 或 `ease_standard()`，不要散落独立的贝塞尔参数。
3. 将待动画元素交给 `animate_element`，首参传入 `!cx.reduce_motion()`。
4. 在 animator 中只修改 `opacity`、`mt`、`translate_x`、`width` 等可动画属性。
5. 若动画涉及 DOM 层级变化，请确认 `ElementId` 保持不变，避免 GPUI 重建整棵树。

**章节来源**
- [src/ui/components.rs:63-105](file://src/ui/components.rs#L63-L105)
- [src/ui/components.rs:35-60](file://src/ui/components.rs#L35-L60)

### 修改或新增按钮与开关的交互动词表

凡是 `Button`、图标按钮、模态关闭按钮、删除按钮或可点击卡片，都应保持 hover、focus 和 active 三种状态：

| 状态 | 推荐表现 | 注意事项 |
|---|---|---|
| 空闲 | 默认背景、文字与图标颜色 | 不要过度降低对比度 |
| hover | 使用 `palette.hover` 或对应语义色，并提高透明度 | 禁用项不应响应 hover |
| focus | 显示 `selection_indicator` 或 `colors.ring` 边框 | 可通过 `focus_visible` 控制 |
| active | 使用 `palette.selected` 或更低透明度，模拟下压 | 点击后立即恢复，不要常驻 |

新增开关时应复用 `toggle_row` 和 `Switch`，不要自建 `switch_control`；开关文案应由 `title` 和 `description` 拼接成完整的中文朗读标签。

**章节来源**
- [src/ui/components.rs:108-118](file://src/ui/components.rs#L108-L118)
- [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)
- [src/ui.rs:230-320](file://src/ui.rs#L230-L320)

### 新增 macOS 与 Windows 平台相关视图

1. 在 `configuration_window.rs` 的 `render_configuration_workspace` 中追加平台相关的导航项和滚动区。
2. 在 `association_view.rs` 中对同一扩展名行做差异化渲染：
   - macOS：当 `state.pending == Some(extension)` 时按钮显示“等待系统确认…”，并把可访问标签改为等待确认语义。
   - Windows：当格式已登记时显示“打开系统默认应用”主按钮，点击调用 `open_default_apps(cx)`。
3. 保持 `disabled(pending)` 防止系统在后台确认期间重复提交。
4. 为按钮附加 `accessibility_label` 和 Tooltip，使非直观操作对读屏用户仍有意义。

**章节来源**
- [src/ui/configuration_window.rs:11-172](file://src/ui/configuration_window.rs#L11-L172)
- [src/ui/association_view.rs:1-207](file://src/ui/association_view.rs#L1-L207)

### 归档恢复与键盘导航要点

行列表在 `F10+Shift` 时定位到当前预览所在行或第一行，再把坐标传回 `open_row_menu`。若新增列改变了水平起始坐标，应同步调整菜单定位的 `x`，例如 `bounds.left() + px(28.0)`。若归档预览路径失效，应通过 `tab.preview_path` 重新匹配 `tab.visible`，而不能只依赖行下标。

**章节来源**
- [src/ui.rs:350-460](file://src/ui.rs#L350-L460)