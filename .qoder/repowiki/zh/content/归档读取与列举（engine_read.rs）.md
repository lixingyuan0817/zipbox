# 归档读取与列举（engine/read.rs）

<cite>
**本文档引用的文件**   
- [read.rs](file://src/engine/read.rs)
- [types.rs](file://src/engine/types.rs)
- [associations.rs](file://src/associations.rs)
- [Cargo.toml](file://Cargo.toml)
</cite>

## 目录

1. [概述](#概述)
2. [工程结构与关键依赖](#工程结构与关键依赖)
3. [归档扩展名常量（EXTENSIONS）与关联复用](#归档扩展名常量extensions与关联复用)
4. [核心数据结构](#核心数据结构)
5. [源准备：分卷自动拼接](#源准备分卷自动拼接)
6. [格式派发：open_archive 的分发逻辑](#格式派发open_archive-的分发逻辑)
7. [各格式底层 crate 与读取差异](#各格式底层-crate-与读取差异)
8. [ZIP 名称解码与 GB18030 回退策略](#zip-名称解码与-gb18030-回退策略)
9. [错误模型：thiserror 与 EngineError](#错误模型thiserror-与-engineerror)
10. [新增一种归档格式的完整接入步骤](#新增一种归档格式的完整接入步骤)
11. [性能注意事项与内存占用建议](#性能注意事项与内存占用建议)
12. [常见问题排查](#常见问题排查)
13. [总结](#总结)

## 概述

`src/engine/read.rs` 是 ZipBox 归档引擎的“只读枚举层”。它把任意归档文件统一转换为 `OpenedArchive`，供后续预览、提取和编辑使用。其职责可以分为四条主线：

1. **源预处理**：检测以 `.001` 结尾的 RAR 等分卷压缩包，并把相邻分卷顺序拼成一个临时文件。
2. **格式检测与分发**：通过 `ArchiveFormat::from_path` 与 `detect_file` 确定格式，再调用对应 `list_*` 函数完成条目列举。
3. **条目标准化**：安全路径校验、时间转换、压缩大小与模式位整理，形成统一的 `ArchiveEntry` 视图。
4. **错误向上收敛**：所有底层 crate 错误最终映射为 `EngineError`，由上层统一提示密码、取消、格式不支持等信息。

该模块不执行数据解压，仅负责“打开并列出内容”，因此实现重点在于健壮性、路径安全性以及格式适配的清晰边界。

## 工程结构与关键依赖

`read.rs` 位于 `src/engine/` 子模块中，通过 `mod.rs` 作为引擎公共接口暴露 `prepare_source`、`open_archive` 等方法。

| 职责 | 定义位置 | 说明 |
|---|---|---|
| 公开入口 | `read.rs` | `prepare_source`、`open_archive` |
| 内部列表结构 | `read.rs` | `ListedArchive` |
| 各格式列举函数 | `read.rs` | `list_zip`、`list_7z`、`list_rar`、`list_iso`、`list_cab`、`list_xar`、`list_tar`、`list_single` |
| TAR 流构造器 | `read.rs` | `open_tar_stream` |
| ISO 节点收集器 | `read.rs` | `iso_nodes`、`iso_collect_dir` |
| XAR 路径解码器 | `read.rs` | `decode_xar_path`、`decode_xar_component` |
| ZIP 名称解码器 | `read.rs` | `decode_zip_name` |
| 进度回调类型 | `types.rs` | `ProgressCallback`、`ProgressUpdate` |
| 格式枚举与嗅探 | `types.rs` | `ArchiveFormat`、`sniff_format`、`from_name`、`from_path`、`detect_file` |
| 错误类型 | `types.rs` | `EngineError`、`EngineResult` |
| 开放档案句柄 | `types.rs` | `OpenedArchive`、`ArchiveEntry` |
| 底层 crate | `Cargo.toml` | zip、sevenz-rust2、unrar、iso9660_simple、cab、apple-xar、tar、编码相关依赖 |

```mermaid
graph TB
    Read["engine/read.rs"] --> Types["engine/types.rs"]
    Read --> DepZip["zip crate"]
    Read --> DepSevenZ["sevenz-rust2 crate"]
    Read --> DepUnrar["unrar crate"]
    Read --> DepIso["iso9660_simple crate"]
    Read --> DepCab["cab crate"]
    Read --> DepXar["apple-xar crate"]
    Read --> DepTar["tar crate"]
    Types --> ThisError["thiserror"]
    Types --> Tempfile["tempfile"]
    Read --> EncodingRs["encoding_rs / chardetng"]
    Assoc["associations.rs"] --> ExtConst["EXTENSIONS 常量"]
    ExtConst --> Assoc["ShellExtraction::supports 验证"]
```

**图表来源**       
- [read.rs:1-20](file://src/engine/read.rs#L1-L20)
- [types.rs:1-30](file://src/engine/types.rs#L1-L30)
- [associations.rs:1-3](file://src/associations.rs#L1-L3)

**本节来源**
- [read.rs:1-20](file://src/engine/read.rs#L1-L20)
- [types.rs:1-30](file://src/engine/types.rs#L1-L30)
- [associations.rs:1-3](file://src/associations.rs#L1-L3)
- [Cargo.toml:1-45](file://Cargo.toml#L1-L45)

## 归档扩展名常量（EXTENSIONS）与关联复用

除引擎侧基于魔数与后缀的 `ArchiveFormat` 之外，`src/associations.rs` 还维护了一个面向 Shell 集成与右键菜单解包的扩展名白名单常量：

```rust
pub(crate) const EXTENSIONS: &[&str] =
    &["zip", "7z", "rar", "tar", "tgz", "gz", "bz2", "xz", "zst"];
```

这个数组与 `engine/read.rs` 中的读取能力存在明确分工：

- `archive_format.read.rs` 侧：负责“打开并列出”已存在的归档文件，通过 `ArchiveFormat::from_path` / `detect_file` 判定 ZIP、7Z、RAR、ISO、CAB、XAR、TAR 及 GZIP/BZIP2/XZ/ZSTD 单流格式；
- `associations.rs` 侧：`ShellExtraction::supports(path)` 使用 `EXTENSIONS` 判断一个普通文件是否支持“Shell 一键解压”，匹配时对扩展名做 `eq_ignore_ascii_case` 不区分大小写比较。

两者共同覆盖的归档后缀集合如下表所示：

| 扩展名 | 在 `engine/read.rs` 中被识别 | 在 `extensions.rs` `EXTENSIONS` 中 | 用途 |
|---|---|---|---|
| `zip` | `ArchiveFormat::Zip`（含 jar/apk/epub/cbz/docx 等） | ✅ | 打开列举 + Shell 解压 |
| `7z` | `ArchiveFormat::SevenZ` | ✅ | 打开列举 + Shell 解压 |
| `rar` | `ArchiveFormat::Rar`（含 r00/r01/.part.rar） | ✅ | 打开列举 + Shell 解压 |
| `tar` | `ArchiveFormat::Tar` | ✅ | 打开列举 + Shell 解压 |
| `tgz` | `ArchiveFormat::TarGz` | ✅ | 打开列举 + Shell 解压 |
| `gz` | `ArchiveFormat::Gzip` | ✅ | 打开列举 + Shell 解压 |
| `bz2` | `ArchiveFormat::Bzip2` | ✅ | 打开列举 + Shell 解压 |
| `xz` | `ArchiveFormat::Xz` | ✅ | 打开列举 + Shell 解压 |
| `zst` | `ArchiveFormat::Zstd` | ✅ | 打开列举 + Shell 解压 |
| `iso` | `ArchiveFormat::Iso` | ❌ | 仅打开列举 |
| `cab` | `ArchiveFormat::Cab` | ❌ | 仅打开列举 |
| `xar` / `pkg` | `ArchiveFormat::Xar` | ❌ | 仅打开列举 |
| `jar`、`apk`、`epub`、`cbz`、`docx`、`xlsx`、`pptx`、`odt`、`ods`、`odp`、`pages`、`numbers`、`key` | `ArchiveFormat::Zip` | ❌ | 仅打开列举 |

这意味着：**新增一种归档格式时，如果它既需要被引擎读取，也需要支持系统 Shell 的一键解包，就必须在两处同时注册**。`EXTENSIONS` 当前不包含 ISO、CAB、XAR 等格式，因为这些容器不适合直接交给系统 Shell 解包，也不适合以“单流压缩”语义进行快速解压。

```mermaid
flowchart LR
    File["用户文件"] --> Supports{"ShellExtraction::supports"}
    Supports -->|否| Rejected["拒绝 Shell 解包"]
    Supports -->|是| Open["prepare_source + open_archive"]
    Open --> FormatDetect{"ArchiveFormat::from_path<br/>or detect_file"}
    FormatDetect -->|"无法识别"| Unsupported["返回 UnsupportedFormat"]
    FormatDetect -->|"可识别"| Listed["list_* 列举条目"]
    Listed --> UI["界面展示"]
```

**图表来源**       
- [associations.rs:1-3](file://src/associations.rs#L1-L3)
- [associations.rs:33-43](file://src/associations.rs#L33-L43)
- [types.rs:96-127](file://src/engine/types.rs#L96-L127)
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)

**本节来源**
- [associations.rs:1-3](file://src/associations.rs#L1-L3)
- [associations.rs:33-43](file://src/associations.rs#L33-L43)
- [types.rs:96-127](file://src/engine/types.rs#L96-L127)
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)

## 核心数据结构

### PreparedSource：已准备的读取源

`PreparedSource` 表示 `prepare_source` 完成后的物理读取源。

| 字段 | 类型 | 含义 |
|---|---|---|
| `physical_path` | `PathBuf` | 真正被格式识别和读取的文件路径 |
| `is_split` | `bool` | 是否为自动合并出的分卷临时文件 |
| `temp` | `Option<Arc<TempDir>>` | 若存在临时目录，则持有所有权；否则为 `None` |

`open_archive` 返回的 `OpenedArchive` 会再次包含 `is_split` 和 `temp`，使上层能够感知“当前物理文件是临时拼接产物”并决定是否清理。

### OpenedArchive：已打开归档的统一视图

| 字段 | 含义 |
|---|---|
| `format` | 归档格式 |
| `physical_path` | 底层实际打开的物理路径 |
| `display_path` | 用户最初传入的显示路径 |
| `display_name` | 用于界面展示的原始文件名 |
| `entries` | 标准化的条目集合 |
| `encrypted` | 是否至少存在一个加密条目 |
| `encrypted_headers` | 头部是否加密（多数列举器默认无此能力） |
| `is_split` | 是否来自分卷临时文件 |
| `physical_size` | 物理文件大小 |
| `total_size` | 非目录条目的未压缩总大小 |
| `warnings` | 列举过程中跳过或异常的信息 |
| `temp` | 临时目录句柄，便于生命周期结束后释放 |

`OpenedArchive` 还提供 `file_count`、`dir_count` 和 `entry_by_path` 等轻量查询方法。

### ArchiveEntry：单一条目信息

| 字段 | 含义 |
|---|---|
| `index` | 在列举结果中的位置 |
| `path` | 已规范化、经过安全检查的路径 |
| `is_dir` | 是否目录 |
| `size` | 未压缩字节数 |
| `compressed_size` | 压缩后字节数，部分格式不可用 |
| `modified` | Unix 秒时间戳，可能为 `None` |
| `crc` | CRC 值，部分格式不可用 |
| `encrypted` | 条目是否加密 |
| `is_symlink` | 是否为符号链接或硬链接 |
| `mode` | Unix 权限位，部分格式不可用 |

**本节来源**
- [read.rs:15-25](file://src/engine/read.rs#L15-L25)
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)
- [types.rs:185-232](file://src/engine/types.rs#L185-L232)
- [types.rs:234-241](file://src/engine/types.rs#L234-L241)

## 源准备：分卷自动拼接

`prepare_source` 是唯一负责“输入路径到可读物理路径”的前置函数。它的工作流程如下：

1. 获取文件名字符串；
2. 如果小写后缀为 `.001`，则视为分卷起点；
3. 从末尾剥离 `.001`，得到基础名；
4. 按 `基础名.001`、`.002`、`.003` 的顺序搜索同目录文件；
5. 只要不存在下一个序号就停止收集；
6. 若未发现任何分卷，返回 `EngineError::message("找不到分卷文件")`；
7. 创建 `tempfile` 临时目录；
8. 以基础名为目标文件依次 `std::io::copy` 合并所有片段；
9. 调用 `sync_all` 后返回 `is_split = true` 的源；
10. 非 `.001` 情况直接返回原路径，`is_split = false`。

注意 `strip_volume_suffix` 也在 `detect_file` 中调用了同样的逻辑，即即使没有 `.001` 后缀，带 `.rNNN` 命名的 RAR 分卷也会被还原为基础名后再交由 `ArchiveFormat::from_name` 处理。

```mermaid
flowchart TD
    Start(["prepare_source"]) --> GetName["读取文件名并转为小写字符串"]
    GetName --> CheckSuffix{"后缀为 .001？"}
    CheckSuffix -->|否| ReturnOriginal["返回原路径<br/>is_split = false"]
    CheckSuffix -->|是| ExtractBase["剥离 .001 得到基础名"]
    ExtractBase --> ScanParts["按 .001..n 递增扫描同级文件"]
    ScanParts --> HasParts{"找到至少一个分卷？"}
    HasParts -->|否| ErrNoPart["返回 找不到分卷文件 错误"]
    HasParts -->|是| CreateTemp["创建临时目录"]
    CreateTemp --> MergeParts["顺序复制分卷到临时文件"]
    MergeParts --> Sync["调用 sync_all"]
    Sync --> ReturnSplit["返回 is_split = true 的源"]
```

**图表来源**       
- [read.rs:27-64](file://src/engine/read.rs#L27-L64)

需要注意的关键点：

- 扫描顺序严格依赖数字递增，无法正确处理命名不符合 `基础名.NNN` 规则的第三方分卷；
- 若基础名本身不含后缀，则临时文件也不会带扩展名，后续 `ArchiveFormat::from_path` 会退回到 `detect_file`；
- 合并过程逐块拷贝，不会一次性把整个分卷序列加载进堆；
- 临时目录由 `Arc<TempDir>` 保存，`OpenedArchive` 持有它，确保归档对象销毁后临时文件被释放。

**本节来源**
- [read.rs:27-64](file://src/engine/read.rs#L27-L64)
- [types.rs:129-135](file://src/engine/types.rs#L129-L135)
- [types.rs:200-232](file://src/engine/types.rs#L200-L232)

## 格式派发：open_archive 的分发逻辑

`open_archive` 是整个只读引擎的主调度点。它的行为可分为四步：

1. **准备源**：调用 `prepare_source`。
2. **确定格式**：优先使用原始路径判断，失败再用物理路径嗅探。
3. **构造基础信息**：获取物理文件大小和显示名称。
4. **根据格式调用对应 `list_*`**。

格式匹配采用分支守卫方式：

- 精确匹配 `Zip`、`SevenZ`、`Rar`、`Iso`、`Cab`、`Xar`；
- 通过 `f.is_tar()` 判定 TAR 及各类压包组合；
- 通过 `f.is_single_stream()` 判定 GZIP、BZIP2、XZ、ZSTD 单流格式；
- 其余均返回 `UnsupportedFormat`。

TAR 和单流格式会把 `progress` 或 `display_name` 传给下游，以便 UI 更新或推断单个文件名称。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Reader as "open_archive"
    participant Prep as "prepare_source"
    participant Format as "ArchiveFormat"
    participant List as "list_* 分发"
    participant Result as "OpenedArchive"

    Caller->>Reader: "打开归档路径和密码"
    Reader->>Prep: "准备物理源"
    Prep-->>Reader: "PreparedSource"
    Reader->>Format: "from_path(path)"
    Format-->>Reader: "可选格式"
    Reader->>Format: "detect_file(物理路径)"
    Format-->>Reader: "格式或 None"
    Reader->>List: "按 format 选择 list_*"
    List-->>Reader: "ListedArchive"
    Reader->>Result: "计算总量并组装"
    Result-->>Caller: "已打开归档句柄"
```

**图表来源**       
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)
- [types.rs:44-113](file://src/engine/types.rs#L44-L113)

**本节来源**
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)
- [types.rs:44-113](file://src/engine/types.rs#L44-L113)

## 各格式底层 crate 与读取差异

下表汇总各格式在 `read.rs` 中的实现位置、底层 crate、密码支持、时间来源与压缩大小可用性。

| 格式 | 列表函数 | 底层 crate | 密码参数 | 时间来源 | 压缩大小可用 |
|---|---|---|---|---|---|
| ZIP | `list_zip` | `zip` | 未透传密码 | `zip::DateTime` 转 Unix | 可用 |
| 7Z | `list_7z` | `sevenz-rust2` | 支持 | NTFS 时间 | 按需可用 |
| RAR | `list_rar` | `unrar` | 支持 | DOS 时间 | 不可用 |
| ISO | `list_iso` | `iso9660_simple` | 不支持 | ISO9660 时间 | 不可用 |
| CAB | `list_cab` | `cab` | 不支持 | 不可用 | 不可用 |
| XAR | `list_xar` | `apple-xar` | 不支持 | RFC3333 字符串 | 数据头长度 |
| TAR | `list_tar` | `tar` + 解压 crate | 不支持 | mtime | 不可用 |
| 单流 | `list_single` | 无归档 crate | 不适用 | 文件系统时间 | 压缩大小为文件长度 |

ZIP 通过 `ZipArchive::new` 打开文件，并循环索引遍历。每条记录的原始名称通过 `name_raw` 获取，再由 `decode_zip_name` 进行 UTF-8 → GB18030 回退。同时调用 `normalize_entry_path` 过滤 `..`、空段、`\0` 等不安全输入。

7Z 构建 `sevenz_rust2::Password` 并创建 `ArchiveReader`。它对 `PasswordRequired`、`MaybeBadPassword` 等错误做显式映射，并根据 `has_stream` 决定压缩大小。Anti-item 会被跳过。

RAR 使用 `unrar::Archive::with_password` 或 `new`，然后 `open_for_listing()`。分卷条目通过 `header.is_split_before()` 排除，未解析的 header 直接返回错误。

ISO 封装 `File` 为 `IsoFileDevice`，实现 `iso9660_simple::Read`，并通过 `open_iso` 构造 `ISO9660`。目录递归采集时使用 `visited` 防环和 `depth > 96` 深度保护。

CAB 通过 `cab::Cabinet::new` 依次枚举 folder 与 file entry。

XAR 通过 `apple_xar::reader::XarReader` 读取元数据，并对每个路径组件尝试 Base64 解码。如果 Base64 能还原出非 ASCII 文本，则保留解码结果，否则回退原始名。

TAR 使用 `open_tar_stream` 按 `ArchiveFormat` 选择 `flate2::GzDecoder`、`bzip2::BzDecoder`、`xz2::XzDecoder` 或 `zstd` 解码层，再交给 `tar::Archive`。单流格式则不需要解压层。

单流格式把自身当作“只有一个文件的归档”，并使用 `single_stream_name` 去除常见后缀来构造名称。GZIP 还尝试读取文件末尾 4 字节 LE u32，以获得可能的未压缩大小。

```mermaid
graph TB
    Open["open_archive"] --> Zip["list_zip"]
    Open --> SevenZ["list_7z"]
    Open --> Rar["list_rar"]
    Open --> Iso["list_iso"]
    Open --> Cab["list_cab"]
    Open --> Xar["list_xar"]
    Open --> Tar["list_tar"]
    Open --> Single["list_single"]
    Tar --> TarDecode["open_tar_stream"]
```

**图表来源**       
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)
- [read.rs:140-196](file://src/engine/read.rs#L140-L196)
- [read.rs:207-282](file://src/engine/read.rs#L207-L282)
- [read.rs:283-348](file://src/engine/read.rs#L283-L348)
- [read.rs:350-440](file://src/engine/read.rs#L350-L440)
- [read.rs:441-562](file://src/engine/read.rs#L441-L562)
- [read.rs:563-618](file://src/engine/read.rs#L563-L618)
- [read.rs:619-698](file://src/engine/read.rs#L619-L698)
- [read.rs:699-746](file://src/engine/read.rs#L699-L746)

**本节来源**
- [read.rs:140-196](file://src/engine/read.rs#L140-L196)
- [read.rs:207-282](file://src/engine/read.rs#L207-L282)
- [read.rs:283-348](file://src/engine/read.rs#L283-L348)
- [read.rs:350-440](file://src/engine/read.rs#L350-L440)
- [read.rs:441-562](file://src/engine/read.rs#L441-L562)
- [read.rs:563-618](file://src/engine/read.rs#L563-L618)
- [read.rs:619-698](file://src/engine/read.rs#L619-L698)
- [read.rs:699-746](file://src/engine/read.rs#L699-L746)
- [Cargo.toml:15-45](file://Cargo.toml#L15-L45)

## ZIP 名称解码与 GB18030 回退策略

ZIP 中的文件名既可能是 UTF-8，也可能是 GBK/GB2312/GB18030 等旧 Windows 中文代码页。`decode_zip_name` 提供三级回退：

1. **首选 UTF-8**：若 `std::str::from_utf8` 成功且非空，直接返回。
2. **次选 GB18030**：用 `encoding_rs::GB18030.decode` 解码。只有没有解码错误且结果包含中日韩字符时才采纳。CJK 判定由 `is_cjk_char` 覆盖 CJK 统一表意文字、兼容汉字、假名与韩文音节区段。
3. **第三选择回退名**：若 ZIP 通用标记中保留了可读 ASCII 名，则使用该值。
4. **最终兜底**：使用 `String::from_utf8_lossy` 替换非法字节。

这一设计避免对纯 ASCII 或非中文二进制文件误判为 GB18030；同时也允许 `chardetng` 在更复杂场景下复用同一项目中的检测能力。当前 ZIP 解码直接使用 `encoding_rs::GB18030`；`chardetng` 位于依赖图中，可在未来扩展更多多字节语言的回退启发策略。

```mermaid
flowchart TD
    Start(["decode_zip_name"]) --> TryUtf8{"UTF-8 可解析且非空？"}
    TryUtf8 -->|是| ReturnUtf8["返回 UTF-8 名称"]
    TryUtf8 -->|否| DecodeGb["使用 GB18030 解码"]
    DecodeGb --> CheckErrors{"无解码错误？"}
    CheckErrors -->|否| FallbackName["尝试回退 ASCII 名称"]
    CheckErrors -->|是| CheckCjk{"是否包含中日韩字符？"}
    CheckCjk -->|是| ReturnGb["返回 GB18030 解码结果"]
    CheckCjk -->|否| FallbackName
    FallbackName --> HaveFallback{"是否存在回退名？"}
    HaveFallback -->|是| ReturnFallback["返回回退名"]
    HaveFallback -->|否| Lossy["使用 from_utf8_lossy 生成名称"]
    ReturnUtf8 --> End(["结束"])
    ReturnGb --> End
    ReturnFallback --> End
    Lossy --> End
```

**图表来源**       
- [read.rs:119-139](file://src/engine/read.rs#L119-L139)

**本节来源**
- [read.rs:119-139](file://src/engine/read.rs#L119-L139)
- [Cargo.toml:30-33](file://Cargo.toml#L30-L33)

## 错误模型：thiserror 与 EngineError

所有底层 IO 与库错误最终收敛到 `EngineError`，这是一个基于 `thiserror` 的枚举。

| 变体 | 用途 |
|---|---|
| `PasswordRequired` | 需要密码但未提供 |
| `WrongPassword` | 密码错误 |
| `Cancelled` | 操作已取消 |
| `UnsupportedFormat` | 格式无法识别 |
| `Message(String)` | 带上下文的可读错误 |
| `Io(std::io::Error)` | 标准 IO 错误自动转换 |

典型映射示例：

- `list_7z` 把 `PasswordRequired`、`MaybeBadPassword` 分别转为明确密码提示；
- `map_rar_error` 把 `MissingPassword` 与 `BadPassword` 映射到两个密码变体，其他错误包装为 `Message`；
- ZIP、CAB、XAR、TAR 等使用 `EngineError::message(format!(...))` 携带 crate 原始错误信息；
- `thiserror` 的 `#[from] std::io::Error` 使 `File::open`、`seek`、`read_exact` 等直接通过 `?` 传播。

```mermaid
classDiagram
    class EngineError {
        +PasswordRequired
        +WrongPassword
        +Cancelled
        +UnsupportedFormat
        +Message(String)
        +Io(io::Error)
        +message(msg)
    }

    class ListedArchive {
        +entries : Vec<ArchiveEntry>
        +encrypted : bool
        +encrypted_headers : bool
        +warnings : Vec<String>
    }

    class OpenedArchive {
        +format
        +physical_path
        +display_path
        +display_name
        +entries
        +encrypted
        +total_size
        +warnings
        +temp
    }

    class ArchiveFormat {
        +from_path(path)
        +from_name(name)
        +detect_file(path)
        +label()
        +is_tar()
        +is_single_stream()
    }

    EngineError --> OpenedArchive : "由 open_archive 返回失败时使用"
    EngineError --> ListedArchive : "由各 list_* 函数返回失败时使用"
    OpenedArchive --> ArchiveFormat : "记录格式"
```

**图表来源**       
- [types.rs:243-306](file://src/engine/types.rs#L243-L306)
- [types.rs:44-113](file://src/engine/types.rs#L44-L113)
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)

**本节来源**
- [types.rs:243-306](file://src/engine/types.rs#L243-L306)
- [read.rs:207-282](file://src/engine/read.rs#L207-L282)
- [read.rs:350-440](file://src/engine/read.rs#L350-L440)

## 新增一种归档格式的完整接入步骤

新增格式必须修改三处：枚举、分发、读取函数。推荐顺序如下。

### 第一步：扩展 `ArchiveFormat` 与扩展名规则

在 `ArchiveFormat` 中添加新变体，并补充 `label` 显示名称。若可通过后缀识别，则在 `from_name` 中加入条件；若需要签名探测，则在 `sniff_format` 中加入魔数判断。必要时扩展 `is_tar` 或 `is_single_stream`，否则保持默认分支即可。

当前已有模式包括：

- 后缀识别，如 ZIP、7Z、RAR、ISO、CAB、XAR、GZIP、BZIP2、XZ、ZSTD；
- 组合后缀识别，如 `.tar.gz`、`.tar.bz2`、`.tar.xz`、`.tar.zst`；
- 魔数嗅探，如 ZIP、7Z、RAR、CAB、XAR、ISO、GZIP、BZIP2、XZ、ZSTD、TAR。

如果该格式还需要参与系统 Shell 的一键解包，请额外在 `associations.rs` 的 `EXTENSIONS` 中追加其扩展名；否则它只能用于“打开并列举”，无法出现在右键菜单的解压选项中。

### 第二步：在 `open_archive` 的匹配分支中注册分发

在 `match format` 中添加针对新格式的分支，并在需要时调用新的 `list_newformat`。如果新格式属于 TAR 族或单流类，也可考虑复用现有守卫；但大多数新格式应独立分支，以保证错误语义与控制流清晰。

### 第三步：实现 `list_newformat` 并返回 `ListedArchive`

新增函数应当：

1. 打开文件；
2. 建立格式特有 reader；
3. 遍历条目；
4. 对所有路径调用 `normalize_entry_path`，失败写入 `warnings` 并跳过；
5. 收集 `ArchiveEntry`；
6. 维护 `encrypted`、`warnings` 和 `encrypted_headers`；
7. 将格式相关错误映射为 `EngineError`；
8. 返回 `ListedArchive`。

若该格式需要密码，则把 `password: Option<&str>` 加入函数签名，并在分发处传递。若需要进度回调，参考 `list_tar` 的模式加入 `ProgressCallback`。

```mermaid
flowchart TD
    NewFormat["新增归档格式"] --> AddVariant["在 ArchiveFormat 添加变体"]
    AddVariant --> NameRule["在 from_name 加入扩展名规则"]
    NameRule --> DetectRule["在 sniff_format 加入魔数嗅探"]
    DetectRule --> MatchBranch["在 open_archive 添加分发分支"]
    MatchBranch --> OptionalExt["是否需要 Shell 解包？"]
    OptionalExt -->|是| AddExt["在 EXTENSIONS 添加扩展名"]
    OptionalExt -->|否| SkipExt["保持不变"]
    AddExt --> ListFn["实现 list_newformat"]
    SkipExt --> ListFn
    ListFn --> Normalize["规范化路径并收集警告"]
    Normalize --> MapError["映射 Error 为 EngineError"]
    MapError --> ReturnList["返回 ListedArchive"]
    ReturnList --> UseEntry["构造 ArchiveEntry"]
    UseEntry --> Done["完成接入"]
```

**图表来源**       
- [types.rs:7-113](file://src/engine/types.rs#L7-L113)
- [types.rs:115-183](file://src/engine/types.rs#L115-L183)
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)
- [read.rs:140-196](file://src/engine/read.rs#L140-L196)
- [associations.rs:1-3](file://src/associations.rs#L1-L3)

### 接入清单

| 改动位置 | 具体任务 | 风险提醒 |
|---|---|---|
| `ArchiveFormat` | 新增枚举变体 | 保持 `label`、`from_name`、`sniff_format` 一致 |
| `from_name` | 增加扩展名匹配 | 注意优先级与大小写处理 |
| `sniff_format` | 加入魔数前缀检查 | 避免误判较小或截断文件 |
| `open_archive` | 新增 `match` 分支 | 不要遗漏 `progress` 或 `password` 参数 |
| `list_newformat` | 实现读取函数 | 始终调用 `normalize_entry_path` |
| 错误处理 | 映射为 `EngineError` | 区分“需要密码”“密码错误”和普通错误 |
| `associations.rs`（可选） | 追加 `EXTENSIONS` | 仅当需要 Shell 一键解包时才加入 |

**本节来源**
- [types.rs:7-113](file://src/engine/types.rs#L7-L113)
- [types.rs:115-183](file://src/engine/types.rs#L115-L183)
- [read.rs:66-103](file://src/engine/read.rs#L66-L103)
- [read.rs:140-196](file://src/engine/read.rs#L140-L196)
- [associations.rs:1-3](file://src/associations.rs#L1-L3)

## 性能注意事项与内存占用建议

### 分卷合并

- `prepare_source` 使用 `std::io::copy` 流式合并，不会一次性把所有分卷读入内存；
- 临时文件总大小等于所有分卷之和，磁盘空间必须足够；
- `sync_all` 强制落盘，合并完成后 CPU 与 IO 会有短暂峰值；
- 大体积 RAR 分卷建议在 SSD 或高性能存储上打开，避免 UI 卡顿；
- 由于 `temp` 保存在 `OpenedArchive` 中，归档对象必须在 GUI 线程生命周期内合理释放，以免临时目录延迟删除；
- 不建议对超大分卷重复多次 `open_archive`，每次都会重新创建临时文件和重新扫描所有分卷。

### 列举阶段

- ZIP、7Z、RAR、TAR、ISO、CAB、XAR 都通过遍历元数据完成列举，不触发文件主体解压；
- XAR 的 `files()` 调用可能读取较多元数据，应结合前端分页或取消回调；
- ISO 使用 `visited` 集合防止环路，并以 `depth > 96` 限制递归深度；
- TAR 通过 `open_tar_stream` 按需选择解压层，未使用的压缩 crate 不会承担开销；
- 单流格式只做头部检查与元信息估算，开销最低。

### 时间与路径处理

- 多种时间码转换发生在遍历循环中，应尽量提前避免对无效条目重复转换；
- `normalize_entry_path` 每次分配新 `Vec`，在极深路径结构中应考虑上限保护；
- `decode_zip_name` 对每条 ZIP 条目执行 UTF-8 与 GB18030 双重检测，批量大列表时会产生一定 CPU 消耗。

### 建议

| 场景 | 建议 |
|---|---|
| 分卷大于 10 GB | 保证足够临时磁盘空间并避免并发打开多个同类归档 |
| 大目录 ZIP | 减少 UI 同步频率，分批更新列表 |
| ISO 镜像 | 利用已实现的深度与环路保护，但避免无限扫描损坏镜像 |
| 大量失败条目 | 优先使用 `warnings` 展示，而不是中断全部列举 |
| 高内存限制环境 | 关闭并行预览功能，只在真正展开目录时请求条目内容 |

[本节属于通用性能指导，不直接分析具体代码行，故不提供来源标注]

## 常见问题排查

### 遇到“找不到分卷文件”

该错误来自 `prepare_source` 发现基础名但没有连续 `.001` 至 `.NNN` 文件。可能原因：

- 分卷文件名未按固定数字编号；
- 中间缺失某个序号；
- 文件不在同一目录；
- 文件名大小写或扩展名不一致。

解决方案：重命名为统一命名，或先把首个分卷重命名为不带 `.001` 后缀后再打开。

### 7Z 提示“需要密码”

`list_7z` 会把 `sevenz_rust2::Error::PasswordRequired` 映射为 `EngineError::PasswordRequired`。若在密码为空时遇到此错误，应向上层请求密码并重试。

### 7Z 提示“密码错误”

当密码不为空且底层报告可能是错误密码时，会返回 `WrongPassword`。此时不应继续尝试解压，而应向用户明确提示密码不正确。

### RAR 条目读取中途失败

`list_rar` 会对失败的 header 直接返回错误，因此该错误会向上传播而非记录到 `warnings`。若只想记录警告，应在上游改为捕获个别条目错误；当前实现在 RAR 列举中采用的是严格失败策略。

### ISO 内容为空

`list_iso` 会在结果为空时写入警告：“ISO 镜像为空或没有可读取的 ISO9660 文件系统”。这通常意味着文件不是标准 ISO9660 镜像，或被裁剪、损坏。

### ZIP 中文名称乱码

`decode_zip_name` 仅在 UTF-8 失败后才尝试 GB18030，并要求结果包含中日韩字符。对于非中文的多字节编码，回退名会被丢弃，最终使用 `from_utf8_lossy` 替换非法字节。若出现问号，请确认源 ZIP 确实使用 GB18030/GBK 编码而非自定义私有代码页。

### 某格式可以列举但不能右键解压

检查该扩展名是否在 `associations.rs` 的 `EXTENSIONS` 中。ISO、CAB、XAR 等容器格式有意未加入该列表，因为它们不适合由系统 Shell 直接解包；ZIP、7Z、RAR、tar 系列（含 tgz）、gz/bz2/xz/zst 单流压缩才支持右键一键解压。

**本节来源**
- [read.rs:27-64](file://src/engine/read.rs#L27-L64)
- [read.rs:119-139](file://src/engine/read.rs#L119-L139)
- [read.rs:207-282](file://src/engine/read.rs#L207-L282)
- [read.rs:350-440](file://src/engine/read.rs#L350-L440)
- [read.rs:518-562](file://src/engine/read.rs#L518-L562)
- [read.rs:619-698](file://src/engine/read.rs#L619-L698)
- [associations.rs:1-3](file://src/associations.rs#L1-L3)

## 总结

`src/engine/read.rs` 通过四层抽象实现了安全的归档只读列举：

1. `prepare_source` 把符合 `基础名.NNN` 约定的分卷自动合并为临时文件，并用 `Arc<TempDir>` 管理生命周期；
2. `open_archive` 依据 `ArchiveFormat` 的后缀规则与魔数嗅探完成格式判定，并严格派发至八个格式专用 `list_*` 函数；
3. `decode_zip_name` 在 UTF-8 失败后尝试 GB18030，并附加中日韩字符白名单与 ASCII 回退名机制；
4. 所有错误经由 `thiserror` 的 `EngineError` 统一传播，使上层无需关心不同 crate 的原生错误形式。

归档识别体系分为两条互补链路：`archive_format.read.rs` 的 `ArchiveFormat` 负责“能否打开并列举”，`associations.rs` 的 `EXTENSIONS` 常量负责“能否交给 Shell 一键解压”。两者共享 zip、7z、rar、tar、tgz、gz、bz2、xz、zst 这些主流后缀，而 ISO、CAB、XAR 仅停留在引擎侧。

新增格式需在三处保持一致：枚举定义、扩展名或魔数识别、分发分支与读取函数；若还需支持右键解压，则额外维护 `EXTENSIONS`。性能方面应避免重复合并分卷、控制深度与路径分配，并充分利用“列举不解压”的设计优势，配合进度回调提升大型归档的交互体验。