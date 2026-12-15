use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

use super::read::open_tar_stream;
use super::types::{
    ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback, ProgressUpdate,
};

const MAX_CONTENT_SEARCH_BYTES: u64 = 8 * 1024 * 1024;

fn read_limited(reader: &mut dyn Read, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(limit.min(64 * 1024));
    let mut buffer = [0u8; 64 * 1024];
    while bytes.len() < limit {
        let remaining = limit - bytes.len();
        let chunk = remaining.min(buffer.len());
        let read = reader.read(&mut buffer[..chunk])?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    Ok(bytes)
}

fn scan_bytes(bytes: &[u8], query: &str) -> bool {
    let sample = &bytes[..bytes.len().min(8192)];
    if sample.contains(&0) {
        return false;
    }
    String::from_utf8_lossy(bytes)
        .to_lowercase()
        .contains(query)
}

fn searchable_size(archive: &OpenedArchive) -> usize {
    archive.entries.iter().filter(|entry| !entry.is_dir).count()
}

fn report(progress: ProgressCallback<'_>, done: usize, total: usize, current: &str) {
    progress(ProgressUpdate {
        done: done as u64,
        total: total as u64,
        current: current.to_string(),
        files_done: done,
        files_total: total,
    });
}

pub fn search_content(
    archive: &OpenedArchive,
    query: &str,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<Vec<String>> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    match archive.format {
        ArchiveFormat::Zip => search_zip(archive, &query, password, progress, cancel),
        ArchiveFormat::SevenZ => search_7z(archive, &query, password, progress, cancel),
        format if format.is_tar() => search_tar(archive, &query, format, progress, cancel),
        ArchiveFormat::Rar => Err(EngineError::message(zipbox_i18n::tr(
            "RAR 暂不支持内容搜索",
        ))),
        _ => Err(EngineError::message(zipbox_i18n::tr(
            "当前格式暂不支持内容搜索",
        ))),
    }
}

fn map_zip_search_error(error: zip::result::ZipError, had_password: bool) -> EngineError {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("password") || text.contains("crc") || text.contains("decrypt") {
        if had_password {
            EngineError::WrongPassword
        } else {
            EngineError::PasswordRequired
        }
    } else {
        EngineError::message(zipbox_i18n::tf(
            "读取 ZIP 条目失败：{}",
            &[&(error).to_string()[..]],
        ))
    }
}

fn search_zip(
    archive: &OpenedArchive,
    query: &str,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<Vec<String>> {
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let file = File::open(&archive.physical_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
    })?;
    let total = searchable_size(archive);
    let mut done = 0usize;
    let mut matches = Vec::new();
    let limit = MAX_CONTENT_SEARCH_BYTES as usize;
    for entry in &archive.entries {
        if entry.is_dir {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        report(progress, done, total, &entry.path);
        done += 1;
        if entry.size == 0 || entry.size > MAX_CONTENT_SEARCH_BYTES {
            continue;
        }
        let mut file = if entry.encrypted {
            zip.by_index_decrypt(entry.index, password.unwrap_or("").as_bytes())
                .map_err(|e| map_zip_search_error(e, password.is_some()))?
        } else {
            zip.by_index(entry.index).map_err(|e| {
                EngineError::message(zipbox_i18n::tf(
                    "读取 ZIP 条目失败：{}",
                    &[&(e).to_string()[..]],
                ))
            })?
        };
        let bytes = match read_limited(&mut file, limit) {
            Ok(bytes) => bytes,
            Err(_) if entry.encrypted => return Err(EngineError::WrongPassword),
            Err(error) => return Err(error.into()),
        };
        if scan_bytes(&bytes, query) {
            matches.push(entry.path.clone());
        }
    }
    report(progress, done, total, "");
    Ok(matches)
}

fn search_7z(
    archive: &OpenedArchive,
    query: &str,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<Vec<String>> {
    if archive.encrypted && password.is_none() {
        return Err(EngineError::PasswordRequired);
    }
    let file = File::open(&archive.physical_path)?;
    let mut reader = sevenz_rust2::ArchiveReader::new(
        file,
        sevenz_rust2::Password::from(password.unwrap_or("")),
    )
    .map_err(|error| match error {
        sevenz_rust2::Error::PasswordRequired => EngineError::PasswordRequired,
        sevenz_rust2::Error::MaybeBadPassword(_) if password.is_some() => {
            EngineError::WrongPassword
        }
        sevenz_rust2::Error::MaybeBadPassword(_) => EngineError::PasswordRequired,
        other => EngineError::message(zipbox_i18n::tf(
            "无法读取 7Z：{}",
            &[&(other).to_string()[..]],
        )),
    })?;
    let total = searchable_size(archive);
    let mut done = 0usize;
    let mut matches = Vec::new();
    reader
        .for_each_entries(|entry, input| {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            if entry.is_directory {
                return Ok(true);
            }
            if let Some(path) = super::types::normalize_entry_path(&entry.name) {
                report(progress, done, total, &path);
                done += 1;
                if entry.size <= MAX_CONTENT_SEARCH_BYTES {
                    match read_limited(input, MAX_CONTENT_SEARCH_BYTES as usize) {
                        Ok(bytes) if scan_bytes(&bytes, query) => matches.push(path),
                        Ok(_) => {}
                        Err(_) => {}
                    }
                }
            }
            Ok(true)
        })
        .map_err(|error| match error {
            sevenz_rust2::Error::PasswordRequired => EngineError::PasswordRequired,
            sevenz_rust2::Error::MaybeBadPassword(_) if password.is_some() => {
                EngineError::WrongPassword
            }
            sevenz_rust2::Error::MaybeBadPassword(_) => EngineError::PasswordRequired,
            other => EngineError::message(zipbox_i18n::tf(
                "读取 7Z 失败：{}",
                &[&(other).to_string()[..]],
            )),
        })?;
    if cancel.load(Ordering::Relaxed) {
        return Err(EngineError::Cancelled);
    }
    report(progress, done, total, "");
    Ok(matches)
}

fn search_tar(
    archive: &OpenedArchive,
    query: &str,
    format: ArchiveFormat,
    progress: ProgressCallback<'_>,
    cancel: &AtomicBool,
) -> EngineResult<Vec<String>> {
    let stream = open_tar_stream(&archive.physical_path, format)?;
    let mut tar = tar::Archive::new(stream);
    let total = searchable_size(archive);
    let mut done = 0usize;
    let mut matches = Vec::new();
    for entry in tar.entries()? {
        if cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .ok()
            .and_then(|path| super::types::normalize_entry_path(&path.to_string_lossy()))
            .unwrap_or_default();
        report(progress, done, total, &path);
        done += 1;
        let size = entry.header().size().unwrap_or(0);
        if size == 0 || size > MAX_CONTENT_SEARCH_BYTES {
            continue;
        }
        let bytes = read_limited(&mut entry, MAX_CONTENT_SEARCH_BYTES as usize)?;
        if scan_bytes(&bytes, query) {
            matches.push(path);
        }
    }
    report(progress, done, total, "");
    Ok(matches)
}
