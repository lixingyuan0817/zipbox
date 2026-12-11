# 公共工具函数（util.rs）

<cite>
**本文引用的文件**
- [src/util.rs](file://src/util.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

`src/util.rs` 是 zipbox 的公共工具层，为引擎、UI 和打包流程提供跨模块复用的辅助能力。它同时负责三类职责：

- **格式化和视觉映射**：包括字节大小、数量、压缩比、相对日期等字符串格式化，以及根据路径扩展名推导图标与颜色。
- **文件系统交互**：通过操作系统命令或 `open` 打开、显示目标路径，并生成不冲突的新目录名称。
- **文本匹配与高亮**：实现 glob 风格查询、统一小写匹配，并提供非 ASCII 安全的高亮区间计算，使 UI 能够基于原始 UTF-8 字节边界绘制匹配片段。

本次文档重点说明新增的高亮查询能力，尤其是 `search_highlight_ranges` 的分词、偏移映射和重叠合并语义，同时梳理 `glob_match`、`glob_or_contains`、`reveal_in_file_manager`、`open_in_file_manager`、`cache_safe_name` 与 `supported_formats_text` 的行为契约。

## 项目结构

该工具文件以自由函数为主，并通过 `pub` 与 `pub(crate)` 暴露不同可见性。其组织方式如下：

- 顶部引入操作符范围类型、路径类型、时间处理类型和 GPUI Kit 的颜色/图标类型。
- 中上部提供面向渲染层的格式化、图标选择、归档文件名去后缀、唯一目录名生成等功能。
- 中部提供 glob 风格匹配，包括公开接口和内部匹配器。
- 后部提供搜索高亮计算、文件管理器交互、缓存安全名称转换和受支持格式文案。
- 底部测试模块验证高亮结果对原始 UTF-8 边界的尊重。

```mermaid
flowchart TB
    A["src/util.rs"] --> B["格式化输出<br/>文件大小/数量/比例/日期"]
    A --> C["文件视觉映射<br/>图标与颜色"]
    A --> D["路径与归档名工具<br/>archive_stem/unique_dir"]
    A --> E["Glob 匹配<br/>glob_or_contains/glob_match"]
    A --> F["搜索高亮<br/>search_highlight_ranges"]
    A --> G["文件系统交互<br/>reveal_in_file_manager/open_in_file_manager"]
    A --> H["缓存与安全名称<br/>cache_safe_name"]
    A --> I["格式化文案<br/>supported_formats_text"]
```

本小节仅描述模块内组织，不涉及具体外部源码行为。

## 核心组件

以下六个公共能力构成当前工具的对外面：

| 函数 | 主要用途 | 关键行为 |
|---|---|---|
| `glob_or_contains` | 统一 glob 与子串查询入口 | 空查询恒返回真；包含 `*` 或 `?` 时走 `glob_match`，否则小写后进行 `contains` 判断。 |
| `glob_match` | 小型状态机实现单通量 glob | 支持 `*` 和 `?`，忽略末尾多余星号，按字节逐字符推进。 |
| `search_highlight_ranges` | 将低用小写查询拆分为多个关键词，返回可映射回原始 UTF-8 字节区间的集合 | 先收集所有匹配区间，再在非 ASCII 分支中构建偏移表，最后合并相邻重叠区间。 |
| `reveal_in_file_manager` | 调用系统命令在文件管理器中高亮显示 | macOS、Windows 与非 macOS Unix 三套分支。 |
| `open_in_file_manager` | 调用平台 `open` 打开文件或所在目录 | 目录直接打开，文件定位到父路径。 |
| `cache_safe_name` | 把任意字符串转换为较短的文件安全键 | 保留 ASCII 字母数字和 `.`、`-`、`_`、空格，其他字符替换为下划线，最多取前 120 个字符，空结果回退为 `item`。 |
| `supported_formats_text` | 提供用户可见的归档格式列表 | 返回静态常量字符串。 |

其中 `glob_match` 被标记为模块内可见，仅由 `glob_or_contains` 使用；`search_highlight_ranges` 同样保持 `pub(crate)`，专为高层 UI 组件提供高亮区间。

**本节来源**
- [src/util.rs:1-20](file://src/util.rs#L1-L20)
- [src/util.rs:150-230](file://src/util.rs#L150-L230)
- [src/util.rs:231-305](file://src/util.rs#L231-L305)
- [src/util.rs:306-324](file://src/util.rs#L306-L324)

## 架构总览

工具层没有独立守护进程或服务总线，它以同步纯函数和薄平台调用形式被上层消费：

```mermaid
flowchart LR
    Subgraph["应用层"]
        Engine["引擎与预览"]
        Ui["UI 组件"]
    end

    Util["src/util.rs"]

    OS["操作系统命令"]
    OpenCrate["open 平台调用"]
    Theme["主题颜色系统"]
    Time["本地时区时间"]

    Engine --> Util
    Ui --> Util
    Util --> OS
    Util --> OpenCrate
    Util --> Theme
    Util --> Time
```

图中的工具层承担两类副作用边界：

- 纯函数：`glob_or_contains`、`glob_match`、`format_size`、`format_count`、`format_ratio`、`format_date`、`file_visual_for`、`archive_stem`、`unique_dir`、`cache_safe_name`、`supported_formats_text`、`search_highlight_ranges`。
- 外部副作用：`reveal_in_file_manager` 调用系统命令，`open_in_file_manager` 调用 `open` crate。

需要特别说明的是，`file_visual_for` 会读取主题颜色系统，而 `search_highlight_ranges` 只产生区间数据，实际高亮渲染由调用方完成。

**图表来源**
- [src/util.rs:120-215](file://src/util.rs#L120-L215)
- [src/util.rs:231-290](file://src/util.rs#L231-L290)
- [src/util.rs:291-324](file://src/util.rs#L291-L324)

## 详细组件分析

### glob 匹配：glob_or_contains 与 glob_match

`glob_or_contains` 首先把原文和查询全部转成小写，从而让后续比较对用户友好且无需区分大小写。空查询表示“总是匹配”，因此立即返回 `true`。当查询中包含 `*` 或 `?` 时，调用 `glob_match`；否则退化为普通子串查找。

`glob_match` 是一个原地状态机，按 `haystack` 和 `pattern` 的双指针向前推进，并用 `star` 记录最近一次遇到 `*` 的位置，用 `mark` 记住回溯起点。其行为要点如下：

- `?` 等价于任意单个字符。
- `*` 可以匹配零个或多个任意字节。
- 如果 `*` 之后没有其他模式字符，则末尾连续星号会被跳过。
- 循环结束后只要模式已耗尽就视为匹配成功。

这种实现避免递归回溯开销，适合短模式与小文本；但它是字节级操作，因此大小写归一化必须在进入之前由 `glob_or_contains` 完成。

```mermaid
flowchart TD
    Start(["进入 glob_match"]) --> Loop{"是否还有待处理文本"}
    Loop -->|否| CheckPattern{"模式是否已完全匹配"}
    CheckPattern -->|是| Match["返回匹配成功"]
    CheckPattern -->|否| NoMatch["返回不匹配"]
    Loop -->|是| Case1{"当前模式字符是?<br/>还是等于当前文本字节"}
    Case1 -->|是| Advance["同时推进模式与文本指针"]
    Advance --> Loop
    Case1 -->|否| Case2{"当前模式字符是?*"}
    Case2 -->|是| RecordStar["保存当前模式索引<br/>更新回溯位置"]
    RecordStar --> StarAdvance["模式右移，尝试下一个字符"]
    StarAdvance --> Loop
    Case2 -->|否| Backtrack{"是否有记忆过?*"}
    Backtrack -->|是| TryBacktrack["恢复旧模式位置<br/>推进回溯位置"]
    TryBacktrack --> Loop
    Backtrack -->|否| NoMatch
```

**图表来源**
- [src/util.rs:150-200](file://src/util.rs#L150-L200)

**本节来源**
- [src/util.rs:150-200](file://src/util.rs#L150-L200)

### 搜索高亮区间：search_highlight_ranges

`search_highlight_ranges` 的核心目标是回答一个问题：在一个可能包含非 ASCII 字符的原始 UTF-8 文本中，哪些字节区间应当被高亮显示？返回值中的每个 `Range<usize>` 都直接作用于原始 `text`。

整体流程可分为四个阶段：

1. **参数校验**：低用小写查询为空时返回空集合。
2. **分词**：以 `*` 和 `?` 分割查询，过滤掉空片段，得到独立术语列表。
3. **原始匹配**：对全文进行统一小写转换，再用 `match_indices` 查找每个术语，把所有 `(start, matched_len)` 转为原始小写文本上的起始与结束区间。
4. **偏移映射与重叠合并**：若原文不是纯 ASCII，则根据原始字符边界建立偏移表，将小写文本区间映射回原始 UTF-8 字节区间；随后按起始位置排序，并将相交或相邻的重叠区间合并为最短的非重叠区间序列。

下图展示该函数的决策路径：

```mermaid
flowchart TD
    Entry(["输入原始文本与低用小写查询"]) --> Empty{"查询是否为空"}
    Empty -->|是| ReturnEmpty["返回空区间列表"]
    Empty -->|否| ToLower["生成全文的小写副本"]
    ToLower --> Split["按星号和问号拆分术语"]
    Split --> Filter["移除空术语"]
    Filter --> MatchIndices["对每个术语执行小写文本匹配"]
    MatchIndices --> Collect["收集所有匹配区间"]
    Collect --> Sort{"是否存在匹配区间"}
    Sort -->|否| ReturnEmpty
    Sort -->|是| SortRanges["按起始索引排序"]
    SortRanges --> IsAscii{"文本是否包含非 ASCII"}
    IsAscii -->|否| SkipMapping["直接使用已排序区间"]
    IsAscii -->|是| BuildOffsets["基于 char_indices 构建<br/>原始字节到小写偏移映射"]
    BuildOffsets --> MapRanges["把小写区间映射回原始 UTF-8 字节区间"]
    SkipMapping --> Merge["合并相交区间"]
    MapRanges --> Merge
    Merge --> Output(["返回最终高亮区间"])
```

**图表来源**
- [src/util.rs:201-260](file://src/util.rs#L201-L260)

#### 分词规则

查询按 `*` 和 `?` 拆分，例如 `*i*txt` 会分别产生 `i` 与 `txt`。每个术语都会单独参与 `match_indices` 查找，因此多个术语之间是“并集”关系而非顺序匹配。空片段会被忽略，这避免了空字符串误判为全局命中。

#### 偏移映射策略

ASCII 快速路径非常关键：当整个文本不包含非 ASCII 字符时，代码不会构建额外映射表，而是直接使用小写文本中的字节索引。由于 ASCII 上下文的每个字节都是完整字符，这些索引可以直接用于原始字符串切片。

对于包含非 ASCII 字符的情况，函数沿原始文本遍历字符，累计每个字符转小写后的 UTF-8 字节长度，从而形成“原始起始字节 → 小写字节偏移”的有序表。匹配区间端点使用二分插入点从偏移表中反查原始字节边界，保证结果切分落在完整字符之上，而不是切割码点中间。

#### 重叠区间合并

区间在进入合并阶段前已按起始索引稳定排序。对于每个新区间，如果它与上一个高亮区间的末尾重合，则把上一个区间的结束位置扩展到二者最大值。这意味着多个术语或小写转换产生的相邻匹配会被合并为一个连续高亮段，从而减少渲染片段数量。

#### 单元测试覆盖的 UTF-8 边界行为

测试用例 `search_highlights_use_original_utf8_boundaries` 使用包含拉丁大写字母 i 带分音符号的文本，并以 `*i*txt` 作为查询。测试断言提取出的原始文本片段依次对应：

- 第一个匹配来自含变音符号的 i。
- 第二个匹配来自大写 i。
- 第三个匹配来自结尾的大写 TXT。

该用例验证了两点：

1. 小写查询能在非 ASCII 文本上正确命中相同语义字符。
2. 返回的字节区间能按原始 UTF-8 切分出完整字符，而不在多字节编码中间截断。

需要注意的是，该用例验证的是区间对原始文本切分的正确性；是否把首尾多个片段合并为更少段落取决于各术语之间的实际偏移关系。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Util as "search_highlight_ranges"
    participant Lower as "小写副本"
    participant Matcher as "match_indices"
    participant Offset as "偏移表构造"
    participant Merge as "区间合并"

    Caller->>Util: "提交原始文本与低用小写查询"
    Util->>Lower: "生成全文小写副本"
    Util->>Matcher: "按拆分术语查找所有匹配"
    Matcher-->>Util: "返回小写文本上的区间"
    alt 文本含非 ASCII
        Util->>Offset: "按 char_indices 累积每字符小写长度"
        Offset-->>Util: "提供原始字节与小写偏移的映射"
        Util->>Util: "把小写区间映射回原始字节区间"
    else 纯 ASCII
        Util->>Util: "直接使用小写索引"
    end
    Util->>Merge: "排序并按起点合并重叠区间"
    Merge-->>Caller: "返回可用于原始 UTF-8 切片的高亮区间"
```

**图表来源**
- [src/util.rs:201-260](file://src/util.rs#L201-L260)

**本节来源**
- [src/util.rs:201-260](file://src/util.rs#L201-L260)
- [src/util.rs:306-324](file://src/util.rs#L306-L324)

### 文件管理器交互：reveal_in_file_manager 与 open_in_file_manager

`reveal_in_file_manager` 针对三个平台分别调用系统命令：

| 平台 | 命令策略 |
|---|---|
| macOS | 调用 `open -R` 显示所选文件。 |
| Windows | 调用 `explorer /select,<path>` 在资源管理器中高亮显示该文件。 |
| 非 macOS Unix | 取出父路径并调用 `xdg-open`。 |

若路径没有有效父节点，Unix 分支会退化为原路径本身。Windows 分支使用 `/select,` 前缀拼接路径显示值，因此应配合具有合法路径值的参数调用。

`open_in_file_manager` 则更简洁：

- 如果目标是目录，直接打开该目录。
- 如果目标是文件，定位到父目录。
- 最终交由 `open::that` 发起平台默认打开行为。

两处调用都以丢弃错误的方式启动外部进程，这适合“尽力而为”的用户体验；真正失败时不会向调用栈抛出异常。

```mermaid
flowchart TD
    Input["接收路径"] --> Type{"路径是目录?"}
    Type -->|是| RevealOrOpen["reveal 打开目标"]
    Type -->|否| Parent["取父路径"]
    Parent --> Platform{"运行平台"}
    Platform -->|"macOS"| Mac["exec open -R"]
    Platform -->|"Windows"| Win["exec explorer /select,path"]
    Platform -->|"其他 Unix"| Xdg["exec xdg-open parent"]
    OpenPath["open_in_file_manager"] --> OpenCmd["调用 open::that"]
```

**图表来源**
- [src/util.rs:262-290](file://src/util.rs#L262-L290)
- [src/util.rs:291-300](file://src/util.rs#L291-L300)

**本节来源**
- [src/util.rs:262-300](file://src/util.rs#L262-L300)

### 缓存安全名称：cache_safe_name

`cache_safe_name` 会把任意输入字符逐一分类：

- 若字符是 ASCII 字母数字，或是 `.`、`-`、`_`、空格之一，则原样保留。
- 否则替换为 `_`。
- 最终最多保留 120 个字符。
- 若结果是空字符串，则返回固定值 `item`。

该函数适用于从用户输入、文件路径或不稳定元数据生成稳定缓存键。需要注意：

- 非 ASCII 字母如 `ü`、`é` 并非 ASCII 字母数字，因此会被替换为下划线。
- 截断发生在所有字符归一化之后，因此可能出现末尾为下划线的结果。
- 不同输入仍可能产生相同输出，如需无碰撞键则应叠加更多上下文。

**本节来源**
- [src/util.rs:301-305](file://src/util.rs#L301-L305)

### 受支持格式文案：supported_formats_text

`supported_formats_text` 是一个纯函数，返回静态字符串常量。内容列出 ZIP、7Z、RAR、ISO、CAB、XAR/PKG、TAR、GZ、BZ2、XZ、ZST 等归档类型。它的职责只是面向用户提供可读文本，不参与任何文件系统匹配逻辑。

与底层归档识别相比，这个文本属于展示层字段，不应被视为完整的技术格式白名单；真正的类型判断应由引擎或归档解析器负责。

**本节来源**
- [src/util.rs:303-304](file://src/util.rs#L303-L304)

## 依赖关系分析

工具层向上被 UI 与引擎使用，向下依赖标准库、时间库和平台相关能力。

```mermaid
graph LR
    Util["src/util.rs"]
    Stdops["std::ops::Range"]
    Path["std::path"]
    Chrono["chrono"]
    GpuiKit["gpui_kit"]
    Theme["crate::theme"]
    System["操作系统命令"]
    Open["open 调用"]

    Util --> Stdops
    Util --> Path
    Util --> Chrono
    Util --> GpuiKit
    Util --> Theme
    Util --> System
    Util --> Open
```

耦合特征如下：

- **低内聚风险点较少**：`search_highlight_ranges` 仅依赖基础字符串操作，不访问路径和时间。
- **潜在循环依赖注意**：`file_visual_for` 通过 `crate::theme::SystemColors` 读取主题，因此主题模块应尽量不反向依赖 `util`。
- **平台分支清晰**：文件管理器行为按编译目标分离，便于在不修改主流程的前提下调整各平台命令。
- **错误策略偏乐观**：外部命令均忽略失败值，避免 UI 因系统环境不可用而中断。

**图表来源**
- [src/util.rs:1-12](file://src/util.rs#L1-L12)
- [src/util.rs:120-215](file://src/util.rs#L120-L215)
- [src/util.rs:262-304](file://src/util.rs#L262-L304)

**本节来源**
- [src/util.rs:1-12](file://src/util.rs#L1-L12)
- [src/util.rs:262-304](file://src/util.rs#L262-L304)

## 性能考量

以下建议仅基于当前实现特征，未引入仓库之外的假设：

| 函数 | 复杂度 | 注意点 |
|---|---|---|
| `glob_match` | 近似线性双指针 + 有限回溯 | 适合短模式和普通文件名；长模式或大量 `*` 组合会增加回溯次数。 |
| `glob_or_contains` | 线性扫描 | 先做小写归一化再进行 `contains` 或 `glob_match`。 |
| `search_highlight_ranges` | 总体约 O(n log n) 或 O(n) 加区间排序与合并 | 主要成本来自全文小写、`match_indices` 扫描、偏移表构建、排序和二分查找。 |
| `cache_safe_name` | O(n)，受 120 上限限制 | 对超长输入只做截取，不再继续处理。 |
| `format_size`、`format_ratio`、`format_date` | 常数或线性 | 每次调用可能分配字符串，高频场景应缓存显示文本。 |
| `file_visual_for` | 单次哈希计算和常量匹配 | 每次调起路径扩展名解析；可结合 UI 列表缓存结果。 |
| `unique_dir` | 最坏 O(k) 存在性检查，k 最大约一万 | 通常很快退出；极端重复目录名时会有迭代开销。 |

优化方向包括：

1. **搜索高亮批量调用时的结果复用**：对同一原始文本与同一查询，可缓存返回区间，避免重复构建偏移表。
2. **小写副本的局部复用**：在多次区间查找场景中，外层应保留 `lowercase` 字符串引用，而不是让每次调用重新分配。
3. **`match_indices` 结果流式合并**：若调用方可控制查询数量，可将多个术语的区间提前归并，减少排序和二次合并。
4. **`unique_dir` 上限保护**：目前已固定到一万次尝试后回退到 `-copy` 命名，这一设计可以避免无限循环，但在大规模并发创建时可考虑更高上限或随机后缀。
5. **格式化结果缓存**：文件大小、日期等显示文本变化频率低，适合在 UI 行或项级别缓存。

[本节为通用性能建议，未直接分析特定源码块]

## 故障排查指南

| 现象 | 可能原因 | 排查方式 |
|---|---|---|
| 查询完全不匹配 | 查询为空以外的 glob 未命中，或大小写转换导致语义差异 | 确认 `glob_or_contains` 确实进入了 `glob_match`，检查 `*`、`?` 位置。 |
| 中文等非 ASCII 文本高亮越界 | 小写副本偏移与原字节不一致 | 检查 `search_highlight_ranges` 是否走非 ASCII 分支，并断言最终区间可切片原始字符串。 |
| 高亮出现多个细小片段 | 多术语匹配间隔较大 | 这是预期行为；只有相互重叠或相邻的区间才会合并。 |
| macOS 上 reveal 无效 | `open -R` 未传入正确路径 | 在日志中打印实际传入路径，并在终端手动复现。 |
| Windows 资源管理器未选中文件 | 路径包含特殊字符或被截断 | 使用路径显示值调试 `explorer /select,` 的完整命令。 |
| Linux 无响应 | `xdg-open` 缺失或桌面会话未启动 | 在目标环境中执行 `xdg-open` 测试，并确保图形会话可用。 |
| 缓存键不稳定 | 输入含非 ASCII 或非允许符号 | 查看 `cache_safe_name` 的替换结果，必要时增加额外唯一上下文。 |
| 受支持格式与实际解压失败不符 | 文案仅为展示字段 | 改用引擎的归档类型判断接口，不要直接把文案当作白名单。 |

**本节来源**
- [src/util.rs:150-200](file://src/util.rs#L150-L200)
- [src/util.rs:201-260](file://src/util.rs#L201-L260)
- [src/util.rs:262-305](file://src/util.rs#L262-L305)

## 结论

`src/util.rs` 把杂糅的横切需求收敛到少量明确函数中。对于高亮需求，它提供了从用户查询到原始 UTF-8 高亮区间的完整链条：分词、小写匹配、非 ASCII 偏移映射、排序与重叠合并，并由测试用例验证了原始字节边界的安全性。对于文件管理需求，它覆盖了 macOS、Windows 和其他 Unix 的目标平台差异；对于缓存命名和格式文案，它提供了稳定、有限的展示层工具。

在使用上应遵循三条原则：

1. 把 `glob_or_contains` 当作文本匹配的统一入口，不要把大小写处理和 glob 语义混在调用方自行实现。
2. 把 `search_highlight_ranges` 视为离线计算步骤，渲染阶段再把返回区间应用到原始文本。
3. 不要把 `supported_formats_text` 当作技术格式白名单，归档解析应依赖引擎的类型判断能力。