## 1. 使用的系统/方法

本项目是纯 Rust 桌面应用，依赖管理完全基于 **Cargo**（`cargo` + `Cargo.toml`），不使用 npm/Yarn、Go modules、vcpkg 或任何第三方包管理器。构建产物通过 [profile.release] 配置 LTO / strip 以生成独立可执行文件。

## 2. 关键文件

- `Cargo.toml`：声明 crate 元信息、所有运行时依赖、依赖特性开关及 release/dev profile。
- `Cargo.lock`：锁定的具体版本与 transitive dependency 树，用于保证每次构建的可复现性。

仓库根级不存在 `package.json` / `go.mod` / `vendor/` 等其它语言依赖清单。

## 3. 架构与约定

### 顶层单一 crate
项目为单 crate 形式（`[package] name = "zipbox"`），edition = 2024；没有 `[workspace]`、没有 `[patch]`、没有自定义 registry 配置。

### 依赖按功能分组在 `[dependencies]` 中统一声明
分为三类：

1. **UI 宿主层**：`gpui-kit = "0.13.0"`
2. **通用工具**：`thiserror = "2"`、`serde`（启用 `derive`）、`serde_json = "1"`、`chrono`（`serde` + `clock`）、`dirs = "6"`、`tempfile = "3"`、`walkdir = "2"`、`open = "5"`、`base64 = "0.23.1"`、`filetime = "0.2"`、`encoding_rs = "0.8"`、`chardetng = "0.1"`。
3. **归档格式引擎**：每种格式一个专用 crate，并只启用必要 features 以控制编译体积：
   - ZIP：`zip = { version = "9.9", default-features = false, features = ["aes-crypto","bzip2","deflate","time","zstd","lzma","xz"] }`
   - 7Z：`sevenz-rust2 = { version = "0.27", features = ["compress","aes256","bzip2","zstd"] }`
   - Tar + flate2/bzip2/xz2/zstd
   - RAR：`unrar = "0.5"`
   - ISO9660：`iso9660_simple = "0.3.0"`
   - CAB：`cab = "0.6.0"`
   - Apple XAR：`apple-xar = { version = "0.20.0", default-features = false }`

### 版本策略
- UI crate 固定为 `0.13.0`（精确到 patch 前的 minor，实际由 Cargo 解析到具体 revision）。
- 业务逻辑 crate（`zip`、`sevenz-rust2`、`iso9660_simple`、`apple-xar`）同样锁定为 exact minor；其余通用 crate 使用较宽松的版本范围（如 `"1"`、`"0.4"`、`"0.8"`、`"0.23.1"`）。
- 所有 transitive 依赖的精确版本由 `Cargo.lock` 锁定。

### Build Profile 与优化
`[profile.release]` 开启 `lto = "thin"`、`opt-level = 3`、`codegen-units = 1`、`strip = true`；`[profile.dev]` opt-level=1，并对 `dev.package."*"` 设为 opt-level=2，这是为了让依赖本身也用较高优化等级构建。

## 4. 观察到的约定与约束

- **无 vendoring、无 private registry**：未出现 `~/.cargo/config.toml` 中 `registries`/`source` 项，也未见 `.cargo/config.toml`，依赖全部来自 crates.io（Cargo registry）。
- **按需启用 features**：对体积敏感的底层 crate（`zip`、`sevenz-rust2`、`apple-xar`）显式关闭默认特性再逐个勾选需要的编解码支持，这是本项目的依赖裁剪约定。
- **二进制发布不保留调试符号**：release profile 的 `strip = true` 保证了最终产物最小化。
- **依赖更新方式**：由于缺少 `dependabot.yml`、`clap-bum`/`cargo-deny` 等自动化配置文件，更新依赖需手工编辑 `Cargo.toml` 版本号并提交变更。