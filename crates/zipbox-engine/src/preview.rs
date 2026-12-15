use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use super::extract::{extract_entry_to, read_entry_bytes};
use super::types::{ArchiveEntry, ArchiveFormat, EngineResult, OpenedArchive};

pub const QUICK_LOOK_TEXT_LIMIT: usize = 768 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl TextEncoding {
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf8Bom => [b"\xef\xbb\xbf", text.as_bytes()].concat(),
            Self::Utf16Le => [0xff, 0xfe]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
                .collect(),
            Self::Utf16Be => [0xfe, 0xff]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
                .collect(),
        }
    }
}

pub fn preserve_line_endings<'a>(original: &str, edited: &'a str) -> Cow<'a, str> {
    let original = original.as_bytes();
    let has_crlf = original.windows(2).any(|pair| pair == b"\r\n");
    let has_other_endings = original.iter().enumerate().any(|(index, byte)| match byte {
        b'\n' => index == 0 || original[index - 1] != b'\r',
        b'\r' => original.get(index + 1) != Some(&b'\n'),
        _ => false,
    });
    if has_crlf && !has_other_endings {
        Cow::Owned(edited.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(edited)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoKind {
    Pdf,
    Audio,
    Video,
    Font,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoField {
    Format,
    Version,
    SampleRate,
    Channels,
    BitDepth,
}

#[derive(Debug, Clone)]
pub struct PreviewInfo {
    pub kind: InfoKind,
    pub bytes: u64,
    pub details: Vec<(InfoField, String)>,
}

#[derive(Debug, Clone)]
pub enum PreviewPayload {
    Text {
        content: String,
        truncated: bool,
        bytes: u64,
        encoding: Option<TextEncoding>,
    },
    Markdown {
        content: String,
        truncated: bool,
        bytes: u64,
        encoding: Option<TextEncoding>,
    },
    Image {
        path: PathBuf,
    },
    Info(PreviewInfo),
    Binary {
        hex: String,
        #[allow(dead_code)]
        bytes: u64,
        #[allow(dead_code)]
        truncated: bool,
    },
    Archive {
        format: ArchiveFormat,
        size: u64,
    },
    Unsupported {
        reason: String,
    },
}

fn info_kind(ext: &str) -> Option<InfoKind> {
    match ext.to_ascii_lowercase().as_str() {
        "pdf" => Some(InfoKind::Pdf),
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "opus" | "wma" | "aiff" | "aif"
        | "ape" => Some(InfoKind::Audio),
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "ts"
        | "3gp" => Some(InfoKind::Video),
        "ttf" | "otf" | "woff" | "woff2" => Some(InfoKind::Font),
        _ => None,
    }
}

fn info_details(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    extension: &str,
    kind: InfoKind,
    password: Option<&str>,
) -> EngineResult<Vec<(InfoField, String)>> {
    let mut details = vec![(InfoField::Format, extension.to_ascii_uppercase())];
    match (kind, extension) {
        (InfoKind::Pdf, _) => {
            let (bytes, _) = read_entry_bytes(archive, entry, 16, password)?;
            if bytes.starts_with(b"%PDF-") {
                let version: String = bytes[5..]
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit() || **byte == b'.')
                    .map(|byte| *byte as char)
                    .collect();
                if !version.is_empty() {
                    details.push((InfoField::Version, format!("PDF {version}")));
                }
            }
        }
        (InfoKind::Audio, "wav") => {
            let (bytes, _) = read_entry_bytes(archive, entry, 64, password)?;
            if bytes.len() >= 36
                && &bytes[0..4] == b"RIFF"
                && &bytes[8..12] == b"WAVE"
                && &bytes[12..16] == b"fmt "
            {
                let channels = u16::from_le_bytes([bytes[22], bytes[23]]);
                let sample_rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
                let bits = u16::from_le_bytes([bytes[34], bytes[35]]);
                if sample_rate > 0 {
                    details.push((InfoField::SampleRate, format!("{sample_rate} Hz")));
                }
                if channels > 0 {
                    details.push((InfoField::Channels, channels.to_string()));
                }
                if bits > 0 {
                    details.push((InfoField::BitDepth, format!("{bits} bit")));
                }
            }
        }
        _ => {}
    }
    Ok(details)
}

fn image_format(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some("PNG"),
        "jpg" | "jpeg" => Some("JPEG"),
        "gif" => Some("GIF"),
        "webp" => Some("WebP"),
        "bmp" => Some("BMP"),
        "ico" => Some("ICO"),
        "tif" | "tiff" => Some("TIFF"),
        "svg" => Some("SVG"),
        "avif" => Some("AVIF"),
        "heic" => Some("HEIC"),
        _ => None,
    }
}

pub fn is_image_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| image_format(extension).is_some())
}

fn is_text_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "markdown"
            | "json"
            | "jsonc"
            | "xml"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "less"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "vue"
            | "svelte"
            | "rs"
            | "py"
            | "rb"
            | "go"
            | "java"
            | "kt"
            | "kts"
            | "swift"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "hpp"
            | "m"
            | "mm"
            | "cs"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "bat"
            | "cmd"
            | "sql"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "cfg"
            | "conf"
            | "properties"
            | "log"
            | "csv"
            | "tsv"
            | "lock"
            | "gitignore"
            | "dockerfile"
            | "makefile"
            | "license"
            | "readme"
            | "plist"
            | "gradle"
            | "tex"
            | "diff"
            | "patch"
    )
}

fn has_binary_content(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return false;
    }
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0) {
        return true;
    }
    let controls = sample
        .iter()
        .filter(|b| **b < 0x09 || (**b > 0x0d && **b < 0x20))
        .count();
    controls > sample.len() / 20 && !sample.is_empty()
}

fn decode_text(bytes: &[u8]) -> Option<(String, Option<TextEncoding>)> {
    if let Some(content) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        return std::str::from_utf8(content)
            .ok()
            .map(|text| (text.to_string(), Some(TextEncoding::Utf8Bom)));
    }
    for (bom, decoder, encoding) in [
        ([0xff, 0xfe], encoding_rs::UTF_16LE, TextEncoding::Utf16Le),
        ([0xfe, 0xff], encoding_rs::UTF_16BE, TextEncoding::Utf16Be),
    ] {
        if let Some(content) = bytes.strip_prefix(&bom) {
            let (text, had_errors) = decoder.decode_without_bom_handling(content);
            return Some((text.into_owned(), (!had_errors).then_some(encoding)));
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some((text.to_string(), Some(TextEncoding::Utf8)));
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let encoding = detector.guess(None, true);
    let (text, _, had_errors) = encoding.decode(bytes);
    if had_errors {
        let (fallback, _, fallback_errors) = encoding_rs::GB18030.decode(bytes);
        if !fallback_errors {
            return Some((fallback.into_owned(), None));
        }
        None
    } else {
        Some((text.into_owned(), None))
    }
}

fn hex_dump(bytes: &[u8], max: usize) -> String {
    let bytes = &bytes[..bytes.len().min(max)];
    let mut out = String::with_capacity(bytes.len() * 4);
    for (row, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", row * 16));
        for i in 0..16 {
            if let Some(b) = chunk.get(i) {
                out.push_str(&format!("{b:02x} "));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for b in chunk {
            let c = *b as char;
            out.push(if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '.'
            });
        }
        out.push_str("|\n");
    }
    out
}

fn cache_path(cache_dir: &Path, archive: &OpenedArchive, entry: &ArchiveEntry) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    archive.physical_path.hash(&mut hasher);
    entry.path.hash(&mut hasher);
    entry.size.hash(&mut hasher);
    let hash = hasher.finish();
    let raw_name = entry.name();
    let safe_name: String = raw_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    cache_dir.join(format!("{hash:016x}-{safe_name}"))
}

pub fn preview_entry(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    cache_dir: &Path,
    password: Option<&str>,
    max_text: usize,
) -> EngineResult<PreviewPayload> {
    if entry.is_dir {
        return Ok(PreviewPayload::Unsupported {
            reason: zipbox_i18n::tr("文件夹无法预览").to_string(),
        });
    }
    if let Some(format) = ArchiveFormat::from_path(Path::new(&entry.path)) {
        return Ok(PreviewPayload::Archive {
            format,
            size: entry.size,
        });
    }
    let extension = entry.extension().unwrap_or_default().to_ascii_lowercase();
    std::fs::create_dir_all(cache_dir)?;
    if let Some(format) = image_format(&extension) {
        if entry.size > 256 * 1024 * 1024 {
            return Ok(PreviewPayload::Unsupported {
                reason: zipbox_i18n::tr("图像超过 256 MB，无法预览").to_string(),
            });
        }
        let path = cache_path(cache_dir, archive, entry);
        if !path.exists() || std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == 0 {
            extract_entry_to(archive, entry, &path, password)?;
        }
        let _ = format;
        return Ok(PreviewPayload::Image { path });
    }
    if let Some(kind) = info_kind(&extension) {
        let details = info_details(archive, entry, &extension, kind, password)?;
        return Ok(PreviewPayload::Info(PreviewInfo {
            kind,
            bytes: entry.size,
            details,
        }));
    }

    let is_markdown = extension == "md" || extension == "markdown";
    let known_text = is_text_extension(&extension);
    let limit = max_text.max(1024);
    let (bytes, truncated) = read_entry_bytes(archive, entry, limit, password)?;
    let bytes_len = bytes.len() as u64;
    let binary = has_binary_content(&bytes);
    if !binary && let Some((content, encoding)) = decode_text(&bytes) {
        let truncated = truncated || entry.size != bytes_len;
        let encoding = encoding.filter(|_| !truncated && !content.contains('\0'));
        if is_markdown {
            return Ok(PreviewPayload::Markdown {
                content,
                truncated,
                bytes: entry.size,
                encoding,
            });
        }
        if known_text || looks_like_text(archive, entry) {
            return Ok(PreviewPayload::Text {
                content,
                truncated,
                bytes: entry.size,
                encoding,
            });
        }
    }
    Ok(PreviewPayload::Binary {
        hex: hex_dump(&bytes, 4096),
        bytes: entry.size,
        truncated: truncated || entry.size > bytes_len,
    })
}

fn looks_like_text(archive: &OpenedArchive, entry: &ArchiveEntry) -> bool {
    let _ = archive;
    let name = entry.name().to_ascii_lowercase();
    matches!(
        name.as_str(),
        "readme"
            | "license"
            | "licence"
            | "changelog"
            | "makefile"
            | "dockerfile"
            | "cmakelists.txt"
            | ".gitignore"
            | ".env"
            | ".editorconfig"
    ) || name.starts_with("readme.")
        || name.starts_with("license.")
}
