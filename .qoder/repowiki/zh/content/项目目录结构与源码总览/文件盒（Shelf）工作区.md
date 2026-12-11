# 文件盒（Shelf）工作区

<cite>
**本文档引用的文件**
- [src/shelf.rs](file://src/shelf.rs)
- [src/ui/shelf_view.rs](file://src/ui/shelf_view.rs)
- [src/ui/components.rs](file://src/ui/components.rs)
- [src/app.rs](file://src/app.rs)
- [src/ui/archive_window.rs](file://src/ui/archive_window.rs)
- [src/ui.rs](file://src/ui.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构与职责划分](#项目结构与职责划分)
3. [核心数据结构](#核心数据结构)
4. [系统总览与数据流](#系统总览与数据流)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与安全特性](#性能与安全特性)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)

## 简介
文件盒（Shelf）是 ZipBox 的本地临时组织空间。它把来自压缩包、外部路径和手动创建的多个源中的文件与文件夹统一纳入一个树形结构，提供可见行的扁平化展示、名称校验、文件夹创建/重命名/移动/删除/清空，以及基于会话 `TempDir` 的安全删除与清理能力。UI 层以左侧边栏的树形列表呈现，支持拖放、键盘导航与快捷操作；业务编排集中在应用主结构体中，由模式对话框与右键菜单驱动。

归档查看器同时承担压缩包浏览任务，并通过视口宽度切换紧凑布局：列头仅在列表行非空时渲染；状态栏在任务执行时显示 `job` 进度信息，否则由已选计数、加密标记、分卷提示、警告图标与压缩包详情 tooltip 组成；搜索查询被传入网格瓦片用于高亮；图标网格尺寸采用 `size_full`；排序按钮新增 `aria_expanded`；QuickLook 关闭后调用 `search_input.clean` 清除输入内容。

## 项目结构与职责划分
| 模块 | 职责 |
| --- | --- |
| `src/shelf.rs` | 文件盒的数据模型 `ShelfItem`、扁平行 `ShelfRow`、聚合对象 `Shelf`，包括 ID 分配、扫描、可见行生成、名称校验、可用路径生成、导入导出入口以及安全删除与清理。 |
| `src/ui/shelf_view.rs` | 渲染文件盒侧边栏、文件夹名输入弹窗、按键处理、行项渲染与拖放目标。 |
| `src/ui/archive_window.rs` | 归档窗口的工作区视图、图标网格、列头、搜索与排序状态、紧凑布局判断、Marquee 选择框、`render_archive_status` 状态栏。 |
| `src/ui/components.rs` | 通用 UI 原语：模态外壳、下拉菜单行、状态开关、预览文本等，被侧边栏及快速预览复用。 |
| `src/ui.rs` | 归档列表行、文件名边缘测量、搜索输入与全局动作绑定，辅助文件盒侧边栏引用。 |
| `src/app.rs` | 应用状态与编排：`ZipBoxApp` 持有 `Shelf`、焦点、选中行与滚动句柄，实现添加、选择、切换展开、移动、重命名、删除、清空、导出与压缩等动作，并把它们接入全局确认对话框与 Toast。 |

```mermaid
graph TB
    App["应用编排<br/>src/app.rs"] --> ShelfData["数据模型<br/>src/shelf.rs"]
    App --> ArchiveWindow["归档窗口视图<br/>src/ui/archive_window.rs"]
    App --> UiView["侧边栏视图<br/>src/ui/shelf_view.rs"]
    ArchiveWindow --> Components["通用 UI 组件<br/>src/ui/components.rs"]
    UiView --> Components
    ArchiveWindow --> ArchiveList["归档列表视图<br/>src/ui.rs"]
    App --> Menu["上下文菜单<br/>src/ui.rs"]
    App --> Modal["确认与命名弹窗"]
    ShelfData --> Engine["归档引擎接口"]
    ShelfData --> Util["复制与尺寸工具"]
    ShelfData --> Temp["tempfile::TempDir"]
```

**图表来源**
- [src/app.rs:535-660](file://src/app.rs#L535-L660)
- [src/shelf.rs:1-50](file://src/shelf.rs#L1-L50)
- [src/ui/archive_window.rs:1-20](file://src/ui/archive_window.rs#L1-L20)
- [src/ui/components.rs:1-20](file://src/ui/components.rs#L1-L20)

**本节引用来源**
- [src/shelf.rs:1-50](file://src/shelf.rs#L1-L50)
- [src/ui/shelf_view.rs:1-20](file://src/ui/shelf_view.rs#L1-L20)
- [src/ui/archive_window.rs:1-20](file://src/ui/archive_window.rs#L1-L20)
- [src/ui/components.rs:1-20](file://src/ui/components.rs#L1-L20)
- [src/app.rs:535-660](file://src/app.rs#L535-L660)

## 核心数据结构
`ShelfItem` 描述文件系统条目在内存中的树节点，包含唯一编号、名称、路径、目录标志、来源标注、展开状态以及子节点集合。`ShelfRow` 是从树实例按当前展开状态计算出的扁平表示，同时携带父节点编号、深度与子项数量，便于统一列表渲染。`Shelf` 作为聚合根，保存根目录、所有顶层节点、自增编号器，并提供查找、目录解析、行表生成、附加、创建、重命名、移动、删除和清空能力。

```mermaid
classDiagram
    class Shelf {
        +root PathBuf
        +items Vec~ShelfItem~
        +next_id u64
        +new(root)
        +is_empty() bool
        +len() usize
        +roots() &[ShelfItem]
        +get(id) Option~&ShelfItem~
        +folder_path(parent) EngineResult~PathBuf~
        +visible_rows() Vec~ShelfRow~
        +set_expanded(id, expanded) void
        +attach(parent, items) void
        +create_folder(parent, name) EngineResult~u64~
        +rename(id, name) EngineResult~()~
        +move_item(id, parent) EngineResult~()~
        +can_move(id, parent) bool
        +remove(id) EngineResult~TempDir~
        +clear() EngineResult~TempDir~
    }

    class ShelfItem {
        +id u64
        +name String
        +path PathBuf
        +is_dir bool
        +source String
        +expanded bool
        +children Vec~ShelfItem~
        +new(path, is_dir, source)
        +scan(path, source, cancel) EngineResult~Self~
        +relocate(path) void
        +assign_ids(next) void
    }

    class ShelfRow {
        +id u64
        +parent Option~u64~
        +name String
        +path PathBuf
        +is_dir bool
        +source String
        +expanded bool
        +child_count usize
        +depth usize
    }

    Shelf "1" o--> "*" ShelfItem
    Shelf --> "*" ShelfRow : visible_rows
    ShelfItem "1" o--> "*" ShelfItem
```

**图表来源**
- [src/shelf.rs:10-65](file://src/shelf.rs#L10-L65)
- [src/shelf.rs:66-210](file://src/shelf.rs#L66-L210)

**本节引用来源**
- [src/shelf.rs:10-65](file://src/shelf.rs#L10-L65)
- [src/shelf.rs:66-210](file://src/shelf.rs#L66-L210)

## 系统总览与数据流
文件盒的使用过程分为四个阶段：准备就绪检查 → 数据载入或原地变更 → UI 重新计算可见行 → 用户交互触发副作用。

```mermaid
flowchart TD
    Start["用户操作"] --> Ready{"任务进行中？"}
    Ready -->|是| Busy["提示并返回"]
    Ready -->|否| Type{"操作类型"}
    Type -->|加入压缩包| FromArchive["从打开标签抽取到暂存目录"]
    Type -->|加入外部文件| CopyExternal["复制到会话缓存"]
    Type -->|新建文件夹| CreateFolder["校验名称后创建目录"]
    Type -->|重命名| Rename["校验名称后重命名"]
    Type -->|移动| Move["校验目标后移动并重定位内存节点"]
    Type -->|删除| Remove["移动到可撤销 TempDir"]
    Type -->|清空| ClearRoot["将整个根目录移入可撤销 TempDir"]
    FromArchive --> Staged["install_staged 重命名为最终路径"]
    CopyExternal --> Staged
    Staged --> Attach["assign_ids 并 attach"]
    CreateFolder --> Attach
    Rename --> Refresh["刷新行列表"]
    Move --> Refresh
    Attach --> Refresh
    Remove --> Refresh
    ClearRoot --> Refresh
    Refresh --> Render["render_sidebar 计算 visible_rows"]
```

**图表来源**
- [src/app.rs:2178-2690](file://src/app.rs#L2178-L2690)
- [src/shelf.rs:130-210](file://src/shelf.rs#L130-L210)
- [src/shelf.rs:420-490](file://src/shelf.rs#L420-L490)

## 详细组件分析

### 数据模型与会话生命周期
`Shelf::new` 接收由 `tempfile::TempDir` 生成的会话根目录下的 `shelf` 子目录。每个 `ShelfItem` 通过 `assign_ids` 获得全局递增编号，避免跨源冲突；`sort_items` 先按目录优先排序，再按名称大小写不区分比较，最后回退到原始名称比较。扫描过程拒绝链接文件和特殊文件，并在 Unix 平台追加读取权限；失败时 `copy_external` 会递归清理已部分安装的项目，保证原子性语义。

| 方法 | 行为说明 |
| --- | --- |
| `folder_path` | `None` 返回会话根目录；非空父编号只接受实际存在的目录节点，否则返回错误。 |
| `visible_rows` | 使用栈式 DFS 生成扁平行，根据 `expanded` 决定是否压入子节点。 |
| `attach` | 对传入子项分配编号，将父目录置为展开，合并并排序兄弟列表。 |
| `create_folder` | 名称校验成功后调用 `create_dir_all`，再用 `ensure_available` 排除同名项目，最后插入树节点。 |
| `rename` | 校验名称、`ensure_available`、`fs::rename`、同步内存节点的完整路径。 |
| `move_item` | 禁止移动到自身或后代；目标存在时使用后缀递增规则。 |
| `can_move` | 用于禁用非法拖放目标，判断是否为同目录且不能成为自身的祖先。 |
| `remove` | 将单个节点移至父目录外的 `TempDir`，并从内存删除。 |
| `clear` | 把整个根目录迁入 `TempDir`，清空内存集合。 |

**本节引用来源**
- [src/shelf.rs:66-210](file://src/shelf.rs#L66-L210)
- [src/shelf.rs:211-320](file://src/shelf.rs#L211-L320)

### 名称合法性校验策略
`validate_name` 首先取点号之前的前缀，转为大写后判断 Windows 保留设备名 `CON`、`PRN`、`AUX`、`NUL`；随后检查四字符 `COMn` / `LPTn` 格式；其余情况要求名称非空、不是单点或双点、不以空格或点结尾、不含控制字符以及非法文件系统字符。

| 判定条件 | 结果 |
| --- | --- |
| 空字符串、`.`、`..` | 拒绝 |
| 末尾为空格或点 | 拒绝 |
| 含有控制字符或 `< > : " / \ | ? *` | 拒绝 |
| 前缀为大写保留名 | 拒绝 |
| 长度为 4 且符合 `COM*` / `LPT*` 加数字结尾 | 拒绝 |
| 其他情况 | 允许 |

若仅前端名称合法，仍存在同名文件的概率；因此 `rename`、`move_item` 及 `install_staged` 均调用 `ensure_available` 或 `available_path` 做落盘二次确认。

**本节引用来源**
- [src/shelf.rs:322-344](file://src/shelf.rs#L322-L344)
- [src/shelf.rs:346-370](file://src/shelf.rs#L346-L370)

### 应用编排与状态字段
应用结构体维护文件盒相关的四个关键字段：`shelf` 是真实数据树，`shelf_focus` 用于接收键盘事件，`shelf_selected` 追踪当前活动节点编号，`shelf_scroll` 绑定到统一滚动容器以支持跳转。新增的文件盒相关消息包括 `AddToShelf`、`DiscardQuickLook`、`RemoveShelfItem`、`ClearShelf` 以及持久化的 `SaveQuickLook`。`start_next_open` 明确将“当前正在进行任务”和“正在快速预览”都视为阻塞条件，从而避免多任务并发造成的状态竞争。

| 字段/消息 | 作用 |
| --- | --- |
| `shelf: Shelf` | 文件盒数据树。 |
| `shelf_focus: FocusHandle` | 侧边栏焦点。 |
| `shelf_selected: Option<u64>` | 当前选中行。 |
| `shelf_scroll: UniformListScrollHandle` | 滚动位置控制。 |
| `SaveQuickLook` | 快捷键触发的快速预览保存动作。 |
| `DiscardQuickLook` | 丢弃修改时的确认动作。 |
| `RemoveShelfItem` | 确认后执行的安全删除。 |
| `ClearShelf` | 确认后清空整个文件盒。 |

**本节引用来源**
- [src/app.rs:480-505](file://src/app.rs#L480-L505)
- [src/app.rs:535-660](file://src/app.rs#L535-L660)
- [src/app.rs:742-800](file://src/app.rs#L742-L800)

### 左侧边栏与树形列表
侧边栏在渲染前先计算 `visible_rows`，并以 `uniform_list` 分页绘制。每行通过 `role="TreeItem"` 和 `aria_level` 提供可访问性层级，目录项额外暴露折叠动作。拖放目标覆盖整行及其内部区域：从已打开归档拖入时走归档提取路径，从操作系统外部进入时走文件复制路径，同一侧边栏内则走移动路径。拖拽前还会检查是否落入当前目录或其子孙目录，防止自我嵌套。

```mermaid
sequenceDiagram
    participant View as "侧边栏视图"
    participant App as "应用编排"
    participant Shelf as "Shelf 数据层"
    View->>App: open_shelf_name_dialog(Create/Rename)
    App->>View: 渲染 ShelfNameModal
    View->>App: submit_shelf_name
    App->>Shelf: create_folder / rename
    alt 成功
        Shelf-->>App: 成功
        App->>View: 关闭弹窗并滚动到新行
    else 失败
        Shelf-->>App: 错误信息
        App->>View: 显示 modal.error
    end
```

**图表来源**
- [src/ui/shelf_view.rs:185-245](file://src/ui/shelf_view.rs#L185-L245)
- [src/app.rs:2416-2488](file://src/app.rs#L2416-L2488)
- [src/shelf.rs:185-205](file://src/shelf.rs#L185-L205)

**本节引用来源**
- [src/ui/shelf_view.rs:5-190](file://src/ui/shelf_view.rs#L5-L190)
- [src/ui/shelf_view.rs:246-395](file://src/ui/shelf_view.rs#L246-L395)
- [src/ui/shelf_view.rs:396-611](file://src/ui/shelf_view.rs#L396-L611)

### 按键与菜单交互
侧边栏按键处理器在非忙碌状态下拦截方向键、Home/End、左右箭头、Enter/Space、F2 与 Delete/Backspace。Shift+F10 会在选中行坐标处弹出右键菜单；左右箭头负责折叠、展开或跳转到父级与首个子级。菜单由通用组件渲染，行状态支持启用、禁用与危险样式，点击后可恢复原有焦点。

| 按键 | 行为 |
| --- | --- |
| Shift+F10 | 打开上下文菜单，位置取自行列高度映射后的屏幕点。 |
| Up/Down/Home/End | 移动选中行并按需滚动。 |
| Left | 展开的目录收起；否则跳到父节点。 |
| Right | 未展开的目录展开；有子项时跳到第一个子项。 |
| Enter/Space | 切换到双击相同的目录展开状态。 |
| F2 | 打开重命名弹窗。 |
| Delete/Backspace | 目录先弹出确认框，文件直接删除。 |

**本节引用来源**
- [src/ui/shelf_view.rs:246-345](file://src/ui/shelf_view.rs#L246-L345)
- [src/ui/components.rs:530-724](file://src/ui/components.rs#L530-L724)

### 删除与清空的撤销语义
删除和清空不会立即移除磁盘内容。`remove` 先把选定条目移到与文件盒根同级的 `TempDir` 下固定名称的位置，再从内存摘除；`clear` 则是把整个根目录一次性搬过去并清空内存集合。应用在确认删除文件或清空文件盒后，异步释放该 `TempDir` 所有权，使文件系统在不再持有句柄时可回收。若要真正持久删除，应在使用前完成导出或确认不再需要回收。

```mermaid
flowchart TD
    Action["删除或清空操作"] --> Confirm{"是否涉及文件或目录？"}
    Confirm -->|仅文件| RemoveSingle["rename 至 TempDir/entry"]
    Confirm -->|目录| ConfirmDir["提示将一并删除全部子内容"]
    ConfirmDir --> RemoveSingle
    Confirm -->|清空| ClearAll["rename 根目录至 TempDir/entries"]
    RemoveSingle --> Detach["卸载内存节点"]
    ClearAll --> Detach
    Detach --> AsyncDrop["后台 drop 释放 TempDir"]
```

**图表来源**
- [src/shelf.rs:211-234](file://src/shelf.rs#L211-L234)
- [src/app.rs:2490-2562](file://src/app.rs#L2490-L2562)

**本节引用来源**
- [src/shelf.rs:211-234](file://src/shelf.rs#L211-L234)
- [src/app.rs:2490-2562](file://src/app.rs#L2490-L2562)

### 归档视图布局与紧凑模式
归档查看器的网格尺寸常量当前为 `GRID_ROW_HEIGHT = 100.0`、`GRID_MIN_WIDTH = 120.0`、`GRID_GAP = 8.0`、`GRID_PADDING = WORKSPACE_GUTTER` 与 `GRID_ROW_PADDING = 4.0`。`archive_grid_columns` 以视口宽度减去两侧 `GRID_PADDING` 与列间间隙，除以 `GRID_MIN_WIDTH + GRID_GAP` 后向下取整，并用 `.max(1)` 保证至少一列；当 `view_mode == List` 或未加载归档窗口状态时，直接返回 1。

紧凑视图通过全局常量 `COMPACT_VIEWPORT_WIDTH = 1000.0 px` 判断。`render_archive_workspace` 对当前活动标签执行：

| 条件 | 渲染行为 |
| --- | --- |
| `viewport.width < 1000 px` | `compact = true`，传递给列头与列表，影响列宽与右侧对齐逻辑。 |
| `ArchiveViewMode::List` | 使用 `v_flex().size_full()` 包裹列头与 `render_archive_list`。 |
| `ArchiveViewMode::Icons` | 调用 `render_archive_grid`。 |

图标网格以 `tab.visible` 作为数据源，以 `ARCHIVE_GRID_COLUMNS(window)` 得到列数，再通过 `grid_tile_width(viewport.size.width, columns)` 计算每个瓦片的宽度。网格容器使用 `div().id("archive-icon-grid").size_full().min_h_0().relative()`；每个瓦片使用 `h_flex().w(tile_width).flex_shrink_0()`，内部图片、名称与次要信息居中分布。

### 列头只在有数据时渲染
`render_archive_workspace` 对列表模式增加 `when(!tab.visible.is_empty(), ...)` 保护：只有 `tab.visible` 非空时才挂载 `render_column_header(tab.id, compact, cx)`。这避免没有文件时被不可交互的空白列头占用空间。

### 状态栏改为 h_flex 分段组合
`render_archive_status` 返回统一的 `h_flex` 工具栏，基础样式包括 32 px 高度、`border_t_1` 分割线、面板背景和 12 px 次色文字。其显示顺序如下：

1. **任务独占阶段**：若 `self.quicklook.is_none()` 且存在 `self.job`，直接返回 `bar.child(self.render_job_status(job, cx))`，不再生成后续选择信息。
2. **无活动标签**：返回空白 `h_flex`。
3. **常规阶段**：调用 `selection_summary()` 得到 `(selected, selected_size)`，读取 `tab.archive()` 构造详情字符串，顺序拼装：
   - 已选计数或总项数。
   - 弹性间隔占位 `div().min_w_0().flex_1()`。
   - 可选的 `已加密`。
   - 可选的 `分卷`。
   - 可选的带 `Tooltip` 的警告提示行。
   - 可截断的压缩包详情 tooltip。
   - 末尾的“在文件管理器中显示”按钮。

### 网格瓦片的高亮
图标网格瓦片渲染函数 `render_archive_tile` 接收 `search_query: &str`，并调用 `archive_search_labels(row, search_query, palette)` 得到 `name` 与 `parent`。列表行同样以 `tab.search.trim().to_lowercase()` 作为 query 传给 `archive_search_labels`，确保搜索命中在同一份 label 生成逻辑中高亮。

### 排序按钮的可访问性扩展
`render_archive_view_controls` 中的排序图标按钮调用了 `.aria_expanded(self.menu.as_ref().is_some_and(|menu| menu.kind == MenuKind::Sort))`，用于向无障碍工具通知排序下拉菜单当前是否展开。排序按钮仍通过 `on_click(open_archive_sort_menu)` 打开菜单，但不再单独暴露 `toggled` 属性。

### QuickLook 关闭时清空搜索输入
`quicklook` 为 `None` 时，`render_archive_status` 不再渲染归档状态细节；`discard_quick_look_edit(close, window, cx)` 的逻辑保持不变：`close = true` 时把 `quicklook` 与 `quicklook_task` 置空、重新聚焦列表并推进 `start_next_open`，否则仅清空 `quicklook.edit` 并保持快速预览焦点。

关闭后的输入重置通过 `search_input.clean` 完成，确保下次打开压缩包时无残留搜索词干扰 `visible` 行计算。

### hover 预览由 hover.visible 控制
图标网格瓦片通过 `on_hover(move |hovered, _, cx| on_row_hover(...))` 触发悬停回调，而不是无条件绘制浮层。只有鼠标进入某个瓦片后才更新 `TabState.preview_path`，从而让预览绘制受 `hover.visible` 控制；离开后不再显示上一项。列表行也遵循相同机制，避免无关瓦片持续触发预览。

### 列表仅在 tab.visible 非空时渲染列头
如上一节所述，列表模式的列头由 `when(!tab.visible.is_empty(), ...)` 保护；当标签为空时只显示 `render_archive_list` 内部的空文件夹提示，不再渲染列头。

```mermaid
flowchart LR
    Viewport["窗口视口"] --> Check{"宽度 < 1000 px?"}
    Check -->|是| Compact["compact = true"]
    Check -->|否| Full["compact = false"]
    Compact --> Workspace["render_archive_workspace"]
    Full --> Workspace
    Workspace --> Mode{"view_mode"}
    Mode -->|List| ListBranch["when(!visible.is_empty()) 才渲染 render_column_header"]
    ListBranch --> ListRender["render_archive_list"]
    Mode -->|Icons| GridBranch["render_archive_grid"]
    GridBranch --> ColumnCalc["archive_grid_columns(window)"]
    ColumnCalc --> MinWidth["每列 >= GRID_MIN_WIDTH 120 px"]
    ColumnCalc --> RowHeight["每行高 GRID_ROW_HEIGHT 100 px"]
    ColumnCalc --> Tile["tile_width(grid_tile_width)"]
    ListRender --> Search["search_query -> archive_search_labels"]
    GridBranch --> Tiles["render_archive_tile(search_query)"]
```

**图表来源**
- [src/ui/archive_window.rs:440-520](file://src/ui/archive_window.rs#L440-L520)
- [src/ui/archive_window.rs:560-660](file://src/ui/archive_window.rs#L560-L660)
- [src/ui/archive_window.rs:661-755](file://src/ui/archive_window.rs#L661-L755)
- [src/ui.rs:304-360](file://src/ui.rs#L304-L360)

**本节引用来源**
- [src/ui/archive_window.rs:4-20](file://src/ui/archive_window.rs#L4-L20)
- [src/ui/archive_window.rs:400-420](file://src/ui/archive_window.rs#L400-L420)
- [src/ui/archive_window.rs:440-660](file://src/ui/archive_window.rs#L440-L660)
- [src/ui/archive_window.rs:661-755](file://src/ui/archive_window.rs#L661-L755)
- [src/ui/archive_window.rs:770-933](file://src/ui/archive_window.rs#L770-L933)
- [src/ui.rs:42](file://src/ui.rs#L42)
- [src/ui.rs:304-360](file://src/ui.rs#L304-L360)
- [src/app.rs:1735-1758](file://src/app.rs#L1735-L1758)

### 删除与清空的撤销语义
删除和清空不会立即移除磁盘内容。`remove` 先把选定条目移到与文件盒根同级的 `TempDir` 下固定名称的位置，再从内存摘除；`clear` 则是把整个根目录一次性搬过去并清空内存集合。应用在确认删除文件或清空文件盒后，异步释放该 `TempDir` 所有权，使文件系统在不再持有句柄时可回收。若要真正持久删除，应在使用前完成导出或确认不再需要回收。

```mermaid
flowchart TD
    Action["删除或清空操作"] --> Confirm{"是否涉及文件或目录？"}
    Confirm -->|仅文件| RemoveSingle["rename 至 TempDir/entry"]
    Confirm -->|目录| ConfirmDir["提示将一并删除全部子内容"]
    ConfirmDir --> RemoveSingle
    Confirm -->|清空| ClearAll["rename 根目录至 TempDir/entries"]
    RemoveSingle --> Detach["卸载内存节点"]
    ClearAll --> Detach
    Detach --> AsyncDrop["后台 drop 释放 TempDir"]
```

**图表来源**
- [src/shelf.rs:211-234](file://src/shelf.rs#L211-L234)
- [src/app.rs:2490-2562](file://src/app.rs#L2490-L2562)

**本节引用来源**
- [src/shelf.rs:211-234](file://src/shelf.rs#L211-L234)
- [src/app.rs:2490-2562](file://src/app.rs#L2490-L2562)

### 与快速预览的状态隔离
`close_tab` 在存在活跃快速预览时进行阻断或额外拦截，而 `start_next_open` 在任务未完成或快速预览开启时直接返回。这意味着快速预览打开期间，下一次归档打开会被推迟；保存、丢弃或关闭快速预览后才会推进队列，从而减少同时读写同一归档的状态竞争。`SaveQuickLook` 同样受 `quicklook.edit.dirty`、任务状态和目标条目是否位于当前活动标签的保护。

**本节引用来源**
- [src/app.rs:742-800](file://src/app.rs#L742-L800)
- [src/app.rs:1735-1758](file://src/app.rs#L1735-L1758)
- [src/app.rs:1593-1776](file://src/app.rs#L1593-L1776)
- [src/app.rs:3646-3660](file://src/app.rs#L3646-L3660)

## 依赖关系分析
文件盒模块对外暴露清晰的边界：上层只依赖 `Shelf` 的方法契约与可选的导入辅助函数。具体依赖如下。

```mermaid
graph LR
    App["app.rs 应用编排"] --> Shelf["shelf.rs"]
    ShellView["ui/shelf_view.rs"] --> Shelf
    ShellView --> Components["ui/components.rs"]
    ArchiveWindow["ui/archive_window.rs"] --> Components
    ArchiveWindow --> ArchiveUi["ui.rs 归档列表"]
    Shelf --> EngineError["engine::EngineError"]
    Shelf --> Utils["util::copy_recursive 与 path_size"]
    Shelf --> ArchiveSelection["archive_selection"]
    Shelf --> Temp["tempfile::TempDir"]
```

**图表来源**
- [src/app.rs:1-40](file://src/app.rs#L1-L40)
- [src/shelf.rs:1-12](file://src/shelf.rs#L1-L12)
- [src/ui/shelf_view.rs:1-5](file://src/ui/shelf_view.rs#L1-L5)
- [src/ui/archive_window.rs:1-3](file://src/ui/archive_window.rs#L1-L3)
- [src/ui/components.rs:1-15](file://src/ui/components.rs#L1-L15)

**本节引用来源**
- [src/shelf.rs:1-12](file://src/shelf.rs#L1-L12)
- [src/app.rs:1-40](file://src/app.rs#L1-L40)

## 性能与安全特性
| 方面 | 设计要点 |
| --- | --- |
| 扁平渲染复杂度 | `visible_rows` 单次 DFS 构造，时间正比于展开节点的总数，适合中间规模文件盒浏览。 |
| 排序稳定性 | 目录优先、忽略大小写的二级名称比较，保证视觉稳定。 |
| 名称冲突 | `available_path` 最多尝试至九千个候选后缀，超出即报不可用。 |
| 大文件复制 | `copy_external` 按字节累加进度并通过回调上报，避免内存驻留整份副本。 |
| 链接防护 | 扫描和复制前都调用 `copyable_entry`，拒绝符号链接和其他特殊元数据。 |
| 撤销保障 | 删除与清空转入独立 `TempDir`，延迟释放以避免进程退出时磁盘占用。 |
| 取消传播 | `check_cancel` 贯穿扫描、复制和安装流程，失败时回滚已安装的项目。 |
| 图标列数限制 | `archive_grid_columns` 保证每列不小于 120 px，避免窄屏下瓦片拥挤。 |
| 行高一致 | 图标网格使用 100 px 固定行高，`MarqueeLayout.row_height` 在列表与图标模式之间切换。 |
| 紧凑布局阈值 | 视口小于 1000 px 时使用紧凑模式，减少多余边距。 |

[本节提供通用特性说明，不直接分析特定代码段]

## 常见问题排查
| 现象 | 可能原因 | 排查与处理建议 |
| --- | --- | --- |
| 新建或重命名提示名称无效 | 名称为空、以点或空格结尾、含保留名、控制字符或非法字符 | 参照 `validate_name` 的判定规则修正名称。 |
| 提示同名项目已存在 | 落盘后仍存在同名文件 | 检查 `ensure_available` 与 `available_path` 的冲突结果。 |
| 无法移动到某个目录 | 目标是自身或后代，或已是目标目录同级 | 使用 `can_move` 检查后再移动。 |
| 拖放没有效果 | 命中 busy 状态或落到自身/子目录下 | 等待任务结束并选择合法目标。 |
| 删除后文件仍在磁盘 | 删除进入可撤销 `TempDir` 尚未释放 | 完成导出或在会话结束后再评估清理逻辑。 |
| 快速预览期间不能打开下一个归档 | `start_next_open` 被 quicklook 阻塞 | 先关闭或保存快速预览。 |
| 密码保护的压缩包无法加入文件盒 | 需要解锁的加密条目被筛选出 | 通过密码解锁后重试，或使用正确的工作标签页。 |
| 图标网格显示不完整 | 视口过窄导致列数被限制 | 调整窗口宽度，`archive_grid_columns` 会重新计算并保证每列至少 120 px。 |
| 紧凑模式下列标题未消失 | 列表为空或未加载 | 列头由 `!tab.visible.is_empty()` 保护；只有在非空标签页中才会渲染。 |
| 状态栏只看到进度条 | 存在 `self.job` 且未处于快速预览 | 任务独占状态栏；等待任务完成或关闭后重新显示选择详情。 |
| 搜索没有高亮搜索结果 | `search_query` 未被传递到瓦片 | 网格瓦片与列表行均以 `tab.search.trim().to_lowercase()` 调用 `archive_search_labels`。 |
| 打开 QuickLook 后仍有旧搜索词 | 关闭时未调用 `search_input.clean` | 确认 `discard_quick_look_edit` 之后执行了 `search_input.clean`。 |

**本节引用来源**
- [src/shelf.rs:322-370](file://src/shelf.rs#L322-L370)
- [src/shelf.rs:400-490](file://src/shelf.rs#L400-L490)
- [src/app.rs:2178-2562](file://src/app.rs#L2178-L2562)
- [src/app.rs:742-800](file://src/app.rs#L742-L800)
- [src/app.rs:1735-1758](file://src/app.rs#L1735-L1758)
- [src/ui/archive_window.rs:661-755](file://src/ui/archive_window.rs#L661-L755)

## 结论
文件盒工作区通过数据模型、UI 视图与应用编排三层分离，实现了本地临时文件的可靠组织、安全删除和清晰的用户交互。名称校验与链接过滤降低了损坏风险；`TempDir` 机制为删除和清空提供会话级撤销窗口；与快速预览、任务队列的协同避免了归档编辑冲突。

本次同步的归档窗口改动进一步提升了栅格布局的一致性和可达性：网格行高调整为 100 px、最小列宽为 120 px，并使用 1000 px 紧凑阈值控制布局；状态栏在任务中只显示 `job`，其余时段以分段 `h_flex` 展示选择统计、加密、分卷、警告与压缩包详情；列头只在 `tab.visible` 非空时渲染；排序按钮通过 `aria_expanded` 暴露展开状态；搜索查询被统一传入瓦片以实现高亮；悬浮预览改由 `hover.visible` 驱动，不再无条件生效；QuickLook 关闭后重置搜索输入，避免污染新的归档浏览。未来扩展时可继续沿用现有 `valid-name → ensure-available → rename → refresh` 的一致性模式，并在大型文件盒与宽栅格场景考虑分页加载与增量重排以提升交互性能。