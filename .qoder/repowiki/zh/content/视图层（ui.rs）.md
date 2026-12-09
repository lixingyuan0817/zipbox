# 视图层（ui.rs）

<cite>
**本文引用的文件**
- [src/ui.rs](file://src/ui.rs)
- [src/ui/components.rs](file://src/ui/components.rs)
- [src/theme.rs](file://src/theme.rs)
- [src/settings.rs](file://src/settings.rs)
- [src/util.rs](file://src/util.rs)
- [src/app.rs](file://src/app.rs)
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

`src/ui.rs` 是 ZipBox 的 GPUI 视图实现层，负责窗口根视图、自定义标题栏、侧边导航、工具栏、列头、压缩包文件列表、预览面板、悬停预览、快速预览、上下文菜单和模态弹窗。它不承担压缩算法逻辑，而是把 `app.rs` 中 `TabState`、`ArchiveEntry`、`PreviewPayload` 等状态映射为界面元素，并通过 `theme.rs` 的调色板、`settings.rs` 的用户配置以及 `util.rs` 的文件视觉化工具获得颜色、文本格式、图标语义和辅助行为。

该文件的当前职责可以概括为：

- 构建自顶向下的视图树，并按覆盖层次叠加任务卡片、Toast、悬停预览、上下文菜单、快速预览和模态框。
- 通过 `on_action` 把打开压缩包、搜索、切换预览、打开设置、关闭标签页、全选、选择移动、打开选中项、返回父目录、删除、快速预览、退出等动作路由到应用层处理函数。
- 调用 `uniform_list`、`animate_element`、`spring` 等库能力完成虚拟化列表、入场动画、滑入宽度以及开关弹簧物理。
- 使用 `Palette` 中的 Token 输出像素级背景、边框、前景、选择、提示区和控件样式。
- 把用户偏好 `show_preview` 与 `hover_preview` 转换为布局分支与可见性判断。
- 利用 `row.path`、`row.is_dir`、`format_ratio`、`file_visual_for` 生成统一的图标、色块、中文分类标签和可读比例。

模块顶部统一引入 GPUI 组件、引擎类型、主题、设置和应用状态，并声明新的行高、列宽、工作区边距与左右面板间距：

| 类别 | 代表成员 |
|---|---|
| 行高 | `ROW_HEIGHT = 40.0` |
| 列宽度 | `COL_LOCK = 16.0`、`COL_SIZE = 88.0`、`COL_PACKED = 84.0`、`COL_MODIFIED = 122.0`、`COL_RATIO = 54.0` |
| 布局间距 | `WORKSPACE_PADDING = 12.0`、`PANE_GAP = 12.0` |
| 面板宽度 | `SIDEBAR_WIDTH = 228.0`、`PREVIEW_WIDTH = 324.0` |
| 窗口控制圆角 | `WINDOW_CAPSULE_*` |

[无源代码引用]

## 模块结构

当前视图实现由两个子模块组成：

| 模块或区块 | 主要职责 |
|---|---|
| `mod components` | 提供动画常量、缓动曲线、`animate_element`、`card_base`、`icon_button`、`section_title`、`tiny_pill`、`toggle_row`、`meta_row`、`modal_backdrop`、`DialogSpec`、`modal_shell`、菜单行类型和 `context_item` 等通用视图部件。 |
| `mod shelf_view` | 提供“抽屉文档盒”视图渲染，用于从应用状态读取 Shelf 相关条目并展示可点击入口。 |
| 导入和常量 | 统一引入 `gpui_kit`、引擎类型、`Palette`、`Settings`、`App`，并定义表格列宽、尺寸和窗口控制区计算常量。 |
| `ZipBoxApp::render` | 挂载根视口、标题栏、主内容和状态栏，按需追加任务卡片、悬停预览、上下文菜单、快速预览、Toast 和模态弹窗，再集中注册全局动作。 |
| `render_titlebar` | 绘制可拖拽标题栏、应用图标、活动文档标题、文档切换菜单、窗口控制按钮和按 `has_docs` 条件显示的搜索输入区域。 |
| `render_main` | 根据活跃标签和 `preview_width` 动态计算预览面板弹簧宽度、左右间距与中心区域宽度。 |
| `render_sidebar` | 渲染左侧侧边栏，其中包含文档切换菜单和“抽屉文档盒”导航入口。 |
| `render_center` | 无活动标签时渲染欢迎页和外路径拖放目标；有标签页后渲染工具栏、列头、文件行、空文件夹提示。 |
| `render_column_header` | 输出名称、大小、压缩后、修改日期和比例列，并在搜索活跃时为名称列显示“搜索结果”。 |
| `render_preview_panel / render_preview_*` | 以 `PREVIEW_WIDTH` 为基础输出头部、滚动主体和底部元信息；内部分派图片、文本、Markdown、Hex、解密和目录行为。 |
| `render_modal / render_settings_modal` | 使用 `modal_shell` 渲染新建压缩包、解压、密码、重命名、确认和设置六个对话框。 |
| 悬浮预览与快速预览 | 分别渲染鼠标附近小预览和全屏快速预览，并负责焦点与遮挡层。 |
| 上下文菜单与工具 | 提供行菜单、更多菜单、抽屉文档菜单、错误态和截断文本预览。 |

```mermaid
graph TB
    Root["ZipBoxApp 根视图"] --> TitleBar["render_titlebar<br/>标题栏与搜索输入"]
    Root --> Main["render_main<br/>计算预览面板宽度"]
    Main --> Sidebar["render_sidebar<br/>侧边栏"]
    Main --> Center["render_center<br/>工具栏、列头、文件行、空态"]
    Main --> Preview["render_preview_panel<br/>右侧预览面板"]
    Center --> ColumnHeader["render_column_header<br/>名称/大小/压缩后/修改日期/比例"]
    Center --> FileList["uniform_list<br/>每行 file_visual_for 与 format_ratio"]
    Preview --> PreviewBody["预览头部/正文/底部元数据"]
    Root --> Modal["render_modal<br/>使用 components::modal_shell"]
    Root --> QuickLook["render_quicklook<br/>全屏快速预览"]
    Root --> Hover["render_hover_preview<br/>鼠标悬停预览"]
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)
- [src/ui.rs:261-430](file://src/ui.rs#L261-L430)
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:625-660](file://src/ui.rs#L625-L660)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/ui.rs:1700-1740](file://src/ui.rs#L1700-L1740)
- [src/ui.rs:3774-3960](file://src/ui.rs#L3774-L3960)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

### 根视图与覆盖层装配

`ZipBoxApp::render` 先建立垂直布局的根视图，然后依次添加标题栏、占据剩余空间的中心容器和状态栏。随后根据运行期条件加入覆盖层：

1. 存在任务且未处于快速预览时显示作业卡片。
2. 当 `hover` 存在、快速预览未激活、无模态和菜单，并且满足没有预览面板、或预览指向不同文件时，显示悬停预览。
3. 存在菜单时显示上下文菜单。
4. 存在快速预览时显示全屏预览。
5. Toast 在不存在编辑型快速预览时显示。
6. 存在模态时显示模态弹窗。

最后统一注册 `OpenFile`、`NewArchive`、`ExtractAction`、`TogglePreview`、`FocusSearch`、`SettingsAction`、`CloseTab`、`SelectAllFiles`、各类选择移动、`OpenSelection`、`GoParent`、`DeleteSelection`、`QuickLookAction`、`EscapeAction` 和 `QuitZipBox` 动作。这些绑定构成了 UI 层与应用层的主要交互接口。

```mermaid
flowchart TD
    Root["ZIPBOX 根视口"] --> TitleBar["标题栏"]
    Root --> CenterMain["中央容器"]
    CenterMain --> StatusBar["状态栏"]
    Root --> JobCard{"是否存在作业"}
    JobCard -->|"是"| Card["JobCard"]
    Root --> HoverLayer{"是否需要悬停预览"}
    HoverLayer -->|"是"| Hover["悬停预览"]
    Root --> Menu{"是否存在菜单"}
    Menu -->|"是"| Context["上下文菜单"]
    Root --> QL{"是否存在快速预览"}
    QL -->|"是"| QuickLook["全屏快速预览"]
    Root --> Toast{"是否存在 Toast"}
    Toast -->|"是"| ToastView["Toast"]
    Root --> Modal{"是否存在模态"}
    Modal -->|"是"| Shell["modal_shell"]
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)
- [src/ui.rs:3774-3960](file://src/ui.rs#L3774-L3960)

## 核心组件与常量

### 布局常量

| 常量 | 值 | 用途 |
|---|---|---|
| `ROW_HEIGHT` | `40.0` | 文件行基础高度。实际行元素使用 `ROW_HEIGHT - 2.0` 作为内联高度，上下各留约 1 像素外边距。 |
| `COL_LOCK` | `16.0` | 选择指示条所占空间，避免名称列因选中竖条而偏移。 |
| `COL_SIZE` | `88.0` | “大小”列固定宽度。 |
| `COL_PACKED` | `84.0` | “压缩后”列固定宽度。 |
| `COL_MODIFIED` | `122.0` | “修改日期”列固定宽度。 |
| `COL_RATIO` | `54.0` | “比例”列固定宽度。 |
| `WORKSPACE_PADDING` | `12.0` | 左右两侧主内容区的水平安全边距。 |
| `PANE_GAP` | `12.0` | 侧边栏与中心列表、中心列表与预览面板之间的间距。 |
| `SIDEBAR_WIDTH` | `228.0` | 左侧侧边栏宽度。 |
| `PREVIEW_WIDTH` | `324.0` | 右侧预览面板目标宽度。 |

新增列时应优先复用 `COL_*` 常量，不要把宽度字面量复制到多个渲染位置。若某列需要弹性伸缩，应明确说明它是居左、居右还是跟随 `flex_1`。

### 共享组件迁移结果

动画常量、缓动函数、`animate_element`、卡片外壳、对话框外壳、图标按钮、段落标题、徽标小药丸、设置行、元数据行、遮罩和菜单项都已迁移到 `src/ui/components.rs`。`src/ui.rs` 现在只保留具体业务视图组装代码，并通过 `use components::*;` 获取共享部件。

| 组件 | 所在位置 | 作用 |
|---|---|---|
| `MOTION_FADE`、`MOTION_FAST`、`MOTION_STANDARD`、`MOTION_ENTER` | `components.rs` | 统一的 120、160、240、280 毫秒时长。 |
| `ease_enter()`、`ease_standard()` | `components.rs` | 基于 `cubic_bezier` 的快加速与标准过渡曲线。 |
| `animate_element(animate, id, animation, element, animator)` | `components.rs` | 当 `reduce_motion()` 为真时退化为静默渲染。 |
| `card_base(palette)` | `components.rs` | `RADIUS_SURFACE`、面板背景、边框和裁剪外壳。 |
| `dialog_surface(palette)` | `components.rs` | 对话框表面、`RADIUS_SURFACE`、阴影和边框。 |
| `icon_button(id, icon, tip)` | `components.rs` | 幽灵按钮 + 16 像素图标 + tooltip + `accessibility_label`。 |
| `toggle_row(id, title, description, enabled, palette, on_change)` | `components.cs` | 使用 `Switch` 的双行设置项。 |
| `meta_row(label, value, palette)` | `components.rs` | 预览底部的键值元数据行。 |
| `modal_backdrop()` | `components.rs` | 覆盖全屏透明遮罩。 |
| `modal_shell(...)` | `components.rs` | 接收 `viewport_h`，限制对话框最大高度并包装淡入上移动画。 |
| `menu_separator`、`MenuRow`、`MenuClick`、`MenuItemState`、`context_item` | `components.rs` | 行上下文菜单与抽屉菜单的统一渲染项。 |

**章节来源**
- [src/ui.rs:1-30](file://src/ui.rs#L1-L30)
- [src/ui.rs:36-48](file://src/ui.rs#L36-L48)
- [src/ui/components.rs:35-60](file://src/ui/components.rs#L35-L60)
- [src/ui/components.rs:63-105](file://src/ui/components.rs#L63-L105)
- [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)
- [src/ui/components.rs:238-315](file://src/ui/components.rs#L238-L315)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

### 列头与行布局

`render_column_header` 以 32 像素高横轴布局输出四列排序头，并根据紧凑模式隐藏“压缩后”，然后在末尾输出 54 像素宽的“比例”文本标签。名称列为 16 像素锁位占位加上 `sort_header`；大小、修改日期带固定宽度；搜索活跃时，“名称”会被替换为“搜索结果”，因此对名称列执行排序实际上是在切换搜索结果排序顺序。

行渲染通过均匀列表分配范围。每个单元格使用 `ElementId::Name` 组合 `tab_id` 和 `path`。行高度为 `ROW_HEIGHT - 2.0`，左右内边距 8 像素，垂直边距 1 像素。选中状态会插入一个左侧绝对定位、宽度 3 像素的 `selection_indicator` 竖条；其余状态下行内不填充底色，但 hover 时使用 `palette.hover`，active 时使用 `palette.selected`，已选行则在 hover 与 active 之间回退到对应的高亮 Token。

**章节来源**
- [src/ui.rs:625-660](file://src/ui.rs#L625-L660)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/ui.rs:700-845](file://src/ui.rs#L700-L845)

### 预览面板

`render_main` 会根据活跃标签决定 `preview_target`：有活动标签时使用 `px(PREVIEW_WIDTH)`，否则使用 0。随后用 `spring("preview-panel-width", ...)` 驱动平滑展开或收起，并使用 `.clamp(px(0.0), px(PREVIEW_WIDTH))` 防止越界。真实渲染宽度仍落在 `render_preview_panel` 内的 `div.w(width)`，外层容器同时以 `preview_width + preview_gap` 和 `pl(preview_gap)` 保持间隔。

预览头部包含眼睛图标、截断文件名、“快速预览”按钮和关闭按钮。主体依次检查是否有活动预览、加载态、需要密码态、错误态、目录标志和 `payload`，最后输出底部元数据，如类型、大小、压缩后大小、修改时间、CRC 以及解压或浏览内部压缩包的操作。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1375-1420](file://src/ui.rs#L1375-L1420)
- [src/ui.rs:1700-1740](file://src/ui.rs#L1700-L1740)

### 模态外壳与设置页

`render_modal` 根据 `Modal` 枚举分发至新建、解压、密码、重命名、确认和设置对话框。所有对话框共享 `modal_backdrop`、`modal_shell`、对话框焦点、点击遮罩停止传播、Esc 关闭处理和动画参数。

`modal_shell` 现在接收 `viewport_h: Pixels`，并计算 `max_h = (viewport_h - px(76.0)).max(px(300.0))`。这意味着无论对话框体如何增长，其最大高度都不会超出视口减 76 像素，最小也有 300 像素。外壳使用 `dialog_surface`，宽度由传入的 `DialogSpec.width` 确定，头部承载 `title`、可选 `subtitle` 和关闭按钮，中间是可纵向滚动的 `#modal-body`，底部是带分隔线的页脚区域。

设置页通过 `TogglePreview` 和 `hover_preview` 开关驱动界面行为：

| 设置项 | 默认值 | 视图副作用 |
|---|---:|---|
| `appearance` | `System` | 通过应用层重新应用深色主题和标题栏外观 |
| `show_preview` | `true` | 决定是否渲染右侧预览面板；当 `preview_width` 非零时，主容器会把预览面板加入布局 |
| `hover_preview` | `true` | 作为设置页开关，影响鼠标悬停预览功能的可用性 |

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:3774-3960](file://src/ui.rs#L3774-L3960)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

### 文件视觉化与工具协作

`util.rs` 的 `file_visual_for(path, is_dir, accent, dark)` 是图标、颜色和中文标签的唯一事实源：

| 返回值 | 含义 |
|---|---|
| `icon` | `gpui_kit::assets::IconName`，包括 `Folder`、`FileArchive`、`FileImage`、`FileVideoCamera`、`FileMusic`、`FileCode`、`FileBraces`、`FileSpreadsheet`、`FileText`、`FileBox` 或兜底的 `File`。 |
| `color` | 针对浅色主题做了明度上限处理后的图标前景色。 |
| `label` | “文件夹”“压缩包”“图像”“视频”“音频”“代码”“配置”“表格”“PDF”“文本”“文稿”“演示文稿”“安装包”“文件”。 |

配套函数还包括 `format_size`、`format_size_opt`、`format_ratio`、`format_date`、`format_date_full` 和 `glob_or_contains`。前者用于行大小、预览底部信息和比例显示；后者支持简单 glob 和普通子串匹配。

**章节来源**
- [src/util.rs:28-57](file://src/util.rs#L28-L57)
- [src/util.rs:76-97](file://src/util.rs#L76-L97)
- [src/util.rs:98-195](file://src/util.rs#L98-L195)
- [src/ui.rs:725-750](file://src/ui.rs#L725-L750)

## 架构总览

视图层仍然遵循单向数据流：状态变化来自 `app.rs`，UI 只转发事件；真正排序、重建可见列表和清理任务由模型层承担。典型流程如下：

```mermaid
sequenceDiagram
    participant User as "用户"
    participant View as "ui.rs 视图"
    participant Components as "components.rs 共享组件"
    participant Model as "app.rs TabState"
    participant Util as "util.rs 工具"
    participant Theme as "theme.rs Palette"

    User->>View: "点击列头或输入搜索"
    View->>Model: "set_sort / rebuild / search"
    Model->>Util: "sort_rows、glob_or_contains"
    Model-->>View: "visible 更新并触发 notify"
    View->>Components: "card_base、animate_element、modal_shell"
    View->>Util: "file_visual_for、format_ratio、format_size"
    View->>Theme: "palette.* 输出颜色"
    View-->>User: "新列表、排序方向或弹窗"
```

**图示来源**
- [src/ui.rs:70-205](file://src/ui.rs#L70-L205)
- [src/ui.rs:625-660](file://src/ui.rs#L625-L660)
- [src/ui.rs:700-845](file://src/ui.rs#L700-L845)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

## 关键渲染流程

### 标题栏

标题栏高度固定为 `px(40.0)`，圆角依据全屏或最大化切换为 0 或 10 像素。左上角应用图标通过 `window_control_area(Drag)` 声明窗口拖动区域；整个标题栏在按住左键后启动 `start_window_move`，双击在非 Windows 平台调用原生双单击或 Linux 缩放窗口。右上角显示应用图标、活动文档标题、标签下拉按钮，并只在 `has_docs` 为真时渲染搜索输入。

文档切换菜单中的每个标签都包含归档名、嵌套标记和关闭按钮，点击时切换活跃标签或关闭标签。窗口控制区还通过 `pointer_over_window_controls(window)` 判断鼠标是否位于右侧圆角胶囊区域内，用于显示和关闭系统式窗口菜单。

#### 窗口控制按钮按压反馈

窗口最小化、最大化等操作按钮直接使用 `opacity` 变化作为 hover 和 active 视觉差异：默认 1.0，hover 降到 0.82，按下降到 0.66。这保持了原生色彩的同时提供一致的按压反馈。

#### 搜索输入的减少动效与入场

搜索框宽度以 `Animation::new(MOTION_FAST).with_easing(ease_enter())` 驱动，并把 `cx.reduce_motion()` 的结果传递给 `animate_element`。当 `focus_search` 在无活动标签时提前返回，可以避免把焦点注入空的标题栏搜索区域。

**章节来源**
- [src/ui.rs:261-430](file://src/ui.rs#L261-L430)
- [src/ui.rs:36-60](file://src/ui.rs#L36-L60)

### 侧边栏

`render_main` 中始终渲染一个宽度为 `SIDEBAR_WIDTH = 228.0` 的侧边栏。它紧跟在标题栏下方，并与中心列表之间通过 `PANE_GAP` 留出间隙。当前代码中存在 `render_sidebar` 占位，实际主布局由 `h_flex()` 中的“侧边栏 + 中心 + 预览面板”三段组成。

如果侧边栏未来承载“已打开文档”和“抽屉文档盒”，应保持它的宽度常量受控，并在宽度缩减时优先考虑隐藏次级信息，而不是让中心文件列表被挤压到不可用。

**章节来源**
- [src/ui.rs:36-48](file://src/ui.rs#L36-L48)
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)

### 文件列表行与 RowData 映射

行数据来源是 `tab.visible`。每个 `RowData` 包含路径、名称、目录标志、原始大小、压缩大小、修改时间和加密标志，视图还会根据 `is_archive` 决定预览是否进入内部压缩包模式。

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
- `aria_label`，内容为名称、目录描述、格式化大小和格式化日期
- `aria_position_in_set`
- `aria_size_of_set`

此外，行还实现了点击、右键菜单、悬停、鼠标移动、外部拖放负载和基于 Shift/Ctrl 的选择跳转逻辑。

**章节来源**
- [src/ui.rs:625-845](file://src/ui.rs#L625-L845)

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
- [src/ui.rs:625-660](file://src/ui.rs#L625-L660)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/util.rs:196-245](file://src/util.rs#L196-L245)

### 预览面板与快速预览

预览面板由 `render_main` 中的弹簧宽度决定宽度；`render_preview_panel` 接受 `Pixels` 作为面板宽度，再用 `w(width)` 输出外层容器，并用 `card_base` 包裹预览体。头部通过“眼睛”图标和非目录判断控制“快速预览”按钮；点击后会切换到 `quick_look` 状态，使 `ZipBoxApp::render` 不再显示悬停预览，并把 `quicklook` 作为覆盖层挂载。

预览主体对 `preview.loading`、`preview.password_needed`、`preview.error`、目录标志和 `payload` 做分支处理。不支持的内容、二进制数据和解密失败会进入错误态；成功则输出文本、Markdown、Hex 或图片。底部元数据行使用 `meta_row`，类型、大小、压缩后大小、修改时间和 CRC32 分别呈现。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1375-1420](file://src/ui.rs#L1375-L1420)
- [src/ui.rs:1700-1740](file://src/ui.rs#L1700-L1740)

### 模态弹窗与设置页

`render_modal` 统一处理六个弹窗，并以 `modal_shell(palette, animate, viewport_h, spec, body, footer, on_close)` 创建外壳。新增对话框应复用这一结构，不要自行实现遮罩、滚动体边界或淡入上移动画。

设置页是 `show_preview` 与 `hover_preview` 的直接消费处。新增布尔设置时，推荐做法是：

1. 在 `Settings` 增加字段、默认值和 JSON 序列化键。
2. 在 `render_main` 或列布局中加入可见性判断。
3. 在设置页中添加 `toggle_row`，并把回调写入 `Settings.save()`。
4. 为标题和描述提供中文朗读标签，避免只有图标而无语义。

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/ui.rs:3774-3960](file://src/ui.rs#L3774-L3960)
- [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)

### 无障碍访问

当前可访问性覆盖了常见桌面场景：

| 项 | 当前实现 |
|---|---|
| 角色 | 列表、`ListItem`、`Button`、`MenuItem`、`Dialog` |
| 可访问标签 | 图标按钮、切换开关、关闭按钮、菜单行、预览容器、快速预览和列表本身都有 `accessibility_label` 或 `aria_label` |
| 选择 | 行上设置 `aria_selected` |
| 列表计数 | 行上设置 `aria_position_in_set` 与 `aria_size_of_set` |
| 焦点上下文 | 根视图、`FileList`、输入框、模态体和快速预览各自拥有焦点句柄 |
| 语言 | 设置行、行标签和菜单行输出中文 |

需要注意的风险是：列头箭头和静态标签并不是独立焦点元素；行只是整行拼出 `aria_label`，没有逐列的可聚焦节点。若未来要提升读屏体验，应为关键列值增加更清晰的无障碍描述策略，而不是继续仅依靠拼接字符串。

**章节来源**
- [src/ui.rs:700-845](file://src/ui.rs#L700-L845)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/ui/components.rs:180-315](file://src/ui/components.rs#L180-L315)

### 响应式布局

当前响应式规则主要由三个条件构成：

1. **预览面板宽度**：没有活动标签时为 0，有活动标签时以 `PREVIEW_WIDTH` 为上限，并通过弹簧平滑过渡。
2. **紧凑布局判定**：`center_width` 是从窗口宽度减去两端工作区边距、侧边栏宽度、`PANE_GAP`、预览宽度及预览间距推导出来的。小于 `640.0` 时 `compact` 为真，列头隐藏“压缩后”列，并为末尾的“比例”预留固定空间。
3. **全屏/最大化标题栏**：圆角从 10 像素变为 0。

快速预览的最大宽高也做了裁剪：宽度取“视口宽减 92”与 980 的最小值，高度取“视口高减 112”与 760 的最小值。模态框最大高度则由 `viewport_h - 76` 和 300 的最小值决定。

若要适配更大或更小窗口，应扩展宽度分支，而不是无限缩小字号或固定列宽。

**章节来源**
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)

### 跨平台视觉一致性

跨平台一致性主要由三处保障：

1. 字体族在 `theme.rs` 的 `apply` 中按 macOS、Windows 和 Linux 指定 `SF Mono`、`Cascadia Mono`、`JetBrains Mono`。
2. 颜色由 `Palette::new(dark)` 给出，视图只读取 Token。
3. `app.rs` 监听系统窗口外观，当 `AppearanceMode::System` 时自动切换 `system_dark` 并重新应用主题。

标题栏双击行为在不同平台上确实不同：macOS 走原生逻辑，Windows 主要通过拖拽区域配合系统按钮，Linux 显式调用 `zoom_window`。这是符合平台习惯的差异，不是视觉缺陷。

**章节来源**
- [src/theme.rs:200-223](file://src/theme.rs#L200-L223)
- [src/settings.rs:1-20](file://src/settings.rs#L1-L20)
- [src/ui.rs:261-430](file://src/ui.rs#L261-L430)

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

需要关注的问题：

- 每行调用 `file_visual_for` 和 `format_ratio`。对于大归档会产生字符串分配、哈希比较和十六进制解析；必要时可在 `RowData` 或行构建阶段缓存可视化结果。
- `compute_rows` 每次搜索或排序都重建整个可见行数组，属于线性重建。
- 行闭包捕获了大量弱引用和行副本；极端数量下应监控内存增长。
- `switch_control` 与 `switch_thumb_x` 相关的滑动已由 `components.rs` 中的 `Switch` 或共享开关组件接管，应在新增设置时沿用现有弹簧控制器，而不要在视图内再次无谓求值。

**章节来源**
- [src/ui.rs:700-845](file://src/ui.rs#L700-L845)
- [src/ui.rs:535-610](file://src/ui.rs#L535-L610)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

## 排障指南

| 现象 | 可能原因 | 排查位置 |
|---|---|---|
| 预览面板不出现 | `show_preview` 为假，或活动标签不存在 | `settings.rs` 与 `render_main` |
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
| 开关滑块位移异常 | 使用了错误的开关组件或缺少焦点 ID | `components.rs` 的 `toggle_row` 和 `Switch` |

修复优先级通常为：工具函数 → 模型重建与通知 → 主题 Token → 视图条件 → 共享组件外壳 → 动作路由。

**章节来源**
- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/util.rs:76-195](file://src/util.rs#L76-L195)
- [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)
- [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)

## 结论

`src/ui.rs` 完成了从单一大文件向“业务视图 + 共享组件模块”的结构收敛。`components.rs` 承担了动画常量、缓动曲线、`animate_element`、卡片与对话框外壳、图标按钮、设置行、元数据行、遮罩和菜单行等通用视觉职责；`ui.rs` 专注于 ZipBox 的行布局、列头映射、预览面板、搜索联动和模态分发。

这次重构带来四个主要改进：

1. **尺寸与布局常量集中**。`ROW_HEIGHT` 调整为 40.0，并新增 `COL_LOCK`、`COL_SIZE`、`COL_PACKED`、`COL_MODIFIED`、`COL_RATIO`、`WORKSPACE_PADDING` 和 `PANE_GAP`，使文件行、列头和两侧面板具备统一度量基准。
2. **共享组件统一入口**。`card_base`、`modal_shell`、`meta_row`、`toggle_row`、`icon_button`、`menu_separator`、`context_item`、`DialogSpec` 和动画封装集中到 `components.rs`，避免在业务视图中重复实现相同的圆角、阴影、对话框高度和动画开关。
3. **模态高度可控**。`modal_shell` 现在接收 `viewport_h`，确保对话框在任意屏幕分辨率下最多占据 `viewport_h - 76`，并至少有 300 像素。
4. **设置页使用标准控件**。通用设置行改用 `Switch`，配合 `toggle_row` 的标题、描述、ID 和 `on_change` 回调，使 `show_preview`、`hover_preview` 等开关行为更接近库标准。

后续仍应重点完善的地方包括：为每列补充明确的无障碍描述；缓存每行的视觉分类以降低大规模列表成本；扩展响应式分支让预览面板和列宽平滑过渡；以及持续把遗留的内联样式迁移为 `Palette` 或 `components.rs` 提供的共享组件。

## 附录：扩展字段、布局与响应式实操

本节给出可直接执行的步骤，避免复制整段代码。所有路径都以仓库根相对 `src/ui.rs`、`src/ui/components.rs`、`src/theme.rs`、`src/settings.rs`、`src/util.rs` 和 `src/app.rs` 为准。

### 新增一列显示字段

1. 先在 `RowData` 中补齐字段；若引擎尚未提供，需在 `compute_rows` 或 `archive` 读取路径生成。
   - 数据结构位于 [src/app.rs:75-115](file://src/app.rs#L75-L115)。
   - 行构造位于 [src/app.rs:196-215](file://src/app.rs#L196-L215)。

2. 在 `render_column_header` 中加入新的 `sort_header` 或静态列。如果需要固定宽度，请使用 `COL_*` 常量；如果希望按比例伸缩，请让它继承 Flex 主轴上的剩余空间。
   - 列头位于 [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)。

3. 在行元素中插入该列。行本身是 `h_flex()`，建议使用 `gap`、固定宽度、`truncate` 或 `flex_1` 管理排版，不要把无关对齐逻辑下沉到深层嵌套。
   - 行元素位于 [src/ui.rs:700-845](file://src/ui.rs#L700-L845)。

4. 如果列参与排序，请在 `sort_rows` 中添加分支，并确保目录仍排在文件前面。
   - 排序逻辑位于 [src/app.rs:196-215](file://src/app.rs#L196-L215)。

5. 若该列对用户阅读重要，请把结果加入行的 `aria_label`，不要只靠悬浮提示。
   - 无障碍标签拼接位于 [src/ui.rs:760-805](file://src/ui.rs#L760-L805)。

### 新增一行行高以外的尺寸变化

如果只需要调整单行列高，不要改动 `ROW_HEIGHT`，因为它是列表整体高度基准。如果整行视觉都需要抬高，应先评估：

1. 图标是否仍是 18 像素。
2. 行高度是否同步使用 `ROW_HEIGHT - 2.0`。
3. 行内 `my(px(1.0))` 和选中竖条高度是否仍能对齐。
4. 列表滚动偏移是否仍按 `ROW_HEIGHT * index` 估算坐标。
5. 快速预览或弹出菜单是否假设了行高。

**章节来源**
- [src/ui.rs:36-48](file://src/ui.rs#L36-L48)
- [src/ui.rs:700-845](file://src/ui.rs#L700-L845)

### 调整侧边栏、中心列表和预览面板布局

当前主容器宽度为：

```
窗口宽度 - 2 × WORKSPACE_PADDING - SIDEBAR_WIDTH - PANE_GAP - preview_width - preview_gap
```

若要让面板随窗口自动缩放或隐藏次要列：

1. 先把所有 `12.0`、`228.0`、`324.0`、`122.0`、`88.0` 这类数字改为对应的 `WORKSPACE_PADDING`、`SIDEBAR_WIDTH`、`PREVIEW_WIDTH`、`COL_*` 常量。
2. 在 `render_main` 中基于窗口宽度和预设阈值切换紧凑分支，不要直接比较 `preview_width == 0`。
3. 在 `render_column_header` 中使用 `compact` 控制“压缩后”列，让“比例”只在足够空间时显示。
4. 检查预览底部元数据在窄面板下是否换行异常。
5. 如需进一步缩小宽度，优先隐藏次要列，而不是继续压缩圆角和间距。

相关常量位于 [src/ui.rs:36-48](file://src/ui.rs#L36-L48)，主容器位于 [src/ui.rs:535-610](file://src/ui.rs#L535-L610)，列头位于 [src/ui.rs:1258-1325](file://src/ui.rs#L1258-L1325)。

### 新增设置开关并双向联动

1. 在 `Settings` 中增加字段、默认值和 `serde` 标签。
   - 配置结构位于 [src/settings.rs:1-77](file://src/settings.rs#L1-L77)。

2. 在 `render_main`、列头、预览或悬停预览中读取该字段。
   - 主面板条件参考 [src/ui.rs:535-610](file://src/ui.rs#L535-L610)。

3. 在设置弹窗中添加 `toggle_row`，并把点击回调写入保存路径。
   - 切换组件位于 [src/ui/components.rs:180-235](file://src/ui/components.rs#L180-L235)。
   - 设置壳层位于 [src/ui/components.rs:360-430](file://src/ui/components.rs#L360-L430)。

4. 为开关添加标题、描述和键盘焦点语义。

### 新增文件分类或扩展名

1. 在 `file_visual_for` 的扩展名 match 分支中添加后缀。
2. 若需要全新图标，请先确认 `gpui_kit::assets::IconName` 中是否存在可用资源。
3. 若需要新语义颜色，先在 `Palette` 中扩展 Token，再由 `apply` 映射到 `gpui-kit` 的 `theme.colors.*`。
4. 中文标签必须与已有分类风格保持一致，例如“压缩包”“图像”“配置”“文稿”。
5. 在行列表、预览底部、快速预览和 Tooltip 中校验显示一致性。

相关实现位于 [src/util.rs:98-195](file://src/util.rs#L98-L195)，主题 token 位于 [src/theme.rs:20-120](file://src/theme.rs#L20-L120)，主题应用到组件库位于 [src/theme.rs:170-223](file://src/theme.rs#L170-L223)。

### 使用共享动画与入口示例

不要直接在业务视图中定义 `Duration`、`cubic_bezier`、`Motion*` 数值或 `animate_element` 实现。新增动画入口的步骤为：

1. 若时长不在 `MOTION_FADE`、`MOTION_FAST`、`MOTION_STANDARD`、`MOTION_ENTER` 范围内，先在 `components.rs` 追加常量。
2. 复用 `ease_enter()` 或 `ease_standard()`，不要散落独立的贝塞尔参数。
3. 将待动画元素交给 `animate_element`，首参传入 `!cx.reduce_motion()`。
4. 在 animator 中只修改 `opacity`、`mt`、`translate_x`、`width` 等可动画属性。
5. 若动画涉及 DOM 层级变化，请确认 `ElementId` 保持不变，避免 GPUI 重建整棵树。

**章节来源**
- [src/ui/components.rs:35-60](file://src/ui/components.rs#L35-L60)
- [src/ui/components.rs:63-75](file://src/ui/components.rs#L63-L75)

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
- [src/ui.rs:450-560](file://src/ui.rs#L450-L560)