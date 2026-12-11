# 应用状态与控制层（app.rs）

<cite>
**本文档引用的文件**   
- [src/app.rs](file://src/app.rs)
- [src/main.rs](file://src/main.rs)
- [src/ui/configuration_window.rs](file://src/ui/configuration_window.rs)
- [src/associations.rs](file://src/associations.rs)
- [src/engine/mod.rs](file://src/engine/mod.rs)
- [src/engine/types.rs](file://src/engine/types.rs)
- [src/engine/read.rs](file://src/engine/read.rs)
- [src/engine/edit.rs](file://src/engine/edit.rs)
- [src/settings.rs](file://src/settings.rs)
- [src/theme.rs](file://src/theme.rs)
- [src/util.rs](file://src/util.rs)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

---

## 介绍

`src/app.rs` 是 ZipBox 的**应用控制层**。它不直接实现压缩、解压或预览逻辑，而是持有界面所需的完整应用状态，把用户操作转化为「动作」，并通过 `engine` 模块执行底层归档读写。本文重点解析其状态字段设计、队列化打开流程、行数据构造方式、系统关联与右键菜单状态管理，以及它与引擎层、设置与主题模块的协作关系。

该文件的职责边界可以用一句话概括：**维护标签页列表、选择集、搜索、预览、任务队列、临时缓存、文件关联和 Shell 右键菜单等应用级状态；对外暴露动作处理函数；对内向 `engine::open_archive`、`engine::save_zip_edits` 及 `associations` 模块提交工作；完成后更新自身状态并请求界面重渲染。**

---

## 项目结构

仓库采用按功能分层组织：

- `src/main.rs` 启动程序、读取初始路径、创建窗口，并调用 `ZipBoxApp::new` 及打开归档入口。
- `src/app.rs` 定义全部 UI 相关类型，实现所有动作回调。
- `src/ui/configuration_window.rs` 消费 `ConfigurationPage`、`AssociationState` 和 `ShellMenuState`，提供“常规”“文件关联”“右键菜单”三个配置页面。
- `src/associations.rs` 封装文件格式注册、默认关联查询与 macOS / Windows 平台特定的 Shell 右键上下文菜单管理。
- `src/engine/*` 提供归档格式检测、打开、提取、预览和 ZIP 编辑能力。
- `src/settings.rs` 负责外观模式、预览开关及配置持久化。
- `src/theme.rs` 根据浅色/深色模式生成调色板，并把结果写入 GPUI 主题系统。
- `src/util.rs` 包含排序、过滤、文件大小格式化、日期格式化、后缀匹配、目录去重等辅助工具。

```mermaid
graph TB
    Main["main.rs<br/>应用程序入口"] --> App["app.rs<br/>应用状态与控制层"]
    App --> Ui["ui.rs 与 configuration_window.rs<br/>视图描述与交互绑定"]
    App --> Engine["engine 模块"]
    App --> Associations["associations.rs<br/>文件格式注册与 Shell 菜单"]
    Engine --> Read["read.rs<br/>打开与列举"]
    Engine --> Edit["edit.rs<br/>ZIP 增删改"]
    Engine --> Types["types.rs<br/>归档与错误模型"]
    App --> Settings["settings.rs<br/>应用设置"]
    App --> Theme["theme.rs<br/>主题与调色板"]
    App --> Temp["临时目录<br/>缓存预览与分卷合并"]
```

**图表来源**

- [src/main.rs:1-138](file://src/main.rs#L1-L138)
- [src/app.rs:1-70](file://src/app.rs#L1-L70)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)
- [src/associations.rs:72-118](file://src/associations.rs#L72-L118)
- [src/ui/configuration_window.rs:1-35](file://src/ui/configuration_window.rs#L1-L35)

**章节来源**

- [src/main.rs:1-138](file://src/main.rs#L1-L138)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)
- [src/associations.rs:1-130](file://src/associations.rs#L1-L130)

---

## 核心组件

### `ZipBoxApp` 应用状态

`ZipBoxApp` 是应用的核心容器，位于 `src/app.rs`。它既承载 Tab 状态，也管理全局资源。主要字段可分为以下几类：

| 字段分类 | 关键字段 | 作用 |
|---|---|---|
| 标签页状态 | `tabs`、`active` | 保存所有已打开归档的 `TabState` 栈，`active` 指向当前活动标签 |
| 单窗口归档状态 | `archive_window` | 承载 `ArchiveWindowState`，用于非标签页的独立归档窗口、打开错误与待处理解压 |
| 配置文件 | `configuration` | `Option<ConfigurationPage>`，统一携带“常规”“文件关联”“右键菜单”三个页面状态 |
| Shell 右键菜单忙标志 | `shell_menu_busy` | 仅在 macOS 和 Windows 上生效，防止重复修改系统右键菜单 |
| 搜索与聚焦 | `search_input`、`list_focus`、`quicklook_focus`、`modal_focus`、`menu_focus` | 搜索输入框与各焦点控件 |
| 窗口菜单动画 | `window_menu_open`、`window_menu_task`、`window_menu_watch_task`、`window_menu_generation` | 标题栏窗口菜单动画与生命周期 |
| 打开队列 | `open_queue` | FIFO 队列，用于排队打开多个归档路径 |
| 书架 | `shelf` | 暂存待处理的拖放条目 |
| 预览 | `preview`、`preview_task`、`preview_cache`、`hover`、`hover_task`、`quicklook`、`quicklook_task` | 面板预览、悬停预览、Quick Look 预览及其后台任务与缓存 |
| 任务 | `job`、`job_task`、`next_job_id` | 长时间运行的打开、解压、导出任务的进度与取消标志 |
| 设置与主题 | `settings`、`palette`、`system_dark` | 用户设置、主题调色板和是否使用深色模式 |
| 通知 | `toast`、`toast_task`、`toast_generation` | 信息、警告、成功、失败提示 |
| 临时资源 | `cache_dir`、`next_cache_id` | 基于 `tempfile::TempDir` 的本地临时目录，用于预览缓存与分卷合并 |

构造函数会加载 `Settings`，计算当前系统的深浅色模式，创建 `Palette`，建立窗口外观变化订阅，初始化搜索输入、订阅机制、焦点句柄和临时目录；在 macOS 或 Windows 上还会把 `shell_menu_busy` 置为 `false`。

**章节来源**

- [src/app.rs:560-728](file://src/app.rs#L560-L728)
- [src/settings.rs:20-77](file://src/settings.rs#L20-L77)
- [src/theme.rs:1-200](file://src/theme.rs#L1-L200)

### `ArchiveWindowState` 单窗口归档状态

除了标签页之外，ZipBox 还支持仅针对单个归档路径运行：`ArchiveWindowState` 持有该窗口的源路径、显示名、打开错误、可选待处理解压器、列表或图标视图模式和悬停预览开关。它的 `set_source` 会在目标路径发生变化时清空旧的 `pending_extraction`，同时刷新 `source_name`、`open_error` 和窗口标题。这个结构把“哪个归档正在被打开或等待密码”的状态从 `ZipBoxApp` 抽离出来，使普通标签页流程和独立归档窗口流程能够共用打开队列。

**章节来源**

- [src/app.rs:40-116](file://src/app.rs#L40-L116)

### `TabState` 标签页状态

每个 `TabState` 对应一个已打开归档实例，并维护自身导航栈、选择集、可见行、排序和搜索状态：

| 字段 | 含义 |
|---|---|
| `id` | 唯一标签页标识 |
| `stack` | 以 `ArchiveLevel` 为元素的层级栈，用于支持嵌套归档进入 |
| `current_dir` | 当前目录前缀 |
| `back_stack`、`forward_stack` | 返回/前进历史 |
| `selection` | 基于 `Arc<BTreeSet<String>>` 的选择路径集合，默认值由 `Arc` 共享且不可变 |
| `last_clicked` | 上一次点击的路径，用于 Shift 多选延续锚点 |
| `marquee` | 矩形选区起点、当前位置、指针位置、初始选择和修饰键等 |
| `visible` | 当前显示的行 `RowData` 列表，同样使用 `Arc` |
| `sort_key`、`sort_asc` | 名称、大小、修改时间、压缩大小的排序维度与方向 |
| `scroll` | 均匀列表滚动定位 |
| `search` | 搜索关键词 |
| `preview_path` | 当前预览条目路径 |

`TabState::new` 会在构造后自动调用 `rebuild()`，从而立即计算首次可见行。

**章节来源**

- [src/app.rs:118-170](file://src/app.rs#L118-L170)

### 可编辑性判断

`TabState::editable()` 决定当前标签页是否允许进行删除、重命名、添加等 ZIP 编辑操作。它的判断规则非常明确：

1. 标签页的层级栈长度必须等于 `1`。如果用户已进入某个嵌套归档，`stack.len()` 大于 `1`，则不允许编辑。
2. 当前级别下的归档格式必须是 `ArchiveFormat::Zip`。
3. `encrypted` 必须为 `false`。
4. `is_split` 必须为 `false`，即不能是分卷压缩包。

这意味着只有**单级、非加密、未拆分的 ZIP 归档**才能进行就地编辑。其他格式、嵌套层级或受保护档案都会静默返回 `false`，从而关闭对应的 UI 编辑能力。

**章节来源**

- [src/app.rs:201-208](file://src/app.rs#L201-L208)
- [src/engine/types.rs:94-131](file://src/engine/types.rs#L94-L131)
- [src/engine/edit.rs:201-215](file://src/engine/edit.rs#L201-L215)

### 队列化打开

`queue_open_paths` 接收一组 `PathBuf`，遍历每个路径：

1. 调用 `ArchiveFormat::detect_file` 识别格式。
2. 若成功识别，放入 `open_queue`。
3. 若无法识别，加入 `unsupported` 记录以便后续反馈。
4. 如果没有可支持的候选，并且处于独立归档窗口中，则设置 `ArchiveWindowState::open_error` 为 `UnsupportedFormat`，提前返回。
5. 若有部分不支持的文件，通过 `show_toast` 提示“已忽略 N 个不支持的文件”。
6. 最后统一调用 `start_next_open`，逐条异步执行 `engine::open_archive`。

如果当前已经存在活跃的归档窗口和活动标签页，新打开请求会被转发到另一个窗口，避免同一进程内多个入口互相竞争。`start_next_open` 还会检查 `self.job.is_some()` 或 `self.quicklook.is_some()`，只有在没有更高优先级任务时才真正出队并打开下一个归档。

这种设计避免了一次同步打开大量归档造成的主线程阻塞，并把批量路径统一收敛到同一队列中处理。

**章节来源**

- [src/app.rs:800-890](file://src/app.rs#L800-L890)
- [src/engine/read.rs:60-119](file://src/engine/read.rs#L60-119)

### 行数据 `RowData`

每行代表一个归档条目或目录项，其字段包括路径、显示名、是否目录、原始索引、大小、压缩大小、修改时间、加密标志、是否内嵌归档、父目录提示等。搜索分支和非搜索分支都会构造 `RowData`，区别在于：

- **搜索分支**：对所有符合 glob 或子串匹配条件的条目构造完整 `RowData`，`entry_index` 指向条目索引，`parent_hint` 携带父目录字符串。
- **目录分支**：非搜索模式下按当前目录前缀筛选，先收集子目录再收集文件，再调用 `sort_rows` 排序。

`sort_rows` 保证目录排在文件前面，再根据 `SortKey` 进行大小写不敏感的名称比较、数值型大小比较、可选时间比较或压缩大小比较。`util.rs` 中的 `format_size`、`format_size_opt`、`format_ratio`、`format_date` 等函数负责把二进制尺寸和时间戳转换为可读文本。

**章节来源**

- [src/app.rs:118-170](file://src/app.rs#L118-L170)
- [src/app.rs:209-245](file://src/app.rs#L209-L245)
- [src/util.rs:15-84](file://src/util.rs#L15-L84)

### 文件关联与 Shell 菜单状态

`ZipBoxApp` 通过 `configuration` 字段持有统一的 `ConfigurationPage` 枚举，新增“文件关联”与“右键菜单”两个配置页面：

| 配置页面 | 承载状态 | 数据来源 |
|---|---|---|
| `General` | 常规外观、预览、缩略图偏好 | `Settings` |
| `Associations(AssociationState)` | 已注册标志、各扩展格式声明、错误信息，macOS 上额外携带待处理扩展 | `associations::register` 与 `platform::format_status` |
| `ShellMenu(ShellMenuState)` | 各平台右键菜单位置 × “解压到此处/解压到同名文件夹”开关与错误信息 | `associations::set_context_menu` 与 `ShellMenuState::load` |

`AssociationState` 暴露以下字段：

| 字段 | 含义 |
|---|---|
| `registered` | 是否已通过 `associations::register` 完成基础类型登记 |
| `formats` | 支持扩展的 `FormatAssociation` 列表，每条携带扩展名、当前应用与是否默认打开 |
| `error` | 最近一次关联操作的错误消息 |
| `pending` | 仅限 macOS，表示当前正等待系统返回默认打开方式的设置结果 |

`ShellMenuState` 维护的是实际存在于系统菜单中的组合集合，并按 `(ShellMenuLocation, ShellExtraction)` 查找开关状态；`ShellExtraction` 区分 `Here`（解压到此处）和 `InFolder`（解压到同名文件夹），`ShellMenuLocation` 区分 macOS 的 `QuickActions`、`Services` 和 Windows 的 `Explorer`。

**章节来源**

- [src/app.rs:560-728](file://src/app.rs#L560-L728)
- [src/associations.rs:1-130](file://src/associations.rs#L1-L130)
- [src/ui/configuration_window.rs:1-35](file://src/ui/configuration_window.rs#L1-L35)

### 关联修复方法

`repair_associations` 是当前可见配置页面的关联修复入口：

1. 通过 `association_state_mut()` 取出 `ConfigurationPage::Associations`。
2. 在 macOS 上，如果 `state.pending.is_some()`，说明系统弹窗尚未返回结果，此时**提前返回**，不会发起下一次系统调用。这是为了保证每次系统权限确认只对应一个待处理结果。
3. 在其他平台上，无论 `pending` 是否为空，都会直接调用 `associations::register()` 重新登记。
4. 用 `AssociationState::load()` 替换现有状态，把 `err().cloned()` 写入 `error`。
5. 通知界面刷新。

也就是说，macOS 上的 `pending` 字段不只是展示标记，还是排他性的并发信号。

**章节来源**

- [src/app.rs:3150-3172](file://src/app.rs#L3150-L3172)
- [src/associations.rs:126-149](file://src/associations.rs#L126-L149)

### Shell 菜单设置方法

`set_shell_extraction` 只允许在 macOS 和 Windows 上编译，用于切换右键菜单行为：

1. 如果 `shell_menu_busy` 为真，直接返回，拒绝重复请求。
2. 验证当前配置页面确实是 `ConfigurationPage::ShellMenu`。
3. 把 `shell_menu_busy` 置为 `true`，清空错误并刷新界面。
4. 在后台 spawn 中调用 `associations::set_context_menu(...)`；macOS 版本接受 `BackgroundExecutor`，Windows 版本同步返回结果。
5. 更新时重新加载 `ShellMenuState`，把错误写入 `state.error`。
6. 不论成功与否都释放 `shell_menu_busy`。

由于该标志是 `ZipBoxApp` 的直接字段，即使界面还在显示“处理中”，新的设置按钮也不会再次触发系统调用。

**章节来源**

- [src/app.rs:3180-3208](file://src/app.rs#L3180-L3208)
- [src/associations.rs:80-118](file://src/associations.rs#L80-L118)

### 默认关联设置方法

`set_default_association` 根据目标操作系统分为两种实现：

**macOS 版本**：

1. 通过 `association_state_mut()` 取出关联状态；页面不存在时直接返回。
2. 如果 `state.pending.is_some()`，直接返回，保证一次只等待一个系统响应。
3. 调用 `associations::request_default(extension)`；失败时把错误写入 `state.error` 后立即返回。
4. 清空旧错误，把待处理扩展存入 `state.pending`。
5. 用 `cx.spawn_in(window, ...)` 保持与窗口一致的生命周期。
6. 等待 oneshot 结果，如果回调发生时页面已被销毁，或者 `pending` 已被新的请求覆盖，则不做任何回写。
7. 刷新整个 `AssociationState`，并根据成功或失败弹出对应 Toast。

**Windows 版本**：

1. 通过 `HasWindowHandle::window_handle(window)` 获取窗口句柄。
2. 通过 `OpenWithDialog` 调起系统“默认应用设置”对话框，让系统承担实际的关联变更。
3. 更新关联状态并刷新界面。

因此，`pending` 只在 macOS 上具有等待确认语义；Windows 侧由对话框和 UI 重建承担同步职责，不涉及这一字段。

**章节来源**

- [src/app.rs:3209-3265](file://src/app.rs#L3209-L3265)
- [src/associations.rs:1-25](file://src/associations.rs#L1-L25)

### 典型工作流：从用户打开归档到界面重渲染

下面的序列图展示了最常见的“打开一个或多个归档”的工作流。

```mermaid
sequenceDiagram
    participant 用户 as "用户"
    participant 入口 as "main.rs"
    participant 应用 as "ZipBoxApp"
    participant 引擎 as "engine::open_archive"
    participant 标签页 as "TabState"
    participant 视图 as "ui.rs"

    用户->>入口: "快捷键 Ctrl+O 或传入路径"
    入口->>应用: "queue_open_paths(paths)"
    应用->>应用: "检测格式并存入 open_queue"
    应用->>引擎: "start_next_open 逐个 open_archive"
    引擎-->>应用: "OpenedArchive"
    应用->>标签页: "TabState::new"
    标签页->>标签页: "initial_dir 和 compute_rows"
    标签页-->>应用: "更新 visible 与选择集"
    应用-->>视图: "cx.notify()"
    视图-->>用户: "重新渲染归档列表"
```

**图表来源**

- [src/app.rs:800-905](file://src/app.rs#L800-L905)
- [src/app.rs:209-245](file://src/app.rs#L209-L245)
- [src/engine/read.rs:60-119](file://src/engine/read.rs#L60-119)

另一个重要工作是 ZIP 编辑流程：

```mermaid
sequenceDiagram
    participant 用户 as "用户"
    participant 视图 as "ui.rs"
    participant 应用 as "ZipBoxApp"
    participant 引擎 as "engine::save_zip_edits"
    participant 存储 as "目标 ZIP"

    用户->>视图: "删除或重命名条目"
    视图->>应用: "构造确认操作并调用删除"
    应用->>应用: "累计 ZipEdits"
    应用->>引擎: "save_zip_edits(OpenedArchive, ZipEdits, dest, progress, cancel)"
    引擎->>引擎: "校验仅 ZIP 且非加密"
    引擎-->>应用: "EditResult"
    应用-->>视图: "更新状态并通知渲染"
    引擎->>存储: "写出新 ZIP 并提交"
```

**图表来源**

- [src/app.rs:201-245](file://src/app.rs#L201-L245)
- [src/engine/edit.rs:201-332](file://src/engine/edit.rs#L201-L332)

### 文件关联与 Shell 菜单的配置流程

```mermaid
flowchart TD
    Start["打开配置窗口"] --> Page{"当前配置页面"}
    Page -->|"常规"| General["写入 Settings 并保存"]
    Page -->|"文件关联"| Assoc["显示 AssociationState"]
    Page -->|"右键菜单"| Shell["显示 ShellMenuState"]

    Assoc --> Repair["调用 repair_associations"]
    Repair --> MacCheck{"macOS 且 pending 非空？"}
    MacCheck -->|"是"| Return["直接返回，等待系统确认"]
    MacCheck -->|"否"| Register["调用 associations::register()"]
    Register --> LoadAssoc["AssociationState::load()"]
    LoadAssoc --> NotifyAssoc["写入 error 并 notify"]

    Shell --> SetAction["调用 set_shell_extraction(location, action, enabled)"]
    SetAction --> Busy{"shell_menu_busy ?"}
    Busy -->|"是"| Reject["拒绝重复请求"]
    Busy -->|"否"| Spawn["spawn 后台设置"]
    Spawn --> LoadShell["ShellMenuState::load()"]
    LoadShell --> Release["清除 busy 与 error"]
```

**图表来源**

- [src/app.rs:3150-3208](file://src/app.rs#L3150-L3208)
- [src/associations.rs:126-149](file://src/associations.rs#L126-L149)

### 应用层与引擎层的协调

`engine` 模块通过 `mod.rs` 重新导出关键符号，形成稳定的契约面：

- 打开：`open_archive`、`prepare_source`
- 创建与创建选项：`create_archive`、`CreateOptions`、`CompressionLevel`、`CreateFormat`、`ZipMethod`
- 提取：`extract_archive`、`ExtractReport`、`OverwriteMode`、`read_entry_bytes`
- ZIP 编辑：`ZipEdits`、`EditResult`、`save_zip_edits`
- 预览：`preview_entry`、`PreviewPayload`
- 通用类型：`ArchiveEntry`、`OpenedArchive`、`ArchiveFormat`、`EngineError`、`ProgressUpdate`

`app.rs` 对这些类型的典型用法包括：

- 调用 `engine::open_archive` 时传入路径、可选密码和闭包形式的进度回调，随后根据结果新建或更新 `TabState`。
- 在 ZIP 编辑场景中，先把增删改计划包装为 `ZipEdits`，再调用 `engine::save_zip_edits`。
- 在解压场景中，把用户选择的 `OverwriteMode`、目的路径和候选条目传给 `engine::extract_archive`。
- 把 `ProgressUpdate` 展示为任务进度，并在失败时映射成 `EngineError` 的用户可读提示。

**章节来源**

- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)
- [src/engine/read.rs:60-119](file://src/engine/read.rs#L60-119)
- [src/engine/edit.rs:201-332](file://src/engine/edit.rs#L201-L332)
- [src/app.rs:1-14](file://src/app.rs#L1-L14)

### 应用层与设置、主题的协调

设置模块暴露 `AppearanceMode`、`show_preview`、`hover_preview` 等字段，并提供 `load`、`save`、`config_path`。应用启动时：

1. `Settings::load` 从配置路径读取 JSON。
2. `appearance.resolve_dark(system_dark)` 得出当前深浅色策略。
3. 主题模块根据深浅色生成 `Palette`，然后调用 `Theme::change` 和 `Theme::update` 把字号、圆角、颜色、字体族写入全局主题。
4. 窗口外观变化时，应用通过订阅回调刷新 `system_dark`，并在“跟随系统”模式下即时应用新配色。

UI 层通过 `crate::theme::Palette` 获取具体颜色，例如按钮高亮、选中背景、危险色、表格表头等。

**章节来源**

- [src/settings.rs:1-77](file://src/settings.rs#L1-L77)
- [src/theme.rs:1-200](file://src/theme.rs#L1-L200)
- [src/app.rs:560-728](file://src/app.rs#L560-L728)

### 应用层与关联状态的协调

`ZipBoxApp` 并不直接操作系统注册表或 Info.plist，而是委托给 `associations` 模块提供的 `register`、`format_status`、`request_default`、`set_context_menu` 等接口。应用负责：

- 决定何时重新登记关联。
- 阻止 macOS 上的重复系统请求。
- 在后台任务结束后用最新结果覆盖 `AssociationState` 或 `ShellMenuState`。
- 把错误转为界面可见的 `error` 字段。
- 对成功场景弹出成功 Toast，对失败场景弹出错误 Toast。
- 在非 macOS 平台保留原有的行为差异。

`configuration_window.rs` 消费这些状态，并用“刷新”按钮触发 `AssociationState::refresh_formats`，或通过复选框调用 `set_shell_extraction`，最终形成“界面 ↔ app ↔ associations → 平台 API”的单向调用链。

**章节来源**

- [src/app.rs:3150-3265](file://src/app.rs#L3150-L3265)
- [src/ui/configuration_window.rs:1-122](file://src/ui/configuration_window.rs#L1-L122)
- [src/associations.rs:1-130](file://src/associations.rs#L1-L130)

### 动作回调调度

`src/app.rs` 顶部用 `actions!(zipbox, [...])` 声明了公开动作，包括 `ExtractAction`、`FocusSearch`、`SettingsAction`、`CloseTab`、`SelectAllFiles`、`QuickLookAction`、`SaveQuickLook`、`EscapeAction`、`QuitZipBox`、方向移动、扩展选择、`OpenSelection`、`GoParent` 和 `DeleteSelection`。这些动作在 `src/main.rs` 中注册快捷键，并由 GPUI 框架分发到 `ZipBoxApp` 的行为处理器。

典型回调的职责分工如下：

| 动作 | 主要职责 |
|---|---|
| `OpenFile` | 触发文件选择，确认后传给 `queue_open_paths` |
| `NewArchive` | 创建新建归档模态框 |
| `ExtractAction` | 弹出提取模态框，汇总选中路径后发起解压 |
| `TogglePreview` | 切换侧边预览面板 |
| `FocusSearch` / `blur_search` | 将输入焦点移入或移出搜索输入 |
| `CloseTab` | 移除指定标签页，并在空标签页时清空预览和搜索 |
| `OpenSelection` | 打开选中条目；如条目是嵌套归档则进入下一层级 |
| `DeleteSelection` | 删除选中条目，最终通过 `save_zip_edits` 落盘 |
| `GoParent` | 回退至上一级目录 |

`on_row_click`、`on_row_hover`、`on_row_mouse_move` 等行级回调负责区分目录点击、普通文件点击、Shift 多选、嵌套归档点击以及预览键。双击或回车通常会走 `OpenSelection` 语义；预览键会触发 `toggle_preview` 或 `refresh_preview`。

**章节来源**

- [src/app.rs:25-47](file://src/app.rs#L25-L47)
- [src/main.rs:87-135](file://src/main.rs#L87-L135)
- [src/app.rs:1022-1100](file://src/app.rs#L1022-L1100)
- [src/app.rs:1332-1435](file://src/app.rs#L1332-L1435)

### 行数据构造与排序

`compute_rows` 是每一行数据的集中构造点：

1. 若有搜索词，遍历全部 `entries`，对 `path` 和 `name()` 分别做 `glob_or_contains` 匹配。
2. 匹配成功则构造 `RowData`，其中 `entry_index` 指向条目索引，`parent_hint` 携带父目录字符串。
3. 无搜索词时，先以 `current_dir` 加斜杠作为前缀，跳过不符合路径的项目。
4. 把子目录先存入 `BTreeMap`，文件存入 `Vec<RowData>`。
5. 目录优先于文件输出。
6. 最后调用 `sort_rows` 完成整体排序。

这种结构把“过滤”和“排序”放在一次扫描中完成，减少重复遍历。

**章节来源**

- [src/app.rs:209-245](file://src/app.rs#L209-L245)
- [src/app.rs:245-300](file://src/app.rs#L245-L300)
- [src/util.rs:158-215](file://src/util.rs#L158-L215)

### 任务调度与长任务防护

`run_job` 把“工作闭包 + 完成回调”转成一个 `JobState`：

- 如果已有进行中任务，直接弹出警告 Toast 并拒绝新任务。
- 通过自增的 `next_job_id` 追踪任务，防止旧回调覆盖新状态。
- 把工作放入独立线程执行，并用 `std::panic::catch_unwind` 捕获 panic，转成 `EngineError::message("任务意外中止")`。
- 通过 `mpsc::channel` 在后台线程与 GPUI 任务之间传递结果。
- 每 85 毫秒轮询一次结果通道，因此进度展示天然带有节流效果。
- 失败时会忽略“取消”和“需要密码”两类无需 Toast 的错误；其余错误通过 `show_toast` 提示。

这个模型与 `queue_open_paths`、`set_shell_extraction`、`set_default_association` 的异步分支共同构成了应用层的任务边界。

**章节来源**

- [src/app.rs:1000-1165](file://src/app.rs#L1000-L1165)

---

## 架构总览

应用层处于中间位置，上游承接 `main.rs` 的程序参数和 GPUI 事件，下游委托 `engine` 做实际的磁盘与压缩包操作，并通过 `associations` 对接系统文件类型注册与右键上下文菜单。

```mermaid
sequenceDiagram
    participant 用户 as "用户"
    participant 入口 as "main.rs"
    participant 应用 as "app.rs<br/>ZipBoxApp"
    participant 引擎 as "engine::open_archive"
    participant 标签页 as "TabState"
    participant 关联 as "associations"
    participant 视图 as "ui.rs"

    用户->>入口: "点击 OpenFile 或传入归档路径"
    入口->>应用: "queue_open_paths(paths)"
    应用->>引擎: "open_archive(path, password, progress)"
    引擎-->>应用: "OpenedArchive"
    应用->>标签页: "TabState::new(archive, password)"
    标签页-->>应用: "computed visible rows"
    用户->>关联: "修复文件或右键菜单"
    关联-->>应用: "AssociationState 或 ShellMenuState"
    应用-->>视图: "notify() 后重渲染"
    视图-->>用户: "显示归档内容或配置页面"
```

**图表来源**

- [src/app.rs:800-1000](file://src/app.rs#L800-L1000)
- [src/app.rs:3150-3208](file://src/app.rs#L3150-L3208)
- [src/associations.rs:126-149](file://src/associations.rs#L126-L149)

---

## 详细组件分析

### 状态与行为类结构

```mermaid
classDiagram
    class ZipBoxApp {
        +tabs
        +active
        +archive_window
        +configuration
        +shell_menu_busy
        +settings
        +palette
        +open_queue
        +shelf
        +preview
        +job
        +queue_open_paths()
        +repair_associations()
        +set_shell_extraction()
        +set_default_association()
    }

    class ArchiveWindowState {
        +source_path
        +source_name
        +open_error
        +pending_extraction
        +view_mode
        +hover_preview
    }

    class TabState {
        +id
        +stack
        +current_dir
        +selection
        +visible
        +search
        +sort_key
        +editable() bool
        +selected_paths()
        +rebuild()
        -compute_rows()
    }

    class AssociationState {
        +registered
        +formats
        +error
        +pending
    }

    class ShellMenuState {
        +enabled
        +error
    }

    class RowData {
        +path
        +name
        +is_dir
        +entry_index
        +size
        +compressed
        +modified
        +encrypted
        +is_archive
    }

    ZipBoxApp --> ArchiveWindowState : "单窗口归档"
    ZipBoxApp --> TabState : "拥有多个"
    ZipBoxApp --> AssociationState : "配置页面持有"
    ZipBoxApp --> ShellMenuState : "配置页面持有"
    TabState --> RowData : "生成可见行"
```

**图表来源**

- [src/app.rs:40-170](file://src/app.rs#L40-L170)
- [src/app.rs:560-728](file://src/app.rs#L560-L728)
- [src/associations.rs:80-149](file://src/associations.rs#L80-L149)

#### 打开流程图

```mermaid
flowchart TD
    Start["开始"] --> Collect["收集候选路径"]
    Collect --> Detect{"能识别格式吗"}
    Detect -->|"否"| Unsupported["加入不支持列表"]
    Detect -->|"是"| Queue["加入 open_queue"]
    Queue --> More{"还有路径吗"}
    More -->|"是"| Collect
    More -->|"否"| CheckNone{"有没有支持项"}
    CheckNone -->|"否"| SetError["设置 unsupported format 错误"]
    CheckNone -->|"是"| ShowToast["忽略不支持文件并提示"]
    ShowToast --> Worker{"队列是否还有任务"}
    SetError --> End(["结束"])
    Worker -->|"否"| End
    Worker -->|"是"| Open["engine.open_archive"]
    Open --> Ok{"成功吗"}
    Ok -->|"否"| HandleErr["处理错误或继续下一个"]
    Ok -->|"是"| NewTab["TabState::new"]
    NewTab --> Push["加入 tabs 并激活"]
    Push --> Continue{"还有其他队列项吗"}
    HandleErr --> Continue
    Continue --> Worker
```

**图表来源**

- [src/app.rs:800-905](file://src/app.rs#L800-L905)

### 文件关联状态流转

```mermaid
flowchart TD
    Click["点击“修复关联”"] --> TakeState["取得 AssociationState"]
    TakeState --> PlatformCheck{"目标平台且 pending 非空"}
    PlatformCheck -->|"macOS"| Block["直接返回，避免二次请求"]
    PlatformCheck -->|"其他"| CallRegister["调用 associations::register()"]
    CallRegister --> Reload["AssociationState::load()"]
    Reload --> SaveError["保存 error 并 notify"]
    SaveError --> Refresh["界面刷新"]
```

**图表来源**

- [src/app.rs:3150-3172](file://src/app.rs#L3150-L3172)

### 依赖关系分析

应用层对外部依赖可分为四类。

| 依赖类别 | 主要成员 | 耦合说明 |
|---|---|---|
| 引擎层 | `open_archive`、`create_archive`、`extract_archive`、`save_zip_edits`、`preview_entry`、`OpenedArchive`、`EngineError` | 只依赖导出的公共类型和函数，业务逻辑集中在 `engine` |
| 文件关联层 | `AssociationState`、`ShellMenuState`、`ShellExtraction`、`register`、`request_default`、`set_context_menu` | 应用负责调度与结果刷新，平台细节留在 `associations` |
| 设置与主题 | `Settings`、`AppearanceMode`、`Palette`、`apply` | 应用层负责组合，主题模块只做主题写入 |
| 界面层 | `ui.rs`、`ui/configuration_window.rs`、`util.rs` | `ui` 系列模块引用 `crate::app::*`，形成单向消费关系 |

```mermaid
graph LR
    App["app.rs"] --> Engine["engine 模块"]
    App --> Associations["associations.rs"]
    App --> Settings["settings.rs"]
    App --> Theme["theme.rs"]
    App --> Util["util.rs"]
    UI["ui.rs 与 configuration_window.rs"] --> App
    Main["main.rs"] --> App
```

**图表来源**

- [src/app.rs:1-14](file://src/app.rs#L1-L14)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)
- [src/main.rs:10-14](file://src/main.rs#L10-L14)
- [src/ui/configuration_window.rs:1-35](file://src/ui/configuration_window.rs#L1-L35)

`TabState` 通过 `Arc<BTreeSet<String>>` 管理选择集，通过 `Arc<Vec<RowData>>` 管理可见行。这两处使用 `Arc` 的好处是：

- 避免在每次搜索、排序或切换时深拷贝大向量。
- 在视图层可安全跨上下文共享只读视图。
- 真正发生变化时才替换整个 `Arc` 指针，配合 `notify` 触发增量重绘。

需要注意 `TabState::selection` 本身被替换为新的 `Arc`，因此在选择发生变化的地方仍会改变引用。

**章节来源**

- [src/app.rs:118-170](file://src/app.rs#L118-L170)
- [src/engine/types.rs:133-161](file://src/engine/types.rs#L133-L161)

---

## 性能注意事项

以下建议来源于代码的实际数据结构与算法设计。

1. **避免频繁重建可见行**  
   `compute_rows` 会为每个条目分配 `String`，并在搜索分支中对每个条目调用两次匹配判断。对于条目数量很大的归档，应优先利用现有 `search` 变更检查、选择集归零、预览清空和滚动偏移重置的组合逻辑，减少不必要的完全重建。

2. **利用 `Arc` 共享只读行列表**  
   `visible` 已被设计为 `Arc<Vec<RowData>>`，视图层不应复制该长向量。任何更新都应新建 `Vec` 后再包装进新的 `Arc` 并赋值给 `visible`。

3. **排序开销随条目数量线性增长**  
   `sort_rows` 使用稳定排序，先按目录优先，再按所选键比较。大量条目时应尽量避免在无意义的排序条件下反复触发，例如搜索文本未变化时跳过排序。

4. **搜索匹配成本**  
   当前实现会对每个条目同时检查路径与文件名。如果未来搜索结果规模扩大，可考虑引入后缀树、倒排索引或仅对首层目录预过滤。

5. **引擎打开是 I/O 密集任务**  
   `queue_open_paths` 已将打开过程纳入队列，但引擎层仍然逐条处理 `progress` 回调。`run_job` 使用 85 毫秒轮询间隔限制 UI 更新频率，这一思路可推广到其他长任务。

6. **预览缓存**  
   应用层已有 `preview_cache: HashMap<String, PreviewPayload>`，应确保以稳定路径或条目路径为键，避免重复解码相同内容。

7. **临时目录与分卷合并**  
   `open_archive` 对 `.001` 结尾的分卷会扫描同目录下连续编号的文件并合并到临时目录。这会增加一次顺序 I/O，因此不应在高频热路径中重复调用。

8. **ZIP 编辑的流式写出**  
   `save_zip_edits` 通过 `ZipWriter` 逐步复制、添加和写出条目，并使用取消标志中断耗时循环。这是处理大归档最合理的方案之一，但在添加大量文件前应尽量减少重复的目录扫描。

9. **主题更新频率**  
   `theme::apply` 会一次性更新较多主题颜色。它仅在设置变化或窗口外观变化时调用，应避免将其置于渲染循环内部。

10. **Shell 菜单设置的重复保护**  
    `shell_menu_busy` 可以防止短时间内多次修改系统右键菜单，这对注册表或 Quick Actions 这类可能产生副作用的平台操作很重要。

11. **关联修复的重复保护**  
    macOS 上通过 `AssociationState::pending` 拒绝并发系统请求。应用层应继续保持这一约定，否则可能出现多个窗口同时弹授权框、回调互相覆盖的问题。

12. **任务 ID 避免交叉污染**  
    `run_job` 使用 `next_job_id` 过滤过期回调；`queue_open_paths` 通过 `start_next_open` 保证同一时刻只有一个归档打开任务；`ToastState` 使用 `toast_generation` 防御旧通知覆盖新通知。这些都是处理异步任务竞态的关键防线。

13. **UI 尺寸常量影响渲染复杂度**  
    `ui.rs` 中定义了行高、侧边栏宽度、预览宽度及若干动效时长常量。行数与可视区域越大，渲染压力越高；应在大档案场景中优先考虑虚拟列表、分页或延迟渲染策略。

[本节为通用性能建议，不直接分析具体代码片段，因此不列出章节来源]

---

## 故障排查指南

### 常见错误类型

`EngineError` 提供了明确的问题分类：

| 错误形态 | 适用场景 |
|---|---|
| `PasswordRequired` | 打开或预览时需要密码 |
| `WrongPassword` | 提供的密码不正确 |
| `Cancelled` | 用户取消正在进行的任务 |
| `UnsupportedFormat` | 文件格式无法识别或被拒绝 |
| `Message` | 自定义消息，例如分卷缺失、读取失败 |
| `Io` | 底层文件系统 I/O 异常 |

### 编辑失败的快速定位

如果 ZIP 编辑不可用，应从三个条件逐一排查：

1. `TabState::editable()` 是否为 `false`。
2. 是否为多级别嵌套归档。
3. 是否为加密或非 ZIP 格式。
4. `engine::save_zip_edits` 是否返回“仅 ZIP 支持编辑”“加密 ZIP 暂不支持”等消息。
5. 分卷压缩包是否未完成合并。

### 打开失败的处理思路

- 若 `QueueOpenProgress` 或错误提示中出现“找不到分卷文件”，应先确认同级目录下是否存在完整的连续编号分卷。
- 若出现“无法读取 ZIP”，应核对路径、权限、路径编码以及文件名中的不安全字符。
- 若需要密码，应区分 `PasswordPurpose::OpenPath`、`PasswordPurpose::Unlock` 和 `PasswordPurpose::OpenNestedFile`，确保解锁后正确执行 `UnlockAfter` 中的下一步。
- 如果所有候选路径都不被识别，应检查 `archive_window.open_error` 是否被设为 `UnsupportedFormat`。

### 关联配置失败的处理思路

1. 如果“修复关联”完全没有反应，检查目标平台是否支持 `associations::register`。
2. 如果 macOS 上反复点击没有效果，通常是 `AssociationState::pending` 仍不为空，说明上一次系统授权窗口尚未返回结果。
3. 如果右键菜单开关点击后立即恢复原状，检查 `shell_menu_busy` 是否仍在 `true`，或平台侧 `set_context_menu` 抛出的 `error` 是否为 `None`。
4. 如果默认打开方式没有更新，确认调用的是正确的平台版本：macOS 通过 `request_default` 的 oneshot 返回值，Windows 通过默认应用对话框完成。

### 界面卡住的排查要点

- 检查 `compute_rows` 是否在极大量条目且没有搜索条件时同步执行。
- 检查 `preview_cache` 是否随预览路径失效而被清理。
- 检查 `open_queue` 是否有未被消费的积压任务。
- 检查 `job.cancel` 原子标志是否能被取消任务及时读取。
- 检查 `shell_menu_busy` 是否因平台异常而永久保持 `true`，导致所有右键菜单设置请求被静默丢弃。
- 检查 `tab.index_by_id`、`tab_by_id` 等老接口是否误以为能按 id 取到任意标签页。

**章节来源**

- [src/engine/types.rs:240-276](file://src/engine/types.rs#L240-L276)
- [src/engine/read.rs:33-59](file://src/engine/read.rs#L33-L59)
- [src/engine/edit.rs:201-215](file://src/engine/edit.rs#L201-L215)
- [src/app.rs:201-245](file://src/app.rs#L201-L245)
- [src/app.rs:800-1165](file://src/app.rs#L800-L1165)
- [src/app.rs:3150-3265](file://src/app.rs#L3150-L3265)

---

## 结论

`src/app.rs` 的职责清晰且边界明确：它维护标签页、选择集、预览、任务、文件关联、Shell 右键菜单、设置、主题和打开队列，把所有用户操作抽象为动作回调，再通过 `engine` 模块完成真正的归档操作，并通过 `associations` 模块完成系统与应用的对接。`editable()` 的规则体现了保守的数据一致性原则——只有明确的、安全的、可原地回写的 ZIP 归档才允许编辑。

要理解这个文件的最佳方式是把它视为“调度器 + 视图状态机 + 平台请求编排器”：

- 用户触发键盘、鼠标、快捷方式、菜单或配置窗口事件。
- `main.rs` 注册的动作被派发进来。
- `queue_open_paths` 把批量路径转为队列。
- `run_job` 把任务推入后台线程，并通过 `next_job_id`、`job.cancel`、`toast_generation` 保证回调安全。
- `engine::open_archive` 返回 `OpenedArchive`。
- `TabState::new` 与 `compute_rows` 生成 `RowData`。
- `Repair_associations`、`set_shell_extraction`、`set_default_association` 分别驱动 `AssociationState` 与 `ShellMenuState` 的变化，并用 `pending`、`shell_menu_busy` 防止重复请求。
- 应用用 `notify` 驱动 `ui.rs` 和 `configuration_window.rs` 重新渲染。
- 删除和修改则通过 `ZipEdits` 汇总后交给 `save_zip_edits`。

在大规模归档场景下，最需要关注的仍是行构建、排序和预览解码的成本，以及任务回调的频率控制。在系统集成方面，则需要持续关注 `pending` 与 `shell_menu_busy` 这两个防重复锁的正确性，避免平台 API 被并发调用引发注册混乱或界面死锁。保持 `compute_rows`、`sort_rows`、预览缓存、任务取消机制和平台请求互斥策略的稳定使用，是维持该组件高性能和高可用性的关键。