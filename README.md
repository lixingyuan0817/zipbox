# ZipBox

ZipBox 是一个基于 **GPUI**（Zed 出品的 GPU 加速 Rust UI 框架）构建的现代压缩包管理器。归档格式的读写建立在成熟的开源压缩生态之上：7z 使用 **sevenz-rust2**，其余格式分别由 zip、unrar、tar、flate2、bzip2、xz2、zstd 等库驱动；界面组件来自 gpui-kit / gpui-component。

跨平台桌面应用，主要在 macOS 与 Windows 上开发与验证：自绘标题栏与窗口控制（Windows 走原生拖动 / 双击，macOS 联动红绿灯隐藏）、多标签、文件搜索、悬浮预览 / QuickLook、拖拽打开、亮暗主题切换。

## 支持的格式

**浏览 / 解压 / 预览**

| 类别 | 格式 |
| --- | --- |
| 压缩包 | ZIP（含 AES 加密）、7Z、RAR、TAR |
| 压缩流 | GZ、BZ2、XZ、ZSTD |
| 压缩 tar | TAR.GZ、TAR.BZ2、TAR.XZ、TAR.ZST |
| 镜像 / 安装包 | ISO、CAB、XAR |

**创建 / 编辑**

- 创建：ZIP、7Z、TAR.GZ
- 编辑：ZIP（增删改重命名、加密）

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
src/main.rs        入口、窗口与菜单初始化
src/app.rs         应用状态、业务动作、窗口菜单逻辑
src/ui.rs          视图渲染（标题栏、列表、预览、弹窗等）
src/engine/        各归档格式的读取 / 解压 / 创建 / 编辑引擎
src/theme.rs       配色与主题
src/settings.rs    设置持久化
assets/            应用图标
packaging/         macOS Info.plist
```

## License

本项目以 [MIT License](LICENSE) 开源。

### 第三方组件

- GPUI 栈（gpui-pre / gpui-component / gpui-kit）为 **Apache-2.0**，源自 [Zed Industries](https://github.com/zed-industries/zed) 与 [longbridge](https://github.com/longbridge/gpui-kit)。分发二进制时请保留其随附的 NOTICE 文件。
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