use std::ops::Range;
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

pub struct FileVisual {
    pub icon: IconName,
    pub color: Hsla,
}

pub fn file_visual_for(path: &str, is_dir: bool, accent: Hsla, dark: bool) -> FileVisual {
    if is_dir {
        return FileVisual {
            icon: IconName::Folder,
            color: accent,
        };
    }
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let system = crate::theme::SystemColors::new(dark);
    let neutral = color(if dark { 0xA3A3A3 } else { 0x737373 }, 1.0);
    let (icon, tint) = match ext.as_str() {
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "tgz" | "tbz2" | "txz"
        | "tzst" | "jar" | "apk" | "epub" | "cbz" | "zipx" | "xar" | "pkg" | "iso" | "cab" => {
            (IconName::FileArchive, system.yellow)
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "svg"
        | "avif" | "heic" => (IconName::FileImage, system.blue),
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" => (IconName::FileVideoCamera, system.blue),
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" => (IconName::FileMusic, system.blue),
        "rs" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "go" | "java" | "kt"
        | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "rb" | "php" | "sh" | "zsh"
        | "bash" | "sql" | "html" | "css" | "scss" | "less" | "vue" | "svelte" => {
            (IconName::FileCode, system.blue)
        }
        "json" | "jsonc" | "xml" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "plist"
        | "lock" => (IconName::FileBraces, system.blue),
        "csv" | "tsv" | "xls" | "xlsx" | "numbers" => (IconName::FileSpreadsheet, system.green),
        "pdf" => (IconName::FileText, system.red),
        "md" | "markdown" | "txt" | "log" | "rtf" => (IconName::FileText, neutral),
        "doc" | "docx" | "pages" => (IconName::FileText, system.blue),
        "ppt" | "pptx" | "key" => (IconName::FileText, system.yellow),
        "dmg" | "exe" | "msi" | "deb" | "rpm" => (IconName::FileBox, neutral),
        _ => (IconName::File, neutral),
    };
    FileVisual { icon, color: tint }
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

/// Case-insensitive comparison that orders embedded digit runs numerically,
/// so "file2" sorts before "file10" and "01" ties with "1".
pub(crate) fn natural_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    fn take_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
        let mut digits = String::new();
        while let Some(&c) = chars.peek() {
            if !c.is_ascii_digit() {
                break;
            }
            digits.push(c);
            chars.next();
        }
        digits
    }

    let left = left.to_lowercase();
    let right = right.to_lowercase();
    let mut left = left.chars().peekable();
    let mut right = right.chars().peekable();
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(lc), Some(rc)) if lc.is_ascii_digit() && rc.is_ascii_digit() => {
                let lrun = take_digits(&mut left);
                let rrun = take_digits(&mut right);
                let lrun = lrun.trim_start_matches('0');
                let rrun = rrun.trim_start_matches('0');
                let ordering = lrun.len().cmp(&rrun.len()).then_with(|| lrun.cmp(rrun));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (Some(lc), Some(rc)) => {
                let ordering = lc.cmp(&rc);
                if ordering != Ordering::Equal {
                    return ordering;
                }
                left.next();
                right.next();
            }
        }
    }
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

pub(crate) fn search_highlight_ranges(text: &str, lowercase_query: &str) -> Vec<Range<usize>> {
    if lowercase_query.is_empty() {
        return Vec::new();
    }
    let lowercase = text.to_lowercase();
    let mut matches: Vec<_> = lowercase_query
        .split(['*', '?'])
        .filter(|term| !term.is_empty())
        .flat_map(|term| {
            lowercase
                .match_indices(term)
                .map(|(start, matched)| start..start + matched.len())
        })
        .collect();
    if matches.is_empty() {
        return matches;
    }
    matches.sort_unstable_by_key(|range| range.start);

    // Lowercasing can change byte offsets, including within a single character.
    let offsets: Vec<_> = (!text.is_ascii())
        .then(|| {
            let mut offset = 0;
            text.char_indices()
                .map(|(start, character)| {
                    let pair = (start, offset);
                    offset += character.to_lowercase().map(char::len_utf8).sum::<usize>();
                    pair
                })
                .chain(std::iter::once((text.len(), lowercase.len())))
                .collect()
        })
        .unwrap_or_default();
    let mut highlights: Vec<Range<usize>> = Vec::new();
    for mut range in matches {
        if !offsets.is_empty() {
            let start = offsets.partition_point(|&(_, offset)| offset <= range.start) - 1;
            let end = offsets.partition_point(|&(_, offset)| offset < range.end);
            range = offsets[start].0..offsets[end].0;
        }
        if let Some(previous) = highlights.last_mut()
            && range.start <= previous.end
        {
            previous.end = previous.end.max(range.end);
        } else {
            highlights.push(range);
        }
    }
    highlights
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

#[cfg(test)]
mod tests {
    use super::{natural_cmp, search_highlight_ranges};
    use std::cmp::Ordering;

    #[test]
    fn natural_cmp_orders_digit_runs_numerically() {
        assert_eq!(natural_cmp("file2", "file10"), Ordering::Less);
        assert_eq!(natural_cmp("File10", "file2"), Ordering::Greater);
        assert_eq!(natural_cmp("a1b10", "a1b2"), Ordering::Greater);
        assert_eq!(natural_cmp("version01", "version1"), Ordering::Equal);
        assert_eq!(natural_cmp("readme", "readme2"), Ordering::Less);
        assert_eq!(natural_cmp("报告10", "报告2"), Ordering::Greater);
    }

    #[test]
    fn search_highlights_use_original_utf8_boundaries() {
        let text = "报告/İnDex-INDEX.TXT";
        let matches = search_highlight_ranges(text, "*i*txt")
            .into_iter()
            .map(|range| &text[range])
            .collect::<Vec<_>>();
        assert_eq!(matches, ["İ", "I", "TXT"]);
    }
}
