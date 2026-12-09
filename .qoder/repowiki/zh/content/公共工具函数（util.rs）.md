# 公共工具函数（util.rs）

<cite>
**本文档引用的文件**
- [src/util.rs](file://src/util.rs)
- [src/ui.rs](file://src/ui.rs)
- [src/app.rs](file://src/app.rs)
- [src/engine/mod.rs](file://src/engine/mod.rs)
- [Cargo.toml](file://Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构与职责定位](#项目结构与职责定位)
3. [公共工具函数清单](#公共工具函数清单)
4. [架构依赖关系](#架构依赖关系)
5. [核心实现分析](#核心实现分析)
6. [在各模块中的复用方式](#在各模块中的复用方式)
7. [扩展图标分类的规则](#扩展图标分类的规则)
8. [性能与设计注意事项](#性能与设计注意事项)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 简介

`src/util.rs` 是 ZipBox 项目的纯工具函数库。它不持有应用状态，也不参与 UI 组件构建；它的职责是把“格式数据”“匹配规则”“路径生成逻辑”等可复用行为集中到单一位置，供界面层、应用逻辑层和归档引擎模块共同消费。

这份文档重点说明以下内容：

- `format_size`、`format_ratio`、`format_date` 的格式化语义。
- `file_visual_for` 如何处理文件夹和 30+ 扩展名映射。
- `unique_file`、`unique_dir` 的不重名生成策略。
- `archive_stem` 如何去掉归档后缀。
- `ui.rs`、`app.rs`、`engine` 模块为何需要依赖这一层。
- 其他模块如何安全复用这些函数。
- 新增扩展名图标分类时应遵循的顺序规则。

## 项目结构与职责定位

从模块结构看，当前源码根下共有以下相关位置：

| 文件 | 角色 | 是否直接依赖 util |
|---|---|---:|
| `src/main.rs` | 程序入口 | 未在本节引用 |
| `src/app.rs` | Tab、选中项、排序、批量操作等应用逻辑 | 是 |
| `src/ui.rs` | GPUI 界面元素与列表显示 | 是 |
| `src/engine/mod.rs` | 引擎导出契约，不直接包含 util | 否 |
| `src/settings.rs` | 设置相关逻辑 | 未在本节引用 |
| `src/theme.rs` | 主题调色板 | 未在本节引用 |
| `src/util.rs` | 无状态的字符串、颜色、路径、压缩比与归档名称工具 | 被上层使用 |

```mermaid
graph TB
    Main["程序入口"] --> App["app.rs<br/>应用状态与业务动作"]
    Main --> Ui["ui.rs<br/>界面呈现"]
    Main --> Engine["engine 模块<br/>归档读取与创建"]
    App --> Util["util.rs<br/>通用工具"]
    Ui --> Util
    App --> Engine
    Ui --> Engine
```

**图表来源**

- [src/util.rs:1-20](file://src/util.rs#L1-L20)
- [src/ui.rs:1-20](file://src/ui.rs#L1-L20)
- [src/app.rs:1-20](file://src/app.rs#L1-L20)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)

设计上的关键点是：`app.rs` 与 `ui.rs` 都需要把二进制大小、压缩比、修改时间、归档原始文件名和唯一路径生成成人类可读形式。如果把这些逻辑分散到界面文件和表格渲染代码中，会导致多个模块各自实现相同的日期判断、文件大小取舍或去重命名算法。把它们收敛到 `util.rs`，可以统一表现行为并降低维护成本。

**本节来源**

- [src/util.rs:1-20](file://src/util.rs#L1-L20)
- [src/ui.rs:1-20](file://src/ui.rs#L1-L20)
- [src/app.rs:1-20](file://src/app.rs#L1-L20)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)

## 公共工具函数清单

下表给出 `util.rs` 中与本次文档目标相关的公开函数及其用途。

| 函数 | 输入 | 输出 | 主要用途 |
|---|---|---|---|
| `format_size` | `bytes: u64` | `String` | 把字节数转换为 B/KB/MB/GB/TB 的人类可读字符串 |
| `format_size_opt` | `Option<u64>` | `String` | 为可选大小提供默认值 `—` |
| `format_count` | `n: usize` | `String` | 给数字按每三位插入空格 |
| `format_ratio` | `uncompressed: u64`, `compressed: u64` | `String` | 计算并以百分比展示压缩效果 |
| `format_date` | `timestamp: Option<i64>` | `String` | 按今天、昨天、今年或更早生成本地化日期 |
| `format_date_full` | `timestamp: Option<i64>` | `String` | 输出完整年-月-日 时:分:秒 |
| `color` | `rgb_value: u32`, `alpha: f32` | `Hsla` | 构造带透明度的 HSL 色值 |
| `file_visual_for` | `path`, `is_dir`, `accent`, `accent_soft` | `FileVisual` | 生成图标、前景色、背景色和中文标签 |
| `archive_stem` | `&Path` | `String` | 去掉归档后缀得到归档名称基名 |
| `unique_dir` | `&Path` | `PathBuf` | 生成不存在的新目录路径 |
| `unique_file` | `&Path` | `PathBuf` | 生成不存在的新文件路径 |
| `default_archive_dest` | `sources`, `extension` | `PathBuf` | 生成默认归档目标路径 |
| `replace_extension` | `&Path`, `extension` | `PathBuf` | 替换扩展名并保持归档基名一致 |
| `glob_or_contains` | `haystack`, `query` | `bool` | 支持简单通配符的文件名搜索匹配 |
| `reveal_in_file_manager` | `&Path` | `()` | 在操作系统文件管理器中高亮路径 |
| `open_in_file_manager` | `&Path` | `()` | 打开文件所在目录 |
| `cache_safe_name` | `&str` | `String` | 生成安全的缓存文件名 |
| `supported_formats_text` | — | `&'static str` | 返回支持的归档格式文本 |
| `copy_recursive` | `src`, `dest`, `progress`, `cancel` | `std::io::Result<()>` | 递归复制目录并提供取消与进度回调 |
| `path_size` | `&Path` | `u64` | 递归计算本地目录总大小 |

其中与本次文档目标最密切的是：`format_size`、`format_ratio`、`format_date`、`file_visual_for`、`unique_file`、`unique_dir` 和 `archive_stem`。

**本节来源**

- [src/util.rs:1-388](file://src/util.rs#L1-L388)

## 架构依赖关系

`ui.rs` 通过 `crate::util::*` 导入所有公开工具；`app.rs` 同样使用相同的方式导入。`engine` 模块本身只通过 `engine/types.rs`、`create.rs`、`edit.rs`、`extract.rs`、`read.rs`、`preview.rs` 暴露归档 API；它没有直接导入 `util.rs`。这个边界很重要：`ui.rs` 和 `app.rs` 是“呈现和决策层”，而 `util.rs` 是“无副作用的工具层”。

```mermaid
graph LR
    Util["util.rs<br/>无状态工具"] --> UI["ui.rs<br/>界面列表与预览"]
    Util --> App["app.rs<br/>Tab 与应用逻辑"]
    App --> EngineMod["engine/mod.rs<br/>归档导出契约"]
    UI --> EngineMod
    UI --> Theme["theme.rs<br/>配色"]
    App --> Theme
    App --> Settings["settings.rs<br/>设置"]
    UI --> Settings
```

**图表来源**

- [src/util.rs:1-20](file://src/util.rs#L1-L20)
- [src/ui.rs:1-20](file://src/ui.rs#L1-L20)
- [src/app.rs:1-20](file://src/app.rs#L1-L20)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)

### 为什么由 ui.rs 和 app.rs 共同依赖 util.rs

两个模块的行为高度互补：

1. **显示端**：`ui.rs` 渲染行数据时，必须把 `size`、`compressed`、`modified` 等字段转成用户看得懂的字符串。
2. **行为端**：`app.rs` 负责创建归档、提取归档、覆盖检查和默认目的地生成。它在决定路径时调用 `unique_file`、`unique_dir` 和 `archive_stem`。
3. **引擎端**：`engine` 模块对外暴露 `ArchiveFormat`、`OpenedArchive`、`ArchiveEntry`、`CompressionLevel` 等业务类型。虽然当前 `util.rs` 不被 `engine` 直接 import，但 `app.rs` 会把引擎数据和 `util.rs` 格式化结果组合后再传给 `ui.rs`。

这种分层使 `util.rs` 成为唯一的格式化与基础路径规则中心，避免同一份压缩比或去重逻辑分布在多处。

**本节来源**

- [src/ui.rs:1-30](file://src/ui.rs#L1-L30)
- [src/app.rs:1-30](file://src/app.rs#L1-L30)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)
- [src/util.rs:1-20](file://src/util.rs#L1-L20)

## 核心实现分析

### 文件大小格式化：format_size

`format_size` 以 1024 为进位单位，依次尝试 B、KB、MB、GB、TB。其格式化精度随数值大小变化：

- 0 字节会直接返回 `0 B`。
- 小于 100 的单位用两位小数。
- 达到 100 及以上时使用整数位。
- 落在 10 到 100 之间时使用一位小数。

这保证小文件仍然保留足够小数精度，而大文件不会被不必要的小数位占据 UI 空间。

辅助函数 `format_size_opt` 则处理可选大小的情况：当值为 `None` 时返回占位符 `—`，否则委托 `format_size`。这样调用方不需要在每个界面分支里额外写空值判断。

**本节来源**

- [src/util.rs:13-40](file://src/util.rs#L13-L40)

### 压缩比格式化：format_ratio

`format_ratio(uncompressed, compressed)` 通过以下公式得到比例：

- 比例 = `1 - compressed / uncompressed`。

它有两个保护条件：

1. 若未压缩大小或已压缩大小为 0，返回 `—`，避免除零错误。
2. 若比例小于等于 0.001，返回 `0%`，防止极小比例产生难以阅读的浮点显示。

返回值是以 `%` 结尾的四舍五入百分比字符串。

```mermaid
flowchart TD
    Start["进入 format_ratio"] --> CheckZero{"未压缩或压缩值为 0？"}
    CheckZero -->|"是"| ReturnDash["返回占位符 —"]
    CheckZero -->|"否"| Compute["计算 1 - compressed / uncompressed"]
    Compute --> Small{"比例小于等于 0.001？"}
    Small -->|"是"| ReturnZero["返回 0%"]
    Small -->|"否"| Round["乘以 100 并四舍五入"]
    Round --> AppendPercent["拼接 % 符号"]
    AppendPercent --> End["返回百分比字符串"]
    ReturnDash --> End
    ReturnZero --> End
```

**图表来源**

- [src/util.rs:51-61](file://src/util.rs#L51-L61)

**本节来源**

- [src/util.rs:51-61](file://src/util.rs#L51-L61)

### 日期格式化：format_date

`format_date` 基于 `chrono` 的 `Local` 时区，将 Unix 时间戳转换为本地日历对象，再按相对今天的时间距离选择不同格式：

| 情形 | 显示格式 | 示例语义 |
|---|---|---|
| 时间为空 | `—` | 未知或不可解析的时间 |
| 无法转换为本地时间 | `—` | 超出范围或非法时间戳 |
| 与当天同一天 | 时:分 | 今天的具体时间 |
| 与前一天相邻 | 昨天 + 时:分 | 昨天 |
| 与当年同一年 | 月:日 | 今年内但不今天 |
| 更早年份 | 年:月:日 | 更早的日期 |

此外还定义了 `format_date_full`，用于需要完整年月日的场景，例如元信息面板或导出详情。它同样对空时间返回 `—`。

`format_date` 的关键价值在于减少各处的日期判断分支。`ui.rs` 可以在行视图中用紧凑时间，在详情面板中使用完整时间，而日期比较逻辑只存在于一个位置。

**本节来源**

- [src/util.rs:63-93](file://src/util.rs#L63-L93)
- [Cargo.toml:9-20](file://Cargo.toml#L9-L20)

### 文件视觉映射：file_visual_for

`file_visual_for(path, is_dir, accent, accent_soft)` 返回一个 `FileVisual`，包含：

- `icon`：来自 `gpui_kit::assets::IconName` 的图标名。
- `color`：前景色。
- `background`：透明度较低的背景色。
- `label`：面向用户的中文分类标签。

处理顺序分为三步：

1. **先判目录**。只要 `is_dir` 为真，就直接返回文件夹图标 `Folder`，并使用传入的高光主色 `accent` 作为前景、`accent_soft` 作为背景。
2. **再取扩展名**。使用末尾分割后的最后一段作为扩展名，并转为小写。
3. **最后按模式匹配分类**。

#### 已知分类汇总

| 分类标签 | 主要扩展名 | 图标 | 语义 |
|---|---|---|---|
| 压缩包 | `zip`、`7z`、`rar`、`tar`、`gz`、`bz2`、`xz`、`zst`、`tgz`、`tbz2`、`txz`、`tzst`、`jar`、`apk`、`epub`、`cbz`、`zipx`、`xar`、`pkg`、`iso`、`cab` | 归档 | 常见归档与包格式 |
| 图像 | `png`、`jpg`、`jpeg`、`gif`、`webp`、`bmp`、`ico`、`tif`、`tiff`、`avif`、`heic`、`svg` | 图像 | 图片及矢量图 |
| 视频 | `mp4`、`mov`、`mkv`、`avi`、`webm`、`m4v` | 摄像头 | 视频容器 |
| 音频 | `mp3`、`wav`、`flac`、`aac`、`m4a`、`ogg` | 音乐 | 音频容器 |
| 代码 | `rs`、`py`、`js`、`mjs`、`cjs`、`ts`、`tsx`、`jsx`、`go`、`java`、`kt`、`swift`、`c`、`h`、`cc`、`cpp`、`hpp`、`cs`、`rb`、`php`、`sh`、`zsh`、`bash`、`sql`、`html`、`css`、`scss`、`less`、`vue`、`svelte` | 代码 | 源代码与脚本 |
| 配置 | `json`、`jsonc`、`xml`、`yaml`、`yml`、`toml`、`ini`、`cfg`、`conf`、`plist`、`lock` | 花括号 | 配置文件 |
| 表格 | `csv`、`tsv`、`xls`、`xlsx`、`numbers` | 电子表格 | 表格文件 |
| PDF | `pdf` | 文档 | 独立 PDF 类别 |
| 文本 | `md`、`markdown`、`txt`、`log`、`rtf` | 文本 | 普通文本 |
| 文稿 | `doc`、`docx`、`pages` | 文档 | 文字办公文档 |
| 演示文稿 | `ppt`、`pptx`、`key` | 文档 | 演示类办公文档 |
| 安装包 | `dmg`、`exe`、`msi`、`deb`、`rpm` | 盒子 | 平台安装包 |
| 兜底 | 未匹配任何已知扩展 | 文件 | 未知文件 |

#### 颜色计算逻辑

匹配的三元组 `(icon, hex, label)` 确定后，会通过内部 `color(hex, 1.0)` 得到前景色，并用 `color(hex, 0.13)` 得到浅色背景。这意味着同类文件在列表中既有醒目的图标颜色，也有柔和的背景强调。

```mermaid
flowchart TD
    Start["开始 file_visual_for"] --> IsDir{"是否为目录？"}
    IsDir -->|"是"| Folder["返回 Folder 图标<br/>使用 accent 前景与 accent_soft 背景"]
    IsDir -->|"否"| Ext["取最后一个 . 之后的小写扩展名"]
    Ext --> Match{"按扩展名匹配分类"}
    Match -->|"压缩包"| Archive["归档图标"]
    Match -->|"图像"| Image["图像图标"]
    Match -->|"视频"| Video["视频图标"]
    Match -->|"音频"| Audio["音频图标"]
    Match -->|"代码"| Code["代码图标"]
    Match -->|"配置"| Config["配置图标"]
    Match -->|"表格"| Sheet["表格图标"]
    Match -->|"PDF"| Pdf["PDF 图标"]
    Match -->|"文本"| Text["文本图标"]
    Match -->|"文稿"| Doc["文稿图标"]
    Match -->|"演示文稿"| Slide["演示文稿图标"]
    Match -->|"安装包"| Installer["安装包图标"]
    Match -->|"未匹配"| Unknown["默认文件图标"]
    Archive --> Visual["组装 FileVisual"]
    Image --> Visual
    Video --> Visual
    Audio --> Visual
    Code --> Visual
    Config --> Visual
    Sheet --> Visual
    Pdf --> Visual
    Text --> Visual
    Doc --> Visual
    Slide --> Visual
    Installer --> Visual
    Unknown --> Visual
    Folder --> End(["结束"])
    Visual --> End
```

**图表来源**

- [src/util.rs:95-145](file://src/util.rs#L95-L145)

**本节来源**

- [src/util.rs:95-145](file://src/util.rs#L95-L145)
- [src/util.rs:1-10](file://src/util.rs#L1-L10)

### 归档基本名：archive_stem

`archive_stem` 的目标是从归档文件名中提取不带扩展名的名称，以便后续作为新目标文件名、目录名或副本前缀。它的工作步骤如下：

1. 取出文件名字符串；若为空，使用兜底名称 `Archive`。
2. 若最终扩展名为 `.001`，先去除该后缀。多卷归档的第一卷通常形如 `name.zip.001`，这一步让第二部能正确识别主扩展名。
3. 从较长后缀开始匹配，包括组合归档后缀，例如 `.tar.gz`、`.tar.bz2`、`.tar.xz`、`.tar.zst`、`.tgz`、`.tbz2`、`.txz`、`.tzst`，再到单个归档后缀 `.zip`、`.7z`、`.rar`、`.tar`、`.gz`、`.bz2`、`.xz`、`.zst`、`.001`。
4. 若命中某个后缀，返回截断后的结果；否则返回原始文件名。

由于后缀数组从最长的复合后缀开始检查，`test.tar.gz` 会被正确识别为归档而不是把 `.gz` 误认为唯一后缀。

**本节来源**

- [src/util.rs:146-164](file://src/util.rs#L146-L164)

### 目录去重：unique_dir

`unique_dir(path)` 的行为是：

- 若目标目录不存在，直接返回原路径。
- 若存在，则在父目录下尝试 `原始名称 (2)`、`原始名称 (3)`，直到找到不存在的候选。
- 最大尝试范围为 `2..10_000`。
- 若全部命中，回退到 `原始名称-copy`。

注意这里使用的是 `file_name`，因此即使传入的是完整路径，也只会基于末级目录名生成副本。这对新建解压目录尤其重要。

**本节来源**

- [src/util.rs:166-182](file://src/util.rs#L166-L182)

### 文件去重：unique_file

`unique_file(path)` 的行为是：

- 若目标文件不存在，直接返回原路径。
- 若存在，则在父目录下尝试 `原始文件基名 (2).扩展名`。
- 最大尝试范围为 `2..10_000`。
- 若全部命中，回退到 `原始文件基名-copy.扩展名`。

与目录版本相比，它区分了文件基名和扩展名，因此不会破坏原有扩展名。它还复用了 `archive_stem`，使目标路径生成的默认归档名称保持语义一致。

```mermaid
flowchart TD
    Entry["接收待生成路径"] --> Exists{"文件是否存在？"}
    Exists -->|"否"| ReturnOriginal["返回原路径"]
    Exists -->|"是"| Extract["提取父目录、基名和扩展名"]
    Extract --> Loop{"n 从 2 递增，不超过一万"}
    Loop --> Try["构造 基名(n).扩展名"]
    Try --> Found{"是否存在？"}
    Found -->|"否"| ReturnCandidate["返回候选路径"]
    Found -->|"是"| Incr["n 递增"]
    Incr --> Loop
    Loop -->|"超过上限"| Fallback["返回 基名-copy.扩展名"]
```

**图表来源**

- [src/util.rs:184-201](file://src/util.rs#L184-L201)

**本节来源**

- [src/util.rs:184-201](file://src/util.rs#L184-L201)

## 在各模块中的复用方式

### ui.rs 中的复用

`ui.rs` 在多处渲染归档行、压缩包概览和预览元信息。它典型地使用以下搭配：

- 使用 `format_size` 显示条目总大小。
- 使用 `format_size_opt` 显示压缩体积，缺失时自动显示 `—`。
- 使用 `format_ratio` 计算并显示整体压缩效果。
- 使用 `format_date` 显示最近修改时间的简短形式。
- 使用 `format_date_full` 显示完整的修改时间。
- 使用 `archive_stem` 生成提示性文件名。

这些调用集中在列表视图、压缩包信息面板和编辑预览等界面片段中。

### app.rs 中的复用

`app.rs` 是应用行为层，它不仅显示数据，还决定要创建或写入什么路径。典型用法包括：

- 使用 `unique_file` 为导出目标生成不冲突的路径。
- 使用 `unique_dir` 为解压出的目录生成不冲突的目录名。
- 使用 `archive_stem` 把归档基名传给 `unique_file`。
- 使用 `format_size` 把构建结果中的字节数变成用户可见的统计文案。
- 使用 `format_ratio` 展示压缩包物理大小与总大小的压缩对比。

### engine 模块的间接关系

`engine` 模块通过 `engine/mod.rs` 导出 `ArchiveEntry`、`OpenedArchive`、`ArchiveFormat`、`CompressionLevel` 等类型。当前 `util.rs` 并不被 `engine` 直接导入，而是由 `app.rs` 承担桥接角色：引擎产出结构化数据，`app.rs` 决定写入策略，再交给 `ui.rs` 显示。`Cargo.toml` 中声明的 `chrono` 仅被 `util.rs` 用于时间格式化，这也进一步降低了 `engine` 模块的依赖面。

**本节来源**

- [src/ui.rs:1-20](file://src/ui.rs#L1-L20)
- [src/app.rs:1-20](file://src/app.rs#L1-L20)
- [src/util.rs:1-20](file://src/util.rs#L1-L20)
- [src/engine/mod.rs:1-24](file://src/engine/mod.rs#L1-L24)
- [Cargo.toml:9-20](file://Cargo.toml#L9-L20)

## 扩展图标分类的规则

当需要为新扩展名添加图标分类时，应遵守以下规则，否则可能出现匹配歧义或 UI 标签不一致。

### 匹配顺序规则

1. **优先处理目录。** `is_dir` 永远先于扩展名判断。
2. **扩展名必须小写。** 传入前应统一转小写，因为实现使用 `.to_ascii_lowercase()`。
3. **更具体或更长的分类应在通用分类之前。** 如果某个扩展名既适合“PDF”又适合“文本”，应该在代码中明确属于哪一个，避免同时出现在两类分支中。
4. **新增扩展名时应加入已有分支，而不是无条件落到兜底分支。** 这样可以保持一致的图标、前景色、背景色和中文标签。
5. **新增特殊分组时，应保持 `(icon, hex, label)` 三元组完整。** 三者缺一不可，否则会改变 `FileVisual` 结构的使用约定。
6. **不要在 `file_visual_for` 中直接写跨模块业务状态。** 它是纯可视映射，不应访问 `AppState`、`TabState` 或引擎内部状态。
7. **与 `archive_stem` 和 `unique_*` 无关。** 归档后缀解析与可视分类是两个独立关注点。不要把归档后缀处理放进 `file_visual_for`。

### 建议流程

```mermaid
flowchart TD
    NewExt["收到新扩展名需求"] --> DecideCategory["决定分类归属"]
    DecideCategory --> Specific{"是否已有精准分类？"}
    Specific -->|"是"| AddToExisting["加入对应 match 分支"]
    Specific -->|"否"| CreateGroup{"是否需要全新分组？"}
    CreateGroup -->|"是"| DefineIcon["定义 IconName、hex 和中文标签"]
    DefineIcon --> AddNewBranch["新增 match 分支"]
    CreateGroup -->|"否"| DefaultOnly["添加到现有通用分类"]
    AddToExisting --> VerifyAll["确认箭头、颜色、标签一致"]
    AddNewBranch --> VerifyAll
    DefaultOnly --> VerifyAll
    VerifyAll --> TestPaths["测试目录、空扩展名、未知扩展名三种情况"]
    TestPaths --> Done["完成更新"]
```

[本图为概念流程图，无需源码映射]

## 性能与设计注意事项

`util.rs` 的多数函数运行开销很低，但在高频 UI 场景中仍需要注意调用方式。

| 函数 | 时间复杂度 | 注意点 |
|---|---|---|
| `format_size` | O(日志进位)，常数很小 | 适合高频调用 |
| `format_ratio` | O(1) | 应避免向 `uncompressed` 或 `compressed` 传递明显异常的数据 |
| `format_date` | O(1) 本地时间转换 | 每次都会进行本地日历比较，适合正常列表尺寸 |
| `file_visual_for` | O(1) 匹配数量固定 | 不要在此执行磁盘 IO 或网络请求 |
| `archive_stem` | O(后缀数组长度) | 后缀数组固定且较小，开销可忽略 |
| `unique_dir` | 取决于文件系统查找次数 | 目标路径存在时会逐个探测，极端重复情况下可能循环较多 |
| `unique_file` | 取决于文件系统查找次数 | 同上，最大循环上界为一万 |
| `path_size` | O(目录条目总数) | 递归遍历整棵树；不适合超大目录的频繁实时调用 |
| `copy_recursive` | O(复制数据量) | 支持取消和进度，适合长耗时任务 |

设计上最需要注意的是：**`unique_file` 和 `unique_dir` 都会调用真实文件系统判断路径是否存在**。如果在热点渲染函数中反复调用同一参数，会造成无意义的系统调用。最佳实践是在应用层生成一次候选路径，再传给 UI 显示。

另外，`copy_recursive` 使用 128 KiB 缓冲区、原子取消标志和递归目录遍历，适合外部调用来完成完整拷贝任务。`path_size` 则通过饱和加法防止溢出，对空目录、非目录和不存在路径都做了防御。

**本节来源**

- [src/util.rs:146-201](file://src/util.rs#L146-L201)
- [src/util.rs:330-388](file://src/util.rs#L330-L388)

## 常见问题排查

| 现象 | 可能原因 | 处理方向 |
|---|---|---|
| 压缩比显示 `—` | 未压缩大小或压缩大小为 0 | 检查上游数据是否正确填充 |
| 压缩比显示 `0%` | 压缩后大小接近或未压缩大小 | 这是预期边界行为 |
| 日期显示 `—` | 时间戳为空或本地转换失败 | 检查 `chrono` 的 Unix 时间戳是否为有效值 |
| 文件图标始终为默认文件 | 扩展名未被任何分支匹配 | 将扩展名添加到合适分类 |
| 压缩包图标不匹配 `.tar.gz` | `archive_stem` 或可视分类中未覆盖组合后缀 | 同时核对 `archive_stem` 后缀数组和 `file_visual_for` 扩展名集合 |
| 导出目标仍发生覆盖 | `unique_file` 或 `unique_dir` 未生效 | 确认实际调用的是 `unique_file` 而非原始路径 |
| 大量同名文件导致性能问题 | 去重函数多次探测磁盘 | 在应用层缓存候选路径，避免渲染热路径重复调用 |
| 列表大小显示异常 | `size` 不是真实字节数 | 校验 `OpenedArchive` 或 `ArchiveEntry` 的来源 |

**本节来源**

- [src/util.rs:51-201](file://src/util.rs#L51-L201)

## 结论

`src/util.rs` 承担了 ZipBox 中无状态、可复用工具的职责。它把字节格式化、压缩比格式化、本地日期格式化、文件分类视觉、归档基本名提取和唯一路径生成统一到一处。

对于使用者而言，最重要的三件事是：

1. 显示数据时用 `format_size`、`format_ratio`、`format_date`，保持全局格式化一致。
2. 生成写入路径时用 `unique_file`、`unique_dir` 和 `archive_stem`，避免覆盖并让默认名称语义清晰。
3. 新增图标分类时，必须遵循目录优先、扩展名小写、精确优于通用的匹配顺序，并补齐 `FileVisual` 的三个必要字段。

`ui.rs` 和 `app.rs` 通过共享这一工具层获得了统一的交互体验，而 `engine` 模块则通过类型契约继续专注归档行为。这样的划分减少了循环依赖的可能性，也让新增归档类型或视觉分类的成本保持在较低水平。