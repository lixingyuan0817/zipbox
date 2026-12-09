use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use walkdir::WalkDir;

use super::types::{
    ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback, ProgressUpdate,
    normalize_entry_path,
};

#[derive(Debug, Clone, Default)]
pub struct ZipEdits {
    pub removals: Vec<String>,
    pub renames: Vec<(String, String)>,
    pub add_sources: Vec<PathBuf>,
    pub add_prefix: String,
}

#[derive(Debug, Clone, Default)]
pub struct EditResult {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    pub renamed: usize,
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
            warnings.push(format!("无法读取：{}", source.display()));
            continue;
        };
        if meta.file_type().is_symlink() {
            warnings.push(format!("已跳过符号链接：{}", source.display()));
            continue;
        }
        let base_name = if prefix.is_empty() {
            base_name
        } else {
            format!("{prefix}/{base_name}")
        };
        if meta.is_file() {
            if let Some(name) = normalize_entry_path(&base_name) {
                if seen.insert(name.clone()) {
                    plan.push((name, source.clone(), false, meta.len()));
                }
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
                    warnings.push(format!("扫描失败：{e}"));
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

pub fn save_zip_edits(
    archive: &OpenedArchive,
    edits: &ZipEdits,
    dest: &Path,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<EditResult> {
    if archive.format != ArchiveFormat::Zip {
        return Err(EngineError::message("只有 ZIP 压缩包支持编辑"));
    }
    if archive.encrypted {
        return Err(EngineError::message("加密 ZIP 暂不支持直接编辑，请先解密"));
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
    let files_total = additions.iter().filter(|(_, _, dir, _)| !dir).count();
    let mut tracker = Tracker::new(progress, total_added, files_total);
    let mut temp = tempfile::Builder::new()
        .prefix(".zipbox-editing-")
        .tempfile_in(&parent)
        .map_err(|e| EngineError::message(format!("无法创建临时文件：{e}")))?;
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut renamed = 0usize;
    let mut files = 0usize;

    {
        let source_file = File::open(&archive.physical_path)?;
        let mut source = zip::ZipArchive::new(source_file)
            .map_err(|e| EngineError::message(format!("无法读取 ZIP：{e}")))?;
        let mut writer = zip::ZipWriter::new(temp.as_file_mut());
        let rename_map: HashMap<&str, &str> = edits
            .renames
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        for index in 0..source.len() {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let raw = source
                .by_index_raw(index)
                .map_err(|e| EngineError::message(format!("读取条目失败：{e}")))?;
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
            if let Some(entry) = archive.entry_by_path(&path) {
                if !entry.is_dir && !entry.is_symlink {
                    files += 1;
                }
            }
            writer
                .raw_copy_file_rename(raw, new_name)
                .map_err(|e| EngineError::message(format!("复制条目失败：{e}")))?;
        }
        for (name, source_path, is_dir, _) in &additions {
            if cancel.load(Ordering::Relaxed) {
                return Err(EngineError::Cancelled);
            }
            let meta = std::fs::metadata(source_path).ok();
            #[cfg_attr(not(unix), allow(unused_mut))]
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
                writer
                    .add_directory(name, options)
                    .map_err(|e| EngineError::message(format!("添加目录失败：{e}")))?;
                continue;
            }
            writer
                .start_file(name, options)
                .map_err(|e| EngineError::message(format!("添加文件失败：{e}")))?;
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
        writer
            .finish()
            .map_err(|e| EngineError::message(format!("完成 ZIP 失败：{e}")))?;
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
        warnings,
        path: dest.to_path_buf(),
    })
}
