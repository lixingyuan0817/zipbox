# 引擎层 API 参考

<cite>
**本文档引用的文件**   
- [mod.rs](file://src/engine/mod.rs)
- [types.rs](file://src/engine/types.rs)
- [create.rs](file://src/engine/create.rs)
- [extract.rs](file://src/engine/extract.rs)
- [read.rs](file://src/engine/read.rs)
- [preview.rs](file://src/engine/preview.rs)
- [edit.rs](file://src/engine/edit.rs)
- [app.rs](file://src/app.rs)
- [ui.rs](file://src/ui.rs)
- [README.md](file://README.md)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构与职责划分](#项目结构与职责划分)
3. [对外导出总览](#对外导出总览)
4. [核心数据类型](#核心数据类型)
5. [创建归档 API：`create_archive`](#创建归档-apicreate_archive)
6. [解压归档 API：`extract_archive` 与 `extract_entry_to`](#解压归档-apiextract_archive-与-extract_entry_to)
7. [打开归档 API：`open_archive`](#打开归档-apiopen_archive)
8. [预览条目 API：`preview_entry`、`QUICK_LOOK_TEXT_LIMIT` 与编码工具](#预览条目-apipreview_entryquick_look_text_limit-与编码工具)
9. [编辑归档 API：`save_zip_edits` 与 `replace_zip_entry`](#编辑归档-apisave_zip_edits-与-replace_zip_entry)
10. [错误传播模型](#错误传播模型)
11. [进度回调与取消流程](#进度回调与取消流程)
12. [应用层消费方式](#应用层消费方式)
13. [新增归档格式的扩展关系](#新增归档格式的扩展关系)
14. [性能与健壮性要点](#性能与健壮性要点)
15. [故障排查指南](#故障排查指南)
16. [总结](#总结)

## 简介

ZipBox 的 `engine` 模块是面向外部使用者的稳定压缩能力层。它把 ZIP、7Z、RAR、TAR 及相关流的读取、解压、打包、预览和增量写回封装成一组命名清晰的 Rust 函数，并把类型、格式识别、路径安全处理和错误统一收敛到内部模块中。对外层来说，使用者应只依赖 `mod.rs` 通过 `pub use` 重新暴露的接口；其他子模块属于实现细节。

当前引擎能够以统一的 `OpenedArchive` 表示“已打开、已枚举条目的归档”，并以 `EngineResult` 作为所有可失败操作的返回语义。用户界面与应用层通过 `app.rs` 和 `ui.rs` 调用这些函数，形成从交互事件到归档写入的数据流。除批量解压外，引擎还暴露按条目单文件读取的原子操作，以及文本内容的字节级预览限制与编码保留能力，从而构成 Quick Look 内联保存的基础设施。

## 项目结构与职责划分

| 模块 | 职责 |
| --- | --- |
| `mod.rs` | 聚合导出五个核心能力及其公共类型与常量 |
| `types.rs` | 归档格式、条目、打开结果、错误、进度、路径工具 |
| `read.rs` | 分卷预处理、格式识别、逐格式枚举、条目元数据构造 |
| `extract.rs` | 解压策略、覆盖策略、目标路径安全检查、单流解压、按条目读取 |
| `create.rs` | 扫描源文件、构建计划、多格式写入、压缩级别映射 |
| `preview.rs` | 文本/图片/二进制/归档分类、字节限制预览、行尾保留与编码 |
| `edit.rs` | ZIP 增删改重命名计划、原地写回临时结果、单条目替换 |

```mermaid
graph TB
    mod_node["引擎聚合层<br/>engine::mod"] --> types_node["共享类型<br/>types.rs"]
    mod_node --> create_node["创建归档<br/>create.rs"]
    mod_node --> extract_node["解压与按条目读取<br/>extract.rs"]
    mod_node --> read_node["打开归档<br/>read.rs"]
    mod_node --> preview_node["预览与编码工具<br/>preview.rs"]
    mod_node --> edit_node["编辑归档<br/>edit.rs"]
    read_node --> types_node
    extract_node --> types_node
    create_node --> types_node
    preview_node --> types_node
    edit_node --> types_node
    app_node["业务状态与动作<br/>app.rs"] --> mod_node
    ui_node["视图与交互<br/>ui.rs"] --> app_node
    ui_node --> mod_node
```

**图表数据来源**
- [mod.rs:1-26](file://src/engine/mod.rs#L1-L26)
- [types.rs:1-311](file://src/engine/types.rs#L1-L311)
- [read.rs:1-200](file://src/engine/read.rs#L1-L200)
- [extract.rs:1-200](file://src/engine/extract.rs#L1-L200)
- [create.rs:1-200](file://src/engine/create.rs#L1-L200)
- [preview.rs:1-200](file://src/engine/preview.rs#L1-L200)
- [edit.rs:1-200](file://src/engine/edit.rs#L1-L200)

**本节数据来源**
- [mod.rs:1-26](file://src/engine/mod.rs#L1-L26)
- [README.md:40-78](file://README.md#L40-L78)

## 对外导出总览

引擎将全部对外能力集中在 `mod.rs` 中，包括以下入口及类型：

### 公开函数

| 公开函数 | 主要输入 | 主要输出 | 使用场景 |
| --- | --- | --- | --- |
| `create_archive` | 源路径集合、目标路径、压缩格式、压缩级别等 | `CreateResult` 或 `EngineError` | 新建压缩包 |
| `extract_archive` | 目标归档路径、解压位置、覆盖策略、进度回调、选择集、密码、取消标记 | `ExtractReport` 或 `EngineError` | 批量解压 |
| `extract_entry_to` | 已打开归档、目标条目、输出路径、可选密码 | `EngineResult<()>` | 提取单个文件到指定位置 |
| `read_entry_bytes` | 已打开归档、目标条目、读取上限、可选密码 | `(Vec<u8>, bool)` 或 `EngineError` | 按字节范围读取，供预览与内联保存 |
| `open_archive` | 归档路径、可选密码、可选进度回调 | `OpenedArchive` 或 `EngineError` | 列出条目、准备浏览 |
| `prepare_source` | 归档路径 | 经分卷合并处理后的物理路径 | 打开前预处理分卷 |
| `preview_entry` | 已打开归档、目标条目、字节上限 | `PreviewPayload` 或 `EngineError` | 列表右侧预览内容 |
| `save_zip_edits` | 已打开归档、变更计划、输出路径、进度回调、取消标记 | `EditResult` 或 `EngineError` | ZIP 增删改重命名并写回 |
| `replace_zip_entry` | 已打开归档、目标条目路径、原始字节切片、期望编码、编码选项、输出路径、取消标记 | `EditResult` 或 `EngineError` | 以不同编码在 ZIP 内替换单个文本条目 |

### 公开常量

| 符号 | 含义 |
| --- | --- |
| `QUICK_LOOK_TEXT_LIMIT` | 预览文本时默认读取的最大字节数，固定为 768 KiB |

### 公开类型

`CompressionLevel`、`CreateFormat`、`OverwriteMode`、`ProgressCallback`、`ProgressUpdate`、`ArchiveEntry`、`OpenedArchive`、`EngineError`、`EngineResult`、`PreparedSource`、`EditResult`、`ZipEdits`、`CreateOptions`、`CreateResult`、`ExtractReport`、`PreviewPayload`，以及 `ArchiveFormat`、`normalize_entry_path`、`system_time_to_unix`。

其中 `TextEncoding`、`preserve_line_endings` 由 `preview.rs` 导出，用于描述被探测到的文本编码并在写回时恢复其换行约定。

**本节数据来源**
- [mod.rs:1-26](file://src/engine/mod.rs#L1-L26)

## 核心数据类型

### ArchiveEntry

`ArchiveEntry` 描述一个被枚举出的归档成员。它既包含逻辑路径，也保留底层存储所需的索引和其他可展示元数据。

| 字段 | 含义 | 重要行为 |
| --- | --- | --- |
| `index` | 原始条目序号 | 供 ZIP 等随机访问归档直接定位条目 |
| `path` | 规范化后的正斜杠路径 | 经过路径安全检查，不允许回溯段 |
| `is_dir` | 是否为目录 | 影响列表分组、父路径计算与解压目录处理 |
| `size` | 解压后大小 | 用于总容量、排序和预览预估 |
| `compressed_size` | 压缩后大小 | 可选，某些归档可能没有该信息 |
| `modified` | Unix 时间戳 | 可选，来源可能是 ZIP 时间、RAR 时间或其他格式时间 |
| `crc` | 校验码 | 可选 |
| `encrypted` | 是否加密 | 决定是否要求提供密码 |
| `is_symlink` | 是否为符号链接 | 影响编辑扫描、解压和目标解析 |
| `mode` | Unix 模式位 | 非 Unix 平台通常为空 |

`ArchiveEntry` 提供了几个方便方法：

| 方法 | 行为 |
| --- | --- |
| `name()` | 取最后一段文件名 |
| `parent()` | 提取 `/` 之前的目录路径 |
| `extension()` | 非目录时返回扩展名 |

规范化与路径安全由 `normalize_entry_path` 负责，它将反斜杠转换为正斜杠、丢弃空段和 `.` 段、拒绝 `..` 段，并清理尾部零字节。这使得上层可以依靠 `path` 进行查找，无需自行做安全检查。

### OpenedArchive

`OpenedArchive` 是一个已打开且已枚举完整条目的归档句柄，被 `app.rs` 中的标签页以引用计数方式持有。

| 字段 | 含义 |
| --- | --- |
| `format` | 归档格式 |
| `physical_path` | 实际可读的路径 |
| `display_path` | 用户最初选择的路径 |
| `display_name` | 显示名称 |
| `entries` | 枚举得到的条目列表 |
| `encrypted` | 是否存在加密条目 |
| `encrypted_headers` | 是否加密了头部信息 |
| `is_split` | 是否由多个分卷拼接得到 |
| `physical_size` | 物理文件大小 |
| `total_size` | 非目录条目的解压总大小 |
| `warnings` | 枚举过程中的非致命警告 |
| `temp` | 分卷合并产生的临时目录所有权 |

`file_count()`、`dir_count()` 基于条目列表统计数量，`entry_by_path()` 提供精确查找。因为 `opened_archive.entries` 已经是线性向量，按路径查找在最坏情况下是 O(n)。

### CompressionLevel

`CompressionLevel` 是跨压缩算法的统一抽象，不同算法会将其映射为各自的数值等级。

| 变体 | 语义 | 典型映射 |
| --- | --- | --- |
| `Store` | 仅存储，不压缩 | Deflate/0、Zstandard/0、LZMA2/0、gzip/0 |
| `Fast` | 更快速 | Deflate/1、Zstandard/1、LZMA2/1、gzip/1 |
| `Normal` | 默认标准压缩 | Deflate/6、Zstandard/3、LZMA2/5、gzip/6 |
| `Ultra` | 更大压缩比 | Deflate/9、Zstandard/19、LZMA2/9、gzip/9 |

其 `label()` 方法向用户界面提供中文描述。

### CreateFormat

`CreateFormat` 代表当前支持的三种写入格式。

| 变体 | 显示标签 | 典型扩展名 |
| --- | --- | --- |
| `Zip` | ZIP | zip |
| `SevenZ` | 7Z | 7z |
| `TarGz` | TAR.GZ | tar.gz |

该枚举还提供了 `extension()`、`supports_password()` 与 `supports_split()`，决定 UI 中是否允许设置密码和分卷。

### OverwriteMode

`OverwriteMode` 定义已有目标时的冲突处理策略。它贯穿 `extract_archive` 的整个批处理流程：

| 变体 | 行为 |
| --- | --- |
| `Overwrite` | 直接覆盖目标 |
| `Skip` | 若目标存在则跳过并记录警告 |
| `Rename` | 生成形如“原名称 (n)”的新路径 |

`unique_path` 最多尝试固定轮次生成候选名，超过阈值后退回“`-copy`”形式，避免死循环。

### PreviewPayload 与 TextEncoding

`PreviewPayload` 区分多种预览负载：

| 变体 | 内容 |
| --- | --- |
| `Text { content, truncated, bytes, encoding }` | 解码后的文本、是否被截断、原始字节数、被探测到的编码 |
| `Markdown { content, truncated, bytes, encoding }` | Markdown 类型文本，便于渲染 |
| `Image { path }` | 预览图片的目标路径 |
| `Binary { hex, bytes, truncated }` | 十六进制转储、字节数、是否截断 |
| `Archive { format, size }` | 嵌套归档格式和大小，可二次打开 |
| `Unsupported { reason }` | 无法预览及原因 |

`TextEncoding` 是被 `decode_text` 探测后回填的编码信息，用于保证写回产物保持原有字节顺序：

| 变体 | 含义 |
| --- | --- |
| `Utf8` | 普通 UTF-8，无 BOM |
| `Utf8Bom` | UTF-8，带 `\xef\xbb\xbf` 开头 |
| `Utf16Le` | UTF-16LE，带 `\xff\xfe` 头 |
| `Utf16Be` | UTF-16BE，带 `\xfe\xff` 头 |

其 `encode(text)` 会把字符串编码为对应字节序列，包含正确的 BOM。配合 `QUICK_LOOK_TEXT_LIMIT`（768 KiB）和 `preview_entry(limit)` 的限制，可在不加载整个大文本的情况下完成编码判定和内联保存。

### ProgressCallback 与 ProgressUpdate

进度回调类型是可变闭包引用，接收一次进度更新。它不强制异步，因此 UI 可以在渲染帧中刷新进度；但长期任务也应避免在回调中做昂贵操作。

`ProgressUpdate` 包含已完成字节数、总字节数、当前处理项、已完成文件数和总文件数。`fraction()` 会把 `done / total` 限制在 `[0.0, 1.0]`，便于直接驱动进度条。

### EngineError 与 EngineResult

`EngineError` 把业务语义与 I/O 错误统一起来：

| 变体 | 触发条件 |
| --- | --- |
| `PasswordRequired` | 需要密码但没有提供 |
| `WrongPassword` | 解密失败或密码不正确 |
| `Cancelled` | 被取消标记中断 |
| `UnsupportedFormat` | 无法识别归档格式 |
| `Message` | 通用提示信息 |
| `Io` | 底层 I/O 错误 |

`EngineResult<T>` 是其 `Result` 别名。上层通常使用 `?` 运算符继续传播，而不是立即包装成字符串。

**本节数据来源**
- [types.rs:1-311](file://src/engine/types.rs#L1-L311)
- [preview.rs:1-70](file://src/engine/preview.rs#L1-L70)

## 创建归档 API：`create_archive`

### 参数结构

`CreateOptions` 是创建归档的唯一配置对象：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `sources` | 路径集合 | 要加入归档的文件或目录 |
| `dest` | 目标路径 | 输出归档路径 |
| `format` | `CreateFormat` | ZIP、7Z 或 TAR.GZ |
| `level` | `CompressionLevel` | 压缩级别 |
| `zip_method` | `ZipMethod` | ZIP 专属方法，支持 Store、Deflate 和 Zstd |
| `password` | 可选字符串 | ZIP 与 7Z 可用 |
| `split_bytes` | 可选分卷大小 | ZIP 与 7Z 可用 |
| `include_hidden` | 布尔值 | 是否包含隐藏文件 |
| `exclude_junk` | 布尔值 | 是否排除 Mac/Windows 垃圾文件 |

`CreateOptions::password_ref()` 会把空字符串当作无密码，这是一种安全的显式约定。

### 返回值

`CreateResult` 报告最终产物：

| 字段 | 含义 |
| --- | --- |
| `path` | 成功创建的归档路径 |
| `files` | 文件个数 |
| `dirs` | 目录个数 |
| `bytes` | 累计写入字节 |
| `part_count` | 分卷数量 |
| `warnings` | 扫描到的无效项、符号链接等非致命问题 |

### 处理流程

```mermaid
flowchart TD
    StartNode(["进入 create_archive"]) --> Plan["收集源路径并建立条目计划"]
    Plan --> CancelCheck{"取消标记?"}
    CancelCheck -->|是| CancelReturn["返回已取消错误"]
    CancelCheck -->|否| DetectFormat{"判断写入格式"}
    DetectFormat --> ZipWrite["写入 ZIP"]
    DetectFormat --> SevenZWrite["写入 SevenZ"]
    DetectFormat --> TarGzWrite["写入 TAR.GZ"]
    ZipWrite --> WriteLoop["复制数据并触发进度"]
    SevenZWrite --> WriteLoop
    TarGzWrite --> WriteLoop
    WriteLoop --> TempFile["暂存到临时文件"]
    TempFile --> Persist["持久化为最终归档"]
    Persist --> Success(["返回 CreateResult"])
```

**图表数据来源**
- [create.rs:280-480](file://src/engine/create.rs#L280-L480)

### 关键点

1. `collect_plan` 使用深度优先遍历目录，记录去重名称并累加真实大小。
2. 隐藏文件和垃圾文件可按选项过滤。
3. 符号链接会被跳过并记录警告。
4. 实际写入先落到命名临时文件，失败不会残留中间产物。
5. 数据复制采用 128 KiB 缓冲，并按写入字节推进进度。
6. ZIP 方法映射由 `ZipMethod` 控制，而整体压缩强度由 `CompressionLevel` 控制。
7. 取消检查发生在循环入口处，避免无响应长时间写入。

### Rust 调用示例语法

```rust
use zipbox::engine::{create_archive, CreateOptions, CompressionLevel, CreateFormat};

let options = CreateOptions {
    sources: vec![PathBuf::from("source")],
    dest: PathBuf::from("output.zip"),
    format: CreateFormat::Zip,
    level: CompressionLevel::Normal,
    zip_method: /* ZIP 压缩方法 */,
    password: None,
    split_bytes: None,
    include_hidden: false,
    exclude_junk: true,
};

match create_archive(options, Some(&mut |_update| {
    // 更新进度
}), &AtomicBool::new(false)) {
    Ok(result) => println!("创建完成：{}", result.path.display()),
    Err(error) => eprintln!("创建失败：{error}"),
}
```

调用路径可参考 [create.rs:1-200](file://src/engine/create.rs#L1-L200)，其中包含完整的参数定义、计划收集和流复制实现。

**本节数据来源**
- [create.rs:1-200](file://src/engine/create.rs#L1-L200)
- [create.rs:250-480](file://src/engine/create.rs#L250-L480)

## 解压归档 API：`extract_archive` 与 `extract_entry_to`

### 批量解压

`extract_archive` 的核心参数是归档路径、目标目录、覆盖策略和进度回调。它还接收一个选择集合和取消标记，用于决定哪些条目参与解压。

| 参数 | 含义 |
| --- | --- |
| `archive_path` | 需要解压的归档路径 |
| `dest` | 解压根目录 |
| `overwrite` | 冲突策略，类型为 `OverwriteMode` |
| `progress_cb` | 每次进度更新的回调 |
| `selection` | 可选选择集合 |
| `password` | 可选密码 |
| `cancel` | 原子取消标记 |

#### 返回值

`ExtractReport` 报告已完成的统计：

| 字段 | 含义 |
| --- | --- |
| `files` | 已解压文件数 |
| `dirs` | 已创建目录数 |
| `bytes` | 输出字节数 |
| `warnings` | 创建目录失败、目标不安全、被跳过项等非致命信息 |

#### 覆盖策略

| 策略 | 效果 |
| --- | --- |
| `Overwrite` | 直接覆盖目标 |
| `Skip` | 若目标存在则跳过 |
| `Rename` | 使用“名称 (n)”递增生成新路径 |

`unique_path` 最多尝试固定轮次生成候选名，超过阈值后退回“-copy”形式，避免死循环。

#### 路径安全

`safe_relative` 会在组装目标路径前做安全检查：

1. 反斜杠归一化。
2. 跳过空段和 `.` 段。
3. 遇到 `..` 立即拒绝。
4. 拒绝含零字节的段。
5. Windows 下拒绝带冒号或尾随空格的文件片。
6. 空结果视为不安全。

这阻止了“向上逃逸”类的归档攻击。

#### 解压流程

```mermaid
flowchart TD
    StartNode(["开始解压"]) --> Prepare["根据归档格式打开源"]
    Prepare --> Enumerate["枚举需要解压的条目"]
    Enumerate --> Select{"命中选择集?"}
    Select -->|否| Skip["跳过该条目"]
    Select -->|是| SafeDest["计算安全目标路径"]
    SafeDest --> DestOk{"路径有效?"}
    DestOk -->|否| Warn["加入警告"]
    DestOk -->|是| Mode{"目录还是文件?"}
    Mode -->|目录| Mkdir["创建目录"]
    Mode -->|文件| Stream["读取解压缩数据"]
    Mkdir --> Next["继续下一个条目"]
    Stream --> Write["写出到目标并更新进度"]
    Write --> Report["累计字节并更新报告"]
    Report --> Next
    Skip --> Next
    Next --> Finish{"还有条目?"}
    Finish -->|是| Enumerate
    Finish -->|否| Return(["返回 ExtractReport"])
```

**图表数据来源**
- [extract.rs:600-880](file://src/engine/extract.rs#L600-L880)

### 单次读取条目 API

对于只想拿到单个成员数据的场景，`extract_entry_to` 和 `read_entry_bytes` 提供更细粒度的控制。

`extract_entry_to(archive, entry, dest_file, password)`：

1. 自动创建目标文件的父目录。
2. 根据 `ArchiveFormat` 分派具体读取器。
3. ZIP 分支支持按 `entry.index` 解密；若条目标志为加密但缺少密码则返回 `PasswordRequired`。
4. 七种其它分支覆盖 7Z、TAR 家族、单流压缩格式、RAR、ISO、CAB 和 XAR。
5. 找不到匹配条目时返回含错误信息的 `EngineError`。

`read_entry_bytes(archive, entry, limit, password)`：

- 返回 `(Vec<u8>, bool)`，其中第二个值是“是否被截断”标记。
- 由内部 `read_limited` 按传入的 `limit` 截断，避免一次性加载超大成员。
- ZIP 分支同样处理 `PasswordRequired`、`WrongPassword`、`Cancelled` 三类特例。

这两个函数被 `preview_entry` 作为后备实现：当图像预览需要先落地本地路径时，由 `extract_entry_to` 完成；其余场景优先用 `read_entry_bytes` 做受控内存读取。

**本节数据来源**
- [extract.rs:1-200](file://src/engine/extract.rs#L1-L200)
- [extract.rs:650-1019](file://src/engine/extract.rs#L650-L1019)

## 打开归档 API：`open_archive`

### 参数说明

| 参数 | 含义 |
| --- | --- |
| `path` | 归档路径 |
| `password` | 可选密码 |
| `progress` | 可选枚举进度回调 |

### 返回值

返回 `EngineResult<OpenedArchive>`。如果找不到合适的读取器或归档损坏，可能返回 `UnsupportedFormat`、I/O 错误或具体格式解析错误。

### 分卷预处理

`prepare_source` 检测以 `.001` 结尾的分卷。它会：

1. 推导基础文件名。
2. 顺序查找同级 `.001`、`.002` …… .0nn。
3. 找不到任何部分时报错。
4. 将多个部分依次追加到一个命名临时目录。
5. 返回新的 `physical_path` 并标记 `is_split = true`。

上层必须保留返回值中的 `temp`，否则临时分卷可能在归档仍被使用期间提前释放。

### 格式识别

`open_archive` 先尝试路径后缀，再回退到魔法头嗅探。识别后通过 `match` 分发到对应列举函数。对 TAR 家族使用 `is_tar()`，对纯压缩流使用 `is_single_stream()`。

### 条目元数据

以 ZIP 为例，每个条目会从底层库取出路径、是否目录、大小、压缩大小、修改时间、CRC、加密位、符号链接信息和 Unix 模式。Rar、Iso、Cab、Xar、TAR、Single 等其他格式同样构造出统一类型的 `ArchiveEntry`，以便 UI 和业务逻辑无需关心具体格式。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Read as "open_archive"
    participant Source as "prepare_source"
    participant Format as "ArchiveFormat"
    participant List as "格式列举函数"
    participant Result as "OpenedArchive"

    Caller->>Read: "传入归档路径和密码"
    Read->>Source: "检查是否为分卷"
    Source-->>Read: "返回物理路径和分割标志"
    Read->>Format: "通过后缀或魔术头识别"
    Format-->>Read: "返回归档格式"
    Read->>List: "按格式枚举条目"
    List-->>Read: "返回标准化条目"
    Read->>Result: "计算总数、名称和警告"
    Result-->>Caller: "返回已打开归档"
```

**图表数据来源**
- [read.rs:1-200](file://src/engine/read.rs#L1-L200)

**本节数据来源**
- [read.rs:1-200](file://src/engine/read.rs#L1-L200)

## 预览条目 API：`preview_entry`、`QUICK_LOOK_TEXT_LIMIT` 与编码工具

### 参数说明

| 参数 | 含义 |
| --- | --- |
| `archive` | 已打开归档 |
| `entry` | 要预览的条目 |
| `limit` | 最大读取字节数 |

`limit` 是防止大文件卡顿的关键限制：无论条目总大小是多少，都不会完整读入内存。

`preview_entry` 使用引擎内部的 `read_entry_bytes` 读取前部字节；若未显式传入 `limit`，则以 `QUICK_LOOK_TEXT_LIMIT`（768 KiB）作为上限。这一设计保证 Quick Look 既不会阻塞，也不会因单个大日志文件占用过多内存。

### 判定逻辑

1. 根据扩展名判断图像、源码或文本类别。
2. 对纯文本先处理常见 BOM，再尝试 UTF-8、UTF-16 LE/BE 和通用编码探测器。
3. 文本误判时使用 GB18030 回退。
4. 二进制内容按十六进制每行 16 字节转储，超出 `limit` 则截断。
5. 图片会先提取到缓存目录，由上层读取本地路径。
6. 如果条目自身是归档，则返回 `Archive` 负载，提示可展开查看。

### 编码探测结果的使用方式

`decode_text` 返回 `(String, Option<TextEncoding>)`。被 `PreviewPayload.Text { .. }` 和 `PreviewPayload.Markdown { .. }` 携带后，上层可以据此在 Quick Look 编辑器中预填合适的首行 BOM。`TextEncoding::encode` 可直接产出带 BOM 的字节数组；`preserve_line_endings(original, edited)` 则在检测到原文使用了 CRLF 且没有其他混合换行符时，把编辑结果的 LF 转换回 CRLF，从而让 Quick Look 的“就地保存”在 Windows 环境下不会改变换行约定。

```mermaid
flowchart TD
    StartNode(["收到待预览条目"]) --> CheckExt{"判断扩展名"}
    CheckExt --> Text{"文本类扩展名?"}
    CheckExt --> Image{"图像扩展名?"}
    CheckExt --> Other{"其它内容"}
    Text --> Decode["解码文本并处理编码"]
    Decode --> LimitCheck{"是否超过限制?"}
    LimitCheck -->|是| Truncate["标记为已截断"]
    LimitCheck -->|否| TextOk["返回文本负载"]
    Image --> Cache["提取图片到缓存"]
    Cache --> ImageOk["返回图片路径负载"]
    Other --> Binary["读取前部字节"]
    Binary --> HexDump["生成十六进制转储"]
    HexDump --> LimitCheck
    LimitCheck -->|是| Truncate
    LimitCheck -->|否| BinaryOk["返回二进制负载"]
```

**图表数据来源**
- [preview.rs:1-200](file://src/engine/preview.rs#L1-L200)

### Rust 调用示例语法

```rust
use zipbox::engine::{
    open_archive,
    preview_entry,
    QUICK_LOOK_TEXT_LIMIT,
    TextEncoding,
    preserve_line_endings,
};

let archive = open_archive(PathBuf::from("sample.zip"), None, None)?;
let entry = archive.entry_by_path("notes.md")?;

// 用默认上限预览
let payload = preview_entry(&archive, &entry, None)?;

// 或者自定义字节限制
let payload = preview_entry(&archive, &entry, Some(1024))?;

if let PreviewPayload::Text { content, truncated, encoding, .. } = payload {
    // 写回时恢复 BOM
    let bytes = if let Some(enc) = encoding {
        enc.encode(content.as_str())
    } else {
        content.into_bytes()
    };
    // 恢复换行约定
    let final_text = preserve_line_endings(&content, &String::from_utf8_lossy(&bytes));
}
```

**本节数据来源**
- [preview.rs:1-200](file://src/engine/preview.rs#L1-L200)

## 编辑归档 API：`save_zip_edits` 与 `replace_zip_entry`

### `save_zip_edits` 的设计约束

该函数只接受 ZIP 归档，并对两种情况快速失败：

1. 不是 ZIP 格式。
2. ZIP 已加密。

这是为了保证编辑过程使用可逆、确定的 ZIP 读写路径，避免对加密容器做不可靠的直接改写。

### 变更计划

`ZipEdits` 表达四种变更意图：

| 字段 | 含义 |
| --- | --- |
| `removals` | 需要删除的路径 |
| `renames` | 路径到新路径的映射 |
| `add_sources` | 新增文件或目录 |
| `add_prefix` | 新增条目的前缀路径 |

删除匹配支持完全匹配以及“路径 + 目录前缀”的递归删除。添加计划会：

1. 跳过无法读取的源。
2. 跳过符号链接。
3. 为目录创建目录条目。
4. 按文件名顺序遍历目录。
5. 再次执行路径规范化。
6. 使用去重集合避免重复键。

### 增量写回语义

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Edit as "save_zip_edits"
    participant Reader as "ZIP 源档案"
    participant Writer as "临时 ZIP 写入器"
    participant Temp as "临时文件"
    participant Target as "目标归档"

    Caller->>Edit: "提交变更计划和输出路径"
    Edit->>Reader: "逐项读取原始条目"
    Reader-->>Edit: "原始条目名称和偏移"
    Edit->>Writer: "跳过删除项并写入其余项"
    Writer->>Temp: "写入临时归档"
    Edit->>Writer: "逐一追加新增源文件"
    Writer->>Temp: "完成 ZIP 结构"
    Temp->>Target: "删除旧目标并持久化临时文件"
    Target-->>Caller: "返回 EditResult"
```

**图表数据来源**
- [edit.rs:190-332](file://src/engine/edit.rs#L190-L332)

### 安全写入

1. 先在目标文件的同级目录下创建临时 ZIP。
2. 原始归档只读打开。
3. 先把未被删除的旧条目复制到临时文件。
4. 再追加新条目。
5. 调用完成，使 ZIP 结束标区有效。
6. 同步后删除旧目标，再把临时文件持久化到目标路径。
7. 若目标原本有权限，Unix 上恢复原有权限。

这样，即使中途失败也不会留下半写的目标归档。

### `replace_zip_entry` 的增量写回语义

`replace_zip_entry(archive, path, original_bytes, expected_encoding, options, dest, cancel)` 是 `save_zip_edits` 之外的轻量替代：它不遍历整份归档计划，而是原地扫描 ZIP、找到唯一匹配条目、用新字节替换后落盘。它适用于 Quick Look 的单文件“另存为”这类场景。

| 参数 | 含义 |
| --- | --- |
| `archive` | 已打开 ZIP |
| `path` | 要被替换的条目路径 |
| `original_bytes` | 原始字节切片，用于比对冲突 |
| `expected_encoding` | 预期原始编码，影响 BOM 注入 |
| `options` | 包含 `overwrite` 策略和 `text_encoding` 目标的编码选项 |
| `dest` | 输出归档路径 |
| `cancel` | 取消标记 |

其行为要点：

1. 若不是 ZIP 或未加密，才继续；否则返回对应 `EngineError`。
2. 找到目标条目后，用 `TextEncoding` 把编辑文本编码为目标字节。
3. 若新旧字节长度相同且不存在磁盘写入障碍，则直接按偏移原位覆盖。
4. 长度变化或覆盖失败时走完整临时归档方案：把未被替换的旧成员写入临时 ZIP，再补上替换后的成员，最后原子替换目标。
5. 任何失败都保证原始归档不被破坏。
6. 返回的 `EditResult` 携带 `added` 与 `removed` 计数，供上层判断此次修改是否真的生效。

### 返回值

`EditResult` 记录：

| 字段 | 含义 |
| --- | --- |
| `files` | 保留的文件数量 |
| `added` | 成功添加的数量 |
| `removed` | 成功移除的数量 |
| `renamed` | 发生重命名的数量 |
| `warnings` | 扫描、权限、符号链接等警告 |
| `path` | 最终输出的归档路径 |

**本节数据来源**
- [edit.rs:1-200](file://src/engine/edit.rs#L1-L200)
- [edit.rs:190-449](file://src/engine/edit.rs#L190-L449)

## 错误传播模型

所有公开入口都返回 `EngineResult`，使错误遵循 Rust 的 `Result` 组合风格。调用侧可使用 `?` 运算符直接将具体错误向上传播，或用 `match` 做精细化 UI 提示。

| 错误来源 | 示例语义 |
| --- | --- |
| 未识别格式 | `UnsupportedFormat` |
| 缺少密码 | `PasswordRequired` |
| 密码不正确 | `WrongPassword` |
| 用户取消 | `Cancelled` |
| 文件读写 | `Io` |
| 业务异常 | `Message` |

`EngineError::message` 是从短消息构造错误的便捷入口，适合包装上下文信息，例如“无法读取 ZIP”“无法创建目录”。`io::Error` 通过 `thiserror` 的 `#[from]` 自动转换，减少样板代码。

```mermaid
flowchart LR
    Fn["引擎函数"] --> Result["EngineResult"]
    Result --> OkValue["业务值"]
    Result --> ErrorVariant["EngineError 分支"]
    ErrorVariant --> Password["密码相关错误"]
    ErrorVariant --> Unsupported["格式不支持"]
    ErrorVariant --> Cancelled["取消"]
    ErrorVariant --> Io["I/O 错误"]
    ErrorVariant --> Message["业务消息"]
    OkValue --> App["app.rs"]
    ErrorVariant --> Ui["ui.rs"]
```

**图表数据来源**
- [types.rs:240-311](file://src/engine/types.rs#L240-L311)

**本节数据来源**
- [types.rs:240-311](file://src/engine/types.rs#L240-L311)

## 进度回调与取消流程

进度回调是一种低开销的状态注入点。引擎内部的 `Tracker` 只在满足两种条件之一时发出通知：

1. 调用者强制要求发送。
2. 距离上次发送已超过约 40 毫秒。

这样可以避免高频 I/O 操作把 UI 线程压垮。更新内容包括已完成字节、总字节、当前条目名称、已完成文件数和总文件数。

取消则由独立的原子布尔标记驱动。每个长时间循环在入口检查 `cancel.load(Ordering::Relaxed)`，一旦为真就立即返回 `EngineError::Cancelled`。

```mermaid
stateDiagram-v2
    [*] --> 初始化 : "创建 Tracker"
    初始化 --> 工作循环 : "开始读或写"
    工作循环 --> 进度检查 : "到达触发条件"
    进度检查 --> 进度更新 : "调用 ProgressCallback"
    进度检查 --> 工作循环 : "未达到触发条件"
    工作循环 --> 进度检查
    进度检查 --> 已取消 : "取消标记为真"
    已取消 --> [*] : "返回 EngineError::Cancelled"
    工作循环 --> 完成 : "数据写完"
    完成 --> [*] : "返回业务结果"
```

**图表数据来源**
- [types.rs:265-307](file://src/engine/types.rs#L265-L307)
- [create.rs:140-230](file://src/engine/create.rs#L140-L230)
- [edit.rs:25-120](file://src/engine/edit.rs#L25-L120)

**本节数据来源**
- [types.rs:265-307](file://src/engine/types.rs#L265-L307)
- [create.rs:120-230](file://src/engine/create.rs#L120-L230)
- [edit.rs:1-120](file://src/engine/edit.rs#L1-L120)

## 应用层消费方式

### app.rs

`app.rs` 从引擎导入 `OpenedArchive`、`ArchiveFormat`、`CreateOptions`、`CompressionLevel`、`CreateFormat`、`EngineError`、`EngineResult`、`PreviewPayload`、`ProgressUpdate`、`ZipEdits`、`ZipMethod` 等类型，并把这些对象嵌入应用状态：

- 标签页栈中的每个层级保存 `Arc<OpenedArchive>`，使同一归档可被多次引用而不重复打开。
- `RowData` 把 `ArchiveEntry` 的字段投影为 UI 列表所需的数据结构。
- `editable()` 判断标签页是否可直接编辑：必须是单层、格式为 ZIP、未加密、非分卷。
- `file_count()`、`dir_count()`、`display_name()` 等业务显示逻辑依赖 `OpenedArchive`。

`app.rs` 是 API 的集中编排层，它把 UI 交互、错误显示、密码输入和归档生命周期联系起来。

### ui.rs

`ui.rs` 导入 `ArchiveEntry`、`CompressionLevel`、`CreateFormat`、`OverwriteMode`、`PreviewPayload`、`ZipMethod`，用于：

- 创建对话框的格式下拉。
- 显示压缩级别和用户可见标签。
- 显示条目元数据，如目录标志、压缩大小、加密标志。
- 根据 `PreviewPayload` 展示文本、图片、二进制或嵌套归档。
- 展示解压、搜索和预览等操作提示。

UI 层本身不直接依赖具体归档格式的实现，只使用引擎公开的枚举和载荷。这使得格式识别的变化不会改变渲染代码。

Quick Look 相关的 `QUICK_LOOK_TEXT_LIMIT`、`TextEncoding`、`preserve_line_endings` 则通过 `preview_entry` 的负载串接：UI 获取 `encoding` 字段后在编辑器中标识原文编码，并在“保存为 ZIP 成员”时利用 `TextEncoding::encode` 与 `preserve_line_endings` 维持原字节特性。

**本节数据来源**
- [app.rs:1-200](file://src/app.rs#L1-L200)
- [ui.rs:1-200](file://src/ui.rs#L1-L200)

## 新增归档格式的扩展关系

新增一种“只读”归档格式的推荐做法是保持两层改动最小：

1. 在 `types.rs` 的 `ArchiveFormat` 中增加变体，并补充 `label()`、`is_tar()` 或 `is_single_stream()` 的逻辑。
2. 在 `read.rs` 的 `open_archive` 中为该变体添加枚举分支。
3. 如需解压，在 `extract.rs` 的 `extract_archive` 和 `extract_entry_to` 中补充分支。
4. 如需磁头嗅探，实现对应的魔术头判断。

创建和编辑分别由 `create.rs` 与 `edit.rs` 维护，目前只对 ZIP、7Z、TAR.GZ 开放写入，对 ZIP 开放编辑。因此新增写入格式通常需要额外实现 `CreateFormat` 和对应写入器；新增编辑特性则必须先评估加密、分卷和格式兼容风险。

```mermaid
graph TB
    Types["ArchiveFormat 分发"] --> Open["open_archive 入口"]
    Open --> Zip["ZIP 枚举"]
    Open --> SevenZ["SevenZ 枚举"]
    Open --> Rar["RAR 枚举"]
    Open --> Iso["ISO 枚举"]
    Open --> Cab["CAB 枚举"]
    Open --> Xar["XAR 枚举"]
    Open --> Tar["TAR 分支"]
    Open --> Single["单流分支"]
    AddFormat["新增 ArchiveFormat 变体"] --> Types
    Types --> NewBranch["新增 open_archive 分支"]
```

**图表数据来源**
- [types.rs:10-140](file://src/engine/types.rs#L10-L140)
- [read.rs:80-140](file://src/engine/read.rs#L80-L140)

**本节数据来源**
- [types.rs:10-140](file://src/engine/types.rs#L10-L140)
- [read.rs:80-140](file://src/engine/read.rs#L80-L140)
- [create.rs:20-60](file://src/engine/create.rs#L20-L60)
- [edit.rs:190-210](file://src/engine/edit.rs#L190-L210)

## 性能与健壮性要点

| 关注点 | 处理方式 |
| --- | --- |
| 大文件预览 | `preview_entry` 使用 `limit` 限制读取 |
| 大量进度事件 | `ProgressCallback` 内置约 40 毫秒节流 |
| 长操作中断 | 使用原子取消标记在循环入口检查 |
| 目标逃逸 | `safe_relative` 拒绝 `..`、空段、零字节和危险 Windows 片 |
| 半写文件 | `save_zip_edits` 使用临时文件再原子持久化 |
| 分卷归档 | `prepare_source` 先合并再打开 |
| 去重 | 创建、编辑的计划均使用集合防止重复条目 |
| 平台差异 | 非 Unix 上不传递 mode 位，创建路径中使用跨平台绝对路径比较 |
| 内存占用 | 预览、解压、编辑尽量按流拷贝，不使用一次性全文加载 |
| 文本编码一致性 | `TextEncoding` 与 `preserve_line_endings` 保证写回产物与原文件一致 |
| Quick Look 上限 | `QUICK_LOOK_TEXT_LIMIT` 限制默认文本阅读量 |
| 单条目读写 | `extract_entry_to` 与 `read_entry_bytes` 避免为单个文件枚举全表 |

**本节数据来源**
- [preview.rs:1-70](file://src/engine/preview.rs#L1-L70)
- [extract.rs:1-200](file://src/engine/extract.rs#L1-L200)
- [edit.rs:190-332](file://src/engine/edit.rs#L190-L332)

## 故障排查指南

| 现象 | 可能原因 | 建议排查位置 |
| --- | --- | --- |
| 打开报“不支持的压缩格式” | 后缀不匹配且魔术头也无法识别 | [read.rs:80-140](file://src/engine/read.rs#L80-L140) |
| 提示“需要密码” | 条目或头部包含加密 | [extract.rs:740-800](file://src/engine/extract.rs#L740-L800) |
| 提示“密码错误” | ZIP 或 7Z 解密失败 | [edit.rs:190-210](file://src/engine/edit.rs#L190-L210) |
| 操作卡住 | 回调太频繁或缺少取消标记 | [types.rs:265-307](file://src/engine/types.rs#L265-L307) |
| 解压后文件丢失 | 被 `overwrite = Skip` 跳过或目标路径不安全 | [extract.rs:120-200](file://src/engine/extract.rs#L120-L200) |
| 编辑报错“只有 ZIP 压缩包支持编辑” | 目标格式或加密状态不符合条件 | [edit.rs:190-210](file://src/engine/edit.rs#L190-L210) |
| ZIP 编辑后权限异常 | 临时文件继承权限导致不一致 | [edit.rs:300-332](file://src/engine/edit.rs#L300-L332) |
| 分卷归档无法打开 | `.001` 后继卷缺失 | [read.rs:20-80](file://src/engine/read.rs#L20-L80) |
| 预览内容为乱码 | 编码探测失败或 BOM 不匹配 | [preview.rs:120-190](file://src/engine/preview.rs#L120-L190) |
| Quick Look 保存后换行突变 | 未使用 `preserve_line_endings` 恢复 CRLF | [preview.rs:36-56](file://src/engine/preview.rs#L36-L56) |
| `replace_zip_entry` 静默不生效 | 字节长度不一致且触发了完整归档重建分支 | [edit.rs:335-449](file://src/engine/edit.rs#L335-L449) |
| 大文件预览内存上升 | 未给 `preview_entry` 传入足够小的 `limit` | [preview.rs:1-20](file://src/engine/preview.rs#L1-L20) |

**本节数据来源**
- [read.rs:20-200](file://src/engine/read.rs#L20-L200)
- [extract.rs:120-200](file://src/engine/extract.rs#L120-L200)
- [preview.rs:1-200](file://src/engine/preview.rs#L1-L200)
- [edit.rs:190-449](file://src/engine/edit.rs#L190-L449)

## 总结

引擎层对外提供的八个关键入口构成了一条清晰的能力边界：`open_archive` 统一化枚举结果，`extract_archive` 与 `extract_entry_to` 分别负责批量与单条目解压，`read_entry_bytes` 提供按字节限定的读取，`create_archive` 可靠打包，`preview_entry` 受控预览并带回编码信息，`QUICK_LOOK_TEXT_LIMIT` 提供默认字节上限，`TextEncoding` 与 `preserve_line_endings` 保证写回编码一致，`save_zip_edits` 与 `replace_zip_entry` 分别承担批量计划与单条目替换两类增量写回。它们共享 `ArchiveFormat`、`ArchiveEntry`、`OpenedArchive`、`ProgressCallback`、`EngineError` 等类型，使上层不必理解具体格式差异。

对于使用者而言，最佳实践是：

1. 总是通过 `pub use` 导出的 `engine` 模块访问能力。
2. 始终传递 `ProgressCallback` 以驱动进度条。
3. 为长时间操作传入取消标记，并在回调中避免重型计算。
4. 根据 `EngineError` 分支处理密码、取消和不支持格式。
5. 用 `QUICK_LOOK_TEXT_LIMIT` 或更小 `limit` 保护大文件预览。
6. 通过 `TextEncoding::encode` 与 `preserve_line_endings` 维护 Quick Look 内联保存的编码与换行一致性。
7. 新增只读格式优先修改 `ArchiveFormat` 分发，谨慎扩展创建与编辑能力。

这种分层方式让 UI 保持稳定，同时把格式实现的可变部分收敛在 `engine` 内部，符合仓库中“读取/解压/创建/预览/编辑”按功能拆分的工程实践。