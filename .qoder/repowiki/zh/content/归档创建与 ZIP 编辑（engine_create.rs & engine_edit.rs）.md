# 归档创建与 ZIP 编辑（engine/create.rs & engine/edit.rs）

<cite>
**本文引用的文件**
- [src/engine/mod.rs](file://src/engine/mod.rs)
- [src/engine/types.rs](file://src/engine/types.rs)
- [src/engine/create.rs](file://src/engine/create.rs)
- [src/engine/edit.rs](file://src/engine/edit.rs)
- [src/app.rs](file://src/app.rs)
- [Cargo.toml](file://Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [模块结构](#模块结构)
3. [创建能力分析](#创建能力分析)
4. [编辑能力分析](#编辑能力分析)
5. [类型共享方式](#类型共享方式)
6. [应用程序调用路径](#应用程序调用路径)
7. [端到端调用示例](#端到端调用示例)
8. [依赖关系分析](#依赖关系分析)
9. [性能与体积特性](#性能与体积特性)
10. [常见问题与错误处理策略](#常见问题与错误处理策略)
11. [总结](#总结)

## 简介

该项目的归档引擎提供两类核心能力：

- **创建压缩包**：从本地文件或文件夹扫描待写入条目，生成 ZIP、7Z 或 TAR.GZ。
- **编辑 ZIP 压缩包**：基于已打开的 ZIP 档案进行增量式重写，实现条目的删除、重命名和追加，同时保留压缩属性、Unix 权限和修改时间。

`create.rs` 负责「从无到有」地写入归档；`edit.rs` 负责「从已有 ZIP 出发」做增量修改。二者都通过 `types.rs` 中的通用类型对外暴露进度、错误、归档格式和条目模型，并分别被 `app.rs` 的业务逻辑调起。

本说明以代码为依据，解释选择语义、写入流程、进度回调对接、约束条件以及用户可见的错误提示策略。

**章节来源**
- [src/engine/mod.rs:1-27](file://src/engine/mod.rs#L1-L27)
- [src/engine/create.rs:1-828](file://src/engine/create.rs#L1-L828)
- [src/engine/edit.rs:1-449](file://src/engine/edit.rs#L1-L449)
- [src/engine/types.rs:1-313](file://src/engine/types.rs#L1-L313)
- [src/app.rs:1-3489](file://src/app.rs#L1-L3489)

## 模块结构

归档引擎位于 `src/engine` 目录下。外部只看到 `mod.rs` 中 `pub use` 导出的稳定接口，而内部按功能拆分为创建、编辑、读取、提取、预览和公共类型等模块。

```mermaid
graph TB
    App["应用界面层 app.rs"]
    EngineMod["引擎统一导出 src/engine/mod.rs"]
    Types["公共类型 src/engine/types.rs"]
    Create["创建模块 src/engine/create.rs"]
    Edit["ZIP 编辑模块 src/engine/edit.rs"]
    Read["读取模块 src/engine/read.rs"]
    Extract["解压模块 src/engine/extract.rs"]
    Preview["预览模块 src/engine/preview.rs"]

    App --> EngineMod
    EngineMod --> Create
    EngineMod --> Edit
    EngineMod --> Read
    EngineMod --> Extract
    EngineMod --> Preview
    Create --> Types
    Edit --> Types
    Edit --> Read
```

**图示来源**
- [src/engine/mod.rs:5-27](file://src/engine/mod.rs#L5-L27)
- [src/engine/create.rs:8-14](file://src/engine/create.rs#L8-L14)
- [src/engine/edit.rs:9-16](file://src/engine/edit.rs#L9-L16)

`mod.rs` 是稳定的对外门面：

- 创建相关：`CompressionLevel`、`CreateFormat`、`CreateOptions`、`CreateResult`、`ZipMethod`、`create_archive`。
- 编辑相关：`EditResult`、`ZipEdits`、`replace_zip_entry`、`save_zip_edits`。
- 类型相关：`ArchiveFormat`、`ArchiveEntry`、`EngineError`、`EngineResult`、`OpenedArchive`、`ProgressCallback`、`ProgressUpdate`、`normalize_entry_path`、`system_time_to_unix`。

这意味着创建和编辑模块并不直接重复定义归档格式模型，而是复用 `types.rs` 中表示「当前打开的是哪种归档」的类型。

**章节来源**
- [src/engine/mod.rs:1-27](file://src/engine/mod.rs#L1-L27)

## 创建能力分析

### CreateFormat：创建目标格式

`CreateFormat` 表示创建操作支持的输出格式。它与 `types.rs` 中的 `ArchiveFormat` 不同：`ArchiveFormat` 描述「可被读取或探测的真实归档类型」，而 `CreateFormat` 只描述「本次要写入哪些归档」。

| 成员 | 标签 | 扩展名 | 支持密码 | 支持分卷 |
|---|---|---|---:|---:|
| `Zip` | `ZIP` | `zip` | 是 | 是 |
| `SevenZ` | `7Z` | `7z` | 是 | 是 |
| `TarGz` | `TAR.GZ` | `tar.gz` | 否 | 否 |

`supports_password` 和 `supports_split` 决定了调用层是否能向对应格式提交密码和分片大小选项。`TarGz` 仅用于流式归档组合，因此不暴露加密和分卷入口。

**章节来源**
- [src/engine/create.rs:15-46](file://src/engine/create.rs#L15-L46)
- [src/engine/types.rs:12-61](file://src/engine/types.rs#L12-L61)

### CompressionLevel：统一压缩级别语义

`CompressionLevel` 是一个跨算法抽象，使上层只需声明「存储、快速、标准、极限」，由具体写入器翻译成各自底层库的参数：

| 枚举值 | 标签 | Deflate 参数 | Zstd 参数 | Lzma2 参数 | Gzip 参数 |
|---|---|---:|---:|---:|---:|
| `Store` | 仅存储 | 0 | 0 | 0 | 0 |
| `Fast` | 快速 | 1 | 1 | 1 | 1 |
| `Normal` | 标准 | 6 | 3 | 5 | 6 |
| `Ultra` | 极限 | 9 | 19 | 9 | 9 |

这种设计使得同一 UI 下拉框可以驱动 ZIP 的 deflate/zstd、7Z 的 lzma2，以及 TAR.GZ 的 gzip 压缩强度，而不需要为每个格式维护独立设置。

**章节来源**
- [src/engine/create.rs:48-96](file://src/engine/create.rs#L48-L96)

### ZipMethod：ZIP 内部的压缩方法选择

`ZipMethod` 控制单个 ZIP 条目的压缩算法：

| 枚举值 | 标签 | ZIP 压缩方法 |
|---|---|---|
| `Deflate` | `Deflate` | 默认有损压缩方法 |
| `Store` | 仅存储 | 不压缩 |
| `Zstd` | `Zstandard` | zstd 压缩 |

当 `ZipMethod` 为 `Store` 时，写入 ZIP 会跳过压缩级别；否则根据方法选择 deflate 或 zstd 级别。若目录元数据携带 Unix 权限，还会写入 `unix_permissions`；条目修改时间会被限制在 ZIP 支持的年份区间内。

**章节来源**
- [src/engine/create.rs:98-116](file://src/engine/create.rs#L98-L116)
- [src/engine/create.rs:470-545](file://src/engine/create.rs#L470-L545)

### CreateOptions：一次创建的完整输入

`CreateOptions` 承载创建操作的输入：

| 字段 | 含义 |
|---|---|
| `sources` | 要打包的文件或目录列表 |
| `dest` | 输出归档路径 |
| `format` | 输出格式 |
| `level` | 压缩级别 |
| `zip_method` | ZIP 压缩算法 |
| `password` | 可选密码 |
| `split_bytes` | 可选分片字节数 |
| `include_hidden` | 是否包含隐藏项 |
| `exclude_junk` | 是否排除 `.DS_Store`、`Thumbs.db` 等无关文件 |

`password_ref()` 会过滤空字符串，避免把空密码传给底层库。

**章节来源**
- [src/engine/create.rs:118-138](file://src/engine/create.rs#L118-L138)

### 创建入口：create_archive

`create_archive(options, progress, cancel)` 是一次创建任务的顶层函数，其顺序如下：

1. 校验 `sources` 非空；
2. 如果目标不是 ZIP 或 7Z，则拒绝密码和分卷；
3. 确保输出目录存在；
4. 上报初始进度「正在分析文件…」；
5. 调用 `collect_plan` 产出计划、未压缩总字节数和警告；
6. 若计划为空，返回「没有可压缩的文件」；
7. 使用临时文件执行对应的 `write_zip`、`write_7z` 或 `write_tar_gz`；
8. 同步完成后按需切分成分卷，再持久化到目标路径。

**章节来源**
- [src/engine/create.rs:744-828](file://src/engine/create.rs#L744-L828)

### 条目计划：collect_plan

创建前会先把所有源路径规整为 `PlannedEntry` 序列，再排序合并。计划阶段的关键行为包括：

1. 跳过符号链接并记录警告。
2. 防止源文件与绝对化后的输出路径相同。
3. 对目录递归扫描并按文件名排序。
4. 按配置跳过隐藏文件和垃圾文件。
5. 通过 `normalize_entry_path` 清洗路径，遇到不安全路径时记录警告而非直接失败。
6. 汇总去重后的未压缩总字节数，供进度条使用。
7. 对扫描过程使用计数器节流上报进度（每 512 个条目一次）。

```mermaid
flowchart TD
    Start(["开始收集条目"]) --> ForSource["遍历 sources"]
    ForSource --> Meta["读取源元信息"]
    Meta --> Link{"是否为符号链接"}
    Link -->|是| WarnLink["记录警告并跳过"]
    Link -->|否| FileType{"文件还是目录"}
    FileType -->|文件| AddFile["加入计划并累计大小"]
    FileType -->|目录| WalkDir["递归扫描目录"]
    WalkDir --> HiddenCheck{"是否跳过隐藏项"}
    HiddenCheck -->|是| SkipHidden["跳过"]
    HiddenCheck --> JunkCheck{"是否跳过垃圾项"}
    JunkCheck -->|是| SkipJunk["跳过"]
    JunkCheck --> Clean["标准化条目名称"]
    Clean --> Seen{"是否重复"}
    Seen -->|是| AppendPlan["追加计划"]
    Seen -->|否| SkipRepeat["跳过重复条目"]
    AppendPlan --> Progress["定期上报扫描进度"]
    AddFile --> NextSource["继续下一个源"]
    SkipHidden --> NextSource
    SkipJunk --> NextSource
    SkipRepeat --> NextSource
    Progress --> NextSource
    NextSource --> ForSource
    ForSource --> Sort["按名称排序计划"]
    Sort --> End(["返回计划、总大小和警告"])
```

**图示来源**
- [src/engine/create.rs:300-438](file://src/engine/create.rs#L300-L438)

### 进度与取消：Tracker 与 ProgressReader

两个模块共用类似的进度追踪思路：

- `Tracker` 保存总字节数、已完成字节数、完成文件计数、当前条目名称、上次上报时间和进度回调。
- 非强制上报时会检查是否超过约 40 毫秒，避免高频回调阻塞 IO。
- `ProgressReader` 在读取源文件过程中更新已完成字节数，并在检测到取消信号时立即返回中断错误。

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Reporting : "start"
    Idle --> Updating : "add bytes"
    Reporting --> Idle : "通知后重置时间"
    Updating --> Throttle : "累计已完成字节"
    Throttle --> Reporting : "达到最小间隔"
    Throttle --> Idle : "未达到最小间隔"
    Reporting --> Cancelled : "发现取消标志"
    Updating --> Cancelled : "读取时检查到取消"
    Cancelled --> [*]
```

**图示来源**
- [src/engine/create.rs:140-225](file://src/engine/create.rs#L140-L225)
- [src/engine/create.rs:201-234](file://src/engine/create.rs#L201-L234)

### 写入 ZIP

`write_zip` 的行为要点：

- 根据 `ZipMethod` 选择压缩方法。
- 目录写入目录项，不计入文件大小。
- 普通文件先写头部，再通过 `copy_stream` 逐块读取、上报进度。
- 大文件会设置 large_file 标记。
- 可选 AES 256 加密。
- 最后调用 `finish` 收尾。

```mermaid
flowchart TD
    Start(["开始写入 ZIP"]) --> Iter["遍历计划"]
    Iter --> Method["选择压缩方法与级别"]
    Method --> IsDir{"是否为目录"}
    IsDir -->|是| WriteDir["写入目录项"]
    IsDir -->|否| BuildOptions["构建条目选项"]
    BuildOptions --> HasPassword{"是否设置了密码"}
    HasPassword -->|是| Encrypt["启用 AES 256"]
    HasPassword -->|否| StartFile["开始条目"]
    Encrypt --> StartFile
    StartFile --> ReadSource["从源文件循环读取"]
    ReadSource --> WriteChunk["写入分块"]
    WriteChunk --> UpdateProgress["更新进度"]
    UpdateProgress --> MoreData{"还有数据吗"}
    MoreData -->|是| ReadSource
    MoreData -->|否| FinishFile["完成条目"]
    WriteDir --> NextItem["下一个条目"]
    FinishFile --> NextItem
    NextItem --> Iter
    Iter --> DoneWriter["完成 ZIP 写入"]
    DoneWriter --> End(["返回文件数与目录数"])
```

**图示来源**
- [src/engine/create.rs:470-545](file://src/engine/create.rs#L470-L545)

### 写入 7Z

`write_7z` 使用 `sevenz-rust2`：

- 密码优先作为外层加密层。
- 内容为 LZMA2，`CompressionLevel::Store` 时改用无压缩方法。
- 目录使用归档条目写入，普通文件使用带读取器的推送。
- 写入期间检测取消。

**章节来源**
- [src/engine/create.rs:547-625](file://src/engine/create.rs#L547-L625)

### 写入 TAR.GZ

`write_tar_gz` 使用 tar 加 flate2：

- 使用 GNU tar 头。
- 有权限则写入权限位，无权限时使用目录 `0755`、普通文件 `0644` 的默认模式。
- 将系统时间转换为 UNIX 时间戳后再写入。
- 目录以零长度数据写入。
- 结束后依次关闭 tar builder 与 gzip encoder。

**章节来源**
- [src/engine/create.rs:627-690](file://src/engine/create.rs#L627-L690)

### 结果类型 CreateResult

`CreateResult` 面向界面展示，包含输出路径、文件数、目录数、未压缩总字节数、分卷数量和警告列表。界面据此决定显示单包统计还是多分卷统计。

**章节来源**
- [src/engine/create.rs:150-155](file://src/engine/create.rs#L150-L155)

## 编辑能力分析

### ZipEdits：编辑意图的数据结构

`ZipEdits` 是一次 ZIP 编辑请求的纯输入集合：

| 字段 | 含义 |
|---|---|
| `removals` | 要移除的条目路径 |
| `renames` | 源路径到新路径的重命名映射 |
| `add_sources` | 追加的文件或目录路径 |
| `add_prefix` | 追加时的前缀 |

注意：`removals` 支持以「完整路径相等」或「路径前缀加斜杠」匹配，因此删除文件夹时会连带其内容。

**章节来源**
- [src/engine/edit.rs:19-25](file://src/engine/edit.rs#L19-L25)

### EditResult：编辑完成后的统计

`EditResult` 只描述结果统计和落盘路径，不负责再次封装整个打开对象：

| 字段 | 含义 |
|---|---|
| `files` | 重写时识别的文件条目数 |
| `added` | 新增条目数 |
| `removed` | 删除条目数 |
| `renamed` | 实际发生路径变更的数量 |
| `warnings` | 追加计划阶段的警告 |
| `path` | 最终落盘的 ZIP 路径 |

**章节来源**
- [src/engine/edit.rs:27-35](file://src/engine/edit.rs#L27-L35)

### save_zip_edits：增量写回的核心流程

函数签名接收原档案、编辑意图、目标路径、进度回调和取消标志。第一步即进行约束检查：

1. 只有 `ArchiveFormat::Zip` 允许编辑。
2. 已加密 ZIP 拒绝直接编辑，要求先解密。

随后主要流程如下：

```mermaid
sequenceDiagram
    participant App as "应用层 app.rs"
    participant Save as "save_zip_edits"
    participant Reader as "ZipArchive"
    participant Writer as "ZipWriter"
    participant Temp as "临时文件"
    participant Fs as "文件系统"

    App->>Save: "传入已打开 ZIP 和编辑意图"
    Save->>Save: "校验归档类型和加密状态"
    Save->>Fs: "创建父目录"
    Save->>Fs: "追加计划"
    Save->>Temp: "创建临时 ZIP 文件"
    Save->>Reader: "按索引读取原始条目"
    loop 每条原始条目
        Reader-->>Save: "原始条目数据"
        Save->>Save: "标准化并判断删除或重命名"
        Save->>Writer: "复制并重命名条目"
    end
    loop 追加项
        Save->>Fs: "读取新文件"
        Save->>Writer: "写入文件"
    end
    Save->>Writer: "完成写入"
    Save->>Temp: "同步元数据"
    Save->>Fs: "删除旧文件"
    Save->>Fs: "原子持久化临时文件"
    Save-->>App: "返回编辑结果"
```

**图示来源**
- [src/engine/edit.rs:205-332](file://src/engine/edit.rs#L205-L332)

关键行为说明：

- 原条目通过 `by_index_raw` 读取，并使用裸名称解码，再经 `normalize_entry_path` 清洗路径，保持与现有行展示一致的归一语义。
- `removal_matches` 支持删除子树。
- `added_names` 防止追加的新条目与删除项冲突。
- `rename_map` 基于规范化路径查找，仅当路径真正改变时才计入重命名数量。
- 写入使用 `raw_copy_file_rename`，尽可能复用原条目数据。
- 追加项也会带上修改时间和 Unix 权限。
- 完成后先将临时文件持久化，再替换目标文件。
- Unix 平台尝试保留原有文件权限。

**章节来源**
- [src/engine/edit.rs:205-240](file://src/engine/edit.rs#L205-L240)
- [src/engine/edit.rs:240-332](file://src/engine/edit.rs#L240-L332)

### replace_zip_entry：同目录下的原位编辑能力

除 `save_zip_edits` 外，`edit.rs` 还提供了 `replace_zip_entry(archive, entry, expected, replacement, progress, cancel)`，用于在同一物理文件中定位某个已知偏移和大小的条目并覆写其内容。

前置校验包括：必须是 ZIP、不得加密、不得是分卷、不得只读、不能包含重名条目、不能有前导数据、目标条目必须是普通文件且大小与 `expected` 一致。通过后它会复制注释、逐项重建 ZIP、唯一确认位置、用 `temp.persist` 原子替换旧文件，并把物理路径继承自原档案。

它属于「原地替换」语义，与 `save_zip_edits` 的「删除+重命名+追加」整体重写是互补关系，前者适合批量更新同一位置的元数据或缓存体，后者适合结构调整。

**章节来源**
- [src/engine/edit.rs:334-449](file://src/engine/edit.rs#L334-L449)

### 重命名与删除的执行语义

- 删除：不复制对应条目，也不拷贝后续数据，直接视为跳过。
- 重命名：仍从原条目复制数据，但写入新的条目名。
- 追加：在原始条目全部复制完成之后追加。
- 计数：重命名计数只反映「旧名与新名不一致」的情况，不会把同名路径误报为重命名。

**章节来源**
- [src/engine/edit.rs:37-45](file://src/engine/edit.rs#L37-L45)
- [src/engine/edit.rs:260-310](file://src/engine/edit.rs#L260-L310)

## 类型共享方式

创建模块和编辑模块并非互相导入对方的业务结构体，而是通过 `types.rs` 和 `read.rs` 共享基础概念：

| 共享类型 | 提供方 | 使用方 | 用途 |
|---|---|---|---|
| `CompressionLevel` | `create.rs` | 创建流程本身 | 翻译跨算法压缩强度 |
| `CreateFormat` | `create.rs` | `create_archive` | 决定走哪个写入后端 |
| `CreateOptions` | `create.rs` | `create_archive` | 创建任务的全部输入 |
| `CreateResult` | `create.rs` | `create_archive` | 创建完成结果 |
| `ZipMethod` | `create.rs` | `write_zip` | ZIP 压缩方法 |
| `ArchiveFormat` | `types.rs` | `edit.rs` | 判断是否可编辑 |
| `ArchiveEntry` | `types.rs` | `edit.rs` | 根据已有打开档案判断目录、符号链接和文件 |
| `ProgressUpdate` | `types.rs` | `create.rs`、`edit.rs` | 进度事件 |
| `ProgressCallback` | `types.rs` | `create.rs`、`edit.rs` | 上游提供的回调 |
| `EngineError` | `types.rs` | `create.rs`、`edit.rs` | 统一错误 |
| `EngineResult` | `types.rs` | `create.rs`、`edit.rs` | 统一结果 |
| `OpenedArchive` | `types.rs` | `edit.rs` | 访问格式、加密标记和条目索引 |
| `normalize_entry_path` | `types.rs` | `create.rs`、`edit.rs` | 统一条目路径清洗 |
| `system_time_to_unix` | `types.rs` | `create.rs` | TAR.GZ 写入时间 |
| `decode_zip_name` | `read.rs` | `edit.rs` | ZIP 条目的名称解码 |

其中，`ArchiveFormat` 在 `create.rs` 中并未直接使用；`create.rs` 使用的是自己的 `CreateFormat`。真正体现两种格式模型共存的地方在于编辑路径：编辑必须读取已打开归档的 `ArchiveFormat`，而创建则是主动输出指定格式。

```mermaid
classDiagram
    class ArchiveFormat {
        +label()
        +is_tar()
        +is_single_stream()
        +from_path()
        +from_name()
        +detect_file()
    }

    class CreateFormat {
        +label()
        +extension()
        +supports_password()
        +supports_split()
    }

    class CompressionLevel {
        +label()
        -deflate()
        -zstd()
        -lzma2()
        -gzip()
    }

    class ZipMethod {
        +label()
    }

    class ArchiveEntry {
        +index
        +path
        +is_dir
        +size
        +compressed_size
        +modified
        +crc
        +encrypted
        +is_symlink
        +mode
        +name()
        +parent()
        +extension()
    }

    class ProgressUpdate {
        +done
        +total
        +current
        +files_done
        +files_total
    }

    class CreateOptions {
        +sources
        +dest
        +format
        +level
        +zip_method
        +password
        +split_bytes
        +include_hidden
        +exclude_junk
    }

    class ZipEdits {
        +removals
        +renames
        +add_sources
        +add_prefix
    }

    class EditResult {
        +files
        +added
        +removed
        +renamed
        +warnings
        +path
    }

    CreateOptions --> CreateFormat
    CreateOptions --> CompressionLevel
    CreateOptions --> ZipMethod
    ZipEdits --> ProgressUpdate
    EditResult --> ProgressUpdate
    ArchiveEntry --> ArchiveFormat
```

**图示来源**
- [src/engine/types.rs:12-61](file://src/engine/types.rs#L12-L61)
- [src/engine/types.rs:155-205](file://src/engine/types.rs#L155-L205)
- [src/engine/create.rs:15-155](file://src/engine/create.rs#L15-L155)
- [src/engine/edit.rs:19-35](file://src/engine/edit.rs#L19-L35)

**章节来源**
- [src/engine/mod.rs:6-27](file://src/engine/mod.rs#L6-L27)
- [src/engine/types.rs:12-61](file://src/engine/types.rs#L12-L61)
- [src/engine/types.rs:155-205](file://src/engine/types.rs#L155-L205)

## 应用程序调用路径

`app.rs` 是调用引擎的具体场景层。当前版本中，编辑入口已经明确接入；创建入口的导出链也已就绪，可由上层业务组装 `CreateOptions` 调用。

### 编辑 ZIP

编辑前先调用 `tab.editable()`，检查三个条件：

1. 栈中只有一个级别。
2. 格式为 ZIP。
3. 未加密且非分卷。

不可编辑时立即显示「此压缩包暂不支持编辑」，不进入写入流程。可编辑时才会运行作业并调用 `engine::save_zip_edits`，成功后重新打开归档、重建 Tab 状态，并将增删改数量反馈给用户。

```mermaid
flowchart TD
    Start(["触发编辑"]) --> CheckEditable{"是否满足编辑条件"}
    CheckEditable -->|否| ShowWarning["提示暂不支持编辑"]
    CheckEditable -->|是| RunJob["运行编辑任务"]
    RunJob --> Save["engine::save_zip_edits"]
    Save --> Ok{"是否成功"}
    Ok -->|否| ShowError["提示保存失败"]
    Ok -->|是| Reopen["重新打开目标 ZIP"]
    Reopen --> Rebuild["重建 Tab 状态"]
    Rebuild --> Toast["显示添加、删除、重命名统计"]
    Toast --> End(["完成"])
```

**图示来源**
- [src/app.rs:2645-2775](file://src/app.rs#L2645-L2775)

删除按钮还经过 `confirm_delete` 二次确认，统计出受影响条目数后通过 `ConfirmAction::DeleteEntries` 构造 `ZipEdits { removals, ..Default::default() }`，再交给 `start_edit_job`。这体现了 UI 层把确认对话框与 `ZipEdits` 构造分离的结构。

**章节来源**
- [src/app.rs:2645-2775](file://src/app.rs#L2645-L2775)
- [src/app.rs:2780-2860](file://src/app.rs#L2780-L2860)

### 新建压缩包

新建流程尚未由 `app.rs` 的现有调用点直接组织，但 `CreateOptions`、`CreateFormat`、`CompressionLevel`、`ZipMethod` 与 `create_archive` 均已通过 `mod.rs` 公开，调用者应按以下约定组装：

1. 把界面选择的文件和目录放入 `sources`，目标归档放入 `dest`。
2. 根据输出后缀选择 `CreateFormat`。
3. 根据用户选择选择 `CompressionLevel` 和 `ZipMethod`。
4. 仅在 `CreateFormat::Zip` 或 `CreateFormat::SevenZ` 且用户填写了密码时设置 `password`。
5. 仅在 ZIP / 7Z 场景下设置 `split_bytes`。
6. 启动后台任务，将闭包传给 `engine::create_archive`，在回调中更新进度槽。
7. 完成后根据 `CreateResult.part_count` 区分单包与分卷展示；遇到 `EngineError::Cancelled` 静默忽略，其它错误展示「创建失败」。

这样可以把界面层与具体写入后端彻底解耦。

**章节来源**
- [src/engine/mod.rs:10-12](file://src/engine/mod.rs#L10-L12)
- [src/engine/create.rs:118-155](file://src/engine/create.rs#L118-L155)
- [src/engine/create.rs:744-828](file://src/engine/create.rs#L744-L828)

## 端到端调用示例

以下示例以步骤形式说明，不再展开具体代码实现。

### 示例一：新建 ZIP 压缩包

1. 界面弹出创建对话框。
2. 用户选择：
   - 格式为 ZIP。
   - 压缩方法为 Deflate 或 Zstandard。
   - 压缩级别为标准。
   - 可选密码。
   - 包含或不包含隐藏文件。
3. 应用层将对话框输入转换为 `CreateOptions`：
   - `sources` 填入选中的文件和文件夹。
   - `dest` 为目标 zip 路径。
   - `format` 设为 `CreateFormat::Zip`。
   - `level` 映射为用户选择的压缩级别。
   - `zip_method` 映射为用户选择的 ZIP 压缩方法。
   - `password` 仅在格式支持密码且密码不为空时设置。
4. 应用层调用 `create_archive`，并通过闭包接收 `ProgressUpdate`。
5. 引擎计算计划、扫描目录、写入条目、报告进度。
6. 完成后应用层显示文件数、目录数及总大小，如有警告则一并提示。

**章节来源**
- [src/engine/create.rs:118-155](file://src/engine/create.rs#L118-L155)
- [src/engine/create.rs:300-438](file://src/engine/create.rs#L300-L438)
- [src/engine/create.rs:470-545](file://src/engine/create.rs#L470-L545)
- [src/engine/create.rs:744-828](file://src/engine/create.rs#L744-L828)

### 示例二：向 ZIP 追加文件并重命名、删除条目

1. 当前 Tab 必须是单层 ZIP，并且未加密、非分卷。
2. 用户选中若干条目并执行删除；或选中一条目重命名为新路径；或在界面中选择追加文件。
3. 应用层构造 `ZipEdits`：
   - `removals` 放入要删除的路径。
   - `renames` 放入「旧路径 → 新路径」对。
   - `add_sources` 放入追加文件路径。
   - `add_prefix` 为追加前缀。
4. 应用层调用 `save_zip_edits`。
5. 引擎先检查 `ArchiveFormat::Zip` 和非加密，再通过临时 ZIP 逐项复制原始条目，跳过删除项，必要时重命名，最后追加新文件。
6. 成功后用目标路径重新打开归档，刷新 Tab，并显示「添加 N 个、删除 M 个、重命名 K 个」的提示信息。

**章节来源**
- [src/engine/edit.rs:19-35](file://src/engine/edit.rs#L19-L35)
- [src/engine/edit.rs:205-332](file://src/engine/edit.rs#L205-L332)
- [src/app.rs:2645-2775](file://src/app.rs#L2645-L2775)

## 依赖关系分析

创建和编辑模块的直接依赖如下：

```mermaid
graph LR
    Types["types.rs"]
    Create["create.rs"]
    Edit["edit.rs"]
    Mod["mod.rs"]
    App["app.rs"]
    Cargo["Cargo.toml"]

    Create --> Types
    Edit --> Types
    Edit -->|"使用名称解码"| Types
    Mod --> Create
    Mod --> Edit
    App --> Mod
    Create -->|"zip、sevenz-rust2、tar、flate2"| Cargo
    Edit -->|"zip"| Cargo
```

**图示来源**
- [src/engine/create.rs:8-14](file://src/engine/create.rs#L8-L14)
- [src/engine/edit.rs:9-16](file://src/engine/edit.rs#L9-L16)
- [src/engine/mod.rs:5-27](file://src/engine/mod.rs#L5-L27)
- [Cargo.toml:10-35](file://Cargo.toml#L10-L35)

外部压缩库集中在 `Cargo.toml` 中声明：

- `zip`：ZIP 读写的核心，启用了 AES 加密、bzip2、deflate、time、zstd、lzma、xz。
- `sevenz-rust2`：7Z 读写，启用了压缩、AES 256、bzip2、zstd。
- `tar`、`flate2`、`bzip2`、`xz2`、`zstd`：TAR 和多类流式压缩。
- `tempfile`：创建安全临时文件。
- `walkdir`：安全扫描目录。
- `thiserror`：错误定义辅助。

**章节来源**
- [Cargo.toml:10-35](file://Cargo.toml#L10-L35)

## 性能与体积特性

可以从实现中观察到以下性能与设计取舍：

| 项目 | 实现特征 | 影响 |
|---|---|---|
| 进度频率 | 约 40 毫秒阈值 | 降低 UI 回调压力，但大型任务仍能保持流畅更新时间 |
| 读取缓冲 | ZIP、7Z 与 TAR.GZ 使用固定缓冲区复制 | 平衡内存与 IO 吞吐量 |
| 条目去重 | 计划阶段使用名称集合 | 避免重复条目增加归档体积 |
| 目录扫描节流 | 每扫描一定数量就上报一次进度 | 目录多时减少进度抖动 |
| 路径规范化 | `normalize_entry_path` 在多个环节使用 | 降低无效条目，减少冗余路径带来的体积增长 |
| ZIP 原始复制 | 重命名时尽量复用原始条目 | 降低额外解析开销 |
| 临时文件原子替换 | 先在临时文件中写完后持久化 | 降低损坏风险，但编辑大 ZIP 时需要额外磁盘空间 |
| 压缩级别映射 | 统一 `CompressionLevel` 转成各算法参数 | 让用户体验一致，但极端级别在不同算法下并不等价 |
| 分卷切割 | 预分配 1 MB 缓冲并按目标块大小扇出 | 避免一次性读取整个中间产物 |

值得注意的是，编辑 ZIP 时先写出整个新 ZIP 再替换原文件，这对大文件或慢磁盘会有明显时间成本。因此该流程不适合频繁对小批量内容进行反复原地修改。

**章节来源**
- [src/engine/create.rs:140-234](file://src/engine/create.rs#L140-L234)
- [src/engine/create.rs:470-545](file://src/engine/create.rs#L470-L545)
- [src/engine/create.rs:691-743](file://src/engine/create.rs#L691-L743)
- [src/engine/edit.rs:240-332](file://src/engine/edit.rs#L240-L332)

## 常见问题与错误处理策略

### 加密 ZIP 不能编辑

当 `archive.encrypted` 为真时，`save_zip_edits` 直接返回错误。应用层收到错误后会显示「保存压缩包失败」，而不是尝试二次写入或自行解密。正确做法是提示用户先用支持的方式解密，或在能够解密的场景下重新打开并保存为未加密版本。

`replace_zip_entry` 也会在遇到加密条目时返回「加密 ZIP 不支持原位编辑」，因此无论是整体重写还是原位替换，加密 ZIP 都需要先解锁。

**章节来源**
- [src/engine/edit.rs:205-240](file://src/engine/edit.rs#L205-L240)
- [src/engine/edit.rs:400-420](file://src/engine/edit.rs#L400-L420)
- [src/app.rs:2645-2775](file://src/app.rs#L2645-L2775)

### 非 ZIP 无法编辑

只有 `ArchiveFormat::Zip` 才允许调用编辑流程。对于 7Z、RAR、ISO 等其他归档，即使上层 UI 误入编辑逻辑，`save_zip_edits` 也会拒绝。应用层的 `editable()` 可以在更靠上位置提前阻止。

**章节来源**
- [src/engine/edit.rs:235-242](file://src/engine/edit.rs#L235-L242)
- [src/app.rs:2645-2775](file://src/app.rs#L2645-L2775)

### 分卷 ZIP 不可编辑

Tab 的 `editable()` 还排除了分卷归档。原因是在编辑时必须有一个物理 ZIP 文件作为单一输入源，分卷 ZIP 不满足该条件。

**章节来源**
- [src/app.rs:130-170](file://src/app.rs#L130-L170)

### 创建过程中的取消

`create_archive` 相关的计划收集、目录遍历、条目写入均检查取消标志。`ProgressReader` 和 `copy_stream` 在读取时检测到取消也会中断读取。应用层将 `EngineError::Cancelled` 视为用户主动取消，不做错误提示。

**章节来源**
- [src/engine/create.rs:300-438](file://src/engine/create.rs#L300-L438)
- [src/engine/create.rs:201-234](file://src/engine/create.rs#L201-L234)
- [src/engine/create.rs:470-625](file://src/engine/create.rs#L470-L625)
- [src/engine/create.rs:691-743](file://src/engine/create.rs#L691-L743)

### 失败时的用户提示风格

| 阶段 | 错误表现 |
|---|---|
| 创建成功但存在警告 | 成功提示中包含警告条数 |
| 创建失败 | 「创建失败」加上引擎错误信息 |
| 编辑成功 | 显示新增、删除、重命名数量和结果路径 |
| 编辑失败 | 「保存压缩包失败」加上引擎错误信息 |
| 用户取消 | 不显示错误 |
| 不可编辑 | 显示「此压缩包暂不支持编辑」 |
| 非 ZIP 编辑 | 返回「只有 ZIP 压缩包支持编辑」 |
| 加密 ZIP 编辑 | 返回「加密 ZIP 暂不支持直接编辑，请先解密」 |
| 原位编辑 | 返回「此压缩包不支持原位编辑」 |

**章节来源**
- [src/engine/edit.rs:205-240](file://src/engine/edit.rs#L205-L240)
- [src/engine/edit.rs:334-449](file://src/engine/edit.rs#L334-L449)
- [src/app.rs:2645-2775](file://src/app.rs#L2645-L2775)

### 无法读取或扫描失败

创建和编辑都会因文件不存在、权限不足、符号链接、路径非法等原因记录警告或返回错误。创建路径倾向于收集更多警告而不立即中断，以便用户在一次创建中看到全部问题；编辑路径则在某些无法恢复的错误处提前返回。

**章节来源**
- [src/engine/create.rs:300-438](file://src/engine/create.rs#L300-L438)
- [src/engine/edit.rs:205-240](file://src/engine/edit.rs#L205-L240)

## 总结

`src/engine/create.rs` 和 `src/engine/edit.rs` 分别承担了「从零创建」和「基于 ZIP 增量修改」的职责。两者的共同点包括：

- 使用 `types.rs` 提供的通用类型传递进度、错误和归档信息。
- 使用计划结构统一处理文件、目录、路径清洗和去重。
- 使用节流进度机制与原子临时文件降低 UI 压力和数据风险。
- 通过 `EngineError` 区分取消、IO 错误和业务提示。

关键差异在于：

- 创建模块支持三种归档格式，并根据 `CreateFormat`、`ZipMethod`、`CompressionLevel` 选择不同的写入后端；对 ZIP 还可选择 deflate、store 与 zstd，对 7Z 选择 lzma2 或无压缩。
- 编辑模块仅面向 ZIP，且明确拒绝加密和非分卷之外的受限场景，以保证只读-重写模式的完整性；同时还提供 `replace_zip_entry` 做细粒度的原位替换。
- 应用层负责把 UI 动作转换为 `CreateOptions` 和 `ZipEdits`，并统一处理成功、取消和失败的提示。

对于使用者来说，最简单可靠的实践顺序是：

1. 创建时选择合适的格式、方法、级别和密码。
2. 编辑前先确认目标确实是未加密且非分卷的 ZIP。
3. 如果需要修改已加密 ZIP，应先获得可编辑的未加密副本。
4. 对大 ZIP 尽量避免多次重复编辑，必要时重新打包更可靠。
5. 对失败和警告采用提示聚合，不要仅依赖最后一次错误信息。
6. 对同一文件内的精确覆盖，优先考虑 `replace_zip_entry` 的原位路径，避免全量重建。