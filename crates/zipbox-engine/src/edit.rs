use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use walkdir::WalkDir;

use super::types::{
    ArchiveEntry, ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback,
    ProgressUpdate, normalize_entry_path,
};

#[derive(Debug, Clone, Default)]
pub struct ZipEdits {
    pub removals: Vec<String>,
    pub renames: Vec<(String, String)>,
    pub add_sources: Vec<PathBuf>,
    pub add_prefix: String,
    pub new_dirs: Vec<String>,
    pub copies: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct EditResult {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    pub renamed: usize,
    pub created: usize,
    pub copied: usize,
    pub warnings: Vec<String>,
    pub path: PathBuf,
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

    fn set_current(&mut self, name: &str) {
        self.current = name.to_string();
        self.emit(true);
    }

    fn add(&mut self, bytes: u64) {
        self.done += bytes;
        self.emit(false);
    }

    fn finish(&mut self) {
        self.files_done += 1;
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

fn removal_matches(removals: &[String], path: &str) -> bool {
    removals
        .iter()
        .any(|r| path == r || path.starts_with(&format!("{r}/")))
}

fn zip_datetime(meta: Option<&std::fs::Metadata>) -> zip::DateTime {
    use chrono::{Datelike, Local, Timelike};
    let Some(meta) = meta else {
        return zip::DateTime::default_for_write();
    };
    let Ok(modified) = meta.modified() else {
        return zip::DateTime::default_for_write();
    };
    let dt = chrono::DateTime::<Local>::from(modified);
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

fn zip_datetime_unix(timestamp: Option<i64>) -> zip::DateTime {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    let Some(timestamp) = timestamp else {
        return zip::DateTime::default_for_write();
    };
    let Some(dt) = Local.timestamp_opt(timestamp, 0).single() else {
        return zip::DateTime::default_for_write();
    };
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

fn zip_datetime_now() -> zip::DateTime {
    use chrono::{Datelike, Local, Timelike};
    let dt = Local::now();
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

fn add_plan(
    sources: &[PathBuf],
    prefix: &str,
    warnings: &mut Vec<String>,
) -> Vec<(String, PathBuf, bool, u64)> {
    let mut plan = Vec::new();
    let mut seen = HashSet::new();
    let prefix = prefix.trim_matches('/');
    for source in sources {
        let Some(base_name) = source.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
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
        let base_name = if prefix.is_empty() {
            base_name
        } else {
            format!("{prefix}/{base_name}")
        };
        if meta.is_file() {
            if let Some(name) = normalize_entry_path(&base_name)
                && seen.insert(name.clone())
            {
                plan.push((name, source.clone(), false, meta.len()));
            }
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let Some(root_name) = normalize_entry_path(&base_name) else {
            continue;
        };
        if seen.insert(root_name.clone()) {
            plan.push((root_name.clone(), source.clone(), true, 0));
        }
        for item in WalkDir::new(source).follow_links(false).sort_by_file_name() {
            let item = match item {
                Ok(i) => i,
                Err(e) => {
                    warnings.push(zipbox_i18n::tf("扫描失败：{}", &[&(e).to_string()[..]]));
                    continue;
                }
            };
            if item.depth() == 0 || item.file_type().is_symlink() {
                continue;
            }
            let Ok(rel) = item.path().strip_prefix(source) else {
                continue;
            };
            let name = format!("{root_name}/{}", rel.to_string_lossy().replace('\\', "/"));
            let Some(name) = normalize_entry_path(&name) else {
                continue;
            };
            if !seen.insert(name.clone()) {
                continue;
            }
            let Ok(meta) = item.metadata() else {
                continue;
            };
            plan.push((
                name,
                item.path().to_path_buf(),
                item.file_type().is_dir(),
                meta.len(),
            ));
        }
    }
    plan
}

pub fn save_edits(
    archive: &OpenedArchive,
    edits: &ZipEdits,
    dest: &Path,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<EditResult> {
    match archive.format {
        ArchiveFormat::Zip => save_zip_edits(archive, edits, dest, password, progress, cancel),
        ArchiveFormat::SevenZ => save_7z_edits(archive, edits, dest, password, progress, cancel),
        _ => Err(EngineError::message(zipbox_i18n::tr(
            "只有 ZIP 和 7Z 压缩包支持编辑",
        ))),
    }
}

fn save_zip_edits(
    archive: &OpenedArchive,
    edits: &ZipEdits,
    dest: &Path,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<EditResult> {
    if archive.is_split {
        return Err(EngineError::message(zipbox_i18n::tr(
            "分卷压缩包暂不支持编辑",
        )));
    }
    let password = password.filter(|value| !value.is_empty());
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent)?;
    let mut warnings = Vec::new();
    #[cfg(unix)]
    let existing_permissions = dest.metadata().ok().map(|meta| meta.permissions());
    let additions = add_plan(&edits.add_sources, &edits.add_prefix, &mut warnings);
    let added_names: HashSet<String> = additions.iter().map(|(n, _, _, _)| n.clone()).collect();
    let total_added: u64 = additions.iter().map(|(_, _, _, s)| *s).sum();
    let copy_entries = edits
        .copies
        .iter()
        .filter_map(|(source, target)| {
            archive
                .entry_by_path(source)
                .map(|entry| (source.clone(), target.clone(), entry))
        })
        .collect::<Vec<_>>();
    let total_copied: u64 = copy_entries
        .iter()
        .filter(|(_, _, entry)| !entry.is_dir)
        .map(|(_, _, entry)| entry.size)
        .sum();
    let copy_files = copy_entries
        .iter()
        .filter(|(_, _, entry)| !entry.is_dir)
        .count();
    let total = total_added.saturating_add(total_copied);
    let files_total = additions.iter().filter(|(_, _, dir, _)| !dir).count() + copy_files;
    let mut tracker = Tracker::new(progress, total, files_total);
    let mut temp = tempfile::Builder::new()
        .prefix(".zipbox-editing-")
        .tempfile_in(&parent)
        .map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "无法创建临时文件：{}",
                &[&(e).to_string()[..]],
            ))
        })?;
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut renamed = 0usize;
    let mut created = 0usize;
    let mut copied = 0usize;
    let mut files = 0usize;

    {
        let source_file = File::open(&archive.physical_path)?;
        let mut source = zip::ZipArchive::new(source_file).map_err(|e| {
            EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
        })?;
        if archive.encrypted
            && let Some(target) = archive
                .entries
                .iter()
                .find(|entry| entry.encrypted && !entry.is_dir)
        {
            source
                .by_index_decrypt(target.index, password.unwrap_or("").as_bytes())
                .map_err(|error| super::extract::map_zip_error(error, true))?;
        }
        let mut writer = zip::ZipWriter::new(temp.as_file_mut());
        writer
            .set_raw_comment(source.comment().into())
            .map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "写入 ZIP 注释失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
        let rename_map: HashMap<&str, &str> = edits
            .renames
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        for index in 0..source.len() {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let raw = source.by_index_raw(index).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("读取条目失败：{}", &[&(e).to_string()[..]]))
            })?;
            let raw_name = raw.name_raw().to_vec();
            let fallback = raw.name().ok().map(|n| n.into_owned());
            let name = super::read::decode_zip_name(&raw_name, fallback.as_deref());
            let Some(path) = normalize_entry_path(&name) else {
                continue;
            };
            if removal_matches(&edits.removals, &path) || added_names.contains(&path) {
                removed += 1;
                continue;
            }
            let new_name = rename_map.get(path.as_str()).copied().unwrap_or(&path);
            if new_name != path {
                renamed += 1;
            }
            let mut new_name = new_name.to_string();
            let is_dir = raw.is_dir()
                || archive
                    .entry_by_path(&path)
                    .is_some_and(|entry| entry.is_dir);
            if is_dir && !new_name.ends_with('/') {
                new_name.push('/');
            }
            if let Some(entry) = archive.entry_by_path(&path)
                && !entry.is_dir
                && !entry.is_symlink
            {
                files += 1;
            }
            writer.raw_copy_file_rename(raw, &new_name).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("复制条目失败：{}", &[&(e).to_string()[..]]))
            })?;
        }
        for (name, source_path, is_dir, _) in &additions {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let meta = std::fs::metadata(source_path).ok();
            let mut options = zip::write::SimpleFileOptions::default()
                .last_modified_time(zip_datetime(meta.as_ref()))
                .large_file(
                    meta.as_ref()
                        .map(|m| m.len() > u32::MAX as u64)
                        .unwrap_or(false),
                );
            #[cfg(unix)]
            if let Some(meta) = &meta {
                use std::os::unix::fs::PermissionsExt;
                options = options.unix_permissions(meta.permissions().mode());
            }
            if *is_dir {
                writer.add_directory(name, options).map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "添加目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                continue;
            }
            if archive.encrypted {
                options = options.with_aes_encryption(zip::AesMode::Aes256, password.unwrap_or(""));
            }
            writer.start_file(name, options).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("添加文件失败：{}", &[&(e).to_string()[..]]))
            })?;
            tracker.set_current(name);
            let mut file = File::open(source_path)?;
            let mut buffer = [0u8; 128 * 1024];
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(EngineError::Cancelled);
                }
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&buffer[..n])?;
                tracker.add(n as u64);
            }
            tracker.finish();
            added += 1;
        }
        for dir in &edits.new_dirs {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let Some(dir) = normalize_entry_path(dir) else {
                warnings.push(zipbox_i18n::tr("已跳过不安全的目录名").to_string());
                continue;
            };
            if archive.entry_by_path(&dir).is_some() {
                warnings.push(zipbox_i18n::tf("目录已存在：{}", &[&(dir).to_string()[..]]));
                continue;
            }
            let options = zip::write::SimpleFileOptions::default()
                .last_modified_time(zip_datetime_now())
                .unix_permissions(0o755);
            writer.add_directory(&dir, options).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("创建目录失败：{}", &[&(e).to_string()[..]]))
            })?;
            created += 1;
        }
        let mut copy_targets = HashSet::new();
        for (source_path, target, entry) in &copy_entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let Some(target) = normalize_entry_path(target) else {
                warnings.push(zipbox_i18n::tf(
                    "已跳过不安全的复制目标：{}",
                    &[&(target).to_string()[..]],
                ));
                continue;
            };
            if !copy_targets.insert(target.clone()) {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "复制目标重复：{}",
                    &[&(target).to_string()[..]],
                )));
            }
            if archive.entry_by_path(&target).is_some()
                && !removal_matches(&edits.removals, &target)
            {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "目标已存在：{}",
                    &[&(target).to_string()[..]],
                )));
            }
            if entry.is_dir {
                let options = zip::write::SimpleFileOptions::default()
                    .last_modified_time(zip_datetime_unix(entry.modified))
                    .unix_permissions(entry.mode.unwrap_or(0o755));
                writer.add_directory(&target, options).map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "复制目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
                copied += 1;
                continue;
            }
            let raw = source.by_index_raw(entry.index).map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "读取复制条目失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?;
            writer.raw_copy_file_rename(raw, &target).map_err(|e| {
                EngineError::message(zipbox_i18n::tf("复制条目失败：{}", &[&(e).to_string()[..]]))
            })?;
            tracker.set_current(&target);
            tracker.add(entry.size);
            tracker.finish();
            copied += 1;
            files += 1;
            let _ = source_path;
        }
        writer.finish().map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "完成 ZIP 失败：{}",
                &[&(e).to_string()[..]],
            ))
        })?;
    }
    temp.as_file().sync_all().ok();
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    temp.persist(dest).map_err(|e| EngineError::Io(e.error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions =
            existing_permissions.unwrap_or_else(|| std::fs::Permissions::from_mode(0o644));
        let _ = std::fs::set_permissions(dest, permissions);
    }
    Ok(EditResult {
        files,
        added,
        removed,
        renamed,
        created,
        copied,
        warnings,
        path: dest.to_path_buf(),
    })
}

pub fn replace_entry(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    expected: &[u8],
    replacement: &[u8],
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<OpenedArchive> {
    match archive.format {
        ArchiveFormat::Zip => replace_zip_entry(
            archive,
            entry,
            expected,
            replacement,
            password,
            progress,
            cancel,
        ),
        ArchiveFormat::SevenZ => replace_7z_entry(
            archive,
            entry,
            expected,
            replacement,
            password,
            progress,
            cancel,
        ),
        _ => Err(EngineError::message(zipbox_i18n::tr(
            "此压缩包不支持原位编辑",
        ))),
    }
}

fn replace_zip_entry(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    expected: &[u8],
    replacement: &[u8],
    password: Option<&str>,
    mut progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<OpenedArchive> {
    if archive.is_split {
        return Err(EngineError::message(zipbox_i18n::tr(
            "此压缩包不支持原位编辑",
        )));
    }
    let password = password.filter(|value| !value.is_empty());
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let changed = || {
        EngineError::message(zipbox_i18n::tr(
            "压缩包中的原文件已变更，请重新打开压缩包后再编辑",
        ))
    };
    let zip_error = |error: zip::result::ZipError| {
        EngineError::message(zipbox_i18n::tf(
            "更新 ZIP 失败：{}",
            &[&(error).to_string()[..]],
        ))
    };
    let dest = archive.physical_path.canonicalize()?;
    let source_file = File::open(&dest)?;
    let original = source_file.metadata()?;
    if original.permissions().readonly() {
        return Err(EngineError::message(zipbox_i18n::tr("压缩包文件为只读")));
    }
    let mut source = zip::ZipArchive::new(source_file).map_err(zip_error)?;
    if source.has_duplicate_names() {
        return Err(EngineError::message(zipbox_i18n::tr(
            "ZIP 包含重名条目，无法安全编辑",
        )));
    }
    if source.offset() != 0 {
        return Err(EngineError::message(zipbox_i18n::tr(
            "不支持编辑带前导数据的 ZIP",
        )));
    }
    let raw_encrypted = {
        let raw = source.by_index_raw(entry.index).map_err(zip_error)?;
        let decoded = raw.name().ok();
        let path = super::read::decode_zip_name(raw.name_raw(), decoded.as_deref());
        if normalize_entry_path(&path).as_deref() != Some(entry.path.as_str())
            || raw.is_dir()
            || raw.is_symlink()
            || raw.size() != expected.len() as u64
        {
            return Err(changed());
        }
        raw.encrypted()
    };
    {
        let mut current = if raw_encrypted {
            source
                .by_index_decrypt(entry.index, password.unwrap_or("").as_bytes())
                .map_err(|error| super::extract::map_zip_error(error, password.is_some()))?
        } else {
            source.by_index(entry.index).map_err(zip_error)?
        };
        let mut bytes = Vec::with_capacity(expected.len());
        if let Err(error) = current
            .by_ref()
            .take(expected.len() as u64 + 1)
            .read_to_end(&mut bytes)
        {
            if raw_encrypted {
                return Err(EngineError::WrongPassword);
            }
            return Err(zip_error(zip::result::ZipError::Io(error)));
        }
        if bytes != expected {
            return Err(changed());
        }
    }

    let mut temp = tempfile::Builder::new()
        .prefix(".zipbox-editing-")
        .suffix(".zip")
        .tempfile_in(dest.parent().unwrap_or_else(|| Path::new(".")))?;
    let entries = source.len();
    {
        let mut tracker = Tracker::new(&mut progress, original.len(), entries);
        let mut writer = zip::ZipWriter::new(temp.as_file_mut());
        writer
            .set_raw_comment(source.comment().into())
            .map_err(zip_error)?;
        for index in 0..entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let raw = source.by_index_raw(index).map_err(zip_error)?;
            let compressed_size = raw.compressed_size();
            if index == entry.index {
                tracker.set_current(&entry.path);
                let mut options = raw
                    .options()
                    .into_full_options()
                    .with_file_comment(raw.comment())
                    .name(raw.name_raw());
                if raw.encrypted() {
                    let Some(password) = password else {
                        return Err(EngineError::PasswordRequired);
                    };
                    options = options.with_aes_encryption(zip::AesMode::Aes256, password);
                }
                writer.start_file_with_options(options).map_err(zip_error)?;
                writer.write_all(replacement)?;
            } else {
                writer.raw_copy_file(raw).map_err(zip_error)?;
            }
            tracker.add(compressed_size);
            tracker.finish();
        }
        writer.finish().map_err(zip_error)?;
    }
    drop(source);

    let mut opened = super::read::open_archive(temp.path(), None, progress)?;
    let mut matching = opened.entries.iter().filter(|e| e.path == entry.path);
    if !matching.next().is_some_and(|e| e.index == entry.index) || matching.next().is_some() {
        return Err(EngineError::message(zipbox_i18n::tr(
            "无法唯一确认文件在 ZIP 中的位置",
        )));
    }
    opened.physical_path = archive.physical_path.clone();
    opened.display_path = archive.display_path.clone();
    opened.display_name = archive.display_name.clone();
    #[cfg(unix)]
    temp.as_file().set_permissions(original.permissions())?;
    temp.as_file().sync_all()?;
    let latest = dest.metadata()?;
    if latest.len() != original.len() || latest.modified()? != original.modified()? {
        return Err(changed());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(EngineError::Cancelled);
    }
    // Replace only after validation, without unlinking the original on a failed save.
    temp.persist(dest)
        .map_err(|error| EngineError::Io(error.error))?;
    Ok(opened)
}

struct CancelReader<'a, R: Read + ?Sized> {
    inner: &'a mut R,
    cancel: &'a AtomicBool,
}

impl<R: Read + ?Sized> Read for CancelReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        self.inner.read(buf)
    }
}

struct TrackerReader<'a, 'p, R: Read + ?Sized> {
    inner: &'a mut R,
    tracker: &'a mut Tracker<'p>,
    cancel: &'a AtomicBool,
}

impl<R: Read + ?Sized> Read for TrackerReader<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let read = self.inner.read(buf)?;
        if read > 0 {
            self.tracker.add(read as u64);
        }
        Ok(read)
    }
}

struct SevenEditState<'a, 'p> {
    edits: &'a ZipEdits,
    added_names: &'a HashSet<String>,
    rename_map: &'a HashMap<&'a str, &'a str>,
    copy_targets: &'a HashMap<String, Vec<(String, bool)>>,
    tracker: &'a mut Tracker<'p>,
    cancel: &'a AtomicBool,
    removed: usize,
    renamed: usize,
    copied: usize,
    files: usize,
}

fn process_seven_entry<W: Write + Seek>(
    writer: &mut sevenz_rust2::ArchiveWriter<W>,
    seven_entry: &sevenz_rust2::ArchiveEntry,
    input: &mut dyn Read,
    state: &mut SevenEditState<'_, '_>,
) -> EngineResult<bool> {
    if state.cancel.load(Ordering::Relaxed) {
        return Err(EngineError::Cancelled);
    }
    let Some(path) = normalize_entry_path(&seven_entry.name) else {
        return Ok(true);
    };
    if seven_entry.is_anti_item {
        return Ok(true);
    }
    let is_removed =
        removal_matches(&state.edits.removals, &path) || state.added_names.contains(&path);
    let new_name = state
        .rename_map
        .get(path.as_str())
        .copied()
        .unwrap_or(&path)
        .to_string();
    let targets = state.copy_targets.get(&path).cloned();
    if is_removed {
        state.removed += 1;
    }
    if seven_entry.is_directory {
        if !is_removed {
            if new_name != path {
                state.renamed += 1;
            }
            let mut entry = seven_entry.clone();
            entry.name = new_name;
            writer
                .push_archive_entry::<File>(entry, None)
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "写入 7Z 目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
        }
        if let Some(targets) = targets {
            for (target, _) in targets {
                let mut entry = seven_entry.clone();
                entry.name = target;
                writer
                    .push_archive_entry::<File>(entry, None)
                    .map_err(|e| {
                        EngineError::message(zipbox_i18n::tf(
                            "复制目录失败：{}",
                            &[&(e).to_string()[..]],
                        ))
                    })?;
                state.copied += 1;
            }
        }
        return Ok(true);
    }
    if let Some(targets) = targets {
        let mut spool = tempfile::tempfile()?;
        let mut buffer = [0u8; 128 * 1024];
        loop {
            if state.cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            spool.write_all(&buffer[..read])?;
        }
        if !is_removed {
            if new_name != path {
                state.renamed += 1;
            }
            spool.seek(SeekFrom::Start(0))?;
            let mut entry = seven_entry.clone();
            entry.name = new_name;
            let mut check = CancelReader {
                inner: &mut spool,
                cancel: state.cancel,
            };
            writer
                .push_archive_entry(entry, Some(&mut check))
                .map_err(|e| {
                    if state.cancel.load(Ordering::Relaxed) {
                        EngineError::Cancelled
                    } else {
                        EngineError::message(zipbox_i18n::tf(
                            "写入 7Z 条目失败：{}",
                            &[&(e).to_string()[..]],
                        ))
                    }
                })?;
            state.files += 1;
        }
        for (target, _) in targets {
            spool.seek(SeekFrom::Start(0))?;
            let mut entry = seven_entry.clone();
            entry.name = target.clone();
            state.tracker.set_current(&target);
            let result = {
                let mut tracked = TrackerReader {
                    inner: &mut spool,
                    tracker: &mut *state.tracker,
                    cancel: state.cancel,
                };
                writer.push_archive_entry(entry, Some(&mut tracked))
            };
            result.map_err(|e| {
                if state.cancel.load(Ordering::Relaxed) {
                    EngineError::Cancelled
                } else {
                    EngineError::message(zipbox_i18n::tf(
                        "复制条目失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                }
            })?;
            state.tracker.finish();
            state.copied += 1;
            state.files += 1;
        }
        return Ok(true);
    }
    if is_removed {
        return Ok(true);
    }
    if new_name != path {
        state.renamed += 1;
    }
    let mut entry = seven_entry.clone();
    entry.name = new_name;
    let mut check = CancelReader {
        inner: input,
        cancel: state.cancel,
    };
    writer
        .push_archive_entry(entry, Some(&mut check))
        .map_err(|e| {
            if state.cancel.load(Ordering::Relaxed) {
                EngineError::Cancelled
            } else {
                EngineError::message(zipbox_i18n::tf(
                    "写入 7Z 条目失败：{}",
                    &[&(e).to_string()[..]],
                ))
            }
        })?;
    state.files += 1;
    Ok(true)
}

fn save_7z_edits(
    archive: &OpenedArchive,
    edits: &ZipEdits,
    dest: &Path,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<EditResult> {
    use sevenz_rust2::{
        ArchiveEntry as SevenEntry, ArchiveReader, ArchiveWriter, EncoderConfiguration, Password,
        encoder_options::{AesEncoderOptions, Lzma2Options},
    };
    if archive.is_split {
        return Err(EngineError::message(zipbox_i18n::tr(
            "分卷压缩包暂不支持编辑",
        )));
    }
    let password = password.filter(|value| !value.is_empty());
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent)?;
    let mut warnings = Vec::new();
    #[cfg(unix)]
    let existing_permissions = dest.metadata().ok().map(|meta| meta.permissions());
    let additions = add_plan(&edits.add_sources, &edits.add_prefix, &mut warnings);
    let added_names: HashSet<String> = additions.iter().map(|(n, _, _, _)| n.clone()).collect();
    let total_added: u64 = additions.iter().map(|(_, _, _, s)| *s).sum();
    let mut copy_targets: HashMap<String, Vec<(String, bool)>> = HashMap::new();
    let mut seen_copy_targets = HashSet::new();
    let mut total_copied = 0u64;
    let mut copy_files = 0usize;
    for (source, target) in &edits.copies {
        let Some(entry) = archive.entry_by_path(source) else {
            continue;
        };
        let Some(target) = normalize_entry_path(target) else {
            warnings.push(zipbox_i18n::tf(
                "已跳过不安全的复制目标：{}",
                &[&(target).to_string()[..]],
            ));
            continue;
        };
        if !seen_copy_targets.insert(target.clone()) {
            return Err(EngineError::message(zipbox_i18n::tf(
                "复制目标重复：{}",
                &[&(target).to_string()[..]],
            )));
        }
        if archive.entry_by_path(&target).is_some() && !removal_matches(&edits.removals, &target) {
            return Err(EngineError::message(zipbox_i18n::tf(
                "目标已存在：{}",
                &[&(target).to_string()[..]],
            )));
        }
        if !entry.is_dir {
            total_copied = total_copied.saturating_add(entry.size);
            copy_files += 1;
        }
        copy_targets
            .entry(source.clone())
            .or_default()
            .push((target, entry.is_dir));
    }
    let total = total_added.saturating_add(total_copied);
    let files_total = additions.iter().filter(|(_, _, dir, _)| !dir).count() + copy_files;
    let mut tracker = Tracker::new(progress, total, files_total);
    let mut temp = tempfile::Builder::new()
        .prefix(".zipbox-editing-")
        .suffix(".7z")
        .tempfile_in(&parent)
        .map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "无法创建临时文件：{}",
                &[&(e).to_string()[..]],
            ))
        })?;
    let mut added = 0usize;
    let mut created = 0usize;
    let (removed, renamed, copied, files);
    {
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
        methods.push(Lzma2Options::from_level(5).into());
        writer.set_content_methods(methods);
        writer.set_encrypt_header(password.is_some());
        let source_file = File::open(&archive.physical_path)?;
        let mut reader = ArchiveReader::new(source_file, Password::from(password.unwrap_or("")))
            .map_err(|e| super::extract::map_7z_error(e, password.is_some()))?;
        let rename_map: HashMap<&str, &str> = edits
            .renames
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let mut job_error: Option<EngineError> = None;
        let mut state = SevenEditState {
            edits,
            added_names: &added_names,
            rename_map: &rename_map,
            copy_targets: &copy_targets,
            tracker: &mut tracker,
            cancel,
            removed: 0,
            renamed: 0,
            copied: 0,
            files: 0,
        };
        let result = reader.for_each_entries(|seven_entry, input| {
            if job_error.is_some() {
                return Ok(false);
            }
            match process_seven_entry(&mut writer, seven_entry, input, &mut state) {
                Ok(keep_going) => Ok(keep_going),
                Err(EngineError::Cancelled) => {
                    job_error = Some(EngineError::Cancelled);
                    Ok(false)
                }
                Err(error) => {
                    job_error = Some(error);
                    Ok(false)
                }
            }
        });
        removed = state.removed;
        renamed = state.renamed;
        copied = state.copied;
        files = state.files;
        if let Some(error) = job_error {
            return Err(error);
        }
        result.map_err(|e| super::extract::map_7z_error(e, password.is_some()))?;
        for dir in &edits.new_dirs {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let Some(dir) = normalize_entry_path(dir) else {
                warnings.push(zipbox_i18n::tr("已跳过不安全的目录名").to_string());
                continue;
            };
            if archive.entry_by_path(&dir).is_some() {
                warnings.push(zipbox_i18n::tf("目录已存在：{}", &[&(dir).to_string()[..]]));
                continue;
            }
            let entry = SevenEntry::new_directory(&dir);
            writer
                .push_archive_entry::<File>(entry, None)
                .map_err(|e| {
                    EngineError::message(zipbox_i18n::tf(
                        "创建 7Z 目录失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                })?;
            created += 1;
        }
        for (name, source_path, is_dir, _) in &additions {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let entry = SevenEntry::from_path(source_path, name.clone());
            if *is_dir {
                writer
                    .push_archive_entry::<File>(entry, None)
                    .map_err(|e| {
                        EngineError::message(zipbox_i18n::tf(
                            "添加 7Z 目录失败：{}",
                            &[&(e).to_string()[..]],
                        ))
                    })?;
                continue;
            }
            tracker.set_current(name);
            let mut file = File::open(source_path)?;
            let result = {
                let mut tracked = TrackerReader {
                    inner: &mut file,
                    tracker: &mut tracker,
                    cancel,
                };
                writer.push_archive_entry(entry, Some(&mut tracked))
            };
            result.map_err(|e| {
                if cancel.load(Ordering::Relaxed) {
                    EngineError::Cancelled
                } else {
                    EngineError::message(zipbox_i18n::tf(
                        "添加 7Z 文件失败：{}",
                        &[&(e).to_string()[..]],
                    ))
                }
            })?;
            tracker.finish();
            added += 1;
        }
        writer.finish().map_err(|e| {
            EngineError::message(zipbox_i18n::tf("完成 7Z 失败：{}", &[&(e).to_string()[..]]))
        })?;
    }
    temp.as_file().sync_all().ok();
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    temp.persist(dest)
        .map_err(|error| EngineError::Io(error.error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions =
            existing_permissions.unwrap_or_else(|| std::fs::Permissions::from_mode(0o644));
        let _ = std::fs::set_permissions(dest, permissions);
    }
    Ok(EditResult {
        files,
        added,
        removed,
        renamed,
        created,
        copied,
        warnings,
        path: dest.to_path_buf(),
    })
}

fn replace_7z_entry(
    archive: &OpenedArchive,
    entry: &ArchiveEntry,
    expected: &[u8],
    replacement: &[u8],
    password: Option<&str>,
    mut progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<OpenedArchive> {
    use sevenz_rust2::{
        ArchiveReader, ArchiveWriter, EncoderConfiguration, Password,
        encoder_options::{AesEncoderOptions, Lzma2Options},
    };
    if archive.is_split {
        return Err(EngineError::message(zipbox_i18n::tr(
            "此压缩包不支持原位编辑",
        )));
    }
    let password = password.filter(|value| !value.is_empty());
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let changed = || {
        EngineError::message(zipbox_i18n::tr(
            "压缩包中的原文件已变更，请重新打开压缩包后再编辑",
        ))
    };
    if archive
        .entries
        .iter()
        .filter(|e| e.path == entry.path)
        .count()
        != 1
    {
        return Err(EngineError::message(zipbox_i18n::tr(
            "压缩包包含重名条目，无法安全编辑",
        )));
    }
    let dest = archive.physical_path.canonicalize()?;
    let original = std::fs::metadata(&dest)?;
    if original.permissions().readonly() {
        return Err(EngineError::message(zipbox_i18n::tr("压缩包文件为只读")));
    }
    let (current, truncated) =
        super::extract::read_entry_bytes(archive, entry, expected.len() + 1, password)?;
    if truncated || current != expected {
        return Err(changed());
    }
    let mut temp = tempfile::Builder::new()
        .prefix(".zipbox-editing-")
        .suffix(".7z")
        .tempfile_in(dest.parent().unwrap_or_else(|| Path::new(".")))?;
    let entries_total = archive.file_count().max(1);
    {
        let mut tracker = Tracker::new(&mut progress, original.len(), entries_total);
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
        methods.push(Lzma2Options::from_level(5).into());
        writer.set_content_methods(methods);
        writer.set_encrypt_header(password.is_some());
        let source_file = File::open(&dest)?;
        let mut reader = ArchiveReader::new(source_file, Password::from(password.unwrap_or("")))
            .map_err(|e| super::extract::map_7z_error(e, password.is_some()))?;
        let mut found = false;
        let mut write_error: Option<EngineError> = None;
        let result = reader.for_each_entries(|seven_entry, input| {
            if write_error.is_some() {
                return Ok(false);
            }
            if cancel.load(Ordering::Relaxed) {
                write_error = Some(EngineError::Cancelled);
                return Ok(false);
            }
            if seven_entry.is_anti_item {
                return Ok(true);
            }
            let Some(path) = normalize_entry_path(&seven_entry.name) else {
                return Ok(true);
            };
            let mut entry_clone = seven_entry.clone();
            if path == entry.path && !seven_entry.is_directory {
                found = true;
                tracker.set_current(&entry.path);
                let mut source = std::io::Cursor::new(replacement);
                let mut check = CancelReader {
                    inner: &mut source,
                    cancel,
                };
                if let Err(error) = writer.push_archive_entry(entry_clone, Some(&mut check)) {
                    if cancel.load(Ordering::Relaxed) {
                        write_error = Some(EngineError::Cancelled);
                    } else {
                        write_error = Some(EngineError::message(zipbox_i18n::tf(
                            "写入 7Z 失败：{}",
                            &[&(error).to_string()[..]],
                        )));
                    }
                    return Ok(false);
                }
                tracker.add(replacement.len() as u64);
                tracker.finish();
                return Ok(true);
            }
            entry_clone.name.clone_from(&seven_entry.name);
            let mut check = CancelReader {
                inner: input,
                cancel,
            };
            if let Err(error) = writer.push_archive_entry(entry_clone, Some(&mut check)) {
                if cancel.load(Ordering::Relaxed) {
                    write_error = Some(EngineError::Cancelled);
                } else {
                    write_error = Some(EngineError::message(zipbox_i18n::tf(
                        "写入 7Z 失败：{}",
                        &[&(error).to_string()[..]],
                    )));
                }
                return Ok(false);
            }
            if !seven_entry.is_directory {
                tracker.finish();
            }
            Ok(true)
        });
        if let Some(error) = write_error {
            return Err(error);
        }
        result.map_err(|e| super::extract::map_7z_error(e, password.is_some()))?;
        if !found {
            return Err(changed());
        }
        writer.finish().map_err(|e| {
            EngineError::message(zipbox_i18n::tf("完成 7Z 失败：{}", &[&(e).to_string()[..]]))
        })?;
    }
    temp.as_file().sync_all()?;
    let mut opened = super::read::open_archive(temp.path(), password, progress)?;
    let mut matching = opened.entries.iter().filter(|e| e.path == entry.path);
    if matching.next().is_none() || matching.next().is_some() {
        return Err(EngineError::message(zipbox_i18n::tr(
            "无法唯一确认文件在压缩包中的位置",
        )));
    }
    opened.physical_path = archive.physical_path.clone();
    opened.display_path = archive.display_path.clone();
    opened.display_name = archive.display_name.clone();
    #[cfg(unix)]
    temp.as_file().set_permissions(original.permissions())?;
    let latest = dest.metadata()?;
    if latest.len() != original.len() || latest.modified()? != original.modified()? {
        return Err(changed());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(EngineError::Cancelled);
    }
    temp.persist(dest)
        .map_err(|error| EngineError::Io(error.error))?;
    Ok(opened)
}
