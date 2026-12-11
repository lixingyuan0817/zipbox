# 归档解压与内容预览（engine/extract.rs & engine/preview.rs）

<cite>
**本文档引用的文件**
- [src/engine/extract.rs](file://src/engine/extract.rs)
- [src/engine/preview.rs](file://src/engine/preview.rs)
- [src/engine/edit.rs](file://src/engine/edit.rs)
- [src/engine/types.rs](file://src/engine/types.rs)
- [src/engine/mod.rs](file://src/engine/mod.rs)
- [src/app.rs](file://src/app.rs)
- [src/ui.rs](file://src/ui.rs)
- [src/main.rs](file://src/main.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [引擎对外导出清单](#引擎对外导出清单)
4. [核心组件](#核心组件)
5. [体系结构概览](#体系结构概览)
6. [详细组件分析](#详细组件分析)
7. [依赖关系分析](#依赖关系分析)
8. [性能注意事项](#性能注意事项)
9. [故障排查指南](#故障排查指南)
10. [结论](#结论)
11. [附录：调用示例](#附录调用示例)

## 简介

`src/engine` 模块提供压缩包读取、创建、编辑、解压与内容预览能力。本篇聚焦两个紧密协作的文件：

- `extract.rs`：把归档内容安全写出到目标路径，并输出 `ExtractReport`；同时提供单条目提取和限制字节直读。
- `preview.rs`：根据扩展名、二进制特征与元数据决定文本、Markdown、图片、二进制或嵌套归档预览，并通过 `QUICK_LOOK_TEXT_LIMIT` 与 `TextEncoding` 支持文件盒内文本编辑回写场景。
- `edit.rs`：通过 `replace_zip_entry` 支持对 ZIP 条目进行原地替换，用于“在文件盒内保存已编辑的文本”。

两者共同服务于应用界面中的悬浮预览、QuickLook、加入文件盒等交互行为。`app.rs` 中把 `HoverPreview` 模型改为可见性标记模型——只有鼠标仍在窗口且路径与代际匹配才置 `visible = true`；计时器改由 `spawn_in(window)` 派发，并在异步阶段先校验 `window.is_window_hovered()`；失败时不再显式关闭加载态，而由 UI 侧按需隐藏卡片。此外 `Escape` 快捷键在 `QuickLook` 与 `ArchiveDialog` 两种上下文下都能关闭弹窗或退出 QuickLook。

本篇覆盖：

- `OverwriteMode` 覆盖策略及 `finish_destination` / `unique_path` 的目标处理。
- `extract_archive` 的批量解压流程与进度追踪。
- `extract_entry_to` 的逐条目写入语义。
- `read_entry_bytes` 的字节直读与截断标志。
- `ExtractReport` 的报告结构。
- `HoverPreview` 新增 `visible` 字段以及生成期 `generation` 防重入。
- `Tracker` 与 `ProgressUpdate` 在长耗时操作中的贯穿方式。
- `PreviewPayload` 的所有变体以及 `encoding: Option<TextEncoding>`。
- `QUICK_LOOK_TEXT_LIMIT` 与 `TextEncoding::{Utf8, Utf8Bom, Utf16Le, Utf16Be}` 的用途。
- `preserve_line_endings` 如何把 CRLF 恢复为 `\r\n`。
- `replace_zip_entry` 的原地保留语义与前置校验。
- 与 `app.rs` 中悬浮预览和 Enter/space 快捷预览的联动。
- 大文件解压的内存与安全注意事项。

## 项目结构

`src/engine` 内部分层清晰：

| 文件 | 职责 |
|---|---|
| `types.rs` | 定义 `ArchiveFormat`、`ArchiveEntry`、`EngineError`、`OpenedArchive`、`ProgressCallback`、`ProgressUpdate` 等基础类型 |
| `read.rs` | 归档扫描与流式读取辅助逻辑，以及 `decode_xar_path`、`open_tar_stream`、`decode_zip_name` 等路径处理工具 |
| `extract.rs` | 批量解压、单条目提取、限制字节读取与目标路径安全处理 |
| `preview.rs` | 文本、Markdown、图片、二进制与嵌套归档预览决策，以及行尾保真与编码枚举 |
| `create.rs` | 新建归档 |
| `edit.rs` | ZIP 修改、重命名、新增与 `replace_zip_entry` 就地保存 |
| `mod.rs` | 将上述能力聚合为对外引擎接口 |

```mermaid
graph TB
    App["应用层 app.rs"] --> Engine["engine 模块接口"]
    App --> PreviewOverlay["ui.rs 悬浮预览卡片"]
    Engine --> Extract["extract.rs<br/>批量解压与读取"]
    Engine --> Preview["preview.rs<br/>预览格式决策与编码"]
    Engine --> Edit["edit.rs<br/>ZIP 条目原地替换"]
    Extract --> Types["types.rs<br/>ArchiveEntry、ProgressCallback"]
    Preview --> Types
    Edit --> Types
    Extract --> Reader["read.rs<br/>归档流式读取"]
    Extract --> Disk["文件系统目标目录"]
    Preview --> Cache["临时缓存目录"]
```

**图示来源**
- [src/engine/mod.rs:1-26](file://src/engine/mod.rs#L1-L26)
- [src/engine/extract.rs:1-40](file://src/engine/extract.rs#L1-L40)
- [src/engine/preview.rs:1-12](file://src/engine/preview.rs#L1-L12)

**章节来源**
- [src/engine/mod.rs:1-26](file://src/engine/mod.rs#L1-L26)
- [src/engine/extract.rs:1-40](file://src/engine/extract.rs#L1-L40)
- [src/engine/preview.rs:1-12](file://src/engine/preview.rs#L1-L12)

## 引擎对外导出清单

`src/engine/mod.rs` 统一暴露以下符号，供上层模块直接使用：

- `create`：`CompressionLevel`、`CreateFormat`、`CreateOptions`、`CreateResult`、`ZipMethod`、`create_archive`
- `edit`：`EditResult`、`ZipEdits`、`replace_zip_entry`、`save_zip_edits`
- `extract`：`ExtractReport`、`OverwriteMode`、`extract_archive`、`extract_entry_to`、`read_entry_bytes`
- `preview`：`PreviewPayload`、`QUICK_LOOK_TEXT_LIMIT`、`TextEncoding`、`preserve_line_endings`、`preview_entry`
- `read`：`open_archive`、`prepare_source`
- `types`：`ArchiveEntry`、`ArchiveFormat`、`EngineError`、`EngineResult`、`OpenedArchive`、`ProgressCallback`、`ProgressUpdate`、`normalize_entry_path`、`system_time_to_unix`

新增项集中在 `edit` 与 `preview` 两组：`replace_zip_entry` 使 UI 能向 ZIP 中原地替换某条目的数据；`QUICK_LOOK_TEXT_LIMIT`（当前 768 KiB）与 `TextEncoding` 让 `preview_entry` 返回可用于回写的编码信息。

**章节来源**
- [src/engine/mod.rs:1-26](file://src/engine/mod.rs#L1-L26)

## 核心组件

### 覆盖策略 OverwriteMode

`OverwriteMode` 是决定已存在目标如何处理已有文件的枚举：

| 变体 | 行为 |
|---|---|
| `Overwrite` | 直接覆盖已存在文件或目录 |
| `Skip` | 跳过已有项，并在报告警告中记录路径 |
| `Rename` | 保留原名，生成形如“文件名 (n).扩展名”的新路径 |

内部由 `finish_destination` 统一处理目标解析、符号链接祖先保护、父目录创建与覆盖分支；重命名由 `unique_path` 从序号 `2` 开始尝试候选路径，最多尝试至 `10_000`，最终退化为 `{stem}-copy{ext}`。

**章节来源**
- [src/engine/extract.rs:19-27](file://src/engine/extract.rs#L19-L27)
- [src/engine/extract.rs:158-218](file://src/engine/extract.rs#L158-L218)

### 悬浮预览可见性标记模型 HoverPreview

悬停时的内容预览不再使用独立的浮动任务状态，而是用 `app.rs` 中的 `HoverPreview` 携带 `visible` 字段表示是否应绘制悬浮卡片。其完整状态如下：

| 字段 | 含义 |
|---|---|
| `path` | 当前正在预览的归档内路径 |
| `pos` | 鼠标指针位置，用来定位悬浮卡片坐标 |
| `payload` | 引擎返回的 `PreviewPayload`，可能为空 |
| `visible` | 仅当该悬浮对象仍有效时才为 `true`，UI 用它决定是否绘制悬浮卡片 |
| `loading` | 是否需要显示加载指示器 |
| `password_needed` | 预览是否需要密码，需要时走解锁流程而不直接展示 |
| `generation` | 每次重新进入同一行的预览都递增，用于丢弃过期结果 |

新的可见性判定分为两层：

1. `on_row_hover` 首次悬停或切换到不同行时创建 `HoverPreview { visible: false, generation, ... }`。
2. 后台延迟 320 毫秒后，`cx.update` 取锁前先检查 `hover.path == hover_path && hover.generation == generation`；随后立即调用 `window.is_window_hovered()`，只要此时窗口已离开就不再置 `visible`，而是直接清空整个 `hover`，避免后续刷新渲染出残留卡片。
3. 命中时才设置 `hover.pos = window.mouse_position()`、`hover.visible = true` 并通知视图更新。
4. `render_archive_workspace` 在绘制工作区之前判断 `hover.visible && !quicklook && !modal && !menu` 再附加悬浮卡片，因此 QuickLook 开启时会优先显示全屏预览，不会重叠出悬浮小窗。
5. 当后台 `preview_entry` 完成但结果是密码错误、普通错误时，并不清除 `hover`，只更新 `payload` 或 `password_needed`；真正的隐藏仍然依赖可见性条件以及 `load_quick_look` 开头设置的 `self.hover = None; self.hover_task = None;`。

这种“标记而非显式关闭”的方式消除了过去“失败后必须显式 close loading”的状态同步分支，也让代际号成为取消陈旧请求的统一手段。

**章节来源**
- [src/app.rs:373-383](file://src/app.rs#L373-L383)
- [src/app.rs:1353-1488](file://src/app.rs#L1353-L1488)
- [src/ui.rs:80-96](file://src/ui.rs#L80-L96)

### 解压总入口 extract_archive

`extract_archive` 接收已打开归档、目标路径、可选条目选择、覆盖模式、密码、进度回调与取消信号，返回 `ExtractReport`。其主流程包括：

1. 创建目标根目录。
2. 构造 `Selection`，支持“全量选择”“精确路径集合”“目录前缀匹配”。
3. 对加密 ZIP 提前校验是否需要密码。
4. 遍历条目计算选中条目的解压缩后总字节数 `total` 和文件总数 `files_total`。
5. 初始化 `Tracker`。
6. 按 `ArchiveFormat` 路由到 ZIP、7Z、RAR、ISO、CAB、XAR、TAR 系列或单流归档的专用解压实现。
7. 结束后强制发出一次最终进度更新。
8. 返回累计报告。

进度信息包含当前完成字节、总字节、当前条目、已完成文件数和总文件数。

**章节来源**
- [src/engine/extract.rs:285-396](file://src/engine/extract.rs#L285-L396)

### 逐条目写入 extract_entry_to

`extract_entry_to(archive, entry, dest_file, password)` 是把指定归档条目单独取出并写入一个具体目标文件，不关心同目录下其他条目是否重复。它是预览功能写入临时图片文件的基础函数。

关键行为：

- 为目标文件创建父目录。
- 按归档类型选择具体读取器：ZIP、SevenZ、TAR 系列、单流归档（Gzip/Bzip2/Xz/Zstd）、Rar、ISO、CAB、XAR。
- 遇到无法识别的归档类型时返回 `UnsupportedFormat`。
- 找不到条目时返回错误。
- ZIP 解密失败时先删除部分写入的目标文件，避免残留半成品。
- ISO 与 XAR 中禁止把文件夹或链接写成普通文件。

**章节来源**
- [src/engine/extract.rs:804-1050](file://src/engine/extract.rs#L804-L1050)

### 字节直读 read_entry_bytes

`read_entry_bytes(archive, entry, limit, password)` 只读取某个条目的最多 `limit` 字节，并返回 `(bytes, truncated)`。它用于预览场景下限制内存占用。

主要特点：

- ZIP、7Z、TAR、单流归档、ISO、CAB、XAR 各自实现限制读取。
- ZIP/RAR/SevenZ 对加密条目进行密码检查，并将错误统一映射为 `PasswordRequired` 或 `WrongPassword`；ZIP 解密失败的其它错误也归入 `WrongPassword`。
- RAR 路径额外拒绝大于 256 MiB 的条目，返回明确消息。
- ISO 使用 `node.entry.file_size()` 作为上限，再按 offset 循环读取，最后 `truncate` 到实际读取偏移。
- 未找到条目时返回带路径的错误。

**章节来源**
- [src/engine/extract.rs:993-1190](file://src/engine/extract.rs#L993-L1190)

### 进度追踪 Tracker 与进度回调

`Tracker` 封装进度回调、总字节、已写字节、当前条目名称和节流更新时间。每次新增字节、开始新文件或完成文件时会尝试发送 `ProgressUpdate`。为避免频繁回调，默认节流周期为 40 毫秒，除非显式要求强制刷新。

```mermaid
flowchart TD
    Start(["开始解压"]) --> OpenArchive["打开已打开归档"]
    OpenArchive --> Select["构造 Selection 并计算 total、files_total"]
    Select --> BuildTracker["构建 Tracker"]
    BuildTracker --> Dispatch{"判断 ArchiveFormat"}
    Dispatch --> Zip["ZIP 逐个条目解压"]
    Dispatch --> SevenZ["7Z 遍历条目"]
    Dispatch --> Tar["TAR 系列流式读取"]
    Dispatch --> Single["单流归档 Gzip/Bzip2/Xz/Zstd"]
    Zip --> Track["write_stream 循环写块并 tracker.add"]
    SevenZ --> Track
    Tar --> Track
    Single --> Track
    Track --> Emit["按 40 毫秒节流或强制触发 ProgressUpdate"]
    Emit --> FinishFiles{"还有条目？"}
    FinishFiles -->|是| Track
    FinishFiles -->|否| Report["收集 ExtractReport 并结束进度"]
    Report --> End(["返回报告"])
```

**图示来源**
- [src/engine/extract.rs:64-150](file://src/engine/extract.rs#L64-L150)
- [src/engine/extract.rs:233-276](file://src/engine/extract.rs#L233-L276)
- [src/engine/extract.rs:301-396](file://src/engine/extract.rs#L301-L396)

**章节来源**
- [src/engine/extract.rs:64-150](file://src/engine/extract.rs#L64-L150)
- [src/engine/extract.rs:233-276](file://src/engine/extract.rs#L233-L276)

### 报告结构 ExtractReport

`ExtractReport` 记录解压结果：

| 字段 | 含义 |
|---|---|
| `files` | 成功写入的文件数量 |
| `dirs` | 成功创建的目录数量 |
| `bytes` | 成功写出的累计字节数 |
| `warnings` | 跳过的符号链接、跳过已存在项、无法创建目录等警告字符串 |

该结构随 `extract_archive` 返回给调用方，例如 `app.rs` 中可据此展示“已处理多少文件、多少字节”。

**章节来源**
- [src/engine/extract.rs:29-33](file://src/engine/extract.rs#L29-L33)
- [src/engine/extract.rs:301-396](file://src/engine/extract.rs#L301-L396)

### 预览载荷 PreviewPayload 与 TextEncoding

`PreviewPayload` 是预览结果的联合体，表示界面可以如何渲染一条非目录条目。相比旧版本，文本分支现在携带 `encoding: Option<TextEncoding>`，方便在编辑完成后以原编码回写：

| 变体 | 关键用途 |
|---|---|
| `Text { content, truncated, bytes, encoding }` | 普通文本预览，携带可能推断出的原始编码 |
| `Markdown { content, truncated, bytes, encoding }` | Markdown 源内容预览，同样携带编码 |
| `Image { path }` | 图片走本地缓存路径预览 |
| `Binary { hex, bytes, truncated }` | 二进制数据以十六进制转储预览 |
| `Archive { format, size }` | 条目本身是嵌套归档 |
| `Unsupported { reason }` | 无法预览，并附带原因 |

`TextEncoding` 是可复制的枚举，描述文本在解码时的原始形态：

| 成员 | 说明 |
|---|---|
| `Utf8` | 无 BOM 的 UTF-8 |
| `Utf8Bom` | 以 `EF BB BF` 开头的 UTF-8 BOM |
| `Utf16Le` | 以小端序 `FF FE` 开头的 UTF-16LE |
| `Utf16Be` | 以大端序 `FE FF` 开头的 UTF-16BE |

对应的 `encode(self, text)` 可以把已经改好的 Rust `String` 重新写出为相应字节序列，其中 `Utf8Bom` 会追加 BOM，两种 UTF-16 都会生成对应字节序的 BOM。`Preserve_line_endings` 则检查原始字节中是否只含 CRLF，并把编辑器输出的 `\n` 换行重新转换为 `\r\n`，避免平台差异破坏既有文档的行尾风格。

**章节来源**
- [src/engine/preview.rs:1-31](file://src/engine/preview.rs#L1-L31)
- [src/engine/preview.rs:31-58](file://src/engine/preview.rs#L31-L58)

### ZIP 条目原地替换 replace_zip_entry

`replace_zip_entry` 允许在不重建整个归档的语义层面影响外部可见位置的前提下，用新数据覆盖 ZIP 中的指定条目，适用于“在文件盒中编辑文本后原地保存”。

前置校验包括：

- 仅支持 `ArchiveFormat::Zip`。
- 不允许已加密或分卷归档（`encrypted || is_split`），立即返回“不支持原位编辑”。
- 目标物理文件必须可写，只读文件报错。
- ZIP 不能包含重名条目。
- 文件表偏移必须是 `0`，不接受带前导数据的归档。
- 被替换的条目必须与 `entry.path` 完全一致，且不得是目录或符号链接，且解压后大小必须等于 `expected` 的长度。
- 实际读取第一条目完整数据并与 `expected` 做逐字节比较，防止归档在此过程发生增量变更。

内部使用 `tempfile` 在同级目录生成 `.zipbox-editing-*` 后缀的临时归档，按原始条目的方法（压缩或 `Stored`）重写该条目，其余条目通过 `raw_copy_file` 直接透传。完成后重新通过 `super::read::open_archive` 确认条目索引唯一，然后执行原子性的 `temp.persist(dest)` 替换。最后再次校验目标文件大小、修改时间与原始值一致，防止并发写入导致误替换。若中途出现任何异常，都不会卸载原始文件。

**章节来源**
- [src/engine/edit.rs:335-449](file://src/engine/edit.rs#L335-L449)

### QUICK_LOOK_TEXT_LIMIT 常量

`QUICK_LOOK_TEXT_LIMIT = 768 * 1024` 是当前快速查看文本的最大字节上限。`preview_entry` 会把用户传入的 `max_text` 与其取较大值，并且下限为 `1024`，因此即使调用方传入 `0`，也至少采样 1 KiB，以保证 `has_binary_content` 与编码探测可用。

UI 在点击“快速查看”时可优先使用该常量，而不是硬编码字面量。

**章节来源**
- [src/engine/preview.rs:6-8](file://src/engine/preview.rs#L6-L8)
- [src/engine/preview.rs:289-291](file://src/engine/preview.rs#L289-L291)

### Escape 快捷预览与 QuickLook、ArchiveDialog 的联动

`main.rs` 把 `escape` 按键绑定到 `EscapeAction`，并使用 `Some("QuickLook")` 作为上下文标签，使其在 QuickLook 模式下生效。`ui.rs` 同时在 `QuickLook` 上下文中注册了 `leave_quick_look(true, window, cx)`，也在归档对话框相关流程中注册了 `close_top_overlay(window, cx)`，从而让同一个 Escape 键既可以退出全屏 QuickLook，也可以关闭弹窗。

这一改动意味着页面不再需要针对“悬浮预览”维护额外的 `Escape` 行为：悬浮卡片是否消失完全由 `visible` 和 `quicklook.is_some()` 组合控制，而 `Escape` 的职责退回到顶层对话框与 QuickLook 的全屏切换。

**章节来源**
- [src/main.rs:245-266](file://src/main.rs#L245-L266)
- [src/ui.rs:150-165](file://src/ui.rs#L150-L165)
- [src/ui.rs:2000-2083](file://src/ui.rs#L2000-L2083)

## 体系结构概览

```mermaid
graph LR
    AppUI["app.rs 界面层"] --> CallExtract["调用 extract_archive 或 extract_entry_to"]
    AppUI --> CallPreview["调用 preview_entry"]
    AppUI --> Replace["调用 replace_zip_entry（ZIP 原地保存）"]
    AppUI --> HoverPreview["HoverPreview.visible<br/>generation 判活"]
    HoverPreview --> PreviewOverlay["ui.rs 悬浮预览卡片"]
    CallExtract --> Tracker["Tracker + ProgressUpdate"]
    CallExtract --> Disk["写入目标目录"]
    CallPreview --> Decision["扩展名与二进制探测"]
    Decision --> TextBranch["Text 或 Markdown"]
    Decision --> ImageBranch["Image 缓存路径"]
    Decision --> BinaryBranch["Hex 转储"]
    Decision --> ArchiveBranch["Nested Archive"]
    Replace --> Temp["同级临时 ZIP"]
    Temp --> ReplaceFS["原子 persist 替换原文件"]
```

**图示来源**
- [src/engine/extract.rs:301-396](file://src/engine/extract.rs#L301-L396)
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)
- [src/engine/edit.rs:335-449](file://src/engine/edit.rs#L335-L449)
- [src/app.rs:1353-1488](file://src/app.rs#L1353-L1488)
- [src/ui.rs:80-96](file://src/ui.rs#L80-L96)

**章节来源**
- [src/engine/extract.rs:301-396](file://src/engine/extract.rs#L301-L396)
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)

## 详细组件分析

### extract.rs 中的安全与目标路径处理

`safe_relative` 会替换反斜杠、过滤空段和“`.`”，拒绝“`..`”以及路径段中包含空字符的情况。Windows 还会额外拒绝包含冒号或末尾有空格的路径段。这能有效阻止典型的 `../etc/passwd` 类路径穿越。

`has_symlink_ancestor` 会在目标路径上向根方向检查是否存在符号链接祖先，如果存在则阻止写出，避免把归档内容间接写入受保护位置。

`apply_metadata` 与 `apply_dir_metadata` 在非 Unix 平台仍设置文件修改时间，在 Unix 平台会把归档中的 `mode` 低九位还原为文件权限。

```mermaid
flowchart TD
    Input["归档条目相对路径"] --> Sanitize["safe_relative 清理与安全检查"]
    Sanitize --> Resolve["拼接目标根路径"]
    Resolve --> DirCheck{"是否目录？"}
    DirCheck -->|是| Mkdir["创建目录并应用目录元信息"]
    DirCheck -->|否| Exists{"目标已存在？"}
    Exists -->|否| WriteOut["创建父目录并写出"]
    Exists -->|是| Strategy{"覆盖策略"}
    Strategy -->|Overwrite| WriteOut
    Strategy -->|Skip| Warn["记录警告并跳过"]
    Strategy -->|Rename| Unique["生成唯一候选路径"]
    WriteOut --> Meta["设置修改时间与 Unix 权限"]
    Mkdir --> Done(["完成"])
    Warn --> Done
    Unique --> Done
```

**图示来源**
- [src/engine/extract.rs:152-218](file://src/engine/extract.rs#L152-L218)
- [src/engine/extract.rs:220-232](file://src/engine/extract.rs#L220-L232)

**章节来源**
- [src/engine/extract.rs:152-218](file://src/engine/extract.rs#L152-L218)
- [src/engine/extract.rs:220-232](file://src/engine/extract.rs#L220-L232)

### extract_archive 的完整调用序列

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Api as "extract_archive"
    participant Selector as "Selection"
    participant Tracker as "Tracker"
    participant Extractor as "具体格式解压器"
    participant FS as "文件系统"

    Caller->>Api: "归档、目标目录、可选选择、覆盖策略、密码、进度、取消"
    Api->>FS: "创建目标根目录"
    Api->>Selector: "构造选择规则"
    Api->>Tracker: "计算总大小、文件总数"
    Api->>Extractor: "按 ArchiveFormat 路由解压"
    loop 每个选中条目
        Extractor->>Tracker: "start_file / add / finish_file"
        Tracker-->>Caller: "定期触发 ProgressUpdate"
        Extractor->>FS: "写出文件或目录"
    end
    Tracker-->>Api: "强制最后一次更新"
    Api-->>Caller: "ExtractReport"
```

**图示来源**
- [src/engine/extract.rs:285-396](file://src/engine/extract.rs#L285-L396)
- [src/engine/extract.rs:64-150](file://src/engine/extract.rs#L64-L150)

**章节来源**
- [src/engine/extract.rs:285-396](file://src/engine/extract.rs#L285-L396)

### preview.rs 的预览决策逻辑

`preview_entry` 的执行顺序大致如下：

1. 若条目是目录，返回 `Unsupported { reason: "文件夹无法预览" }`。
2. 若条目路径本身就是归档，返回 `Archive { format, size }`。
3. 若扩展名是已知图片格式且文件大小不超过 256 MiB，把条目复制到预览缓存，返回 `Image { path }`。
4. 否则读取最多 `max_text` 字节，并用 `has_binary_content` 探测是否为二进制。
5. 若不是二进制并能解码出文本，再区分 Markdown 与通用文本。
6. 文本分支携带 `encoding`；当内容被截断或含有 `\0` 时置为 `None`，避免回写到错误的编码。
7. 若扩展名为文本格式但内容为空，返回空的 `Text`。
8. 否则返回 `Binary` 十六进制摘要，最大截取固定行数。

```mermaid
flowchart TD
    Entry["档案条目"] --> IsDir{"是否目录？"}
    IsDir -->|是| UnsupportedDir["返回 Unsupported"]
    IsDir -->|否| IsArchive{"是否嵌套归档？"}
    IsArchive -->|是| ShowArchive["返回 Archive"]
    IsArchive -->|否| CheckImage{"是否为已知图片扩展名？"}
    CheckImage -->|是| LimitImage{"是否超过 256 MB？"}
    LimitImage -->|是| UnsupportedSize["返回 Unsupported"]
    LimitImage -->|否| WriteCache["写入预览缓存图片"]
    WriteCache --> ReturnImage["返回 Image"]
    CheckImage -->|否| ReadBytes["读取最多 max_text 字节"]
    ReadBytes --> IsBinary{"是否为二进制？"}
    IsBinary -->|否| DecodeText["尝试 UTF-8、UTF-16、编码检测"]
    DecodeText --> IsMarkdown{"是否为 Markdown 扩展名？"}
    IsMarkdown -->|是| ReturnMarkdown["返回 Markdown 携带 encoding"]
    IsMarkdown -->|否| ReturnText["返回 Text 携带 encoding"]
    IsBinary -->|是| HexDump["生成十六进制摘要"]
    HexDump --> ReturnBinary["返回 Binary"]
```

**图示来源**
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)

**章节来源**
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)

### 与 app.rs 中悬浮预览的联动

悬浮预览从悬停开始，到卡片渲染结束，共经历以下几个关键点：

1. `on_row_hover` 收到栅格行悬停事件，若处于已展开行且不在菜单/模态框中，才继续处理。
2. 若当前行与已有 `hover.path` 相同，只更新 `pos` 而不重启任务。
3. 否则递增 `generation`，创建 `HoverPreview { visible: false, generation, ... }`。
4. 调用 `cx.spawn_in(window, ...)` 启动异步任务，这样任务生命周期绑在 `Window` 上，窗口销毁时可随之清理。
5. 先用 `timer(320ms)` 抑制过快滚动带来的抖动。
6. 取得窗口更新上下文后，用 `filter(|hover| hover.path == hover_path && hover.generation == generation)` 过滤过期请求。
7. 如果 `!window.is_window_hovered()`，直接 `this.hover = None`，不再置 `visible`。
8. 命中时把鼠标位置刷新到最新坐标、`visible = true`，并请求界面重绘。
9. 真正调用 `engine::preview_entry(&archive, &entry, &cache_dir, password.as_deref(), 48 * 1024)` 时使用固定的 48 KiB 限制，避免单次预览占用过多内存。
10. 无论成功还是失败，都只写 `loading = false` 和 `payload` / `password_needed`，不做显式的 `hover = None` 分支。
11. UI 侧 `render_archive_workspace` 只在 `hover.visible && quicklook.is_none() && modal.is_none() && menu.is_none()` 时为 `view.child(render_hover_preview(...))` 附加悬浮卡片。

由于 QuickLook 会设置 `self.quicklook = Some(...)` 并清空 `self.hover = None; self.hover_task = None;`，全屏预览和悬浮预览不会同时出现。

```mermaid
sequenceDiagram
    participant User as "鼠标移入归档行"
    participant App as "app.rs on_row_hover"
    participant Window as "Window"
    participant Engine as "engine::preview_entry"
    participant UI as "ui.rs render_archive_workspace"

    User->>App: "on_row_hover(hovered=true, path)"
    App->>App: "creation of HoverPreview, generation++"
    App->>Window: "spawn_in(task)"
    Window->>Window: "timer(320ms)"
    Window->>App: "update window.is_window_hovered()"
    App->>App: "visible = true if path+generation still matches"
    App->>Engine: "preview_entry(limit=48KiB)"
    Engine-->>App: "Text/Markdown/Image/Binary/Archive/Unsupported"
    App->>App: "set payload / password_needed / loading=false"
    UI->>UI: "visible ? child(render_hover_preview) : skip"
```

**图示来源**
- [src/app.rs:1353-1488](file://src/app.rs#L1353-L1488)
- [src/ui.rs:80-96](file://src/ui.rs#L80-L96)
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)

### 与 app.rs 中 Enter 与 Space 快捷预览的联动

`app.rs` 定义了 `TogglePreview` 动作，并在 `TabState` 中使用 `preview_path` 保存当前预览条目路径。调用处会从当前标签页获取当前归档、密码和选中条目，然后交由引擎执行预览。界面侧通常会将 `PreviewPayload` 分别渲染为代码或 Markdown 编辑器视图、图片控件、十六进制视图或嵌套归档提示。

此外，`app.rs` 中还展示了 `OverwriteMode::Overwrite` 的典型用法：当把归档内容加到“文件盒”时，使用覆盖策略把临时目录中的已解压项注册为新的 shelf 条目，并根据密码错误分派解锁对话框。

Space 与 Enter 均通过 `QuickLookAction` 进入全屏快速查看；而 `Escape` 在 `QuickLook` 上下文下对应 `leave_quick_look(true, window, cx)`，在归档对话框上下文中对应 `close_top_overlay(window, cx)`。

```mermaid
sequenceDiagram
    participant User as "用户按键 Enter 或 Space"
    participant App as "app.rs 界面状态"
    participant Engine as "engine::preview_entry"
    participant Extract as "extract_entry_to"
    participant Disk as "预览缓存目录"

    User->>App: "触发 TogglePreview"
    App->>App: "读取 TabState.preview_path"
    App->>Engine: "preview_entry(归档, 条目, 缓存目录, 密码, 限制)"
    alt 需要图片
        Engine->>Extract: "extract_entry_to(条目, 缓存路径)"
        Extract->>Disk: "写入临时图片文件"
        Disk-->>Engine: "缓存路径"
        Engine-->>App: "PreviewPayload::Image"
    else 文本类
        Engine->>Engine: "read_entry_bytes 并按扩展名判断"
        Engine-->>App: "Text 或 Markdown 携带 encoding"
    else 二进制
        Engine-->>App: "Binary 十六进制摘要"
    end
```

**图示来源**
- [src/app.rs:30-52](file://src/app.rs#L30-L52)
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)
- [src/engine/extract.rs:804-1050](file://src/engine/extract.rs#L804-L1050)

**章节来源**
- [src/app.rs:30-52](file://src/app.rs#L30-L52)
- [src/app.rs:1990-2020](file://src/app.rs#L1990-L2020)
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)

### replace_zip_entry 的原地保存语义

`replace_zip_entry` 与 `extract_entry_to` 不同：它不是另存为一个新归档，而是在同一文件路径上“先写临时文件、再原子替换”，从而保持外部可见文件不变。这种语义非常适合 ZIP 类型的文件盒条目——用户对预览文本做了编辑后，可直接把新数据写回原 ZIP。

需要注意的前置条件与安全约束：

- 非 ZIP、加密 ZIP 或分卷 ZIP 一律拒绝。
- 被替换的目录、符号链接都拒绝。
- 归档内必须不存在重复条目名。
- 不支持带前导数据的 ZIP。
- 会读取并核对 `expected` 长度与实际内容，防止归档在此期间被修改。
- 写入新条目的压缩算法取决于原始条目的方法；已压缩的条目会被强制转成 `Stored`，保证确定性。
- 保存成功后会重新打开归档，确认条目索引与数量仍然唯一。
- 最后比较目标文件的长度与修改时间，确保没有被其他进程并发改写。
- 若保存过程中任何阶段失败，原始文件不会被删除或卸载，只是临时文件被操作系统回收。

**章节来源**
- [src/engine/edit.rs:335-449](file://src/engine/edit.rs#L335-L449)

## 依赖关系分析

```mermaid
classDiagram
    class ArchiveEntry {
        +usize index
        +String path
        +bool is_dir
        +u64 size
        +Option~u64~ compressed_size
        +Option~i64~ modified
        +Option~u32~ crc
        +bool encrypted
        +bool is_symlink
        +Option~u32~ mode
        +name()
        +extension()
        +is_archive()
    }

    class PreviewPayload {
        <<enum>>
        Text { content, truncated, bytes, encoding }
        Markdown { content, truncated, bytes, encoding }
        Image { path }
        Binary { hex, bytes, truncated }
        Archive { format, size }
        Unsupported { reason }
    }

    class TextEncoding {
        <<enum>>
        Utf8
        Utf8Bom
        Utf16Le
        Utf16Be
        encode(text)
    }

    class ExtractReport {
        +usize files
        +usize dirs
        +u64 bytes
        +Vec~String~ warnings
    }

    class OverwriteMode {
        <<enum>>
        Overwrite
        Skip
        Rename
    }

    class EditResult {
        +usize files
        +usize added
        +usize removed
        +usize renamed
        +Vec~String~ warnings
        +PathBuf path
    }

    class ExtractAPI {
        +extract_archive(archive, dest, selected, overwrite, password, progress, cancel)
        +extract_entry_to(archive, entry, dest_file, password)
        +read_entry_bytes(archive, entry, limit, password)
    }

    class PreviewAPI {
        +QUICK_LOOK_TEXT_LIMIT
        +preview_entry(archive, entry, cache_dir, password, max_text)
        +preserve_line_endings(original, edited)
    }

    class EditAPI {
        +replace_zip_entry(archive, entry, expected, replacement, progress, cancel)
    }

    class HoverPreview {
        +String path
        +Point pos
        +Option~PreviewPayload~ payload
        +bool visible
        +bool loading
        +bool password_needed
        +u64 generation
    }

    class Extractor {
        <<interface>>
    }

    PreviewAPI --> ExtractAPI : "使用 extract_entry_to 与 read_entry_bytes"
    EditAPI --> ArchiveEntry : "按 index 定位条目"
    ExtractAPI --> ArchiveEntry : "遍历和筛选"
    PreviewAPI --> ArchiveEntry : "读取扩展名与大小"
    ExtractAPI --> ExtractReport : "产出报告"
    EditAPI --> EditResult : "产出编辑结果"
    PreviewAPI --> TextEncoding : "返回原始编码"
    HoverPreview --> PreviewPayload : "可选缓存"
```

**图示来源**
- [src/engine/types.rs:180-250](file://src/engine/types.rs#L180-L250)
- [src/engine/extract.rs:29-33](file://src/engine/extract.rs#L29-L33)
- [src/engine/preview.rs:10-31](file://src/engine/preview.rs#L10-L31)
- [src/engine/edit.rs:20-35](file://src/engine/edit.rs#L20-L35)
- [src/engine/edit.rs:335-449](file://src/engine/edit.rs#L335-L449)
- [src/app.rs:373-383](file://src/app.rs#L373-L383)

**章节来源**
- [src/engine/types.rs:180-250](file://src/engine/types.rs#L180-L250)
- [src/engine/extract.rs:29-33](file://src/engine/extract.rs#L29-L33)
- [src/engine/preview.rs:10-31](file://src/engine/preview.rs#L10-L31)
- [src/engine/edit.rs:20-35](file://src/engine/edit.rs#L20-L35)

## 性能注意事项

### 大文件解压

`extract_archive` 会根据所选条目的 `size` 累加得到 `total`。因此如果归档中存在超大文件，`target_sizes` 会把解压后的逻辑大小计入进度计算，但这不意味着整个归档会被一次性加载进内存。真正的文件写入通过 `write_stream` 使用 128 KiB 缓冲区循环完成，从而控制瞬时内存。

需要注意：

- `total` 来自条目元信息中的解压后大小，而不是压缩大小；压缩比例很低的归档可能让进度数值看似增长较慢。
- 对于 TAR、Single Stream、ZIP 等格式，实际写入仍是流式推进；但某些归档格式的内部读取实现可能一次性准备条目数据。
- RAR、ISO、XAR、CAB 各自的读取路径都针对单条目访问做了适配，不应假定它们全部采用零拷贝方案。
- `extract_entry_to` 在 ZIP 解密失败时会删除尚未完成的输出文件，避免遗留损坏图片影响后续二次解压。

### 预览内存上限

`preview_entry` 默认最多读取 `max_text` 字节；内部会取 `max_text.max(1024)`，因此最小限制仍为 1024 字节，避免因传入过小值而无法判定编码。对于图片条目，超过 256 MiB 的图像不会继续写入缓存，而是返回 `Unsupported`。RAR 预览也拒绝大于 256 MiB 的条目。

建议：

- 悬浮预览使用引擎默认的 48 KiB 读取限制，不要盲目放大，以避免滚动列表时瞬间产生大量堆分配。
- 用户主动点击“快速查看”时建议使用 `QUICK_LOOK_TEXT_LIMIT`（768 KiB）作为起点，再根据需要提升上限。
- 对已知纯文本小文件可进一步降低限制；对二进制预览可限制十六进制输出的显示行数。
- 若用户连续切换大条目预览，应复用 `cache_dir` 并注意清理旧缓存，防止磁盘持续增长。
- `binary_content` 采样窗口固定为 8192 字节；含控制符的比例超过样本五分之一即视为二进制，但 UTF-16 BOM 会提前短路，避免误判。

### 进度频率

`Tracker` 默认每 40 毫秒发出一条 `ProgressUpdate`，除非调用方强制刷新。这个节流能显著减少跨线程或 GUI 同步回调开销。对于超慢归档，可在长时间无数据时考虑适当降低阈值；对于响应敏感的交互，应依靠 `emit(true)` 保证结束时刻一定收到最后更新。

### 原地替换的空间开销

`replace_zip_entry` 会创建一个同名 `.zipbox-editing-*` 临时文件，因此源 ZIP 附近必须有足够剩余空间容纳一份完整的归档副本。虽然多数条目通过 `raw_copy_file` 直接透传，但仍需要临时文件的完整副本。调用前应评估磁盘剩余量，尤其是体积接近分区容量的大 ZIP。

[无具体文件引用]

### 悬浮预览的生成期与窗口悬停判定

把预览任务交给 `spawn_in(window)` 后，窗口销毁会连带放弃任务，不需要手动 `Task` 消隐。但真正进入预览阶段的代价较高，所以代码在计时等待之后增加了两道守卫：

1. `filter(|hover| hover.path == hover_path && hover.generation == generation)`：只有当前行和最近一次生成的预览任务才会改写状态。用户在 320 毫秒内连续悬停多行只会保留最后一项。
2. `window.is_window_hovered()`：只要此时窗口焦点/悬停已被解除，就整体清空 `hover`，而不是只置 `visible = false`。因为 UI 侧的 `hover.visible` 判断还受到 `quicklook`、`modal`、`menu` 的联合约束，提前 `None` 能让这套表达式尽快短路。

由于失败分支不再设 `hover = None`，不可见的旧任务可能在窗口再次进入悬停时重新被激活，但 `generation` 会把它正确排开。

[基于 `src/app.rs:1353-1488` 的实现分析]

## 故障排查指南

常见问题及对应处理逻辑：

| 现象 | 可能原因 | 处理位置 |
|---|---|---|
| 提示需要密码 | ZIP/7Z/RAR 条目加密但未传密码 | `extract_archive` 前置检查、各格式解压分支 |
| 密码错误 | ZIP CRC 失败、7Z 坏密码、RAR 解密失败 | `map_zip_error`、`map_7z_error`、`map_rar_error` |
| 已存在文件被跳过 | 选择了 `OverwriteMode::Skip` | `finish_destination` 中的跳过分支 |
| 重复文件自动改名 | 使用了 `OverwriteMode::Rename` | `unique_path` |
| 路径穿越拦截 | 路径包含 `..`、空字符或被判定不安全 | `safe_relative` |
| 符号链接写出被阻断 | 目标路径祖先中存在符号链接 | `has_symlink_ancestor` |
| 找不到指定条目 | `entry.path` 与归档内标准化路径不一致 | `extract_entry_to`、`read_entry_bytes` |
| 文件夹被请求写成文件 | ISO、XAR 类型明确拒绝 | `extract_entry_to` |
| 超大图片无法预览 | 图像体积超过 256 MB | `preview_entry` |
| RAR 预览过大 | 超过 256 MB 直接拒绝 | `read_entry_bytes` 的 RAR 分支 |
| 原地保存失败并提示原文件已变更 | `expected` 长度或内容不符，或归档在此过程中被修改 | `replace_zip_entry` 的两段校验 |
| 原地保存报“不支持原位编辑” | 非 ZIP、已加密、分卷、含重复条目名、含前导数据 | `replace_zip_entry` 前置检查 |
| 解压中途取消 | 取消信号被读取 | `write_stream`、7Z 等迭代回调 |
| 悬浮预览不显示 | 窗口已失去悬停、`quicklook`/`modal`/`menu` 打开，或 `generation` 不匹配 | `on_row_hover` 的 `is_window_hovered` 守卫与 UI 绘制条件 |
| 悬浮预览一直显示旧内容 | 过期的 `generation` 或 `path` 仍有任务在完成 | `generation` 过滤器会忽略它们，最新一次请求会接管 |
| 按 Escape 没反应 | 当前 KeyContext 不是 `QuickLook`，也未打开归档对话框 | `main.rs` 的 KeyBinding 上下文标签与 `ui.rs` 的 EscapeAction 分发 |
| QuickLook 与悬浮预览同时出现 | `quicklook.is_none()` 检查失效 | 进入 `load_quick_look` 时统一清空 `self.hover` |

`App` 层会把 `PasswordRequired` 与 `WrongPassword` 转换为密码弹窗或提示信息，其它错误则转为 toast 通知。`replace_zip_entry` 返回的 `EditResult` 包含最终的 `path`，便于 UI 刷新同一个标签页的归档视图。

**章节来源**
- [src/engine/extract.rs:335-370](file://src/engine/extract.rs#L335-L370)
- [src/engine/extract.rs:804-1050](file://src/engine/extract.rs#L804-L1050)
- [src/engine/extract.rs:993-1190](file://src/engine/extract.rs#L993-L1190)
- [src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)
- [src/engine/edit.rs:335-449](file://src/engine/edit.rs#L335-L449)
- [src/app.rs:1353-1488](file://src/app.rs#L1353-L1488)
- [src/main.rs:245-266](file://src/main.rs#L245-L266)
- [src/ui.rs:80-96](file://src/ui.rs#L80-L96)

## 结论

`extract.rs` 与 `preview.rs` 分别承担归档写盘和内容预览两个紧密协作的职责。前者强调安全性、选择范围、覆盖策略和可观测进度；后者强调扩展名、二进制探测、内存上限以及通过 `TextEncoding` 保留原始编码。`edit.rs` 在此基础上补充了 ZIP 条目的就地替换能力，使“查看后原地保存”无需移动文件路径即可生效。

当前版本的悬浮预览已从“独立任务持有可见状态”演化为 `HoverPreview { visible, generation, ... }` 标记模型：异步任务负责解码归档内容，而在 `spawn_in(window)` 等待结束后，只有 `path` 和 `generation` 匹配且 `window.is_window_hovered()` 的预览才会把 `visible` 置为 `true`。这一变化消除了旧的“预览失败时显式关闭 loading/close”分支，并把状态简化为“是否有效”的二值开关。同时，`Escape` 快捷键通过 `QuickLook` 与归档对话框两类 KeyContext 覆盖更完整，既可以在全屏模式下退出，也可以在弹窗状态下关闭顶层遮罩。

应用在 Enter 与 Space 快捷预览、文件盒加入流程，以及文件盒内的原地保存场景中直接使用这些接口，从而保持一致的行为和安全边界。

## 附录：调用示例

以下说明的是函数级调用方式，而非直接复制仓库源码。具体实现请参考相应文件范围。

### 示例一：解压到目标目录并接收进度

目标：把选定条目解压到 `dest_dir`，使用覆盖策略，每步推送进度。

```rust
use std::sync::atomic::{AtomicBool, Ordering};

let cancel = Arc::new(AtomicBool::new(false));

// 这里应先从工程 API 获取 OpenedArchive，
// 然后把 selected_paths 作为字符串路径传入。
let report = engine::extract_archive(
    &archive,
    &dest_dir,
    Some(&selected_paths),
    engine::OverwriteMode::Overwrite,
    password.as_deref(),
    &mut |update: engine::ProgressUpdate| {
        println!(
            "{done}/{total} 字节  当前: {current}  文件 {done_files}/{total_files}"
        );
    },
    &cancel,
)?;

println!("文件 {}  目录 {}  字节 {}", report.files, report.dirs, report.bytes);
for warning in &report.warnings {
    println!("警告: {warning}");
}
```

相关实现参考：

- 报告结构：[src/engine/extract.rs:29-33](file://src/engine/extract.rs#L29-L33)
- 进度追踪与发布：[src/engine/extract.rs:64-150](file://src/engine/extract.rs#L64-L150)
- 批量解压入口：[src/engine/extract.rs:301-396](file://src/engine/extract.rs#L301-L396)
- `app.rs` 使用 `OverwriteMode::Overwrite` 的场景：[src/app.rs:1990-2020](file://src/app.rs#L1990-L2020)

### 示例二：预览条目内容并限制字节数

目标：对某条目做最大 2 MiB 的文本预览；若是图片则生成缓存路径；若是二进制则获得十六进制摘要。

```rust
use crate::engine::preview::preview_entry;
use std::path::Path;

let cache_dir = Path::new("/tmp/zipbox-preview-cache");
let payload = preview_entry(
    &archive,
    &entry,
    cache_dir,
    password.as_deref(),
    2 * 1024 * 1024,
)?;

match payload {
    engine::PreviewPayload::Text {
        content,
        truncated,
        bytes,
        encoding,
    } => { /* 渲染代码或普通文本 */ }
    engine::PreviewPayload::Markdown {
        content,
        truncated,
        bytes,
        encoding,
    } => { /* 渲染 Markdown 源内容 */ }
    engine::PreviewPayload::Image { path } => { /* 渲染缓存图片路径 */ }
    engine::PreviewPayload::Binary {
        hex,
        bytes,
        truncated,
    } => { /* 渲染十六进制摘要 */ }
    engine::PreviewPayload::Archive { format, size } => {
        // 提示这是嵌套归档
    }
    engine::PreviewPayload::Unsupported { reason } => {
        // 显示 reason
    }
}
```

相关实现参考：

- 预览载荷定义：[src/engine/preview.rs:10-31](file://src/engine/preview.rs#L10-L31)
- 预览主流程：[src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)
- 图片缓存路径计算：[src/engine/preview.rs:201-220](file://src/engine/preview.rs#L201-L220)

### 示例三：使用 enter 与 space 快捷键预览

`app.rs` 中声明了 `TogglePreview` 动作，并将其绑定到界面键盘事件。典型联动方式是：

1. 用户按下 Enter 或 Space。
2. 界面从 `TabState` 取出当前归档、密码与预览条目。
3. 调用 `preview_entry`。
4. 根据 `PreviewPayload` 更新界面视图。
5. 如果是图片，内部会通过 `extract_entry_to` 把条目写入预览缓存目录。

界面动作声明位于：

- 动作列表：[src/app.rs:30-52](file://src/app.rs#L30-L52)

预览结果消费位于：

- `PreviewPayload` 定义：[src/engine/preview.rs:10-31](file://src/engine/preview.rs#L10-L31)
- `preview_entry`：[src/engine/preview.rs:221-310](file://src/engine/preview.rs#L221-L310)

### 示例四：仅提取单个条目到指定文件

适用于导出某张图片、日志或文档：

```rust
engine::extract_entry_to(
    &archive,
    &entry,
    &destination_file,
    password.as_deref(),
)?;
```

相关实现参考：

- 单条目提取：[src/engine/extract.rs:804-1050](file://src/engine/extract.rs#L804-L1050)

### 示例五：只读取少量字节判断文件头或编码

适用于预览、文件类型推断、病毒扫描采样或编码识别：

```rust
let (bytes, truncated) = engine::read_entry_bytes(
    &archive,
    &entry,
    limit,
    password.as_deref(),
)?;

if truncated {
    // 实际内容比 limit 更大，注意后续处理方式
}
```

相关实现参考：

- 限制读取入口：[src/engine/extract.rs:993-1190](file://src/engine/extract.rs#L993-L1190)

### 示例六：悬浮预览中安全地使用可见性标记

适用场景：自己实现类似“鼠标悬停 n 秒后弹出预览卡片”的功能，并确保用户移开鼠标或窗口失焦后不再绘制。

```rust
use std::time::Duration;

let generation = generate_id();   // 每次新请求都应递增
let hover_path = row.clone();

// 用 spawn_in 把任务生命周期绑定到 Window。
let task = cx.spawn_in(window, async move |this, cx| {
    let timer = cx.background_executor().timer(Duration::from_millis(320));
    timer.await;

    // 取得 UI 上下文后再做两件事：
    //   1）确认请求没有被更新的 generation 覆盖；
    //   2）确认窗口仍处于悬停状态。
    let now_visible = cx
        .update(|_, cx| {
            // 用闭包读取并写入 this.hover，只放行 path 与 generation 都相同的项。
            cx.update_global::<AppGlobal>(|app, cx| {
                if let Some(hover) = app.hover.as_mut().filter(|h| {
                    h.path == hover_path && h.generation == generation
                }) {
                    if !cx.window().is_window_hovered() {
                        app.hover = None;
                        return false;
                    }
                    hover.pos = cx.window().mouse_position();
                    hover.visible = true;
                    return true;
                }
                false
            }).unwrap_or(false)
        })
        .is_ok();

    if !now_visible {
        return;   // 过早返回，不发起昂贵的预览 IO。
    }

    // 只有在满足条件时才真正预览。
    let result = cx.background_executor().spawn(async move {
        engine::preview_entry(&archive, &entry, &cache_dir, password, limit)
    }).await;
    // 结果写回 same-generation 的 hover，失败时只改 payload/password_needed。
});
```

要点回顾：

- 不要依赖“预览失败就清空 `hover`”，应当始终依靠 `visible` 字段与 UI 条件组合决定绘制。
- 务必在 `spawn_in` 之后用 `generation` 过滤，否则早期任务的后续 UI 更新会污染较新请求。
- `is_window_hovered()` 放在 UI 更新闭包内调用，才能保证拿到最新的窗口状态，而不是任务排队那一刻的快照。

相关实现参考：

- 可见性判定与代际过滤：[src/app.rs:1390-1488](file://src/app.rs#L1390-L1488)
- 悬浮卡片仅在 `visible && !quicklook && !modal && !menu` 时绘制：[src/ui.rs:80-96](file://src/ui.rs#L80-L96)

### 示例七：在文件盒内原地保存 ZIP 中的文本条目

目标是把经过编辑器修改后的字节替换回原 ZIP 中指定索引的条目，并保持外层文件路径不变：

```rust
let original_data: Vec<u8> = /* 读取当前条目内容作为预期值 */;
let new_data: Vec<u8> = /* 编辑器产出的新内容 */;

let opened = engine::replace_zip_entry(
    &archive,      // 已打开的 ZIP 归档
    &entry,        // 要替换的条目
    &original_data,// 预期内容，用于原子性校验
    &new_data,     // 待写入内容
    &mut |update: engine::ProgressUpdate| {
        // 可选：上报重组进度
    },
    &cancel,
)?;

// returned `opened` 可用来刷新当前标签页
assert_eq!(opened.entries.iter().find(|e| e.index == entry.index), Some(&entry));
```

要点回顾：

- 参数 `expected` 必须与 ZIP 内该条目的原始内容逐字节相等，否则会返回“原文件已变更”错误。
- 调用前确保 ZIP 未加密、非分卷、无重名条目且文件表偏移为 `0`。
- 返回的 `OpenedArchive` 仍使用原物理路径与显示路径，因此 UI 可直接重用。
- 中间使用同级临时 ZIP，失败时原文件保持不变。

相关实现参考：

- `replace_zip_entry` 定义：[src/engine/edit.rs:335-449](file://src/engine/edit.rs#L335-L449)

### 示例八：预览后以原编码回写文本

由于 `PreviewPayload::Text` 和 `Markdown` 携带 `encoding: Option<TextEncoding>`，可先把编辑结果编码成字节，再通过 `preview_line_endings` 与 `TextEncoding::encode` 写出，使最终文档既保持原有行尾风格又使用正确的 BOM 与字节序：

```rust
let mut edited = editor.render();
edited = preserve_line_endings(&original_bytes, &edited);

let encoded = match payload.encoding {
    Some(enc) => enc.encode(&edited),
    None => edited.into_bytes(),
};
```

相关实现参考：

- `TextEncoding` 及其编码器：[src/engine/preview.rs:10-31](file://src/engine/preview.rs#L10-L31)
- `TextEncoding::encode`：[src/engine/preview.rs:20-45](file://src/engine/preview.rs#L20-L45)
- `preserve_line_endings`：[src/engine/preview.rs:47-68](file://src/engine/preview.rs#L47-L68)