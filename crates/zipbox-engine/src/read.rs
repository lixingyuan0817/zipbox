use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use chrono::{Local, NaiveDate, TimeZone};
use iso9660_simple::{ISO9660, ISODirectoryEntry, Read as IsoRead};
use tempfile::TempDir;

use super::types::{
    ArchiveEntry, ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback,
    ProgressUpdate, first_volume_path, normalize_entry_path, split_volume_name,
};

pub struct PreparedSource {
    pub physical_path: PathBuf,
    pub display_path: PathBuf,
    pub is_split: bool,
    pub temp: Option<Arc<TempDir>>,
}

pub fn prepare_source(path: &Path) -> EngineResult<PreparedSource> {
    if let Some(first) = first_volume_path(path) {
        let name = first.file_name().unwrap().to_str().unwrap();
        let (base_name, _) = split_volume_name(name).unwrap();
        let parent = first
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut parts = Vec::new();
        for entry in std::fs::read_dir(parent)? {
            let entry = entry?;
            let file_name = entry.file_name();
            let Some((candidate, index)) = file_name.to_str().and_then(split_volume_name) else {
                continue;
            };
            let same_archive = candidate == base_name
                || (cfg!(windows) && candidate.eq_ignore_ascii_case(base_name));
            if same_archive && entry.file_type()?.is_file() {
                parts.push((index, entry.path()));
            }
        }
        parts.sort_unstable_by_key(|(index, _)| *index);
        if parts.is_empty() {
            return Err(EngineError::message(zipbox_i18n::tf(
                "找不到首卷文件：{}",
                &[&(name).to_string()[..]],
            )));
        }
        for (offset, (index, _)) in parts.iter().enumerate() {
            if *index != offset + 1 {
                return Err(EngineError::message(zipbox_i18n::tf(
                    "缺少分卷文件：{}.{}",
                    &[
                        &(base_name).to_string()[..],
                        &format!("{:03}", (offset + 1))[..],
                    ],
                )));
            }
        }
        let temp = Arc::new(
            tempfile::Builder::new()
                .prefix("zipbox-volumes-")
                .tempdir()?,
        );
        let target = temp.path().join(base_name);
        let mut out = std::fs::File::create(&target)?;
        for (_, part) in &parts {
            let mut input = std::fs::File::open(part)?;
            std::io::copy(&mut input, &mut out)?;
        }
        out.sync_all()?;
        return Ok(PreparedSource {
            physical_path: target,
            display_path: parts[0].1.clone(),
            is_split: true,
            temp: Some(temp),
        });
    }
    Ok(PreparedSource {
        physical_path: path.to_path_buf(),
        display_path: path.to_path_buf(),
        is_split: false,
        temp: None,
    })
}

pub fn open_archive(
    path: &Path,
    password: Option<&str>,
    progress: ProgressCallback<'_>,
) -> EngineResult<OpenedArchive> {
    let prepared = prepare_source(path)?;
    let format = ArchiveFormat::from_path(path)
        .or_else(|| ArchiveFormat::detect_file(&prepared.physical_path))
        .ok_or(EngineError::UnsupportedFormat)?;
    let physical_size = std::fs::metadata(&prepared.physical_path)
        .map(|m| m.len())
        .unwrap_or(0);
    let display_name = prepared
        .display_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| prepared.display_path.display().to_string());

    let listed = match format {
        ArchiveFormat::Zip => list_zip(&prepared.physical_path)?,
        ArchiveFormat::SevenZ => list_7z(&prepared.physical_path, password)?,
        ArchiveFormat::Rar => list_rar(&prepared.physical_path, password)?,
        ArchiveFormat::Iso => list_iso(&prepared.physical_path)?,
        ArchiveFormat::Cab => list_cab(&prepared.physical_path)?,
        ArchiveFormat::Xar => list_xar(&prepared.physical_path)?,
        f if f.is_tar() => list_tar(&prepared.physical_path, f, progress)?,
        f if f.is_single_stream() => list_single(&prepared.physical_path, f, &display_name)?,
        _ => return Err(EngineError::UnsupportedFormat),
    };

    let total_size = listed
        .entries
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.size)
        .sum();
    let comment = if format == ArchiveFormat::Zip {
        read_zip_comment(&prepared.physical_path)
    } else {
        None
    };
    let mut entry_index = std::collections::HashMap::with_capacity(listed.entries.len());
    for (index, entry) in listed.entries.iter().enumerate() {
        entry_index.entry(entry.path.clone()).or_insert(index);
    }
    Ok(OpenedArchive {
        format,
        physical_path: prepared.physical_path,
        display_path: prepared.display_path,
        display_name,
        entries: listed.entries,
        entry_index,
        encrypted: listed.encrypted,
        encrypted_headers: listed.encrypted_headers,
        is_split: prepared.is_split,
        physical_size,
        total_size,
        comment,
        warnings: listed.warnings,
        temp: prepared.temp,
    })
}

fn read_zip_comment(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let archive = zip::ZipArchive::new(file).ok()?;
    let comment = archive.comment();
    if comment.is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(comment).into_owned())
    }
}

struct ListedArchive {
    entries: Vec<ArchiveEntry>,
    encrypted: bool,
    encrypted_headers: bool,
    warnings: Vec<String>,
}

fn zip_time_to_unix(dt: zip::DateTime) -> Option<i64> {
    let date = NaiveDate::from_ymd_opt(dt.year() as i32, dt.month() as u32, dt.day() as u32)?;
    let naive = date.and_hms_opt(dt.hour() as u32, dt.minute() as u32, dt.second() as u32)?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| dt.timestamp())
}

fn is_cjk_char(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

pub fn decode_zip_name(raw: &[u8], fallback: Option<&str>) -> String {
    if let Ok(s) = std::str::from_utf8(raw)
        && !s.is_empty()
    {
        return s.to_string();
    }
    let (decoded, _, had_errors) = encoding_rs::GB18030.decode(raw);
    if !had_errors && decoded.chars().any(is_cjk_char) {
        return decoded.into_owned();
    }
    if let Some(fallback) = fallback
        && !fallback.is_empty()
    {
        return fallback.to_string();
    }
    String::from_utf8_lossy(raw).into_owned()
}

fn list_zip(path: &Path) -> EngineResult<ListedArchive> {
    let file = File::open(path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 ZIP：{}", &[&(e).to_string()[..]]))
    })?;
    let mut entries = Vec::with_capacity(archive.len());
    let mut encrypted = false;
    let mut warnings = Vec::new();
    for index in 0..archive.len() {
        let file = match archive.by_index_raw(index) {
            Ok(f) => f,
            Err(e) => {
                warnings.push(zipbox_i18n::tf(
                    "条目 #{} 读取失败：{}",
                    &[&(index).to_string()[..], &(e).to_string()[..]],
                ));
                continue;
            }
        };
        let raw_name = file.name_raw().to_vec();
        let fallback = file.name().ok().map(|n| n.into_owned());
        let decoded = decode_zip_name(&raw_name, fallback.as_deref());
        let Some(entry_path) = normalize_entry_path(&decoded) else {
            warnings.push(zipbox_i18n::tf(
                "已跳过不安全的路径：{}",
                &[&(decoded).to_string()[..]],
            ));
            continue;
        };
        let is_dir = file.is_dir();
        let size = file.size();
        let compressed_size = file.compressed_size();
        let is_encrypted = file.encrypted();
        encrypted |= is_encrypted;
        entries.push(ArchiveEntry {
            index,
            path: entry_path,
            is_dir,
            size,
            compressed_size: Some(compressed_size),
            modified: file.last_modified().and_then(zip_time_to_unix),
            crc: Some(file.crc32()),
            encrypted: is_encrypted,
            is_symlink: file.is_symlink(),
            mode: file.unix_mode(),
        });
    }
    Ok(ListedArchive {
        entries,
        encrypted,
        encrypted_headers: false,
        warnings,
    })
}

fn nt_time_to_unix(nt: u64) -> Option<i64> {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    if nt < EPOCH_DIFF {
        None
    } else {
        Some(((nt - EPOCH_DIFF) / 10_000_000) as i64)
    }
}

fn list_7z(path: &Path, password: Option<&str>) -> EngineResult<ListedArchive> {
    let file = File::open(path)?;
    let pw = sevenz_rust2::Password::from(password.unwrap_or(""));
    let reader = sevenz_rust2::ArchiveReader::new(file, pw).map_err(|e| match e {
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
    let archive = reader.archive();
    let mut entries = Vec::with_capacity(archive.files.len());
    let mut warnings = Vec::new();
    let mut encrypted = false;
    for (index, file) in archive.files.iter().enumerate() {
        if file.is_anti_item {
            continue;
        }
        let Some(entry_path) = normalize_entry_path(&file.name) else {
            warnings.push(zipbox_i18n::tf(
                "已跳过不安全的路径：{}",
                &[&(file.name).to_string()[..]],
            ));
            continue;
        };
        let is_encrypted = archive.is_file_encrypted(index);
        encrypted |= is_encrypted;
        entries.push(ArchiveEntry {
            index,
            path: entry_path,
            is_dir: file.is_directory,
            size: file.size,
            compressed_size: if file.has_stream {
                Some(file.compressed_size)
            } else {
                None
            },
            modified: if file.has_last_modified_date {
                nt_time_to_unix(u64::from(file.last_modified_date))
            } else {
                None
            },
            crc: file.has_crc.then_some(file.crc as u32),
            encrypted: is_encrypted,
            is_symlink: false,
            mode: None,
        });
    }
    Ok(ListedArchive {
        entries,
        encrypted,
        encrypted_headers: false,
        warnings,
    })
}

fn list_tar(
    path: &Path,
    format: ArchiveFormat,
    progress: ProgressCallback<'_>,
) -> EngineResult<ListedArchive> {
    let reader = open_tar_stream(path, format)?;
    let mut archive = tar::Archive::new(reader);
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let entries_iter = archive.entries().map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 TAR：{}", &[&(e).to_string()[..]]))
    })?;
    for (idx, entry) in entries_iter.enumerate() {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warnings.push(zipbox_i18n::tf(
                    "TAR 条目读取失败：{}",
                    &[&(e).to_string()[..]],
                ));
                continue;
            }
        };
        let header = entry.header();
        let kind = header.entry_type();
        let raw_path = entry.path_bytes();
        let name = String::from_utf8_lossy(&raw_path);
        let Some(entry_path) = normalize_entry_path(&name) else {
            warnings.push(zipbox_i18n::tf(
                "已跳过不安全的路径：{}",
                &[&(name).to_string()[..]],
            ));
            continue;
        };
        let is_dir = kind.is_dir();
        let is_symlink = kind.is_symlink() || kind.is_hard_link();
        let size = entry.size();
        let mtime = header.mtime().ok().map(|v| v as i64);
        let mode = header.mode().ok();
        progress(ProgressUpdate {
            done: 0,
            total: 0,
            current: entry_path.clone(),
            files_done: idx,
            files_total: 0,
        });
        entries.push(ArchiveEntry {
            index: idx,
            path: entry_path,
            is_dir,
            size,
            compressed_size: None,
            modified: mtime,
            crc: None,
            encrypted: false,
            is_symlink,
            mode,
        });
    }
    Ok(ListedArchive {
        entries,
        encrypted: false,
        encrypted_headers: false,
        warnings,
    })
}

pub(crate) fn open_tar_stream(path: &Path, format: ArchiveFormat) -> EngineResult<Box<dyn Read>> {
    let file = BufReader::new(File::open(path)?);
    Ok(match format {
        ArchiveFormat::Tar => Box::new(file),
        ArchiveFormat::TarGz => Box::new(flate2::read::GzDecoder::new(file)),
        ArchiveFormat::TarBz2 => Box::new(bzip2::read::BzDecoder::new(file)),
        ArchiveFormat::TarXz => Box::new(xz2::read::XzDecoder::new(file)),
        ArchiveFormat::TarZst => Box::new(zstd::stream::read::Decoder::new(file).map_err(|e| {
            EngineError::message(zipbox_i18n::tf(
                "ZSTD 初始化失败：{}",
                &[&(e).to_string()[..]],
            ))
        })?),
        _ => return Err(EngineError::UnsupportedFormat),
    })
}

fn single_stream_name(display_name: &str, format: ArchiveFormat) -> String {
    let lower = display_name.to_ascii_lowercase();
    let suffix = match format {
        ArchiveFormat::Gzip => ".gz",
        ArchiveFormat::Bzip2 => ".bz2",
        ArchiveFormat::Xz => ".xz",
        ArchiveFormat::Zstd => ".zst",
        _ => "",
    };
    if !suffix.is_empty() && lower.ends_with(suffix) {
        display_name[..display_name.len() - suffix.len()].to_string()
    } else {
        display_name.to_string()
    }
}

fn gzip_uncompressed_size(path: &Path) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < 18 {
        return None;
    }
    file.seek(SeekFrom::End(-4)).ok()?;
    let mut buf = [0u8; 4];
    file.read_exact(&mut buf).ok()?;
    Some(u32::from_le_bytes(buf) as u64)
}

fn list_single(
    path: &Path,
    format: ArchiveFormat,
    display_name: &str,
) -> EngineResult<ListedArchive> {
    let meta = std::fs::metadata(path)?;
    let name = single_stream_name(display_name, format);
    let size = if format == ArchiveFormat::Gzip {
        gzip_uncompressed_size(path).unwrap_or(0)
    } else {
        0
    };
    Ok(ListedArchive {
        entries: vec![ArchiveEntry {
            index: 0,
            path: normalize_entry_path(&name)
                .unwrap_or_else(|| zipbox_i18n::tr("解压内容").to_string()),
            is_dir: false,
            size,
            compressed_size: Some(meta.len()),
            modified: meta
                .modified()
                .ok()
                .and_then(super::types::system_time_to_unix),
            crc: None,
            encrypted: false,
            is_symlink: false,
            mode: None,
        }],
        encrypted: false,
        encrypted_headers: false,
        warnings: Vec::new(),
    })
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

fn map_rar_error(error: unrar::error::UnrarError) -> EngineError {
    use unrar::error::Code;
    match error.code {
        Code::MissingPassword => EngineError::PasswordRequired,
        Code::BadPassword => EngineError::WrongPassword,
        _ => EngineError::message(format!("RAR：{error}")),
    }
}

fn list_rar(path: &Path, password: Option<&str>) -> EngineResult<ListedArchive> {
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut encrypted = false;
    let mut listing = if let Some(password) = password {
        unrar::Archive::with_password(path, password)
    } else {
        unrar::Archive::new(path)
    }
    .open_for_listing()
    .map_err(map_rar_error)?;
    for (idx, header) in listing.by_ref().enumerate() {
        let header = match header {
            Ok(h) => h,
            Err(e) => return Err(map_rar_error(e)),
        };
        if header.is_split_before() {
            continue;
        }
        let raw_name = header.filename.to_string_lossy().to_string();
        let Some(entry_path) = normalize_entry_path(&raw_name) else {
            warnings.push(zipbox_i18n::tf(
                "已跳过不安全的路径：{}",
                &[&(raw_name).to_string()[..]],
            ));
            continue;
        };
        let is_encrypted = header.is_encrypted();
        encrypted |= is_encrypted;
        entries.push(ArchiveEntry {
            index: idx,
            path: entry_path,
            is_dir: header.is_directory(),
            size: header.unpacked_size,
            compressed_size: None,
            modified: dos_time_to_unix(header.file_time),
            crc: Some(header.file_crc),
            encrypted: is_encrypted,
            is_symlink: false,
            mode: Some(header.file_attr),
        });
    }
    Ok(ListedArchive {
        entries,
        encrypted,
        encrypted_headers: false,
        warnings,
    })
}

struct IsoFileDevice(File);

impl IsoRead for IsoFileDevice {
    fn read(&mut self, position: usize, buffer: &mut [u8]) -> Option<()> {
        use std::io::{Read as _, Seek as _, SeekFrom};
        self.0.seek(SeekFrom::Start(position as u64)).ok()?;
        self.0.read_exact(buffer).ok()?;
        Some(())
    }
}

pub(crate) fn open_iso(path: &Path) -> EngineResult<ISO9660> {
    let file = File::open(path)?;
    ISO9660::from_device(IsoFileDevice(file))
        .ok_or_else(|| EngineError::message(zipbox_i18n::tr("无法读取 ISO9660 镜像")))
}

#[derive(Clone)]
pub(crate) struct IsoNode {
    pub path: String,
    pub entry: ISODirectoryEntry,
}

fn iso_entry_name(raw: &str) -> Option<String> {
    let base = match raw.rsplit_once(';') {
        Some((base, version)) if version.chars().all(|c| c.is_ascii_digit()) => base,
        _ => raw,
    };
    let base = base.trim_end_matches('.');
    if base.is_empty() || base == "." || base == ".." {
        None
    } else {
        Some(base.to_string())
    }
}

fn iso_time(dt: &iso9660_simple::ISODateTime) -> Option<i64> {
    let year = 1900 + dt.year as i32;
    if !(1970..=9999).contains(&year) {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(year, dt.month as u32, dt.day as u32)?;
    let naive = date.and_hms_opt(dt.hour as u32, dt.minute as u32, dt.second as u32)?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|d| d.timestamp())
}

fn iso_collect_dir(
    iso: &mut ISO9660,
    lba: u32,
    size: u32,
    prefix: &str,
    out: &mut Vec<IsoNode>,
    visited: &mut HashSet<u32>,
    depth: usize,
) {
    if depth > 96 || !visited.insert(lba) {
        return;
    }
    let children: Vec<ISODirectoryEntry> = {
        let iter = iso.read_directory_sized(lba as usize, size as usize);
        (&iter).collect()
    };
    for child in children {
        let Some(name) = iso_entry_name(&child.name) else {
            continue;
        };
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let Some(path) = normalize_entry_path(&path) else {
            continue;
        };
        if child.is_folder() {
            let child_lba = child.lsb_position();
            let child_size = child.file_size();
            out.push(IsoNode {
                path: path.clone(),
                entry: child,
            });
            iso_collect_dir(iso, child_lba, child_size, &path, out, visited, depth + 1);
        } else {
            out.push(IsoNode { path, entry: child });
        }
    }
}

pub(crate) fn iso_nodes(path: &Path) -> EngineResult<(ISO9660, Vec<IsoNode>)> {
    let mut iso = open_iso(path)?;
    let (root_lba, root_size) = {
        let root = iso.root();
        (root.lba.get(), root.data_length.get())
    };
    let mut nodes = Vec::new();
    let mut visited = HashSet::new();
    iso_collect_dir(
        &mut iso,
        root_lba,
        root_size,
        "",
        &mut nodes,
        &mut visited,
        0,
    );
    Ok((iso, nodes))
}

fn list_iso(path: &Path) -> EngineResult<ListedArchive> {
    let (_iso, nodes) = iso_nodes(path)?;
    let mut entries = Vec::with_capacity(nodes.len());
    let mut warnings = Vec::new();
    for (index, node) in nodes.into_iter().enumerate() {
        let is_dir = node.entry.is_folder();
        entries.push(ArchiveEntry {
            index,
            path: node.path,
            is_dir,
            size: if is_dir {
                0
            } else {
                node.entry.file_size() as u64
            },
            compressed_size: None,
            modified: iso_time(&node.entry.record.datetime),
            crc: None,
            encrypted: false,
            is_symlink: false,
            mode: None,
        });
    }
    if entries.is_empty() {
        warnings.push(zipbox_i18n::tr("ISO 镜像为空或没有可读取的 ISO9660 文件系统").to_string());
    }
    Ok(ListedArchive {
        entries,
        encrypted: false,
        encrypted_headers: false,
        warnings,
    })
}

fn list_cab(path: &Path) -> EngineResult<ListedArchive> {
    let file = File::open(path)?;
    let cabinet = cab::Cabinet::new(file).map_err(|e| {
        EngineError::message(zipbox_i18n::tf("无法读取 CAB：{}", &[&(e).to_string()[..]]))
    })?;
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for folder in cabinet.folder_entries() {
        for file in folder.file_entries() {
            let raw_name = file.name();
            let Some(entry_path) = normalize_entry_path(raw_name) else {
                warnings.push(zipbox_i18n::tf(
                    "已跳过不安全的路径：{}",
                    &[&(raw_name).to_string()[..]],
                ));
                continue;
            };
            entries.push(ArchiveEntry {
                index: entries.len(),
                path: entry_path,
                is_dir: false,
                size: file.uncompressed_size() as u64,
                compressed_size: None,
                modified: None,
                crc: None,
                encrypted: false,
                is_symlink: false,
                mode: None,
            });
        }
    }
    Ok(ListedArchive {
        entries,
        encrypted: false,
        encrypted_headers: false,
        warnings,
    })
}

fn decode_xar_component(name: &str) -> String {
    if name.len() >= 8
        && name.len().is_multiple_of(4)
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(name)
        && let Ok(text) = String::from_utf8(bytes)
        && !text.is_ascii()
    {
        return text;
    }
    name.to_string()
}

pub(crate) fn decode_xar_path(path: &str) -> String {
    path.split('/')
        .map(decode_xar_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn xar_time(value: &Option<String>) -> Option<i64> {
    let value = value.as_ref()?;
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.timestamp())
}

fn list_xar(path: &Path) -> EngineResult<ListedArchive> {
    let file = File::open(path)?;
    let reader = apple_xar::reader::XarReader::new(file).map_err(|e| {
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
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for (raw_path, file) in &files {
        let decoded = decode_xar_path(raw_path);
        let Some(entry_path) = normalize_entry_path(&decoded) else {
            warnings.push(zipbox_i18n::tf(
                "已跳过不安全的路径：{}",
                &[&(decoded).to_string()[..]],
            ));
            continue;
        };
        let is_dir = matches!(
            file.file_type,
            apple_xar::table_of_contents::FileType::Directory
        );
        let is_symlink = matches!(
            file.file_type,
            apple_xar::table_of_contents::FileType::Link
                | apple_xar::table_of_contents::FileType::HardLink
        );
        let size = file
            .data
            .as_ref()
            .map(|data| data.size)
            .or(file.size)
            .unwrap_or(0);
        let mode = file
            .mode
            .as_deref()
            .and_then(|value| u32::from_str_radix(value, 8).ok());
        entries.push(ArchiveEntry {
            index: entries.len(),
            path: entry_path,
            is_dir,
            size,
            compressed_size: file.data.as_ref().map(|data| data.length),
            modified: xar_time(&file.mtime),
            crc: None,
            encrypted: false,
            is_symlink,
            mode,
        });
    }
    Ok(ListedArchive {
        entries,
        encrypted: false,
        encrypted_headers: false,
        warnings,
    })
}
