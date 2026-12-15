use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::oneshot;
use gpui_kit::*;
use zipbox_engine::{self as engine, EngineError, OverwriteMode, ProgressUpdate};

use crate::platform::{self, IslandDragEvent};

pub(crate) const FEED_WIDTH: f32 = 228.0;
pub(crate) const FEED_HEIGHT: f32 = 80.0;
pub(crate) const PANEL_WIDTH: f32 = 440.0;
pub(crate) const PANEL_HEIGHT: f32 = 588.0;
pub(crate) const TOP_MARGIN: f32 = 8.0;
pub(crate) const MAX_ITEMS: usize = 200;

const EXTRACT_SETTLE_DELAY: Duration = Duration::from_millis(140);
const DROP_FALLBACK_DELAY: Duration = Duration::from_millis(700);
const FEED_OPEN_DELAY: Duration = Duration::from_millis(160);
pub(crate) const FEED_EXIT_DURATION: Duration = Duration::from_millis(120);
const ISLAND_MORPH_DURATION: Duration = Duration::from_millis(420);
const FRAME_TIMEOUT: Duration = Duration::from_millis(100);

pub(crate) struct IslandMorph {
    pub source: Bounds<Pixels>,
    pub target: Bounds<Pixels>,
    started: Instant,
    finished: Cell<Option<oneshot::Sender<()>>>,
}

impl IslandMorph {
    pub fn progress(&self, window: &Window, cx: &App) -> f32 {
        let progress = if cx.reduce_motion() {
            1.0
        } else {
            (self.started.elapsed().as_secs_f32() / ISLAND_MORPH_DURATION.as_secs_f32()).min(1.0)
        };
        if progress < 1.0 {
            window.request_animation_frame();
        } else if let Some(finished) = self.finished.take() {
            window.on_next_frame(move |_, _| {
                let _ = finished.send(());
            });
        }
        progress
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IslandPresentation {
    Hidden,
    Feeding,
    Panel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintKind {
    External,
    Internal { count: usize },
}

pub(crate) struct StagingJob {
    pub id: u64,
    pub title: String,
    pub progress: Arc<Mutex<ProgressUpdate>>,
    pub cancel: Arc<AtomicBool>,
}

pub(crate) struct StagingResult {
    pub success: bool,
    pub message: String,
    pub path: Option<PathBuf>,
}

pub(crate) struct StagingItem {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub extracted: bool,
    pub missing: bool,
    pub pending: bool,
}

impl StagingItem {
    fn set_metadata(&mut self, metadata: Option<std::fs::Metadata>) {
        self.pending = false;
        self.is_dir = metadata.as_ref().is_some_and(|meta| meta.is_dir());
        self.size = metadata
            .filter(|meta| !meta.is_dir())
            .map_or(0, |meta| meta.len());
    }
}

pub(crate) struct DragSession {
    pub archive: Arc<engine::OpenedArchive>,
    pub paths: Vec<String>,
    pub password: Option<String>,
}

pub(crate) struct StagingStore {
    temp: Option<Arc<tempfile::TempDir>>,
    pub items: Vec<StagingItem>,
    next_id: u64,
    next_job_id: u64,
    pub presentation: IslandPresentation,
    pub hint: Option<HintKind>,
    pub drag_active: bool,
    pub confirm_clear: bool,
    pub close_confirm: bool,
    pub more_menu: bool,
    pub list_open: bool,
    pub preview_id: Option<u64>,
    pub name: Option<String>,
    pub level: engine::CompressionLevel,
    pub job: Option<StagingJob>,
    pub result: Option<StagingResult>,
    pub session: Option<DragSession>,
    pub feed_hover: bool,
    pub feed_chomp: bool,
    pub feed_generation: u64,
    pub morph: Option<Rc<IslandMorph>>,
    pub container_hover: bool,
    pub eye_x: f32,
    pub eye_y: f32,
}

struct GlobalStaging(Entity<StagingStore>);
impl Global for GlobalStaging {}

struct IslandEnabled(bool);
impl Global for IslandEnabled {}

#[derive(Default)]
struct IslandWindowState {
    current: Option<(AnyWindowHandle, IslandPresentation)>,
    opening: bool,
    feed_exit: Option<Task<()>>,
}
impl Global for IslandWindowState {}

pub(crate) fn init(cx: &mut App) -> Entity<StagingStore> {
    cx.set_global(IslandEnabled(false));
    cx.set_global(IslandWindowState::default());
    let level = cx
        .try_global::<crate::settings::Settings>()
        .map(|settings| settings.compression_level)
        .unwrap_or_default();
    let store = cx.new(|_| StagingStore::new());
    store.update(cx, |store, _| store.level = level);
    cx.set_global(GlobalStaging(store.clone()));
    store
}

pub(crate) fn enabled(cx: &App) -> bool {
    cx.try_global::<IslandEnabled>()
        .is_some_and(|state| state.0)
}

pub(crate) fn store(cx: &App) -> Entity<StagingStore> {
    cx.global::<GlobalStaging>().0.clone()
}

pub(crate) fn set_monitor(enabled_now: bool, cx: &mut App) -> Result<(), String> {
    if enabled_now == enabled(cx) {
        return Ok(());
    }
    if !enabled_now {
        platform::stop_island_drag_monitor();
        cx.set_global(IslandEnabled(false));
        let store = store(cx);
        store.update(cx, |store, cx| {
            if !store.drag_active {
                return;
            }
            store.drag_active = false;
            store.hint = None;
            store.session = None;
            store.feed_hover = false;
            store.container_hover = false;
            if store.presentation == IslandPresentation::Feeding {
                store.presentation = IslandPresentation::Hidden;
            }
            cx.notify();
        });
        sync_island(cx, false);
        return Ok(());
    }

    let (sender, mut receiver) = futures::channel::mpsc::unbounded::<IslandDragEvent>();
    platform::start_island_drag_monitor(Box::new(move |event| {
        let _ = sender.unbounded_send(event);
    }))?;
    cx.set_global(IslandEnabled(true));
    cx.spawn(async move |cx| {
        while let Some(event) = receiver.next().await {
            match event {
                IslandDragEvent::FileDragStarted => cx.update(file_drag_started),
                IslandDragEvent::PointerUp { over_island } => {
                    cx.update(|cx| pointer_up(cx, over_island));
                }
                IslandDragEvent::PointerMoved {
                    over_island,
                    eye_x,
                    eye_y,
                } => {
                    cx.update(|cx| pointer_moved(cx, over_island, eye_x, eye_y));
                }
            }
        }
    })
    .detach();
    Ok(())
}

pub(crate) fn open_panel(cx: &mut App) {
    let store = store(cx);
    if store.read(cx).presentation == IslandPresentation::Panel {
        if let Some((handle, IslandPresentation::Panel)) = cx.global::<IslandWindowState>().current
        {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        return;
    }
    store.update(cx, |store, cx| {
        store.prepare_panel();
        store.session = None;
        cx.notify();
    });
    sync_island(cx, false);
}

pub(crate) fn file_drag_started(cx: &mut App) {
    if !enabled(cx) {
        return;
    }
    let store = store(cx);
    if store.read(cx).drag_active {
        return;
    }
    let presentation = store.read(cx).presentation;
    store.update(cx, |store, cx| {
        store.drag_active = true;
        store.hint = Some(HintKind::External);
        if presentation != IslandPresentation::Panel {
            store.presentation = IslandPresentation::Feeding;
            store.feed_hover = false;
            store.feed_chomp = false;
            store.container_hover = false;
            store.eye_x = 0.0;
            store.eye_y = 0.0;
            store.feed_generation = store.feed_generation.wrapping_add(1);
        }
        cx.notify();
    });
    sync_island(cx, true);
}

pub(crate) fn internal_drag_started(cx: &mut App, count: usize, session: DragSession) {
    if !enabled(cx) {
        return;
    }
    start_internal_session(cx, count, session);
}

pub(crate) fn stage_archive_selection(cx: &mut App, count: usize, session: DragSession) {
    start_internal_session(cx, count, session);
}

fn start_internal_session(cx: &mut App, count: usize, session: DragSession) {
    let store = store(cx);
    let presentation = store.read(cx).presentation;
    store.update(cx, |store, cx| {
        store.session = Some(session);
        store.drag_active = true;
        store.hint = Some(HintKind::Internal { count });
        if presentation != IslandPresentation::Panel {
            store.presentation = IslandPresentation::Feeding;
            store.feed_hover = false;
            store.feed_chomp = false;
            store.container_hover = false;
            store.feed_generation = store.feed_generation.wrapping_add(1);
        }
        cx.notify();
    });
    sync_island(cx, true);
}

pub(crate) fn pointer_moved(cx: &mut App, over_island: bool, eye_x: f32, eye_y: f32) {
    if !enabled(cx) {
        return;
    }
    let store = store(cx);
    store.update(cx, |store, cx| {
        let eye_x = eye_x.clamp(-1.0, 1.0);
        let eye_y = eye_y.clamp(-1.0, 1.0);
        let eye_changed = (store.eye_x - eye_x).abs() > 0.02 || (store.eye_y - eye_y).abs() > 0.02;
        store.eye_x = eye_x;
        store.eye_y = eye_y;
        let over_island = over_island && store.drag_active;
        let changed = match store.presentation {
            IslandPresentation::Feeding => {
                let hover_changed = store.feed_hover != over_island;
                store.feed_hover = over_island;
                hover_changed || eye_changed
            }
            IslandPresentation::Panel => {
                let hover_changed = store.container_hover != over_island;
                store.container_hover = over_island;
                hover_changed || (eye_changed && store.items.is_empty())
            }
            IslandPresentation::Hidden => false,
        };
        if changed {
            cx.notify();
        }
    });
}

pub(crate) fn pointer_up(cx: &mut App, over_island: bool) {
    if !enabled(cx) {
        return;
    }
    let store = store(cx);
    let (presentation, has_session) = {
        let store = store.read(cx);
        if !store.drag_active {
            return;
        }
        (store.presentation, store.session.is_some())
    };

    store.update(cx, |store, cx| {
        store.eye_x = 0.0;
        store.eye_y = 0.0;
        store.drag_active = false;
        store.hint = None;
        store.feed_hover = false;
        store.container_hover = false;
        cx.notify();
    });

    match presentation {
        IslandPresentation::Hidden => {}
        IslandPresentation::Feeding => {
            if over_island {
                if has_session {
                    store.update(cx, |store, cx| {
                        store.feed_chomp = true;
                        store.feed_generation = store.feed_generation.wrapping_add(1);
                        cx.notify();
                    });
                    schedule_pending_extract(store.clone(), cx);
                } else {
                    schedule_drop_fallback(store.clone(), cx);
                }
                sync_island(cx, false);
            } else {
                store.update(cx, |store, cx| {
                    store.presentation = IslandPresentation::Hidden;
                    store.session = None;
                    store.feed_chomp = false;
                    store.feed_generation = store.feed_generation.wrapping_add(1);
                    cx.notify();
                });
                sync_island(cx, false);
                quit_if_alone(cx);
            }
        }
        IslandPresentation::Panel => {
            if over_island && has_session {
                schedule_pending_extract(store.clone(), cx);
            } else {
                store.update(cx, |store, cx| {
                    store.session = None;
                    store.more_menu = false;
                    cx.notify();
                });
            }
        }
    }
}

pub(crate) fn drop_paths(cx: &mut App, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let store = store(cx);
    if store.read(cx).job.is_some() {
        return;
    }
    let was_feeding = store.read(cx).presentation == IslandPresentation::Feeding;
    store.update(cx, |store, cx| {
        let extracted = store.session.take().is_some();
        store.drag_active = false;
        store.hint = None;
        store.feed_hover = false;
        store.container_hover = false;
        if was_feeding {
            store.begin_feed_open(cx);
        } else {
            store.presentation = IslandPresentation::Panel;
        }
        store.queue_drop(paths, extracted, cx);
        cx.notify();
    });
    if !was_feeding {
        sync_island(cx, false);
    }
}

fn schedule_pending_extract(store: Entity<StagingStore>, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(EXTRACT_SETTLE_DELAY).await;
        let pending = cx.update(|cx| {
            let store = store.read(cx);
            store.session.is_some() && store.job.is_none()
        });
        if pending {
            store.update(cx, |store, cx| {
                if let Some(session) = store.session.take() {
                    store.begin_extract(session, cx);
                }
            });
            cx.update(|cx| sync_island(cx, false));
        }
    })
    .detach();
}

fn schedule_drop_fallback(store: Entity<StagingStore>, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(DROP_FALLBACK_DELAY).await;
        let hide = cx.update(|cx| {
            let store = store.read(cx);
            store.presentation == IslandPresentation::Feeding
                && store.items.is_empty()
                && !store.drag_active
                && store.job.is_none()
                && store.session.is_none()
        });
        if hide {
            store.update(cx, |store, cx| {
                store.presentation = IslandPresentation::Hidden;
                store.feed_chomp = false;
                store.feed_generation = store.feed_generation.wrapping_add(1);
                cx.notify();
            });
            cx.update(|cx| {
                sync_island(cx, false);
                quit_if_alone(cx);
            });
        }
    })
    .detach();
}

pub(crate) fn shutdown(cx: &mut App) {
    store(cx).update(cx, |store, cx| store.clear(cx));
}

pub(crate) fn close_island(cx: &mut App) {
    let store = store(cx);
    store.update(cx, |store, cx| store.clear(cx));
    sync_island(cx, false);
    maybe_quit(cx);
}

pub(crate) fn request_close(cx: &mut App) {
    let store = store(cx);
    if store.read(cx).job.is_some() {
        return;
    }
    store.update(cx, |store, cx| store.request_close_confirm(cx));
    sync_island(cx, false);
    quit_if_alone(cx);
}

pub(crate) fn on_window_closed(cx: &mut App, id: WindowId) {
    if cx
        .global::<IslandWindowState>()
        .current
        .is_some_and(|(handle, _)| handle.window_id() == id)
    {
        cx.global_mut::<IslandWindowState>().current = None;
        store(cx).update(cx, |store, cx| store.clear(cx));
    }
    if has_real_windows(cx) {
        return;
    }
    let store = store(cx);
    if store.read(cx).presentation == IslandPresentation::Hidden {
        maybe_quit(cx);
    } else {
        store.update(cx, |_, cx| cx.notify());
    }
}

pub(crate) fn quit_if_alone(cx: &mut App) {
    let store = store(cx);
    if store.read(cx).presentation == IslandPresentation::Hidden && !has_real_windows(cx) {
        maybe_quit(cx);
    }
}

fn maybe_quit(cx: &mut App) {
    if crate::desktop::resident(cx) {
        return;
    }
    if !has_real_windows(cx) {
        cx.quit();
    }
}

fn has_real_windows(cx: &App) -> bool {
    let island = cx
        .try_global::<IslandWindowState>()
        .and_then(|state| state.current.map(|(window, _)| window.window_id()));
    cx.windows()
        .iter()
        .any(|window| Some(window.window_id()) != island)
}

pub(crate) fn sync_island(cx: &mut App, at_cursor: bool) {
    // A close or drop event can run while GPUI has temporarily borrowed the current window.
    cx.defer(move |cx| sync_island_window(cx, at_cursor));
}

fn sync_island_window(cx: &mut App, at_cursor: bool) {
    let presentation = store(cx).read(cx).presentation;
    let state = cx.global_mut::<IslandWindowState>();
    if presentation != IslandPresentation::Hidden {
        // Dropping the pending close lets the same view reverse its transition.
        state.feed_exit = None;
    }
    if state.opening {
        return;
    }
    let mut morph_source = None;
    if let Some((handle, current)) = state.current {
        if current == IslandPresentation::Feeding
            && presentation == IslandPresentation::Hidden
            && !cx.reduce_motion()
        {
            if cx.global::<IslandWindowState>().feed_exit.is_none() {
                let exit = cx.spawn(async move |cx| {
                    cx.background_executor().timer(FEED_EXIT_DURATION).await;
                    cx.update(|cx| {
                        if store(cx).read(cx).presentation == IslandPresentation::Hidden
                            && cx.global::<IslandWindowState>().current == Some((handle, current))
                        {
                            cx.global_mut::<IslandWindowState>().current = None;
                            remove_island_window(handle, cx);
                        }
                    });
                });
                cx.global_mut::<IslandWindowState>().feed_exit = Some(exit);
            }
            return;
        }
        if current == presentation {
            if at_cursor {
                let _ = handle.update(cx, |_, window, app| {
                    let feeding = current == IslandPresentation::Feeding;
                    platform::island_present(window, feeding, true);
                    #[cfg(target_os = "windows")]
                    if feeding {
                        window.bounds_changed(app);
                    }
                    #[cfg(not(target_os = "windows"))]
                    let _ = app;
                });
            }
            return;
        }
        if cfg!(target_os = "macos")
            && current == IslandPresentation::Feeding
            && presentation == IslandPresentation::Panel
            && !cx.reduce_motion()
        {
            morph_source = Some(handle);
        } else {
            cx.global_mut::<IslandWindowState>().current = None;
            remove_island_window(handle, cx);
        }
    }
    if presentation == IslandPresentation::Hidden {
        return;
    }
    let feeding = presentation == IslandPresentation::Feeding;
    cx.global_mut::<IslandWindowState>().opening = true;
    let task = crate::open_island_window(presentation, morph_source.is_none(), cx);
    cx.spawn(async move |cx| {
        let opened = task.await;
        let animation = cx.update(|cx| {
            let (Some(source), Ok(target)) = (morph_source, &opened) else {
                return None;
            };
            if store(cx).read(cx).presentation != presentation {
                return None;
            }
            let (source_bounds, target_bounds) =
                platform::prepare_island_morph(source, *target, cx)?;
            let (finished, receiver) = oneshot::channel();
            store(cx).update(cx, |store, cx| {
                store.morph = Some(Rc::new(IslandMorph {
                    source: source_bounds,
                    target: target_bounds,
                    started: Instant::now(),
                    finished: Cell::new(Some(finished)),
                }));
                cx.notify();
            });
            let _ = source.update(cx, |_, window, cx| {
                window.bounds_changed(cx);
                window.refresh();
            });
            Some(receiver)
        });
        if let Some(finished) = animation {
            // Occluded windows may stop receiving frame callbacks.
            let timeout = cx
                .background_executor()
                .timer(ISLAND_MORPH_DURATION + FRAME_TIMEOUT);
            futures::future::select(finished, timeout).await;
        }
        cx.update(|cx| {
            cx.global_mut::<IslandWindowState>().opening = false;
            match opened {
                Ok(handle) => {
                    cx.global_mut::<IslandWindowState>().current = Some((handle, presentation));
                    if store(cx).read(cx).presentation == presentation {
                        let _ = handle.update(cx, |_, window, app| {
                            platform::island_attach(window, feeding);
                            if feeding || morph_source.is_some() {
                                platform::island_present(window, feeding, true);
                            }
                            // The native present resizes the hidden window from
                            // inside this update, so its own resize callback is
                            // dropped while the app is borrowed. Refresh the
                            // cached viewport here so layout matches the window.
                            #[cfg(target_os = "windows")]
                            if feeding {
                                window.bounds_changed(app);
                            }
                            #[cfg(not(target_os = "windows"))]
                            let _ = app;
                            if !feeding && morph_source.is_some() {
                                window.activate_window();
                            }
                            window.refresh();
                        });
                    }
                    if let Some(source) = morph_source {
                        retire_overlay(source, handle, cx);
                    }
                    if store(cx).read(cx).presentation != presentation {
                        sync_island(cx, false);
                    }
                }
                Err(error) => {
                    eprintln!(
                        "{}",
                        zipbox_i18n::tf("无法打开暂存区窗口：{}", &[&error.to_string()])
                    );
                    if let Some(source) = morph_source {
                        cx.global_mut::<IslandWindowState>().current = None;
                        remove_island_window(source, cx);
                    }
                    store(cx).update(cx, |store, cx| {
                        store.presentation = IslandPresentation::Hidden;
                        store.drag_active = false;
                        store.morph = None;
                        cx.notify();
                    });
                    quit_if_alone(cx);
                }
            }
        });
    })
    .detach();
}

fn retire_overlay(source: AnyWindowHandle, target: AnyWindowHandle, cx: &mut App) {
    let Some(morph) = store(cx).read(cx).morph.clone() else {
        remove_island_window(source, cx);
        return;
    };
    // GPUI runs callbacks before drawing. Keep the overlay through the first
    // visible draw of the real panel, then release it on the following frame.
    let (painted, receiver) = oneshot::channel();
    let _ = target.update(cx, |_, window, _| {
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, _| {
                let _ = painted.send(());
            });
        });
    });
    cx.spawn(async move |cx| {
        futures::future::select(receiver, cx.background_executor().timer(FRAME_TIMEOUT)).await;
        cx.update(|cx| {
            remove_island_window(source, cx);
            store(cx).update(cx, |store, cx| {
                if store
                    .morph
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &morph))
                {
                    store.morph = None;
                    cx.notify();
                }
            });
        });
    })
    .detach();
}

fn remove_island_window(handle: AnyWindowHandle, cx: &mut App) {
    let _ = handle.update(cx, |_, window, _| {
        platform::island_hide(window);
        window.remove_window();
    });
}
impl StagingStore {
    fn new() -> Self {
        Self {
            temp: None,
            items: Vec::new(),
            next_id: 1,
            next_job_id: 1,
            presentation: IslandPresentation::Hidden,
            hint: None,
            drag_active: false,
            confirm_clear: false,
            close_confirm: false,
            more_menu: false,
            list_open: false,
            preview_id: None,
            name: None,
            level: engine::CompressionLevel::Normal,
            job: None,
            result: None,
            session: None,
            feed_hover: false,
            feed_chomp: false,
            feed_generation: 1,
            morph: None,
            container_hover: false,
            eye_x: 0.0,
            eye_y: 0.0,
        }
    }

    fn extraction_directory(&mut self) -> std::io::Result<Arc<tempfile::TempDir>> {
        if let Some(temp) = &self.temp {
            return Ok(temp.clone());
        }
        let temp = Arc::new(
            tempfile::Builder::new()
                .prefix("zipbox-staging-")
                .tempdir()?,
        );
        self.temp = Some(temp.clone());
        Ok(temp)
    }

    fn reserve_item(&mut self, path: PathBuf, extracted: bool) -> Option<&mut StagingItem> {
        if self.items.len() >= MAX_ITEMS || self.items.iter().any(|item| item.path == path) {
            return None;
        }
        self.next_id += 1;
        self.items.push(StagingItem {
            id: self.next_id,
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            path,
            is_dir: false,
            size: 0,
            extracted,
            missing: false,
            pending: true,
        });
        self.items.last_mut()
    }

    fn prepare_panel(&mut self) {
        self.presentation = IslandPresentation::Panel;
        self.hint = None;
        self.drag_active = false;
        self.confirm_clear = false;
        self.close_confirm = false;
        self.more_menu = false;
        self.list_open = false;
        self.preview_id = None;
        self.feed_hover = false;
        self.feed_chomp = false;
        self.container_hover = false;
    }

    fn queue_drop(&mut self, paths: Vec<PathBuf>, extracted: bool, cx: &mut Context<Self>) {
        self.result = None;
        self.more_menu = false;
        let temp = if extracted {
            match self.extraction_directory() {
                Ok(temp) => Some(temp),
                Err(error) => {
                    self.result = Some(StagingResult {
                        success: false,
                        message: zipbox_i18n::tf(
                            "无法创建暂存目录：{}",
                            &[&(error).to_string()[..]],
                        ),
                        path: None,
                    });
                    return;
                }
            }
        } else {
            None
        };
        // Reserve rows in drop order before the worker starts. IDs never get
        // reused, so a late result cannot repopulate a cleared panel.
        let mut pending = Vec::new();
        for source in paths {
            if self.items.len() == MAX_ITEMS {
                break;
            }
            let destination = if let Some(temp) = &temp {
                let Some(name) = source.file_name() else {
                    continue;
                };
                temp.path()
                    .join(format!("drop-{}", self.next_id + 1))
                    .join(name)
            } else {
                source.clone()
            };
            if let Some(item) = self.reserve_item(destination, extracted) {
                pending.push((item.id, source, item.path.clone()));
            }
        }
        if pending.is_empty() {
            return;
        }
        let worker = cx.background_executor().spawn(async move {
            let _keep_alive = temp;
            pending
                .into_iter()
                .map(|(id, source, path)| {
                    let result = stage_file(&source, &path);
                    (id, result)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = worker.await;
            let _ = this.update(cx, |store, cx| {
                for (id, result) in results {
                    store.finish_drop_item(id, result);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_drop_item(&mut self, id: u64, result: std::io::Result<Option<std::fs::Metadata>>) {
        let Some(index) = self.items.iter().position(|item| item.id == id) else {
            return;
        };
        match result {
            Ok(metadata) => self.items[index].set_metadata(metadata),
            Err(error) => {
                let item = self.items.remove(index);
                self.result = Some(StagingResult {
                    success: false,
                    message: zipbox_i18n::tf(
                        "无法暂存 {}：{}",
                        &[&(item.name).to_string()[..], &(error).to_string()[..]],
                    ),
                    path: None,
                });
            }
        }
    }

    pub(crate) fn remove_item(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.items.iter().position(|item| item.id == id) else {
            return;
        };
        let item = self.items.remove(index);
        if item.extracted {
            remove_path(&item.path);
        }
        if self.preview_id == Some(id) {
            self.preview_id = None;
        }
        if self.items.is_empty() {
            self.result = None;
            self.confirm_clear = false;
            self.close_confirm = false;
            self.list_open = false;
            self.preview_id = None;
        }
        cx.notify();
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.job = None;
        self.items.clear();
        self.session = None;
        self.hint = None;
        self.drag_active = false;
        self.confirm_clear = false;
        self.close_confirm = false;
        self.more_menu = false;
        self.list_open = false;
        self.preview_id = None;
        self.name = None;
        self.result = None;
        self.presentation = IslandPresentation::Hidden;
        self.feed_hover = false;
        self.feed_chomp = false;
        self.feed_generation = self.feed_generation.wrapping_add(1);
        self.morph = None;
        self.container_hover = false;
        self.eye_x = 0.0;
        self.eye_y = 0.0;
        self.temp = None;
        cx.notify();
    }

    pub(crate) fn begin_extract(&mut self, session: DragSession, cx: &mut Context<Self>) {
        if self.job.is_some() {
            self.result = Some(StagingResult {
                success: false,
                message: zipbox_i18n::tr("请等待当前任务完成").to_string(),
                path: None,
            });
            cx.notify();
            return;
        }
        let available = MAX_ITEMS.saturating_sub(self.items.len());
        let mut paths = session.paths;
        if paths.len() > available {
            paths.truncate(available);
        }
        if paths.is_empty() {
            self.result = Some(StagingResult {
                success: false,
                message: zipbox_i18n::tr("暂存区已满，请先清理").to_string(),
                path: None,
            });
            cx.notify();
            return;
        }

        let temp = match self.extraction_directory() {
            Ok(temp) => temp,
            Err(error) => {
                self.prepare_panel();
                self.result = Some(StagingResult {
                    success: false,
                    message: zipbox_i18n::tf("无法创建暂存目录：{}", &[&(error).to_string()[..]]),
                    path: None,
                });
                cx.notify();
                return;
            }
        };
        self.next_id += 1;
        let dest = temp.path().join(format!("archive-{}", self.next_id));
        let archive = session.archive;
        let password = session.password;
        let title = zipbox_i18n::tf("正在解压 {} 项", &[&(paths.len()).to_string()[..]]);
        self.prepare_panel();
        self.result = None;
        let progress = Arc::new(Mutex::new(ProgressUpdate {
            current: zipbox_i18n::tr("准备解压…").to_string(),
            ..Default::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        self.job = Some(StagingJob {
            id: job_id,
            title: title.clone(),
            progress: progress.clone(),
            cancel: cancel.clone(),
        });

        let thread_dest = dest.clone();
        let thread_paths = paths.clone();
        let thread_progress = progress.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _temp = temp;
            let mut update = |update: ProgressUpdate| {
                if let Ok(mut slot) = thread_progress.lock() {
                    *slot = update;
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine::extract_archive(
                    &archive,
                    &thread_dest,
                    Some(&thread_paths),
                    OverwriteMode::Rename,
                    password.as_deref(),
                    &mut update,
                    &cancel,
                )
            }))
            .unwrap_or_else(|_| Err(EngineError::message(zipbox_i18n::tr("解压意外中止"))));
            let _ = sender.send(result);
        });

        let store = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(90))
                    .await;
                match receiver.try_recv() {
                    Ok(result) => {
                        let _ = store.update(cx, |store, cx| {
                            if store.job.as_ref().map(|job| job.id) != Some(job_id) {
                                return;
                            }
                            store.finish_extract(dest.clone(), paths.clone(), result, cx);
                        });
                        cx.update(|cx| sync_island(cx, false));
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        let _ = store.update(cx, |store, cx| {
                            if store.job.as_ref().map(|job| job.id) == Some(job_id) {
                                cx.notify();
                            }
                        });
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
        })
        .detach();
    }

    fn finish_extract(
        &mut self,
        dest: PathBuf,
        paths: Vec<String>,
        result: engine::EngineResult<engine::ExtractReport>,
        cx: &mut Context<Self>,
    ) {
        self.job = None;
        match result {
            Ok(_) => {
                let mut added = 0;
                for path in paths {
                    let extracted = dest.join(&path);
                    if let Ok(metadata) = std::fs::metadata(&extracted)
                        && let Some(item) = self.reserve_item(extracted, true)
                    {
                        item.set_metadata(Some(metadata));
                        added += 1;
                    }
                }
                self.prepare_panel();
                if added == 0 {
                    self.result = Some(StagingResult {
                        success: false,
                        message: zipbox_i18n::tr("没有可加入暂存区的文件").to_string(),
                        path: None,
                    });
                }
            }
            Err(EngineError::Cancelled) => {
                self.result = Some(StagingResult {
                    success: false,
                    message: zipbox_i18n::tr("解压已取消").to_string(),
                    path: None,
                });
            }
            Err(error) => {
                self.result = Some(StagingResult {
                    success: false,
                    message: zipbox_i18n::tf("解压失败：{}", &[&(error).to_string()[..]]),
                    path: None,
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn start_compression(
        &mut self,
        format: engine::CreateFormat,
        cx: &mut Context<Self>,
    ) {
        if self.job.is_some() || self.items.iter().any(|item| item.pending) {
            return;
        }
        for item in &mut self.items {
            item.missing = !item.path.exists();
        }
        let missing = self.items.iter().filter(|item| item.missing).count();
        let sources: Vec<PathBuf> = self
            .items
            .iter()
            .filter(|item| !item.missing)
            .map(|item| item.path.clone())
            .collect();
        if sources.is_empty() {
            self.result = Some(StagingResult {
                success: false,
                message: zipbox_i18n::tr("暂存区没有可用文件").to_string(),
                path: None,
            });
            cx.notify();
            return;
        }

        let name = self.archive_name();
        let parent = self
            .items
            .iter()
            .find(|item| !item.extracted)
            .and_then(|item| item.path.parent().map(Path::to_path_buf))
            .or_else(dirs::download_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let extension = format.extension();
        let mut final_dest = parent.join(format!("{name}.{extension}"));
        for index in 2.. {
            if !final_dest.exists() {
                break;
            }
            final_dest = parent.join(format!("{name} ({index}).{extension}"));
        }
        let settings = cx
            .try_global::<crate::settings::Settings>()
            .cloned()
            .unwrap_or_default();
        let options = engine::CreateOptions {
            sources,
            dest: final_dest.clone(),
            format,
            level: self.level,
            zip_method: settings.compression_method,
            password: None,
            split_bytes: None,
            include_hidden: settings.compression_include_hidden,
            exclude_junk: settings.compression_exclude_junk,
        };
        let title = zipbox_i18n::tf("正在压缩为 {}", &[&(format.label()).to_string()[..]]);
        self.result = None;
        self.more_menu = false;
        let progress = Arc::new(Mutex::new(ProgressUpdate {
            current: zipbox_i18n::tr("准备压缩…").to_string(),
            ..Default::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        self.next_job_id += 1;
        let job_id = self.next_job_id;
        self.job = Some(StagingJob {
            id: job_id,
            title,
            progress: progress.clone(),
            cancel: cancel.clone(),
        });

        let thread_progress = progress.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut update = |update: ProgressUpdate| {
                if let Ok(mut slot) = thread_progress.lock() {
                    *slot = update;
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine::create_staged_archive(&options, &mut update, &cancel)
            }))
            .unwrap_or_else(|_| Err(EngineError::message(zipbox_i18n::tr("压缩意外中止"))));
            let _ = sender.send(result);
        });

        let store = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(90))
                    .await;
                match receiver.try_recv() {
                    Ok(result) => {
                        let _ = store.update(cx, |store, cx| {
                            if store.job.as_ref().map(|job| job.id) != Some(job_id) {
                                return;
                            }
                            store.finish_compression(final_dest.clone(), missing, result, cx);
                        });
                        cx.update(|cx| sync_island(cx, false));
                        break;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        let _ = store.update(cx, |store, cx| {
                            if store.job.as_ref().map(|job| job.id) == Some(job_id) {
                                cx.notify();
                            }
                        });
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
        })
        .detach();
    }

    fn finish_compression(
        &mut self,
        dest: PathBuf,
        missing: usize,
        result: engine::EngineResult<engine::CreateResult>,
        cx: &mut Context<Self>,
    ) {
        self.job = None;
        match result {
            Ok(created) => {
                let mut message =
                    zipbox_i18n::tf("已创建 {}", &[&(created.path.display()).to_string()[..]]);
                if missing > 0 {
                    message.push_str(&zipbox_i18n::tf(
                        "（跳过 {} 个失效项）",
                        &[&(missing).to_string()[..]],
                    ));
                }
                self.result = Some(StagingResult {
                    success: true,
                    message,
                    path: Some(if created.path.as_os_str().is_empty() {
                        dest
                    } else {
                        created.path
                    }),
                });
            }
            Err(EngineError::Cancelled) => {
                self.result = Some(StagingResult {
                    success: false,
                    message: zipbox_i18n::tr("压缩已取消").to_string(),
                    path: None,
                });
            }
            Err(error) => {
                self.result = Some(StagingResult {
                    success: false,
                    message: zipbox_i18n::tf("压缩失败：{}", &[&(error).to_string()[..]]),
                    path: None,
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn begin_feed_open(&mut self, cx: &mut Context<Self>) {
        self.feed_chomp = true;
        self.feed_generation = self.feed_generation.wrapping_add(1);
        let generation = self.feed_generation;
        cx.notify();
        let store = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(FEED_OPEN_DELAY).await;
            let opened = store
                .update(cx, |store, cx| {
                    if store.feed_generation == generation
                        && store.presentation == IslandPresentation::Feeding
                    {
                        store.presentation = IslandPresentation::Panel;
                        store.feed_chomp = false;
                        store.feed_hover = false;
                        store.container_hover = false;
                        cx.notify();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if opened {
                cx.update(|cx| sync_island(cx, false));
            }
        })
        .detach();
    }

    pub(crate) fn cancel_job(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub(crate) fn request_close_confirm(&mut self, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            self.clear(cx);
            return;
        }
        self.confirm_clear = false;
        self.more_menu = false;
        self.close_confirm = true;
        cx.notify();
    }

    pub(crate) fn cancel_clear(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear = false;
        self.close_confirm = false;
        cx.notify();
    }
}

fn stage_file(source: &Path, path: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    if source != path {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::rename(source, path).is_err() {
            std::fs::copy(source, path)?;
        }
    }
    Ok(std::fs::metadata(path).ok())
}

fn remove_path(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

impl StagingStore {
    pub(crate) fn archive_name(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        match self.items.as_slice() {
            [item] if !item.is_dir => item
                .path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| zipbox_i18n::tr("归档").to_string()),
            _ => zipbox_i18n::tr("暂存文件").to_string(),
        }
    }

    pub(crate) fn set_name(&mut self, name: &str, cx: &mut Context<Self>) {
        let trimmed = name.trim();
        self.name = (!trimmed.is_empty()).then(|| trimmed.to_string());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ITEMS, StagingStore, stage_file};

    #[test]
    fn drop_reservations_preserve_order_limit_and_ignore_late_results() {
        let mut store = StagingStore::new();
        let first = store.reserve_item("0".into(), false).unwrap().id;
        assert!(store.reserve_item("0".into(), false).is_none());
        for index in 1..MAX_ITEMS {
            store.reserve_item(index.to_string().into(), false).unwrap();
        }
        assert!(store.reserve_item("extra".into(), false).is_none());
        let last = store.items.last().unwrap().id;
        store.finish_drop_item(last, Ok(None));
        assert!(store.items[0].pending);
        assert!(!store.items[MAX_ITEMS - 1].pending);

        store.items.clear();
        store.reserve_item("0".into(), false).unwrap();
        store.finish_drop_item(first, Err(std::io::Error::other("stale")));
        assert_eq!(store.items.len(), 1);
        assert!(store.items[0].pending);
        assert!(store.result.is_none());
    }

    #[test]
    fn only_internal_drops_move_the_file() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("file");
        std::fs::write(&source, b"data").unwrap();
        assert_eq!(stage_file(&source, &source).unwrap().unwrap().len(), 4);
        assert!(source.exists());
        let destination = temp.path().join("drop/file");
        stage_file(&source, &destination).unwrap();
        assert_eq!(std::fs::read(destination).unwrap(), b"data");
    }
}
