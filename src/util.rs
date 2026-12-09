use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, TimeZone};
use gpui_kit::assets::IconName;
use gpui_kit::{Hsla, rgb};

pub fn color(rgb_value: u32, alpha: f32) -> Hsla {
    let mut color: Hsla = rgb(rgb_value).into();
    color.a = alpha;
    color
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

pub fn format_size_opt(bytes: Option<u64>) -> String {
    bytes.map(format_size).unwrap_or_else(|| "—".to_string())
}

pub fn format_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

pub fn format_ratio(uncompressed: u64, compressed: u64) -> String {
    if uncompressed == 0 || compressed == 0 {
        return "—".to_string();
    }
    let ratio = 1.0 - compressed as f64 / uncompressed as f64;
    if ratio <= 0.001 {
        "0%".to_string()
    } else {
        format!("{:.0}%", ratio * 100.0)
    }
}

pub fn format_date(timestamp: Option<i64>) -> String {
    let Some(ts) = timestamp else {
        return "—".to_string();
    };
    let Some(dt) = Local.timestamp_opt(ts, 0).single() else {
        return "—".to_string();
    };
    let now = Local::now();
    let date = dt.date_naive();
    let today = now.date_naive();
    if date == today {
        dt.format("%H:%M").to_string()
    } else if (today - date).num_days() == 1 {
        format!("昨天 {}", dt.format("%H:%M"))
    } else if date.year() == today.year() {
        dt.format("%m月%d日").to_string()
    } else {
        dt.format("%Y/%m/%d").to_string()
    }
}

pub fn format_date_full(timestamp: Option<i64>) -> String {
    timestamp
        .and_then(|ts| Local.timestamp_opt(ts, 0).single())
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "—".to_string())
}

pub struct FileVisual {
    pub icon: IconName,
    pub color: Hsla,
    pub label: &'static str,
}

pub fn file_visual_for(path: &str, is_dir: bool, accent: Hsla, dark: bool) -> FileVisual {
    if is_dir {
        return FileVisual {
            icon: IconName::Folder,
            color: accent,
            label: "文件夹",
        };
    }
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let system = crate::theme::SystemColors::new(dark);
    let neutral = color(if dark { 0xA3A3A3 } else { 0x737373 }, 1.0);
    let (icon, tint, label) = match ext.as_str() {
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "tgz" | "tbz2" | "txz"
        | "tzst" | "jar" | "apk" | "epub" | "cbz" | "zipx" | "xar" | "pkg" | "iso" | "cab" => {
            (IconName::FileArchive, system.yellow, "压缩包")
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "svg"
        | "avif" | "heic" => (IconName::FileImage, system.blue, "图像"),
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" => {
            (IconName::FileVideoCamera, system.blue, "视频")
        }
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" => {
            (IconName::FileMusic, system.blue, "音频")
        }
        "rs" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "go" | "java" | "kt"
        | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "rb" | "php" | "sh" | "zsh"
        | "bash" | "sql" | "html" | "css" | "scss" | "less" | "vue" | "svelte" => {
            (IconName::FileCode, system.blue, "代码")
        }
        "json" | "jsonc" | "xml" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "plist"
        | "lock" => (IconName::FileBraces, system.blue, "配置"),
        "csv" | "tsv" | "xls" | "xlsx" | "numbers" => {
            (IconName::FileSpreadsheet, system.green, "表格")
        }
        "pdf" => (IconName::FileText, system.red, "PDF"),
        "md" | "markdown" | "txt" | "log" | "rtf" => (IconName::FileText, neutral, "文本"),
        "doc" | "docx" | "pages" => (IconName::FileText, system.blue, "文稿"),
        "ppt" | "pptx" | "key" => (IconName::FileText, system.yellow, "演示文稿"),
        "dmg" | "exe" | "msi" | "deb" | "rpm" => (IconName::FileBox, neutral, "安装包"),
        _ => (IconName::File, neutral, "文件"),
    };
    FileVisual {
        icon,
        color: tint,
        label,
    }
}

pub fn archive_stem(path: &Path) -> String {
    let mut name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Archive".to_string());
    if name.to_ascii_lowercase().ends_with(".001") {
        name.truncate(name.len() - 4);
    }
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".txz", ".tzst", ".zip",
        ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".zst", ".001",
    ] {
        if lower.ends_with(suffix) {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    name
}

pub fn unique_dir(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Archive".to_string());
    for n in 2..10_000 {
        let candidate = parent.join(format!("{stem} ({n})"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}-copy"))
}

pub fn unique_file(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Archive".to_string());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 2..10_000 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}-copy{ext}"))
}

pub fn default_archive_dest(sources: &[PathBuf], extension: &str) -> PathBuf {
    let Some(first) = sources.first() else {
        return Path::new("Archive.zip").to_path_buf();
    };
    let parent = first.parent().unwrap_or_else(|| Path::new("."));
    let mut stem = if first.is_dir() {
        first
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Archive".to_string())
    } else {
        archive_stem(first)
    };
    if stem.is_empty() {
        stem = "Archive".to_string();
    }
    unique_file(&parent.join(format!("{stem}.{extension}")))
}

pub fn replace_extension(path: &Path, extension: &str) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = archive_stem(path);
    parent.join(format!("{stem}.{extension}"))
}

pub fn glob_or_contains(haystack: &str, query: &str) -> bool {
    let haystack = haystack.to_lowercase();
    let query = query.to_lowercase();
    if query.is_empty() {
        return true;
    }
    if query.contains('*') || query.contains('?') {
        glob_match(query.as_bytes(), haystack.as_bytes())
    } else {
        haystack.contains(&query)
    }
}

fn glob_match(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(s) = star {
            p = s + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

pub fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let parent = path.parent().unwrap_or(path);
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}

pub fn open_in_file_manager(path: &Path) {
    let target = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let _ = open::that(target);
}

pub fn cache_safe_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    if safe.is_empty() {
        "item".to_string()
    } else {
        safe
    }
}

pub fn supported_formats_text() -> &'static str {
    "ZIP · 7Z · RAR · ISO · CAB · XAR/PKG · TAR · GZ · BZ2 · XZ · ZST"
}

pub(crate) fn copyable_entry(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !metadata.file_type().is_symlink() && (metadata.is_file() || metadata.is_dir())
}

pub fn copy_recursive(
    src: &Path,
    dest: &Path,
    progress: &mut dyn FnMut(u64),
    cancel: &std::sync::atomic::AtomicBool,
) -> std::io::Result<()> {
    use std::sync::atomic::Ordering;
    if cancel.load(Ordering::Relaxed) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cancelled",
        ));
    }
    let meta = std::fs::symlink_metadata(src)?;
    if !copyable_entry(&meta) {
        return Ok(());
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let name = entry.file_name();
            copy_recursive(&entry.path(), &dest.join(name), progress, cancel)?;
        }
    } else {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut input = std::fs::File::open(src)?;
        let mut output = std::fs::File::create(dest)?;
        let mut buffer = [0u8; 128 * 1024];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "cancelled",
                ));
            }
            let n = std::io::Read::read(&mut input, &mut buffer)?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut output, &buffer[..n])?;
            progress(n as u64);
        }
    }
    Ok(())
}

pub fn path_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !copyable_entry(&meta) {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            total = total.saturating_add(path_size(&entry.path()));
        }
    }
    total
}
