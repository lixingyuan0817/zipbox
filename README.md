# ZipBox

ZipBox 是一个基于 **GPUI**（Zed 出品的 GPU 加速 Rust UI 框架）构建的现代压缩包管理器。归档格式的读写建立在成熟的开源压缩生态之上：7z 使用 **sevenz-rust2**，其余格式分别由 zip、unrar、tar、flate2、bzip2、xz2、zstd 等库驱动；界面组件来自 gpui-kit / gpui-component。

## 支持的格式

**浏览 / 解压 / 预览**

| 类别 | 格式 |
| --- | --- |
| 压缩包 | ZIP（含 AES 加密）、7Z、RAR、TAR |
| 压缩流 | GZ、BZ2、XZ、ZSTD |
| 压缩 tar | TAR.GZ、TAR.BZ2、TAR.XZ、TAR.ZST |
| 镜像 / 安装包 | ISO、CAB、XAR |

**创建**

- ZIP、7Z、TAR、TAR.GZ、TAR.BZ2、TAR.XZ、TAR.ZST、GZ、BZ2、XZ、ZSTD
- ZIP / 7Z 支持密码加密与分卷

**编辑 / 转换**

- ZIP 与 7Z：重命名、删除、添加文件与文件夹、新建文件夹、复制/移动、批量重命名、Quick Look 文本编辑
- 支持直接编辑加密的 ZIP / 7Z（AES-256）与多步撤销（最近 10 步），分卷压缩包暂不支持编辑
- 格式转换：把当前 ZIP / 7Z 转换为任意可创建格式，可选压缩级别、密码与分卷

## 功能概览

- 多标签浏览、内部压缩包递归浏览、列表 / 图标视图、框选、排序与筛选
- 文件名搜索与文件内容搜索（ZIP / 7Z / TAR，支持加密 ZIP）
- Quick Look 预览：文本、Markdown、图片（缩放、适应窗口、90° 旋转、滚动）、PDF / 音频 / 视频 / 字体信息卡
- 预览侧栏、悬浮预览与「用系统应用打开」
- 并行后台任务队列（最多 2 个并行任务）与任务面板 / 历史
- 灵动岛暂存区（拖拽收集、暂存重命名、预览、快速压缩/解压）
- 文件关联、默认应用设置与资源管理器 / Finder 右键菜单
- 简体中文 / English 界面，可在设置中跟随系统或手动切换

## 技术栈

- **UI**：[GPUI](https://github.com/zed-industries/zed)（`gpui-pre`）、[gpui-kit](https://github.com/longbridge/gpui-kit)、gpui-component — Apache-2.0
- **7z 引擎**：[sevenz-rust2](https://crates.io/crates/sevenz-rust2) — Apache-2.0，纯 Rust 实现
- **其它引擎**：zip（MIT）、unrar（MIT/Apache-2.0，内含 UnRAR 源码，见下文声明）、tar（MIT/Apache-2.0）、flate2、bzip2、xz2、zstd（BSD-3-Clause）、cab、apple-xar（MPL-2.0）、iso9660_simple
- **语言**：Rust（edition 2024）

## 构建

要求 Rust **1.100 或更新版本**（依赖使用了 1.100 稳定化的 `str::trim_prefix`）：

```bash
rustup update stable
cargo run            # 开发运行
cargo build --release
```

跨平台支持 macOS 与 Windows，主要在 Windows（`x86_64-pc-windows-msvc`）与 macOS 上开发与测试。

## 项目结构

```
src/main.rs              入口、窗口与全局快捷键
src/app.rs               应用状态、业务动作、窗口菜单逻辑
src/staging.rs           灵动岛暂存区状态与窗口编排
src/settings.rs          设置持久化
src/ui.rs                配置页、归档列表、框选、弹窗等视图
src/ui/                  归档窗口、配置窗口、灵动岛、组件与文件关联视图
src/platform/            平台能力桥接层
crates/zipbox-engine/    归档读写、创建、编辑、解压、搜索与预览引擎
crates/zipbox-i18n/      中英双语文案表与语言切换
crates/zipbox-platform/  平台抽象与 Shell 菜单定义
crates/zipbox-platform-windows/  Windows 文件关联、右键菜单、托盘与拖动监听
crates/zipbox-platform-macos/    macOS 文件关联、Quick Action、托盘与菜单栏宿主
assets/                  应用图标
packaging/               macOS Info.plist
```

## 测试与 CI

`pull_request` 与 `main` 分支推送会触发 `.github/workflows/ci.yml`：检查 `cargo fmt`，并在 Windows 与 macOS 上运行 `cargo clippy -- -D warnings` 与 `cargo test --workspace`。

## License

本项目以 [MIT License](LICENSE) 开源。

### 第三方组件

- GPUI 栈（gpui-pre / gpui-component / gpui-kit）为 **Apache-2.0**，源自 [Zed Industries](https://github.com/zed-industries/zed) 与 [longbridge](https://github.com/longbridge/gpui-kit)。`vendor/` 中的 GPUI 0.3.16 核心、Metal、D3D11 与 Windows 平台源码包含 ZipBox 的背景模糊、文件拖出等修改，并保留原始 Apache-2.0 许可证。分发二进制时请保留其随附的许可证与 NOTICE 文件。
- `sevenz-rust2` 为 **Apache-2.0**，7z 格式的读写由它实现。
- 其余依赖各自遵循其在 crates.io 声明的协议，完整清单可通过 `Cargo.lock` 查阅。

### UnRAR 声明（必附）

`unrar` / `unrar_sys` 静态链接并分发了 UnRAR 源码，按其许可证要求附上以下条款：

> UnRAR source code may be used in any software to handle RAR archives
> without limitations free of charge, but cannot be used to develop RAR
> (WinRAR) compatible archiver and to re-create RAR compression algorithm,
> which is proprietary. Distribution of modified UnRAR source code in
> separate form or as a part of other software is permitted, provided that
> full text of this paragraph, starting from "UnRAR source code" words, is
> included in license, or in documentation if license is not available,
> and in source code comments of resulting package.

All copyrights to RAR and the utility UnRAR are exclusively owned by Alexander Roshal.

ZipBox 仅使用 UnRAR 读取和解压 RAR 归档，不实现 RAR 压缩器。