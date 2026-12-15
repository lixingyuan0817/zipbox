use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::base::ScrollbarHandle as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, h_flex,
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zipbox_engine::{
    self as engine, ArchiveFormat, EngineError, EngineResult, OpenedArchive, OverwriteMode,
    PreviewPayload, ProgressUpdate, ZipEdits,
};

use crate::platform::{
    self, AssociationState, ShellExtraction, ShellMenuAction, ShellMenuLocation, ShellMenuState,
};
use crate::settings::{AppearanceMode, ExtractOverwrite, LanguageMode, Settings};
pub(crate) use crate::settings::{ArchiveViewMode, SortKey};
use crate::theme::{self, Palette};
use crate::util::*;

actions!(
    zipbox,
    [
        ExtractAction,
        FocusSearch,
        SettingsAction,
        CloseTab,
        SelectAllFiles,
        QuickLookAction,
        SaveQuickLook,
        EscapeAction,
        QuitZipBox,
        MoveSelectionUp,
        MoveSelectionDown,
        MoveSelectionHome,
        MoveSelectionEnd,
        ExtendSelectionUp,
        ExtendSelectionDown,
        OpenSelection,
        GoParent,
        DeleteSelection,
        RenameSelection,
        UndoEdit,
        NewFolderShortcut,
        OpenArchiveShortcut
    ]
);

const THUMBNAIL_MAX_BYTES: u64 = 64 * 1024 * 1024;
const THUMBNAIL_BATCH: usize = 80;
const MAX_UNDO_HISTORY: usize = 10;
const MAX_CONCURRENT_JOBS: usize = 2;
const MAX_FINISHED_JOBS: usize = 8;

fn is_dark_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

pub(crate) struct ArchiveWindowState {
    pub(crate) source_path: PathBuf,
    pub(crate) source_name: String,
    pub(crate) open_error: Option<EngineError>,
    pending_extraction: Option<ShellExtraction>,
    pub(crate) view_mode: ArchiveViewMode,
    pub(crate) hover_preview: bool,
}

impl ArchiveWindowState {
    fn new(path: &Path, settings: &Settings) -> Self {
        Self {
            source_path: path.to_path_buf(),
            source_name: Self::display_name(path),
            open_error: None,
            pending_extraction: None,
            view_mode: settings.archive_view_mode,
            hover_preview: settings.archive_hover_preview,
        }
    }

    fn display_name(path: &Path) -> String {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| zipbox_i18n::tr("压缩包").to_string())
    }

    fn set_source(&mut self, path: &Path, window: &mut Window) {
        if self.source_path != path {
            self.pending_extraction = None;
        }
        self.source_path = path.to_path_buf();
        self.source_name = Self::display_name(path);
        self.open_error = None;
        window.set_window_title(&self.source_name);
    }
}

#[derive(Clone)]
pub(crate) struct RowData {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub entry_index: Option<usize>,
    pub size: u64,
    pub compressed: Option<u64>,
    pub modified: Option<i64>,
    pub encrypted: bool,
    pub is_archive: bool,
    pub parent_hint: Option<String>,
}

#[derive(Clone)]
pub(crate) struct ArchiveLevel {
    pub archive: Arc<OpenedArchive>,
    pub password: Option<String>,
}

pub(crate) struct ArchiveMarquee {
    pub origin: Point<Pixels>,
    pub current: Point<Pixels>,
    pub pointer: Point<Pixels>,
    pub initial_selection: Arc<BTreeSet<String>>,
    pub initial_anchor: Option<String>,
    pub initial_preview: Option<String>,
    pub modifiers: Modifiers,
    pub press_index: Option<usize>,
    pub dragging: bool,
}

pub(crate) struct TabState {
    pub id: u64,
    pub stack: Vec<ArchiveLevel>,
    pub current_dir: String,
    pub back_stack: Vec<String>,
    pub forward_stack: Vec<String>,
    pub selection: Arc<BTreeSet<String>>,
    pub last_clicked: Option<String>,
    pub marquee: Option<ArchiveMarquee>,
    pub visible: Arc<Vec<RowData>>,
    pub sort_key: SortKey,
    pub sort_asc: bool,
    pub scroll: UniformListScrollHandle,
    pub search: String,
    pub search_content: bool,
    pub content_matches: Arc<BTreeSet<String>>,
    pub content_loading: bool,
    pub content_error: Option<String>,
    pub files_only: bool,
    pub encrypted_only: bool,
    pub preview_path: Option<String>,
    pub undo_history: Vec<PathBuf>,
}

impl TabState {
    pub fn new(
        id: u64,
        archive: OpenedArchive,
        password: Option<String>,
        settings: &Settings,
    ) -> Self {
        let current_dir = initial_dir(&archive);
        let mut tab = Self {
            id,
            stack: vec![ArchiveLevel {
                archive: Arc::new(archive),
                password,
            }],
            current_dir,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            selection: Arc::new(BTreeSet::new()),
            last_clicked: None,
            marquee: None,
            visible: Arc::new(Vec::new()),
            sort_key: settings.sort_key,
            sort_asc: settings.sort_asc,
            scroll: UniformListScrollHandle::new(),
            search: String::new(),
            search_content: false,
            content_matches: Arc::new(BTreeSet::new()),
            content_loading: false,
            content_error: None,
            files_only: false,
            encrypted_only: false,
            preview_path: None,
            undo_history: Vec::new(),
        };
        tab.rebuild();
        tab
    }

    pub fn level(&self) -> &ArchiveLevel {
        self.stack.last().expect("tab always has a level")
    }

    pub fn archive(&self) -> &Arc<OpenedArchive> {
        &self.level().archive
    }

    pub fn title(&self) -> String {
        self.stack
            .last()
            .map(|level| level.archive.display_name.clone())
            .unwrap_or_else(|| zipbox_i18n::tr("压缩包").to_string())
    }

    pub fn editable(&self) -> bool {
        if self.stack.len() != 1 {
            return false;
        }
        let level = self.level();
        matches!(
            level.archive.format,
            ArchiveFormat::Zip | ArchiveFormat::SevenZ
        ) && !level.archive.is_split
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.selection.iter().cloned().collect()
    }

    pub fn rebuild(&mut self) {
        self.marquee = None;
        self.visible = Arc::new(self.compute_rows());
    }

    fn clear_search(&mut self) {
        self.search.clear();
        self.content_matches = Arc::new(BTreeSet::new());
        self.content_loading = false;
        self.content_error = None;
    }

    fn compute_rows(&self) -> Vec<RowData> {
        let level = self.level();
        let entries = &level.archive.entries;
        let mut rows = Vec::new();
        if !self.search.trim().is_empty() {
            let query = self.search.trim();
            for entry in entries {
                if glob_or_contains(&entry.path, query)
                    || glob_or_contains(entry.name(), query)
                    || (self.search_content && self.content_matches.contains(&entry.path))
                {
                    rows.push(RowData {
                        path: entry.path.clone(),
                        name: entry.name().to_string(),
                        is_dir: entry.is_dir,
                        entry_index: Some(entry.index),
                        size: entry.size,
                        compressed: entry.compressed_size,
                        modified: entry.modified,
                        encrypted: entry.encrypted,
                        is_archive: entry.is_archive(),
                        parent_hint: Some(entry.parent().to_string()),
                    });
                }
            }
        } else {
            let prefix = if self.current_dir.is_empty() {
                String::new()
            } else {
                format!("{}/", self.current_dir)
            };
            let mut dirs: BTreeMap<String, Option<usize>> = BTreeMap::new();
            for entry in entries {
                if !entry.path.starts_with(&prefix) {
                    continue;
                }
                let rest = &entry.path[prefix.len()..];
                if rest.is_empty() {
                    continue;
                }
                if let Some(slash) = rest.find('/') {
                    let child = rest[..slash].to_string();
                    dirs.entry(child).or_insert(None);
                } else if entry.is_dir {
                    dirs.insert(rest.to_string(), Some(entry.index));
                } else {
                    rows.push(RowData {
                        path: entry.path.clone(),
                        name: entry.name().to_string(),
                        is_dir: false,
                        entry_index: Some(entry.index),
                        size: entry.size,
                        compressed: entry.compressed_size,
                        modified: entry.modified,
                        encrypted: entry.encrypted,
                        is_archive: entry.is_archive(),
                        parent_hint: None,
                    });
                }
            }
            for (name, index) in dirs {
                let path = if self.current_dir.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", self.current_dir, name)
                };
                let entry = index.and_then(|index| entries.get(index));
                rows.push(RowData {
                    path,
                    name,
                    is_dir: true,
                    entry_index: index,
                    size: entry.map(|e| e.size).unwrap_or(0),
                    compressed: entry.and_then(|e| e.compressed_size),
                    modified: entry.and_then(|e| e.modified),
                    encrypted: entry.map(|e| e.encrypted).unwrap_or(false),
                    is_archive: false,
                    parent_hint: None,
                });
            }
        }
        rows.retain(|row| {
            (!self.files_only || !row.is_dir) && (!self.encrypted_only || row.encrypted)
        });
        sort_rows(&mut rows, self.sort_key, self.sort_asc);
        rows
    }
}

fn sort_rows(rows: &mut [RowData], key: SortKey, asc: bool) {
    rows.sort_by(|a, b| {
        let dir_order = b.is_dir.cmp(&a.is_dir);
        if dir_order != std::cmp::Ordering::Equal {
            return dir_order;
        }
        let name_order = || natural_cmp(&a.name, &b.name);
        let ordering = match key {
            SortKey::Name => name_order(),
            SortKey::Kind => kind_label(a).cmp(&kind_label(b)).then_with(name_order),
            SortKey::Size => a.size.cmp(&b.size).then_with(name_order),
            SortKey::Modified => a
                .modified
                .unwrap_or(0)
                .cmp(&b.modified.unwrap_or(0))
                .then_with(name_order),
            SortKey::Compressed => a
                .compressed
                .unwrap_or(0)
                .cmp(&b.compressed.unwrap_or(0))
                .then_with(name_order),
        };
        if asc { ordering } else { ordering.reverse() }
    });
}

fn kind_label(row: &RowData) -> String {
    if row.is_dir {
        return String::new();
    }
    row.path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

pub(crate) fn initial_dir(archive: &OpenedArchive) -> String {
    if archive.entries.is_empty() {
        return String::new();
    }
    let mut candidate: Option<String> = None;
    for entry in &archive.entries {
        let first = entry.path.split('/').next().unwrap_or("").to_string();
        if entry.path == first && !entry.is_dir {
            return String::new();
        }
        match &candidate {
            Some(value) if value != &first => return String::new(),
            None => candidate = Some(first),
            _ => {}
        }
    }
    let Some(candidate) = candidate else {
        return String::new();
    };
    if candidate.is_empty() {
        return String::new();
    }
    let has_nested = archive
        .entries
        .iter()
        .any(|entry| entry.path.starts_with(&format!("{candidate}/")));
    if has_nested { candidate } else { String::new() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

pub(crate) struct ToastState {
    pub message: String,
    pub kind: ToastKind,
    pub generation: u64,
    pub closing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobOutcome {
    Success,
    Failed,
    Cancelled,
}

pub(crate) struct FinishedJob {
    pub title: String,
    pub outcome: JobOutcome,
    pub summary: String,
}

pub(crate) struct JobState {
    pub id: u64,
    pub title: String,
    pub progress: Arc<Mutex<ProgressUpdate>>,
    pub cancel: Arc<AtomicBool>,
    pub cancelling: bool,
    pub running: bool,
    pub exclusive: bool,
}

type JobStart = Box<dyn FnOnce(&mut ZipBoxApp, &Window, &mut Context<ZipBoxApp>)>;

struct QueuedJob {
    id: u64,
    start: JobStart,
}

#[derive(Clone)]
pub(crate) struct ArchiveDragPayload {
    pub tab_id: u64,
    pub paths: Vec<String>,
    pub label: String,
}

impl ArchiveDragPayload {
    pub fn count(&self) -> usize {
        self.paths.len()
    }
}

pub(crate) struct DragGhost {
    pub label: String,
    pub count: usize,
    pub is_dir: bool,
}

pub(crate) struct HoverPreview {
    pub path: String,
    pub pos: Point<Pixels>,
    pub payload: Option<PreviewPayload>,
    pub visible: bool,
    pub loading: bool,
    pub password_needed: bool,
    pub generation: u64,
}

pub(crate) struct SidebarPreview {
    pub tab_id: u64,
    pub row: RowData,
    pub payload: Option<PreviewPayload>,
    pub loading: bool,
    pub password_needed: bool,
    pub error: Option<String>,
    pub generation: u64,
}

pub(crate) struct QuickLookState {
    pub tab_id: u64,
    pub archive: Arc<OpenedArchive>,
    pub entry: engine::ArchiveEntry,
    pub payload: Option<PreviewPayload>,
    pub loading: bool,
    pub password_needed: bool,
    pub error: Option<String>,
    pub edit: Option<QuickLookEdit>,
    pub saved: bool,
    pub save_job: Option<u64>,
    pub image_zoom: f32,
    pub image_rotation: u16,
    pub image_rotated: Option<PathBuf>,
    pub image_rotating: bool,
    writable: bool,
}

pub(crate) struct QuickLookEdit {
    pub input: Entity<TextareaState>,
    _subscription: Subscription,
    pub saving: bool,
    pub error: Option<String>,
}

impl QuickLookState {
    pub fn can_edit(&self) -> bool {
        self.writable && self.editable_text().is_some()
    }

    fn editable_text(&self) -> Option<(&str, engine::TextEncoding)> {
        match self.payload.as_ref()? {
            PreviewPayload::Text {
                content,
                encoding: Some(encoding),
                truncated: false,
                ..
            }
            | PreviewPayload::Markdown {
                content,
                encoding: Some(encoding),
                truncated: false,
                ..
            } => Some((content, *encoding)),
            _ => None,
        }
    }

    pub fn dirty(&self, cx: &App) -> bool {
        match (&self.edit, self.editable_text()) {
            (Some(edit), Some((original, _))) => edit.input.read(cx).text() != original,
            _ => false,
        }
    }
}

pub(crate) enum UnlockAfter {
    QuickLook(String),
    OpenNested(String),
    TestArchive,
    Edit {
        edits: ZipEdits,
        dest: PathBuf,
        title: &'static str,
    },
    SaveQuickLook,
}

pub(crate) enum PasswordPurpose {
    OpenPath {
        path: PathBuf,
    },
    Unlock {
        tab_id: u64,
        level_index: usize,
        after: UnlockAfter,
    },
    OpenNestedFile {
        tab_id: u64,
        parent_level: usize,
        cache_path: PathBuf,
        display_name: String,
    },
}

pub(crate) struct PasswordModal {
    pub purpose: PasswordPurpose,
    pub input: Entity<InputState>,
    pub message: String,
    pub error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtractError {
    Destination,
    PasswordRequired,
    WrongPassword,
    InsufficientSpace { needed: u64, available: u64 },
}

fn overwrite_from_settings(value: ExtractOverwrite) -> OverwriteMode {
    match value {
        ExtractOverwrite::Overwrite => OverwriteMode::Overwrite,
        ExtractOverwrite::Skip => OverwriteMode::Skip,
        ExtractOverwrite::Rename => OverwriteMode::Rename,
    }
}

fn overwrite_to_settings(value: OverwriteMode) -> ExtractOverwrite {
    match value {
        OverwriteMode::Overwrite => ExtractOverwrite::Overwrite,
        OverwriteMode::Skip => ExtractOverwrite::Skip,
        OverwriteMode::Rename => ExtractOverwrite::Rename,
    }
}

fn selection_unpacked_size(archive: &OpenedArchive, selected: &[String]) -> u64 {
    archive
        .entries
        .iter()
        .filter(|entry| {
            !entry.is_dir
                && selected
                    .iter()
                    .any(|path| entry.path == *path || entry.path.starts_with(&format!("{path}/")))
        })
        .map(|entry| entry.size)
        .sum()
}

fn existing_ancestor(path: &Path) -> &Path {
    let mut current = path;
    while !current.exists() {
        match current.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => current = parent,
            _ => return Path::new("."),
        }
    }
    current
}

fn picker_directory(path: PathBuf) -> PathBuf {
    if path.is_dir() {
        return path;
    }
    if path.is_file()
        && let Some(parent) = path.parent()
    {
        return parent.to_path_buf();
    }
    existing_ancestor(&path).to_path_buf()
}

fn top_level_archive_paths(paths: &[String]) -> Vec<String> {
    let mut paths = paths.to_vec();
    paths.sort();
    paths.dedup();
    let mut top_level: Vec<String> = Vec::new();
    for path in paths {
        if top_level
            .iter()
            .any(|parent| path == *parent || path.starts_with(&format!("{parent}/")))
        {
            continue;
        }
        top_level.push(path);
    }
    top_level
}

fn filter_self_drop_sources(paths: Vec<PathBuf>, archive_path: &Path) -> Vec<PathBuf> {
    let archive = archive_path
        .canonicalize()
        .unwrap_or_else(|_| archive_path.to_path_buf());
    paths
        .into_iter()
        .filter(|path| {
            let source = path.canonicalize().unwrap_or_else(|_| path.clone());
            source != archive && !archive.starts_with(&source)
        })
        .collect()
}

fn join_archive_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

pub(crate) fn convert_destination(
    archive: &OpenedArchive,
    format: engine::CreateFormat,
) -> PathBuf {
    let source = &archive.display_path;
    let parent = source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = archive_stem(source);
    let extension = format.extension();
    let target = parent.join(format!("{stem}.{extension}"));
    if target == *source {
        parent.join(format!("{stem}-converted.{extension}"))
    } else {
        target
    }
}

fn archive_path_taken(archive: &OpenedArchive, path: &str) -> bool {
    archive
        .entries
        .iter()
        .any(|entry| entry.path == path || entry.path.starts_with(&format!("{path}/")))
}

fn unique_archive_root(
    archive: &OpenedArchive,
    dir: &str,
    name: &str,
    is_dir: bool,
    reserved: &BTreeSet<String>,
) -> String {
    let (stem, extension) = if is_dir {
        (name.to_string(), None)
    } else if let Some((stem, extension)) = name.rsplit_once('.')
        && !stem.is_empty()
    {
        (stem.to_string(), Some(extension.to_string()))
    } else {
        (name.to_string(), None)
    };
    for index in 1..10_000 {
        let candidate = if index == 1 {
            name.to_string()
        } else if let Some(extension) = &extension {
            format!("{stem} ({index}).{extension}")
        } else {
            format!("{name} ({index})")
        };
        let target = join_archive_path(dir, &candidate);
        if !reserved.contains(&target) && !archive_path_taken(archive, &target) {
            return candidate;
        }
    }
    format!("{name} (copy)")
}

pub(crate) struct ExtractModal {
    pub tab_id: u64,
    pub level_index: usize,
    pub dest: Entity<InputState>,
    pub password: Option<Entity<InputState>>,
    pub scope_selected: bool,
    pub selected: Vec<String>,
    pub overwrite: OverwriteMode,
    pub open_after: bool,
    pub error: Option<ExtractError>,
}

pub(crate) struct RenameModal {
    pub tab_id: u64,
    pub old_path: String,
    pub is_dir: bool,
    pub input: Entity<InputState>,
    pub error: Option<String>,
}

pub(crate) struct NewFolderModal {
    pub tab_id: u64,
    pub input: Entity<InputState>,
    pub error: Option<String>,
}

pub(crate) struct BatchRenameModal {
    pub tab_id: u64,
    pub paths: Vec<String>,
    pub find: Entity<InputState>,
    pub replace: Entity<InputState>,
    pub error: Option<String>,
}

pub(crate) struct ConvertModal {
    pub tab_id: u64,
    pub format: engine::CreateFormat,
    pub level: engine::CompressionLevel,
    pub zip_method: engine::ZipMethod,
    pub source_password: Option<Entity<InputState>>,
    pub password: Entity<InputState>,
    pub volume_mib: Entity<InputState>,
    pub overwrite: bool,
    pub error: Option<String>,
}

pub(crate) struct PropertiesModal {
    pub tab_id: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilePickerPurpose {
    OpenArchives,
    AddFiles { tab_id: u64 },
    ExtractDestination,
    CompressionDestination,
    SaveArchiveAs { tab_id: u64 },
}

impl FilePickerPurpose {
    pub fn title(self) -> &'static str {
        match self {
            Self::OpenArchives => zipbox_i18n::tr("打开压缩包"),
            Self::AddFiles { .. } => zipbox_i18n::tr("添加文件或文件夹"),
            Self::ExtractDestination => zipbox_i18n::tr("选择解压位置"),
            Self::CompressionDestination => zipbox_i18n::tr("选择压缩包存储位置"),
            Self::SaveArchiveAs { .. } => zipbox_i18n::tr("另存为"),
        }
    }

    pub fn confirm_label(self) -> &'static str {
        match self {
            Self::OpenArchives => zipbox_i18n::tr("打开"),
            Self::AddFiles { .. } => zipbox_i18n::tr("添加"),
            Self::ExtractDestination | Self::CompressionDestination => {
                zipbox_i18n::tr("选择文件夹")
            }
            Self::SaveArchiveAs { .. } => zipbox_i18n::tr("保存"),
        }
    }

    pub fn allows_files(self) -> bool {
        matches!(self, Self::OpenArchives | Self::AddFiles { .. })
    }

    pub fn multiple(self) -> bool {
        matches!(self, Self::AddFiles { .. })
    }

    pub fn needs_filename(self) -> bool {
        matches!(self, Self::SaveArchiveAs { .. })
    }
}

#[derive(Clone)]
pub(crate) struct FilePickerEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<i64>,
}

pub(crate) struct FilePickerState {
    pub purpose: FilePickerPurpose,
    pub current_dir: PathBuf,
    pub entries: Vec<FilePickerEntry>,
    pub selected: BTreeSet<PathBuf>,
    pub anchor: Option<PathBuf>,
    pub path_input: Entity<InputState>,
    pub name_input: Entity<InputState>,
    pub new_folder_input: Entity<InputState>,
    pub new_folder_open: bool,
    pub show_hidden: bool,
    pub error: Option<String>,
    pub scroll: UniformListScrollHandle,
}

pub(crate) enum ConfirmAction {
    DeleteEntries { tab_id: u64, paths: Vec<String> },
    DiscardQuickLook { close: bool },
}

pub(crate) struct ConfirmModal {
    pub title: String,
    pub message: String,
    pub confirm_label: String,
    pub danger: bool,
    pub action: ConfirmAction,
}

pub(crate) enum ConfigurationPage {
    General,
    Associations(AssociationState),
    ShellMenu(ShellMenuState),
}

impl Global for Settings {}

pub(crate) enum Modal {
    Extract(ExtractModal),
    Password(PasswordModal),
    Rename(RenameModal),
    Confirm(ConfirmModal),
    Properties(PropertiesModal),
    NewFolder(NewFolderModal),
    BatchRename(BatchRenameModal),
    Convert(ConvertModal),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuKind {
    Row,
    Sort,
    Breadcrumbs,
}

#[derive(Clone)]
pub(crate) struct MenuState {
    pub pos: Point<Pixels>,
    pub kind: MenuKind,
    pub target_path: Option<String>,
    pub return_focus: Option<FocusHandle>,
}

pub(crate) struct CompressionWindowState {
    pub(crate) sources: Vec<PathBuf>,
    pub(crate) draft: Option<CompressionDraft>,
    pub(crate) output: Option<engine::CreateResult>,
    pub(crate) error: Option<String>,
}

pub(crate) struct CompressionDraft {
    pub(crate) name: Entity<InputState>,
    pub(crate) password: Entity<InputState>,
    pub(crate) volume_mib: Entity<InputState>,
    pub(crate) folder: PathBuf,
    pub(crate) format: engine::CreateFormat,
    pub(crate) format_touched: bool,
    pub(crate) level: engine::CompressionLevel,
    pub(crate) method: engine::ZipMethod,
    pub(crate) include_hidden: bool,
    pub(crate) exclude_junk: bool,
    pub(crate) overwrite: bool,
    pub(crate) error: Option<String>,
}

pub(crate) struct ZipBoxApp {
    pub(crate) tabs: Vec<TabState>,
    pub(crate) active: Option<usize>,
    pub(crate) settings: Settings,
    pub(crate) archive_window: Option<ArchiveWindowState>,
    pub(crate) file_drop_count: Option<usize>,
    pub(crate) configuration: Option<ConfigurationPage>,
    pub(crate) compression: Option<CompressionWindowState>,
    pub(crate) shell_menu_busy: bool,
    pub(crate) palette: Palette,
    pub(crate) system_dark: bool,
    _appearance_subscription: Subscription,
    _settings_subscription: Subscription,
    _desktop_subscription: Subscription,
    pub(crate) list_focus: FocusHandle,
    pub(crate) quicklook_focus: FocusHandle,
    pub(crate) modal_focus: FocusHandle,
    pub(crate) menu_focus: FocusHandle,
    pub(crate) file_picker_focus: FocusHandle,
    pub(crate) window_control_focus: [FocusHandle; 3],
    pub(crate) titlebar_drag_armed: bool,
    pub(crate) window_menu_open: bool,
    window_menu_task: Option<Task<()>>,
    window_menu_watch_task: Option<Task<()>>,
    pub(crate) window_menu_generation: u64,
    pub(crate) search_input: Entity<InputState>,
    _search_subscription: Subscription,
    content_search_task: Option<Task<()>>,
    content_search_cancel: Arc<AtomicBool>,
    content_search_generation: u64,
    pub(crate) modal: Option<Modal>,
    pub(crate) file_picker: Option<FilePickerState>,
    pub(crate) menu: Option<MenuState>,
    pub(crate) last_menu: Option<MenuState>,
    pub(crate) toast: Option<ToastState>,
    toast_task: Option<Task<()>>,
    toast_generation: u64,
    pub(crate) jobs: Vec<JobState>,
    queued_jobs: VecDeque<QueuedJob>,
    pub(crate) finished_jobs: VecDeque<FinishedJob>,
    pub(crate) job_panel_open: bool,
    next_job_id: u64,
    next_tab_id: u64,
    pub(crate) open_queue: VecDeque<PathBuf>,
    pub(crate) hover: Option<HoverPreview>,
    hover_task: Option<Task<()>>,
    pub(crate) thumbnails: HashMap<(u64, String), Option<PathBuf>>,
    thumbnail_jobs: HashSet<(u64, String)>,
    thumbnail_generation: HashMap<u64, u64>,
    pub(crate) preview_sidebar_open: bool,
    pub(crate) sidebar_preview: Option<SidebarPreview>,
    sidebar_task: Option<Task<()>>,
    pub(crate) quicklook: Option<QuickLookState>,
    quicklook_task: Option<Task<()>>,
    cache_dir: std::cell::OnceCell<tempfile::TempDir>,
    next_cache_id: u64,
}

impl ZipBoxApp {
    fn cache_directory(&self) -> &Path {
        self.cache_dir
            .get_or_init(|| {
                tempfile::Builder::new()
                    .prefix("zipbox-cache-")
                    .tempdir()
                    .unwrap_or_else(|_| tempfile::tempdir().expect("temporary cache directory"))
            })
            .path()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        platform::initialize_window(window);
        let settings = Settings::load();
        zipbox_i18n::set_language(settings.language.resolve(platform::system_language()));
        let preview_sidebar_open = settings.preview_sidebar;
        let system_dark = is_dark_appearance(window.appearance());
        let palette = Palette::new(settings.appearance.resolve_dark(system_dark));
        let list_focus = cx.focus_handle().tab_stop(true);
        let quicklook_focus = cx.focus_handle().tab_stop(false);
        let modal_focus = cx.focus_handle().tab_stop(false);
        let menu_focus = cx.focus_handle().tab_stop(false);
        let file_picker_focus = cx.focus_handle().tab_stop(false);
        let appearance_weak = cx.entity().downgrade();
        let appearance_subscription = window.observe_window_appearance(move |window, cx| {
            let system_dark = is_dark_appearance(window.appearance());
            let _ = appearance_weak.update(cx, |this, cx| {
                this.system_dark = system_dark;
                if this.settings.appearance == AppearanceMode::System {
                    this.apply_dark(system_dark, cx);
                }
            });
        });
        let settings_subscription = cx.observe_global::<Settings>(|this, cx| {
            this.settings = cx.global::<Settings>().clone();
            if !this.hover_preview_enabled() {
                this.hover = None;
                this.hover_task = None;
            }
            this.apply_dark(this.settings.appearance.resolve_dark(this.system_dark), cx);
            cx.notify();
        });
        let desktop_subscription =
            cx.observe_global::<crate::desktop::DesktopState>(|_, cx| cx.notify());
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(zipbox_i18n::tr("搜索文件…")));
        let search_subscription = cx.subscribe_in(
            &search_input,
            window,
            |this, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_search_input_changed(window, cx);
                }
            },
        );
        let cache_dir = std::cell::OnceCell::new();
        Self {
            tabs: Vec::new(),
            active: None,
            settings,
            archive_window: None,
            file_drop_count: None,
            configuration: None,
            compression: None,
            shell_menu_busy: false,
            palette,
            system_dark,
            _appearance_subscription: appearance_subscription,
            _settings_subscription: settings_subscription,
            _desktop_subscription: desktop_subscription,
            list_focus,
            quicklook_focus,
            modal_focus,
            menu_focus,
            file_picker_focus,
            window_control_focus: std::array::from_fn(|_| cx.focus_handle()),
            titlebar_drag_armed: false,
            window_menu_open: false,
            window_menu_task: None,
            window_menu_watch_task: None,
            window_menu_generation: 0,
            search_input,
            _search_subscription: search_subscription,
            content_search_task: None,
            content_search_cancel: Arc::new(AtomicBool::new(false)),
            content_search_generation: 0,
            modal: None,
            file_picker: None,
            menu: None,
            last_menu: None,
            toast: None,
            toast_task: None,
            toast_generation: 0,
            jobs: Vec::new(),
            queued_jobs: VecDeque::new(),
            finished_jobs: VecDeque::new(),
            job_panel_open: false,
            next_job_id: 1,
            next_tab_id: 1,
            open_queue: VecDeque::new(),
            hover: None,
            hover_task: None,
            thumbnails: HashMap::new(),
            thumbnail_jobs: HashSet::new(),
            thumbnail_generation: HashMap::new(),
            preview_sidebar_open,
            sidebar_preview: None,
            sidebar_task: None,
            quicklook: None,
            quicklook_task: None,
            cache_dir,
            next_cache_id: 1,
        }
    }

    pub fn new_archive_window(
        path: &Path,
        extraction: Option<ShellExtraction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut app = Self::new(window, cx);
        let mut state = ArchiveWindowState::new(path, &app.settings);
        state.pending_extraction = extraction;
        window.set_window_title(&state.source_name);
        app.archive_window = Some(state);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active()
                && let Some(tab) = this.active_tab_mut()
            {
                tab.marquee = None;
            }
            cx.notify();
        })
        .detach();
        app
    }

    pub(crate) fn new_compression_window(
        sources: Vec<PathBuf>,
        custom: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut app = Self::new(window, cx);
        let draft = custom.then(|| {
            let (folder, name) = compression_target(&sources);
            let format = if app.settings.compression_format.supports_sources(&sources) {
                app.settings.compression_format
            } else {
                engine::CreateFormat::Zip
            };
            CompressionDraft {
                name: new_input(cx, window, zipbox_i18n::tr("压缩包名称"), &name, false),
                password: new_input(cx, window, zipbox_i18n::tr("不加密时留空"), "", true),
                volume_mib: new_input(cx, window, zipbox_i18n::tr("不分卷时留空"), "", false),
                folder,
                format,
                format_touched: false,
                level: app.settings.compression_level,
                method: app.settings.compression_method,
                include_hidden: app.settings.compression_include_hidden,
                exclude_junk: app.settings.compression_exclude_junk,
                overwrite: false,
                error: None,
            }
        });
        app.compression = Some(CompressionWindowState {
            sources,
            draft,
            output: None,
            error: None,
        });
        app
    }

    pub fn new_configuration_window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self::new(window, cx);
        app.configuration = Some(ConfigurationPage::General);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                return;
            }
            match &mut this.configuration {
                Some(ConfigurationPage::Associations(state)) => {
                    state.refresh_formats();
                    state.error = None;
                }
                Some(ConfigurationPage::ShellMenu(state)) => *state = ShellMenuState::load(),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        app
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.active.and_then(|index| self.tabs.get_mut(index))
    }

    pub fn tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub fn tab_by_id(&self, id: u64) -> Option<&TabState> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn tab_by_id_mut(&mut self, id: u64) -> Option<&mut TabState> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab().is_none() {
            return;
        }
        let handle = self.search_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    pub fn blur_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            window.blur(cx);
        }
    }

    pub fn sync_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .active_tab()
            .map(|tab| tab.search.clone())
            .unwrap_or_default();
        self.search_input.update(cx, |state, cx| {
            state.set_value(value, window, cx);
        });
    }

    fn on_search_input_changed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let value = self.search_input.read(cx).value().to_string();
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab.search == value {
            return;
        }
        let tab_id = tab.id;
        tab.search = value;
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.last_clicked = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.hover = None;
        self.schedule_content_search(tab_id, cx);
        cx.notify();
    }

    pub(crate) fn toggle_search_content(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        tab.search_content = !tab.search_content;
        if !tab.search_content {
            tab.content_matches = Arc::new(BTreeSet::new());
            tab.content_loading = false;
            tab.content_error = None;
            tab.rebuild();
        }
        self.schedule_content_search(tab_id, cx);
        self.focus_search(window, cx);
        cx.notify();
    }

    pub(crate) fn set_list_filters(
        &mut self,
        tab_id: u64,
        files_only: bool,
        encrypted_only: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if tab.files_only == files_only && tab.encrypted_only == encrypted_only {
            return;
        }
        tab.files_only = files_only;
        tab.encrypted_only = encrypted_only;
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.last_clicked = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.hover = None;
        cx.notify();
    }

    fn schedule_content_search(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        self.content_search_generation = self.content_search_generation.wrapping_add(1);
        let generation = self.content_search_generation;
        self.content_search_cancel.store(true, Ordering::Relaxed);
        self.content_search_cancel = Arc::new(AtomicBool::new(false));
        self.content_search_task = None;
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if !tab.search_content {
            return;
        }
        let query = tab.search.trim().to_string();
        tab.content_matches = Arc::new(BTreeSet::new());
        tab.content_error = None;
        if query.is_empty() {
            tab.content_loading = false;
            tab.rebuild();
            return;
        }
        tab.content_loading = true;
        tab.rebuild();
        let archive = tab.archive().clone();
        let password = tab.level().password.clone();
        let cancel = self.content_search_cancel.clone();
        let weak = cx.entity().downgrade();
        let task = cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(220))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut progress = |_: ProgressUpdate| {};
                    engine::search_content(
                        &archive,
                        &query,
                        password.as_deref(),
                        &mut progress,
                        &cancel,
                    )
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.content_search_generation != generation {
                    return;
                }
                let Some(tab) = this.tab_by_id_mut(tab_id) else {
                    return;
                };
                tab.content_loading = false;
                match result {
                    Ok(paths) => {
                        tab.content_matches = Arc::new(paths.into_iter().collect());
                        tab.rebuild();
                    }
                    Err(EngineError::Cancelled) => {}
                    Err(error) => {
                        tab.content_error = Some(error.to_string());
                        this.show_toast(
                            zipbox_i18n::tf("内容搜索失败：{}", &[&(error).to_string()[..]]),
                            ToastKind::Error,
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        });
        self.content_search_task = Some(task);
        cx.notify();
    }

    pub fn set_active_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = Some(index);
        self.hover = None;
        self.sync_search_input(window, cx);
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn queue_open_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.archive_window.is_some() && self.active_tab().is_some() {
            crate::open_archive_window(paths, cx);
            return;
        }
        let mut supported = 0usize;
        let mut unsupported = Vec::new();
        for path in paths {
            if ArchiveFormat::detect_file(&path).is_some() {
                self.open_queue.push_back(path);
                supported += 1;
            } else {
                unsupported.push(path);
            }
        }
        if supported == 0
            && let Some(path) = unsupported.first()
        {
            if let Some(state) = &mut self.archive_window {
                state.set_source(path, window);
            }
            self.set_archive_open_error(EngineError::UnsupportedFormat, cx);
            return;
        }
        if !unsupported.is_empty() {
            self.show_toast(
                zipbox_i18n::tf(
                    "已忽略 {} 个不支持的文件",
                    &[&(unsupported.len()).to_string()[..]],
                ),
                ToastKind::Info,
                cx,
            );
        }
        self.start_next_open(window, cx);
    }

    fn set_archive_open_error(&mut self, error: EngineError, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.archive_window {
            state.open_error = Some(error);
            cx.notify();
        }
    }

    pub(crate) fn retry_open_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = &self.archive_window {
            let path = state.source_path.clone();
            self.queue_open_paths(vec![path], window, cx);
        }
    }

    pub(crate) fn choose_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = self
            .archive_window
            .as_ref()
            .and_then(|state| state.source_path.parent())
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        self.open_file_picker(FilePickerPurpose::OpenArchives, start, None, window, cx);
    }

    pub(crate) fn open_file_picker(
        &mut self,
        purpose: FilePickerPurpose,
        initial_dir: PathBuf,
        suggested_name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_picker.is_some() {
            return;
        }
        let current_dir = picker_directory(initial_dir);
        let path_input = new_input(
            cx,
            window,
            zipbox_i18n::tr("路径"),
            &current_dir.to_string_lossy(),
            false,
        );
        let name_input = new_input(
            cx,
            window,
            zipbox_i18n::tr("文件名"),
            suggested_name.unwrap_or(""),
            false,
        );
        let new_folder_input = new_input(cx, window, zipbox_i18n::tr("新建文件夹名称"), "", false);
        cx.subscribe_in(&path_input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.navigate_picker_path(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&name_input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && this
                    .file_picker
                    .as_ref()
                    .is_some_and(|picker| picker.purpose.needs_filename())
            {
                this.confirm_file_picker(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&new_folder_input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.create_picker_folder(window, cx);
            }
        })
        .detach();
        let name_focus = name_input.read(cx).focus_handle(cx);
        self.file_picker = Some(FilePickerState {
            purpose,
            current_dir,
            entries: Vec::new(),
            selected: BTreeSet::new(),
            anchor: None,
            path_input,
            name_input,
            new_folder_input,
            new_folder_open: false,
            show_hidden: false,
            error: None,
            scroll: UniformListScrollHandle::new(),
        });
        self.reload_picker_entries(window, cx, true);
        if purpose.needs_filename() {
            window.focus(&name_focus, cx);
        } else {
            self.file_picker_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn reload_picker_entries(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        clear_selection: bool,
    ) {
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        let dir = picker.current_dir.clone();
        let purpose = picker.purpose;
        let show_hidden = picker.show_hidden;
        let path_input = picker.path_input.clone();
        let mut entries = Vec::new();
        let mut error = None;
        match std::fs::read_dir(&dir) {
            Ok(read_dir) => {
                for item in read_dir.flatten() {
                    let name = item.file_name().to_string_lossy().to_string();
                    if !show_hidden && name.starts_with('.') {
                        continue;
                    }
                    let path = item.path();
                    let Ok(meta) = item.metadata() else {
                        continue;
                    };
                    let is_dir = meta.is_dir();
                    if !is_dir && !purpose.allows_files() {
                        continue;
                    }
                    entries.push(FilePickerEntry {
                        path,
                        name,
                        is_dir,
                        size: if is_dir { 0 } else { meta.len() },
                        modified: meta.modified().ok().and_then(engine::system_time_to_unix),
                    });
                }
            }
            Err(io_error) => {
                error = Some(zipbox_i18n::tf(
                    "无法读取文件夹：{}",
                    &[&(io_error).to_string()[..]],
                ))
            }
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| natural_cmp(&a.name, &b.name))
        });
        if let Some(picker) = &mut self.file_picker {
            if clear_selection {
                picker.selected.clear();
                picker.anchor = None;
                picker.scroll.set_offset(Default::default());
            } else {
                let available = entries
                    .iter()
                    .map(|entry| entry.path.clone())
                    .collect::<BTreeSet<_>>();
                picker.selected.retain(|path| available.contains(path));
            }
            picker.entries = entries;
            picker.error = error;
        }
        path_input.update(cx, |state, cx| {
            state.set_value(dir.to_string_lossy().to_string(), window, cx);
        });
        cx.notify();
    }

    fn load_picker_dir(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        if !path.is_dir() {
            picker.error = Some(zipbox_i18n::tf(
                "不是有效的文件夹：{}",
                &[&(path.display()).to_string()[..]],
            ));
            cx.notify();
            return;
        }
        picker.current_dir = path;
        picker.error = None;
        self.reload_picker_entries(window, cx, true);
    }

    pub(crate) fn navigate_picker_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.file_picker else {
            return;
        };
        let current_dir = picker.current_dir.clone();
        let mut path = PathBuf::from(picker.path_input.read(cx).value().trim());
        if let Ok(stripped) = path.strip_prefix("~")
            && let Some(home) = dirs::home_dir()
        {
            path = home.join(stripped);
        }
        if !path.is_absolute() {
            path = current_dir.join(path);
        }
        if path.is_dir() {
            self.load_picker_dir(path, window, cx);
        } else if path.is_file() {
            let file = path.clone();
            if let Some(parent) = file.parent() {
                let parent = parent.to_path_buf();
                self.load_picker_dir(parent, window, cx);
                if let Some(picker) = &mut self.file_picker {
                    picker.selected.clear();
                    picker.selected.insert(file.clone());
                    picker.anchor = Some(file);
                }
                cx.notify();
            }
        } else if let Some(picker) = &mut self.file_picker {
            picker.error = Some(zipbox_i18n::tf(
                "路径不存在：{}",
                &[&(path.display()).to_string()[..]],
            ));
            cx.notify();
        }
    }

    pub(crate) fn picker_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.file_picker else {
            return;
        };
        let parent = picker
            .current_dir
            .parent()
            .map(Path::to_path_buf)
            .filter(|parent| parent != &picker.current_dir);
        if let Some(parent) = parent {
            self.load_picker_dir(parent, window, cx);
        }
    }

    pub(crate) fn picker_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(home) = dirs::home_dir() {
            self.load_picker_dir(home, window, cx);
        }
    }

    pub(crate) fn toggle_picker_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        picker.show_hidden = !picker.show_hidden;
        self.reload_picker_entries(window, cx, false);
    }

    pub(crate) fn on_picker_row_click(
        &mut self,
        row: FilePickerEntry,
        modifiers: Modifiers,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.file_picker else {
            return;
        };
        let purpose = picker.purpose;
        if click_count >= 2 {
            if row.is_dir {
                self.load_picker_dir(row.path, window, cx);
                self.file_picker_focus.focus(window, cx);
            } else if purpose.allows_files() {
                if let Some(picker) = &mut self.file_picker {
                    picker.selected.clear();
                    picker.selected.insert(row.path.clone());
                    picker.anchor = Some(row.path);
                }
                self.confirm_file_picker(window, cx);
            }
            return;
        }
        let entries = picker.entries.clone();
        let anchor = picker.anchor.clone();
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        picker.error = None;
        if modifiers.secondary(cx) && purpose.multiple() {
            if !picker.selected.remove(&row.path) {
                picker.selected.insert(row.path.clone());
            }
            picker.anchor = Some(row.path);
        } else if modifiers.shift
            && purpose.multiple()
            && let Some(anchor) = anchor
            && let Some(from) = entries.iter().position(|entry| entry.path == anchor)
            && let Some(to) = entries.iter().position(|entry| entry.path == row.path)
        {
            let (start, end) = if from <= to { (from, to) } else { (to, from) };
            picker.selected = entries[start..=end]
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
        } else {
            picker.selected.clear();
            picker.selected.insert(row.path.clone());
            picker.anchor = Some(row.path);
        }
        if self.file_picker.is_some() {
            self.file_picker_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn on_picker_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_picker.is_none() || !self.file_picker_focus.is_focused(window) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" | "down" | "home" | "end" => {
                self.move_picker_selection(event.keystroke.key.as_str(), cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "enter" => {
                self.activate_picker_selection(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "backspace" => {
                self.picker_up(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn move_picker_selection(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_ref() else {
            return;
        };
        let count = picker.entries.len();
        if count == 0 {
            return;
        }
        let current =
            picker
                .anchor
                .as_ref()
                .and_then(|path| picker.entries.iter().position(|entry| &entry.path == path))
                .or_else(|| {
                    picker.selected.iter().next().and_then(|path| {
                        picker.entries.iter().position(|entry| &entry.path == path)
                    })
                })
                .unwrap_or(0);
        let next = match key {
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(count - 1),
            "home" => 0,
            "end" => count - 1,
            _ => current,
        };
        let path = picker.entries[next].path.clone();
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        picker.selected.clear();
        picker.selected.insert(path.clone());
        picker.anchor = Some(path);
        picker.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn activate_picker_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.file_picker.as_ref() else {
            return;
        };
        let path = picker
            .anchor
            .clone()
            .or_else(|| picker.selected.iter().next().cloned());
        let Some(path) = path else {
            if let Some(first) = picker.entries.first().map(|entry| entry.path.clone()) {
                if let Some(picker) = &mut self.file_picker {
                    picker.selected.clear();
                    picker.selected.insert(first.clone());
                    picker.anchor = Some(first);
                }
                cx.notify();
            }
            return;
        };
        let is_dir = picker
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.is_dir)
            .unwrap_or_else(|| path.is_dir());
        let allows_files = picker.purpose.allows_files();
        if is_dir && allows_files {
            self.load_picker_dir(path, window, cx);
            self.file_picker_focus.focus(window, cx);
        } else if is_dir || allows_files {
            if let Some(picker) = &mut self.file_picker {
                picker.selected.clear();
                picker.selected.insert(path.clone());
                picker.anchor = Some(path);
            }
            self.confirm_file_picker(window, cx);
        }
    }

    pub(crate) fn picker_open_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        picker.new_folder_open = true;
        picker.error = None;
        let input = picker.new_folder_input.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn picker_cancel_new_folder(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        picker.new_folder_open = false;
        picker.error = None;
        cx.notify();
    }

    pub(crate) fn create_picker_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.file_picker else {
            return;
        };
        let name = picker.new_folder_input.read(cx).value().trim().to_string();
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name == "."
            || name == ".."
        {
            if let Some(picker) = &mut self.file_picker {
                picker.error = Some(zipbox_i18n::tr("请输入有效的文件夹名称").to_string());
            }
            cx.notify();
            return;
        }
        let target = picker.current_dir.join(&name);
        if target.exists() {
            if let Some(picker) = &mut self.file_picker {
                picker.error = Some(zipbox_i18n::tr("同名文件或文件夹已存在").to_string());
            }
            cx.notify();
            return;
        }
        match std::fs::create_dir(&target) {
            Ok(()) => {
                if let Some(picker) = &mut self.file_picker {
                    picker.new_folder_open = false;
                    picker.error = None;
                }
                self.reload_picker_entries(window, cx, false);
                if let Some(picker) = &mut self.file_picker {
                    picker.selected.clear();
                    picker.selected.insert(target.clone());
                    picker.anchor = Some(target);
                }
                if let Some(picker) = &self.file_picker {
                    let focus = picker.path_input.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                }
                cx.notify();
            }
            Err(io_error) => {
                if let Some(picker) = &mut self.file_picker {
                    picker.error = Some(zipbox_i18n::tf(
                        "无法创建文件夹：{}",
                        &[&(io_error).to_string()[..]],
                    ));
                }
                cx.notify();
            }
        }
    }

    fn set_picker_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.file_picker {
            picker.error = Some(message.into());
            cx.notify();
        }
    }

    pub(crate) fn close_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_picker.take().is_some() {
            if self.modal.is_some() {
                self.modal_focus.focus(window, cx);
            } else {
                self.list_focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn confirm_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((purpose, current_dir, selected, name)) =
            self.file_picker.as_ref().map(|picker| {
                (
                    picker.purpose,
                    picker.current_dir.clone(),
                    picker.selected.iter().cloned().collect::<Vec<_>>(),
                    picker.name_input.read(cx).value().trim().to_string(),
                )
            })
        else {
            return;
        };
        match purpose {
            FilePickerPurpose::OpenArchives => {
                let Some(file) = selected.into_iter().find(|path| path.is_file()) else {
                    self.set_picker_error(zipbox_i18n::tr("请选择一个压缩包"), cx);
                    return;
                };
                if ArchiveFormat::detect_file(&file).is_none() {
                    self.set_picker_error(zipbox_i18n::tr("所选文件不是支持的压缩格式"), cx);
                    return;
                }
                self.file_picker = None;
                if self.archive_window.is_some() {
                    self.queue_open_paths(vec![file], window, cx);
                } else {
                    crate::open_archive_window(vec![file], cx);
                }
            }
            FilePickerPurpose::AddFiles { tab_id } => {
                if selected.is_empty() {
                    self.set_picker_error(zipbox_i18n::tr("请选择要添加的文件或文件夹"), cx);
                    return;
                }
                self.file_picker = None;
                self.add_files_with_paths(tab_id, selected, window, cx);
                self.list_focus.focus(window, cx);
            }
            FilePickerPurpose::ExtractDestination | FilePickerPurpose::CompressionDestination => {
                let dirs = selected
                    .into_iter()
                    .filter(|path| path.is_dir())
                    .collect::<Vec<_>>();
                if dirs.len() > 1 {
                    self.set_picker_error(zipbox_i18n::tr("一次只能选择一个文件夹"), cx);
                    return;
                }
                let target = dirs.into_iter().next().unwrap_or(current_dir);
                if !target.is_dir() {
                    self.set_picker_error(zipbox_i18n::tr("请选择有效的文件夹"), cx);
                    return;
                }
                if purpose == FilePickerPurpose::ExtractDestination {
                    self.file_picker = None;
                    if let Some(Modal::Extract(modal)) = &mut self.modal {
                        modal.dest.update(cx, |state, cx| {
                            state.set_value(target.to_string_lossy().to_string(), window, cx);
                        });
                        modal.error = None;
                    }
                    self.modal_focus.focus(window, cx);
                    cx.notify();
                } else {
                    self.file_picker = None;
                    if let Some(draft) = self
                        .compression
                        .as_mut()
                        .and_then(|state| state.draft.as_mut())
                    {
                        draft.folder = target;
                        draft.error = None;
                    }
                    cx.notify();
                }
            }
            FilePickerPurpose::SaveArchiveAs { tab_id } => {
                if name.is_empty() || name.contains('/') || name.contains('\\') {
                    self.set_picker_error(zipbox_i18n::tr("请输入有效的文件名"), cx);
                    return;
                }
                let Some(tab) = self.tab_by_id(tab_id) else {
                    return;
                };
                let extension = match tab.archive().format {
                    ArchiveFormat::SevenZ => "7z",
                    _ => "zip",
                };
                let file_name = if name
                    .to_ascii_lowercase()
                    .ends_with(&format!(".{extension}"))
                {
                    name
                } else {
                    format!("{name}.{extension}")
                };
                let source = tab.archive().physical_path.clone();
                let target_dir = if selected.len() == 1 {
                    selected
                        .iter()
                        .find(|path| path.is_dir())
                        .cloned()
                        .unwrap_or(current_dir)
                } else {
                    current_dir
                };
                let target = target_dir.join(file_name);
                if target.exists() {
                    self.set_picker_error(zipbox_i18n::tr("同名文件已存在"), cx);
                    return;
                }
                self.file_picker = None;
                self.start_save_as_job(source, target, window, cx);
                self.list_focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn start_next_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() || self.quicklook.is_some() {
            return;
        }
        let Some(path) = self.open_queue.pop_front() else {
            return;
        };
        if let Some(state) = &mut self.archive_window {
            state.set_source(&path, window);
        }
        let title = zipbox_i18n::tf(
            "正在打开 {}",
            &[&(ArchiveWindowState::display_name(&path)).to_string()[..]],
        );
        let path_for_work = path.clone();
        let path_for_done = path.clone();
        self.run_job(
            window,
            cx,
            title,
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                engine::open_archive(&path_for_work, None, &mut report).map_err(|error| {
                    if cancel.load(Ordering::Relaxed) {
                        EngineError::Cancelled
                    } else {
                        error
                    }
                })
            },
            move |this, result, window, cx| match result {
                Ok(archive) => {
                    let display = archive.display_path.clone();
                    let existing = this.tabs.iter().position(|tab| {
                        tab.stack.len() == 1 && tab.level().archive.display_path == display
                    });
                    if let Some(index) = existing {
                        this.set_active_tab(index, window, cx);
                    } else {
                        this.add_tab(archive, None, window, cx);
                    }
                    this.continue_after_open(window, cx);
                }
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    this.show_password_modal(
                        PasswordPurpose::OpenPath {
                            path: path_for_done.clone(),
                        },
                        zipbox_i18n::tf(
                            "“{}”已加密，请输入密码",
                            &[&(path_for_done
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default())
                            .to_string()[..]],
                        ),
                        window,
                        cx,
                    );
                }
                Err(error) => {
                    this.set_archive_open_error(error, cx);
                    this.start_next_open(window, cx);
                }
            },
        );
    }

    fn continue_after_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = self
            .archive_window
            .as_mut()
            .and_then(|state| state.pending_extraction.take())
            && let Some(tab_id) = self.active_tab().map(|tab| tab.id)
        {
            self.open_extract_dialog_at(tab_id, None, action, window, cx);
        } else {
            self.start_next_open(window, cx);
        }
    }

    pub(crate) fn add_tab(
        &mut self,
        archive: OpenedArchive,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        if let Some(state) = &mut self.archive_window {
            state.source_name = archive.display_name.clone();
            window.set_window_title(&state.source_name);
        }
        let tab = TabState::new(id, archive, password, &self.settings);
        self.tabs.push(tab);
        self.active = Some(self.tabs.len() - 1);
        self.hover = None;
        self.sync_search_input(window, cx);
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn set_appearance(
        &mut self,
        appearance: AppearanceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.appearance == appearance {
            return;
        }
        self.settings = Settings::load();
        self.settings.appearance = appearance;
        self.settings.save();
        cx.set_window_appearance(match appearance {
            AppearanceMode::System => None,
            AppearanceMode::Light => Some(WindowAppearance::Light),
            AppearanceMode::Dark => Some(WindowAppearance::Dark),
        });
        if appearance == AppearanceMode::System {
            self.system_dark = is_dark_appearance(window.appearance());
        }
        self.apply_dark(appearance.resolve_dark(self.system_dark), cx);
        cx.set_global(self.settings.clone());
        cx.notify();
    }

    fn apply_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.palette.dark == dark {
            return;
        }
        self.palette = Palette::new(dark);
        theme::apply(cx, dark);
        cx.notify();
    }

    pub(crate) fn hover_preview_enabled(&self) -> bool {
        match &self.archive_window {
            Some(state) => state.hover_preview,
            None => self.settings.archive_hover_preview,
        }
    }

    pub(crate) fn set_hover_preview(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.archive_window {
            state.hover_preview = enabled;
        } else {
            self.settings = Settings::load();
            self.settings.archive_hover_preview = enabled;
            self.settings.save();
            cx.set_global(self.settings.clone());
        }
        if !enabled {
            self.hover = None;
            self.hover_task = None;
        }
        cx.notify();
    }

    pub(crate) fn persist_settings_update(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut Settings),
    ) {
        let mut settings = Settings::load();
        update(&mut settings);
        settings.save();
        self.settings = settings.clone();
        cx.set_global(settings);
        cx.notify();
    }

    pub(crate) fn set_language_mode(&mut self, mode: LanguageMode, cx: &mut Context<Self>) {
        let mut settings = Settings::load();
        settings.language = mode;
        settings.save();
        self.settings = settings.clone();
        zipbox_i18n::set_language(mode.resolve(platform::system_language()));
        cx.set_global(settings);
        cx.notify();
    }

    pub(crate) fn set_compression_default_format(
        &mut self,
        format: engine::CreateFormat,
        cx: &mut Context<Self>,
    ) {
        self.persist_settings_update(cx, |settings| settings.compression_format = format);
    }

    pub(crate) fn set_compression_default_level(
        &mut self,
        level: engine::CompressionLevel,
        cx: &mut Context<Self>,
    ) {
        self.persist_settings_update(cx, |settings| settings.compression_level = level);
    }

    pub(crate) fn set_compression_default_method(
        &mut self,
        method: engine::ZipMethod,
        cx: &mut Context<Self>,
    ) {
        self.persist_settings_update(cx, |settings| settings.compression_method = method);
    }

    pub(crate) fn set_compression_default_include_hidden(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.persist_settings_update(cx, |settings| settings.compression_include_hidden = enabled);
    }

    pub(crate) fn set_compression_default_exclude_junk(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.persist_settings_update(cx, |settings| settings.compression_exclude_junk = enabled);
    }

    pub(crate) fn set_preview_sidebar_default(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings = Settings::load();
        self.settings.preview_sidebar = enabled;
        self.settings.save();
        cx.set_global(self.settings.clone());
        cx.notify();
    }

    pub(crate) fn set_extract_overwrite(
        &mut self,
        value: ExtractOverwrite,
        cx: &mut Context<Self>,
    ) {
        self.settings = Settings::load();
        self.settings.extract_overwrite = value;
        self.settings.save();
        cx.notify();
    }

    pub(crate) fn set_extract_open_after(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings = Settings::load();
        self.settings.extract_open_after = enabled;
        self.settings.save();
        cx.notify();
    }

    pub(crate) fn set_archive_view_mode(
        &mut self,
        mode: ArchiveViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.archive_window else {
            return;
        };
        if state.view_mode == mode {
            return;
        }
        state.view_mode = mode;
        self.settings = Settings::load();
        self.settings.archive_view_mode = mode;
        self.settings.save();
        let columns = self.archive_grid_columns(window);
        if let Some(tab) = self.active_tab_mut() {
            tab.marquee = None;
            tab.scroll.set_offset(Default::default());
            if let Some(index) = tab
                .visible
                .iter()
                .position(|row| tab.preview_path.as_deref() == Some(row.path.as_str()))
            {
                tab.scroll
                    .scroll_to_item(index / columns, ScrollStrategy::Nearest);
            }
        }
        self.hover = None;
        self.hover_task = None;
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn show_toast(
        &mut self,
        message: impl Into<String>,
        kind: ToastKind,
        cx: &mut Context<Self>,
    ) {
        self.toast_generation += 1;
        let generation = self.toast_generation;
        self.toast = Some(ToastState {
            message: message.into(),
            kind,
            generation,
            closing: false,
        });
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3400))
                .await;
            let closing = this
                .update(cx, |this, cx| {
                    let Some(toast) = this.toast.as_mut() else {
                        return false;
                    };
                    if toast.generation != generation || toast.closing {
                        return false;
                    }
                    toast.closing = true;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !closing {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .toast
                    .as_ref()
                    .is_some_and(|toast| toast.generation == generation && toast.closing)
                {
                    this.toast = None;
                    cx.notify();
                }
            });
        });
        self.toast_task = Some(task);
        cx.notify();
    }

    pub(crate) fn has_jobs(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub(crate) fn has_exclusive_jobs(&self) -> bool {
        self.jobs.iter().any(|job| job.exclusive)
    }

    pub(crate) fn primary_job(&self) -> Option<&JobState> {
        self.jobs
            .iter()
            .find(|job| job.running)
            .or_else(|| self.jobs.first())
    }

    fn run_job<T, F, H>(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        title: impl Into<String>,
        work: F,
        on_done: H,
    ) where
        T: Send + 'static,
        F: FnOnce(Arc<Mutex<ProgressUpdate>>, Arc<AtomicBool>) -> EngineResult<T> + Send + 'static,
        H: FnOnce(&mut Self, EngineResult<T>, &mut Window, &mut Context<Self>) + 'static,
    {
        let _ = self.enqueue_job(window, cx, title, false, work, on_done);
    }

    fn run_exclusive_job<T, F, H>(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        title: impl Into<String>,
        work: F,
        on_done: H,
    ) -> u64
    where
        T: Send + 'static,
        F: FnOnce(Arc<Mutex<ProgressUpdate>>, Arc<AtomicBool>) -> EngineResult<T> + Send + 'static,
        H: FnOnce(&mut Self, EngineResult<T>, &mut Window, &mut Context<Self>) + 'static,
    {
        self.enqueue_job(window, cx, title, true, work, on_done)
    }

    fn enqueue_job<T, F, H>(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        title: impl Into<String>,
        exclusive: bool,
        work: F,
        on_done: H,
    ) -> u64
    where
        T: Send + 'static,
        F: FnOnce(Arc<Mutex<ProgressUpdate>>, Arc<AtomicBool>) -> EngineResult<T> + Send + 'static,
        H: FnOnce(&mut Self, EngineResult<T>, &mut Window, &mut Context<Self>) + 'static,
    {
        if exclusive {
            if self.has_jobs() {
                self.show_toast(
                    zipbox_i18n::tr("请先等待当前任务完成"),
                    ToastKind::Warning,
                    cx,
                );
                return 0;
            }
        } else if self.has_exclusive_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return 0;
        }
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        let title = title.into();
        let progress = Arc::new(Mutex::new(ProgressUpdate {
            current: zipbox_i18n::tr("准备中…").to_string(),
            ..Default::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        self.jobs.push(JobState {
            id: job_id,
            title: title.clone(),
            progress: progress.clone(),
            cancel: cancel.clone(),
            cancelling: false,
            running: false,
            exclusive,
        });
        let start: JobStart = Box::new(move |this, window, cx| {
            if let Some(job) = this.jobs.iter_mut().find(|job| job.id == job_id) {
                job.running = true;
            }
            let (sender, receiver) = futures::channel::oneshot::channel();
            let worker_progress = progress;
            let worker_cancel = cancel.clone();
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    work(worker_progress, worker_cancel)
                }))
                .unwrap_or_else(|_| Err(EngineError::message(zipbox_i18n::tr("任务意外中止"))));
                let _ = sender.send(result);
            });
            let done_title = title;
            cx.spawn_in(window, async move |this, cx| {
                let result = receiver
                    .await
                    .unwrap_or_else(|_| Err(EngineError::message(zipbox_i18n::tr("任务意外中止"))));
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        let title = this
                            .jobs
                            .iter()
                            .find(|job| job.id == job_id)
                            .map(|job| job.title.clone())
                            .unwrap_or(done_title);
                        let outcome = match &result {
                            Ok(_) => JobOutcome::Success,
                            Err(EngineError::Cancelled) => JobOutcome::Cancelled,
                            Err(_) => JobOutcome::Failed,
                        };
                        let summary = match &result {
                            Ok(_) => zipbox_i18n::tr("已完成").to_string(),
                            Err(EngineError::Cancelled) => zipbox_i18n::tr("已取消").to_string(),
                            Err(error) => error.to_string(),
                        };
                        this.jobs.retain(|job| job.id != job_id);
                        this.finished_jobs.push_front(FinishedJob {
                            title,
                            outcome,
                            summary,
                        });
                        while this.finished_jobs.len() > MAX_FINISHED_JOBS {
                            this.finished_jobs.pop_back();
                        }
                        if let Err(error) = &result
                            && (this.archive_window.is_none() || this.active_tab().is_some())
                        {
                            match error {
                                EngineError::Cancelled => this.show_toast(
                                    zipbox_i18n::tr("操作已取消"),
                                    ToastKind::Info,
                                    cx,
                                ),
                                EngineError::PasswordRequired | EngineError::WrongPassword => {}
                                other => this.show_toast(
                                    zipbox_i18n::tf("任务失败：{}", &[&(other).to_string()[..]]),
                                    ToastKind::Error,
                                    cx,
                                ),
                            }
                        }
                        on_done(this, result, window, cx);
                        this.pump_jobs(window, cx);
                        if this.jobs.is_empty() && !this.open_queue.is_empty() {
                            this.start_next_open(window, cx);
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(90))
                        .await;
                    let alive = this
                        .update(cx, |this, cx| {
                            let running =
                                this.jobs.iter().any(|job| job.id == job_id && job.running);
                            if running {
                                cx.notify();
                            }
                            running
                        })
                        .unwrap_or(false);
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        });
        self.queued_jobs.push_back(QueuedJob { id: job_id, start });
        self.pump_jobs(window, cx);
        job_id
    }

    fn pump_jobs(&mut self, window: &Window, cx: &mut Context<Self>) {
        while self.jobs.iter().filter(|job| job.running).count() < MAX_CONCURRENT_JOBS {
            let Some(queued) = self.queued_jobs.pop_front() else {
                break;
            };
            if !self.jobs.iter().any(|job| job.id == queued.id) {
                continue;
            }
            (queued.start)(self, window, cx);
        }
    }

    pub fn cancel_job_id(&mut self, job_id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.jobs.iter().position(|job| job.id == job_id) else {
            return;
        };
        if self.jobs[index].running {
            self.jobs[index].cancelling = true;
            self.jobs[index].cancel.store(true, Ordering::Relaxed);
        } else {
            let job = self.jobs.remove(index);
            job.cancel.store(true, Ordering::Relaxed);
            self.queued_jobs.retain(|queued| queued.id != job_id);
            self.finished_jobs.push_front(FinishedJob {
                title: job.title,
                outcome: JobOutcome::Cancelled,
                summary: zipbox_i18n::tr("已取消").to_string(),
            });
            while self.finished_jobs.len() > MAX_FINISHED_JOBS {
                self.finished_jobs.pop_back();
            }
        }
        cx.notify();
    }

    pub fn clear_finished_jobs(&mut self, cx: &mut Context<Self>) {
        self.finished_jobs.clear();
        cx.notify();
    }

    pub fn selection_summary(&self) -> (usize, u64) {
        let Some(tab) = self.active_tab() else {
            return (0, 0);
        };
        let count = tab.selection.len();
        if count == 0 {
            return (0, 0);
        }
        let mut size = 0u64;
        for entry in &tab.level().archive.entries {
            if entry.is_dir {
                continue;
            }
            let selected = tab.selection.contains(&entry.path)
                || entry
                    .path
                    .match_indices('/')
                    .any(|(index, _)| tab.selection.contains(&entry.path[..index]));
            if selected {
                size = size.saturating_add(entry.size);
            }
        }
        (count, size)
    }

    pub(crate) fn begin_archive_marquee(
        &mut self,
        tab_id: u64,
        origin: Point<Pixels>,
        press_index: Option<usize>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.archive_window.is_none()
            || self.modal.is_some()
            || self.menu.is_some()
            || self.quicklook.is_some()
        {
            return false;
        }
        let Some(tab) = self.active_tab_mut().filter(|tab| tab.id == tab_id) else {
            return false;
        };
        tab.marquee = Some(ArchiveMarquee {
            origin,
            current: origin,
            pointer: event.position,
            initial_selection: tab.selection.clone(),
            initial_anchor: tab.last_clicked.clone(),
            initial_preview: tab.preview_path.clone(),
            modifiers: event.modifiers,
            press_index,
            dragging: false,
        });
        self.hover = None;
        self.hover_task = None;
        self.blur_search(window, cx);
        self.list_focus.focus(window, cx);
        cx.notify();
        true
    }

    pub fn on_row_click(
        &mut self,
        tab_id: u64,
        row: RowData,
        modifiers: Modifiers,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        self.list_focus.focus(window, cx);
        if self.active != Some(tab_index) {
            self.set_active_tab(tab_index, window, cx);
        }
        let secondary = modifiers.secondary(cx);
        let shift = modifiers.shift;
        let (visible, last_clicked) = {
            let Some(tab) = self.tab_by_id(tab_id) else {
                return;
            };
            (tab.visible.clone(), tab.last_clicked.clone())
        };
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        tab.marquee = None;
        if shift {
            if let Some(last) = last_clicked
                && let Some(from) = visible.iter().position(|r| r.path == last)
                && let Some(to) = visible.iter().position(|r| r.path == row.path)
            {
                let (start, end) = if from <= to { (from, to) } else { (to, from) };
                let mut selection = BTreeSet::new();
                for item in &visible[start..=end] {
                    selection.insert(item.path.clone());
                }
                tab.selection = Arc::new(selection);
            }
        } else if secondary {
            let mut selection = (*tab.selection).clone();
            if !selection.remove(&row.path) {
                selection.insert(row.path.clone());
            }
            tab.selection = Arc::new(selection);
            tab.last_clicked = Some(row.path.clone());
        } else {
            let mut selection = BTreeSet::new();
            selection.insert(row.path.clone());
            tab.selection = Arc::new(selection);
            tab.last_clicked = Some(row.path.clone());
        }
        tab.preview_path = Some(row.path.clone());
        self.active = Some(tab_index);
        if click_count >= 2 {
            self.activate_row(tab_id, row, window, cx);
            return;
        }
        cx.notify();
    }

    pub fn activate_row(
        &mut self,
        tab_id: u64,
        row: RowData,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if row.is_dir {
            self.navigate_to(tab_id, row.path, window, cx);
        } else if row.is_archive {
            self.open_nested(tab_id, row.path, window, cx);
        } else {
            self.open_quick_look(tab_id, row.path, window, cx);
        }
    }

    pub fn navigate_to(
        &mut self,
        tab_id: u64,
        dir: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if tab.current_dir == dir {
            return;
        }
        tab.back_stack.push(tab.current_dir.clone());
        tab.forward_stack.clear();
        tab.current_dir = dir;
        tab.clear_search();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.hover = None;
        self.sync_search_input(window, cx);
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn go_up(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let current = tab.current_dir.clone();
        let parent = current
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_default();
        self.navigate_to(tab_id, parent, window, cx);
    }

    pub fn go_back(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        let Some(previous) = tab.back_stack.pop() else {
            return;
        };
        tab.forward_stack.push(tab.current_dir.clone());
        tab.current_dir = previous;
        tab.clear_search();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        self.sync_search_input(window, cx);
        self.hover = None;
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn go_forward(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        let Some(next) = tab.forward_stack.pop() else {
            return;
        };
        tab.back_stack.push(tab.current_dir.clone());
        tab.current_dir = next;
        tab.clear_search();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        self.sync_search_input(window, cx);
        self.hover = None;
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn set_sort(&mut self, tab_id: u64, key: SortKey) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        let asc = if tab.sort_key == key {
            !tab.sort_asc
        } else {
            key.default_asc()
        };
        tab.sort_key = key;
        tab.sort_asc = asc;
        tab.rebuild();
        self.persist_sort(key, asc);
    }

    pub fn set_sort_key(&mut self, tab_id: u64, key: SortKey) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if tab.sort_key == key {
            return;
        }
        let asc = key.default_asc();
        tab.sort_key = key;
        tab.sort_asc = asc;
        tab.rebuild();
        self.persist_sort(key, asc);
    }

    pub fn set_sort_direction(&mut self, tab_id: u64, asc: bool) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if tab.sort_asc == asc {
            return;
        }
        tab.sort_asc = asc;
        tab.rebuild();
        let key = tab.sort_key;
        self.persist_sort(key, asc);
    }

    fn persist_sort(&mut self, key: SortKey, asc: bool) {
        self.settings = Settings::load();
        self.settings.sort_key = key;
        self.settings.sort_asc = asc;
        self.settings.save();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        tab.marquee = None;
        let paths: BTreeSet<String> = tab
            .visible
            .iter()
            .filter(|row| row.entry_index.is_some())
            .map(|row| row.path.clone())
            .collect();
        tab.selection = Arc::new(paths);
        if let Some(last) = tab.visible.last() {
            tab.last_clicked = Some(last.path.clone());
            tab.preview_path = Some(last.path.clone());
        }
        cx.notify();
    }

    pub fn on_row_hover(
        &mut self,
        tab_id: u64,
        row: RowData,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !hovered {
            if self.hover.as_ref().map(|hover| hover.path.as_str()) == Some(row.path.as_str()) {
                self.hover = None;
                self.hover_task = None;
                cx.notify();
            }
            return;
        }
        if !self.hover_preview_enabled()
            || row.is_dir
            || self.active_tab().is_some_and(|tab| tab.marquee.is_some())
            || self.modal.is_some()
            || self.menu.is_some()
            || self.quicklook.is_some()
        {
            return;
        }
        if self.hover.as_ref().map(|hover| hover.path.as_str()) == Some(row.path.as_str()) {
            return;
        }
        let resolved = {
            let Some(tab) = self.tab_by_id(tab_id) else {
                return;
            };
            let level = tab.level();
            level
                .archive
                .entry_by_path(&row.path)
                .cloned()
                .map(|entry| (level.archive.clone(), entry, level.password.clone()))
        };
        let Some((archive, entry, password)) = resolved else {
            return;
        };
        let password_needed = entry.encrypted && password.is_none();
        let generation = self
            .hover
            .as_ref()
            .map(|hover| hover.generation + 1)
            .unwrap_or(1);
        self.hover = Some(HoverPreview {
            path: row.path.clone(),
            pos: window.mouse_position(),
            payload: None,
            visible: false,
            loading: !password_needed,
            password_needed,
            generation,
        });
        let hover_path = row.path.clone();
        let cache_dir = self.cache_directory().join("preview");
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(320))
                .await;
            let visible = cx
                .update(|window, cx| {
                    this.update(cx, |this, cx| {
                        let Some(hover) = this.hover.as_mut().filter(|hover| {
                            hover.path == hover_path && hover.generation == generation
                        }) else {
                            return false;
                        };
                        if !window.is_window_hovered() {
                            this.hover = None;
                            return false;
                        }
                        hover.pos = window.mouse_position();
                        hover.visible = true;
                        cx.notify();
                        true
                    })
                })
                .is_ok_and(|result| result.unwrap_or(false));
            if !visible || password_needed {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    engine::preview_entry(
                        &archive,
                        &entry,
                        &cache_dir,
                        password.as_deref(),
                        48 * 1024,
                    )
                })
                .await;
            let _ = cx.update(|_, cx| {
                let _ =
                    this.update(cx, |this, cx| {
                        let Some(hover) = this.hover.as_mut().filter(|hover| {
                            hover.path == hover_path && hover.generation == generation
                        }) else {
                            return;
                        };
                        hover.loading = false;
                        match result {
                            Ok(payload) => hover.payload = Some(payload),
                            Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                                hover.password_needed = true;
                            }
                            Err(_) => {}
                        }
                        cx.notify();
                    });
            });
        });
        self.hover_task = Some(task);
        cx.notify();
    }

    pub(crate) fn toggle_preview_sidebar(&mut self, cx: &mut Context<Self>) {
        self.preview_sidebar_open = !self.preview_sidebar_open;
        let open = self.preview_sidebar_open;
        cx.notify();
        if open {
            return;
        }
        let this = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.preview_sidebar_open {
                    return;
                }
                this.sidebar_preview = None;
                this.sidebar_task = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps the right preview pane in sync with the single selected row.
    /// Runs on every render; reloads only when the target row changes.
    pub(crate) fn sync_sidebar_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.preview_sidebar_open || self.archive_window.is_none() {
            return;
        }
        let Some(tab) = self.active_tab() else {
            if self.sidebar_preview.take().is_some() {
                self.sidebar_task = None;
                cx.notify();
            }
            return;
        };
        let tab_id = tab.id;
        let desired = {
            let mut selection = tab.selection.iter();
            match (selection.next(), selection.next()) {
                (Some(path), None) => tab.visible.iter().find(|row| &row.path == path).cloned(),
                _ => None,
            }
        };
        if let (Some(preview), Some(row)) = (self.sidebar_preview.as_ref(), desired.as_ref())
            && preview.tab_id == tab_id
            && preview.row.path == row.path
        {
            return;
        }
        let Some(row) = desired else {
            if self.sidebar_preview.take().is_some() {
                self.sidebar_task = None;
                cx.notify();
            }
            return;
        };
        let level = tab.level();
        let Some(entry) = level.archive.entry_by_path(&row.path).cloned() else {
            return;
        };
        let archive = level.archive.clone();
        let password = level.password.clone();
        let password_needed = row.encrypted && password.is_none();
        let generation = self
            .sidebar_preview
            .as_ref()
            .map(|preview| preview.generation + 1)
            .unwrap_or(1);
        self.sidebar_preview = Some(SidebarPreview {
            tab_id,
            row: row.clone(),
            payload: None,
            loading: !row.is_dir && !password_needed,
            password_needed: !row.is_dir && password_needed,
            error: None,
            generation,
        });
        self.sidebar_task = None;
        if row.is_dir || password_needed {
            cx.notify();
            return;
        }
        let preview_path = row.path.clone();
        let cache_dir = self.cache_directory().join("preview");
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(140))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    engine::preview_entry(
                        &archive,
                        &entry,
                        &cache_dir,
                        password.as_deref(),
                        256 * 1024,
                    )
                })
                .await;
            let _ = cx.update(|_, cx| {
                let _ = this.update(cx, |this, cx| {
                    let Some(preview) = this.sidebar_preview.as_mut().filter(|preview| {
                        preview.generation == generation && preview.row.path == preview_path
                    }) else {
                        return;
                    };
                    preview.loading = false;
                    match result {
                        Ok(payload) => preview.payload = Some(payload),
                        Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                            preview.password_needed = true;
                        }
                        Err(error) => preview.error = Some(error.to_string()),
                    }
                    cx.notify();
                });
            });
        });
        self.sidebar_task = Some(task);
        cx.notify();
    }

    pub(crate) fn ensure_thumbnails(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.archive_window.as_ref() else {
            return;
        };
        if state.view_mode != ArchiveViewMode::Icons {
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let level = tab.level();
        let archive = level.archive.clone();
        let password = level.password.clone();
        let generation = *self.thumbnail_generation.get(&tab_id).unwrap_or(&0);
        let rows = tab.visible.clone();
        let mut jobs = Vec::new();
        for row in rows.iter() {
            if row.is_dir || !engine::is_image_path(&row.path) {
                continue;
            }
            let key = (tab_id, row.path.clone());
            if self.thumbnails.contains_key(&key) || self.thumbnail_jobs.contains(&key) {
                continue;
            }
            let Some(entry) = archive.entry_by_path(&row.path).cloned() else {
                continue;
            };
            if entry.size > THUMBNAIL_MAX_BYTES {
                self.thumbnails.insert(key, None);
                continue;
            }
            if entry.encrypted && password.is_none() {
                continue;
            }
            jobs.push((key, archive.clone(), entry, password.clone()));
            if jobs.len() >= THUMBNAIL_BATCH {
                break;
            }
        }
        if jobs.is_empty() {
            return;
        }
        for (key, _, _, _) in &jobs {
            self.thumbnail_jobs.insert(key.clone());
        }
        let cache_dir = self.cache_directory().join("preview");
        cx.spawn(async move |this, cx| {
            for (key, archive, entry, password) in jobs {
                let cache = cache_dir.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        engine::preview_entry(&archive, &entry, &cache, password.as_deref(), 1024)
                    })
                    .await;
                let thumbnail = match result {
                    Ok(PreviewPayload::Image { path }) => Some(path),
                    _ => None,
                };
                let _ = this.update(cx, |this, cx| {
                    if *this.thumbnail_generation.get(&key.0).unwrap_or(&0) != generation {
                        return;
                    }
                    this.thumbnail_jobs.remove(&key);
                    this.thumbnails.insert(key, thumbnail);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn thumbnail_for(&self, tab_id: u64, path: &str) -> Option<PathBuf> {
        self.thumbnails
            .get(&(tab_id, path.to_owned()))
            .cloned()
            .flatten()
    }

    pub(crate) fn invalidate_thumbnails(&mut self, tab_id: u64) {
        let generation = self.thumbnail_generation.entry(tab_id).or_insert(0);
        *generation = generation.wrapping_add(1);
        self.thumbnails.retain(|(id, _), _| *id != tab_id);
        self.thumbnail_jobs.retain(|(id, _)| *id != tab_id);
    }

    pub fn on_row_mouse_move(
        &mut self,
        position: Point<Pixels>,
        path: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(hover) = &mut self.hover
            && hover.path == path
        {
            hover.pos = position;
            cx.notify();
        }
    }

    pub fn open_quick_look(
        &mut self,
        tab_id: u64,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quicklook.is_some() || self.modal.is_some() {
            return;
        }
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        self.load_quick_look(tab_id, path, window, cx);
    }

    fn load_quick_look(
        &mut self,
        tab_id: u64,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let archive = tab.archive().clone();
        let Some(entry) = archive
            .entry_by_path(&path)
            .filter(|entry| !entry.is_dir)
            .cloned()
        else {
            return;
        };
        let password = tab.level().password.clone();
        let password_needed = entry.encrypted && password.is_none();
        let writable = tab.editable()
            && !entry.is_symlink
            && (!entry.encrypted || password.is_some())
            && archive
                .entries
                .iter()
                .filter(|other| other.path == path)
                .take(2)
                .count()
                == 1;
        self.quicklook = Some(QuickLookState {
            tab_id,
            archive: archive.clone(),
            entry: entry.clone(),
            payload: None,
            loading: !password_needed,
            password_needed,
            error: None,
            edit: None,
            saved: false,
            save_job: None,
            image_zoom: 1.0,
            image_rotation: 0,
            image_rotated: None,
            image_rotating: false,
            writable,
        });
        self.quicklook_task = None;
        self.menu = None;
        self.hover = None;
        self.hover_task = None;
        self.quicklook_focus.focus(window, cx);
        cx.notify();
        if password_needed {
            return;
        }
        let cache_dir = self.cache_directory().join("preview");
        // Do not seed the editor from a cached or shorter sidebar preview.
        self.quicklook_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    engine::preview_entry(
                        &archive,
                        &entry,
                        &cache_dir,
                        password.as_deref(),
                        engine::QUICK_LOOK_TEXT_LIMIT,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(quicklook) = &mut this.quicklook {
                    quicklook.loading = false;
                    match result {
                        Ok(payload) => quicklook.payload = Some(payload),
                        Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                            quicklook.password_needed = true;
                        }
                        Err(error) => quicklook.error = Some(error.to_string()),
                    }
                    cx.notify();
                }
            });
        }));
    }

    pub fn edit_quick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        if !quicklook.can_edit() || quicklook.edit.is_some() || self.has_jobs() {
            return;
        }
        let Some((content, _)) = quicklook.editable_text() else {
            return;
        };
        let input = cx.new(|cx| TextareaState::new(window, cx).default_value(content.to_owned()));
        let subscription = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let quicklook = self.quicklook.as_mut().unwrap();
        quicklook.saved = false;
        quicklook.edit = Some(QuickLookEdit {
            input,
            _subscription: subscription,
            saving: false,
            error: None,
        });
        self.focus_quick_look(window, cx);
        cx.notify();
    }

    pub fn save_quick_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        let Some(edit) = &quicklook.edit else { return };
        if self.modal.is_some() || self.has_jobs() || !quicklook.dirty(cx) {
            return;
        }
        let tab_id = quicklook.tab_id;
        if !self
            .tab_by_id(tab_id)
            .is_some_and(|tab| Arc::ptr_eq(tab.archive(), &quicklook.archive))
        {
            return;
        }
        let Some((original, encoding)) = quicklook.editable_text() else {
            return;
        };
        let draft = edit.input.read(cx).value();
        let saved = engine::preserve_line_endings(original, &draft).into_owned();
        let replacement = encoding.encode(&saved);
        if replacement.len() > engine::QUICK_LOOK_TEXT_LIMIT || saved.contains('\0') {
            if let Some(edit) = self.quicklook.as_mut().and_then(|q| q.edit.as_mut()) {
                edit.error =
                    Some(zipbox_i18n::tr("只能保存不超过 768 KB 且不含空字符的文本").into());
            }
            cx.notify();
            return;
        }
        let expected = encoding.encode(original);
        let archive = quicklook.archive.clone();
        let entry = quicklook.entry.clone();
        let password = self
            .tab_by_id(tab_id)
            .and_then(|tab| tab.level().password.clone());
        if archive.encrypted && password.is_none() {
            let level_index = self
                .tab_by_id(tab_id)
                .map(|tab| tab.stack.len().saturating_sub(1))
                .unwrap_or(0);
            self.show_password_modal(
                PasswordPurpose::Unlock {
                    tab_id,
                    level_index,
                    after: UnlockAfter::SaveQuickLook,
                },
                zipbox_i18n::tr("此压缩包已加密，请输入密码后保存"),
                window,
                cx,
            );
            return;
        }
        self.next_cache_id += 1;
        let backup_path = self
            .cache_directory()
            .join("undo")
            .join(format!("{tab_id}-{}.bak", self.next_cache_id));
        let backup_for_job = backup_path.clone();
        let backup_for_done = backup_path;
        let password_for_job = password;
        if let Some(edit) = self.quicklook.as_mut().and_then(|q| q.edit.as_mut()) {
            edit.saving = true;
            edit.error = None;
        }
        let job_id = self.run_exclusive_job(
            window,
            cx,
            zipbox_i18n::tr("正在保存到压缩包"),
            move |progress, cancel| {
                let mut report = |update| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                if let Some(parent) = backup_for_job.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&archive.physical_path, &backup_for_job)?;
                let reopened = engine::replace_entry(
                    &archive,
                    &entry,
                    &expected,
                    &replacement,
                    password_for_job.as_deref(),
                    &mut report,
                    &cancel,
                )?;
                Ok((reopened, saved, replacement.len() as u64))
            },
            move |this, result, window, cx| {
                let Some(quicklook) = &mut this.quicklook else {
                    return;
                };
                quicklook.save_job = None;
                match result {
                    Ok((archive, saved, size)) => {
                        let archive = Arc::new(archive);
                        let tab_id = quicklook.tab_id;
                        if let Some(entry) = archive.entry_by_path(&quicklook.entry.path) {
                            quicklook.entry = entry.clone();
                        }
                        quicklook.archive = archive.clone();
                        match quicklook.payload.as_mut() {
                            Some(PreviewPayload::Text { content, bytes, .. })
                            | Some(PreviewPayload::Markdown { content, bytes, .. }) => {
                                *content = saved;
                                *bytes = size;
                            }
                            _ => {}
                        }
                        quicklook.saved = true;
                        quicklook.edit = None;
                        if let Some(tab) = this.tab_by_id_mut(tab_id) {
                            tab.stack[0].archive = archive;
                            tab.undo_history.push(backup_for_done.clone());
                            while tab.undo_history.len() > MAX_UNDO_HISTORY {
                                let oldest = tab.undo_history.remove(0);
                                let _ = std::fs::remove_file(oldest);
                            }
                            tab.rebuild();
                        }
                    }
                    Err(error) => {
                        let _ = std::fs::remove_file(&backup_for_done);
                        if let Some(edit) = &mut quicklook.edit {
                            edit.saving = false;
                            edit.error = Some(zipbox_i18n::tf(
                                "保存未完成：{}",
                                &[&(error).to_string()[..]],
                            ));
                        }
                    }
                }
                this.focus_quick_look(window, cx);
            },
        );
        if job_id != 0
            && let Some(quicklook) = &mut self.quicklook
        {
            quicklook.save_job = Some(job_id);
        }
    }

    fn focus_quick_look(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.quicklook.as_ref().and_then(|q| q.edit.as_ref()) {
            edit.input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.quicklook_focus.focus(window, cx);
        }
    }

    pub fn leave_quick_look(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        if self.modal.is_some() || self.has_jobs() {
            return;
        }
        if quicklook.dirty(cx) {
            self.modal = Some(Modal::Confirm(ConfirmModal {
                title: zipbox_i18n::tr("放弃未保存的修改？").into(),
                message: zipbox_i18n::tr("放弃后，压缩包中的文件将保持原样。").into(),
                confirm_label: zipbox_i18n::tr("放弃修改").into(),
                danger: true,
                action: ConfirmAction::DiscardQuickLook { close },
            }));
            self.modal_focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.discard_quick_look_edit(close, window, cx);
    }

    fn discard_quick_look_edit(
        &mut self,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if close {
            self.quicklook = None;
            self.quicklook_task = None;
            self.list_focus.focus(window, cx);
            self.start_next_open(window, cx);
        } else if let Some(quicklook) = &mut self.quicklook {
            quicklook.edit = None;
            self.focus_quick_look(window, cx);
        }
        cx.notify();
    }

    fn watch_modal_input(input: &Entity<InputState>, cx: &mut Context<Self>) {
        cx.subscribe(input, |this, input, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            match &mut this.modal {
                Some(Modal::Password(modal)) if modal.input == input => modal.error = None,
                Some(Modal::Rename(modal)) if modal.input == input => modal.error = None,
                Some(Modal::NewFolder(modal)) if modal.input == input => modal.error = None,
                Some(Modal::BatchRename(modal))
                    if modal.find == input || modal.replace == input =>
                {
                    modal.error = None;
                }
                Some(Modal::Convert(modal))
                    if modal.password == input
                        || modal.volume_mib == input
                        || modal.source_password.as_ref() == Some(&input) =>
                {
                    modal.error = None;
                }
                Some(Modal::Extract(modal)) if modal.dest == input => {
                    if matches!(
                        modal.error,
                        Some(ExtractError::Destination | ExtractError::InsufficientSpace { .. })
                    ) {
                        modal.error = None;
                    }
                }
                Some(Modal::Extract(modal)) if modal.password.as_ref() == Some(&input) => {
                    if matches!(
                        modal.error,
                        Some(ExtractError::PasswordRequired | ExtractError::WrongPassword)
                    ) {
                        modal.error = None;
                    }
                }
                _ => return,
            }
            cx.notify();
        })
        .detach();
    }

    pub fn show_password_modal(
        &mut self,
        purpose: PasswordPurpose,
        message: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = new_input(cx, window, zipbox_i18n::tr("输入密码"), "", true);
        Self::watch_modal_input(&input, cx);
        let handle = input.read(cx).focus_handle(cx);
        self.modal = Some(Modal::Password(PasswordModal {
            purpose,
            input,
            message: message.into(),
            error: None,
        }));
        window.focus(&handle, cx);
        cx.notify();
    }

    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open_password = matches!(
            self.modal,
            Some(Modal::Password(PasswordModal {
                purpose: PasswordPurpose::OpenPath { .. },
                ..
            }))
        );
        self.modal = None;
        if was_open_password {
            self.set_archive_open_error(EngineError::PasswordRequired, cx);
            self.start_next_open(window, cx);
        }
        if self.quicklook.is_some() {
            self.focus_quick_look(window, cx);
        } else {
            self.list_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Password(modal)) = &self.modal else {
            return;
        };
        let password = modal.input.read(cx).value().to_string();
        if password.is_empty() {
            if let Some(Modal::Password(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("请输入密码").to_string());
            }
            cx.notify();
            return;
        }
        let purpose = match self.modal.take() {
            Some(Modal::Password(modal)) => modal.purpose,
            _ => return,
        };
        match purpose {
            PasswordPurpose::OpenPath { path } => {
                self.open_path_with_password(path, password, window, cx);
            }
            PasswordPurpose::Unlock {
                tab_id,
                level_index,
                after,
            } => {
                if let Some(tab) = self.tab_by_id_mut(tab_id) {
                    if let Some(level) = tab.stack.get_mut(level_index) {
                        level.password = Some(password);
                    }
                    tab.rebuild();
                }
                match after {
                    UnlockAfter::QuickLook(path) => self.load_quick_look(tab_id, path, window, cx),
                    UnlockAfter::OpenNested(path) => self.open_nested(tab_id, path, window, cx),
                    UnlockAfter::TestArchive => self.test_archive(tab_id, window, cx),
                    UnlockAfter::Edit { edits, dest, title } => {
                        self.start_edit_job(tab_id, edits, dest, title, window, cx)
                    }
                    UnlockAfter::SaveQuickLook => self.save_quick_look(window, cx),
                }
            }
            PasswordPurpose::OpenNestedFile {
                tab_id,
                parent_level,
                cache_path,
                display_name,
            } => {
                let display = display_name.clone();
                let tab_id_for_done = tab_id;
                let parent_level_for_done = parent_level;
                self.run_job(
                    window,
                    cx,
                    zipbox_i18n::tf("正在打开 {}", &[&(display).to_string()[..]]),
                    {
                        let cache_path = cache_path.clone();
                        let password = password.clone();
                        move |progress, cancel| {
                            let mut report = |update: ProgressUpdate| {
                                if let Ok(mut slot) = progress.lock() {
                                    *slot = update;
                                }
                            };
                            engine::open_archive(&cache_path, Some(&password), &mut report).map_err(
                                |error| {
                                    if cancel.load(Ordering::Relaxed) {
                                        EngineError::Cancelled
                                    } else {
                                        error
                                    }
                                },
                            )
                        }
                    },
                    {
                        let display_name = display_name.clone();
                        let password = password.clone();
                        let cache_path = cache_path.clone();
                        move |this, result, window, cx| match result {
                            Ok(archive) => {
                                this.push_nested_level(
                                    tab_id_for_done,
                                    archive,
                                    Some(password.clone()),
                                    window,
                                    cx,
                                );
                                this.show_toast(
                                    zipbox_i18n::tr("已进入内部压缩包"),
                                    ToastKind::Success,
                                    cx,
                                );
                            }
                            Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                                this.show_password_modal(
                                    PasswordPurpose::OpenNestedFile {
                                        tab_id: tab_id_for_done,
                                        parent_level: parent_level_for_done,
                                        cache_path: cache_path.clone(),
                                        display_name: display_name.clone(),
                                    },
                                    zipbox_i18n::tf(
                                        "“{}”已加密，请重试密码",
                                        &[&(display_name).to_string()[..]],
                                    ),
                                    window,
                                    cx,
                                );
                            }
                            Err(error) => {
                                this.show_toast(
                                    zipbox_i18n::tf(
                                        "打开内部压缩包失败：{}",
                                        &[&(error).to_string()[..]],
                                    ),
                                    ToastKind::Error,
                                    cx,
                                );
                            }
                        }
                    },
                );
            }
        }
    }

    fn open_path_with_password(
        &mut self,
        path: PathBuf,
        password: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let display = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| zipbox_i18n::tr("压缩包").to_string());
        let path_done = path.clone();
        let password_done = password.clone();
        self.run_job(
            window,
            cx,
            zipbox_i18n::tf("正在打开 {}", &[&(display).to_string()[..]]),
            {
                let password = password.clone();
                move |progress, cancel| {
                    let mut report = |update: ProgressUpdate| {
                        if let Ok(mut slot) = progress.lock() {
                            *slot = update;
                        }
                    };
                    engine::open_archive(&path, Some(&password), &mut report).map_err(|error| {
                        if cancel.load(Ordering::Relaxed) {
                            EngineError::Cancelled
                        } else {
                            error
                        }
                    })
                }
            },
            move |this, result, window, cx| match result {
                Ok(archive) => {
                    this.add_tab(archive, Some(password_done), window, cx);
                    this.continue_after_open(window, cx);
                }
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    this.show_password_modal(
                        PasswordPurpose::OpenPath { path: path_done },
                        zipbox_i18n::tr("此压缩包已加密。"),
                        window,
                        cx,
                    );
                    if let Some(Modal::Password(modal)) = &mut this.modal {
                        modal.error = Some(zipbox_i18n::tr("密码不正确，请重新输入。").to_owned());
                    }
                }
                Err(error) => {
                    this.set_archive_open_error(error, cx);
                    this.start_next_open(window, cx);
                }
            },
        );
    }

    pub fn open_nested(
        &mut self,
        tab_id: u64,
        entry_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let level_index = tab.stack.len() - 1;
        let level = tab.level();
        let archive = level.archive.clone();
        let Some(entry) = archive.entry_by_path(&entry_path).cloned() else {
            return;
        };
        if entry.is_dir || !entry.is_archive() {
            return;
        }
        if entry.encrypted && level.password.is_none() {
            let purpose = PasswordPurpose::Unlock {
                tab_id,
                level_index,
                after: UnlockAfter::OpenNested(entry_path),
            };
            self.show_password_modal(
                purpose,
                zipbox_i18n::tr("内部文件已加密，请输入密码"),
                window,
                cx,
            );
            return;
        }
        let archive = archive.clone();
        let entry = entry.clone();
        let password = level.password.clone();
        self.next_cache_id += 1;
        let nested_dir = self.cache_directory().join("nested").join(format!(
            "{}-{}",
            self.next_cache_id,
            cache_safe_name(entry.name())
        ));
        let target = nested_dir.join(cache_safe_name(entry.name()));
        let display_name = entry.name().to_string();
        let archive_clone = archive.clone();
        let entry_clone = entry.clone();
        let target_work = target.clone();
        let display_done = display_name.clone();
        let target_done = target.clone();
        self.run_job(
            window,
            cx,
            zipbox_i18n::tf("正在打开 {}", &[&(display_name).to_string()[..]]),
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                if let Some(parent) = target_work.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                engine::extract_entry_to(
                    &archive_clone,
                    &entry_clone,
                    &target_work,
                    password.as_deref(),
                )?;
                let opened = engine::open_archive(&target_work, None, &mut report);
                let _ = cancel;
                Ok((target_work, opened))
            },
            move |this, result, window, cx| match result {
                Ok((cache_path, opened)) => match opened {
                    Ok(archive) => {
                        this.push_nested_level(tab_id, archive, None, window, cx);
                        this.show_toast(
                            zipbox_i18n::tf("已进入 {}", &[&(display_done).to_string()[..]]),
                            ToastKind::Success,
                            cx,
                        );
                    }
                    Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                        this.show_password_modal(
                            PasswordPurpose::OpenNestedFile {
                                tab_id,
                                parent_level: level_index,
                                cache_path,
                                display_name: display_done.clone(),
                            },
                            zipbox_i18n::tf(
                                "“{}”已加密，请输入密码",
                                &[&(display_done).to_string()[..]],
                            ),
                            window,
                            cx,
                        );
                        let _ = target_done;
                    }
                    Err(error) => {
                        this.show_toast(
                            zipbox_i18n::tf("无法打开内部压缩包：{}", &[&(error).to_string()[..]]),
                            ToastKind::Error,
                            cx,
                        );
                    }
                },
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    this.show_password_modal(
                        PasswordPurpose::Unlock {
                            tab_id,
                            level_index,
                            after: UnlockAfter::OpenNested(entry_path.clone()),
                        },
                        zipbox_i18n::tr("密码不正确，请重新输入"),
                        window,
                        cx,
                    );
                }
                Err(error) => {
                    this.show_toast(
                        zipbox_i18n::tf("打开内部压缩包失败：{}", &[&(error).to_string()[..]]),
                        ToastKind::Error,
                        cx,
                    );
                }
            },
        );
    }

    fn push_nested_level(
        &mut self,
        tab_id: u64,
        archive: OpenedArchive,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        tab.stack.push(ArchiveLevel {
            archive: Arc::new(archive),
            password,
        });
        tab.current_dir = String::new();
        tab.clear_search();
        tab.back_stack.clear();
        tab.forward_stack.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.sync_search_input(window, cx);
        self.hover = None;
        cx.notify();
    }

    pub fn pop_nested_level(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if tab.stack.len() <= 1 {
            return;
        }
        tab.stack.pop();
        tab.current_dir = String::new();
        tab.clear_search();
        tab.back_stack.clear();
        tab.forward_stack.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        self.sync_search_input(window, cx);
        self.hover = None;
        cx.notify();
    }

    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            if let Some(handle) = menu.return_focus {
                window.focus(&handle, cx);
            } else {
                window.blur(cx);
            }
            cx.notify();
        }
    }

    pub fn move_selection(
        &mut self,
        delta: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let visible = tab.visible.clone();
        if visible.is_empty() {
            return;
        }
        let focus_path = tab
            .preview_path
            .clone()
            .or_else(|| tab.last_clicked.clone());
        let current = focus_path
            .as_ref()
            .and_then(|path| visible.iter().position(|row| &row.path == path));
        let target = match current {
            Some(index) => (index as isize + delta).clamp(0, visible.len() as isize - 1) as usize,
            None if delta < 0 => visible.len() - 1,
            None => 0,
        };
        self.apply_keyboard_selection(tab_id, target, extend, window, cx);
    }

    pub fn move_selection_edge(
        &mut self,
        to_end: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        if tab.visible.is_empty() {
            return;
        }
        let target = if to_end { tab.visible.len() - 1 } else { 0 };
        self.apply_keyboard_selection(tab_id, target, extend, window, cx);
    }

    fn apply_keyboard_selection(
        &mut self,
        tab_id: u64,
        target: usize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let columns = self.archive_grid_columns(window);
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        let Some(target_row) = tab.visible.get(target).cloned() else {
            return;
        };
        tab.marquee = None;
        if extend {
            let anchor = tab
                .last_clicked
                .as_ref()
                .and_then(|path| tab.visible.iter().position(|row| &row.path == path))
                .or_else(|| {
                    tab.preview_path
                        .as_ref()
                        .and_then(|path| tab.visible.iter().position(|row| &row.path == path))
                })
                .unwrap_or(target);
            if tab.last_clicked.is_none() {
                tab.last_clicked = Some(tab.visible[anchor].path.clone());
            }
            let (start, end) = if anchor <= target {
                (anchor, target)
            } else {
                (target, anchor)
            };
            tab.selection = Arc::new(
                tab.visible[start..=end]
                    .iter()
                    .map(|row| row.path.clone())
                    .collect(),
            );
        } else {
            let mut selection = BTreeSet::new();
            selection.insert(target_row.path.clone());
            tab.selection = Arc::new(selection);
            tab.last_clicked = Some(target_row.path.clone());
        }
        tab.preview_path = Some(target_row.path.clone());
        tab.scroll
            .scroll_to_item(target / columns, ScrollStrategy::Nearest);
        self.hover = None;
        self.hover_task = None;
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn open_selected_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let path = tab
            .preview_path
            .clone()
            .or_else(|| tab.last_clicked.clone())
            .or_else(|| tab.selection.iter().next().cloned());
        let Some(path) = path else {
            return;
        };
        let Some(row) = tab.visible.iter().find(|row| row.path == path).cloned() else {
            return;
        };
        self.activate_row(tab_id, row, window, cx);
    }

    pub fn go_parent_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        if !tab.current_dir.is_empty() {
            self.go_up(tab_id, window, cx);
        } else if tab.stack.len() > 1 {
            self.pop_nested_level(tab_id, window, cx);
        }
        self.list_focus.focus(window, cx);
    }

    pub fn delete_selected_entries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if tab.selection.is_empty() {
            return;
        }
        let tab_id = tab.id;
        let paths = tab.selected_paths();
        self.confirm_delete(tab_id, paths, window, cx);
    }

    pub fn close_top_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_picker.is_some() {
            self.close_file_picker(window, cx);
            return;
        }
        if let Some(tab) = self.active_tab_mut()
            && let Some(marquee) = tab.marquee.take()
        {
            tab.selection = marquee.initial_selection;
            tab.last_clicked = marquee.initial_anchor;
            tab.preview_path = marquee.initial_preview;
            cx.notify();
            return;
        }
        if self.quicklook.is_some() {
            return;
        }
        if self.modal.is_some() {
            self.close_modal(window, cx);
        } else if self.menu.is_some() {
            self.close_menu(window, cx);
        } else if self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            let value = self.search_input.read(cx).value().to_string();
            if value.is_empty() {
                self.list_focus.focus(window, cx);
            } else {
                self.search_input.update(cx, |state, cx| {
                    state.clean(window, cx);
                });
            }
        } else {
            self.hover = None;
            self.hover_task = None;
            cx.notify();
        }
    }
}

pub(crate) fn new_input(
    cx: &mut App,
    window: &mut Window,
    placeholder: &str,
    value: &str,
    masked: bool,
) -> Entity<InputState> {
    let entity = cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder.to_string());
        if masked {
            state = state.masked(true);
        }
        state
    });
    if !value.is_empty() {
        entity.update(cx, |state, cx| {
            state.set_value(value, window, cx);
        });
    }
    entity
}

fn compression_target(sources: &[PathBuf]) -> (PathBuf, String) {
    let source = &sources[0];
    let parent = source
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = if sources.len() == 1 {
        let name = if source.is_dir() {
            source.file_name()
        } else {
            source.file_stem()
        };
        name.map(|name| name.to_string_lossy().into_owned())
    } else {
        parent
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    (
        parent.to_path_buf(),
        name.unwrap_or_else(|| zipbox_i18n::tr("归档").to_string()),
    )
}

fn compression_filename(name: &str, format: engine::CreateFormat) -> Result<String, &'static str> {
    if name.is_empty()
        || name.ends_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    {
        return Err(zipbox_i18n::tr("请输入有效的压缩包名称"));
    }
    let extension = format.extension();
    if name
        .to_ascii_lowercase()
        .ends_with(&format!(".{extension}"))
    {
        Ok(name.to_string())
    } else {
        Ok(format!("{name}.{extension}"))
    }
}

fn compression_options(
    sources: Vec<PathBuf>,
    dest: PathBuf,
    format: engine::CreateFormat,
    level: engine::CompressionLevel,
    method: engine::ZipMethod,
    include_hidden: bool,
    exclude_junk: bool,
) -> engine::CreateOptions {
    engine::CreateOptions {
        sources,
        dest,
        format,
        level,
        zip_method: method,
        password: None,
        split_bytes: None,
        include_hidden,
        exclude_junk,
    }
}

impl EventEmitter<()> for ZipBoxApp {}

impl Drop for ZipBoxApp {
    fn drop(&mut self) {
        for job in &self.jobs {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette(cx);
        h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(10.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(palette.border)
            .text_sm()
            .text_color(palette.text)
            .child(
                Icon::new(if self.is_dir {
                    gpui_kit::assets::IconName::Folder
                } else {
                    gpui_kit::assets::IconName::File
                })
                .size(px(16.))
                .text_color(palette.accent),
            )
            .child(self.label.clone())
            .when(self.count > 1, |this| {
                this.child(
                    div()
                        .px_1p5()
                        .rounded(px(5.))
                        .bg(palette.selected)
                        .text_xs()
                        .child(format!("{}", self.count)),
                )
            })
    }
}

impl DragGhost {
    fn palette(&self, cx: &App) -> Palette {
        Palette::new(cx.theme().mode.is_dark())
    }
}

impl ZipBoxApp {
    pub fn open_extract_dialog(
        &mut self,
        tab_id: u64,
        selected_override: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_extract_dialog_at(
            tab_id,
            selected_override,
            ShellExtraction::InFolder,
            window,
            cx,
        );
    }

    fn open_extract_dialog_at(
        &mut self,
        tab_id: u64,
        selected_override: Option<Vec<String>>,
        action: ShellExtraction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let level_index = tab.stack.len() - 1;
        let archive = tab.archive().clone();
        let selected = selected_override.unwrap_or_else(|| tab.selected_paths());
        let scope_selected = !selected.is_empty();
        let base_path = tab
            .stack
            .first()
            .map(|level| level.archive.display_path.clone())
            .unwrap_or_else(|| archive.display_path.clone());
        let parent = base_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let dest_value = match action {
            ShellExtraction::Here => parent.to_path_buf(),
            ShellExtraction::InFolder => unique_dir(&parent.join(archive_stem(&base_path))),
        };
        let dest = new_input(
            cx,
            window,
            zipbox_i18n::tr("解压到"),
            &dest_value.to_string_lossy(),
            false,
        );
        let password = if archive.encrypted {
            Some(new_input(
                cx,
                window,
                zipbox_i18n::tr("压缩包密码"),
                tab.level().password.as_deref().unwrap_or(""),
                true,
            ))
        } else {
            None
        };
        Self::watch_modal_input(&dest, cx);
        if let Some(input) = &password {
            Self::watch_modal_input(input, cx);
        }
        self.modal = Some(Modal::Extract(ExtractModal {
            tab_id,
            level_index,
            dest,
            password,
            scope_selected,
            selected,
            overwrite: overwrite_from_settings(self.settings.extract_overwrite),
            open_after: self.settings.extract_open_after,
            error: None,
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn pick_extract_dest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Extract(modal)) = &self.modal else {
            return;
        };
        let current = modal.dest.read(cx).value().to_string();
        let directory = Path::new(&current)
            .parent()
            .map(|path| path.to_path_buf())
            .filter(|path| path.is_dir())
            .or_else(|| {
                let path = PathBuf::from(current.trim());
                path.is_dir().then_some(path)
            })
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        self.open_file_picker(
            FilePickerPurpose::ExtractDestination,
            directory,
            None,
            window,
            cx,
        );
    }

    pub fn submit_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_exclusive_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(Modal::Extract(modal)) = &self.modal else {
            return;
        };
        let dest_text = modal.dest.read(cx).value().trim().to_string();
        let dest = PathBuf::from(&dest_text);
        if dest_text.is_empty() || dest.is_file() {
            modal.dest.read(cx).focus_handle(cx).focus(window, cx);
            if let Some(Modal::Extract(modal)) = &mut self.modal {
                modal.error = Some(ExtractError::Destination);
            }
            cx.notify();
            return;
        }
        let tab_id = modal.tab_id;
        let level_index = modal.level_index;
        let selected = modal.selected.clone();
        let scope_selected = modal.scope_selected;
        let overwrite = modal.overwrite;
        let open_after = modal.open_after;
        let password = modal
            .password
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .filter(|value| !value.is_empty());
        let Some(tab) = self.tab_by_id(tab_id) else {
            self.modal = None;
            cx.notify();
            return;
        };
        let level = tab.stack.get(level_index);
        let Some(level) = level else {
            self.modal = None;
            cx.notify();
            return;
        };
        let archive = level.archive.clone();
        let password = password.or_else(|| level.password.clone());
        if archive.encrypted && password.is_none() {
            if let Some(input) = &modal.password {
                input.read(cx).focus_handle(cx).focus(window, cx);
            }
            if let Some(Modal::Extract(modal)) = &mut self.modal {
                modal.error = Some(ExtractError::PasswordRequired);
            }
            cx.notify();
            return;
        }
        let required = if scope_selected {
            selection_unpacked_size(&archive, &selected)
        } else {
            archive.total_size
        };
        let selection = if scope_selected { Some(selected) } else { None };
        if let Ok(available) = fs2::available_space(existing_ancestor(&dest))
            && available < required
        {
            if let Some(Modal::Extract(modal)) = &mut self.modal {
                modal.error = Some(ExtractError::InsufficientSpace {
                    needed: required,
                    available,
                });
            }
            cx.notify();
            return;
        }
        self.settings = Settings::load();
        self.settings.extract_overwrite = overwrite_to_settings(overwrite);
        self.settings.extract_open_after = open_after;
        self.settings.save();
        let extract_form = self.modal.take();
        if self.quicklook.is_some() {
            self.focus_quick_look(window, cx);
        }
        let dest_for_done = dest.clone();
        let password_for_done = password.clone();
        self.run_job(
            window,
            cx,
            zipbox_i18n::tr("正在解压"),
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                engine::extract_archive(
                    &archive,
                    &dest,
                    selection.as_deref(),
                    overwrite,
                    password.as_deref(),
                    &mut report,
                    &cancel,
                )
            },
            move |this, result, window, cx| match result {
                Ok(report) => {
                    if let Some(password) = &password_for_done
                        && let Some(tab) = this.tab_by_id_mut(tab_id)
                        && let Some(level) = tab.stack.get_mut(level_index)
                    {
                        level.password = Some(password.clone());
                    }
                    let mut message =
                        zipbox_i18n::tf("已解压 {} 个文件", &[&(report.files).to_string()[..]]);
                    if !report.warnings.is_empty() {
                        message.push_str(&zipbox_i18n::tf(
                            "，{} 条提示",
                            &[&(report.warnings.len()).to_string()[..]],
                        ));
                    }
                    this.show_toast(message, ToastKind::Success, cx);
                    if open_after {
                        platform::open_in_file_manager(&dest_for_done);
                    }
                }
                Err(EngineError::Cancelled) => {}
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    if let Some(tab) = this.tab_by_id_mut(tab_id)
                        && let Some(level) = tab.stack.get_mut(level_index)
                    {
                        level.password = None;
                    }
                    if this.modal.is_none()
                        && let Some(Modal::Extract(mut form)) = extract_form
                    {
                        let input = form.password.get_or_insert_with(|| {
                            let input =
                                new_input(cx, window, zipbox_i18n::tr("压缩包密码"), "", true);
                            Self::watch_modal_input(&input, cx);
                            input
                        });
                        input.update(cx, |state, cx| state.set_value("", window, cx));
                        let focus = input.read(cx).focus_handle(cx);
                        form.error = Some(ExtractError::WrongPassword);
                        this.modal = Some(Modal::Extract(form));
                        focus.focus(window, cx);
                    } else {
                        this.show_toast(
                            zipbox_i18n::tr("密码不正确，请重试"),
                            ToastKind::Error,
                            cx,
                        );
                    }
                }
                Err(error) => this.show_toast(
                    zipbox_i18n::tf("解压失败：{}", &[&(error).to_string()[..]]),
                    ToastKind::Error,
                    cx,
                ),
            },
        );
    }

    pub fn add_files_to_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let tab_id = tab.id;
        let start = tab
            .archive()
            .display_path
            .parent()
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        self.open_file_picker(
            FilePickerPurpose::AddFiles { tab_id },
            start,
            None,
            window,
            cx,
        );
    }

    pub(crate) fn add_files_with_paths(
        &mut self,
        tab_id: u64,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let dest = tab.archive().display_path.clone();
        let edits = ZipEdits {
            add_sources: paths,
            add_prefix: tab.current_dir.clone(),
            ..Default::default()
        };
        self.start_edit_job(
            tab_id,
            edits,
            dest,
            zipbox_i18n::tr("正在添加文件"),
            window,
            cx,
        );
    }

    pub(crate) fn can_accept_file_drop(&self) -> bool {
        self.archive_window.is_some()
            && !self.has_jobs()
            && self.modal.is_none()
            && self.quicklook.is_none()
            && self.file_picker.is_none()
    }

    pub(crate) fn set_file_drop_hover(&mut self, count: Option<usize>, cx: &mut Context<Self>) {
        if self.file_drop_count == count {
            return;
        }
        self.file_drop_count = count;
        if count.is_some() {
            self.hover = None;
            self.hover_task = None;
        }
        cx.notify();
    }

    pub(crate) fn drop_files_into_archive(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_drop_count = None;
        if self.modal.is_some() || self.quicklook.is_some() || self.file_picker.is_some() {
            cx.notify();
            return;
        }
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(tab) = self.active_tab() else {
            self.show_toast(
                zipbox_i18n::tr("没有可添加文件的压缩包"),
                ToastKind::Warning,
                cx,
            );
            return;
        };
        let tab_id = tab.id;
        let editable = tab.editable();
        let current_dir = tab.current_dir.clone();
        let archive_path = tab.archive().display_path.clone();
        if !editable {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let total = paths.len();
        let sources = filter_self_drop_sources(paths, &archive_path);
        if sources.is_empty() {
            self.show_toast(
                zipbox_i18n::tr("不能将压缩包自身或所在文件夹添加到压缩包"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let destination = if current_dir.is_empty() {
            zipbox_i18n::tr("根目录").to_string()
        } else {
            format!("“{current_dir}”")
        };
        let ignored = total.saturating_sub(sources.len());
        let note = if ignored > 0 {
            zipbox_i18n::tr("，已忽略压缩包自身或所在文件夹")
        } else {
            ""
        };
        self.show_toast(
            zipbox_i18n::tf(
                "正在向 {} 添加 {} 个来源{}",
                &[
                    &(destination).to_string()[..],
                    &(sources.len()).to_string()[..],
                    &(note).to_string()[..],
                ],
            ),
            ToastKind::Info,
            cx,
        );
        self.add_files_with_paths(tab_id, sources, window, cx);
    }

    fn start_edit_job(
        &mut self,
        tab_id: u64,
        edits: ZipEdits,
        dest: PathBuf,
        title: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let archive = tab.archive().clone();
        let password = tab.level().password.clone();
        if archive.encrypted && password.is_none() {
            let level_index = tab.stack.len().saturating_sub(1);
            self.show_password_modal(
                PasswordPurpose::Unlock {
                    tab_id,
                    level_index,
                    after: UnlockAfter::Edit { edits, dest, title },
                },
                zipbox_i18n::tr("此压缩包已加密，请输入密码后编辑"),
                window,
                cx,
            );
            return;
        }
        self.next_cache_id += 1;
        let extension = match archive.format {
            ArchiveFormat::SevenZ => "7z",
            _ => "zip",
        };
        let backup_path = (archive.physical_path == dest).then(|| {
            self.cache_directory()
                .join("undo")
                .join(format!("{tab_id}-{}.{extension}", self.next_cache_id))
        });
        let backup_for_job = backup_path.clone();
        let backup_for_done = backup_path;
        let password_for_job = password.clone();
        let password_for_done = password;
        self.run_exclusive_job(
            window,
            cx,
            title,
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                if let Some(backup) = &backup_for_job {
                    if let Some(parent) = backup.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::copy(&archive.physical_path, backup)?;
                }
                let result = engine::save_edits(
                    &archive,
                    &edits,
                    &dest,
                    password_for_job.as_deref(),
                    &mut report,
                    &cancel,
                )?;
                let mut reopen = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                let opened = engine::open_archive(&dest, password_for_job.as_deref(), &mut reopen)?;
                Ok((result, opened))
            },
            move |this, result, window, cx| match result {
                Ok((edit, opened)) => {
                    if let Some(tab) = this.tab_by_id_mut(tab_id) {
                        if let Some(backup) = backup_for_done {
                            tab.undo_history.push(backup);
                            while tab.undo_history.len() > MAX_UNDO_HISTORY {
                                let oldest = tab.undo_history.remove(0);
                                let _ = std::fs::remove_file(oldest);
                            }
                        } else {
                            for previous in tab.undo_history.drain(..) {
                                let _ = std::fs::remove_file(previous);
                            }
                        }
                    }
                    let preferred_dir = this
                        .tab_by_id(tab_id)
                        .map(|tab| tab.current_dir.clone())
                        .unwrap_or_default();
                    let new_dir = if preferred_dir.is_empty()
                        || opened
                            .entries
                            .iter()
                            .any(|entry| entry.path.starts_with(&format!("{preferred_dir}/")))
                    {
                        preferred_dir
                    } else {
                        initial_dir(&opened)
                    };
                    if let Some(state) = &mut this.archive_window {
                        state.source_name = opened.display_name.clone();
                        window.set_window_title(&state.source_name);
                    }
                    if let Some(tab) = this.tab_by_id_mut(tab_id) {
                        tab.stack = vec![ArchiveLevel {
                            archive: Arc::new(opened),
                            password: password_for_done,
                        }];
                        tab.current_dir = new_dir;
                        tab.selection = Arc::new(BTreeSet::new());
                        tab.last_clicked = None;
                        tab.preview_path = None;
                        tab.rebuild();
                        tab.scroll.set_offset(Default::default());
                    }
                    this.hover = None;
                    this.invalidate_thumbnails(tab_id);
                    this.sync_search_input(window, cx);
                    let mut message = zipbox_i18n::tf(
                        "已保存到 {}：添加 {} 个，删除 {} 个，重命名 {} 个",
                        &[
                            &(edit
                                .path
                                .file_name()
                                .map(|name| name.to_string_lossy().to_string())
                                .unwrap_or_else(|| zipbox_i18n::tr("压缩包").to_string()))
                            .to_string()[..],
                            &(edit.added).to_string()[..],
                            &(edit.removed).to_string()[..],
                            &(edit.renamed).to_string()[..],
                        ],
                    );
                    if edit.created > 0 {
                        message.push_str(&zipbox_i18n::tf(
                            "，新建文件夹 {} 个",
                            &[&(edit.created).to_string()[..]],
                        ));
                    }
                    if edit.copied > 0 {
                        message.push_str(&zipbox_i18n::tf(
                            "，复制 {} 项",
                            &[&(edit.copied).to_string()[..]],
                        ));
                    }
                    if !edit.warnings.is_empty() {
                        message.push_str(&zipbox_i18n::tf(
                            "，{} 条提示",
                            &[&(edit.warnings.len()).to_string()[..]],
                        ));
                    }
                    let _ = edit.files;
                    this.show_toast(message, ToastKind::Success, cx);
                    cx.notify();
                }
                Err(EngineError::Cancelled) => {
                    if let Some(backup) = &backup_for_done {
                        let _ = std::fs::remove_file(backup);
                    }
                }
                Err(error) => {
                    if let Some(backup) = &backup_for_done {
                        let _ = std::fs::remove_file(backup);
                    }
                    this.show_toast(
                        zipbox_i18n::tf("保存压缩包失败：{}", &[&(error).to_string()[..]]),
                        ToastKind::Error,
                        cx,
                    )
                }
            },
        );
    }

    pub fn confirm_delete(
        &mut self,
        tab_id: u64,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        if paths.is_empty() {
            return;
        }
        let affected = tab
            .archive()
            .entries
            .iter()
            .filter(|entry| {
                paths
                    .iter()
                    .any(|path| entry.path == *path || entry.path.starts_with(&format!("{path}/")))
            })
            .count()
            .max(paths.len());
        self.modal = Some(Modal::Confirm(ConfirmModal {
            title: zipbox_i18n::tr("删除条目").to_string(),
            message: zipbox_i18n::tf(
                "将从压缩包中删除 {} 个条目（文件夹会连带其内容）。此操作会立即写入压缩包。",
                &[&(affected).to_string()[..]],
            ),
            confirm_label: zipbox_i18n::tr("删除").to_string(),
            danger: true,
            action: ConfirmAction::DeleteEntries { tab_id, paths },
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn submit_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(Modal::Confirm(modal)) = self.modal.take() else {
            return;
        };
        match modal.action {
            ConfirmAction::DeleteEntries { tab_id, paths } => {
                let Some(tab) = self.tab_by_id(tab_id) else {
                    return;
                };
                let dest = tab.archive().display_path.clone();
                let edits = ZipEdits {
                    removals: paths,
                    ..Default::default()
                };
                self.start_edit_job(
                    tab_id,
                    edits,
                    dest,
                    zipbox_i18n::tr("正在删除条目"),
                    window,
                    cx,
                );
            }
            ConfirmAction::DiscardQuickLook { close } => {
                self.discard_quick_look_edit(close, window, cx);
            }
        }
        cx.notify();
    }

    pub fn open_rename_dialog(
        &mut self,
        tab_id: u64,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(entry) = tab.archive().entry_by_path(&path) else {
            return;
        };
        let name = entry.name().to_string();
        let is_dir = entry.is_dir;
        let input = new_input(cx, window, zipbox_i18n::tr("新名称"), &name, false);
        Self::watch_modal_input(&input, cx);
        let handle = input.read(cx).focus_handle(cx);
        self.modal = Some(Modal::Rename(RenameModal {
            tab_id,
            old_path: path,
            is_dir,
            input,
            error: None,
        }));
        window.focus(&handle, cx);
        cx.notify();
    }

    pub fn submit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(Modal::Rename(modal)) = &self.modal else {
            return;
        };
        let new_name = modal.input.read(cx).value().trim().to_string();
        if new_name.is_empty() || new_name == "." || new_name == ".." {
            if let Some(Modal::Rename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("请输入有效名称").to_string());
            }
            cx.notify();
            return;
        }
        if new_name.contains('/') || new_name.contains('\\') {
            if let Some(Modal::Rename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("名称不能包含斜杠").to_string());
            }
            cx.notify();
            return;
        }
        let tab_id = modal.tab_id;
        let old_path = modal.old_path.clone();
        let is_dir = modal.is_dir;
        let old_parent = old_path
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string())
            .unwrap_or_default();
        let new_path = if old_parent.is_empty() {
            new_name
        } else {
            format!("{old_parent}/{new_name}")
        };
        let Some(tab) = self.tab_by_id(tab_id) else {
            self.modal = None;
            return;
        };
        let entries = &tab.archive().entries;
        let is_affected = |path: &str| {
            if is_dir {
                path == old_path || path.starts_with(&format!("{old_path}/"))
            } else {
                path == old_path
            }
        };
        let new_prefix = format!("{new_path}/");
        let collision = entries.iter().any(|entry| {
            !is_affected(&entry.path)
                && (entry.path == new_path || entry.path.starts_with(&new_prefix))
        });
        if collision {
            if let Some(Modal::Rename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("同名条目已存在").to_string());
            }
            cx.notify();
            return;
        }
        let mut renames = Vec::new();
        if is_dir {
            let prefix = format!("{old_path}/");
            for entry in entries {
                if entry.path == old_path {
                    renames.push((entry.path.clone(), new_path.clone()));
                } else if let Some(rest) = entry.path.strip_prefix(&prefix) {
                    renames.push((entry.path.clone(), format!("{new_path}/{rest}")));
                }
            }
        } else {
            renames.push((old_path, new_path));
        }
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if renames.is_empty() {
            if let Some(Modal::Rename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("找不到要重命名的条目").to_string());
            }
            cx.notify();
            return;
        }
        let dest = tab.archive().display_path.clone();
        let edits = ZipEdits {
            renames,
            ..Default::default()
        };
        self.modal = None;
        self.start_edit_job(
            tab_id,
            edits,
            dest,
            zipbox_i18n::tr("正在重命名"),
            window,
            cx,
        );
    }

    pub fn rename_selected_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let editable = tab.editable();
        let path = if tab.selection.len() == 1 {
            tab.selection.iter().next().cloned()
        } else {
            tab.preview_path.clone()
        };
        let has_entry = path
            .as_deref()
            .is_some_and(|path| tab.archive().entry_by_path(path).is_some());
        if !editable {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(path) = path.filter(|_| has_entry) else {
            self.show_toast(zipbox_i18n::tr("请选择一个条目重命名"), ToastKind::Info, cx);
            return;
        };
        self.open_rename_dialog(tab_id, path, window, cx);
    }

    pub fn undo_edit_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        self.undo_last_edit(tab_id, window, cx);
    }

    pub fn new_folder_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        self.open_new_folder_dialog(tab_id, window, cx);
    }

    pub fn open_new_folder_dialog(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let input = new_input(cx, window, zipbox_i18n::tr("新建文件夹名称"), "", false);
        Self::watch_modal_input(&input, cx);
        self.modal = Some(Modal::NewFolder(NewFolderModal {
            tab_id,
            input,
            error: None,
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn submit_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(Modal::NewFolder(modal)) = &self.modal else {
            return;
        };
        let name = modal.input.read(cx).value().trim().to_string();
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
        {
            if let Some(Modal::NewFolder(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("请输入有效的文件夹名称").to_string());
            }
            cx.notify();
            return;
        }
        let tab_id = modal.tab_id;
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let current_dir = tab.current_dir.clone();
        let path = join_archive_path(&current_dir, &name);
        if archive_path_taken(tab.archive(), &path) {
            if let Some(Modal::NewFolder(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("同名文件夹已存在").to_string());
            }
            cx.notify();
            return;
        }
        let dest = tab.archive().display_path.clone();
        self.modal = None;
        self.start_edit_job(
            tab_id,
            ZipEdits {
                new_dirs: vec![path],
                ..Default::default()
            },
            dest,
            zipbox_i18n::tr("正在新建文件夹"),
            window,
            cx,
        );
    }

    pub fn open_batch_rename_dialog(
        &mut self,
        tab_id: u64,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let paths = top_level_archive_paths(&paths);
        if paths.len() < 2 {
            self.show_toast(
                zipbox_i18n::tr("请选择至少两个条目后再批量重命名"),
                ToastKind::Info,
                cx,
            );
            return;
        }
        let find = new_input(cx, window, zipbox_i18n::tr("查找"), "", false);
        let replace = new_input(
            cx,
            window,
            zipbox_i18n::tr("替换为（留空则删除）"),
            "",
            false,
        );
        Self::watch_modal_input(&find, cx);
        Self::watch_modal_input(&replace, cx);
        self.modal = Some(Modal::BatchRename(BatchRenameModal {
            tab_id,
            paths,
            find,
            replace,
            error: None,
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn submit_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(Modal::BatchRename(modal)) = &self.modal else {
            return;
        };
        let find = modal.find.read(cx).value().to_string();
        let replace = modal.replace.read(cx).value().to_string();
        if find.is_empty() {
            if let Some(Modal::BatchRename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("请输入要查找的文字").to_string());
            }
            cx.notify();
            return;
        }
        if find == replace {
            if let Some(Modal::BatchRename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("查找和替换内容相同").to_string());
            }
            cx.notify();
            return;
        }
        let tab_id = modal.tab_id;
        let paths = top_level_archive_paths(&modal.paths);
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let entries = tab.archive().entries.clone();
        let is_affected = |path: &str| {
            paths
                .iter()
                .any(|root| path == root || path.starts_with(&format!("{root}/")))
        };
        let mut taken = entries
            .iter()
            .filter(|entry| !is_affected(&entry.path))
            .map(|entry| entry.path.clone())
            .collect::<BTreeSet<_>>();
        let mut renames = Vec::new();
        for root in &paths {
            let old_name = root.rsplit('/').next().unwrap_or(root);
            let new_name = old_name.replace(&find, &replace);
            if new_name == old_name {
                continue;
            }
            if new_name.is_empty()
                || new_name == "."
                || new_name == ".."
                || new_name.contains('/')
                || new_name.contains('\\')
            {
                if let Some(Modal::BatchRename(modal)) = &mut self.modal {
                    modal.error = Some(zipbox_i18n::tf(
                        "“{}”替换后的名称无效",
                        &[&(old_name).to_string()[..]],
                    ));
                }
                cx.notify();
                return;
            }
            let parent = root.rsplit_once('/').map_or("", |(parent, _)| parent);
            let new_root = join_archive_path(parent, &new_name);
            let mut root_renames = Vec::new();
            for entry in &entries {
                let target = if entry.path == *root {
                    new_root.clone()
                } else if let Some(rest) = entry.path.strip_prefix(&format!("{root}/")) {
                    format!("{new_root}/{rest}")
                } else {
                    continue;
                };
                if taken.contains(&target) {
                    if let Some(Modal::BatchRename(modal)) = &mut self.modal {
                        modal.error = Some(zipbox_i18n::tf(
                            "目标名称已存在：{}",
                            &[&(target).to_string()[..]],
                        ));
                    }
                    cx.notify();
                    return;
                }
                taken.insert(target.clone());
                root_renames.push((entry.path.clone(), target));
            }
            renames.extend(root_renames);
        }
        if renames.is_empty() {
            if let Some(Modal::BatchRename(modal)) = &mut self.modal {
                modal.error = Some(zipbox_i18n::tr("没有条目匹配查找内容").to_string());
            }
            cx.notify();
            return;
        }
        let dest = tab.archive().display_path.clone();
        self.modal = None;
        self.start_edit_job(
            tab_id,
            ZipEdits {
                renames,
                ..Default::default()
            },
            dest,
            zipbox_i18n::tr("正在批量重命名"),
            window,
            cx,
        );
    }

    fn take_menu_paths(&mut self) -> Option<(u64, Vec<String>)> {
        let menu = self.menu.take()?;
        let tab = self.active_tab()?;
        let tab_id = tab.id;
        let paths = match menu.kind {
            MenuKind::Row => {
                if let Some(path) = menu.target_path {
                    if tab.selection.contains(&path) {
                        tab.selected_paths()
                    } else {
                        vec![path]
                    }
                } else {
                    Vec::new()
                }
            }
            _ => tab.selected_paths(),
        };
        (!paths.is_empty()).then_some((tab_id, paths))
    }

    pub fn menu_copy_to_current_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, paths)) = self.take_menu_paths() else {
            return;
        };
        self.copy_paths_to_current_dir(tab_id, paths, window, cx);
    }

    pub fn menu_move_to_current_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, paths)) = self.take_menu_paths() else {
            return;
        };
        self.move_paths_to_current_dir(tab_id, paths, window, cx);
    }

    pub fn menu_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, paths)) = self.take_menu_paths() else {
            return;
        };
        self.open_batch_rename_dialog(tab_id, paths, window, cx);
    }

    pub fn menu_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(tab_id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        self.open_new_folder_dialog(tab_id, window, cx);
    }

    pub fn menu_undo_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(tab_id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        self.undo_last_edit(tab_id, window, cx);
    }

    fn undo_last_edit(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(backup) = self
            .tab_by_id_mut(tab_id)
            .and_then(|tab| tab.undo_history.pop())
        else {
            self.show_toast(zipbox_i18n::tr("没有可撤销的编辑"), ToastKind::Info, cx);
            return;
        };
        if !backup.is_file() {
            self.show_toast(zipbox_i18n::tr("编辑备份已失效"), ToastKind::Warning, cx);
            cx.notify();
            return;
        }
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let dest = tab.archive().display_path.clone();
        let password = tab.level().password.clone();
        let backup_for_job = backup.clone();
        let backup_for_done = backup;
        let password_for_job = password.clone();
        let password_for_done = password;
        self.run_exclusive_job(
            window,
            cx,
            zipbox_i18n::tr("正在撤销编辑"),
            move |progress, cancel| {
                if cancel.load(Ordering::Relaxed) {
                    return Err(EngineError::Cancelled);
                }
                let parent = dest
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let permissions = dest.metadata().ok().map(|meta| meta.permissions());
                let temp = tempfile::Builder::new()
                    .prefix(".zipbox-undo-")
                    .tempfile_in(parent)
                    .map_err(|error| {
                        EngineError::message(zipbox_i18n::tf(
                            "无法创建撤销文件：{}",
                            &[&(error).to_string()[..]],
                        ))
                    })?;
                std::fs::copy(&backup_for_job, temp.path())?;
                temp.as_file().sync_all().ok();
                if cancel.load(Ordering::Relaxed) {
                    return Err(EngineError::Cancelled);
                }
                temp.persist(&dest)
                    .map_err(|error| EngineError::Io(error.error))?;
                if let Some(permissions) = permissions {
                    let _ = std::fs::set_permissions(&dest, permissions);
                }
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                engine::open_archive(&dest, password_for_job.as_deref(), &mut report)
            },
            move |this, result, window, cx| match result {
                Ok(opened) => {
                    let preferred_dir = this
                        .tab_by_id(tab_id)
                        .map(|tab| tab.current_dir.clone())
                        .unwrap_or_default();
                    let new_dir = if preferred_dir.is_empty()
                        || opened
                            .entries
                            .iter()
                            .any(|entry| entry.path.starts_with(&format!("{preferred_dir}/")))
                    {
                        preferred_dir
                    } else {
                        initial_dir(&opened)
                    };
                    if let Some(state) = &mut this.archive_window {
                        state.source_name = opened.display_name.clone();
                        window.set_window_title(&state.source_name);
                    }
                    let remaining = if let Some(tab) = this.tab_by_id_mut(tab_id) {
                        tab.stack = vec![ArchiveLevel {
                            archive: Arc::new(opened),
                            password: password_for_done,
                        }];
                        tab.current_dir = new_dir;
                        tab.selection = Arc::new(BTreeSet::new());
                        tab.last_clicked = None;
                        tab.preview_path = None;
                        tab.rebuild();
                        tab.scroll.set_offset(Default::default());
                        tab.undo_history.len()
                    } else {
                        0
                    };
                    let _ = std::fs::remove_file(&backup_for_done);
                    this.hover = None;
                    this.invalidate_thumbnails(tab_id);
                    this.sync_search_input(window, cx);
                    let message = if remaining > 0 {
                        zipbox_i18n::tf(
                            "已撤销编辑（还可撤销 {} 次）",
                            &[&(remaining).to_string()[..]],
                        )
                    } else {
                        zipbox_i18n::tr("已撤销上次编辑").to_string()
                    };
                    this.show_toast(message, ToastKind::Success, cx);
                    cx.notify();
                }
                Err(error) => {
                    if backup_for_done.is_file()
                        && let Some(tab) = this.tab_by_id_mut(tab_id)
                    {
                        tab.undo_history.push(backup_for_done.clone());
                    }
                    if !matches!(error, EngineError::Cancelled) {
                        this.show_toast(
                            zipbox_i18n::tf("撤销失败：{}", &[&(error).to_string()[..]]),
                            ToastKind::Error,
                            cx,
                        );
                    }
                }
            },
        );
    }

    fn copy_paths_to_current_dir(
        &mut self,
        tab_id: u64,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let archive = tab.archive().clone();
        let target_dir = tab.current_dir.clone();
        let roots = top_level_archive_paths(&paths);
        let mut copies = Vec::new();
        let mut reserved = BTreeSet::new();
        for root in roots {
            if target_dir == root || target_dir.starts_with(&format!("{root}/")) {
                self.show_toast(
                    zipbox_i18n::tr("不能把文件夹复制到自身内部"),
                    ToastKind::Warning,
                    cx,
                );
                return;
            }
            let Some(entry) = archive.entry_by_path(&root) else {
                continue;
            };
            let name = root.rsplit('/').next().unwrap_or(&root).to_string();
            let unique = unique_archive_root(&archive, &target_dir, &name, entry.is_dir, &reserved);
            let new_root = join_archive_path(&target_dir, &unique);
            reserved.insert(new_root.clone());
            for entry in &archive.entries {
                let target = if entry.path == root {
                    Some(new_root.clone())
                } else {
                    entry
                        .path
                        .strip_prefix(&format!("{root}/"))
                        .map(|rest| format!("{new_root}/{rest}"))
                };
                if let Some(target) = target {
                    copies.push((entry.path.clone(), target));
                }
            }
        }
        if copies.is_empty() {
            self.show_toast(zipbox_i18n::tr("没有可复制的条目"), ToastKind::Info, cx);
            return;
        }
        let dest = archive.display_path.clone();
        self.start_edit_job(
            tab_id,
            ZipEdits {
                copies,
                ..Default::default()
            },
            dest,
            zipbox_i18n::tr("正在复制条目"),
            window,
            cx,
        );
    }

    fn move_paths_to_current_dir(
        &mut self,
        tab_id: u64,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持编辑"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let archive = tab.archive().clone();
        let target_dir = tab.current_dir.clone();
        let roots = top_level_archive_paths(&paths);
        let moving = roots
            .into_iter()
            .filter(|root| root.rsplit_once('/').map_or("", |(parent, _)| parent) != target_dir)
            .collect::<Vec<_>>();
        if moving.is_empty() {
            self.show_toast(
                zipbox_i18n::tr("选中条目已在当前文件夹"),
                ToastKind::Info,
                cx,
            );
            return;
        }
        let is_affected = |path: &str| {
            moving
                .iter()
                .any(|root| path == root || path.starts_with(&format!("{root}/")))
        };
        let taken = archive
            .entries
            .iter()
            .filter(|entry| !is_affected(&entry.path))
            .map(|entry| entry.path.clone())
            .collect::<BTreeSet<_>>();
        let mut targets = BTreeSet::new();
        let mut renames = Vec::new();
        for root in &moving {
            if target_dir == *root || target_dir.starts_with(&format!("{root}/")) {
                self.show_toast(
                    zipbox_i18n::tr("不能把文件夹移动到自身内部"),
                    ToastKind::Warning,
                    cx,
                );
                return;
            }
            let name = root.rsplit('/').next().unwrap_or(root);
            let new_root = join_archive_path(&target_dir, name);
            if targets.contains(&new_root)
                || taken.contains(&new_root)
                || taken
                    .iter()
                    .any(|path| path.starts_with(&format!("{new_root}/")))
            {
                self.show_toast(
                    zipbox_i18n::tf("目标已存在：{}", &[&(new_root).to_string()[..]]),
                    ToastKind::Warning,
                    cx,
                );
                return;
            }
            targets.insert(new_root.clone());
            for entry in &archive.entries {
                let target = if entry.path == *root {
                    Some(new_root.clone())
                } else {
                    entry
                        .path
                        .strip_prefix(&format!("{root}/"))
                        .map(|rest| format!("{new_root}/{rest}"))
                };
                if let Some(target) = target {
                    renames.push((entry.path.clone(), target));
                }
            }
        }
        if renames.is_empty() {
            self.show_toast(zipbox_i18n::tr("没有可移动的条目"), ToastKind::Info, cx);
            return;
        }
        let dest = archive.display_path.clone();
        self.start_edit_job(
            tab_id,
            ZipEdits {
                renames,
                ..Default::default()
            },
            dest,
            zipbox_i18n::tr("正在移动条目"),
            window,
            cx,
        );
    }

    pub fn save_archive_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持另存为"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let tab_id = tab.id;
        let source = tab.archive().display_path.clone();
        let extension = match tab.archive().format {
            ArchiveFormat::SevenZ => "7z",
            _ => "zip",
        };
        let parent = source
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{}-copy.{extension}", archive_stem(&source));
        self.open_file_picker(
            FilePickerPurpose::SaveArchiveAs { tab_id },
            parent,
            Some(&suggested),
            window,
            cx,
        );
    }

    fn start_save_as_job(
        &mut self,
        source: PathBuf,
        target: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_exclusive_job(
            window,
            cx,
            zipbox_i18n::tr("正在另存为"),
            move |progress, cancel| {
                use std::io::{Read as _, Write as _};
                let parent = target
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                std::fs::create_dir_all(parent)?;
                let mut input = std::fs::File::open(&source)?;
                let total = input.metadata()?.len();
                let mut output = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                let mut buffer = [0u8; 128 * 1024];
                let mut done = 0u64;
                let name = target
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        drop(output);
                        let _ = std::fs::remove_file(&target);
                        return Err(EngineError::Cancelled);
                    }
                    let read = input.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    if let Err(error) = output.write_all(&buffer[..read]) {
                        drop(output);
                        let _ = std::fs::remove_file(&target);
                        return Err(EngineError::Io(error));
                    }
                    done += read as u64;
                    if let Ok(mut slot) = progress.lock() {
                        *slot = ProgressUpdate {
                            done,
                            total,
                            current: name.clone(),
                            files_done: usize::from(done >= total),
                            files_total: 1,
                        };
                    }
                }
                output.sync_all().ok();
                Ok(target)
            },
            move |this, result, _window, cx| match result {
                Ok(path) => this.show_toast(
                    zipbox_i18n::tf("已另存为 {}", &[&(path.display()).to_string()[..]]),
                    ToastKind::Success,
                    cx,
                ),
                Err(EngineError::Cancelled) => {}
                Err(error) => {
                    this.show_toast(
                        zipbox_i18n::tf("另存为失败：{}", &[&(error).to_string()[..]]),
                        ToastKind::Error,
                        cx,
                    );
                }
            },
        );
    }

    pub fn open_convert_dialog(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        if !tab.editable() {
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持转换"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let archive = tab.archive().clone();
        let format = match archive.format {
            ArchiveFormat::Zip => engine::CreateFormat::SevenZ,
            _ => engine::CreateFormat::Zip,
        };
        let source_password = (archive.encrypted && tab.level().password.is_none())
            .then(|| new_input(cx, window, zipbox_i18n::tr("源压缩包密码"), "", true));
        if let Some(input) = &source_password {
            Self::watch_modal_input(input, cx);
        }
        let password = new_input(
            cx,
            window,
            zipbox_i18n::tr("加密密码（留空不加密）"),
            "",
            true,
        );
        let volume_mib = new_input(cx, window, zipbox_i18n::tr("分卷大小（MiB）"), "", false);
        Self::watch_modal_input(&password, cx);
        Self::watch_modal_input(&volume_mib, cx);
        self.modal = Some(Modal::Convert(ConvertModal {
            tab_id,
            format,
            level: self.settings.compression_level,
            zip_method: self.settings.compression_method,
            source_password,
            password,
            volume_mib,
            overwrite: false,
            error: None,
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn submit_convert(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.has_exclusive_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(Modal::Convert(modal)) = &self.modal else {
            return;
        };
        let Some(tab) = self.tab_by_id(modal.tab_id) else {
            return;
        };
        if !tab.editable() {
            self.modal = None;
            self.show_toast(
                zipbox_i18n::tr("此压缩包暂不支持转换"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let archive = tab.archive().clone();
        let format = modal.format;
        let level = modal.level;
        let zip_method = modal.zip_method;
        let overwrite = modal.overwrite;
        let destination = convert_destination(&archive, format);
        let password_value = modal.password.read(cx).value().to_string();
        let volume_value = modal.volume_mib.read(cx).value().to_string();
        let modal_source_password = modal
            .source_password
            .as_ref()
            .map(|input| input.read(cx).value().to_string());
        let source_password = match modal_source_password {
            Some(value) if !value.is_empty() => Some(value),
            Some(_) => None,
            None => tab.level().password.clone(),
        };
        let mut error: Option<String> = None;
        let mut split_bytes = None;
        if format.supports_split() && !volume_value.trim().is_empty() {
            match volume_value.trim().parse::<u64>() {
                Ok(value) if value > 0 => match value.checked_mul(1024 * 1024) {
                    Some(bytes) => split_bytes = Some(bytes),
                    None => error = Some(zipbox_i18n::tr("分卷大小过大").to_string()),
                },
                _ => {
                    error =
                        Some(zipbox_i18n::tr("分卷大小请输入有效的正整数，单位为 MiB").to_string())
                }
            }
        }
        if error.is_none() && archive.encrypted && source_password.is_none() {
            error = Some(zipbox_i18n::tr("请输入源压缩包密码").to_string());
        }
        if error.is_none() && !overwrite && destination.exists() {
            error = Some(zipbox_i18n::tf(
                "目标文件已存在：{}；请开启「覆盖同名文件」",
                &[&(destination.display()).to_string()[..]],
            ));
        }
        if let Some(message) = error {
            if let Some(Modal::Convert(modal)) = &mut self.modal {
                modal.error = Some(message);
            }
            cx.notify();
            return;
        }
        let password = if format.supports_password() && !password_value.is_empty() {
            Some(password_value)
        } else {
            None
        };
        let options = engine::ConvertOptions {
            dest: destination,
            format,
            level,
            zip_method,
            password,
            split_bytes,
            overwrite,
        };
        self.modal = None;
        self.run_job(
            window,
            cx,
            zipbox_i18n::tf("正在转换为 {}", &[&(format.label()).to_string()[..]]),
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                engine::convert_archive(
                    &archive,
                    source_password.as_deref(),
                    &options,
                    &mut report,
                    &cancel,
                )
            },
            move |this, result, _window, cx| match result {
                Ok(created) => this.show_toast(
                    zipbox_i18n::tf(
                        "已转换为 {}：{} 个文件",
                        &[
                            &(created.path.display()).to_string()[..],
                            &(created.files).to_string()[..],
                        ],
                    ),
                    ToastKind::Success,
                    cx,
                ),
                Err(EngineError::Cancelled) => {
                    this.show_toast(zipbox_i18n::tr("转换已取消"), ToastKind::Info, cx);
                }
                Err(error) => {
                    this.show_toast(
                        zipbox_i18n::tf("转换失败：{}", &[&(error).to_string()[..]]),
                        ToastKind::Error,
                        cx,
                    );
                }
            },
        );
        cx.notify();
    }

    pub fn open_archive_properties(
        &mut self,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_by_id(tab_id).is_none() {
            return;
        }
        self.modal = Some(Modal::Properties(PropertiesModal { tab_id }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn test_archive(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_exclusive_jobs() {
            self.show_toast(
                zipbox_i18n::tr("请先等待当前任务完成"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let level_index = tab.stack.len() - 1;
        let archive = tab.archive().clone();
        let password = tab.level().password.clone();
        if archive.encrypted && password.is_none() {
            self.show_password_modal(
                PasswordPurpose::Unlock {
                    tab_id,
                    level_index,
                    after: UnlockAfter::TestArchive,
                },
                zipbox_i18n::tr("此压缩包已加密，请输入密码后测试"),
                window,
                cx,
            );
            return;
        }
        self.modal = None;
        self.run_job(
            window,
            cx,
            zipbox_i18n::tr("正在测试压缩包"),
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                engine::test_archive(&archive, password.as_deref(), &mut report, &cancel)
            },
            move |this, result, _window, cx| match result {
                Ok(report) => {
                    let mut message = zipbox_i18n::tf(
                        "测试通过：{} 个文件，{} 个文件夹",
                        &[
                            &(report.files).to_string()[..],
                            &(report.dirs).to_string()[..],
                        ],
                    );
                    if !report.warnings.is_empty() {
                        message.push_str(&zipbox_i18n::tf(
                            "，{} 条提示",
                            &[&(report.warnings.len()).to_string()[..]],
                        ));
                    }
                    this.show_toast(message, ToastKind::Success, cx);
                }
                Err(EngineError::Cancelled) => {}
                Err(error) => this.show_toast(
                    zipbox_i18n::tf("测试失败：{}", &[&(error).to_string()[..]]),
                    ToastKind::Error,
                    cx,
                ),
            },
        );
    }

    pub(crate) fn choose_compression_destination(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(folder) = self
            .compression
            .as_ref()
            .and_then(|state| state.draft.as_ref())
            .map(|draft| draft.folder.clone())
        else {
            return;
        };
        self.open_file_picker(
            FilePickerPurpose::CompressionDestination,
            folder,
            None,
            window,
            cx,
        );
    }

    pub(crate) fn submit_compression(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.has_jobs() {
            return;
        }
        let Some(state) = &mut self.compression else {
            return;
        };
        let Some(draft) = &mut state.draft else {
            return;
        };
        if state.output.is_some() {
            return;
        }
        let name = draft.name.read(cx).value();
        let format = draft.format;
        let format_touched = draft.format_touched;
        let level = draft.level;
        let method = draft.method;
        let include_hidden = draft.include_hidden;
        let exclude_junk = draft.exclude_junk;
        let overwrite = draft.overwrite;
        let folder = draft.folder.clone();
        let sources = state.sources.clone();
        let options = (|| -> Result<engine::CreateOptions, &'static str> {
            let dest = folder.join(compression_filename(name.trim(), format)?);
            if !overwrite && dest.symlink_metadata().is_ok() {
                return Err(zipbox_i18n::tr(
                    "同名压缩包已存在；请更换名称或位置，或开启「覆盖同名压缩包」",
                ));
            }
            let mut options = compression_options(
                sources,
                dest,
                format,
                level,
                method,
                include_hidden,
                exclude_junk,
            );
            if format.supports_password() {
                let password = draft.password.read(cx).value();
                options.password = (!password.is_empty()).then(|| password.to_string());
            }
            if format.supports_split() {
                let volume = draft.volume_mib.read(cx).value();
                options.split_bytes = match volume.trim() {
                    "" => None,
                    value => Some(
                        value
                            .parse::<u64>()
                            .ok()
                            .filter(|n| *n > 0)
                            .and_then(|n| n.checked_mul(1024 * 1024))
                            .ok_or(zipbox_i18n::tr("分卷大小请输入有效的正整数，单位为 MiB"))?,
                    ),
                };
            }
            Ok(options)
        })();
        match options {
            Ok(options) => {
                draft.error = None;
                self.persist_compression_defaults(
                    format_touched.then_some(format),
                    level,
                    method,
                    include_hidden,
                    exclude_junk,
                    cx,
                );
                self.start_compression(options, overwrite, window, cx);
            }
            Err(error) => {
                draft.error = Some(error.into());
                cx.notify();
            }
        }
    }

    fn persist_compression_defaults(
        &mut self,
        format: Option<engine::CreateFormat>,
        level: engine::CompressionLevel,
        method: engine::ZipMethod,
        include_hidden: bool,
        exclude_junk: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings = Settings::load();
        if let Some(format) = format {
            self.settings.compression_format = format;
        }
        self.settings.compression_level = level;
        self.settings.compression_method = method;
        self.settings.compression_include_hidden = include_hidden;
        self.settings.compression_exclude_junk = exclude_junk;
        self.settings.save();
        cx.set_global(self.settings.clone());
        cx.notify();
    }

    pub(crate) fn start_quick_compression(
        &mut self,
        format: engine::CreateFormat,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &self.compression else {
            return;
        };
        let (folder, name) = compression_target(&state.sources);
        let extension = format.extension();
        let mut dest = folder.join(format!("{name}.{extension}"));
        for index in 2.. {
            if matches!(dest.symlink_metadata(), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
            {
                break;
            }
            if dest.symlink_metadata().is_err() {
                break;
            }
            dest = folder.join(format!("{name} ({index}).{extension}"));
        }
        self.start_compression(
            compression_options(
                state.sources.clone(),
                dest,
                format,
                self.settings.compression_level,
                self.settings.compression_method,
                self.settings.compression_include_hidden,
                self.settings.compression_exclude_junk,
            ),
            false,
            window,
            cx,
        );
    }

    fn start_compression(
        &mut self,
        options: engine::CreateOptions,
        overwrite: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let title = zipbox_i18n::tf(
            "正在压缩为 {}",
            &[&(options.format.label()).to_string()[..]],
        );
        self.run_job(
            window,
            cx,
            title,
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                if overwrite {
                    engine::create_archive(&options, &mut report, &cancel)
                } else {
                    engine::create_archive_noclobber(&options, &mut report, &cancel)
                }
            },
            |this, result, _window, cx| {
                let Some(state) = &mut this.compression else {
                    return;
                };
                match result {
                    Ok(result) => {
                        state.output = Some(result);
                        state.draft = None;
                    }
                    Err(error) => {
                        if let Some(draft) = &mut state.draft {
                            if !matches!(error, EngineError::Cancelled) {
                                draft.error = Some(error.to_string());
                            }
                        } else {
                            state.error = Some(error.to_string());
                        }
                        this.toast = None;
                    }
                }
                cx.notify();
            },
        );
    }

    pub(crate) fn open_associations(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.configuration, Some(ConfigurationPage::Associations(_))) {
            return;
        }
        let state = AssociationState::load();
        if self.configuration.is_some() {
            self.configuration = Some(ConfigurationPage::Associations(state));
        }
        cx.notify();
    }

    fn association_state_mut(&mut self) -> Option<&mut AssociationState> {
        if let Some(ConfigurationPage::Associations(state)) = &mut self.configuration {
            Some(state)
        } else {
            None
        }
    }

    pub(crate) fn repair_associations(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.association_state_mut() else {
            return;
        };
        if state.pending.is_some() {
            return;
        }
        let result = platform::register();
        *state = AssociationState::load();
        state.error = result.err();
        cx.notify();
    }

    pub(crate) fn open_shell_menu(&mut self, cx: &mut Context<Self>) {
        if self.configuration.is_some() {
            let upgrade = platform::upgrade_context_menu();
            let mut state = ShellMenuState::load();
            state.error = upgrade.err();
            self.configuration = Some(ConfigurationPage::ShellMenu(state));
            cx.notify();
        }
    }

    pub(crate) fn set_shell_menu_action(
        &mut self,
        location: ShellMenuLocation,
        action: ShellMenuAction,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.shell_menu_busy {
            return;
        }
        let Some(ConfigurationPage::ShellMenu(state)) = &mut self.configuration else {
            return;
        };
        self.shell_menu_busy = true;
        state.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result =
                platform::set_context_menu(location, action, enabled, cx.background_executor())
                    .await;
            let _ = this.update(cx, |this, cx| {
                this.shell_menu_busy = false;
                if let Some(ConfigurationPage::ShellMenu(state)) = &mut this.configuration {
                    *state = ShellMenuState::load();
                    state.error = result.err();
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn set_default_association(
        &mut self,
        extension: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.association_state_mut() else {
            return;
        };
        if state.pending.is_some()
            || !state
                .formats
                .iter()
                .any(|format| format.extension == extension && !format.is_default)
        {
            return;
        }
        let request = match platform::request_default(extension, window) {
            Ok(request) => request,
            Err(error) => {
                state.error = Some(error);
                cx.notify();
                return;
            }
        };
        state.error = None;
        state.pending = Some(extension);
        cx.spawn_in(window, async move |this, cx| {
            let result = request.await;
            let _ = cx.update(|_window, app| {
                let _ = this.update(app, |this, cx| {
                    if let Some(state) = this.association_state_mut()
                        && (state.pending.is_none() || state.pending == Some(extension))
                    {
                        *state = AssociationState::load();
                        state.error = result.as_ref().err().cloned();
                    }
                    match result {
                        Ok(true) => this.show_toast(
                            zipbox_i18n::tf(
                                "已设置 .{} 的默认打开方式",
                                &[&(extension).to_string()[..]],
                            ),
                            ToastKind::Success,
                            cx,
                        ),
                        Ok(false) => cx.notify(),
                        Err(error) => this.show_toast(error, ToastKind::Error, cx),
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_default_apps(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.association_state_mut() {
            state.error = platform::open_default_apps().err();
            cx.notify();
        }
    }

    pub fn open_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.configuration.is_some() {
            self.configuration = Some(ConfigurationPage::General);
        }
        cx.notify();
    }

    pub fn begin_staging_drag(&mut self, payload: &ArchiveDragPayload, cx: &mut Context<Self>) {
        if !crate::staging::enabled(cx) {
            return;
        }
        let Some(tab) = self.tab_by_id(payload.tab_id) else {
            return;
        };
        let level = tab.level();
        if level.archive.encrypted && level.password.is_none() {
            return;
        }
        let session = crate::staging::DragSession {
            archive: level.archive.clone(),
            paths: payload.paths.clone(),
            password: level.password.clone(),
        };
        crate::staging::internal_drag_started(cx, payload.paths.len(), session);
    }

    pub fn external_payload_for_drag(
        &mut self,
        payload: &ArchiveDragPayload,
    ) -> Option<ExternalDragPayload> {
        let (archive, password) = {
            let tab = self.tab_by_id(payload.tab_id)?;
            let level = tab.level();
            (level.archive.clone(), level.password.clone())
        };
        if archive.encrypted && password.is_none() {
            return None;
        }
        let mut total = 0u64;
        let mut files = 0usize;
        for entry in &archive.entries {
            if entry.is_dir {
                continue;
            }
            let selected = payload
                .paths
                .iter()
                .any(|path| entry.path == *path || entry.path.starts_with(&format!("{path}/")));
            if selected {
                total = total.saturating_add(entry.size);
                files += 1;
            }
        }
        if total > 80 * 1024 * 1024 || files > 2000 {
            return None;
        }
        self.next_cache_id += 1;
        let staging = self
            .cache_directory()
            .join("drag")
            .join(self.next_cache_id.to_string());
        std::fs::create_dir_all(&staging).ok()?;
        let mut progress = |_: ProgressUpdate| {};
        let cancel = AtomicBool::new(false);
        engine::extract_archive(
            &archive,
            &staging,
            Some(&payload.paths),
            OverwriteMode::Rename,
            password.as_deref(),
            &mut progress,
            &cancel,
        )
        .ok()?;
        let entries: Vec<(PathBuf, bool)> = payload
            .paths
            .iter()
            .filter_map(|path| {
                let staged = staging.join(path);
                staged.exists().then(|| {
                    let is_dir = staged.is_dir();
                    (staged, is_dir)
                })
            })
            .collect();
        if entries.is_empty() {
            None
        } else {
            Some(ExternalDragPayload::Files(FileDragPaths::new(entries)))
        }
    }

    pub fn open_row_menu(
        &mut self,
        tab_id: u64,
        row: RowData,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.blur_search(window, cx);
        let Some(tab_index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        if self.active != Some(tab_index) {
            self.set_active_tab(tab_index, window, cx);
        }
        if let Some(tab) = self.tab_by_id_mut(tab_id) {
            if !tab.selection.contains(&row.path) {
                let mut selection = BTreeSet::new();
                selection.insert(row.path.clone());
                tab.selection = Arc::new(selection);
            }
            tab.preview_path = Some(row.path.clone());
            tab.last_clicked = Some(row.path.clone());
        }
        self.list_focus.focus(window, cx);
        self.present_menu(MenuKind::Row, pos, Some(row.path), window, cx);
    }

    pub(crate) fn open_archive_sort_menu(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_menu(MenuKind::Sort, pos, None, window, cx);
    }

    pub(crate) fn present_menu(
        &mut self,
        kind: MenuKind,
        pos: Point<Pixels>,
        target_path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let return_focus = self
            .menu
            .as_ref()
            .and_then(|menu| menu.return_focus.clone())
            .or_else(|| window.focused(cx));
        let menu = MenuState {
            pos,
            kind,
            target_path,
            return_focus,
        };
        self.last_menu = Some(menu.clone());
        self.menu = Some(menu);
        self.menu_focus.focus(window, cx);
        self.hover = None;
        cx.notify();
    }

    pub fn show_window_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_menu_task = None;
        if !self.window_menu_open {
            self.window_menu_open = true;
            self.watch_window_menu_hover(window, cx);
            cx.notify();
        }
    }

    // On Windows the pointer can leave the window without any hover-out event,
    // so hover listeners alone cannot be trusted to collapse the window controls.
    fn watch_window_menu_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_menu_watch_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let keep_watching = cx
                    .update(|window, app| {
                        this.update(app, |this, cx| {
                            if !this.window_menu_open {
                                return false;
                            }
                            if !window.is_window_hovered()
                                || !crate::ui::pointer_over_window_controls(this, window)
                            {
                                this.hide_window_menu(cx);
                                return false;
                            }
                            true
                        })
                        .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !keep_watching {
                    break;
                }
            }
        }));
    }

    pub fn schedule_window_menu_close(&mut self, cx: &mut Context<Self>) {
        self.window_menu_generation += 1;
        let generation = self.window_menu_generation;
        self.window_menu_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(260))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.window_menu_generation == generation && this.window_menu_open {
                    this.hide_window_menu(cx);
                }
            });
        }));
    }

    pub fn hide_window_menu(&mut self, cx: &mut Context<Self>) {
        self.window_menu_generation += 1;
        self.window_menu_task = None;
        if self.window_menu_open {
            self.window_menu_open = false;
            cx.notify();
        }
    }

    pub fn menu_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let selected = match menu.kind {
            MenuKind::Row => {
                if let Some(path) = menu.target_path {
                    if tab.selection.contains(&path) {
                        Some(tab.selected_paths())
                    } else {
                        Some(vec![path])
                    }
                } else {
                    None
                }
            }
            _ => Some(tab.selected_paths()),
        };
        self.open_extract_dialog(tab_id, selected, window, cx);
        cx.notify();
    }

    pub fn menu_send_to_staging(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let paths = match menu.kind {
            MenuKind::Row => {
                if let Some(path) = menu.target_path {
                    if tab.selection.contains(&path) {
                        tab.selected_paths()
                    } else {
                        vec![path]
                    }
                } else {
                    Vec::new()
                }
            }
            _ => tab.selected_paths(),
        };
        if paths.is_empty() {
            return;
        }
        let level = tab.level();
        if level.archive.encrypted && level.password.is_none() {
            self.show_toast(
                zipbox_i18n::tr("请先输入密码后再发送到暂存区"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let session = crate::staging::DragSession {
            archive: level.archive.clone(),
            paths: paths.clone(),
            password: level.password.clone(),
        };
        crate::staging::stage_archive_selection(cx, paths.len(), session);
        cx.notify();
    }

    pub fn menu_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let paths = if let Some(path) = menu.target_path {
            if tab.selection.contains(&path) {
                tab.selected_paths()
            } else {
                vec![path]
            }
        } else {
            tab.selected_paths()
        };
        self.confirm_delete(tab_id, paths, window, cx);
    }

    pub fn menu_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(path) = menu.target_path else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        self.open_rename_dialog(tab_id, path, window, cx);
    }

    pub fn menu_open_nested(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(path) = menu.target_path else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        self.open_nested(tab_id, path, window, cx);
    }

    pub fn menu_copy_path(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let path = menu
            .target_path
            .or_else(|| tab.preview_path.clone())
            .unwrap_or_else(|| tab.current_dir.clone());
        let value = if tab.current_dir.is_empty() && path.is_empty() {
            tab.archive().display_path.display().to_string()
        } else {
            path
        };
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.show_toast(zipbox_i18n::tr("路径已复制"), ToastKind::Success, cx);
    }

    pub fn quick_look_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        let tab_id = tab.id;
        let Some(path) = tab.preview_path.clone() else {
            return false;
        };
        self.open_quick_look(tab_id, path, window, cx);
        self.quicklook.is_some()
    }

    pub fn browse_quick_look_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        if self.has_jobs() || self.modal.is_some() || !quicklook.entry.is_archive() {
            return;
        }
        let (tab_id, path) = (quicklook.tab_id, quicklook.entry.path.clone());
        self.quicklook = None;
        self.quicklook_task = None;
        self.list_focus.focus(window, cx);
        self.open_nested(tab_id, path, window, cx);
        cx.notify();
    }

    pub fn open_quick_look_external(&mut self, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        if quicklook.edit.is_some() || quicklook.entry.is_dir {
            return;
        }
        if let Some(PreviewPayload::Image { path }) = &quicklook.payload
            && path.is_file()
        {
            if let Err(error) = platform::open_path(path) {
                self.show_toast(error, ToastKind::Error, cx);
            }
            return;
        }
        let tab_id = quicklook.tab_id;
        let entry = quicklook.entry.clone();
        let archive = quicklook.archive.clone();
        let password = self
            .tab_by_id(tab_id)
            .and_then(|tab| tab.level().password.clone());
        self.open_entry_external(archive, entry, password, cx);
    }

    pub fn open_sidebar_external(&mut self, cx: &mut Context<Self>) {
        let Some((path, tab_id)) = self
            .sidebar_preview
            .as_ref()
            .map(|preview| (preview.row.path.clone(), preview.tab_id))
        else {
            return;
        };
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let Some(entry) = tab.archive().entry_by_path(&path).cloned() else {
            return;
        };
        let archive = tab.archive().clone();
        let password = tab.level().password.clone();
        self.open_entry_external(archive, entry, password, cx);
    }

    fn open_entry_external(
        &mut self,
        archive: Arc<OpenedArchive>,
        entry: engine::ArchiveEntry,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if entry.encrypted && password.is_none() {
            self.show_toast(
                zipbox_i18n::tr("请先输入密码后再打开"),
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let cache_dir = self.cache_directory().join("open");
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        archive.physical_path.hash(&mut hasher);
        entry.path.hash(&mut hasher);
        entry.size.hash(&mut hasher);
        let hash = hasher.finish();
        let safe_name: String = entry
            .name()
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
        let safe_name = if safe_name.is_empty() {
            "file".to_string()
        } else {
            safe_name
        };
        let target = cache_dir.join(format!("{hash:016x}-{safe_name}"));
        if target.is_file()
            && std::fs::metadata(&target)
                .map(|meta| meta.len() > 0)
                .unwrap_or(false)
        {
            if let Err(error) = platform::open_path(&target) {
                self.show_toast(error, ToastKind::Error, cx);
            }
            return;
        }
        let display = entry.name().to_string();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    engine::extract_entry_to(&archive, &entry, &target, password.as_deref())?;
                    platform::open_path(&target).map_err(EngineError::message)
                })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.show_toast(
                        zipbox_i18n::tf(
                            "无法打开 {}：{}",
                            &[&(display).to_string()[..], &(error).to_string()[..]],
                        ),
                        ToastKind::Error,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn rotation_cache_path(
        &self,
        archive: &OpenedArchive,
        entry: &engine::ArchiveEntry,
        rotation: u16,
    ) -> PathBuf {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        archive.physical_path.hash(&mut hasher);
        entry.path.hash(&mut hasher);
        entry.size.hash(&mut hasher);
        rotation.hash(&mut hasher);
        self.cache_directory()
            .join("rotate")
            .join(format!("{:016x}.png", hasher.finish()))
    }

    pub fn quicklook_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        if let Some(quicklook) = &mut self.quicklook {
            if !matches!(quicklook.payload, Some(PreviewPayload::Image { .. })) {
                return;
            }
            quicklook.image_zoom = (quicklook.image_zoom + delta).clamp(0.25, 4.0);
            cx.notify();
        }
    }

    pub fn quicklook_fit_image(&mut self, cx: &mut Context<Self>) {
        if let Some(quicklook) = &mut self.quicklook {
            quicklook.image_zoom = 1.0;
            cx.notify();
        }
    }

    pub fn quicklook_rotate_image(&mut self, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        let Some(PreviewPayload::Image { path }) = &quicklook.payload else {
            return;
        };
        if quicklook.image_rotating {
            return;
        }
        let source = path.clone();
        let entry_path = quicklook.entry.path.clone();
        let archive = quicklook.archive.clone();
        let entry = quicklook.entry.clone();
        let next_rotation = (quicklook.image_rotation + 90) % 360;
        if next_rotation == 0 {
            if let Some(quicklook) = &mut self.quicklook {
                quicklook.image_rotation = 0;
                quicklook.image_rotated = None;
                cx.notify();
            }
            return;
        }
        let target = self.rotation_cache_path(&archive, &entry, next_rotation);
        if target.is_file()
            && std::fs::metadata(&target)
                .map(|meta| meta.len() > 0)
                .unwrap_or(false)
        {
            if let Some(quicklook) = &mut self.quicklook {
                quicklook.image_rotation = next_rotation;
                quicklook.image_rotated = Some(target);
                cx.notify();
            }
            return;
        }
        if let Some(quicklook) = &mut self.quicklook {
            quicklook.image_rotating = true;
            cx.notify();
        }
        let weak = cx.entity().downgrade();
        let target_for_job = target.clone();
        cx.spawn(async move |_this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let image = image::open(&source).map_err(|error| error.to_string())?;
                    let rotated = match next_rotation {
                        90 => image.rotate90(),
                        180 => image.rotate180(),
                        _ => image.rotate270(),
                    };
                    if let Some(parent) = target_for_job.parent() {
                        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    rotated
                        .save(&target_for_job)
                        .map_err(|error| error.to_string())?;
                    Ok::<_, String>(())
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let error_message = match result {
                    Ok(()) => {
                        if let Some(quicklook) = &mut this.quicklook
                            && quicklook.entry.path == entry_path
                        {
                            quicklook.image_rotating = false;
                            quicklook.image_rotation = next_rotation;
                            quicklook.image_rotated = Some(target.clone());
                        }
                        None
                    }
                    Err(error) => {
                        if let Some(quicklook) = &mut this.quicklook
                            && quicklook.entry.path == entry_path
                        {
                            quicklook.image_rotating = false;
                        }
                        Some(error)
                    }
                };
                if let Some(error) = error_message {
                    this.show_toast(
                        zipbox_i18n::tf("无法旋转图片：{}", &[&(error).to_string()[..]]),
                        ToastKind::Error,
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn unlock_quicklook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        let tab_id = quicklook.tab_id;
        let path = quicklook.entry.path.clone();
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let level_index = tab.stack.len() - 1;
        self.show_password_modal(
            PasswordPurpose::Unlock {
                tab_id,
                level_index,
                after: UnlockAfter::QuickLook(path),
            },
            zipbox_i18n::tr("此文件已加密，请输入密码"),
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod archive_window_tests {
    use super::ArchiveWindowState;
    use crate::settings::Settings;
    use std::path::Path;

    #[test]
    fn each_archive_window_copies_its_default_hover_preference() {
        let mut settings = Settings {
            archive_hover_preview: true,
            ..Settings::default()
        };
        let mut first = ArchiveWindowState::new(Path::new("first.zip"), &settings);
        let second = ArchiveWindowState::new(Path::new("second.zip"), &settings);
        first.hover_preview = false;
        assert!(second.hover_preview);
        assert!(settings.archive_hover_preview);
        settings.archive_hover_preview = false;
        let third = ArchiveWindowState::new(Path::new("third.zip"), &settings);
        assert!(!third.hover_preview);
        assert!(second.hover_preview);
    }
}

#[cfg(test)]
mod file_drop_tests {
    use super::filter_self_drop_sources;

    #[test]
    fn archive_and_parent_directory_are_filtered_from_drops() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.zip");
        let notes = directory.path().join("notes.txt");
        std::fs::write(&archive, b"zip").unwrap();
        std::fs::write(&notes, b"notes").unwrap();
        let sources = filter_self_drop_sources(
            vec![
                archive.clone(),
                directory.path().to_path_buf(),
                notes.clone(),
            ],
            &archive,
        );
        assert_eq!(sources, vec![notes]);
    }

    #[test]
    fn unrelated_drop_sources_are_kept() {
        let directory = tempfile::tempdir().unwrap();
        let archive = directory.path().join("archive.zip");
        let source = directory.path().join("folder");
        std::fs::write(&archive, b"zip").unwrap();
        std::fs::create_dir(&source).unwrap();
        assert_eq!(
            filter_self_drop_sources(vec![source.clone()], &archive),
            vec![source]
        );
    }
}

#[cfg(test)]
mod file_picker_tests {
    use super::picker_directory;

    #[test]
    fn picker_directory_uses_parent_for_files_and_existing_ancestor_for_missing_paths() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("archive.zip");
        std::fs::write(&file, b"zip").unwrap();
        assert_eq!(picker_directory(file), temp.path());
        let missing = temp.path().join("missing").join("nested.zip");
        assert_eq!(picker_directory(missing), temp.path());
        assert_eq!(picker_directory(temp.path().to_path_buf()), temp.path());
    }
}

#[cfg(test)]
mod sort_rows_tests {
    use super::{RowData, sort_rows};
    use crate::settings::SortKey;

    fn row(name: &str, is_dir: bool, size: u64, modified: Option<i64>) -> RowData {
        RowData {
            path: if is_dir {
                format!("{name}/")
            } else {
                name.to_string()
            },
            name: name.to_string(),
            is_dir,
            entry_index: Some(0),
            size,
            compressed: None,
            modified,
            encrypted: false,
            is_archive: false,
            parent_hint: None,
        }
    }

    fn names(rows: &[RowData]) -> Vec<&str> {
        rows.iter().map(|row| row.name.as_str()).collect()
    }

    #[test]
    fn name_sort_is_natural_and_keeps_directories_first() {
        let mut rows = vec![
            row("dir10", true, 0, None),
            row("dir2", true, 0, None),
            row("file10.txt", false, 0, None),
            row("file2.txt", false, 0, None),
        ];
        sort_rows(&mut rows, SortKey::Name, true);
        assert_eq!(names(&rows), ["dir2", "dir10", "file2.txt", "file10.txt"]);
        sort_rows(&mut rows, SortKey::Name, false);
        assert_eq!(names(&rows), ["dir10", "dir2", "file10.txt", "file2.txt"]);
    }

    #[test]
    fn directories_follow_the_selected_key() {
        let mut rows = vec![
            row("small", true, 10, Some(3)),
            row("large", true, 90, Some(1)),
            row("file", false, 50, Some(2)),
        ];
        sort_rows(&mut rows, SortKey::Size, false);
        assert_eq!(names(&rows), ["large", "small", "file"]);
        sort_rows(&mut rows, SortKey::Modified, true);
        assert_eq!(names(&rows), ["large", "small", "file"]);
    }

    #[test]
    fn kind_sort_orders_by_extension_with_natural_ties() {
        let mut rows = vec![
            row("b.txt", false, 0, None),
            row("a2.zip", false, 0, None),
            row("a10.zip", false, 0, None),
            row("c.PNG", false, 0, None),
        ];
        sort_rows(&mut rows, SortKey::Kind, true);
        assert_eq!(names(&rows), ["c.PNG", "b.txt", "a2.zip", "a10.zip"]);
    }
}
