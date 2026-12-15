use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    ZhCn,
    En,
}

impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::En => "English",
        }
    }

    pub fn from_locale(locale: Option<&str>) -> Self {
        match locale {
            Some(locale) if locale.to_ascii_lowercase().starts_with("zh") => Self::ZhCn,
            _ => Self::En,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: Language) {
    CURRENT.store(
        match language {
            Language::ZhCn => 0,
            Language::En => 1,
        },
        Ordering::Relaxed,
    );
}

pub fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        0 => Language::ZhCn,
        _ => Language::En,
    }
}

static EN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut map: HashMap<&'static str, &'static str> = HashMap::new();
    map.insert("取消", "Cancel");
    map.insert(
        "请先等待当前任务完成",
        "Please wait for the current task to finish",
    );
    map.insert("此压缩包暂不支持编辑", "This archive cannot be edited");
    map.insert("找不到条目：{}", "Entry not found: {}");
    map.insert("无法读取 XAR/PKG：{}", "Cannot read XAR/PKG: {}");
    map.insert("已跳过不安全的路径：{}", "Skipped unsafe path: {}");
    map.insert("已跳过符号链接：{}", "Skipped symbolic link: {}");
    map.insert("ZSTD 初始化失败：{}", "ZSTD initialization failed: {}");
    map.insert("无法读取 ZIP：{}", "Cannot read ZIP: {}");
    map.insert("校验失败（{}）：{}", "Verification failed ({}): {}");
    map.insert("分卷大小（MiB）", "Volume size (MiB)");
    map.insert("内部压缩包", "Nested archive");
    map.insert("压缩级别", "Compression level");
    map.insert("无法读取 TAR：{}", "Cannot read TAR: {}");
    map.insert("无法读取 CAB：{}", "Cannot read CAB: {}");
    map.insert("压缩包", "Archive");
    map.insert("正在打开 {}", "Opening {}");
    map.insert("输入密码", "Enter password");
    map.insert("根目录", "Root");
    map.insert("解压", "Extract");
    map.insert("快速", "Fast");
    map.insert("标准", "Normal");
    map.insert("极限", "Ultra");
    map.insert("ZIP 算法", "ZIP method");
    map.insert("加密密码", "Encryption password");
    map.insert("新建文件夹", "New folder");
    map.insert("重命名", "Rename");
    map.insert("压缩为 ZIP…", "Compress to ZIP…");
    map.insert(
        "应用路径无法表示为文本",
        "The app path cannot be represented as text",
    );
    map.insert("打开", "Open");
    map.insert("压缩包名称", "Archive name");
    map.insert("文件名", "File name");
    map.insert("新建文件夹名称", "New folder name");
    map.insert("解压到", "Extract to");
    map.insert("，{} 条提示", ", {} warnings");
    map.insert("新名称", "New name");
    map.insert("查找", "Find");
    map.insert("目标已存在：{}", "Destination already exists: {}");
    map.insert("源压缩包密码", "Source archive password");
    map.insert("添加到压缩包", "Add to archive");
    map.insert("名称", "Name");
    map.insert("大小", "Size");
    map.insert("格式", "Format");
    map.insert("转换格式", "Convert format");
    map.insert("{} 个项目", "{} items");
    map.insert("，文件夹", ", folder");
    map.insert("已选择 {} 项", "{} items selected");
    map.insert("存储", "Store");
    map.insert("处理中…", "Processing…");
    map.insert("升序", "Ascending");
    map.insert("降序", "Descending");
    map.insert("压缩包信息", "Archive information");
    map.insert("同名文件", "Existing files");
    map.insert(
        "当前平台请通过系统文件管理器设置默认打开方式。",
        "On this platform, set the default app through the system file manager.",
    );
    map.insert("添加文件…", "Add files…");
    map.insert("文件夹", "Folder");
    map.insert("无法读取：{}", "Cannot read: {}");
    map.insert("初始化 7Z 失败：{}", "Failed to initialize 7Z: {}");
    map.insert("写入 7Z 失败：{}", "Failed to write 7Z: {}");
    map.insert("完成 7Z 失败：{}", "Failed to finish 7Z: {}");
    map.insert("无法创建临时文件：{}", "Cannot create temporary file: {}");
    map.insert("复制条目失败：{}", "Failed to copy entry: {}");
    map.insert(
        "此压缩包不支持原位编辑",
        "This archive does not support in-place editing",
    );
    map.insert("TAR 条目读取失败：{}", "Failed to read TAR entry: {}");
    map.insert("CAB 解压失败：{}", "CAB extraction failed: {}");
    map.insert("保存", "Save");
    map.insert("请输入有效的文件夹名称", "Enter a valid folder name");
    map.insert(
        "“{}”已加密，请输入密码",
        "\"{}\" is encrypted. Enter the password.",
    );
    map.insert("任务意外中止", "Task ended unexpectedly");
    map.insert("已取消", "Cancelled");
    map.insert("操作已取消", "Operation cancelled");
    map.insert(
        "打开内部压缩包失败：{}",
        "Failed to open nested archive: {}",
    );
    map.insert("密码不正确，请重新输入。", "Incorrect password. Try again.");
    map.insert("归档", "Archive");
    map.insert("压缩包密码", "Archive password");
    map.insert("解压失败：{}", "Extraction failed: {}");
    map.insert(
        "没有可添加文件的压缩包",
        "No archive is open to add files to",
    );
    map.insert("删除", "Delete");
    map.insert("此压缩包暂不支持转换", "This archive cannot be converted");
    map.insert(
        "分卷大小请输入有效的正整数，单位为 MiB",
        "Enter a valid positive integer for volume size in MiB",
    );
    map.insert("正在压缩为 {}", "Compressing to {}");
    map.insert("暂存区", "Staging area");
    map.insert("压缩后大小", "Compressed size");
    map.insert("修改日期", "Modified");
    map.insert(
        "无法创建暂存目录：{}",
        "Cannot create staging directory: {}",
    );
    map.insert("搜索文件内容，已开启", "Search file contents, enabled");
    map.insert("筛选列表", "Filter list");
    map.insert("清除筛选", "Clear filters");
    map.insert("转换格式…", "Convert format…");
    map.insert("删除选中项", "Delete selected items");
    map.insert("，已加密", ", encrypted");
    map.insert("上一级", "Up one level");
    map.insert("收起预览侧栏", "Collapse preview sidebar");
    map.insert("在文件管理器中显示", "Show in file manager");
    map.insert("格式：{}", "Format: {}");
    map.insert("包含隐藏文件", "Include hidden files");
    map.insert("排除系统垃圾文件", "Exclude system junk files");
    map.insert(
        "目标已存在时直接替换，不勾选则提示",
        "Replace existing targets directly; prompt when unchecked",
    );
    map.insert("等待空闲任务槽…", "Waiting for a free task slot…");
    map.insert("取消任务", "Cancel task");
    map.insert("正在取消…", "Cancelling…");
    map.insert("正在载入…", "Loading…");
    map.insert("无法预览此文件", "This file cannot be previewed");
    map.insert("快速预览", "Quick Look");
    map.insert("复制路径", "Copy path");
    map.insert("排序方式", "Sort by");
    map.insert("此文件已加密", "This file is encrypted");
    map.insert("用默认应用打开", "Open with default app");
    map.insert("显示压缩包位置", "Show archive location");
    map.insert("关闭快速预览", "Close Quick Look");
    map.insert("创建", "Create");
    map.insert("批量重命名", "Batch rename");
    map.insert("解压范围", "Extraction scope");
    map.insert("覆盖", "Overwrite");
    map.insert("跳过", "Skip");
    map.insert("自动重命名", "Auto rename");
    map.insert("密码", "Password");
    map.insert("完成后打开文件夹", "Open folder when done");
    map.insert("文件夹名称", "Folder name");
    map.insert("替换为", "Replace with");
    map.insert("已加密", "Encrypted");
    map.insert("分卷", "Split");
    map.insert("外观", "Appearance");
    map.insert("跟随系统", "System");
    map.insert("默认压缩级别", "Default compression level");
    map.insert("默认 ZIP 算法", "Default ZIP method");
    map.insert("预览", "Preview");
    map.insert("收起任务", "Hide tasks");
    map.insert("通用", "General");
    map.insert("文件关联", "File associations");
    map.insert("右键菜单", "Context menu");
    map.insert("暂存文件名", "Staging file name");
    map.insert("重命名暂存文件", "Rename staged file");
    map.insert("切换文件列表", "Toggle file list");
    map.insert("清空", "Clear");
    map.insert("关闭预览", "Close preview");
    map.insert("关闭暂存区（清空）", "Close staging area (clear)");
    map.insert("仅存储", "Store only");
    map.insert("扫描失败：{}", "Scan failed: {}");
    map.insert("完成 ZIP 失败：{}", "Failed to finish ZIP: {}");
    map.insert("写入 7Z 目录失败：{}", "Failed to write 7Z directory: {}");
    map.insert("完成 GZIP 失败：{}", "Failed to finish GZIP: {}");
    map.insert("完成 BZIP2 失败：{}", "Failed to finish BZIP2: {}");
    map.insert("完成 XZ 失败：{}", "Failed to finish XZ: {}");
    map.insert("完成 ZSTD 失败：{}", "Failed to finish ZSTD: {}");
    map.insert(
        "单文件压缩只能选择一个文件",
        "Single-file compression accepts only one file",
    );
    map.insert("此格式不支持密码", "This format does not support passwords");
    map.insert("此格式不支持分卷", "This format does not support volumes");
    map.insert("分卷压缩包暂不支持编辑", "Split archives cannot be edited");
    map.insert("已跳过不安全的目录名", "Skipped unsafe directory name");
    map.insert("目录已存在：{}", "Directory already exists: {}");
    map.insert(
        "已跳过不安全的复制目标：{}",
        "Skipped unsafe copy target: {}",
    );
    map.insert("复制目标重复：{}", "Duplicate copy target: {}");
    map.insert("复制目录失败：{}", "Failed to copy directory: {}");
    map.insert(
        "压缩包中的原文件已变更，请重新打开压缩包后再编辑",
        "The file in the archive changed. Reopen the archive before editing.",
    );
    map.insert("压缩包文件为只读", "The archive file is read-only");
    map.insert("写入 7Z 条目失败：{}", "Failed to write 7Z entry: {}");
    map.insert("无法创建目录 {}：{}", "Cannot create directory {}: {}");
    map.insert("已跳过链接：{}", "Skipped link: {}");
    map.insert("7Z 数据读取失败：{}", "Failed to read 7Z data: {}");
    map.insert("XAR 解压失败：{}", "XAR extraction failed: {}");
    map.insert("ISO 数据读取失败", "Failed to read ISO data");
    map.insert("无法读取 7Z：{}", "Cannot read 7Z: {}");
    map.insert("读取 ZIP 条目失败：{}", "Failed to read ZIP entry: {}");
    map.insert("打开暂存区", "Open staging area");
    map.insert("打开 ZipBox 设置", "Open ZipBox Settings");
    map.insert("启用拖拽监听", "Enable drag monitoring");
    map.insert("完全退出 ZipBox", "Quit ZipBox completely");
    map.insert(
        "请运行已打包的 ZipBox.app 后设置登录时启动。",
        "Run the packaged ZipBox.app before enabling launch at login.",
    );
    map.insert("请求过大", "Request too large");
    map.insert(
        "读取 Windows 用户 SID 失败",
        "Failed to read Windows user SID",
    );
    map.insert("打开压缩包", "Open archive");
    map.insert("添加文件或文件夹", "Add files or folders");
    map.insert("选择解压位置", "Choose extraction location");
    map.insert("选择压缩包存储位置", "Choose archive save location");
    map.insert("另存为", "Save as");
    map.insert("添加", "Add");
    map.insert("选择文件夹", "Choose folder");
    map.insert("搜索文件…", "Search files…");
    map.insert("不加密时留空", "Leave empty for no encryption");
    map.insert("不分卷时留空", "Leave empty for no split");
    map.insert("内容搜索失败：{}", "Content search failed: {}");
    map.insert("已忽略 {} 个不支持的文件", "Ignored {} unsupported files");
    map.insert("路径", "Path");
    map.insert("无法读取文件夹：{}", "Cannot read folder: {}");
    map.insert("不是有效的文件夹：{}", "Not a valid folder: {}");
    map.insert("路径不存在：{}", "Path does not exist: {}");
    map.insert(
        "同名文件或文件夹已存在",
        "A file or folder with that name already exists",
    );
    map.insert("无法创建文件夹：{}", "Cannot create folder: {}");
    map.insert("请选择一个压缩包", "Select an archive");
    map.insert(
        "所选文件不是支持的压缩格式",
        "The selected file is not a supported archive format",
    );
    map.insert(
        "请选择要添加的文件或文件夹",
        "Select files or folders to add",
    );
    map.insert("一次只能选择一个文件夹", "Select only one folder at a time");
    map.insert("请选择有效的文件夹", "Select a valid folder");
    map.insert("请输入有效的文件名", "Enter a valid file name");
    map.insert("同名文件已存在", "A file with that name already exists");
    map.insert("准备中…", "Preparing…");
    map.insert("已完成", "Completed");
    map.insert("任务失败：{}", "Task failed: {}");
    map.insert(
        "只能保存不超过 768 KB 且不含空字符的文本",
        "Only text up to 768 KB without null characters can be saved",
    );
    map.insert(
        "此压缩包已加密，请输入密码后保存",
        "This archive is encrypted. Enter the password to save.",
    );
    map.insert("正在保存到压缩包", "Saving to archive");
    map.insert("保存未完成：{}", "Save did not complete: {}");
    map.insert("放弃未保存的修改？", "Discard unsaved changes?");
    map.insert(
        "放弃后，压缩包中的文件将保持原样。",
        "If discarded, the file in the archive stays unchanged.",
    );
    map.insert("放弃修改", "Discard changes");
    map.insert("请输入密码", "Enter a password");
    map.insert("已进入内部压缩包", "Opened nested archive");
    map.insert(
        "“{}”已加密，请重试密码",
        "\"{}\" is encrypted. Try the password again.",
    );
    map.insert("此压缩包已加密。", "This archive is encrypted.");
    map.insert(
        "内部文件已加密，请输入密码",
        "The nested file is encrypted. Enter the password.",
    );
    map.insert("已进入 {}", "Opened {}");
    map.insert("无法打开内部压缩包：{}", "Cannot open nested archive: {}");
    map.insert("密码不正确，请重新输入", "Incorrect password. Try again.");
    map.insert("请输入有效的压缩包名称", "Enter a valid archive name");
    map.insert("正在解压", "Extracting");
    map.insert("已解压 {} 个文件", "Extracted {} files");
    map.insert("密码不正确，请重试", "Incorrect password. Try again.");
    map.insert("正在添加文件", "Adding files");
    map.insert(
        "不能将压缩包自身或所在文件夹添加到压缩包",
        "Cannot add the archive itself or its containing folder",
    );
    map.insert(
        "，已忽略压缩包自身或所在文件夹",
        ", archive itself or its folder ignored",
    );
    map.insert("正在向 {} 添加 {} 个来源{}", "Adding to {}: {} sources{}");
    map.insert(
        "此压缩包已加密，请输入密码后编辑",
        "This archive is encrypted. Enter the password to edit.",
    );
    map.insert(
        "已保存到 {}：添加 {} 个，删除 {} 个，重命名 {} 个",
        "Saved to {}: {} added, {} removed, {} renamed",
    );
    map.insert("，新建文件夹 {} 个", ", {} new folders");
    map.insert("，复制 {} 项", ", {} copied");
    map.insert("保存压缩包失败：{}", "Failed to save archive: {}");
    map.insert("删除条目", "Delete entries");
    map.insert("将从压缩包中删除 {} 个条目（文件夹会连带其内容）。此操作会立即写入压缩包。", "Delete {} entries from the archive (folders include their contents). This writes to the archive immediately.");
    map.insert("正在删除条目", "Deleting entries");
    map.insert("请输入有效名称", "Enter a valid name");
    map.insert("名称不能包含斜杠", "Name cannot contain slashes");
    map.insert("同名条目已存在", "An entry with that name already exists");
    map.insert("找不到要重命名的条目", "Entry to rename not found");
    map.insert("正在重命名", "Renaming");
    map.insert("请选择一个条目重命名", "Select an entry to rename");
    map.insert("同名文件夹已存在", "A folder with that name already exists");
    map.insert("正在新建文件夹", "Creating folder");
    map.insert(
        "请选择至少两个条目后再批量重命名",
        "Select at least two entries for batch rename",
    );
    map.insert("替换为（留空则删除）", "Replace with (empty to delete)");
    map.insert("请输入要查找的文字", "Enter text to find");
    map.insert("查找和替换内容相同", "Find and replace text are identical");
    map.insert(
        "“{}”替换后的名称无效",
        "\"{}\" becomes an invalid name after replacement",
    );
    map.insert("目标名称已存在：{}", "Destination name already exists: {}");
    map.insert("没有条目匹配查找内容", "No entries match the search text");
    map.insert("正在批量重命名", "Batch renaming");
    map.insert("没有可撤销的编辑", "Nothing to undo");
    map.insert("编辑备份已失效", "The edit backup is no longer valid");
    map.insert("正在撤销编辑", "Undoing edit");
    map.insert("无法创建撤销文件：{}", "Cannot create undo file: {}");
    map.insert(
        "已撤销编辑（还可撤销 {} 次）",
        "Edit undone ({} more available)",
    );
    map.insert("已撤销上次编辑", "Last edit undone");
    map.insert("撤销失败：{}", "Undo failed: {}");
    map.insert(
        "不能把文件夹复制到自身内部",
        "Cannot copy a folder into itself",
    );
    map.insert("没有可复制的条目", "No entries to copy");
    map.insert("正在复制条目", "Copying entries");
    map.insert(
        "选中条目已在当前文件夹",
        "Selected entries are already in this folder",
    );
    map.insert(
        "不能把文件夹移动到自身内部",
        "Cannot move a folder into itself",
    );
    map.insert("没有可移动的条目", "No entries to move");
    map.insert("正在移动条目", "Moving entries");
    map.insert(
        "此压缩包暂不支持另存为",
        "Save a copy is not supported for this archive",
    );
    map.insert("正在另存为", "Saving a copy");
    map.insert("已另存为 {}", "Saved a copy to {}");
    map.insert("另存为失败：{}", "Save a copy failed: {}");
    map.insert(
        "加密密码（留空不加密）",
        "Encryption password (empty for none)",
    );
    map.insert("分卷大小过大", "Volume size is too large");
    map.insert("请输入源压缩包密码", "Enter the source archive password");
    map.insert(
        "目标文件已存在：{}；请开启「覆盖同名文件」",
        "Destination already exists: {}; enable \"Overwrite existing files\"",
    );
    map.insert("正在转换为 {}", "Converting to {}");
    map.insert("已转换为 {}：{} 个文件", "Converted to {}: {} files");
    map.insert("转换已取消", "Conversion cancelled");
    map.insert("转换失败：{}", "Conversion failed: {}");
    map.insert(
        "此压缩包已加密，请输入密码后测试",
        "This archive is encrypted. Enter the password to test.",
    );
    map.insert("正在测试压缩包", "Testing archive");
    map.insert(
        "测试通过：{} 个文件，{} 个文件夹",
        "Test passed: {} files, {} folders",
    );
    map.insert("测试失败：{}", "Test failed: {}");
    map.insert("同名压缩包已存在；请更换名称或位置，或开启「覆盖同名压缩包」", "An archive with that name exists; change the name or location, or enable \"Overwrite existing archive\"");
    map.insert(
        "已设置 .{} 的默认打开方式",
        "Set ZipBox as the default app for .{}",
    );
    map.insert(
        "请先输入密码后再发送到暂存区",
        "Enter the password before sending to the staging area",
    );
    map.insert("路径已复制", "Path copied");
    map.insert("请先输入密码后再打开", "Enter the password before opening");
    map.insert("无法打开 {}：{}", "Cannot open {}: {}");
    map.insert("无法旋转图片：{}", "Cannot rotate image: {}");
    map.insert(
        "此文件已加密，请输入密码",
        "This file is encrypted. Enter the password.",
    );
    map.insert(
        "选中的文件数量过多，无法转发给 ZipBox",
        "Too many selected files to forward to ZipBox",
    );
    map.insert(
        "无法保存拖拽监听设置：{}",
        "Cannot save drag monitoring setting: {}",
    );
    map.insert(
        "无法接收资源管理器的选中项：{}",
        "Cannot receive Explorer selection: {}",
    );
    map.insert("{}：没有有效的选中项。", "{}: no valid selection.");
    map.insert("无法启动 ZipBox：{}", "Cannot start ZipBox: {}");
    map.insert("类型", "Kind");
    map.insert(
        "设置内容不是 JSON 对象",
        "Settings content is not a JSON object",
    );
    map.insert("找不到用户设置目录", "User settings directory not found");
    map.insert(
        "无法保存 ZipBox 设置：{}",
        "Cannot save ZipBox settings: {}",
    );
    map.insert(
        "无法打开暂存区窗口：{}",
        "Cannot open staging area window: {}",
    );
    map.insert("无法暂存 {}：{}", "Cannot stage {}: {}");
    map.insert("请等待当前任务完成", "Wait for the current task to finish");
    map.insert(
        "暂存区已满，请先清理",
        "The staging area is full. Clear it first.",
    );
    map.insert("正在解压 {} 项", "Extracting {} items");
    map.insert("准备解压…", "Preparing extraction…");
    map.insert("解压意外中止", "Extraction ended unexpectedly");
    map.insert("没有可加入暂存区的文件", "No files can be staged");
    map.insert("解压已取消", "Extraction cancelled");
    map.insert(
        "暂存区没有可用文件",
        "No available files in the staging area",
    );
    map.insert("准备压缩…", "Preparing compression…");
    map.insert("压缩意外中止", "Compression ended unexpectedly");
    map.insert("已创建 {}", "Created {}");
    map.insert("（跳过 {} 个失效项）", " ({} stale items skipped)");
    map.insert("压缩已取消", "Compression cancelled");
    map.insert("压缩失败：{}", "Compression failed: {}");
    map.insert("暂存文件", "Staged file");
    map.insert("PDF 文档", "PDF document");
    map.insert("音频", "Audio");
    map.insert("视频", "Video");
    map.insert("字体", "Font");
    map.insert("版本", "Version");
    map.insert("采样率", "Sample rate");
    map.insert("声道", "Channels");
    map.insert("位深", "Bit depth");
    map.insert(
        "使用系统应用打开以查看内容。",
        "Open with a system app to view the content.",
    );
    map.insert("ZipBox 设置", "ZipBox Settings");
    map.insert("搜索文件", "Search files");
    map.insert("搜索文件内容", "Search file contents");
    map.insert("搜索文件内容，已关闭", "Search file contents, disabled");
    map.insert("仅显示文件", "Files only");
    map.insert("仅显示加密项", "Encrypted only");
    map.insert("解压…", "Extract…");
    map.insert("压缩包文件列表", "Archive file list");
    map.insert("后退", "Back");
    map.insert("前进", "Forward");
    map.insert("返回外层", "Back to outer archive");
    map.insert(
        "悬浮预览，仅当前压缩包窗口生效",
        "Hover preview applies only to this archive window",
    );
    map.insert("悬浮预览，已开启", "Hover preview, enabled");
    map.insert("悬浮预览，已关闭", "Hover preview, disabled");
    map.insert("打开预览侧栏", "Open preview sidebar");
    map.insert("预览侧栏，已展开", "Preview sidebar, expanded");
    map.insert("预览侧栏，已收起", "Preview sidebar, collapsed");
    map.insert(" · 正在搜索内容", " · Searching contents");
    map.insert(" · 内容搜索失败", " · Content search failed");
    map.insert("{} 个搜索结果{}", "{} search results{}");
    map.insert("压缩包目录", "Archive directory");
    map.insert("查看上级目录", "View parent directories");
    map.insert("前往{}", "Go to {}");
    map.insert("压缩后", "Compressed");
    map.insert("比例", "Ratio");
    map.insert("没有找到匹配的文件", "No matching files found");
    map.insert("没有符合筛选条件的项目", "No items match the filters");
    map.insert("压缩包是空的", "The archive is empty");
    map.insert("这个文件夹是空的", "This folder is empty");
    map.insert("清空搜索", "Clear search");
    map.insert("返回上一级", "Go up one level");
    map.insert("按{}排序{}", "Sort by {}{}");
    map.insert("，当前升序", ", currently ascending");
    map.insert("，当前降序", ", currently descending");
    map.insert("已保存到 {}", "Saved to {}");
    map.insert("{} 条提示 · {}", "{} warnings · {}");
    map.insert("选择压缩格式", "Choose compression format");
    map.insert("存储位置", "Save location");
    map.insert("选择…", "Choose…");
    map.insert(
        "Zstandard 压缩的 ZIP 需要较新的解压工具。",
        "Zstandard-compressed ZIP files require newer extraction tools.",
    );
    map.insert("选项", "Options");
    map.insert(
        "以 . 开头或带隐藏属性的条目",
        "Entries starting with . or marked hidden",
    );
    map.insert(".DS_Store、__MACOSX 等", ".DS_Store, __MACOSX, etc.");
    map.insert("覆盖同名压缩包", "Overwrite existing archive");
    map.insert("开始压缩", "Start compression");
    map.insert("正在取消任务…", "Cancelling task…");
    map.insert("{}（等待中）", "{} (waiting)");
    map.insert("暂无后台任务", "No background tasks");
    map.insert("等待中", "Waiting");
    map.insert("最近完成", "Recently completed");
    map.insert("清除记录", "Clear history");
    map.insert("后台任务（{}）", "Background tasks ({})");
    map.insert("关闭任务面板", "Close task panel");
    map.insert(
        "已加密，双击后输入密码",
        "Encrypted; double-click to enter password",
    );
    map.insert("空格", "Space");
    map.insert("解压文件夹", "Extract folder");
    map.insert("解压到…", "Extract to…");
    map.insert("发送到暂存区", "Send to staging area");
    map.insert("打开内部压缩包", "Open nested archive");
    map.insert("重命名…", "Rename…");
    map.insert("复制到当前文件夹", "Copy to current folder");
    map.insert("移动到当前文件夹", "Move to current folder");
    map.insert("批量重命名…", "Batch rename…");
    map.insert("新建文件夹…", "New folder…");
    map.insert("撤销上次编辑", "Undo last edit");
    map.insert("添加文件到压缩包…", "Add files to archive…");
    map.insert("另存为副本…", "Save a copy…");
    map.insert("按{}", "By {}");
    map.insert("上级目录", "Parent directories");
    map.insert("操作菜单", "Actions menu");
    map.insert("文件内容", "File content");
    map.insert("缩小", "Zoom out");
    map.insert("放大", "Zoom in");
    map.insert("适应窗口", "Fit to window");
    map.insert("旋转 90°", "Rotate 90°");
    map.insert("正在旋转…", "Rotating…");
    map.insert("已旋转 {}°", "Rotated {}°");
    map.insert("关闭预览并浏览", "Close preview and browse");
    map.insert("正在准备快速预览…", "Preparing Quick Look…");
    map.insert("重新输入密码", "Re-enter password");
    map.insert("正在保存到压缩包…", "Saving to archive…");
    map.insert("正在处理…", "Processing…");
    map.insert("有未保存的修改", "Unsaved changes");
    map.insert("已保存到压缩包", "Saved to archive");
    map.insert(
        "文件大小 {}，仅显示部分内容",
        "File size {}; showing partial content",
    );
    map.insert("此编码仅支持预览", "This encoding is preview-only");
    map.insert("此文件只读", "This file is read-only");
    map.insert("取消编辑", "Cancel editing");
    map.insert("解压此文件", "Extract this file");
    map.insert("编辑", "Edit");
    map.insert("此文件夹为空", "This folder is empty");
    map.insert("未选择项目", "No item selected");
    map.insert("关闭选择器", "Close picker");
    map.insert("主目录", "Home");
    map.insert("当前路径", "Current path");
    map.insert("前往", "Go");
    map.insert("隐藏隐藏文件", "Hide hidden files");
    map.insert("显示隐藏文件", "Show hidden files");
    map.insert(
        "请输入有效的目录路径，或点击「浏览」选择文件夹。",
        "Enter a valid directory path or click \"Browse\" to choose a folder.",
    );
    map.insert(
        "此压缩包需要密码，请输入后再解压。",
        "This archive requires a password to extract.",
    );
    map.insert(
        "磁盘空间不足：需要 {}，当前可用 {}。请更换解压位置或释放空间。",
        "Not enough disk space: need {}, available {}. Choose another location or free space.",
    );
    map.insert(
        "解压后约 {}，是压缩包体积的 {} 倍，请确认来源可信并留意磁盘空间。",
        "Extracts to about {}, {}× the archive size. Verify the source and watch disk space.",
    );
    map.insert("同名文件将被替换。", "Existing files will be replaced.");
    map.insert(
        "同名文件将自动重命名，保留原文件。",
        "Existing files will be renamed automatically; originals are kept.",
    );
    map.insert(
        "将跳过同名文件，保留原文件。",
        "Existing files will be skipped; originals are kept.",
    );
    map.insert("全部 {} 项", "All {} items");
    map.insert("选中的 {} 项", "{} selected");
    map.insert("将解压选中的 {} 个项目", "Extract {} selected items");
    map.insert(
        "将解压全部 {} 个文件，共 {}",
        "Extract all {} files, {} total",
    );
    map.insert("浏览…", "Browse…");
    map.insert("压缩包所在目录", "Archive folder");
    map.insert("同名文件夹", "Matching folder");
    map.insert("解压密码", "Extraction password");
    map.insert(
        "解压完成后显示所在文件夹",
        "Show folder when extraction finishes",
    );
    map.insert("开始解压", "Start extraction");
    map.insert("来自 {}", "From {}");
    map.insert("解锁", "Unlock");
    map.insert(
        "密码仅保存在本次会话中",
        "Password is kept only for this session",
    );
    map.insert("当前名称：{}", "Current name: {}");
    map.insert(
        "文件夹内的所有条目会一起重命名。",
        "All entries inside the folder are renamed together.",
    );
    map.insert(
        "文件夹会创建在当前压缩包目录中。",
        "The folder is created in the current archive directory.",
    );
    map.insert("选择目标格式", "Choose target format");
    map.insert("当前压缩包：{} → {}", "Current archive: {} → {}");
    map.insert("目标格式", "Target format");
    map.insert("覆盖同名文件", "Overwrite existing files");
    map.insert("开始转换", "Start conversion");
    map.insert(
        "将修改 {} 个条目的最后一级名称。",
        "Renames the last path segment of {} entries.",
    );
    map.insert(
        "文件夹内的所有条目会按相同规则一起重命名。",
        "All entries inside matched folders are renamed by the same rule.",
    );
    map.insert("已加密 · 分卷", "Encrypted · Split");
    map.insert("普通", "Normal");
    map.insert("位置", "Location");
    map.insert("状态", "Status");
    map.insert("原始大小", "Original size");
    map.insert("压缩率", "Compression ratio");
    map.insert("内容", "Contents");
    map.insert("{} 个文件，{} 个文件夹", "{} files, {} folders");
    map.insert("提示", "Notice");
    map.insert("{} 条", "{}");
    map.insert("压缩包注释", "Archive comment");
    map.insert("测试完整性", "Test integrity");
    map.insert("显示位置", "Show location");
    map.insert("关闭", "Close");
    map.insert("打开压缩包…", "Open archive…");
    map.insert("浅色", "Light");
    map.insert("深色", "Dark");
    map.insert("界面语言", "Interface language");
    map.insert("简体中文", "简体中文");
    map.insert("默认格式：{}", "Default format: {}");
    map.insert("选择默认压缩格式", "Choose default compression format");
    map.insert("默认格式", "Default format");
    map.insert(
        "压缩时默认包含以 . 开头或带隐藏属性的条目",
        "Include entries starting with . or marked hidden by default",
    );
    map.insert(
        "压缩时默认排除 .DS_Store、__MACOSX 等文件",
        "Exclude .DS_Store, __MACOSX, etc. by default",
    );
    map.insert(
        "这些选项会作为新压缩任务的默认值。",
        "These options are used as defaults for new compression tasks.",
    );
    map.insert("预览侧栏", "Preview sidebar");
    map.insert(
        "新打开的压缩包窗口默认展开右侧预览侧栏",
        "New archive windows open with the preview sidebar expanded",
    );
    map.insert("悬浮预览", "Hover preview");
    map.insert(
        "新打开的压缩包窗口默认启用悬浮预览",
        "New archive windows enable hover preview by default",
    );
    map.insert(
        "请在系统设置的「登录项与扩展」中允许 ZipBox 启动。",
        "Allow ZipBox in System Settings > Login Items & Extensions.",
    );
    map.insert(
        "登录系统时启动 ZipBox，关闭窗口后仍可通过系统托盘打开。",
        "Start ZipBox at login; it stays available in the system tray after closing windows.",
    );
    map.insert("登录时启动", "Launch at login");
    map.insert("拖拽监听", "Drag monitoring");
    map.insert("拖动文件时自动显示灵动岛。关闭后仍可手动打开暂存区。", "Show the island automatically while dragging files. The staging area can still be opened manually when disabled.");
    map.insert("同名文件默认处理", "Default handling for existing files");
    map.insert(
        "解压完成后自动在文件管理器中显示目标文件夹",
        "Show the destination folder in the file manager after extraction",
    );
    map.insert(
        "这些选项会作为新解压对话框的默认值。",
        "These options are used as defaults for new extraction dialogs.",
    );
    map.insert("跨平台压缩包管理器", "Cross-platform archive manager");
    map.insert("浏览和解压 {}\n支持编辑非分卷的外层 ZIP 与 7Z（含加密压缩包）。", "Browse and extract {}\nEdits top-level ZIP and 7Z archives (including encrypted ones; not split archives).");
    map.insert("快速开始", "Quick start");
    map.insert("语言", "Language");
    map.insert("后台运行", "Background");
    map.insert("压缩", "Compression");
    map.insert("关于", "About");
    map.insert("昨天 {}", "Yesterday {}");
    map.insert("%m月%d日", "%b %d");
    map.insert(
        "当前平台暂不支持全局拖动监听",
        "Global drag monitoring is not supported on this platform",
    );
    map.insert(
        "无法用默认应用打开：{}",
        "Cannot open with the default app: {}",
    );
    map.insert(
        "当前平台不支持系统托盘",
        "The system tray is not supported on this platform",
    );
    map.insert(
        "当前平台不支持登录时启动",
        "Launch at login is not supported on this platform",
    );
    map.insert("排序：按{}，{}", "Sort: by {}, {}");
    map.insert("列表视图", "List view");
    map.insert("图标视图", "Icon view");
    map.insert(
        "请重试或选择其他压缩包。",
        "Try again or choose another archive.",
    );
    map.insert("正在打开压缩包", "Opening archive");
    map.insert("无法打开压缩包", "Cannot open archive");
    map.insert("重试", "Retry");
    map.insert("打开其他文件…", "Open another file…");
    map.insert(
        "松开以将 {} 个项目添加到{}",
        "Release to add {} items to {}",
    );
    map.insert("松开以添加到{}", "Release to add to {}");
    map.insert(
        "此压缩包不支持编辑，无法添加文件",
        "This archive cannot be edited, so files cannot be added",
    );
    map.insert(
        "侧栏仅支持预览单个文件",
        "The sidebar previews only one file at a time",
    );
    map.insert("选择一个文件以查看预览", "Select a file to preview");
    map.insert(
        "支持文本、图片与内部压缩包",
        "Supports text, images, and nested archives",
    );
    map.insert("用系统应用打开", "Open with system app");
    map.insert("压缩包图标视图", "Archive icon view");
    map.insert("另有 {} 个任务", "{} more tasks");
    map.insert("任务列表", "Task list");
    map.insert("筛选：仅文件、仅加密", "Filter: files only, encrypted only");
    map.insert("筛选：仅文件", "Filter: files only");
    map.insert("筛选：仅加密", "Filter: encrypted only");
    map.insert(
        "{} · {} 文件，{} 文件夹 · 原始 {}，压缩包 {} · 压缩率 {}",
        "{} · {} files, {} folders · original {}, archive {}, ratio {}",
    );
    map.insert("已选 {} 项 · {}", "{} selected · {}");
    map.insert("{} 项", "{} items");
    map.insert("有警告", "Has warnings");
    map.insert("任务记录", "Task history");
    map.insert(
        "双击列表中的文件以输入密码",
        "Double-click the file in the list to enter a password",
    );
    map.insert("双击进入文件夹", "Double-click to enter folder");
    map.insert("文件格式已登记", "File formats registered");
    map.insert("文件格式尚未登记", "File formats not registered");
    map.insert("刷新", "Refresh");
    map.insert("登记格式", "Register formats");
    map.insert("打开系统默认应用", "Open system default apps");
    map.insert("后缀", "Extension");
    map.insert("当前默认应用", "Current default app");
    map.insert("未设置", "Not set");
    map.insert("已设为默认", "Set as default");
    map.insert("等待系统确认…", "Waiting for system confirmation…");
    map.insert("设为默认", "Set as default");
    map.insert(
        "等待系统确认 .{} 的默认应用",
        "Waiting for system confirmation of the default app for .{}",
    );
    map.insert(
        "将 ZipBox 设为 .{} 的默认应用",
        "Set ZipBox as the default app for .{}",
    );
    map.insert("默认打开方式", "Default app");
    map.insert("支持的压缩格式", "Supported archive formats");
    map.insert("最小化窗口", "Minimize window");
    map.insert("还原窗口", "Restore window");
    map.insert("最大化窗口", "Maximize window");
    map.insert("关闭窗口", "Close window");
    map.insert(
        "关闭窗口。方向键可切换窗口控件",
        "Close window. Use arrow keys to switch window controls",
    );
    map.insert(
        "窗口控制，使用左右方向键切换",
        "Window controls; use left and right arrow keys to switch",
    );
    map.insert("{}，错误：{}", "{}, error: {}");
    map.insert("关闭对话框", "Close dialog");
    map.insert(
        "将内容解压到压缩包所在的目录。",
        "Extract contents into the archive's folder.",
    );
    map.insert(
        "在压缩包旁创建同名文件夹。",
        "Create a folder with the archive's name beside it.",
    );
    map.insert(
        "在首个选中项目所在的目录创建 ZIP 压缩包。",
        "Create a ZIP archive in the folder of the first selected item.",
    );
    map.insert(
        "在首个选中项目所在的目录创建 7z 压缩包。",
        "Create a 7z archive in the folder of the first selected item.",
    );
    map.insert(
        "选择压缩格式、保存位置和其他选项。",
        "Choose compression format, destination, and other options.",
    );
    map.insert("添加到暂存区", "Add to staging area");
    map.insert("好吃！", "Yum!");
    map.insert("松手投喂", "Drop to feed");
    map.insert("喂我", "Feed me");
    map.insert("正在打开暂存区…", "Opening staging area…");
    map.insert("把文件放下", "Drop files here");
    map.insert("拖动文件到我这里", "Drag files to me");
    map.insert("正在添加…", "Adding…");
    map.insert("已失效", "Expired");
    map.insert("从暂存区移除 {}", "Remove {} from staging area");
    map.insert("拖入文件", "Drop files");
    map.insert("0 项", "0 items");
    map.insert("{} 项 · {}", "{} items · {}");
    map.insert("设置", "Settings");
    map.insert("选择压缩级别", "Choose compression level");
    map.insert("显示", "Show");
    map.insert("关闭结果提示", "Dismiss result");
    map.insert("打开暂存文件夹", "Open staging folder");
    map.insert("更多压缩选项…", "More compression options…");
    map.insert("清空全部 {} 项？", "Clear all {} items?");
    map.insert("上一个文件", "Previous file");
    map.insert("下一个文件", "Next file");
    map.insert("清空暂存区？", "Clear staging area?");
    map.insert("清空暂存区", "Clear staging area");
    map.insert("松开以继续添加 {} 项", "Release to add {} more items");
    map.insert("松开以加入暂存区", "Release to add to staging area");
    map.insert("更多", "More");
    map.insert("压缩为", "Compress to");
    map.insert("文件夹名称无效", "Invalid folder name");
    map.insert("写入压缩包失败：{}", "Failed to write archive: {}");
    map.insert("写入目录失败：{}", "Failed to write directory: {}");
    map.insert("写入条目失败：{}", "Failed to write entry: {}");
    map.insert("写入 TAR 目录失败：{}", "Failed to write TAR directory: {}");
    map.insert("写入 TAR 失败：{}", "Failed to write TAR: {}");
    map.insert("完成 TAR 失败：{}", "Failed to finish TAR: {}");
    map.insert("找不到要压缩的文件", "No files found to compress");
    map.insert("写入 GZIP 失败：{}", "Failed to write GZIP: {}");
    map.insert("写入 BZIP2 失败：{}", "Failed to write BZIP2: {}");
    map.insert("写入 XZ 失败：{}", "Failed to write XZ: {}");
    map.insert("写入 ZSTD 失败：{}", "Failed to write ZSTD: {}");
    map.insert(
        "分卷大小不能小于 64 KB",
        "Volume size cannot be smaller than 64 KB",
    );
    map.insert("目标文件名称无效", "Invalid destination file name");
    map.insert(
        "目标文件或分卷已存在，请选择其他文件名",
        "Destination file or volume exists; choose another name",
    );
    map.insert("正在读取 {}", "Reading {}");
    map.insert(
        "压缩包为空，无法转换",
        "The archive is empty and cannot be converted",
    );
    map.insert(
        "请选择要压缩的文件或文件夹",
        "Select files or folders to compress",
    );
    map.insert("正在分析文件…", "Analyzing files…");
    map.insert("没有可压缩的文件", "No files to compress");
    map.insert(
        "只有 ZIP 和 7Z 压缩包支持编辑",
        "Only ZIP and 7Z archives support editing",
    );
    map.insert("写入 ZIP 注释失败：{}", "Failed to write ZIP comment: {}");
    map.insert("读取条目失败：{}", "Failed to read entry: {}");
    map.insert("添加目录失败：{}", "Failed to add directory: {}");
    map.insert("添加文件失败：{}", "Failed to add file: {}");
    map.insert("创建目录失败：{}", "Failed to create directory: {}");
    map.insert("读取复制条目失败：{}", "Failed to read copied entry: {}");
    map.insert("更新 ZIP 失败：{}", "Failed to update ZIP: {}");
    map.insert(
        "ZIP 包含重名条目，无法安全编辑",
        "ZIP contains duplicate names and cannot be edited safely",
    );
    map.insert(
        "不支持编辑带前导数据的 ZIP",
        "ZIP files with leading data cannot be edited",
    );
    map.insert(
        "无法唯一确认文件在 ZIP 中的位置",
        "Cannot uniquely locate the file in the ZIP",
    );
    map.insert("创建 7Z 目录失败：{}", "Failed to create 7Z directory: {}");
    map.insert("添加 7Z 目录失败：{}", "Failed to add 7Z directory: {}");
    map.insert("添加 7Z 文件失败：{}", "Failed to add 7Z file: {}");
    map.insert(
        "压缩包包含重名条目，无法安全编辑",
        "The archive contains duplicate names and cannot be edited safely",
    );
    map.insert(
        "无法唯一确认文件在压缩包中的位置",
        "Cannot uniquely locate the file in the archive",
    );
    map.insert(
        "已阻止通过符号链接写出：{}",
        "Blocked writing through symbolic link: {}",
    );
    map.insert("已跳过已存在的文件：{}", "Skipped existing file: {}");
    map.insert("解压数据读取失败：{}", "Failed to read extracted data: {}");
    map.insert(
        "校验失败（TAR 尾部）：{}",
        "Verification failed (TAR trailer): {}",
    );
    map.insert("ZIP 解压失败：{}", "ZIP extraction failed: {}");
    map.insert("7Z 解压失败：{}", "7Z extraction failed: {}");
    map.insert("RAR 解压失败：{}", "RAR extraction failed: {}");
    map.insert("ZIP 数据读取失败：{}", "Failed to read ZIP data: {}");
    map.insert(
        "无法把文件夹提取为文件",
        "Cannot extract a folder as a file",
    );
    map.insert(
        "无法把该条目提取为文件",
        "Cannot extract this entry as a file",
    );
    map.insert("CAB 数据读取失败：{}", "Failed to read CAB data: {}");
    map.insert(
        "此条目是不可预览的目录或链接",
        "This entry is a directory or link and cannot be previewed",
    );
    map.insert("XAR 数据读取失败：{}", "Failed to read XAR data: {}");
    map.insert(
        "RAR 内文件过大，无法预览",
        "The file inside RAR is too large to preview",
    );
    map.insert("读取数据失败：{}", "Failed to read data: {}");
    map.insert("文件夹无法预览", "Folders cannot be previewed");
    map.insert(
        "图像超过 256 MB，无法预览",
        "Images larger than 256 MB cannot be previewed",
    );
    map.insert("找不到首卷文件：{}", "First volume not found: {}");
    map.insert("缺少分卷文件：{}.{}", "Missing volume file: {}.{}");
    map.insert("条目 #{} 读取失败：{}", "Failed to read entry #{}: {}");
    map.insert("解压内容", "Extracted content");
    map.insert("无法读取 ISO9660 镜像", "Cannot read ISO9660 image");
    map.insert(
        "ISO 镜像为空或没有可读取的 ISO9660 文件系统",
        "ISO image is empty or has no readable ISO9660 file system",
    );
    map.insert(
        "RAR 暂不支持内容搜索",
        "Content search is not supported for RAR yet",
    );
    map.insert(
        "当前格式暂不支持内容搜索",
        "Content search is not supported for this format",
    );
    map.insert("读取 7Z 失败：{}", "Failed to read 7Z: {}");
    map.insert("需要密码", "Password required");
    map.insert("密码错误", "Incorrect password");
    map.insert("不支持的压缩格式", "Unsupported archive format");
    map.insert("点击格式右侧的「设为默认」。需要 Windows 确认时，请选择 ZipBox 并点击「始终」。", "Click \"Set as default\" next to a format. If Windows asks for confirmation, choose ZipBox and click \"Always\".");
    map.insert("解压到此处", "Extract here");
    map.insert("解压到同名文件夹", "Extract to folder");
    map.insert("添加到 ZIP", "Add to ZIP");
    map.insert("添加到 7z", "Add to 7z");
    map.insert("Finder 快速操作", "Finder Quick Actions");
    map.insert("Finder 服务", "Finder Services");
    map.insert("资源管理器", "File Explorer");
    map.insert(
        "Windows 11 可在「显示更多选项」中查看。",
        "On Windows 11, find it under \"Show more options\".",
    );
    map.insert(
        "菜单栏图标必须在主线程启动。",
        "The menu bar icon must be started on the main thread.",
    );
    map.insert(
        "无法创建 ZipBox 菜单栏图标。",
        "Cannot create the ZipBox menu bar icon.",
    );
    map.insert(
        "登录时启动需要 macOS 13 或更高版本。",
        "Launch at login requires macOS 13 or later.",
    );
    map.insert("无法获取 ZipBox 登录项。", "Cannot get ZipBox login items.");
    map.insert(
        "系统未找到 ZipBox 登录项。",
        "ZipBox login item not found in the system.",
    );
    map.insert(
        "无法读取 ZipBox 登录项状态（{}）。",
        "Cannot read ZipBox login item status ({}).",
    );
    map.insert(
        "请在系统设置的「登录项与扩展」中允许 ZipBox 登录时启动。",
        "Allow ZipBox to launch at login in System Settings > Login Items & Extensions.",
    );
    map.insert(
        "系统尚未完成登录项状态的更新。",
        "The system has not finished updating the login item status.",
    );
    map.insert(
        "无法读取用户临时目录",
        "Cannot read the user temporary directory",
    );
    map.insert("用户临时目录无效", "Invalid user temporary directory");
    map.insert(
        "ZipBox 临时目录不安全",
        "The ZipBox temporary directory is not secure",
    );
    map.insert(
        "ZipBox 临时目录已更改",
        "The ZipBox temporary directory changed",
    );
    map.insert(
        "ZipBox 启动请求过大。",
        "The ZipBox launch request is too large.",
    );
    map.insert(
        "无法准备 ZipBox 单实例：{}",
        "Cannot prepare ZipBox single instance: {}",
    );
    map.insert(
        "ZipBox 单实例通信失败：{}",
        "ZipBox single-instance communication failed: {}",
    );
    map.insert("启动请求未被接受", "The launch request was not accepted");
    map.insert(
        "等待 ZipBox 启动超时",
        "Timed out waiting for ZipBox to start",
    );
    map.insert(
        "ZipBox 通信路径已被占用",
        "The ZipBox communication path is already in use",
    );
    map.insert("请求读取超时", "Request read timed out");
    map.insert("请求不完整", "Incomplete request");
    map.insert(
        "暂存区拖动监听必须在主线程启动",
        "Staging drag monitoring must be started on the main thread",
    );
    map.insert(
        "请运行已打包的 ZipBox.app 后登记文件关联。",
        "Run the packaged ZipBox.app before registering file associations.",
    );
    map.insert("ZipBox 快速操作", "ZipBox Quick Actions");
    map.insert("{} 已被占用", "{} is already in use");
    map.insert(
        "此 macOS 版本无法在 ZipBox 中设置 Finder 快速操作。",
        "This macOS version cannot configure Finder Quick Actions from ZipBox.",
    );
    map.insert(
        "此 macOS 版本无法设置快速操作的显示位置。",
        "This macOS version cannot set the Quick Action location.",
    );
    map.insert(
        "无法读取用户主目录。",
        "Cannot read the user home directory.",
    );
    map.insert(
        "请运行已打包的 ZipBox.app 后开启 Finder 菜单。",
        "Run the packaged ZipBox.app before enabling the Finder menu.",
    );
    map.insert(
        "应用路径无法表示为文本。",
        "The app path cannot be represented as text.",
    );
    map.insert(
        "更新 Finder 菜单失败：{}",
        "Failed to update the Finder menu: {}",
    );
    map.insert(
        "Finder 尚未识别新安装的快速操作。",
        "Finder has not recognized the newly installed Quick Action yet.",
    );
    map.insert(
        "{} 移除快速操作失败：{}",
        "Failed to remove Quick Action {}: {}",
    );
    map.insert("ZipBox 解压到此处.workflow", "ZipBox Extract Here.workflow");
    map.insert("无法读取应用程序路径", "Cannot read the application path");
    map.insert(
        "文件关联登记失败（系统错误 {}）",
        "File association registration failed (system error {})",
    );
    map.insert(
        "系统无法识别 .{} 文件类型",
        "The system does not recognize .{} files",
    );
    map.insert(
        "系统未返回关联设置结果",
        "The system did not return an association result",
    );
    map.insert(
        "注册 ZipBox 窗口失败",
        "Failed to register the ZipBox window",
    );
    map.insert("创建 ZipBox 窗口失败", "Failed to create the ZipBox window");
    map.insert(
        "读取登录启动设置失败：{}",
        "Failed to read launch-at-login setting: {}",
    );
    map.insert(
        "ZipBox 登录启动项名称已被占用",
        "The ZipBox launch-at-login name is already in use",
    );
    map.insert(
        "更新登录启动设置失败：{}",
        "Failed to update launch-at-login setting: {}",
    );
    map.insert("创建托盘图标失败", "Failed to create tray icon");
    map.insert(
        "注册托盘恢复消息失败",
        "Failed to register tray restore message",
    );
    map.insert(
        "加载 ZipBox 托盘图标失败",
        "Failed to load the ZipBox tray icon",
    );
    map.insert(
        "读取 Windows 用户身份失败",
        "Failed to read Windows user identity",
    );
    map.insert(
        "读取 Windows 登录会话失败",
        "Failed to read Windows login session",
    );
    map.insert(
        "ZipBox 启动请求过大",
        "The ZipBox launch request is too large",
    );
    map.insert(
        "创建 ZipBox 实例锁失败：{}",
        "Failed to create ZipBox instance lock: {}",
    );
    map.insert(
        "无法连接正在运行的 ZipBox 实例",
        "Cannot connect to the running ZipBox instance",
    );
    map.insert(
        "正在运行的 ZipBox 未确认启动请求",
        "The running ZipBox did not acknowledge the launch request",
    );
    map.insert("菜单名称已被占用", "The menu name is already in use");
    map.insert("迁移右键菜单失败：{}", "Failed to migrate context menu: {}");
    map.insert("更新右键菜单失败：{}", "Failed to update context menu: {}");
    map.insert(
        "文件关联登记失败：{}",
        "File association registration failed: {}",
    );
    map.insert(
        "设置 .{} 的默认打开方式失败：{}",
        "Failed to set the default app for .{}: {}",
    );
    map.insert(
        "无法打开 Windows 默认应用设置：{}",
        "Cannot open Windows default apps settings: {}",
    );
    map.insert(
        "系统未注册默认应用选择器",
        "The system default-app picker is not registered",
    );
    map.insert(
        "无法启动系统默认应用选择器",
        "Cannot start the system default-app picker",
    );
    map.insert(
        "默认应用选择器不可用",
        "The default-app picker is unavailable",
    );
    map.insert(
        "打开系统确认窗口失败（0x{}）",
        "Failed to open the system confirmation dialog (0x{})",
    );
    map
});

pub fn tr(zh: &'static str) -> &'static str {
    match language() {
        Language::ZhCn => zh,
        Language::En => EN.get(zh).copied().unwrap_or(zh),
    }
}

pub fn fill_template(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    let mut index = 0;
    while let Some(position) = rest.find("{}") {
        out.push_str(&rest[..position]);
        if let Some(arg) = args.get(index) {
            out.push_str(arg);
        } else {
            out.push_str("{}");
        }
        index += 1;
        rest = &rest[position + 2..];
    }
    out.push_str(rest);
    out
}

pub fn tf(zh: &'static str, args: &[&str]) -> String {
    fill_template(tr(zh), args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_detection_prefers_chinese_tags() {
        assert_eq!(Language::from_locale(Some("zh-CN")), Language::ZhCn);
        assert_eq!(Language::from_locale(Some("zh_CN.UTF-8")), Language::ZhCn);
        assert_eq!(Language::from_locale(Some("en-US")), Language::En);
        assert_eq!(Language::from_locale(None), Language::En);
    }

    #[test]
    fn english_lookup_and_template_substitution() {
        set_language(Language::En);
        assert_eq!(tr("取消"), "Cancel");
        assert_eq!(tf("已选择 {} 项", &["3"]), "3 items selected");
        set_language(Language::ZhCn);
        assert_eq!(tr("取消"), "取消");
        assert_eq!(tf("已选择 {} 项", &["3"]), "已选择 3 项");
    }

    #[test]
    fn english_catalog_keeps_placeholder_counts() {
        for (zh, en) in EN.iter() {
            assert_eq!(
                zh.matches("{}").count(),
                en.matches("{}").count(),
                "placeholder mismatch for {zh:?} => {en:?}"
            );
        }
    }

    #[test]
    fn template_fill_replaces_placeholders_in_order() {
        assert_eq!(
            fill_template("saved {} items to {}", &["3", "out"]),
            "saved 3 items to out"
        );
        assert_eq!(
            fill_template("literal {} suffix", &["x"]),
            "literal x suffix"
        );
    }
}
