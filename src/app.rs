use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::base::ScrollbarHandle as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, h_flex,
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::associations::{self, AssociationState};
use crate::engine::{
    self, ArchiveFormat, CompressionLevel, CreateFormat, CreateOptions, EngineError, EngineResult,
    OpenedArchive, OverwriteMode, PreviewPayload, ProgressUpdate, ZipEdits, ZipMethod,
};
use crate::settings::{AppearanceMode, Settings};
use crate::shelf::{self, Shelf};
use crate::theme::{self, Palette};
use crate::util::*;

actions!(
    zipbox,
    [
        OpenFile,
        NewArchive,
        ExtractAction,
        TogglePreview,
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
        DeleteSelection
    ]
);

fn is_dark_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortKey {
    Name,
    Size,
    Modified,
    Compressed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveViewMode {
    List,
    Icons,
}

pub(crate) struct ArchiveWindowState {
    pub(crate) source_name: String,
    pub(crate) view_mode: ArchiveViewMode,
    pub(crate) hover_preview: bool,
}

impl ArchiveWindowState {
    fn new(path: &Path, settings: &Settings) -> Self {
        Self {
            source_name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "压缩包".to_string()),
            view_mode: ArchiveViewMode::List,
            hover_preview: settings.archive_hover_preview,
        }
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
    pub preview_path: Option<String>,
}

impl TabState {
    pub fn new(id: u64, archive: OpenedArchive, password: Option<String>) -> Self {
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
            sort_key: SortKey::Name,
            sort_asc: true,
            scroll: UniformListScrollHandle::new(),
            search: String::new(),
            preview_path: None,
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
            .unwrap_or_else(|| "压缩包".to_string())
    }

    pub fn editable(&self) -> bool {
        if self.stack.len() != 1 {
            return false;
        }
        let level = self.level();
        level.archive.format == ArchiveFormat::Zip
            && !level.archive.encrypted
            && !level.archive.is_split
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.selection.iter().cloned().collect()
    }

    pub fn rebuild(&mut self) {
        self.marquee = None;
        self.visible = Arc::new(self.compute_rows());
    }

    fn compute_rows(&self) -> Vec<RowData> {
        let level = self.level();
        let entries = &level.archive.entries;
        let mut rows = Vec::new();
        if !self.search.trim().is_empty() {
            let query = self.search.trim();
            for entry in entries {
                if glob_or_contains(&entry.path, query) || glob_or_contains(entry.name(), query) {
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
            sort_rows(&mut rows, self.sort_key, self.sort_asc);
            return rows;
        }

        let prefix = if self.current_dir.is_empty() {
            String::new()
        } else {
            format!("{}/", self.current_dir)
        };
        let mut dirs: BTreeMap<String, Option<usize>> = BTreeMap::new();
        let mut files: Vec<RowData> = Vec::new();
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
                files.push(RowData {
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
        sort_rows(&mut files, self.sort_key, self.sort_asc);
        rows.extend(files);
        rows
    }
}

fn sort_rows(rows: &mut [RowData], key: SortKey, asc: bool) {
    rows.sort_by(|a, b| {
        let dir_order = b.is_dir.cmp(&a.is_dir);
        if dir_order != std::cmp::Ordering::Equal {
            return dir_order;
        }
        let ordering = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Modified => a.modified.unwrap_or(0).cmp(&b.modified.unwrap_or(0)),
            SortKey::Compressed => a.compressed.unwrap_or(0).cmp(&b.compressed.unwrap_or(0)),
        };
        if asc { ordering } else { ordering.reverse() }
    });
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
}

pub(crate) struct JobState {
    pub id: u64,
    pub title: String,
    pub progress: Arc<Mutex<ProgressUpdate>>,
    pub cancel: Arc<AtomicBool>,
    pub cancelling: bool,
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

pub(crate) struct ShelfDragPayload {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Default)]
pub(crate) struct PreviewState {
    pub key: Option<String>,
    pub payload: Option<PreviewPayload>,
    pub loading: bool,
    pub password_needed: bool,
    pub error: Option<String>,
    pub generation: u64,
}

pub(crate) struct HoverPreview {
    pub path: String,
    pub pos: Point<Pixels>,
    pub payload: Option<PreviewPayload>,
    pub loading: bool,
    pub password_needed: bool,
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
    RefreshPreview,
    QuickLook(String),
    OpenNested(String),
    AddToShelf {
        paths: Vec<String>,
        parent: Option<u64>,
    },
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

pub(crate) struct NewArchiveModal {
    pub sources: Vec<PathBuf>,
    pub dest: Entity<InputState>,
    pub password: Entity<InputState>,
    pub password_confirm: Entity<InputState>,
    pub split_custom: Entity<InputState>,
    pub format: CreateFormat,
    pub level: CompressionLevel,
    pub method: ZipMethod,
    pub split_enabled: bool,
    pub split_preset: usize,
    pub include_hidden: bool,
    pub exclude_junk: bool,
    pub open_after: bool,
    pub error: Option<String>,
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
    pub error: Option<String>,
}

pub(crate) struct RenameModal {
    pub tab_id: u64,
    pub old_path: String,
    pub is_dir: bool,
    pub input: Entity<InputState>,
    pub error: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) enum ShelfNameAction {
    Create(Option<u64>),
    Rename(u64),
}

pub(crate) struct ShelfNameModal {
    pub action: ShelfNameAction,
    pub input: Entity<InputState>,
    pub error: Option<String>,
    _subscription: Subscription,
}

pub(crate) enum ConfirmAction {
    DeleteEntries { tab_id: u64, paths: Vec<String> },
    DiscardQuickLook { close: bool },
    RemoveShelfItem { id: u64 },
    ClearShelf,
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
}

impl Global for Settings {}

pub(crate) enum Modal {
    NewArchive(NewArchiveModal),
    Extract(ExtractModal),
    Password(PasswordModal),
    Rename(RenameModal),
    ShelfName(ShelfNameModal),
    Confirm(ConfirmModal),
    Settings,
    Associations(AssociationState),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuKind {
    Row,
    More,
    Documents,
    Sort,
    Shelf(u64),
}

pub(crate) struct MenuState {
    pub pos: Point<Pixels>,
    pub kind: MenuKind,
    pub target_path: Option<String>,
    pub return_focus: Option<FocusHandle>,
}

pub(crate) struct ZipBoxApp {
    pub(crate) tabs: Vec<TabState>,
    pub(crate) active: Option<usize>,
    pub(crate) settings: Settings,
    pub(crate) archive_window: Option<ArchiveWindowState>,
    pub(crate) configuration: Option<ConfigurationPage>,
    pub(crate) palette: Palette,
    pub(crate) system_dark: bool,
    _appearance_subscription: Subscription,
    _settings_subscription: Subscription,
    pub(crate) list_focus: FocusHandle,
    pub(crate) quicklook_focus: FocusHandle,
    pub(crate) modal_focus: FocusHandle,
    pub(crate) menu_focus: FocusHandle,
    pub(crate) titlebar_drag_armed: bool,
    pub(crate) window_menu_open: bool,
    window_menu_task: Option<Task<()>>,
    window_menu_watch_task: Option<Task<()>>,
    pub(crate) window_menu_generation: u64,
    pub(crate) search_input: Entity<InputState>,
    _search_subscription: Subscription,
    pub(crate) modal: Option<Modal>,
    pub(crate) menu: Option<MenuState>,
    pub(crate) toast: Option<ToastState>,
    toast_task: Option<Task<()>>,
    toast_generation: u64,
    pub(crate) job: Option<JobState>,
    job_task: Option<Task<()>>,
    next_job_id: u64,
    next_tab_id: u64,
    pub(crate) open_queue: VecDeque<PathBuf>,
    pub(crate) shelf: Shelf,
    pub(crate) shelf_focus: FocusHandle,
    pub(crate) shelf_selected: Option<u64>,
    pub(crate) shelf_scroll: UniformListScrollHandle,
    pub(crate) preview: PreviewState,
    preview_task: Option<Task<()>>,
    pub(crate) preview_cache: HashMap<String, PreviewPayload>,
    pub(crate) hover: Option<HoverPreview>,
    hover_task: Option<Task<()>>,
    pub(crate) quicklook: Option<QuickLookState>,
    quicklook_task: Option<Task<()>>,
    pub(crate) cache_dir: Arc<tempfile::TempDir>,
    next_cache_id: u64,
}

impl ZipBoxApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(target_os = "macos")]
        window.set_native_titlebar_visibility(false);
        let settings = Settings::load();
        let system_dark = is_dark_appearance(window.appearance());
        let palette = Palette::new(settings.appearance.resolve_dark(system_dark));
        let list_focus = cx.focus_handle().tab_stop(true);
        let shelf_focus = cx.focus_handle().tab_stop(true);
        let quicklook_focus = cx.focus_handle().tab_stop(false);
        let modal_focus = cx.focus_handle().tab_stop(false);
        let menu_focus = cx.focus_handle().tab_stop(false);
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
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索文件…"));
        let search_subscription = cx.subscribe_in(
            &search_input,
            window,
            |this, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_search_input_changed(window, cx);
                }
            },
        );
        let cache_dir = Arc::new(
            tempfile::Builder::new()
                .prefix("zipbox-cache-")
                .tempdir()
                .unwrap_or_else(|_| tempfile::tempdir().expect("temporary cache directory")),
        );
        Self {
            tabs: Vec::new(),
            active: None,
            settings,
            archive_window: None,
            configuration: None,
            palette,
            system_dark,
            _appearance_subscription: appearance_subscription,
            _settings_subscription: settings_subscription,
            list_focus,
            quicklook_focus,
            modal_focus,
            menu_focus,
            titlebar_drag_armed: false,
            window_menu_open: false,
            window_menu_task: None,
            window_menu_watch_task: None,
            window_menu_generation: 0,
            search_input,
            _search_subscription: search_subscription,
            modal: None,
            menu: None,
            toast: None,
            toast_task: None,
            toast_generation: 0,
            job: None,
            job_task: None,
            next_job_id: 1,
            next_tab_id: 1,
            open_queue: VecDeque::new(),
            shelf: Shelf::new(cache_dir.path().join("shelf")),
            shelf_focus,
            shelf_selected: None,
            shelf_scroll: UniformListScrollHandle::new(),
            preview: PreviewState::default(),
            preview_task: None,
            preview_cache: HashMap::new(),
            hover: None,
            hover_task: None,
            quicklook: None,
            quicklook_task: None,
            cache_dir,
            next_cache_id: 1,
        }
    }

    pub fn new_archive_window(path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self::new(window, cx);
        let state = ArchiveWindowState::new(path, &app.settings);
        window.set_window_title(&state.source_name);
        app.archive_window = Some(state);
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active()
                && this
                    .active_tab_mut()
                    .and_then(|tab| tab.marquee.take())
                    .is_some()
            {
                cx.notify();
            }
        })
        .detach();
        app
    }

    pub fn new_configuration_window(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self::new(window, cx);
        app.configuration = Some(ConfigurationPage::General);
        app
    }

    pub(crate) fn uses_viewer_preferences(&self) -> bool {
        self.archive_window.is_some() || self.configuration.is_some()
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
        tab.search = value;
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.last_clicked = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.preview = PreviewState::default();
        self.hover = None;
        self.refresh_preview(cx);
        cx.notify();
    }

    pub fn set_active_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = Some(index);
        self.hover = None;
        self.preview_task = None;
        self.sync_search_input(window, cx);
        self.refresh_preview(cx);
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn close_tab(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.quicklook.is_some() {
            return;
        }
        let Some(index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        self.tabs.remove(index);
        self.menu = None;
        if self.tabs.is_empty() {
            self.active = None;
            self.preview = PreviewState::default();
            self.hover = None;
            self.search_input.update(cx, |state, cx| {
                state.set_value(String::new(), window, cx);
            });
        } else {
            let new_index = index.min(self.tabs.len() - 1);
            self.active = Some(new_index);
            self.sync_search_input(window, cx);
            self.refresh_preview(cx);
        }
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
        if supported == 0 && !unsupported.is_empty() {
            self.show_toast("不支持的文件格式", ToastKind::Warning, cx);
            return;
        }
        if !unsupported.is_empty() {
            self.show_toast(
                format!("已忽略 {} 个不支持的文件", unsupported.len()),
                ToastKind::Info,
                cx,
            );
        }
        self.start_next_open(window, cx);
    }

    fn start_next_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.is_some() || self.quicklook.is_some() {
            return;
        }
        let Some(path) = self.open_queue.pop_front() else {
            return;
        };
        let title = format!(
            "正在打开 {}",
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "压缩包".to_string())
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
                    this.start_next_open(window, cx);
                }
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    this.show_password_modal(
                        PasswordPurpose::OpenPath {
                            path: path_for_done.clone(),
                        },
                        format!(
                            "“{}”已加密，请输入密码",
                            path_for_done
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default()
                        ),
                        window,
                        cx,
                    );
                }
                Err(EngineError::Cancelled) => {
                    this.start_next_open(window, cx);
                }
                Err(error) => {
                    this.show_toast(format!("打开失败：{error}"), ToastKind::Error, cx);
                    this.start_next_open(window, cx);
                }
            },
        );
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
        let tab = TabState::new(id, archive, password);
        self.tabs.push(tab);
        self.active = Some(self.tabs.len() - 1);
        self.preview = PreviewState::default();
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
        if let Some(path) = self.active_tab().and_then(|tab| tab.preview_path.clone()) {
            self.refresh_preview_for_path(path, cx);
        }
        cx.notify();
    }

    pub(crate) fn shelf_label(&self) -> &'static str {
        "文件盒"
    }

    pub(crate) fn preview_visible(&self) -> bool {
        !self.uses_viewer_preferences() && self.settings.show_preview
    }

    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.uses_viewer_preferences() {
            return;
        }
        let enabled = !self.settings.show_preview;
        self.settings = Settings::load();
        self.settings.show_preview = enabled;
        self.settings.save();
        cx.set_global(self.settings.clone());
        cx.notify();
    }

    pub(crate) fn hover_preview_enabled(&self) -> bool {
        if let Some(state) = &self.archive_window {
            state.hover_preview
        } else if self.configuration.is_some() {
            self.settings.archive_hover_preview
        } else {
            self.settings.hover_preview
        }
    }

    pub(crate) fn set_hover_preview(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(state) = &mut self.archive_window {
            state.hover_preview = enabled;
        } else {
            self.settings = Settings::load();
            if self.configuration.is_some() {
                self.settings.archive_hover_preview = enabled;
            } else {
                self.settings.hover_preview = enabled;
            }
            self.settings.save();
            cx.set_global(self.settings.clone());
        }
        if !enabled {
            self.hover = None;
            self.hover_task = None;
        }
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
        });
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3400))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().map(|toast| toast.generation) == Some(generation) {
                    this.toast = None;
                    cx.notify();
                }
            });
        });
        self.toast_task = Some(task);
        cx.notify();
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
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
            return;
        }
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        let progress = Arc::new(Mutex::new(ProgressUpdate {
            current: "准备中…".to_string(),
            ..Default::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(JobState {
            id: job_id,
            title: title.into(),
            progress: progress.clone(),
            cancel: cancel.clone(),
            cancelling: false,
        });
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(progress, cancel)))
                    .unwrap_or_else(|_| Err(EngineError::message("任务意外中止")));
            let _ = sender.send(result);
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(85))
                    .await;
                match receiver.try_recv() {
                    Ok(result) => {
                        let _ = cx.update(|window, app| {
                            let _ = this.update(app, |this, cx| {
                                if this.job.as_ref().map(|job| job.id) == Some(job_id) {
                                    this.job = None;
                                }
                                if let Err(error) = &result {
                                    match error {
                                        EngineError::Cancelled => {
                                            this.show_toast("操作已取消", ToastKind::Info, cx)
                                        }
                                        EngineError::PasswordRequired
                                        | EngineError::WrongPassword => {}
                                        other => this.show_toast(
                                            format!("任务失败：{other}"),
                                            ToastKind::Error,
                                            cx,
                                        ),
                                    }
                                }
                                on_done(this, result, window, cx);
                                cx.notify();
                            });
                        });
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        let _ = cx.update(|_window, app| {
                            let _ = this.update(app, |this, cx| {
                                if this.job.as_ref().map(|job| job.id) == Some(job_id) {
                                    cx.notify();
                                }
                            });
                        });
                    }
                    Err(mpsc::TryRecvError::Disconnected) => break,
                }
            }
        });
        self.job_task = Some(task);
        cx.notify();
    }

    pub fn cancel_job(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &mut self.job {
            job.cancelling = true;
            job.cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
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
        self.refresh_preview(cx);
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
        tab.search.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.preview = PreviewState::default();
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
        tab.search.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        self.sync_search_input(window, cx);
        self.preview = PreviewState::default();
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
        tab.search.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        self.sync_search_input(window, cx);
        self.preview = PreviewState::default();
        self.hover = None;
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    pub fn set_sort(&mut self, tab_id: u64, key: SortKey) {
        let Some(tab) = self.tab_by_id_mut(tab_id) else {
            return;
        };
        if tab.sort_key == key {
            tab.sort_asc = !tab.sort_asc;
        } else {
            tab.sort_key = key;
            tab.sort_asc = true;
        }
        tab.rebuild();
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
        self.refresh_preview(cx);
        cx.notify();
    }

    fn preview_key(archive: &OpenedArchive, path: &str) -> String {
        format!("{}::{}", archive.physical_path.display(), path)
    }

    pub fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            self.preview = PreviewState::default();
            return;
        };
        let Some(path) = tab.preview_path.clone() else {
            self.preview = PreviewState::default();
            return;
        };
        self.refresh_preview_for_path(path, cx);
    }

    pub fn refresh_preview_for_path(&mut self, path: String, cx: &mut Context<Self>) {
        if self.archive_window.is_some() {
            self.preview = PreviewState::default();
            self.preview_task = None;
            return;
        }
        let resolved = {
            let Some(tab) = self.active_tab() else {
                return;
            };
            let level = tab.level();
            level
                .archive
                .entry_by_path(&path)
                .cloned()
                .map(|entry| (tab.id, level.archive.clone(), entry, level.password.clone()))
        };
        let Some((tab_id, archive, entry, password)) = resolved else {
            self.preview = PreviewState::default();
            return;
        };
        let key = Self::preview_key(&archive, &path);
        if entry.is_dir {
            self.preview = PreviewState {
                key: Some(key),
                ..Default::default()
            };
            self.preview.generation += 1;
            return;
        }
        if let Some(payload) = self.preview_cache.get(&key).cloned() {
            self.preview = PreviewState {
                key: Some(key),
                payload: Some(payload),
                ..Default::default()
            };
            self.preview.generation += 1;
            return;
        }
        self.preview = PreviewState {
            key: Some(key.clone()),
            loading: true,
            ..Default::default()
        };
        if entry.encrypted && password.is_none() {
            self.preview.loading = false;
            self.preview.password_needed = true;
            return;
        }
        self.preview.generation += 1;
        let generation = self.preview.generation;
        let cache_dir = self.cache_dir.path().join("preview");
        let archive_clone = archive.clone();
        let entry_clone = entry.clone();
        let key_async = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    engine::preview_entry(
                        &archive_clone,
                        &entry_clone,
                        &cache_dir,
                        password.as_deref(),
                        256 * 1024,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.preview.generation != generation
                    || this.preview.key.as_deref() != Some(key_async.as_str())
                {
                    return;
                }
                match result {
                    Ok(payload) => {
                        this.cache_preview(key_async.clone(), payload.clone());
                        this.preview.payload = Some(payload);
                        this.preview.loading = false;
                        this.preview.password_needed = false;
                        this.preview.error = None;
                    }
                    Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                        this.preview.loading = false;
                        this.preview.password_needed = true;
                    }
                    Err(error) => {
                        this.preview.loading = false;
                        this.preview.error = Some(error.to_string());
                    }
                }
                let _ = tab_id;
                cx.notify();
            });
        });
        self.preview_task = Some(task);
        cx.notify();
    }

    fn cache_preview(&mut self, key: String, payload: PreviewPayload) {
        if self.preview_cache.len() > 80
            && let Some(first) = self.preview_cache.keys().next().cloned()
        {
            self.preview_cache.remove(&first);
        }
        self.preview_cache.insert(key, payload);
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
            || (self.preview_visible()
                && self.active_tab().is_some_and(|tab| {
                    tab.id == tab_id && tab.preview_path.as_deref() == Some(row.path.as_str())
                }))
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
        let key = Self::preview_key(&archive, &row.path);
        let password_needed = entry.encrypted && password.is_none();
        self.hover = Some(HoverPreview {
            path: row.path.clone(),
            pos: window.mouse_position(),
            payload: self.preview_cache.get(&key).cloned(),
            loading: !password_needed && !self.preview_cache.contains_key(&key),
            password_needed,
            generation: self.hover.as_ref().map(|h| h.generation).unwrap_or(0) + 1,
        });
        if password_needed || self.preview_cache.contains_key(&key) {
            cx.notify();
            return;
        }
        let generation = self.hover.as_ref().map(|h| h.generation).unwrap_or(0);
        let hover_path = row.path.clone();
        let cache_dir = self.cache_dir.path().join("preview");
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            let still_hovered = this
                .update(cx, |this, _| {
                    this.hover.as_ref().map(|hover| hover.generation) == Some(generation)
                })
                .unwrap_or(false);
            if !still_hovered {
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
            let _ = this.update(cx, |this, cx| {
                if this.hover.as_ref().map(|hover| hover.generation) != Some(generation)
                    || this.hover.as_ref().map(|hover| hover.path.as_str())
                        != Some(hover_path.as_str())
                {
                    return;
                }
                if let Some(hover) = &mut this.hover {
                    hover.loading = false;
                    match result {
                        Ok(payload) => hover.payload = Some(payload),
                        Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                            hover.password_needed = true;
                        }
                        Err(_) => {
                            hover.loading = false;
                        }
                    }
                }
                cx.notify();
            });
        });
        self.hover_task = Some(task);
        cx.notify();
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
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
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
            && !entry.encrypted
            && !entry.is_symlink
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
        let cache_dir = self.cache_dir.path().join("preview");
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
        if !quicklook.can_edit() || quicklook.edit.is_some() || self.job.is_some() {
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
        if self.modal.is_some() || self.job.is_some() || !quicklook.dirty(cx) {
            return;
        }
        if !self
            .tab_by_id(quicklook.tab_id)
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
                edit.error = Some("只能保存不超过 768 KB 且不含空字符的文本".into());
            }
            cx.notify();
            return;
        }
        let expected = encoding.encode(original);
        let archive = quicklook.archive.clone();
        let entry = quicklook.entry.clone();
        if let Some(edit) = self.quicklook.as_mut().and_then(|q| q.edit.as_mut()) {
            edit.saving = true;
            edit.error = None;
        }
        self.run_job(
            window,
            cx,
            "正在保存到压缩包",
            move |progress, cancel| {
                let mut report = |update| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                let reopened = engine::replace_zip_entry(
                    &archive,
                    &entry,
                    &expected,
                    &replacement,
                    &mut report,
                    &cancel,
                )?;
                Ok((reopened, saved, replacement.len() as u64))
            },
            |this, result, window, cx| {
                let Some(quicklook) = &mut this.quicklook else {
                    return;
                };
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
                        let prefix = Self::preview_key(&archive, "");
                        this.preview_cache
                            .retain(|key, _| !key.starts_with(&prefix));
                        this.preview_task = None;
                        if let Some(tab) = this.tab_by_id_mut(tab_id) {
                            tab.stack[0].archive = archive;
                            tab.rebuild();
                        }
                        this.refresh_preview(cx);
                    }
                    Err(error) => {
                        if let Some(edit) = &mut quicklook.edit {
                            edit.saving = false;
                            edit.error = Some(format!("保存未完成：{error}"));
                        }
                    }
                }
                this.focus_quick_look(window, cx);
            },
        );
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
        if self.modal.is_some() || self.job.is_some() {
            return;
        }
        if quicklook.dirty(cx) {
            self.modal = Some(Modal::Confirm(ConfirmModal {
                title: "放弃未保存的修改？".into(),
                message: "放弃后，压缩包中的文件将保持原样。".into(),
                confirm_label: "放弃修改".into(),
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

    pub fn show_password_modal(
        &mut self,
        purpose: PasswordPurpose,
        message: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = new_input(cx, window, "输入密码", "", true);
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
        let shelf_modal = matches!(
            &self.modal,
            Some(Modal::ShelfName(_))
                | Some(Modal::Confirm(ConfirmModal {
                    action: ConfirmAction::RemoveShelfItem { .. } | ConfirmAction::ClearShelf,
                    ..
                }))
        );
        self.modal = None;
        if was_open_password {
            self.start_next_open(window, cx);
        }
        if self.quicklook.is_some() {
            self.focus_quick_look(window, cx);
        } else if shelf_modal {
            self.shelf_focus.focus(window, cx);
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
                modal.error = Some("请输入密码".to_string());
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
                    UnlockAfter::RefreshPreview => self.refresh_preview(cx),
                    UnlockAfter::QuickLook(path) => self.load_quick_look(tab_id, path, window, cx),
                    UnlockAfter::OpenNested(path) => self.open_nested(tab_id, path, window, cx),
                    UnlockAfter::AddToShelf { paths, parent } => {
                        self.shelf_add_from_archive(tab_id, paths, parent, window, cx)
                    }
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
                    format!("正在打开 {display}"),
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
                                this.show_toast("已进入内部压缩包", ToastKind::Success, cx);
                            }
                            Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                                this.show_password_modal(
                                    PasswordPurpose::OpenNestedFile {
                                        tab_id: tab_id_for_done,
                                        parent_level: parent_level_for_done,
                                        cache_path: cache_path.clone(),
                                        display_name: display_name.clone(),
                                    },
                                    format!("“{display_name}”已加密，请重试密码"),
                                    window,
                                    cx,
                                );
                            }
                            Err(error) => {
                                this.show_toast(
                                    format!("打开内部压缩包失败：{error}"),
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
            .unwrap_or_else(|| "压缩包".to_string());
        let path_done = path.clone();
        let password_done = password.clone();
        self.run_job(
            window,
            cx,
            format!("正在打开 {display}"),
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
                    this.start_next_open(window, cx);
                }
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    this.show_password_modal(
                        PasswordPurpose::OpenPath {
                            path: path_done.clone(),
                        },
                        "密码不正确，请重新输入",
                        window,
                        cx,
                    );
                }
                Err(EngineError::Cancelled) => {
                    this.start_next_open(window, cx);
                }
                Err(error) => {
                    this.show_toast(format!("打开失败：{error}"), ToastKind::Error, cx);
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
            self.show_password_modal(purpose, "内部文件已加密，请输入密码", window, cx);
            return;
        }
        let archive = archive.clone();
        let entry = entry.clone();
        let password = level.password.clone();
        self.next_cache_id += 1;
        let nested_dir = self.cache_dir.path().join("nested").join(format!(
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
            format!("正在打开 {display_name}"),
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
                        this.show_toast(format!("已进入 {display_done}"), ToastKind::Success, cx);
                    }
                    Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                        this.show_password_modal(
                            PasswordPurpose::OpenNestedFile {
                                tab_id,
                                parent_level: level_index,
                                cache_path,
                                display_name: display_done.clone(),
                            },
                            format!("“{display_done}”已加密，请输入密码"),
                            window,
                            cx,
                        );
                        let _ = target_done;
                    }
                    Err(error) => {
                        this.show_toast(
                            format!("无法打开内部压缩包：{error}"),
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
                        "密码不正确，请重新输入",
                        window,
                        cx,
                    );
                }
                Err(error) => {
                    this.show_toast(format!("打开内部压缩包失败：{error}"), ToastKind::Error, cx);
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
        tab.search.clear();
        tab.back_stack.clear();
        tab.forward_stack.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        tab.scroll.set_offset(Default::default());
        self.sync_search_input(window, cx);
        self.preview = PreviewState::default();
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
        tab.search.clear();
        tab.back_stack.clear();
        tab.forward_stack.clear();
        tab.selection = Arc::new(BTreeSet::new());
        tab.preview_path = None;
        tab.rebuild();
        self.sync_search_input(window, cx);
        self.preview = PreviewState::default();
        self.hover = None;
        cx.notify();
    }

    fn shelf_ready(&mut self, cx: &mut Context<Self>) -> bool {
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
            return false;
        }
        true
    }

    pub fn add_archive_to_shelf_from_payload(
        &mut self,
        payload: ArchiveDragPayload,
        parent: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shelf_add_from_archive(payload.tab_id, payload.paths, parent, window, cx);
    }

    pub fn shelf_add_from_archive(
        &mut self,
        tab_id: u64,
        paths: Vec<String>,
        parent: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || !self.shelf_ready(cx) {
            return;
        }
        let shelf_label = self.shelf_label();
        let target = match self.shelf.folder_path(parent) {
            Ok(path) => path,
            Err(error) => {
                self.show_toast(error.to_string(), ToastKind::Error, cx);
                return;
            }
        };
        let Some(tab) = self.tab_by_id(tab_id) else {
            return;
        };
        let level_index = tab.stack.len() - 1;
        let level = tab.level();
        let archive = level.archive.clone();
        let paths = shelf::archive_selection(&archive, paths);
        if paths.is_empty() {
            return;
        }
        let selected: BTreeSet<_> = paths.iter().map(String::as_str).collect();
        let needs_password = level.password.is_none()
            && archive.entries.iter().any(|entry| {
                entry.encrypted
                    && (selected.contains(entry.path.as_str())
                        || entry
                            .path
                            .match_indices('/')
                            .any(|(index, _)| selected.contains(&entry.path[..index])))
            });
        if needs_password {
            self.show_password_modal(
                PasswordPurpose::Unlock {
                    tab_id,
                    level_index,
                    after: UnlockAfter::AddToShelf { paths, parent },
                },
                format!("这些文件已加密，请输入密码后加入{shelf_label}"),
                window,
                cx,
            );
            return;
        }
        let password = level.password.clone();
        let cache = self.cache_dir.clone();
        let paths_for_work = paths.clone();
        let source = format!("来自 {}", archive.display_name);
        self.run_job(
            window,
            cx,
            format!("正在将项目加入{shelf_label}"),
            move |progress, cancel| {
                let staging = tempfile::tempdir_in(cache.path())?;
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                let extracted = engine::extract_archive(
                    &archive,
                    staging.path(),
                    Some(&paths_for_work),
                    OverwriteMode::Overwrite,
                    password.as_deref(),
                    &mut report,
                    &cancel,
                )?;
                let mut staged = Vec::new();
                let mut skipped = extracted.warnings.len();
                for path in &paths_for_work {
                    let path = staging.path().join(path);
                    if path.exists() {
                        staged.push(path);
                    } else {
                        skipped += 1;
                    }
                }
                if staged.is_empty() {
                    return Err(EngineError::message(format!(
                        "没有可加入{shelf_label}的项目"
                    )));
                }
                let items = shelf::install_staged(staged, &target, &source, &cancel)?;
                Ok((items, skipped))
            },
            move |this, result, window, cx| match result {
                Ok((items, skipped)) => {
                    this.shelf.attach(parent, items);
                    if skipped > 0 {
                        this.show_toast(
                            format!("已加入{shelf_label}，{skipped} 项提取提示或跳过"),
                            ToastKind::Warning,
                            cx,
                        );
                    } else {
                        this.show_toast(format!("已加入{shelf_label}"), ToastKind::Success, cx);
                    }
                }
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    if this
                        .tab_by_id(tab_id)
                        .is_some_and(|tab| tab.stack.len() - 1 == level_index)
                    {
                        this.show_password_modal(
                            PasswordPurpose::Unlock {
                                tab_id,
                                level_index,
                                after: UnlockAfter::AddToShelf { paths, parent },
                            },
                            format!("请输入正确的密码后加入{shelf_label}"),
                            window,
                            cx,
                        );
                    } else {
                        this.show_toast("请重新打开来源压缩包后重试", ToastKind::Warning, cx);
                    }
                }
                Err(_) => {}
            },
        );
    }

    pub fn shelf_add_external(
        &mut self,
        paths: &[PathBuf],
        parent: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || !self.shelf_ready(cx) {
            return;
        }
        let shelf_label = self.shelf_label();
        let target = match self.shelf.folder_path(parent) {
            Ok(path) => path,
            Err(error) => {
                self.show_toast(error.to_string(), ToastKind::Error, cx);
                return;
            }
        };
        let paths = paths.to_vec();
        let cache = self.cache_dir.clone();
        self.run_job(
            window,
            cx,
            format!("正在复制项目到{shelf_label}"),
            move |progress, cancel| {
                let staging = tempfile::tempdir_in(cache.path())?;
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                let copied = shelf::copy_external(&paths, staging.path(), &mut report, &cancel)?;
                shelf::install_staged(copied, &target, "来自外部", &cancel)
            },
            move |this, result, _window, cx| {
                if let Ok(items) = result {
                    let count = items.len();
                    this.shelf.attach(parent, items);
                    this.show_toast(format!("已加入 {count} 个项目"), ToastKind::Success, cx);
                }
            },
        );
    }

    pub fn shelf_pick_files(
        &mut self,
        parent: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if !self.shelf_ready(cx) {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some(format!("选择要加入{}的文件或文件夹", self.shelf_label()).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        this.shelf_add_external(&paths, parent, window, cx)
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn select_shelf_item(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.blur_search(window, cx);
        self.shelf_selected = Some(id);
        self.shelf_focus.focus(window, cx);
        cx.notify();
    }

    pub fn toggle_shelf_folder(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.shelf.get(id).filter(|item| item.is_dir) {
            self.shelf.set_expanded(id, !item.expanded);
            self.select_shelf_item(id, window, cx);
        }
    }

    pub fn move_shelf_item(&mut self, id: u64, parent: Option<u64>, cx: &mut Context<Self>) {
        if !self.shelf_ready(cx) || !self.shelf.can_move(id, parent) {
            return;
        }
        match self.shelf.move_item(id, parent) {
            Ok(()) => {
                self.shelf_selected = Some(id);
                self.show_toast(
                    format!("已移动{}项目", self.shelf_label()),
                    ToastKind::Success,
                    cx,
                );
            }
            Err(error) => self.show_toast(error.to_string(), ToastKind::Warning, cx),
        }
        cx.notify();
    }

    pub fn open_shelf_name_dialog(
        &mut self,
        action: ShelfNameAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if !self.shelf_ready(cx) {
            return;
        }
        let name = match action {
            ShelfNameAction::Create(_) => "新建文件夹".to_string(),
            ShelfNameAction::Rename(id) => {
                let Some(item) = self.shelf.get(id) else {
                    return;
                };
                item.name.clone()
            }
        };
        let input = new_input(cx, window, "名称", &name, false);
        input.update(cx, |state, cx| state.select_all(window, cx));
        let focus = input.read(cx).focus_handle(cx);
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_shelf_name(window, cx);
                }
            });
        self.modal = Some(Modal::ShelfName(ShelfNameModal {
            action,
            input,
            error: None,
            _subscription: subscription,
        }));
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn submit_shelf_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shelf_ready(cx) {
            return;
        }
        let Some(Modal::ShelfName(modal)) = &self.modal else {
            return;
        };
        let name = modal.input.read(cx).value().trim().to_string();
        let result = match modal.action {
            ShelfNameAction::Create(parent) => self.shelf.create_folder(parent, &name),
            ShelfNameAction::Rename(id) => self.shelf.rename(id, &name).map(|()| id),
        };
        match result {
            Ok(id) => {
                self.close_modal(window, cx);
                self.select_shelf_item(id, window, cx);
                if let Some(index) = self
                    .shelf
                    .visible_rows()
                    .iter()
                    .position(|row| row.id == id)
                {
                    self.shelf_scroll
                        .scroll_to_item(index, ScrollStrategy::Nearest);
                }
                self.show_toast(
                    format!("{}已更新", self.shelf_label()),
                    ToastKind::Success,
                    cx,
                );
            }
            Err(error) => {
                if let Some(Modal::ShelfName(modal)) = &mut self.modal {
                    modal.error = Some(error.to_string());
                }
                cx.notify();
            }
        }
    }

    pub fn request_remove_shelf_item(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        if !self.shelf_ready(cx) {
            return;
        }
        let Some(item) = self.shelf.get(id) else {
            return;
        };
        if item.is_dir {
            self.modal = Some(Modal::Confirm(ConfirmModal {
                title: "移除文件夹？".into(),
                message: format!(
                    "将从{}移除“{}”及其全部内容。",
                    self.shelf_label(),
                    item.name
                ),
                confirm_label: "移除".into(),
                danger: true,
                action: ConfirmAction::RemoveShelfItem { id },
            }));
            self.modal_focus.focus(window, cx);
        } else {
            self.remove_shelf_item(id, cx);
        }
        cx.notify();
    }

    fn remove_shelf_item(&mut self, id: u64, cx: &mut Context<Self>) {
        match self.shelf.remove(id) {
            Ok(trash) => {
                if self
                    .shelf_selected
                    .is_some_and(|selected| self.shelf.get(selected).is_none())
                {
                    self.shelf_selected = None;
                }
                cx.background_executor()
                    .spawn(async move {
                        drop(trash);
                    })
                    .detach();
            }
            Err(error) => self.show_toast(error.to_string(), ToastKind::Error, cx),
        }
        cx.notify();
    }

    pub fn request_clear_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shelf.is_empty() || !self.shelf_ready(cx) {
            return;
        }
        self.modal = Some(Modal::Confirm(ConfirmModal {
            title: format!("清空{}？", self.shelf_label()),
            message: "将移除本次会话中暂存的全部文件和文件夹。".into(),
            confirm_label: "清空".into(),
            danger: true,
            action: ConfirmAction::ClearShelf,
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    fn clear_shelf(&mut self, cx: &mut Context<Self>) {
        match self.shelf.clear() {
            Ok(trash) => {
                self.shelf_selected = None;
                cx.background_executor()
                    .spawn(async move {
                        drop(trash);
                    })
                    .detach();
            }
            Err(error) => self.show_toast(error.to_string(), ToastKind::Error, cx),
        }
        cx.notify();
    }

    pub fn shelf_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shelf.is_empty() || !self.shelf_ready(cx) {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("选择{}导出位置", self.shelf_label()).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(dest) = paths.first().cloned()
            {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| this.export_shelf_to(dest, window, cx));
                });
            }
        })
        .detach();
    }

    fn export_shelf_to(&mut self, dest: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.shelf.is_empty() || !self.shelf_ready(cx) {
            return;
        }
        let items: Vec<_> = self
            .shelf
            .roots()
            .iter()
            .map(|item| (item.path.clone(), item.is_dir))
            .collect();
        let cache = self.cache_dir.clone();
        let dest_for_done = dest.clone();
        let shelf_label = self.shelf_label();
        self.run_job(
            window,
            cx,
            format!("正在导出{shelf_label}"),
            move |progress, cancel| {
                let dest = std::fs::canonicalize(dest)?;
                if dest.starts_with(std::fs::canonicalize(cache.path())?) {
                    return Err(EngineError::message(format!(
                        "请选择{shelf_label}缓存以外的导出目录"
                    )));
                }
                let total = items
                    .iter()
                    .map(|(path, _)| path_size(path))
                    .fold(0u64, u64::saturating_add);
                let mut done = 0u64;
                for (path, is_dir) in &items {
                    let name = path.file_name().unwrap();
                    let target = shelf::available_path(&dest, name, *is_dir)?;
                    let label = name.to_string_lossy().into_owned();
                    if let Ok(mut slot) = progress.lock() {
                        slot.current = label.clone();
                    }
                    copy_recursive(
                        path,
                        &target,
                        &mut |bytes| {
                            done = done.saturating_add(bytes);
                            if let Ok(mut slot) = progress.lock() {
                                *slot = ProgressUpdate {
                                    done,
                                    total,
                                    current: label.clone(),
                                    ..Default::default()
                                };
                            }
                        },
                        &cancel,
                    )
                    .map_err(|error| {
                        if cancel.load(Ordering::Relaxed) {
                            EngineError::Cancelled
                        } else {
                            EngineError::message(format!("{label}：{error}"))
                        }
                    })?;
                }
                Ok(())
            },
            move |this, result, _window, cx| match result {
                Ok(()) => {
                    this.show_toast(format!("{shelf_label}已导出"), ToastKind::Success, cx);
                    open_in_file_manager(&dest_for_done);
                }
                Err(EngineError::Cancelled) => {}
                Err(error) => this.show_toast(format!("导出失败：{error}"), ToastKind::Error, cx),
            },
        );
    }

    pub fn shelf_new_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sources: Vec<PathBuf> = self
            .shelf
            .roots()
            .iter()
            .map(|item| item.path.clone())
            .collect();
        if sources.is_empty() || !self.shelf_ready(cx) {
            return;
        }
        self.open_new_archive_with_sources(sources, window, cx);
        let dest = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Archive.zip");
        let dest = unique_file(&dest);
        if let Some(Modal::NewArchive(modal)) = &mut self.modal {
            modal.include_hidden = true;
            modal.exclude_junk = false;
            modal.dest.update(cx, |state, cx| {
                state.set_value(dest.to_string_lossy().to_string(), window, cx);
            });
        }
    }

    pub fn open_new_archive_with_sources(
        &mut self,
        sources: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dest_value = sources
            .first()
            .map(|_| default_archive_dest(&sources, "zip"))
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default();
        let dest = new_input(cx, window, "压缩包保存位置", &dest_value, false);
        let password = new_input(cx, window, "密码（可选）", "", true);
        let password_confirm = new_input(cx, window, "再次输入密码", "", true);
        let split_custom = new_input(cx, window, "自定义分卷大小 (MB)", "100", false);
        let handle = dest.read(cx).focus_handle(cx);
        self.modal = Some(Modal::NewArchive(NewArchiveModal {
            sources,
            dest,
            password,
            password_confirm,
            split_custom,
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            method: ZipMethod::Deflate,
            split_enabled: false,
            split_preset: 1,
            include_hidden: false,
            exclude_junk: true,
            open_after: true,
            error: None,
        }));
        window.focus(&handle, cx);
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
        self.refresh_preview(cx);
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
                    state.set_value(String::new(), window, cx);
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

impl EventEmitter<()> for ZipBoxApp {}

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
    pub fn open_picker(&mut self, window: &Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("打开压缩包".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| this.queue_open_paths(paths, window, cx));
                });
            }
        })
        .detach();
    }

    pub fn open_new_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_archive_with_sources(Vec::new(), window, cx);
    }

    pub fn pick_new_sources(
        &mut self,
        directories_only: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.modal, Some(Modal::NewArchive(_))) {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directories_only,
            directories: true,
            multiple: true,
            prompt: Some(if directories_only {
                "选择要压缩的文件夹".into()
            } else {
                "选择要压缩的文件".into()
            }),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        this.add_sources_to_new_modal(paths, window, cx)
                    });
                });
            }
        })
        .detach();
    }

    pub fn add_sources_to_new_modal(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Modal::NewArchive(modal)) = &mut self.modal else {
            return;
        };
        for path in paths {
            if !modal.sources.contains(&path) {
                modal.sources.push(path);
            }
        }
        let empty_dest = modal.dest.read(cx).value().is_empty();
        if empty_dest {
            let dest = default_archive_dest(&modal.sources, modal.format.extension());
            modal.dest.update(cx, |state, cx| {
                state.set_value(dest.to_string_lossy().to_string(), window, cx)
            });
        }
        modal.error = None;
        cx.notify();
    }

    pub fn remove_new_source(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::NewArchive(modal)) = &mut self.modal else {
            return;
        };
        if index < modal.sources.len() {
            modal.sources.remove(index);
        }
        if modal.sources.is_empty() {
            modal
                .dest
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    pub fn pick_new_dest(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Modal::NewArchive(modal)) = &self.modal else {
            return;
        };
        let current = modal.dest.read(cx).value().to_string();
        let suggested = Path::new(&current)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("Archive.{}", modal.format.extension()));
        let directory = Path::new(&current)
            .parent()
            .map(|p| p.to_path_buf())
            .or_else(|| {
                modal
                    .sources
                    .first()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            })
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")));
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        if let Some(Modal::NewArchive(modal)) = &mut this.modal {
                            modal.dest.update(cx, |state, cx| {
                                state.set_value(path.to_string_lossy().to_string(), window, cx);
                            });
                            modal.error = None;
                            cx.notify();
                        }
                    });
                });
            }
        })
        .detach();
    }

    pub fn set_new_archive_format(
        &mut self,
        format: CreateFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Modal::NewArchive(modal)) = &mut self.modal else {
            return;
        };
        if modal.format == format {
            return;
        }
        modal.format = format;
        if !modal.format.supports_split() {
            modal.split_enabled = false;
        }
        let current = modal.dest.read(cx).value().to_string();
        if !current.is_empty() {
            let updated = replace_extension(Path::new(&current), format.extension());
            modal.dest.update(cx, |state, cx| {
                state.set_value(updated.to_string_lossy().to_string(), window, cx)
            });
        }
        modal.error = None;
        cx.notify();
    }

    pub fn submit_new_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
            return;
        }
        let Some(Modal::NewArchive(modal)) = &self.modal else {
            return;
        };
        if modal.sources.is_empty() {
            if let Some(Modal::NewArchive(modal)) = &mut self.modal {
                modal.error = Some("请先添加要压缩的文件或文件夹".to_string());
            }
            cx.notify();
            return;
        }
        let dest_text = modal.dest.read(cx).value().trim().to_string();
        if dest_text.is_empty() {
            if let Some(Modal::NewArchive(modal)) = &mut self.modal {
                modal.error = Some("请选择压缩包保存位置".to_string());
            }
            cx.notify();
            return;
        }
        let password = modal.password.read(cx).value().to_string();
        let password_confirm = modal.password_confirm.read(cx).value().to_string();
        if modal.format.supports_password() && !password.is_empty() && password != password_confirm
        {
            if let Some(Modal::NewArchive(modal)) = &mut self.modal {
                modal.error = Some("两次输入的密码不一致".to_string());
            }
            cx.notify();
            return;
        }
        let split_bytes = if modal.split_enabled {
            let bytes = match modal.split_preset {
                0 => Some(100u64 * 1024 * 1024),
                1 => Some(700u64 * 1024 * 1024),
                2 => Some(1024u64 * 1024 * 1024),
                _ => modal
                    .split_custom
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| *value > 0.0)
                    .map(|value| (value * 1024.0 * 1024.0) as u64),
            };
            if bytes.is_none() {
                if let Some(Modal::NewArchive(modal)) = &mut self.modal {
                    modal.error = Some("请输入有效的分卷大小".to_string());
                }
                cx.notify();
                return;
            }
            bytes
        } else {
            None
        };
        let options = CreateOptions {
            sources: modal.sources.clone(),
            dest: PathBuf::from(&dest_text),
            format: modal.format,
            level: modal.level,
            zip_method: modal.method,
            password: if modal.format.supports_password() && !password.is_empty() {
                Some(password.clone())
            } else {
                None
            },
            split_bytes,
            include_hidden: modal.include_hidden,
            exclude_junk: modal.exclude_junk,
        };
        let open_after = modal.open_after;
        self.modal = None;
        self.run_job(
            window,
            cx,
            "正在创建压缩包",
            move |progress, cancel| {
                let mut report = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                engine::create_archive(&options, &mut report, &cancel)
            },
            move |this, result, window, cx| match result {
                Ok(created) => {
                    let mut message = if created.part_count > 1 {
                        format!(
                            "已创建 {} 个分卷（{} 个文件，{}）",
                            created.part_count,
                            created.files,
                            format_size(created.bytes)
                        )
                    } else {
                        format!(
                            "压缩包已创建（{} 个文件，{} 个文件夹，{}）",
                            created.files,
                            created.dirs,
                            format_size(created.bytes)
                        )
                    };
                    if !created.warnings.is_empty() {
                        message.push_str(&format!("，{} 条提示", created.warnings.len()));
                    }
                    this.show_toast(message, ToastKind::Success, cx);
                    if open_after {
                        this.queue_open_paths(vec![created.path], window, cx);
                    }
                }
                Err(EngineError::Cancelled) => {}
                Err(error) => this.show_toast(format!("创建失败：{error}"), ToastKind::Error, cx),
            },
        );
    }

    pub fn open_extract_dialog(
        &mut self,
        tab_id: u64,
        selected_override: Option<Vec<String>>,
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
        let parent = base_path.parent().unwrap_or_else(|| Path::new("."));
        let dest_value = unique_dir(&parent.join(archive_stem(&base_path)));
        let dest = new_input(cx, window, "解压到", &dest_value.to_string_lossy(), false);
        let password = if archive.encrypted {
            Some(new_input(
                cx,
                window,
                "压缩包密码",
                tab.level().password.as_deref().unwrap_or(""),
                true,
            ))
        } else {
            None
        };
        self.modal = Some(Modal::Extract(ExtractModal {
            tab_id,
            level_index,
            dest,
            password,
            scope_selected,
            selected,
            overwrite: OverwriteMode::Overwrite,
            open_after: false,
            error: None,
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn pick_extract_dest(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Modal::Extract(modal)) = &self.modal else {
            return;
        };
        let current = modal.dest.read(cx).value().to_string();
        let directory = Path::new(&current)
            .parent()
            .map(|p| p.to_path_buf())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择解压位置".into()),
        });
        let _ = directory;
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.first().cloned()
            {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        if let Some(Modal::Extract(modal)) = &mut this.modal {
                            modal.dest.update(cx, |state, cx| {
                                state.set_value(path.to_string_lossy().to_string(), window, cx);
                            });
                            modal.error = None;
                            cx.notify();
                        }
                    });
                });
            }
        })
        .detach();
    }

    pub fn submit_extract(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
            return;
        }
        let Some(Modal::Extract(modal)) = &self.modal else {
            return;
        };
        let dest_text = modal.dest.read(cx).value().trim().to_string();
        if dest_text.is_empty() {
            if let Some(Modal::Extract(modal)) = &mut self.modal {
                modal.error = Some("请选择解压位置".to_string());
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
            if let Some(Modal::Extract(modal)) = &mut self.modal {
                modal.error = Some("此压缩包需要密码".to_string());
            }
            cx.notify();
            return;
        }
        let dest = PathBuf::from(dest_text);
        let selection = if scope_selected { Some(selected) } else { None };
        self.modal = None;
        if self.quicklook.is_some() {
            self.focus_quick_look(window, cx);
        }
        let dest_for_done = dest.clone();
        let password_for_done = password.clone();
        self.run_job(
            window,
            cx,
            "正在解压",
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
            move |this, result, _window, cx| match result {
                Ok(report) => {
                    if let Some(password) = &password_for_done
                        && let Some(tab) = this.tab_by_id_mut(tab_id)
                        && let Some(level) = tab.stack.get_mut(level_index)
                    {
                        level.password = Some(password.clone());
                    }
                    let mut message = format!("已解压 {} 个文件", report.files);
                    if !report.warnings.is_empty() {
                        message.push_str(&format!("，{} 条提示", report.warnings.len()));
                    }
                    this.show_toast(message, ToastKind::Success, cx);
                    if open_after {
                        open_in_file_manager(&dest_for_done);
                    }
                }
                Err(EngineError::Cancelled) => {}
                Err(EngineError::PasswordRequired | EngineError::WrongPassword) => {
                    if let Some(tab) = this.tab_by_id_mut(tab_id)
                        && let Some(level) = tab.stack.get_mut(level_index)
                    {
                        level.password = None;
                    }
                    this.show_toast("密码不正确，请重试", ToastKind::Error, cx);
                }
                Err(error) => this.show_toast(format!("解压失败：{error}"), ToastKind::Error, cx),
            },
        );
    }

    pub fn add_files_to_archive(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if !tab.editable() {
            self.show_toast("此压缩包暂不支持编辑", ToastKind::Warning, cx);
            return;
        }
        let tab_id = tab.id;
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("选择要添加的文件或文件夹".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        this.add_files_with_paths(tab_id, paths, window, cx);
                    });
                });
            }
        })
        .detach();
    }

    fn add_files_with_paths(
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
            self.show_toast("此压缩包暂不支持编辑", ToastKind::Warning, cx);
            return;
        }
        let dest = tab.archive().display_path.clone();
        let edits = ZipEdits {
            add_sources: paths,
            add_prefix: tab.current_dir.clone(),
            ..Default::default()
        };
        self.start_edit_job(tab_id, edits, dest, "正在添加文件", window, cx);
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
            self.show_toast("此压缩包暂不支持编辑", ToastKind::Warning, cx);
            return;
        }
        let archive = tab.archive().clone();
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
                let result = engine::save_zip_edits(&archive, &edits, &dest, &mut report, &cancel)?;
                let mut reopen = |update: ProgressUpdate| {
                    if let Ok(mut slot) = progress.lock() {
                        *slot = update;
                    }
                };
                let opened = engine::open_archive(&dest, None, &mut reopen)?;
                Ok((result, opened))
            },
            move |this, result, window, cx| match result {
                Ok((edit, opened)) => {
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
                            password: None,
                        }];
                        tab.current_dir = new_dir;
                        tab.selection = Arc::new(BTreeSet::new());
                        tab.last_clicked = None;
                        tab.preview_path = None;
                        tab.rebuild();
                        tab.scroll.set_offset(Default::default());
                    }
                    this.preview = PreviewState::default();
                    this.hover = None;
                    this.sync_search_input(window, cx);
                    let mut message = format!(
                        "已保存到 {}：添加 {} 个，删除 {} 个，重命名 {} 个",
                        edit.path
                            .file_name()
                            .map(|name| name.to_string_lossy().to_string())
                            .unwrap_or_else(|| "压缩包".to_string()),
                        edit.added,
                        edit.removed,
                        edit.renamed
                    );
                    if !edit.warnings.is_empty() {
                        message.push_str(&format!("，{} 条提示", edit.warnings.len()));
                    }
                    let _ = edit.files;
                    this.show_toast(message, ToastKind::Success, cx);
                    cx.notify();
                }
                Err(EngineError::Cancelled) => {}
                Err(error) => {
                    this.show_toast(format!("保存压缩包失败：{error}"), ToastKind::Error, cx)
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
            self.show_toast("此压缩包暂不支持编辑", ToastKind::Warning, cx);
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
            title: "删除条目".to_string(),
            message: format!(
                "将从压缩包中删除 {} 个条目（文件夹会连带其内容）。此操作会立即写入压缩包。",
                affected
            ),
            confirm_label: "删除".to_string(),
            danger: true,
            action: ConfirmAction::DeleteEntries { tab_id, paths },
        }));
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    pub fn submit_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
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
                self.start_edit_job(tab_id, edits, dest, "正在删除条目", window, cx);
            }
            ConfirmAction::DiscardQuickLook { close } => {
                self.discard_quick_look_edit(close, window, cx);
            }
            ConfirmAction::RemoveShelfItem { id } => {
                self.remove_shelf_item(id, cx);
                self.shelf_focus.focus(window, cx);
            }
            ConfirmAction::ClearShelf => {
                self.clear_shelf(cx);
                self.shelf_focus.focus(window, cx);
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
            self.show_toast("此压缩包暂不支持编辑", ToastKind::Warning, cx);
            return;
        }
        let Some(entry) = tab.archive().entry_by_path(&path) else {
            return;
        };
        let name = entry.name().to_string();
        let is_dir = entry.is_dir;
        let input = new_input(cx, window, "新名称", &name, false);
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
        if self.job.is_some() {
            self.show_toast("请先等待当前任务完成", ToastKind::Warning, cx);
            return;
        }
        let Some(Modal::Rename(modal)) = &self.modal else {
            return;
        };
        let new_name = modal.input.read(cx).value().trim().to_string();
        if new_name.is_empty() || new_name == "." || new_name == ".." {
            if let Some(Modal::Rename(modal)) = &mut self.modal {
                modal.error = Some("请输入有效名称".to_string());
            }
            cx.notify();
            return;
        }
        if new_name.contains('/') || new_name.contains('\\') {
            if let Some(Modal::Rename(modal)) = &mut self.modal {
                modal.error = Some("名称不能包含斜杠".to_string());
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
                modal.error = Some("同名条目已存在".to_string());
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
                modal.error = Some("找不到要重命名的条目".to_string());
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
        self.start_edit_job(tab_id, edits, dest, "正在重命名", window, cx);
    }

    pub fn save_archive_as(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        if !tab.editable() {
            self.show_toast("此压缩包暂不支持另存为", ToastKind::Warning, cx);
            return;
        }
        let tab_id = tab.id;
        let source = tab.archive().display_path.clone();
        let parent = source
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{}-copy.zip", archive_stem(&source));
        let receiver = cx.prompt_for_new_path(&parent, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        if let Some(tab) = this.tab_by_id(tab_id)
                            && tab.editable()
                        {
                            this.start_edit_job(
                                tab_id,
                                ZipEdits::default(),
                                path,
                                "正在另存为",
                                window,
                                cx,
                            );
                        }
                    });
                });
            }
        })
        .detach();
    }

    pub(crate) fn open_associations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.configuration, Some(ConfigurationPage::Associations(_))) {
            return;
        }
        let state = AssociationState::load(false);
        if self.configuration.is_some() {
            self.configuration = Some(ConfigurationPage::Associations(state));
        } else {
            self.modal = Some(Modal::Associations(state));
            self.modal_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn association_state_mut(&mut self) -> Option<&mut AssociationState> {
        if let Some(ConfigurationPage::Associations(state)) = &mut self.configuration {
            Some(state)
        } else if let Some(Modal::Associations(state)) = &mut self.modal {
            Some(state)
        } else {
            None
        }
    }

    pub(crate) fn repair_associations(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.association_state_mut() else {
            return;
        };
        #[cfg(target_os = "macos")]
        if state.pending.is_some() {
            return;
        }
        *state = AssociationState::load(true);
        cx.notify();
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_default_association(
        &mut self,
        extension: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.association_state_mut() else {
            return;
        };
        if state.pending.is_some() || state.registration.is_err() {
            return;
        }
        let receiver = match associations::request_default(extension) {
            Ok(receiver) => receiver,
            Err(error) => {
                state.error = Some(error);
                cx.notify();
                return;
            }
        };
        state.error = None;
        state.pending = Some(extension);
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver
                .await
                .unwrap_or_else(|_| Err("系统未返回关联设置结果".to_string()));
            let _ = cx.update(|_window, app| {
                let _ = this.update(app, |this, cx| {
                    if let Some(state) = this.association_state_mut() {
                        if state.pending.is_none() || state.pending == Some(extension) {
                            *state = AssociationState::load(false);
                            state.error = result.as_ref().err().cloned();
                        }
                    }
                    match result {
                        Ok(()) => this.show_toast(
                            format!("已设置 .{extension} 的默认打开方式"),
                            ToastKind::Success,
                            cx,
                        ),
                        Err(error) => this.show_toast(error, ToastKind::Error, cx),
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn open_default_apps(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = associations::open_default_apps() {
            if let Some(state) = self.association_state_mut() {
                state.error = Some(error);
                cx.notify();
            }
        }
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.configuration.is_some() {
            self.configuration = Some(ConfigurationPage::General);
        } else if self.archive_window.is_none() {
            self.modal = Some(Modal::Settings);
            self.modal_focus.focus(window, cx);
        }
        cx.notify();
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
            .cache_dir
            .path()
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
        self.refresh_preview(cx);
        self.list_focus.focus(window, cx);
        self.present_menu(MenuKind::Row, pos, Some(row.path), window, cx);
    }

    pub fn open_more_menu(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_menu(MenuKind::More, pos, None, window, cx);
    }

    pub fn open_documents_menu(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_menu(MenuKind::Documents, pos, None, window, cx);
    }

    pub(crate) fn open_archive_sort_menu(
        &mut self,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_menu(MenuKind::Sort, pos, None, window, cx);
    }

    fn present_menu(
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
        self.menu = Some(MenuState {
            pos,
            kind,
            target_path,
            return_focus,
        });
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
                                || !crate::ui::pointer_over_window_controls(window)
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

    pub fn open_shelf_menu(
        &mut self,
        item: u64,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_shelf_item(item, window, cx);
        self.present_menu(MenuKind::Shelf(item), pos, None, window, cx);
    }

    pub fn menu_add_to_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let MenuKind::Row = menu.kind else {
            return;
        };
        let Some(path) = menu.target_path else {
            return;
        };
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let paths = if tab.selection.contains(&path) {
            tab.selected_paths()
        } else {
            vec![path]
        };
        self.shelf_add_from_archive(tab_id, paths, None, window, cx);
        cx.notify();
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
        self.show_toast("路径已复制", ToastKind::Success, cx);
    }

    pub fn menu_reveal_archive(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(tab) = self.active_tab() {
            reveal_in_file_manager(&tab.archive().display_path);
        }
        cx.notify();
    }

    pub fn remove_shelf_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(MenuState {
            kind: MenuKind::Shelf(id),
            ..
        }) = self.menu.take()
        {
            self.request_remove_shelf_item(id, window, cx);
        }
        cx.notify();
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

    pub fn add_preview_to_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let Some(path) = tab.preview_path.clone() else {
            return;
        };
        self.shelf_add_from_archive(tab_id, vec![path], None, window, cx);
    }

    pub fn unlock_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let Some(path) = tab.preview_path.clone() else {
            return;
        };
        let level_index = tab.stack.len() - 1;
        self.show_password_modal(
            PasswordPurpose::Unlock {
                tab_id,
                level_index,
                after: UnlockAfter::RefreshPreview,
            },
            "此文件已加密，请输入密码",
            window,
            cx,
        );
        let _ = path;
    }

    pub fn browse_quick_look_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quicklook) = &self.quicklook else {
            return;
        };
        if self.job.is_some() || self.modal.is_some() || !quicklook.entry.is_archive() {
            return;
        }
        let (tab_id, path) = (quicklook.tab_id, quicklook.entry.path.clone());
        self.quicklook = None;
        self.quicklook_task = None;
        self.list_focus.focus(window, cx);
        self.open_nested(tab_id, path, window, cx);
        cx.notify();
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
            "此文件已加密，请输入密码",
            window,
            cx,
        );
    }

    pub fn browse_folder_for_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let tab_id = tab.id;
        let Some(path) = tab.preview_path.clone() else {
            return;
        };
        self.open_nested(tab_id, path, window, cx);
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
