use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::engine::{EngineError, EngineResult, OpenedArchive, normalize_entry_path};
use crate::util::{copy_recursive, path_size};

pub(crate) struct ShelfItem {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub source: String,
    pub expanded: bool,
    children: Vec<ShelfItem>,
}

#[derive(Clone)]
pub(crate) struct ShelfRow {
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub source: String,
    pub expanded: bool,
    pub child_count: usize,
    pub depth: usize,
}

pub(crate) struct Shelf {
    root: PathBuf,
    items: Vec<ShelfItem>,
    next_id: u64,
}

impl ShelfItem {
    fn new(path: PathBuf, is_dir: bool, source: String) -> Self {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        Self {
            id: 0,
            name,
            path,
            is_dir,
            source,
            expanded: false,
            children: Vec::new(),
        }
    }

    fn scan(path: PathBuf, source: &str, cancel: &AtomicBool) -> EngineResult<Self> {
        check_cancel(cancel)?;
        let metadata = fs::symlink_metadata(&path)?;
        if !crate::util::copyable_entry(&metadata) {
            return Err(EngineError::message("文件盒不支持链接或特殊文件"));
        }
        let mut item = Self::new(path, metadata.is_dir(), source.to_string());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = metadata.permissions();
            let access = if item.is_dir { 0o700 } else { 0o600 };
            permissions.set_mode(permissions.mode() | access);
            fs::set_permissions(&item.path, permissions)?;
        }
        if item.is_dir {
            for entry in fs::read_dir(&item.path)? {
                item.children
                    .push(Self::scan(entry?.path(), source, cancel)?);
            }
            sort_items(&mut item.children);
        }
        Ok(item)
    }

    fn relocate(&mut self, path: PathBuf) {
        for child in &mut self.children {
            child.relocate(path.join(child.path.file_name().unwrap()));
        }
        self.name = path.file_name().unwrap().to_string_lossy().into_owned();
        self.path = path;
    }

    fn assign_ids(&mut self, next: &mut u64) {
        self.id = *next;
        *next += 1;
        for child in &mut self.children {
            child.assign_ids(next);
        }
    }
}

impl Shelf {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            items: Vec::new(),
            next_id: 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn roots(&self) -> &[ShelfItem] {
        &self.items
    }

    pub fn get(&self, id: u64) -> Option<&ShelfItem> {
        find_item(&self.items, id)
    }

    pub fn folder_path(&self, parent: Option<u64>) -> EngineResult<PathBuf> {
        match parent {
            None => Ok(self.root.clone()),
            Some(id) => self
                .get(id)
                .filter(|item| item.is_dir)
                .map(|item| item.path.clone())
                .ok_or_else(|| EngineError::message("目标文件夹已不存在")),
        }
    }

    pub fn visible_rows(&self) -> Vec<ShelfRow> {
        let mut rows = Vec::new();
        let mut stack: Vec<_> = self
            .items
            .iter()
            .rev()
            .map(|item| (item, None, 0))
            .collect();
        while let Some((item, parent, depth)) = stack.pop() {
            rows.push(ShelfRow {
                id: item.id,
                parent,
                name: item.name.clone(),
                path: item.path.clone(),
                is_dir: item.is_dir,
                source: item.source.clone(),
                expanded: item.expanded,
                child_count: item.children.len(),
                depth,
            });
            if item.expanded {
                stack.extend(
                    item.children
                        .iter()
                        .rev()
                        .map(|child| (child, Some(item.id), depth + 1)),
                );
            }
        }
        rows
    }

    pub fn set_expanded(&mut self, id: u64, expanded: bool) {
        if let Some(item) = find_item_mut(&mut self.items, id).filter(|item| item.is_dir) {
            item.expanded = expanded;
        }
    }

    pub fn attach(&mut self, parent: Option<u64>, mut items: Vec<ShelfItem>) {
        for item in &mut items {
            item.assign_ids(&mut self.next_id);
        }
        let siblings = match parent {
            Some(id) => {
                let folder = find_item_mut(&mut self.items, id).expect("import destination exists");
                folder.expanded = true;
                &mut folder.children
            }
            None => &mut self.items,
        };
        siblings.extend(items);
        sort_items(siblings);
    }

    pub fn create_folder(&mut self, parent: Option<u64>, name: &str) -> EngineResult<u64> {
        validate_name(name)?;
        let folder = self.folder_path(parent)?;
        fs::create_dir_all(&folder)?;
        let path = folder.join(name);
        ensure_available(&path)?;
        fs::create_dir(&path)?;
        let id = self.next_id;
        self.attach(parent, vec![ShelfItem::new(path, true, "手动创建".into())]);
        Ok(id)
    }

    pub fn rename(&mut self, id: u64, name: &str) -> EngineResult<()> {
        validate_name(name)?;
        let item = self
            .get(id)
            .ok_or_else(|| EngineError::message("项目已不存在"))?;
        if item.path.file_name() == Some(OsStr::new(name)) {
            return Ok(());
        }
        let path = item.path.with_file_name(name);
        ensure_available(&path)?;
        fs::rename(&item.path, &path)?;
        rename_item(&mut self.items, id, path);
        Ok(())
    }

    pub fn move_item(&mut self, id: u64, parent: Option<u64>) -> EngineResult<()> {
        let item = self
            .get(id)
            .ok_or_else(|| EngineError::message("项目已不存在"))?;
        let folder = self.folder_path(parent)?;
        if item.path.parent() == Some(folder.as_path()) {
            return Ok(());
        }
        if item.is_dir && folder.starts_with(&item.path) {
            return Err(EngineError::message("不能将文件夹移动到自身或子文件夹中"));
        }
        let target = available_path(&folder, item.path.file_name().unwrap(), item.is_dir)?;
        fs::rename(&item.path, &target)?;
        let mut item = take_item(&mut self.items, id).unwrap();
        item.relocate(target);
        let siblings = match parent {
            Some(id) => {
                let folder = find_item_mut(&mut self.items, id).unwrap();
                folder.expanded = true;
                &mut folder.children
            }
            None => &mut self.items,
        };
        siblings.push(item);
        sort_items(siblings);
        Ok(())
    }

    pub fn can_move(&self, id: u64, parent: Option<u64>) -> bool {
        self.get(id).is_some_and(|item| {
            self.folder_path(parent).is_ok_and(|folder| {
                item.path.parent() != Some(folder.as_path()) && !folder.starts_with(&item.path)
            })
        })
    }

    pub fn remove(&mut self, id: u64) -> EngineResult<tempfile::TempDir> {
        let item = self
            .get(id)
            .ok_or_else(|| EngineError::message("项目已不存在"))?;
        let trash = tempfile::tempdir_in(self.root.parent().unwrap())?;
        fs::rename(&item.path, trash.path().join("entry"))?;
        take_item(&mut self.items, id);
        Ok(trash)
    }

    pub fn clear(&mut self) -> EngineResult<tempfile::TempDir> {
        let trash = tempfile::tempdir_in(self.root.parent().unwrap())?;
        fs::rename(&self.root, trash.path().join("entries"))?;
        self.items.clear();
        Ok(trash)
    }
}

fn find_item(items: &[ShelfItem], id: u64) -> Option<&ShelfItem> {
    for item in items {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find_item(&item.children, id) {
            return Some(found);
        }
    }
    None
}

fn find_item_mut(items: &mut [ShelfItem], id: u64) -> Option<&mut ShelfItem> {
    for item in items {
        if item.id == id {
            return Some(item);
        }
        if let Some(found) = find_item_mut(&mut item.children, id) {
            return Some(found);
        }
    }
    None
}

fn take_item(items: &mut Vec<ShelfItem>, id: u64) -> Option<ShelfItem> {
    if let Some(index) = items.iter().position(|item| item.id == id) {
        return Some(items.remove(index));
    }
    items
        .iter_mut()
        .find_map(|item| take_item(&mut item.children, id))
}

fn rename_item(items: &mut [ShelfItem], id: u64, path: PathBuf) -> bool {
    if let Some(item) = items.iter_mut().find(|item| item.id == id) {
        item.relocate(path);
        sort_items(items);
        return true;
    }
    items
        .iter_mut()
        .any(|item| rename_item(&mut item.children, id, path.clone()))
}

fn sort_items(items: &mut [ShelfItem]) {
    items.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn validate_name(name: &str) -> EngineResult<()> {
    let reserved = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (reserved.len() == 4
            && (reserved.starts_with("COM") || reserved.starts_with("LPT"))
            && reserved.as_bytes()[3].is_ascii_digit())
    {
        return Err(EngineError::message("请输入有效的文件或文件夹名称"));
    }
    Ok(())
}

fn ensure_available(path: &Path) -> EngineResult<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(EngineError::message("同名项目已存在")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn available_path(parent: &Path, name: &OsStr, is_dir: bool) -> EngineResult<PathBuf> {
    let target = parent.join(name);
    if let Err(error) = fs::symlink_metadata(&target) {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Ok(target);
        }
        return Err(error.into());
    }
    let path = Path::new(name);
    let stem = if is_dir {
        name
    } else {
        path.file_stem().unwrap_or(name)
    };
    let extension = if is_dir { None } else { path.extension() };
    for index in 2..10_000 {
        let mut candidate = stem.to_os_string();
        candidate.push(format!(" ({index})"));
        if let Some(ext) = extension {
            candidate.push(".");
            candidate.push(ext);
        }
        let candidate = parent.join(candidate);
        if let Err(error) = fs::symlink_metadata(&candidate) {
            if error.kind() == std::io::ErrorKind::NotFound {
                return Ok(candidate);
            }
            return Err(error.into());
        }
    }
    Err(EngineError::message("无法生成唯一的项目名称"))
}

fn check_cancel(cancel: &AtomicBool) -> EngineResult<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(EngineError::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn archive_selection(archive: &OpenedArchive, paths: Vec<String>) -> Vec<String> {
    let requested: BTreeSet<_> = paths
        .into_iter()
        .filter_map(|path| normalize_entry_path(&path))
        .filter(|path| {
            Path::new(path)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        })
        .collect();
    let mut found = BTreeSet::new();
    for entry in &archive.entries {
        if requested.contains(entry.path.as_str()) {
            found.insert(entry.path.as_str());
        }
        for (index, _) in entry.path.match_indices('/') {
            let parent = &entry.path[..index];
            if requested.contains(parent) {
                found.insert(parent);
            }
        }
    }
    requested
        .iter()
        .filter(|path| {
            found.contains(path.as_str())
                && !path
                    .match_indices('/')
                    .any(|(index, _)| requested.contains(&path[..index]))
        })
        .cloned()
        .collect()
}

pub(crate) fn install_staged(
    paths: Vec<PathBuf>,
    target: &Path,
    source: &str,
    cancel: &AtomicBool,
) -> EngineResult<Vec<ShelfItem>> {
    fs::create_dir_all(target)?;
    let mut installed = Vec::<ShelfItem>::new();
    let result = (|| -> EngineResult<()> {
        for path in paths {
            check_cancel(cancel)?;
            let mut item = ShelfItem::scan(path, source, cancel)?;
            let destination = available_path(target, item.path.file_name().unwrap(), item.is_dir)?;
            fs::rename(&item.path, &destination)?;
            item.relocate(destination);
            installed.push(item);
        }
        check_cancel(cancel)
    })();
    if let Err(error) = result {
        for item in &installed {
            if item.is_dir {
                let _ = fs::remove_dir_all(&item.path);
            } else {
                let _ = fs::remove_file(&item.path);
            }
        }
        return Err(error);
    }
    Ok(installed)
}

pub(crate) fn copy_external(
    paths: &[PathBuf],
    staging: &Path,
    report: &mut dyn FnMut(crate::engine::ProgressUpdate),
    cancel: &AtomicBool,
) -> EngineResult<Vec<PathBuf>> {
    let staging_path = fs::canonicalize(staging)?;
    for path in paths {
        if staging_path.starts_with(fs::canonicalize(path)?) {
            return Err(EngineError::message("不能导入包含文件盒缓存的目录"));
        }
    }
    let total = paths
        .iter()
        .map(|path| path_size(path))
        .fold(0u64, u64::saturating_add);
    let mut done = 0u64;
    let mut copied = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        check_cancel(cancel)?;
        let name = path
            .file_name()
            .ok_or_else(|| EngineError::message("请选择具体的文件或文件夹"))?;
        let target = staging.join(index.to_string()).join(name);
        let label = name.to_string_lossy().into_owned();
        if !crate::util::copyable_entry(&fs::symlink_metadata(path)?) {
            continue;
        }
        report(crate::engine::ProgressUpdate {
            done,
            total,
            current: label.clone(),
            ..Default::default()
        });
        copy_recursive(
            path,
            &target,
            &mut |bytes| {
                done = done.saturating_add(bytes);
                report(crate::engine::ProgressUpdate {
                    done,
                    total,
                    current: label.clone(),
                    ..Default::default()
                });
            },
            cancel,
        )
        .map_err(|error| {
            if cancel.load(Ordering::Relaxed) {
                EngineError::Cancelled
            } else {
                error.into()
            }
        })?;
        copied.push(target);
    }
    if copied.is_empty() {
        return Err(EngineError::message("没有可加入文件盒的项目"));
    }
    Ok(copied)
}

#[cfg(test)]
mod tests;
