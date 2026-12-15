#![allow(deprecated)]

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, TimeZone};
use filetime::{FileTime, set_file_mtime};

use super::read::{decode_xar_path, iso_nodes, open_tar_stream};
use super::types::{
    ArchiveEntry, ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback,
    ProgressUpdate, normalize_entry_path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverwriteMode {
    #[default]
    Overwrite,
    Skip,
    Rename,
}

#[derive(Debug, Clone, Default)]
pub struct ExtractReport {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

struct Selection {
    all: bool,
    exact: HashSet<String>,
    prefixes: Vec<String>,
}

impl Selection {
    fn new(selected: Option<&[String]>) -> Self {
        let Some(selected) = selected else {
            return Self {
                all: true,
                exact: HashSet::new(),
                prefixes: Vec::new(),
            };
        };
        let mut exact = HashSet::with_capacity(selected.len());
        let mut prefixes = Vec::with_capacity(selected.len());
        for path in selected {
            if let Some(path) = normalize_entry_path(path) {
                prefixes.push(format!("{path}/"));
                exact.insert(path);
            }
        }
        Self {
            all: false,
            exact,
            prefixes,
        }
    }

    fn matches(&self, path: &str) -> bool {
        self.all
            || self.exact.contains(path)
            || self.prefixes.iter().any(|prefix| path.starts_with(prefix))
    }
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

    fn start_file(&mut self, name: &str) {
        self.current = name.to_string();
        self.emit(true);
    }

    fn add(&mut self, bytes: u64) {
        self.done = self.done.saturating_add(bytes);
        self.emit(false);
    }

    fn finish_file(&mut self) {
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

fn safe_relative(path: &str) -> Option<PathBuf> {
    let path = path.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains('\0') {
            return None;
        }
        #[cfg(windows)]
        if part.contains(':') || part.ends_with(' ') {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn has_symlink_ancestor(root: &Path, path: &Path) -> bool {
    let mut current = path.parent();
    while let Some(parent) = current {
        if parent == root {
            break;
        }
        if let Ok(meta) = std::fs::symlink_metadata(parent)
            && meta.file_type().is_symlink()
        {
            return true;
        }
        current = parent.parent();
    }
    false
}

fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for n in 2..10_000 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}-copy{ext}"))
}

fn finish_destination(
    dest_root: &Path,
    rel: &str,
    is_dir: bool,
    overwrite: OverwriteMode,
    warnings: &mut Vec<String>,
) -> Option<PathBuf> {
    let rel = safe_relative(rel)?;
    let path = dest_root.join(rel);
    if is_dir {
        if let Err(e) = std::fs::create_dir_all(&path) {
            warnings.push(zipbox_i18n::tf(
                "无法创建目录 {}：{}",
                &[&(path.display()).to_string()[..], &(e).to_string()[..]],
            ));
            return None;
        }
        return Some(path);
    }
    if has_symlink_ancestor(dest_root, &path) {
        warnings.push(zipbox_i18n::tf(
            "已阻止通过符号链接写出：{}",
            &[&(path.display()).to_string()[..]],
        ));
        return None;
    }
    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        warnings.push(zipbox_i18n::tf(
            "无法创建目录 {}：{}",
            &[&(parent.display()).to_string()[..], &(e).to_string()[..]],
        ));
        return None;
    }
    if path.exists() {
        match overwrite {
            OverwriteMode::Overwrite => {}
            OverwriteMode::Skip => {
                warnings.push(zipbox_i18n::tf(
                    "已跳过已存在的文件：{}",
                    &[&(path.display()).to_string()[..]],
                ));
                return None;
            }
            OverwriteMode::Rename => return Some(unique_path(&path)),
        }
    }
    Some(path)
}

fn apply_metadata(dest: &Path, entry: &ArchiveEntry) {
    if let Some(timestamp) = entry.modified {
        let _ = set_file_mtime(dest, FileTime::from_unix_time(timestamp, 0));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(mode) = entry.mode {
            let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(mode & 0o777));
        }
    }
}

fn apply_dir_metadata(dest: &Path, entry: &ArchiveEntry) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(mode) = entry.mode {
            let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(mode & 0o777));
        }
    }
    if let Some(timestamp) = entry.modified {
        let _ = set_file_mtime(dest, FileTime::from_unix_time(timestamp, 0));
    }
}

fn write_stream<R: Read + ?Sized>(
    reader: &mut R,
    dest: &Path,
    entry: &ArchiveEntry,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<u64> {
    let mut file = File::create(dest)?;
    let mut buffer = [0u8; 128 * 1024];
    let mut written = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err(EngineError::Cancelled);
        }
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(file);
                let _ = std::fs::remove_file(dest);
                return Err(EngineError::message(zipbox_i18n::tf(
                    "解压数据读取失败：{}",
                    &[&(e).to_string()[..]],
                )));
            }
        };
        if let Err(e) = file.write_all(&buffer[..n]) {
            drop(file);
            let _ = std::fs::remove_file(dest);
            return Err(EngineError::Io(e));
        }
        written += n as u64;
        tracker.add(n as u64);
    }
    file.flush()?;
    drop(file);
    apply_metadata(dest, entry);
    Ok(written)
}

fn target_sizes(archive: &OpenedArchive, selection: &Selection) -> (u64, usize) {
    let mut total = 0u64;
    let mut count = 0usize;
    for entry in &archive.entries {
        if !entry.is_dir && selection.matches(&entry.path) {
            total = total.saturating_add(entry.size);
            count += 1;
        }
    }
    (total, count)
}

pub fn extract_archive(
    archive: &OpenedArchive,
    dest: &Path,
    selected: Option<&[String]>,
    overwrite: OverwriteMode,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    std::fs::create_dir_all(dest)?;
    let selection = Selection::new(selected);
    if archive.format == ArchiveFormat::Zip
        && archive.encrypted
        && password.is_none()
        && archive
            .entries
            .iter()
            .any(|e| e.encrypted && !e.is_dir && selection.matches(&e.path))
    {
        return Err(EngineError::PasswordRequired);
    }
    let (total, files_total) = target_sizes(archive, &selection);
    let mut tracker = Tracker::new(progress, total, files_total);
    let result = match archive.format {
        ArchiveFormat::Zip => extract_zip(
            archive,
            dest,
            &selection,
            overwrite,
            password,
            &mut tracker,
            cancel,
        ),
        ArchiveFormat::SevenZ => extract_7z(
            archive,
            dest,
            &selection,
            overwrite,
            password,
            &mut tracker,
            cancel,
        ),
        ArchiveFormat::Rar => extract_rar(
            archive,
            dest,
            &selection,
            overwrite,
            password,
            &mut tracker,
            cancel,
        ),
        ArchiveFormat::Iso => {
            extract_iso(archive, dest, &selection, overwrite, &mut tracker, cancel)
        }
        ArchiveFormat::Cab => {
            extract_cab(archive, dest, &selection, overwrite, &mut tracker, cancel)
        }
        ArchiveFormat::Xar => {
            extract_xar(archive, dest, &selection, overwrite, &mut tracker, cancel)
        }
        format if format.is_tar() => extract_tar(
            archive,
            dest,
            &selection,
            overwrite,
            format,
            &mut tracker,
            cancel,
        ),
        format if format.is_single_stream() => {
            extract_single(archive, dest, &selection, overwrite, &mut tracker, cancel)
        }
        _ => Err(EngineError::UnsupportedFormat),
    };
    tracker.emit(true);
    result
}

fn drain_verified(
    reader: &mut dyn Read,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> std::io::Result<u64> {
    let mut buffer = [0u8; 128 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        tracker.add(read as u64);
        total = total.saturating_add(read as u64);
    }
    Ok(total)
}

struct VerifySink<'a, 'p> {
    tracker: &'a mut Tracker<'p>,
    cancel: &'a AtomicBool,
}

impl Write for VerifySink<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        self.tracker.add(buf.len() as u64);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn test_archive(
    archive: &OpenedArchive,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let selection = Selection::new(None);
    let (total, files_total) = target_sizes(archive, &selection);
    let mut tracker = Tracker::new(progress, total, files_total);
    let result = match archive.format {
        ArchiveFormat::Zip => verify_zip(archive, password, &mut tracker, cancel),
        ArchiveFormat::SevenZ => verify_7z(archive, password, &mut tracker, cancel),
        ArchiveFormat::Rar => verify_rar(archive, password, &mut tracker, cancel),
        ArchiveFormat::Iso => verify_iso(archive, &mut tracker, cancel),
        ArchiveFormat::Cab => verify_cab(archive, &mut tracker, cancel),
        ArchiveFormat::Xar => verify_xar(archive, &mut tracker, cancel),
        format if format.is_tar() => verify_tar(archive, format, &mut tracker, cancel),
        format if format.is_single_stream() => verify_single(archive, format, &mut tracker, cancel),
        _ => Err(EngineError::UnsupportedFormat),
    };
    tracker.emit(true);
    result
}

fn verify_zip(
    archive: &OpenedArchive,
    password: Option<&str>,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
    })?;
    let mut report = ExtractReport::default();
    for entry in &archive.entries {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        if entry.is_symlink {
            report.warnings.push(zipbox_i18n::tf(
                "已跳过符号链接：{}",
                &[&(entry.path).to_string()[..]],
            ));
            continue;
        }
        if entry.is_dir {
            report.dirs += 1;
            continue;
        }
        let mut zf = if entry.encrypted {
            if password.is_none() {
                return Err(EngineError::PasswordRequired);
            }
            zip.by_index_decrypt(entry.index, password.unwrap_or("").as_bytes())
                .map_err(|e| map_zip_error(e, password.is_some()))?
        } else {
            zip.by_index(entry.index)
                .map_err(|e| map_zip_error(e, password.is_some()))?
        };
        tracker.start_file(&entry.path);
        let written = match drain_verified(&mut zf, tracker, cancel) {
            Ok(written) => written,
            Err(_) if cancel.load(Ordering::Relaxed) => return Err(EngineError::Cancelled),
            Err(_) if entry.encrypted => return Err(EngineError::WrongPassword),
            Err(error) => {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "校验失败（{}）：{}",
                    &[&(entry.path).to_string()[..], &(error).to_string()[..]],
                )));
            }
        };
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

fn verify_7z(
    archive: &OpenedArchive,
    password: Option<&str>,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut reader = sevenz_rust2::ArchiveReader::new(
        file,
        sevenz_rust2::Password::from(password.unwrap_or("")),
    )
    .map_err(|e| map_7z_error(e, password.is_some()))?;
    let mut report = ExtractReport::default();
    let mut read_error: Option<EngineError> = None;
    let mut cancelled = false;
    let result = reader.for_each_entries(|entry, input| {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            return Ok(false);
        }
        let Some(path) = normalize_entry_path(&entry.name) else {
            return Ok(true);
        };
        if entry.is_directory {
            report.dirs += 1;
            return Ok(true);
        }
        tracker.start_file(&path);
        match drain_verified(input, tracker, cancel) {
            Ok(written) => {
                tracker.finish_file();
                report.files += 1;
                report.bytes = report.bytes.saturating_add(written);
            }
            Err(error) => {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                } else {
                    read_error = Some(EngineError::message(zipbox_i18n::tf(
                        "校验失败（{}）：{}",
                        &[&(path).to_string()[..], &(error).to_string()[..]],
                    )));
                }
                return Ok(false);
            }
        }
        Ok(true)
    });
    if let Some(error) = read_error {
        return Err(error);
    }
    if cancelled {
        return Err(EngineError::Cancelled);
    }
    result.map_err(|e| map_7z_error(e, password.is_some()))?;
    Ok(report)
}

fn verify_rar(
    archive: &OpenedArchive,
    password: Option<&str>,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let opener = if let Some(password) = password {
        unrar::Archive::with_password(&archive.physical_path, password)
    } else {
        unrar::Archive::new(&archive.physical_path)
    };
    let mut cursor = opener.open_for_processing().map_err(map_rar_error)?;
    let mut report = ExtractReport::default();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let header = cursor.read_header().map_err(map_rar_error)?;
        let Some(header) = header else {
            break;
        };
        let name = header.entry().filename.to_string_lossy().to_string();
        let Some(path) = normalize_entry_path(&name) else {
            cursor = header.skip().map_err(map_rar_error)?;
            continue;
        };
        if header.entry().is_directory() {
            report.dirs += 1;
            cursor = header.skip().map_err(map_rar_error)?;
            continue;
        }
        if header.entry().is_encrypted() && password.is_none() {
            return Err(EngineError::PasswordRequired);
        }
        let size = header.entry().unpacked_size;
        tracker.start_file(&path);
        cursor = header.test().map_err(map_rar_error)?;
        tracker.add(size);
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(size);
    }
    Ok(report)
}

fn verify_tar(
    archive: &OpenedArchive,
    format: ArchiveFormat,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let stream = open_tar_stream(&archive.physical_path, format)?;
    let mut tar = tar::Archive::new(stream);
    let mut report = ExtractReport::default();
    {
        let entries = tar.entries().map_err(|e| {
            EngineError::message(zipbox_i18n::tf("无法读取 TAR：{}", &[&(e).to_string()[..]]))
        })?;
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let mut entry = entry.map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "TAR 条目读取失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            let raw_path = entry.path_bytes().to_vec();
            let name = String::from_utf8_lossy(&raw_path).to_string();
            let Some(entry_path) = normalize_entry_path(&name) else {
                report.warnings.push(zipbox_i18n::tf(
                    "已跳过不安全的路径：{}",
                    &[&(name).to_string()[..]],
                ));
                continue;
            };
            let kind = entry.header().entry_type();
            if kind.is_symlink() || kind.is_hard_link() {
                report.warnings.push(zipbox_i18n::tf(
                    "已跳过链接：{}",
                    &[&(entry_path).to_string()[..]],
                ));
                continue;
            }
            if kind.is_dir() {
                report.dirs += 1;
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            tracker.start_file(&entry_path);
            let written = match drain_verified(&mut entry, tracker, cancel) {
                Ok(written) => written,
                Err(_) if cancel.load(Ordering::Relaxed) => {
                    return Err(EngineError::Cancelled);
                }
                Err(error) => {
                    return Err(EngineError::message(zipbox_i18n::tf(
                        "校验失败（{}）：{}",
                        &[&(entry_path).to_string()[..], &(error).to_string()[..]],
                    )));
                }
            };
            tracker.finish_file();
            report.files += 1;
            report.bytes = report.bytes.saturating_add(written);
        }
    }
    // Drain the remaining compressed stream so decoders verify their trailing checksums.
    let mut stream = tar.into_inner();
    let mut probe = [0u8; 32 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        match stream.read(&mut probe) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "校验失败（TAR 尾部）：{}",
                    &[&(error).to_string()[..]],
                )));
            }
        }
    }
    Ok(report)
}

fn verify_single(
    archive: &OpenedArchive,
    format: ArchiveFormat,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let mut report = ExtractReport::default();
    let Some(entry) = archive.entries.first() else {
        return Ok(report);
    };
    let file = std::io::BufReader::new(File::open(&archive.physical_path)?);
    let mut reader: Box<dyn Read> = match format {
        ArchiveFormat::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
        ArchiveFormat::Bzip2 => Box::new(bzip2::read::BzDecoder::new(file)),
        ArchiveFormat::Xz => Box::new(xz2::read::XzDecoder::new(file)),
        ArchiveFormat::Zstd => Box::new(zstd::stream::read::Decoder::new(file).map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "ZSTD 初始化失败：{}",
                &[&(e).to_string()[..]],
            ))
        })?),
        _ => return Err(EngineError::UnsupportedFormat),
    };
    tracker.start_file(&entry.path);
    let written = match drain_verified(&mut reader, tracker, cancel) {
        Ok(written) => written,
        Err(_) if cancel.load(Ordering::Relaxed) => return Err(EngineError::Cancelled),
        Err(error) => {
            return Err(EngineError::message(zipbox_i18n::tf(
                "校验失败（{}）：{}",
                &[&(entry.path).to_string()[..], &(error).to_string()[..]],
            )));
        }
    };
    tracker.finish_file();
    report.files = 1;
    report.bytes = written;
    Ok(report)
}

fn verify_iso(
    archive: &OpenedArchive,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let (mut iso, nodes) = iso_nodes(&archive.physical_path)?;
    let mut report = ExtractReport::default();
    for node in nodes {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        if node.entry.is_folder() {
            report.dirs += 1;
            continue;
        }
        tracker.start_file(&node.path);
        let written = {
            let mut sink = VerifySink { tracker, cancel };
            copy_iso_entry(&mut iso, &node, &mut sink, &mut |_| {}, cancel)?
        };
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

fn verify_cab(
    archive: &OpenedArchive,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut cabinet = cab::Cabinet::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 CAB：{}", &[&(e).to_string()[..]]))
    })?;
    let mut files: Vec<(String, String)> = Vec::new();
    for folder in cabinet.folder_entries() {
        for entry in folder.file_entries() {
            let raw = entry.name().to_string();
            if let Some(path) = normalize_entry_path(&raw) {
                files.push((raw, path));
            }
        }
    }
    let mut report = ExtractReport::default();
    for (raw, path) in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        tracker.start_file(&path);
        let mut reader = cabinet.read_file(&raw).map_err(|e| {
            EngineError::message(zipbox_i18n::tf("CAB 解压失败：{}", &[&(e).to_string()[..]]))
        })?;
        let written = match drain_verified(&mut reader, tracker, cancel) {
            Ok(written) => written,
            Err(_) if cancel.load(Ordering::Relaxed) => return Err(EngineError::Cancelled),
            Err(error) => {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "校验失败（{}）：{}",
                    &[&(path).to_string()[..], &(error).to_string()[..]],
                )));
            }
        };
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

fn verify_xar(
    archive: &OpenedArchive,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut reader = apple_xar::reader::XarReader::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "无法读取 XAR/PKG：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    let files = reader.files().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "无法读取 XAR/PKG：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    let mut report = ExtractReport::default();
    for (raw_path, item) in files {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let decoded = decode_xar_path(&raw_path);
        let Some(entry_path) = normalize_entry_path(&decoded) else {
            continue;
        };
        if matches!(
            item.file_type,
            apple_xar::table_of_contents::FileType::Directory
        ) {
            report.dirs += 1;
            continue;
        }
        if matches!(
            item.file_type,
            apple_xar::table_of_contents::FileType::Link
                | apple_xar::table_of_contents::FileType::HardLink
        ) {
            report.warnings.push(zipbox_i18n::tf(
                "已跳过符号链接：{}",
                &[&(entry_path).to_string()[..]],
            ));
            continue;
        }
        let size = item
            .data
            .as_ref()
            .map(|data| data.size)
            .or(item.size)
            .unwrap_or(0);
        tracker.start_file(&entry_path);
        let result = {
            let mut sink = VerifySink { tracker, cancel };
            reader.write_file_data_decoded_from_file(&item, &mut sink)
        };
        if let Err(error) = result {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            return Err(EngineError::message(zipbox_i18n::tf(
                "校验失败（{}）：{}",
                &[&(entry_path).to_string()[..], &(error).to_string()[..]],
            )));
        }
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(size);
    }
    Ok(report)
}

fn extract_zip(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    password: Option<&str>,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
    })?;
    let mut report = ExtractReport::default();
    for entry in &archive.entries {
        if !selection.matches(&entry.path) {
            continue;
        }
        if entry.is_symlink {
            report.warnings.push(zipbox_i18n::tf(
                "已跳过符号链接：{}",
                &[&(entry.path).to_string()[..]],
            ));
            continue;
        }
        if entry.is_dir {
            if let Some(path) =
                finish_destination(dest, &entry.path, true, overwrite, &mut report.warnings)
            {
                apply_dir_metadata(&path, entry);
                report.dirs += 1;
            }
            continue;
        }
        if archive.encrypted && password.is_none() {
            return Err(EngineError::PasswordRequired);
        }
        let mut zf = if entry.encrypted {
            zip.by_index_decrypt(entry.index, password.unwrap_or("").as_bytes())
                .map_err(|e| map_zip_error(e, password.is_some()))?
        } else {
            zip.by_index(entry.index)
                .map_err(|e| map_zip_error(e, password.is_some()))?
        };
        let Some(path) =
            finish_destination(dest, &entry.path, false, overwrite, &mut report.warnings)
        else {
            continue;
        };
        tracker.start_file(&entry.path);
        let written = match write_stream(&mut zf, &path, entry, tracker, cancel) {
            Ok(written) => written,
            Err(EngineError::Message(_)) if entry.encrypted => {
                return Err(EngineError::WrongPassword);
            }
            Err(error) => return Err(error),
        };
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

pub(super) fn map_zip_error(error: zip::result::ZipError, had_password: bool) -> EngineError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("password") || text.contains("crc") || text.contains("decrypt") {
        if had_password {
            EngineError::WrongPassword
        } else {
            EngineError::PasswordRequired
        }
    } else {
        EngineError::message(zipbox_i18n::tf(
            "ZIP 解压失败：{}",
            &[&(error).to_string()[..]],
        ))
    }
}

pub(super) fn map_7z_error(error: sevenz_rust2::Error, had_password: bool) -> EngineError {
    match error {
        sevenz_rust2::Error::PasswordRequired => EngineError::PasswordRequired,
        sevenz_rust2::Error::MaybeBadPassword(_) => {
            if had_password {
                EngineError::WrongPassword
            } else {
                EngineError::PasswordRequired
            }
        }
        sevenz_rust2::Error::Other(msg) if msg == "__zipbox_cancelled__" => EngineError::Cancelled,
        other => EngineError::message(zipbox_i18n::tf(
            "7Z 解压失败：{}",
            &[&(other).to_string()[..]],
        )),
    }
}

fn extract_7z(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    password: Option<&str>,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut reader = sevenz_rust2::ArchiveReader::new(
        file,
        sevenz_rust2::Password::from(password.unwrap_or("")),
    )
    .map_err(|e| map_7z_error(e, password.is_some()))?;
    let mut report = ExtractReport::default();
    let mut write_error: Option<EngineError> = None;
    let mut cancelled = false;
    let result = reader.for_each_entries(|seven_entry, input| {
        if write_error.is_some() {
            return Ok(false);
        }
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            return Ok(false);
        }
        let Some(entry_path) = normalize_entry_path(&seven_entry.name) else {
            return Ok(true);
        };
        if !selection.matches(&entry_path) {
            return Ok(true);
        }
        if seven_entry.is_directory {
            if let Some(path) =
                finish_destination(dest, &entry_path, true, overwrite, &mut report.warnings)
            {
                let _ = std::fs::create_dir_all(&path);
                report.dirs += 1;
            }
            return Ok(true);
        }
        let entry_meta = archive
            .entry_by_path(&entry_path)
            .cloned()
            .unwrap_or(ArchiveEntry {
                index: 0,
                path: entry_path.clone(),
                is_dir: false,
                size: seven_entry.size,
                compressed_size: Some(seven_entry.compressed_size),
                modified: None,
                crc: None,
                encrypted: false,
                is_symlink: false,
                mode: None,
            });
        let Some(path) =
            finish_destination(dest, &entry_path, false, overwrite, &mut report.warnings)
        else {
            return Ok(true);
        };
        tracker.start_file(&entry_path);
        let mut file = match File::create(&path) {
            Ok(file) => file,
            Err(e) => {
                write_error = Some(EngineError::Io(e));
                return Ok(false);
            }
        };
        let mut buffer = [0u8; 128 * 1024];
        loop {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Ok(false);
            }
            match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = file.write_all(&buffer[..n]) {
                        drop(file);
                        let _ = std::fs::remove_file(&path);
                        write_error = Some(EngineError::Io(e));
                        return Ok(false);
                    }
                    tracker.add(n as u64);
                    report.bytes = report.bytes.saturating_add(n as u64);
                }
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    write_error = Some(EngineError::message(zipbox_i18n::tf(
                        "7Z 数据读取失败：{}",
                        &[&(e).to_string()[..]],
                    )));
                    return Ok(false);
                }
            }
        }
        file.flush().ok();
        drop(file);
        apply_metadata(&path, &entry_meta);
        tracker.finish_file();
        report.files += 1;
        Ok(true)
    });
    if let Some(error) = write_error {
        return Err(error);
    }
    if cancelled {
        return Err(EngineError::Cancelled);
    }
    result.map_err(|e| map_7z_error(e, password.is_some()))?;
    Ok(report)
}

fn extract_tar(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    format: ArchiveFormat,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let stream = open_tar_stream(&archive.physical_path, format)?;
    let mut tar = tar::Archive::new(stream);
    let mut report = ExtractReport::default();
    let entries = tar.entries().map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 TAR：{}", &[&(e).to_string()[..]]))
    })?;
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let mut entry = match entry {
            Ok(e) => e,
            Err(e) => {
                report.warnings.push(zipbox_i18n::tf(
                    "TAR 条目读取失败：{}",
                    &[&(e).to_string()[..]],
                ));
                continue;
            }
        };
        let raw_path = entry.path_bytes().to_vec();
        let name = String::from_utf8_lossy(&raw_path).to_string();
        let Some(entry_path) = normalize_entry_path(&name) else {
            report.warnings.push(zipbox_i18n::tf(
                "已跳过不安全的路径：{}",
                &[&(name).to_string()[..]],
            ));
            continue;
        };
        if !selection.matches(&entry_path) {
            continue;
        }
        let kind = entry.header().entry_type();
        let meta = archive
            .entry_by_path(&entry_path)
            .cloned()
            .unwrap_or(ArchiveEntry {
                index: 0,
                path: entry_path.clone(),
                is_dir: kind.is_dir(),
                size: entry.size(),
                compressed_size: None,
                modified: entry.header().mtime().ok().map(|v| v as i64),
                crc: None,
                encrypted: false,
                is_symlink: kind.is_symlink() || kind.is_hard_link(),
                mode: entry.header().mode().ok(),
            });
        if kind.is_symlink() || kind.is_hard_link() {
            report.warnings.push(zipbox_i18n::tf(
                "已跳过链接：{}",
                &[&(entry_path).to_string()[..]],
            ));
            continue;
        }
        if kind.is_dir() {
            if let Some(path) =
                finish_destination(dest, &entry_path, true, overwrite, &mut report.warnings)
            {
                apply_dir_metadata(&path, &meta);
                report.dirs += 1;
            }
            continue;
        }
        let Some(path) =
            finish_destination(dest, &entry_path, false, overwrite, &mut report.warnings)
        else {
            continue;
        };
        tracker.start_file(&entry_path);
        let written = write_stream(&mut entry, &path, &meta, tracker, cancel)?;
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

fn extract_single(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let mut report = ExtractReport::default();
    let Some(entry) = archive.entries.first() else {
        return Ok(report);
    };
    if !selection.matches(&entry.path) {
        return Ok(report);
    }
    let Some(path) = finish_destination(dest, &entry.path, false, overwrite, &mut report.warnings)
    else {
        return Ok(report);
    };
    let file = std::io::BufReader::new(File::open(&archive.physical_path)?);
    let mut reader: Box<dyn Read> = match archive.format {
        ArchiveFormat::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
        ArchiveFormat::Bzip2 => Box::new(bzip2::read::BzDecoder::new(file)),
        ArchiveFormat::Xz => Box::new(xz2::read::XzDecoder::new(file)),
        ArchiveFormat::Zstd => Box::new(zstd::stream::read::Decoder::new(file).map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "ZSTD 初始化失败：{}",
                &[&(e).to_string()[..]],
            ))
        })?),
        _ => return Err(EngineError::UnsupportedFormat),
    };
    tracker.start_file(&entry.path);
    let written = write_stream(&mut reader, &path, entry, tracker, cancel)?;
    tracker.finish_file();
    report.files += 1;
    report.bytes = report.bytes.saturating_add(written);
    Ok(report)
}

fn dos_time_to_unix(dos_time: u32) -> Option<i64> {
    let date = (dos_time >> 16) as u16;
    let time = (dos_time & 0xFFFF) as u16;
    let year = 1980 + ((date >> 9) & 0x7F) as i32;
    let month = ((date >> 5) & 0x0F) as u32;
    let day = (date & 0x1F) as u32;
    let hour = ((time >> 11) & 0x1F) as u32;
    let minute = ((time >> 5) & 0x3F) as u32;
    let second = ((time & 0x1F) * 2) as u32;
    let date = NaiveDate::from_ymd_opt(year, month, day)?;
    let naive = date.and_hms_opt(hour, minute, second)?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|d| d.timestamp())
}

fn extract_rar(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    password: Option<&str>,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let opener = if let Some(password) = password {
        unrar::Archive::with_password(&archive.physical_path, password)
    } else {
        unrar::Archive::new(&archive.physical_path)
    };
    let mut cursor = opener.open_for_processing().map_err(map_rar_error)?;
    let mut report = ExtractReport::default();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let header = cursor.read_header().map_err(map_rar_error)?;
        let Some(header) = header else {
            break;
        };
        let name = header.entry().filename.to_string_lossy().to_string();
        let unpacked_size = header.entry().unpacked_size;
        let is_dir = header.entry().is_directory();
        let is_encrypted = header.entry().is_encrypted();
        let file_time = header.entry().file_time;
        let Some(entry_path) = normalize_entry_path(&name) else {
            cursor = header.skip().map_err(map_rar_error)?;
            continue;
        };
        if !selection.matches(&entry_path) {
            cursor = header.skip().map_err(map_rar_error)?;
            continue;
        }
        if !is_dir && is_encrypted && password.is_none() {
            return Err(EngineError::PasswordRequired);
        }
        if is_dir {
            if let Some(path) =
                finish_destination(dest, &entry_path, true, overwrite, &mut report.warnings)
            {
                let _ = std::fs::create_dir_all(&path);
                report.dirs += 1;
            }
            cursor = header.skip().map_err(map_rar_error)?;
            continue;
        }
        let meta = ArchiveEntry {
            index: 0,
            path: entry_path.clone(),
            is_dir: false,
            size: unpacked_size,
            compressed_size: None,
            modified: dos_time_to_unix(file_time),
            crc: None,
            encrypted: is_encrypted,
            is_symlink: false,
            mode: None,
        };
        let Some(path) =
            finish_destination(dest, &entry_path, false, overwrite, &mut report.warnings)
        else {
            cursor = header.skip().map_err(map_rar_error)?;
            continue;
        };
        tracker.start_file(&entry_path);
        cursor = header.extract_to(&path).map_err(map_rar_error)?;
        apply_metadata(&path, &meta);
        tracker.add(unpacked_size);
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(unpacked_size);
    }
    Ok(report)
}

fn map_rar_error(error: unrar::error::UnrarError) -> EngineError {
    use unrar::error::Code;
    match error.code {
        Code::MissingPassword => EngineError::PasswordRequired,
        Code::BadPassword => EngineError::WrongPassword,
        _ => EngineError::message(zipbox_i18n::tf(
            "RAR 解压失败：{}",
            &[&(error).to_string()[..]],
        )),
    }
}

pub fn extract_entry_to(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    dest_file: &Path,
    password: Option<&str>,
) -> EngineResult<()> {
    if let Some(parent) = dest_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match archive.format {
        ArchiveFormat::Zip => {
            let file = File::open(&archive.physical_path)?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
            })?;
            let mut zf = if entry.encrypted {
                if password.is_none() {
                    return Err(EngineError::PasswordRequired);
                }
                zip.by_index_decrypt(entry.index, password.unwrap_or("").as_bytes())
                    .map_err(|e| map_zip_error(e, password.is_some()))?
            } else {
                zip.by_index(entry.index)
                    .map_err(|e| map_zip_error(e, password.is_some()))?
            };
            let mut out = File::create(dest_file)?;
            if let Err(error) = std::io::copy(&mut zf, &mut out) {
                let _ = std::fs::remove_file(dest_file);
                if entry.encrypted {
                    return Err(EngineError::WrongPassword);
                }
                return Err(EngineError::message(zipbox_i18n::tf(
                    "ZIP 数据读取失败：{}",
                    &[&(error).to_string()[..]],
                )));
            }
        }
        ArchiveFormat::SevenZ => {
            let file = File::open(&archive.physical_path)?;
            let mut reader = sevenz_rust2::ArchiveReader::new(
                file,
                sevenz_rust2::Password::from(password.unwrap_or("")),
            )
            .map_err(|e| map_7z_error(e, password.is_some()))?;
            let mut found = false;
            let mut write_error: Option<EngineError> = None;
            reader
                .for_each_entries(|seven_entry, input| {
                    if normalize_entry_path(&seven_entry.name).as_deref() != Some(&entry.path) {
                        return Ok(true);
                    }
                    found = true;
                    let mut out = match File::create(dest_file) {
                        Ok(f) => f,
                        Err(e) => {
                            write_error = Some(EngineError::Io(e));
                            return Ok(false);
                        }
                    };
                    if let Err(e) = std::io::copy(input, &mut out) {
                        write_error = Some(EngineError::message(zipbox_i18n::tf(
                            "7Z 数据读取失败：{}",
                            &[&(e).to_string()[..]],
                        )));
                        let _ = std::fs::remove_file(dest_file);
                        return Ok(false);
                    }
                    Ok(false)
                })
                .map_err(|e| map_7z_error(e, password.is_some()))?;
            if let Some(error) = write_error {
                return Err(error);
            }
            if !found {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                )));
            }
        }
        format if format.is_tar() => {
            let stream = open_tar_stream(&archive.physical_path, format)?;
            let mut tar = tar::Archive::new(stream);
            let entries = tar.entries().map_err(|e| {
                EngineError::message(zipbox_i18n::tf("无法读取 TAR：{}", &[&(e).to_string()[..]]))
            })?;
            let mut found = false;
            for item in entries {
                let mut item = match item {
                    Ok(i) => i,
                    Err(_) => continue,
                };
                let name = String::from_utf8_lossy(&item.path_bytes()).to_string();
                if normalize_entry_path(&name).as_deref() == Some(&entry.path) {
                    let mut out = File::create(dest_file)?;
                    std::io::copy(&mut item, &mut out)?;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                )));
            }
        }
        format if format.is_single_stream() => {
            let file = std::io::BufReader::new(File::open(&archive.physical_path)?);
            let mut reader: Box<dyn Read> = match format {
                ArchiveFormat::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
                ArchiveFormat::Bzip2 => Box::new(bzip2::read::BzDecoder::new(file)),
                ArchiveFormat::Xz => Box::new(xz2::read::XzDecoder::new(file)),
                ArchiveFormat::Zstd => {
                    Box::new(zstd::stream::read::Decoder::new(file).map_err(|e| {
                        EngineError::message(zipbox_i18n::tf(
                            "ZSTD 初始化失败：{}",
                            &[&(e).to_string()[..]],
                        ))
                    })?)
                }
                _ => return Err(EngineError::UnsupportedFormat),
            };
            let mut out = File::create(dest_file)?;
            std::io::copy(&mut reader, &mut out)?;
        }
        ArchiveFormat::Rar => {
            let opener = if let Some(password) = password {
                unrar::Archive::with_password(&archive.physical_path, password)
            } else {
                unrar::Archive::new(&archive.physical_path)
            };
            let mut cursor = opener.open_for_processing().map_err(map_rar_error)?;
            let mut found = false;
            loop {
                let Some(header) = cursor.read_header().map_err(map_rar_error)? else {
                    break;
                };
                let name = header.entry().filename.to_string_lossy().to_string();
                if normalize_entry_path(&name).as_deref() == Some(&entry.path) {
                    if header.entry().is_encrypted() && password.is_none() {
                        return Err(EngineError::PasswordRequired);
                    }
                    let _ = header.extract_to(dest_file).map_err(map_rar_error)?;
                    found = true;
                    break;
                }
                cursor = header.skip().map_err(map_rar_error)?;
            }
            if !found {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                )));
            }
        }
        ArchiveFormat::Iso => {
            let (mut iso, nodes) = iso_nodes(&archive.physical_path)?;
            let Some(node) = nodes.into_iter().find(|node| node.path == entry.path) else {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                )));
            };
            if node.entry.is_folder() {
                return Err(EngineError::message(zipbox_i18n::tr(
                    "无法把文件夹提取为文件",
                )));
            }
            let mut out = File::create(dest_file)?;
            copy_iso_entry(
                &mut iso,
                &node,
                &mut out,
                &mut |_| {},
                &AtomicBool::new(false),
            )?;
        }
        ArchiveFormat::Cab => {
            let file = File::open(&archive.physical_path)?;
            let mut cabinet = cab::Cabinet::new(file).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("无法读取 CAB：{}", &[&(e).to_string()[..]]))
            })?;
            let raw_name = cab_raw_name_for(&cabinet, &entry.path)?;
            let mut reader = cabinet.read_file(&raw_name).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("CAB 解压失败：{}", &[&(e).to_string()[..]]))
            })?;
            let mut out = File::create(dest_file)?;
            std::io::copy(&mut reader, &mut out)?;
        }
        ArchiveFormat::Xar => {
            let file = File::open(&archive.physical_path)?;
            let mut reader = apple_xar::reader::XarReader::new(file).map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "无法读取 XAR/PKG：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            let files = reader.files().map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "无法读取 XAR/PKG：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            let target = find_xar_file(&files, &entry.path).ok_or_else(|| {
                EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                ))
            })?;
            if !matches!(
                target.file_type,
                apple_xar::table_of_contents::FileType::File
            ) {
                return Err(EngineError::message(zipbox_i18n::tr(
                    "无法把该条目提取为文件",
                )));
            }
            let mut out = File::create(dest_file)?;
            reader
                .write_file_data_decoded_from_file(target, &mut out)
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "XAR 解压失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
        }
        _ => return Err(EngineError::UnsupportedFormat),
    }
    Ok(())
}

pub fn read_entry_bytes(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    limit: usize,
    password: Option<&str>,
) -> EngineResult<(Vec<u8>, bool)> {
    match archive.format {
        ArchiveFormat::Zip => {
            let file = File::open(&archive.physical_path)?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
            })?;
            let mut zf = if entry.encrypted {
                if password.is_none() {
                    return Err(EngineError::PasswordRequired);
                }
                zip.by_index_decrypt(entry.index, password.unwrap_or("").as_bytes())
                    .map_err(|e| map_zip_error(e, password.is_some()))?
            } else {
                zip.by_index(entry.index)
                    .map_err(|e| map_zip_error(e, password.is_some()))?
            };
            let result = read_limited(&mut zf, limit);
            if entry.encrypted {
                result.map_err(|error| match error {
                    EngineError::Cancelled => EngineError::Cancelled,
                    EngineError::PasswordRequired => EngineError::PasswordRequired,
                    EngineError::WrongPassword => EngineError::WrongPassword,
                    _ => EngineError::WrongPassword,
                })
            } else {
                result
            }
        }
        ArchiveFormat::SevenZ => {
            let file = File::open(&archive.physical_path)?;
            let mut reader = sevenz_rust2::ArchiveReader::new(
                file,
                sevenz_rust2::Password::from(password.unwrap_or("")),
            )
            .map_err(|e| map_7z_error(e, password.is_some()))?;
            let mut data = Vec::new();
            let mut truncated = false;
            let mut found = false;
            let mut read_error: Option<EngineError> = None;
            reader
                .for_each_entries(|seven_entry, input| {
                    if normalize_entry_path(&seven_entry.name).as_deref() != Some(&entry.path) {
                        return Ok(true);
                    }
                    found = true;
                    match read_limited(input, limit) {
                        Ok((bytes, cut)) => {
                            data = bytes;
                            truncated = cut;
                        }
                        Err(e) => {
                            read_error = Some(e);
                        }
                    }
                    Ok(false)
                })
                .map_err(|e| map_7z_error(e, password.is_some()))?;
            if let Some(error) = read_error {
                return Err(error);
            }
            if !found {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                )));
            }
            Ok((data, truncated))
        }
        format if format.is_tar() => {
            let stream = open_tar_stream(&archive.physical_path, format)?;
            let mut tar = tar::Archive::new(stream);
            let entries = tar.entries().map_err(|e| {
                EngineError::message(zipbox_i18n::tf("无法读取 TAR：{}", &[&(e).to_string()[..]]))
            })?;
            for item in entries {
                let mut item = match item {
                    Ok(i) => i,
                    Err(_) => continue,
                };
                let name = String::from_utf8_lossy(&item.path_bytes()).to_string();
                if normalize_entry_path(&name).as_deref() == Some(&entry.path) {
                    return read_limited(&mut item, limit);
                }
            }
            Err(EngineError::message(zipbox_i18n::tf(
                "找不到条目：{}",
                &[&(entry.path).to_string()[..]],
            )))
        }
        format if format.is_single_stream() => {
            let file = std::io::BufReader::new(File::open(&archive.physical_path)?);
            let mut reader: Box<dyn Read> = match format {
                ArchiveFormat::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
                ArchiveFormat::Bzip2 => Box::new(bzip2::read::BzDecoder::new(file)),
                ArchiveFormat::Xz => Box::new(xz2::read::XzDecoder::new(file)),
                ArchiveFormat::Zstd => {
                    Box::new(zstd::stream::read::Decoder::new(file).map_err(|e| {
                        EngineError::message(zipbox_i18n::tf(
                            "ZSTD 初始化失败：{}",
                            &[&(e).to_string()[..]],
                        ))
                    })?)
                }
                _ => return Err(EngineError::UnsupportedFormat),
            };
            read_limited(&mut reader, limit)
        }
        ArchiveFormat::Iso => {
            let (mut iso, nodes) = iso_nodes(&archive.physical_path)?;
            let Some(node) = nodes.into_iter().find(|node| node.path == entry.path) else {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                )));
            };
            let size = node.entry.file_size() as usize;
            let want = size.min(limit);
            let mut data = vec![0u8; want];
            if want > 0 {
                let mut offset = 0usize;
                while offset < want {
                    let n = iso
                        .read_file(&node.entry, offset, &mut data[offset..])
                        .ok_or_else(|| EngineError::message(zipbox_i18n::tr("ISO 数据读取失败")))?;
                    if n == 0 {
                        break;
                    }
                    offset += n;
                }
                data.truncate(offset);
            }
            Ok((data, size > limit))
        }
        ArchiveFormat::Cab => {
            let file = File::open(&archive.physical_path)?;
            let mut cabinet = cab::Cabinet::new(file).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("无法读取 CAB：{}", &[&(e).to_string()[..]]))
            })?;
            let raw_name = cab_raw_name_for(&cabinet, &entry.path)?;
            let mut reader = cabinet.read_file(&raw_name).map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "CAB 数据读取失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            read_limited(&mut reader, limit)
        }
        ArchiveFormat::Xar => {
            let file = File::open(&archive.physical_path)?;
            let mut reader = apple_xar::reader::XarReader::new(file).map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "无法读取 XAR/PKG：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            let files = reader.files().map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "无法读取 XAR/PKG：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            let target = find_xar_file(&files, &entry.path).ok_or_else(|| {
                EngineError::message(zipbox_i18n::tf(
                    "找不到条目：{}",
                    &[&(entry.path).to_string()[..]],
                ))
            })?;
            if !matches!(
                target.file_type,
                apple_xar::table_of_contents::FileType::File
            ) {
                return Err(EngineError::message(zipbox_i18n::tr(
                    "此条目是不可预览的目录或链接",
                )));
            }
            let mut sink = LimitedWriter::new(limit);
            reader
                .write_file_data_decoded_from_file(target, &mut sink)
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "XAR 数据读取失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            let truncated = sink.total > sink.data.len() as u64;
            Ok((sink.data, truncated))
        }
        ArchiveFormat::Rar => {
            if entry.size > 256 * 1024 * 1024 {
                return Err(EngineError::message(zipbox_i18n::tr(
                    "RAR 内文件过大，无法预览",
                )));
            }
            let opener = if let Some(password) = password {
                unrar::Archive::with_password(&archive.physical_path, password)
            } else {
                unrar::Archive::new(&archive.physical_path)
            };
            let mut cursor = opener.open_for_processing().map_err(map_rar_error)?;
            loop {
                let Some(header) = cursor.read_header().map_err(map_rar_error)? else {
                    break;
                };
                let name = header.entry().filename.to_string_lossy().to_string();
                if normalize_entry_path(&name).as_deref() == Some(&entry.path) {
                    if header.entry().is_encrypted() && password.is_none() {
                        return Err(EngineError::PasswordRequired);
                    }
                    let (data, _next) = header.read().map_err(map_rar_error)?;
                    let truncated = data.len() > limit;
                    let mut data = data;
                    data.truncate(limit);
                    return Ok((data, truncated));
                }
                cursor = header.skip().map_err(map_rar_error)?;
            }
            Err(EngineError::message(zipbox_i18n::tf(
                "找不到条目：{}",
                &[&(entry.path).to_string()[..]],
            )))
        }
        _ => Err(EngineError::UnsupportedFormat),
    }
}

fn find_xar_file<'a>(
    files: &'a [(String, apple_xar::table_of_contents::File)],
    wanted: &str,
) -> Option<&'a apple_xar::table_of_contents::File> {
    files.iter().find_map(|(path, file)| {
        let decoded = decode_xar_path(path);
        (normalize_entry_path(&decoded).as_deref() == Some(wanted)).then_some(file)
    })
}

struct LimitedWriter {
    data: Vec<u8>,
    limit: usize,
    total: u64,
}

impl LimitedWriter {
    fn new(limit: usize) -> Self {
        Self {
            data: Vec::with_capacity(limit.min(64 * 1024)),
            limit,
            total: 0,
        }
    }
}

impl Write for LimitedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.total = self.total.saturating_add(buf.len() as u64);
        if self.data.len() < self.limit {
            let take = (self.limit - self.data.len()).min(buf.len());
            self.data.extend_from_slice(&buf[..take]);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn cab_raw_name_for(cabinet: &cab::Cabinet<File>, wanted: &str) -> EngineResult<String> {
    for folder in cabinet.folder_entries() {
        for file in folder.file_entries() {
            let raw = file.name();
            if normalize_entry_path(raw).as_deref() == Some(wanted) {
                return Ok(raw.to_string());
            }
        }
    }
    Err(EngineError::message(zipbox_i18n::tf(
        "找不到条目：{}",
        &[&(wanted).to_string()[..]],
    )))
}

fn copy_iso_entry(
    iso: &mut iso9660_simple::ISO9660,
    node: &super::read::IsoNode,
    out: &mut dyn Write,
    progress: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> EngineResult<u64> {
    let size = node.entry.file_size() as usize;
    let mut buffer = [0u8; 128 * 1024];
    let mut offset = 0usize;
    while offset < size {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let want = (size - offset).min(buffer.len());
        let n = iso
            .read_file(&node.entry, offset, &mut buffer[..want])
            .ok_or_else(|| EngineError::message(zipbox_i18n::tr("ISO 数据读取失败")))?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
        offset += n;
        progress(n as u64);
    }
    Ok(offset as u64)
}

fn extract_iso(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let (mut iso, nodes) = iso_nodes(&archive.physical_path)?;
    let mut report = ExtractReport::default();
    for node in nodes {
        if !selection.matches(&node.path) {
            continue;
        }
        let is_dir = node.entry.is_folder();
        let meta = archive
            .entry_by_path(&node.path)
            .cloned()
            .unwrap_or_else(|| ArchiveEntry {
                index: 0,
                path: node.path.clone(),
                is_dir,
                size: if is_dir {
                    0
                } else {
                    node.entry.file_size() as u64
                },
                compressed_size: None,
                modified: None,
                crc: None,
                encrypted: false,
                is_symlink: false,
                mode: None,
            });
        if is_dir {
            if let Some(path) =
                finish_destination(dest, &node.path, true, overwrite, &mut report.warnings)
            {
                apply_dir_metadata(&path, &meta);
                report.dirs += 1;
            }
            continue;
        }
        let Some(path) =
            finish_destination(dest, &node.path, false, overwrite, &mut report.warnings)
        else {
            continue;
        };
        tracker.start_file(&node.path);
        let mut file = File::create(&path)?;
        let written = match copy_iso_entry(
            &mut iso,
            &node,
            &mut file,
            &mut |bytes| tracker.add(bytes),
            cancel,
        ) {
            Ok(written) => written,
            Err(error) => {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
        };
        file.flush()?;
        drop(file);
        apply_metadata(&path, &meta);
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

fn extract_cab(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut cabinet = cab::Cabinet::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 CAB：{}", &[&(e).to_string()[..]]))
    })?;
    let mut files: Vec<(String, String, u64)> = Vec::new();
    for folder in cabinet.folder_entries() {
        for entry in folder.file_entries() {
            let raw = entry.name().to_string();
            let Some(path) = normalize_entry_path(&raw) else {
                continue;
            };
            files.push((raw, path, entry.uncompressed_size() as u64));
        }
    }
    let mut report = ExtractReport::default();
    for (raw, path_name, size) in files {
        if !selection.matches(&path_name) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let Some(path) =
            finish_destination(dest, &path_name, false, overwrite, &mut report.warnings)
        else {
            continue;
        };
        let meta = archive
            .entry_by_path(&path_name)
            .cloned()
            .unwrap_or_else(|| ArchiveEntry {
                index: 0,
                path: path_name.clone(),
                is_dir: false,
                size,
                compressed_size: None,
                modified: None,
                crc: None,
                encrypted: false,
                is_symlink: false,
                mode: None,
            });
        tracker.start_file(&path_name);
        let mut reader = cabinet.read_file(&raw).map_err(|e| {
            EngineError::message(zipbox_i18n::tf("CAB 解压失败：{}", &[&(e).to_string()[..]]))
        })?;
        let written = write_stream(&mut reader, &path, &meta, tracker, cancel)?;
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(written);
    }
    Ok(report)
}

struct XarSink<'a, 'p> {
    file: File,
    tracker: &'a mut Tracker<'p>,
    cancel: &'a AtomicBool,
}

impl Write for XarSink<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        self.file.write_all(buf)?;
        self.tracker.add(buf.len() as u64);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

fn extract_xar(
    archive: &OpenedArchive,
    dest: &Path,
    selection: &Selection,
    overwrite: OverwriteMode,
    tracker: &mut Tracker<'_>,
    cancel: &AtomicBool,
) -> EngineResult<ExtractReport> {
    let file = File::open(&archive.physical_path)?;
    let mut reader = apple_xar::reader::XarReader::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "无法读取 XAR/PKG：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    let files = reader.files().map_err(|e| {
        EngineError::message(zipbox_i18n::tf(
            "无法读取 XAR/PKG：{}",
            &[&(e).to_string()[..]],
        ))
    })?;
    let mut report = ExtractReport::default();
    for (raw_path, item) in files {
        let decoded = decode_xar_path(&raw_path);
        let Some(entry_path) = normalize_entry_path(&decoded) else {
            continue;
        };
        if !selection.matches(&entry_path) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        if matches!(
            item.file_type,
            apple_xar::table_of_contents::FileType::Directory
        ) {
            if let Some(path) =
                finish_destination(dest, &entry_path, true, overwrite, &mut report.warnings)
            {
                let _ = std::fs::create_dir_all(path);
                report.dirs += 1;
            }
            continue;
        }
        if matches!(
            item.file_type,
            apple_xar::table_of_contents::FileType::Link
                | apple_xar::table_of_contents::FileType::HardLink
        ) {
            report.warnings.push(zipbox_i18n::tf(
                "已跳过符号链接：{}",
                &[&(entry_path).to_string()[..]],
            ));
            continue;
        }
        let size = item
            .data
            .as_ref()
            .map(|data| data.size)
            .or(item.size)
            .unwrap_or(0);
        let meta = archive
            .entry_by_path(&entry_path)
            .cloned()
            .unwrap_or_else(|| ArchiveEntry {
                index: 0,
                path: entry_path.clone(),
                is_dir: false,
                size,
                compressed_size: None,
                modified: None,
                crc: None,
                encrypted: false,
                is_symlink: false,
                mode: None,
            });
        let Some(path) =
            finish_destination(dest, &entry_path, false, overwrite, &mut report.warnings)
        else {
            continue;
        };
        tracker.start_file(&entry_path);
        let file = File::create(&path)?;
        let mut sink = XarSink {
            file,
            tracker,
            cancel,
        };
        let result = reader.write_file_data_decoded_from_file(&item, &mut sink);
        drop(sink);
        if let Err(error) = result {
            let _ = std::fs::remove_file(&path);
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            return Err(EngineError::message(zipbox_i18n::tf(
                "XAR 解压失败：{}",
                &[&(error).to_string()[..]],
            )));
        }
        apply_metadata(&path, &meta);
        tracker.finish_file();
        report.files += 1;
        report.bytes = report.bytes.saturating_add(size);
    }
    Ok(report)
}

fn read_limited(reader: &mut dyn Read, limit: usize) -> EngineResult<(Vec<u8>, bool)> {
    let mut data = Vec::with_capacity(limit.min(64 * 1024));
    let mut buffer = [0u8; 32 * 1024];
    let mut truncated = false;
    while data.len() < limit {
        let want = (limit - data.len()).min(buffer.len());
        let n = reader.read(&mut buffer[..want])?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..n]);
    }
    if data.len() >= limit {
        let mut probe = [0u8; 1];
        match reader.read(&mut probe) {
            Ok(1) => truncated = true,
            Ok(_) => {}
            Err(e) => {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "读取数据失败：{}",
                    &[&(e).to_string()[..]],
                )));
            }
        }
    }
    Ok((data, truncated))
}
