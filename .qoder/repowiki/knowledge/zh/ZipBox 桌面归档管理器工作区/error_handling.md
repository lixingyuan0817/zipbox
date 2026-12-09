## 1. 使用的系统/框架

- Rust，`Cargo.toml` 依赖 `thiserror = "2"`（见 `Cargo.toml`），未在仓库中发现 `anyhow` / `eyre`。
- ZIP/7Z/RAR/Tar 等归档引擎位于 `src/engine/`；应用宿主层为基于 `gpui_kit` 的 UI（`app.rs`、`ui.rs`）。错误处理在两者之间通过 `EngineResult<T>` 作为边界类型跨层传播。
- 没有全局 panic/recover 机制：未见任何 `panic!`、`unwrap()`、`expect!`、`std::panic` 相关调用（工具扫描中未命中这些模式）。

## 2. 关键文件与包

| 文件 | 作用 |
| --- | --- |
| `src/engine/types.rs` | 定义核心错误类型 `EngineError`（`#[derive(Debug, Error)]`）、`EngineResult<T>` 别名，以及 `ArchiveFormat` / `OpenedArchive` 等类型。这是错误体系的唯一来源。 |
| `src/engine/mod.rs` | 将 `EngineError`、`EngineResult` 从引擎模块重新导出到上层。 |
| `src/engine/create.rs`、`edit.rs`、`extract.rs`、`read.rs`、`preview.rs` | 各引擎操作函数返回 `EngineResult`，用 `Err(EngineError::message(...))` 或映射底层错误。 |
| `src/app.rs` | 应用层消费 `EngineResult`，对 `Cancelled`、`PasswordRequired`、`WrongPassword` 分别走不同 UI 分支。 |
| `src/ui.rs` | UI 回调层直接消费 `EngineResult`（见 `src/ui.rs:17` 处的 `EngineError, EngineResult` 导入及后续错误匹配）。 |
| `src/main.rs` | `detach_and_log_err(cx)` —— 使用 `gpui_kit` 提供的 detach+日志方式收尾异步任务，不做 panic。 |

## 3. 架构与约定

### 3.1 统一错误枚举（`EngineError`）

位于 `src/engine/types.rs`，是错误树的根：

```rust
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("需要密码")]
    PasswordRequired,
    #[error("密码错误")]
    WrongPassword,
    #[error("操作已取消")]
    Cancelled,
    #[error("不支持的压缩格式")]
    UnsupportedFormat,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Message(String),
}
```

关键设计点：

- **语义化变体优先**：`PasswordRequired` / `WrongPassword` / `Cancelled` / `UnsupportedFormat` 让调用方可区分用户可恢复的场景（如提示重试密码、提示取消、切换格式）。
- **`Message(String)` 兜底**：非预期错误路径统一走构造器 `EngineError::message(msg)`，提供人类可读的中文消息；`EngineError::message(...)` 构造函数在 `types.rs` 中给出。
- **`Io` 带 `#[from]`**：`std::io::Error` 自动转换，`map_err` 链式组合时可直接写 `?`。
- **`Io` 透传**：多处把 `e.error` 提取出来再转回 `EngineError::Io(e.error)`（见 `create.rs`、`edit.rs`），目的是剥离底层具体 IO 包装类型，只保留 `std::io::Error`。
- **`EngineResult<T> = Result<T, EngineError>`** 作为引擎 API 的唯一返回类型，所有引擎操作函数都遵循这一签名。

### 3.2 错误传播链路

```
engine/* (create|edit|extract|read|preview)   →   EngineResult<T>
            ↓ map_err(|e| EngineError::message(...))
app.rs                                     →   消费 EngineResult，match 分支处理 UI
ui.rs                                      →   消费 EngineResult，UI 回调内直接匹配
main.rs                                    →   gpui_kit::Task 用 detach_and_log_err 收尾
```

引擎层的典型用法（以 `create.rs` 为例）：失败路径写 `return Err(EngineError::Cancelled);`，第三方库错误写 `.map_err(|e| EngineError::message(format!(...)))?;`；权限/metadata 等非致命读取失败用 `.ok().map(...)` 降级。

### 3.3 取消与密码两类“可中断”错误

- **取消**：进度/取消标志检查点处直接 `return Err(EngineError::Cancelled);`（`create.rs`、`edit.rs`、`extract.rs` 多处）。UI 层匹配后静默退出（常见写法 `Err(EngineError::Cancelled) => {}`）。取消值还会以特殊字符串 `__zipbox_cancelled__` 传递给底层 7Z 实现，由 `map_7z_error` 翻译回 `Cancelled`（见 `extract.rs`）。
- **密码**：ZIP/7Z 解压入口会按 `had_password` 参数做分支：无密码时报 `PasswordRequired`，有密码且解密失败时报 `WrongPassword`。`map_zip_error` / `map_7z_error` 两个映射函数承担此职责（`extract.rs` 441–465行）。

### 3.4 线程/任务级容错

`app.rs:940` 中有：`.unwrap_or_else(|_| Err(EngineError::message("任务意外中止")))`，把线程池/任务调度器的返回错误统一到 `EngineError::Message`。这暗示长耗时引擎任务被拆到线程/异步任务执行，出错由宿主收口。

### 3.5 非错误的“可选成功”处理方式

大量 I/O 不确定性不抛错，而是：
- `.ok()?`：在 `Option`-or-`Result` 混用的路径上继续流程（例如 `sniff_format`、`system_time_to_unix`、`read.rs` 中的流读取）。
- `.ok().map(...)`：元数据/时间戳缺失时回退为默认值（`mtime`、`mode` 等字段）。这是一种“优雅降级”而非错误。

## 4. 观察到的惯例与约束

- **引擎 API 一律返回 `EngineResult<T>`**。所有 `create_archive`、`extract_archive`、`extract_entry_to`、`save_zip_edits`、`open_archive` 等均如此（见 `src/engine/mod.rs` 的 public re-export）。
- **错误信息统一为中文字符串**，由 `#[error("...")]` 或 `EngineError::message(...)` 提供，UI 侧直接显示（`ui.rs`、`app.rs` 中对 `EngineError` 的 match 分支通常把 `.to_string()` 输出给用户）。
- **三类用户可感知状态显式建模**：`PasswordRequired`、`WrongPassword`、`Cancelled`。UI 层多次出现 `Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {...}` 这样的并集匹配，说明这是必须被区分处理的语义。
- **非语义错误走 `EngineError::Message(String)`**，不要裸传底层错误类型到 UI 层；只有 `Io` 携带原始 `std::io::Error` 用于需要细节的场景。
- **`UnsupportedFormat` 在解析阶段抛出**（`extract.rs` 结尾的 `_ => Err(EngineError::UnsupportedFormat)`），与 `Read` 阶段失败分开表示。
- **不使用 panic 表达业务流程**：仓库内未发现 `panic!`、`assert!` 外置断言，也没有 `catch_unwind` 捕获——错误均通过 `Result` 向上传播。
- **异步任务不 propagate panic**：`main.rs` 使用 `gpui_kit` 的 `detach_and_log_err(cx)` 关闭窗口打开结果，把错误落到日志而非崩溃主循环。
- **线程级意外中止归一化为 `EngineError::Message("任务意外中止")`**，出现在 `app.rs` 的任务收集逻辑中。

综上：该仓库的 error handling 是一套围绕 `thiserror` + 自顶向下 `EngineResult` 边界的轻量方案——语义错误枚举化、UI 可恢复状态显式区分、取消与密码双通道、I/O 失败优雅降级，且不依赖 panic 或 `anyhow`。