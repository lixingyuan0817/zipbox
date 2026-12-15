use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tempfile::TempDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    Rar,
    Iso,
    Cab,
    Xar,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    Gzip,
    Bzip2,
    Xz,
    Zstd,
}

impl ArchiveFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
            Self::Rar => "RAR",
            Self::Iso => "ISO",
            Self::Cab => "CAB",
            Self::Xar => "XAR",
            Self::Tar => "TAR",
            Self::TarGz => "TAR.GZ",
            Self::TarBz2 => "TAR.BZ2",
            Self::TarXz => "TAR.XZ",
            Self::TarZst => "TAR.ZST",
            Self::Gzip => "GZIP",
            Self::Bzip2 => "BZIP2",
            Self::Xz => "XZ",
            Self::Zstd => "ZSTD",
        }
    }

    pub fn is_tar(self) -> bool {
        matches!(
            self,
            Self::Tar | Self::TarGz | Self::TarBz2 | Self::TarXz | Self::TarZst
        )
    }

    pub fn is_single_stream(self) -> bool {
        matches!(self, Self::Gzip | Self::Bzip2 | Self::Xz | Self::Zstd)
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        Self::from_name(&path.file_name()?.to_string_lossy())
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let name = split_volume_name(name).map_or(name, |(base, _)| base);
        let name = name.to_ascii_lowercase();
        if name.ends_with(".tar.gz") || name.ends_with(".tgz") || name.ends_with(".tar.z") {
            return Some(Self::TarGz);
        }
        if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") || name.ends_with(".tbz") {
            return Some(Self::TarBz2);
        }
        if name.ends_with(".tar.xz") || name.ends_with(".txz") {
            return Some(Self::TarXz);
        }
        if name.ends_with(".tar.zst") || name.ends_with(".tzst") {
            return Some(Self::TarZst);
        }
        if name.ends_with(".tar") {
            return Some(Self::Tar);
        }
        let ext = name.rsplit('.').next().unwrap_or_default();
        match ext {
            "zip" | "zipx" | "jar" | "apk" | "epub" | "cbz" | "docx" | "xlsx" | "pptx" | "odt"
            | "ods" | "odp" | "pages" | "numbers" | "key" => Some(Self::Zip),
            "7z" => Some(Self::SevenZ),
            "rar" | "r00" | "r01" => Some(Self::Rar),
            "iso" => Some(Self::Iso),
            "cab" => Some(Self::Cab),
            "xar" | "pkg" => Some(Self::Xar),
            "gz" => Some(Self::Gzip),
            "bz2" => Some(Self::Bzip2),
            "xz" => Some(Self::Xz),
            "zst" => Some(Self::Zstd),
            _ => {
                if name.contains(".part") && name.ends_with(".rar") {
                    Some(Self::Rar)
                } else {
                    None
                }
            }
        }
    }

    pub fn detect_file(path: &Path) -> Option<Self> {
        Self::from_path(path)
            .or_else(|| first_volume_path(path).and_then(|first| sniff_format(&first)))
            .or_else(|| sniff_format(path))
    }
}

pub(super) fn split_volume_name(name: &str) -> Option<(&str, usize)> {
    let (base, suffix) = name.rsplit_once('.')?;
    let index = suffix.parse::<usize>().ok()?;
    if base.is_empty() || index == 0 || suffix != format!("{index:03}") {
        return None;
    }
    Some((base, index))
}

pub fn first_volume_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let (base, index) = split_volume_name(name)?;
    let first = path.with_file_name(format!("{base}.001"));
    if index == 1 || ArchiveFormat::from_name(base).is_some() || sniff_format(&first).is_some() {
        Some(first)
    } else {
        None
    }
}

pub fn sniff_format(path: &Path) -> Option<ArchiveFormat> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; 0x8006];
    let n = file.read(&mut head).ok()?;
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04")
        || head.starts_with(b"PK\x05\x06")
        || head.starts_with(b"PK\x07\x08")
    {
        return Some(ArchiveFormat::Zip);
    }
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Some(ArchiveFormat::SevenZ);
    }
    if head.starts_with(b"Rar!\x1a\x07") {
        return Some(ArchiveFormat::Rar);
    }
    if head.starts_with(b"MSCF") {
        return Some(ArchiveFormat::Cab);
    }
    if head.starts_with(b"xar!") {
        return Some(ArchiveFormat::Xar);
    }
    if head.len() > 0x8006 && &head[0x8001..0x8006] == b"CD001" {
        return Some(ArchiveFormat::Iso);
    }
    if head.starts_with(&[0x1f, 0x8b]) {
        return Some(ArchiveFormat::Gzip);
    }
    if head.starts_with(b"BZh") {
        return Some(ArchiveFormat::Bzip2);
    }
    if head.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0x00]) {
        return Some(ArchiveFormat::Xz);
    }
    if head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Some(ArchiveFormat::Zstd);
    }
    if head.len() > 262 && &head[257..262] == b"ustar" {
        return Some(ArchiveFormat::Tar);
    }
    None
}

#[derive(Clone, Debug)]
pub struct ArchiveEntry {
    pub index: usize,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub compressed_size: Option<u64>,
    pub modified: Option<i64>,
    #[allow(dead_code)]
    pub crc: Option<u32>,
    pub encrypted: bool,
    pub is_symlink: bool,
    pub mode: Option<u32>,
}

impl ArchiveEntry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn parent(&self) -> &str {
        match self.path.rfind('/') {
            Some(i) => &self.path[..i],
            None => "",
        }
    }

    pub fn extension(&self) -> Option<&str> {
        if self.is_dir {
            return None;
        }
        let name = self.name();
        name.rsplit_once('.')
            .map(|(_, ext)| ext)
            .filter(|e| !e.is_empty())
    }

    pub fn is_archive(&self) -> bool {
        !self.is_dir
            && (self
                .path
                .rsplit('/')
                .next()
                .and_then(|name| ArchiveFormat::from_path(Path::new(name)))
                .is_some())
    }
}

#[derive(Clone)]
pub struct OpenedArchive {
    pub format: ArchiveFormat,
    pub physical_path: PathBuf,
    pub display_path: PathBuf,
    pub display_name: String,
    pub entries: Vec<ArchiveEntry>,
    pub(crate) entry_index: HashMap<String, usize>,
    pub encrypted: bool,
    #[allow(dead_code)]
    pub encrypted_headers: bool,
    pub is_split: bool,
    pub physical_size: u64,
    pub total_size: u64,
    pub comment: Option<String>,
    pub warnings: Vec<String>,
    #[allow(dead_code)]
    pub temp: Option<Arc<TempDir>>,
}

impl OpenedArchive {
    pub fn file_count(&self) -> usize {
        self.entries.iter().filter(|e| !e.is_dir).count()
    }

    pub fn dir_count(&self) -> usize {
        self.entries.iter().filter(|e| e.is_dir).count()
    }

    pub fn entry_by_path(&self, path: &str) -> Option<&ArchiveEntry> {
        self.entry_index
            .get(path)
            .and_then(|index| self.entries.get(*index))
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProgressUpdate {
    pub done: u64,
    pub total: u64,
    pub current: String,
    pub files_done: usize,
    pub files_total: usize,
}

impl ProgressUpdate {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }
}

pub type ProgressCallback<'a> = &'a mut dyn FnMut(ProgressUpdate);

#[derive(Debug)]
pub enum EngineError {
    PasswordRequired,
    WrongPassword,
    Cancelled,
    UnsupportedFormat,
    Message(String),
    Io(std::io::Error),
}

impl EngineError {
    pub fn message(msg: impl Into<String>) -> Self {
        Self::Message(msg.into())
    }
}

impl From<std::io::Error> for EngineError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PasswordRequired => f.write_str(zipbox_i18n::tr("需要密码")),
            Self::WrongPassword => f.write_str(zipbox_i18n::tr("密码错误")),
            Self::Cancelled => f.write_str(zipbox_i18n::tr("操作已取消")),
            Self::UnsupportedFormat => f.write_str(zipbox_i18n::tr("不支持的压缩格式")),
            Self::Message(message) => f.write_str(message),
            Self::Io(error) => std::fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

pub type EngineResult<T> = Result<T, EngineError>;

pub fn normalize_entry_path(input: &str) -> Option<String> {
    let input = input.replace('\\', "/");
    let mut parts = Vec::new();
    for part in input.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            _ => parts.push(part.trim_end_matches('\0')),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

pub fn system_time_to_unix(t: std::time::SystemTime) -> Option<i64> {
    t.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}
