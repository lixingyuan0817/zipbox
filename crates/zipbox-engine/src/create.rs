use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use walkdir::WalkDir;

use super::types::{
    EngineError, EngineResult, OpenedArchive, ProgressCallback, ProgressUpdate,
    normalize_entry_path, system_time_to_unix,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreateFormat {
    Zip,
    SevenZ,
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

impl CreateFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZ => "7Z",
            Self::Tar => "TAR",
            Self::TarGz => "TAR.GZ",
            Self::TarBz2 => "TAR.BZ2",
            Self::TarXz => "TAR.XZ",
            Self::TarZst => "TAR.ZST",
            Self::Gzip => "GZ",
            Self::Bzip2 => "BZ2",
            Self::Xz => "XZ",
            Self::Zstd => "ZST",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::Gzip => "gz",
            Self::Bzip2 => "bz2",
            Self::Xz => "xz",
            Self::Zstd => "zst",
        }
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ)
    }

    pub fn supports_split(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ)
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

    pub fn supports_sources(self, sources: &[PathBuf]) -> bool {
        if self.is_single_stream() {
            sources.len() == 1 && sources[0].is_file()
        } else {
            !sources.is_empty()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompressionLevel {
    Store,
    Fast,
    #[default]
    Normal,
    Ultra,
}

impl CompressionLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Store => zipbox_i18n::tr("仅存储"),
            Self::Fast => zipbox_i18n::tr("快速"),
            Self::Normal => zipbox_i18n::tr("标准"),
            Self::Ultra => zipbox_i18n::tr("极限"),
        }
    }

    fn deflate(self) -> i64 {
        match self {
            Self::Store => 0,
            Self::Fast => 1,
            Self::Normal => 6,
            Self::Ultra => 9,
        }
    }

    fn zstd(self) -> i64 {
        match self {
            Self::Store => 0,
            Self::Fast => 1,
            Self::Normal => 3,
            Self::Ultra => 19,
        }
    }

    fn lzma2(self) -> u32 {
        match self {
            Self::Store => 0,
            Self::Fast => 1,
            Self::Normal => 5,
            Self::Ultra => 9,
        }
    }

    fn gzip(self) -> u32 {
        match self {
            Self::Store => 0,
            Self::Fast => 1,
            Self::Normal => 6,
            Self::Ultra => 9,
        }
    }

    fn bzip2(self) -> u32 {
        match self {
            Self::Store => 1,
            Self::Fast => 1,
            Self::Normal => 6,
            Self::Ultra => 9,
        }
    }

    fn xz(self) -> u32 {
        match self {
            Self::Store => 0,
            Self::Fast => 1,
            Self::Normal => 6,
            Self::Ultra => 9,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ZipMethod {
    #[default]
    Deflate,
    Store,
    Zstd,
}

impl ZipMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Deflate => "Deflate",
            Self::Store => zipbox_i18n::tr("仅存储"),
            Self::Zstd => "Zstandard",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CreateOptions {
    pub sources: Vec<PathBuf>,
    pub dest: PathBuf,
    pub format: CreateFormat,
    pub level: CompressionLevel,
    pub zip_method: ZipMethod,
    pub password: Option<String>,
    pub split_bytes: Option<u64>,
    pub include_hidden: bool,
    pub exclude_junk: bool,
}

impl CreateOptions {
    pub fn password_ref(&self) -> Option<&str> {
        self.password.as_deref().filter(|p| !p.is_empty())
    }
}

#[derive(Debug, Clone, Default)]
pub struct CreateResult {
    pub path: PathBuf,
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
    pub part_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
struct PlannedEntry {
    name: String,
    source: Option<PathBuf>,
    is_dir: bool,
    size: u64,
    mtime: Option<SystemTime>,
    mode: Option<u32>,
}

struct Tracker<'a> {
    progress: ProgressCallback<'a>,
    total: u64,
    done: u64,
    files_done: usize,
    files_total: usize,
    current: String,
    last_emit: Instant,
}

impl<'a> Tracker<'a> {
    fn new(progress: ProgressCallback<'a>, total: u64, files_total: usize) -> Self {
        Self {
            progress,
            total,
            done: 0,
            files_done: 0,
            files_total,
            current: String::new(),
            last_emit: Instant::now() - Duration::from_secs(1),
        }
    }

    fn start(&mut self, name: &str) {
        self.current = name.to_string();
        self.emit(true);
    }

    fn add(&mut self, bytes: u64) {
        self.done = self.done.saturating_add(bytes);
        self.emit(false);
    }

    fn finish(&mut self) {
        self.files_done = self.files_done.saturating_add(1);
        self.emit(true);
    }

    fn emit(&mut self, force: bool) {
        if force || self.last_emit.elapsed() >= Duration::from_millis(40) {
            self.last_emit = Instant::now();
            (self.progress)(ProgressUpdate {
                done: self.done,
                total: self.total,
                current: self.current.clone(),
                files_done: self.files_done,
                files_total: self.files_total,
            });
        }
    }
}

struct ProgressReader<'r, 'p, R: Read> {
    inner: R,
    tracker: &'r mut Tracker<'p>,
    cancel: &'r AtomicBool,
}

impl<R: Read> Read for ProgressReader<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let n = self.inner.read(buf)?;
        self.tracker.add(n as u64);
        Ok(n)
    }
}

fn is_hidden(path: &Path) -> bool {
    let dot = path
        .file_name()
        .map(|n| n.to_string_lossy().starts_with('.'))
        .unwrap_or(false);
    #[cfg(windows)]
    {
        if dot {
            return true;
        }
        use std::os::windows::fs::MetadataExt;
        if let Ok(meta) = std::fs::metadata(path) {
            const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
            if meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0 {
                return true;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        dot
    }
}

fn is_junk(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy()) else {
        return false;
    };
    name == ".DS_Store"
        || name == "Thumbs.db"
        || name == "desktop.ini"
        || name.starts_with("._")
        || path
            .components()
            .any(|c| c.as_os_str().to_string_lossy() == "__MACOSX")
}

fn entry_mode(meta: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

// A later drop can already own a numbered name. Only assign suffixes once
// the complete staging list is available, preserving every original name.
fn staged_root_name(name: &str, sources: &[PathBuf], seen: &HashSet<String>) -> String {
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let extension = &name[stem.len()..];
    let mut index = 2;
    loop {
        let candidate = format!("{stem} ({index}){extension}");
        if !seen.contains(&candidate)
            && !sources
                .iter()
                .any(|source| source.file_name() == Some(candidate.as_ref()))
        {
            return candidate;
        }
        index += 1;
    }
}

fn collect_plan(
    options: &CreateOptions,
    progress: &mut dyn FnMut(ProgressUpdate),
    cancel: &AtomicBool,
    staged: bool,
) -> EngineResult<(Vec<PlannedEntry>, u64, Vec<String>)> {
    let mut plan = Vec::new();
    let mut warnings = Vec::new();
    let mut total = 0u64;
    let dest_abs = std::path::absolute(&options.dest).ok();
    let mut seen = HashSet::new();
    let mut visited = 0usize;

    for source in &options.sources {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let Some(mut base_name) = source.file_name().map(|n| n.to_string_lossy().to_string())
        else {
            continue;
        };
        if staged && seen.contains(&base_name) {
            base_name = staged_root_name(&base_name, &options.sources, &seen);
        }
        let Ok(meta) = std::fs::symlink_metadata(source) else {
            warnings.push(zipbox_i18n::tf(
                "无法读取：{}",
                &[&(source.display()).to_string()[..]],
            ));
            continue;
        };
        if meta.file_type().is_symlink() {
            warnings.push(zipbox_i18n::tf(
                "已跳过符号链接：{}",
                &[&(source.display()).to_string()[..]],
            ));
            continue;
        }
        if meta.is_file() {
            if dest_abs.as_ref() == std::path::absolute(source).ok().as_ref() {
                continue;
            }
            let Some(name) = normalize_entry_path(&base_name) else {
                continue;
            };
            if seen.insert(name.clone()) {
                total += meta.len();
                plan.push(PlannedEntry {
                    name,
                    source: Some(source.clone()),
                    is_dir: false,
                    size: meta.len(),
                    mtime: meta.modified().ok(),
                    mode: entry_mode(&meta),
                });
            }
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let root_name = normalize_entry_path(&base_name)
            .ok_or_else(|| EngineError::message(zipbox_i18n::tr("文件夹名称无效")))?;
        if seen.insert(root_name.clone()) {
            plan.push(PlannedEntry {
                name: root_name.clone(),
                source: Some(source.clone()),
                is_dir: true,
                size: 0,
                mtime: meta.modified().ok(),
                mode: entry_mode(&meta),
            });
        }
        for walk_entry in WalkDir::new(source)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
        {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let walk_entry = match walk_entry {
                Ok(e) => e,
                Err(e) => {
                    warnings.push(zipbox_i18n::tf("扫描失败：{}", &[&(e).to_string()[..]]));
                    continue;
                }
            };
            if walk_entry.depth() == 0 {
                continue;
            }
            let path = walk_entry.path();
            if !options.include_hidden && is_hidden(path) {
                continue;
            }
            if options.exclude_junk && is_junk(path) {
                continue;
            }
            if dest_abs.as_ref() == std::path::absolute(path).ok().as_ref() {
                continue;
            }
            let rel = match path.strip_prefix(source) {
                Ok(rel) => rel,
                Err(_) => continue,
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let Some(name) = normalize_entry_path(&format!("{root_name}/{rel_str}")) else {
                warnings.push(zipbox_i18n::tf(
                    "已跳过不安全的路径：{}",
                    &[&(path.display()).to_string()[..]],
                ));
                continue;
            };
            let file_type = walk_entry.file_type();
            if file_type.is_symlink() {
                warnings.push(zipbox_i18n::tf(
                    "已跳过符号链接：{}",
                    &[&(path.display()).to_string()[..]],
                ));
                continue;
            }
            let Ok(meta) = walk_entry.metadata() else {
                warnings.push(zipbox_i18n::tf(
                    "无法读取：{}",
                    &[&(path.display()).to_string()[..]],
                ));
                continue;
            };
            if file_type.is_dir() {
                if seen.insert(name.clone()) {
                    plan.push(PlannedEntry {
                        name,
                        source: Some(path.to_path_buf()),
                        is_dir: true,
                        size: 0,
                        mtime: meta.modified().ok(),
                        mode: entry_mode(&meta),
                    });
                }
            } else if file_type.is_file() && seen.insert(name.clone()) {
                total = total.saturating_add(meta.len());
                plan.push(PlannedEntry {
                    name,
                    source: Some(path.to_path_buf()),
                    is_dir: false,
                    size: meta.len(),
                    mtime: meta.modified().ok(),
                    mode: entry_mode(&meta),
                });
            }
            visited += 1;
            if visited.is_multiple_of(512) {
                progress(ProgressUpdate {
                    done: 0,
                    total: 0,
                    current: path.to_string_lossy().to_string(),
                    files_done: plan.iter().filter(|e| !e.is_dir).count(),
                    files_total: 0,
                });
            }
        }
    }
    plan.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((plan, total, warnings))
}

fn zip_datetime(time: Option<SystemTime>) -> zip::DateTime {
    let Some(time) = time else {
        return zip::DateTime::default_for_write();
    };
    let dt = chrono::DateTime::<Local>::from(time);
    zip::DateTime::from_date_and_time(
        dt.year().clamp(1980, 2107) as u16,
        dt.month() as u8,
        dt.day() as u8,
        dt.hour() as u8,
        dt.minute() as u8,
        dt.second().min(58) as u8,
    )
    .unwrap_or_else(|_| zip::DateTime::default_for_write())
}

fn copy_stream(
    src: &mut dyn Read,
    dst: &mut dyn Write,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<u64> {
    let mut buffer = [0u8; 128 * 1024];
    let mut written = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let n = src.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buffer[..n]).map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "写入压缩包失败：{}",
                &[&(e).to_string()[..]],
            ))
        })?;
        written += n as u64;
        tracker.add(n as u64);
    }
    Ok(written)
}

fn write_zip(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    let password = options.password_ref();
    let mut writer = zip::ZipWriter::new(temp.as_file_mut());
    let mut files = 0usize;
    let mut dirs = 0usize;
    for entry in plan {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let method = match options.zip_method {
            ZipMethod::Store => zip::CompressionMethod::Stored,
            ZipMethod::Zstd => zip::CompressionMethod::Zstd,
            ZipMethod::Deflate => zip::CompressionMethod::Deflated,
        };
        let level = if method == zip::CompressionMethod::Stored {
            None
        } else {
            match options.zip_method {
                ZipMethod::Zstd => Some(options.level.zstd()),
                _ => Some(options.level.deflate()),
            }
        };
        let mut file_options = zip::write::SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(level)
            .large_file(entry.size > u32::MAX as u64)
            .last_modified_time(zip_datetime(entry.mtime));
        if let Some(mode) = entry.mode {
            file_options = file_options.unix_permissions(mode);
        }
        if entry.is_dir {
            writer
                .add_directory(&entry.name, file_options)
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            dirs += 1;
            continue;
        }
        if let Some(password) = password {
            file_options = file_options.with_aes_encryption(zip::AesMode::Aes256, password);
        }
        writer.start_file(&entry.name, file_options).map_err(|e| {
            EngineError::message(zipbox_i18n::tf("写入条目失败：{}", &[&(e).to_string()[..]]))
        })?;
        let Some(source) = &entry.source else {
            continue;
        };
        tracker.start(&entry.name);
        let mut file = File::open(source)?;
        copy_stream(&mut file, &mut writer, tracker, cancel)?;
        tracker.finish();
        files += 1;
    }
    writer.finish().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "完成 ZIP 失败：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    Ok((files, dirs))
}

fn write_7z(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    use sevenz_rust2::{
        ArchiveEntry as SevenEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password,
        encoder_options::{AesEncoderOptions, Lzma2Options},
    };
    let password = options.password_ref();
    let mut writer = ArchiveWriter::new(temp.as_file_mut()).map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "初始化 7Z 失败：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    let mut methods: Vec<EncoderConfiguration> = Vec::new();
    if let Some(password) = password {
        methods.push(AesEncoderOptions::new(Password::from(password)).into());
    }
    if matches!(options.level, CompressionLevel::Store) {
        methods.push(EncoderMethod::COPY.into());
    } else {
        methods.push(Lzma2Options::from_level(options.level.lzma2()).into());
    }
    writer.set_content_methods(methods);
    writer.set_encrypt_header(password.is_some());

    let mut files = 0usize;
    let mut dirs = 0usize;
    for entry in plan {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let Some(source) = &entry.source else {
            continue;
        };
        let seven_entry = SevenEntry::from_path(source, entry.name.clone());
        if entry.is_dir {
            writer
                .push_archive_entry::<File>(seven_entry, None)
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 7Z 目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            dirs += 1;
            continue;
        }
        tracker.start(&entry.name);
        let file = File::open(source)?;
        let mut reader = ProgressReader {
            inner: file,
            tracker,
            cancel,
        };
        let result = writer.push_archive_entry(seven_entry, Some(&mut reader));
        if let Err(e) = result {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            return Err(EngineError::message(zipbox_i18n::tf(
                "写入 7Z 失败：{}",
                &[&(e).to_string()[..]],
            )));
        }
        tracker.finish();
        files += 1;
    }
    writer.finish().map_err(|e| {
        EngineError::message(zipbox_i18n::tf("完成 7Z 失败：{}", &[&(e).to_string()[..]]))
    })?;
    Ok((files, dirs))
}

fn write_tar_entries<W: Write>(
    writer: W,
    plan: &[PlannedEntry],
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(W, usize, usize)> {
    let mut builder = tar::Builder::new(writer);
    let mut files = 0usize;
    let mut dirs = 0usize;
    for entry in plan {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let mut header = tar::Header::new_gnu();
        if let Some(mode) = entry.mode {
            header.set_mode(mode & 0o777);
        } else {
            header.set_mode(if entry.is_dir { 0o755 } else { 0o644 });
        }
        if let Some(mtime) = entry.mtime.and_then(system_time_to_unix) {
            header.set_mtime(mtime.max(0) as u64);
        }
        if entry.is_dir {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_size(0);
            header.set_cksum();
            builder
                .append_data(&mut header, format!("{}/", entry.name), std::io::empty())
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 TAR 目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            dirs += 1;
            continue;
        }
        let Some(source) = &entry.source else {
            continue;
        };
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(entry.size);
        tracker.start(&entry.name);
        let file = File::open(source)?;
        let mut reader = ProgressReader {
            inner: file,
            tracker,
            cancel,
        };
        builder
            .append_data(&mut header, &entry.name, &mut reader)
            .map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "写入 TAR 失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
        tracker.finish();
        files += 1;
    }
    let writer = builder.into_inner().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "完成 TAR 失败：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    Ok((writer, files, dirs))
}

fn write_tar(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    let (writer, files, dirs) = write_tar_entries(temp.as_file_mut(), plan, tracker, cancel)?;
    writer.flush()?;
    Ok((files, dirs))
}

fn write_tar_gz(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    let encoder = flate2::write::GzEncoder::new(
        temp.as_file_mut(),
        flate2::Compression::new(options.level.gzip()),
    );
    let (encoder, files, dirs) = write_tar_entries(encoder, plan, tracker, cancel)?;
    encoder.finish().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "完成 GZIP 失败：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    Ok((files, dirs))
}

fn write_tar_bz2(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    let encoder = bzip2::write::BzEncoder::new(
        temp.as_file_mut(),
        bzip2::Compression::new(options.level.bzip2()),
    );
    let (encoder, files, dirs) = write_tar_entries(encoder, plan, tracker, cancel)?;
    encoder.finish().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "完成 BZIP2 失败：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    Ok((files, dirs))
}

fn write_tar_xz(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    let encoder = xz2::write::XzEncoder::new(temp.as_file_mut(), options.level.xz());
    let (encoder, files, dirs) = write_tar_entries(encoder, plan, tracker, cancel)?;
    encoder.finish().map_err(|e| {
        EngineError::message(zipbox_i18n::tf("完成 XZ 失败：{}", &[&(e).to_string()[..]]))
    })?;
    Ok((files, dirs))
}

fn write_tar_zst(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    let encoder =
        zstd::stream::write::Encoder::new(temp.as_file_mut(), options.level.zstd() as i32)
            .map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "ZSTD 初始化失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
    let (encoder, files, dirs) = write_tar_entries(encoder, plan, tracker, cancel)?;
    encoder.finish().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "完成 ZSTD 失败：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    Ok((files, dirs))
}

fn write_single_stream(
    temp: &mut NamedTempFile,
    plan: &[PlannedEntry],
    options: &CreateOptions,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<(usize, usize)> {
    if plan.len() != 1 || plan[0].is_dir {
        return Err(EngineError::message(zipbox_i18n::tr(
            "单文件压缩只能选择一个文件",
        )));
    }
    let entry = &plan[0];
    let source = entry
        .source
        .as_ref()
        .ok_or_else(|| EngineError::message(zipbox_i18n::tr("找不到要压缩的文件")))?;
    tracker.start(&entry.name);
    let file = File::open(source)?;
    {
        let mut reader = ProgressReader {
            inner: file,
            tracker,
            cancel,
        };
        match options.format {
            CreateFormat::Gzip => {
                let mut encoder = flate2::write::GzEncoder::new(
                    temp.as_file_mut(),
                    flate2::Compression::new(options.level.gzip()),
                );
                std::io::copy(&mut reader, &mut encoder).map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 GZIP 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                encoder.finish().map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "完成 GZIP 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            }
            CreateFormat::Bzip2 => {
                let mut encoder = bzip2::write::BzEncoder::new(
                    temp.as_file_mut(),
                    bzip2::Compression::new(options.level.bzip2()),
                );
                std::io::copy(&mut reader, &mut encoder).map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 BZIP2 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                encoder.finish().map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "完成 BZIP2 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            }
            CreateFormat::Xz => {
                let mut encoder =
                    xz2::write::XzEncoder::new(temp.as_file_mut(), options.level.xz());
                std::io::copy(&mut reader, &mut encoder).map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 XZ 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                encoder.finish().map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "完成 XZ 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            }
            CreateFormat::Zstd => {
                let mut encoder = zstd::stream::write::Encoder::new(
                    temp.as_file_mut(),
                    options.level.zstd() as i32,
                )
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "ZSTD 初始化失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                std::io::copy(&mut reader, &mut encoder).map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 ZSTD 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                encoder.finish().map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "完成 ZSTD 失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            }
            _ => return Err(EngineError::UnsupportedFormat),
        }
    }
    tracker.finish();
    Ok((1, 0))
}

fn remove_existing_parts(dest: &Path) {
    let Some(name) = dest.file_name().map(|n| n.to_string_lossy().to_string()) else {
        return;
    };
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    for index in 1..=9999 {
        let path = parent.join(format!("{name}.{index:03}"));
        if path.exists() {
            let _ = std::fs::remove_file(path);
        } else if index > 1 {
            break;
        }
    }
}

fn split_temp_file(
    temp: &mut NamedTempFile,
    dest: &Path,
    chunk_size: u64,
    overwrite: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ProgressUpdate),
) -> EngineResult<Vec<PathBuf>> {
    if chunk_size < 64 * 1024 {
        return Err(EngineError::message(zipbox_i18n::tr(
            "分卷大小不能小于 64 KB",
        )));
    }
    let Some(name) = dest.file_name().map(|n| n.to_string_lossy().to_string()) else {
        return Err(EngineError::message(zipbox_i18n::tr("目标文件名称无效")));
    };
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    if overwrite {
        remove_existing_parts(dest);
    } else {
        let prefix = format!("{name}.");
        for entry in std::fs::read_dir(parent)? {
            let entry = entry?;
            let filename = entry.file_name();
            let filename = filename.to_string_lossy();
            let Some(head) = filename.get(..prefix.len()) else {
                continue;
            };
            if head.eq_ignore_ascii_case(&prefix)
                && filename[prefix.len()..].len() >= 3
                && filename[prefix.len()..]
                    .bytes()
                    .all(|byte| byte.is_ascii_digit())
            {
                return Err(output_error(std::io::ErrorKind::AlreadyExists.into()));
            }
        }
    }
    let total = temp.as_file().metadata()?.len();
    let count = total.div_ceil(chunk_size) as usize;
    temp.as_file_mut().seek(SeekFrom::Start(0))?;
    let mut parts = Vec::new();
    let result = (|| -> EngineResult<()> {
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut written = 0;
        for index in 1..=count {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let part_name = format!("{name}.{index:03}");
            let part_path = parent.join(&part_name);
            let mut out = if overwrite {
                File::create(&part_path)?
            } else {
                File::create_new(&part_path).map_err(output_error)?
            };
            parts.push(part_path);
            let mut remaining = chunk_size.min(total - written);
            while remaining > 0 {
                if cancel.load(Ordering::Relaxed) {
                    return Err(EngineError::Cancelled);
                }
                let size = remaining.min(buffer.len() as u64) as usize;
                temp.as_file_mut().read_exact(&mut buffer[..size])?;
                out.write_all(&buffer[..size])?;
                written += size as u64;
                remaining -= size as u64;
                progress(ProgressUpdate {
                    done: written,
                    total,
                    current: part_name.clone(),
                    files_done: index - usize::from(remaining > 0),
                    files_total: count,
                });
            }
            out.flush()?;
        }
        Ok(())
    })();
    if result.is_err() {
        for part in &parts {
            let _ = std::fs::remove_file(part);
        }
    }
    result.map(|()| parts)
}

fn output_error(error: std::io::Error) -> EngineError {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        EngineError::message(zipbox_i18n::tr("目标文件或分卷已存在，请选择其他文件名"))
    } else {
        EngineError::Io(error)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CreateMode {
    Overwrite,
    NoClobber,
    Staged,
}

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub dest: PathBuf,
    pub format: CreateFormat,
    pub level: CompressionLevel,
    pub zip_method: ZipMethod,
    pub password: Option<String>,
    pub split_bytes: Option<u64>,
    pub overwrite: bool,
}

pub fn convert_archive(
    archive: &OpenedArchive,
    source_password: Option<&str>,
    options: &ConvertOptions,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<CreateResult> {
    if options
        .password
        .as_deref()
        .is_some_and(|password| !password.is_empty())
        && !options.format.supports_password()
    {
        return Err(EngineError::message(zipbox_i18n::tr("此格式不支持密码")));
    }
    if options.split_bytes.is_some() && !options.format.supports_split() {
        return Err(EngineError::message(zipbox_i18n::tr("此格式不支持分卷")));
    }
    let temp = tempfile::Builder::new()
        .prefix("zipbox-convert-")
        .tempdir()?;
    let extracted = {
        let mut report = |update: ProgressUpdate| {
            progress(ProgressUpdate {
                current: zipbox_i18n::tf("正在读取 {}", &[&(update.current).to_string()[..]]),
                ..update
            });
        };
        super::extract::extract_archive(
            archive,
            temp.path(),
            None,
            super::extract::OverwriteMode::Overwrite,
            source_password,
            &mut report,
            cancel,
        )?
    };
    let mut entries: Vec<PathBuf> = std::fs::read_dir(temp.path())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    if entries.is_empty() {
        return Err(EngineError::message(zipbox_i18n::tr(
            "压缩包为空，无法转换",
        )));
    }
    let create_options = CreateOptions {
        sources: entries,
        dest: options.dest.clone(),
        format: options.format,
        level: options.level,
        zip_method: options.zip_method,
        password: options.password.clone(),
        split_bytes: options.split_bytes,
        include_hidden: true,
        exclude_junk: false,
    };
    let result = if options.overwrite {
        create_archive(&create_options, progress, cancel)?
    } else {
        create_archive_noclobber(&create_options, progress, cancel)?
    };
    let mut result = result;
    result.warnings.extend(extracted.warnings);
    Ok(result)
}

pub fn create_archive(
    options: &CreateOptions,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<CreateResult> {
    create_archive_impl(options, progress, cancel, CreateMode::Overwrite)
}

pub fn create_archive_noclobber(
    options: &CreateOptions,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<CreateResult> {
    create_archive_impl(options, progress, cancel, CreateMode::NoClobber)
}

/// Keep all staged sources with distinct archive names and never overwrite the destination.
pub fn create_staged_archive(
    options: &CreateOptions,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<CreateResult> {
    create_archive_impl(options, progress, cancel, CreateMode::Staged)
}

fn create_archive_impl(
    options: &CreateOptions,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
    mode: CreateMode,
) -> EngineResult<CreateResult> {
    let overwrite = mode == CreateMode::Overwrite;
    if !overwrite {
        match options.dest.symlink_metadata() {
            Ok(_) => return Err(output_error(std::io::ErrorKind::AlreadyExists.into())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    if options.sources.is_empty() {
        return Err(EngineError::message(zipbox_i18n::tr(
            "请选择要压缩的文件或文件夹",
        )));
    }
    if options.password_ref().is_some() && !options.format.supports_password() {
        return Err(EngineError::message(zipbox_i18n::tr("此格式不支持密码")));
    }
    if options.split_bytes.is_some() && !options.format.supports_split() {
        return Err(EngineError::message(zipbox_i18n::tr("此格式不支持分卷")));
    }
    if !options.format.supports_sources(&options.sources) {
        return Err(EngineError::message(zipbox_i18n::tr(
            "单文件压缩只能选择一个文件",
        )));
    }
    let parent = options
        .dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent)?;
    progress(ProgressUpdate {
        done: 0,
        total: 0,
        current: zipbox_i18n::tr("正在分析文件…").to_string(),
        files_done: 0,
        files_total: 0,
    });
    let (plan, total, mut warnings) =
        collect_plan(options, progress, cancel, mode == CreateMode::Staged)?;
    if plan.is_empty() {
        return Err(EngineError::message(zipbox_i18n::tr("没有可压缩的文件")));
    }
    let files_total = plan.iter().filter(|e| !e.is_dir).count();
    #[cfg(unix)]
    let existing_permissions = options.dest.metadata().ok().map(|meta| meta.permissions());
    let mut tracker = Tracker::new(progress, total, files_total);
    let mut temp = tempfile::Builder::new()
        .prefix(".zipbox-building-")
        .tempfile_in(&parent)
        .map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "无法创建临时文件：{}",
                &[&(e).to_string()[..]],
            ))
        })?;
    let result = match options.format {
        CreateFormat::Zip => write_zip(&mut temp, &plan, options, &mut tracker, cancel),
        CreateFormat::SevenZ => write_7z(&mut temp, &plan, options, &mut tracker, cancel),
        CreateFormat::Tar => write_tar(&mut temp, &plan, &mut tracker, cancel),
        CreateFormat::TarGz => write_tar_gz(&mut temp, &plan, options, &mut tracker, cancel),
        CreateFormat::TarBz2 => write_tar_bz2(&mut temp, &plan, options, &mut tracker, cancel),
        CreateFormat::TarXz => write_tar_xz(&mut temp, &plan, options, &mut tracker, cancel),
        CreateFormat::TarZst => write_tar_zst(&mut temp, &plan, options, &mut tracker, cancel),
        format if format.is_single_stream() => {
            write_single_stream(&mut temp, &plan, options, &mut tracker, cancel)
        }
        _ => Err(EngineError::UnsupportedFormat),
    };
    let (files, dirs) = result?;
    if cancel.load(Ordering::Relaxed) {
        return Err(EngineError::Cancelled);
    }
    temp.as_file().sync_all().ok();
    let part_count;
    let final_path;
    if let Some(chunk_size) = options.split_bytes {
        tracker.emit(true);
        let parts = split_temp_file(
            &mut temp,
            &options.dest,
            chunk_size,
            overwrite,
            cancel,
            progress,
        )?;
        part_count = parts.len();
        final_path = parts
            .first()
            .cloned()
            .unwrap_or_else(|| options.dest.clone());
    } else {
        part_count = 1;
        if overwrite {
            if options.dest.exists() {
                std::fs::remove_file(&options.dest)?;
            }
            temp.persist(&options.dest)
                .map_err(|error| EngineError::Io(error.error))?;
        } else {
            temp.persist_noclobber(&options.dest)
                .map_err(|error| output_error(error.error))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let permissions =
                existing_permissions.unwrap_or_else(|| std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::set_permissions(&options.dest, permissions);
        }
        final_path = options.dest.clone();
        tracker.emit(true);
    }
    warnings.retain(|w| !w.is_empty());
    Ok(CreateResult {
        path: final_path,
        files,
        dirs,
        bytes: total,
        part_count,
        warnings,
    })
}
