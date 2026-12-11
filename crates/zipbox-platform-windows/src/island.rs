use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND as ComHwnd, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize,
    OleUninitialize, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::core::{Ref, Result, implement, w};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use zipbox_platform::IslandDragEvent;

const TOP_MARGIN_LOGICAL: i32 = 8;
const DRAG_THRESHOLD_SQUARED: i64 = 36;
const PROBE_INTERVAL: Duration = Duration::from_millis(160);
const MOVE_EMIT_INTERVAL: Duration = Duration::from_millis(50);
const PROBE_SIZE: i32 = 32;
const PROBE_TIMEOUT_MS: u32 = 48;
const WM_PROBE: u32 = WM_APP + 1;
const WM_HIDE_PROBE: u32 = WM_APP + 2;
const PROBE_TIMER: usize = 1;

static ISLAND_HWND: AtomicIsize = AtomicIsize::new(0);
static PROBE_HWND: AtomicIsize = AtomicIsize::new(0);
static PROBE_GENERATION: AtomicUsize = AtomicUsize::new(0);
static MONITOR: OnceLock<Mutex<MonitorState>> = OnceLock::new();

struct MonitorState {
    callback: Box<dyn Fn(IslandDragEvent) + Send + Sync>,
    button_down: bool,
    generation: usize,
    source_thread: u32,
    detected: bool,
    rejected: bool,
    start: POINT,
    last_probe: Instant,
    last_move_emit: Instant,
}

fn log(_message: impl AsRef<str>) {
    #[cfg(debug_assertions)]
    {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("zipbox-island.log"))
        {
            let _ = file.write_all(format!("[monitor] {}\n", _message.as_ref()).as_bytes());
        }
    }
}

pub fn attach_island(hwnd: isize) {
    ISLAND_HWND.store(hwnd, Ordering::SeqCst);
}

pub fn present_island(hwnd: isize, visible: bool, on_cursor_monitor: bool) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd as HWND, &mut rect) == 0 {
            return false;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let monitor = if on_cursor_monitor {
            let mut cursor = POINT::default();
            if GetCursorPos(&mut cursor) == 0 {
                return false;
            }
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST)
        };
        if monitor.is_null() {
            return false;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        let dpi = GetDpiForWindow(hwnd as HWND).max(96) as i32;
        let margin = TOP_MARGIN_LOGICAL * dpi / 96;
        let x = info.rcWork.left + (info.rcWork.right - info.rcWork.left - width) / 2;
        let y = info.rcWork.top + margin;
        let mut flags = SWP_NOACTIVATE;
        if visible {
            flags |= SWP_SHOWWINDOW;
        }
        SetWindowPos(hwnd as HWND, HWND_TOPMOST, x, y, width, height, flags) != 0
    }
}

pub fn hide_island(hwnd: isize) {
    if hwnd != 0 {
        unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
    }
}

pub fn start_drag_monitor(
    callback: Box<dyn Fn(IslandDragEvent) + Send + Sync>,
) -> std::result::Result<(), String> {
    if MONITOR.get().is_some() {
        return Ok(());
    }
    MONITOR
        .set(Mutex::new(MonitorState {
            callback,
            button_down: false,
            generation: 0,
            source_thread: 0,
            detected: false,
            rejected: false,
            start: POINT::default(),
            last_probe: Instant::now(),
            last_move_emit: Instant::now(),
        }))
        .map_err(|_| "拖动监听状态已初始化".to_string())?;

    let (ready, started) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("zipbox-island-drop-probe".into())
        .spawn(move || run_probe_thread(ready))
        .map_err(|error| error.to_string())?;
    started
        .recv_timeout(Duration::from_secs(3))
        .map_err(|error| error.to_string())??;

    let (ready, started) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("zipbox-island-monitor".into())
        .spawn(move || unsafe {
            let hook = SetWindowsHookExW(
                WH_MOUSE_LL,
                Some(mouse_hook),
                GetModuleHandleW(std::ptr::null()),
                0,
            );
            if hook.is_null() {
                let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                return;
            }
            log("mouse hook installed");
            let _ = ready.send(Ok(()));
            message_loop();
            UnhookWindowsHookEx(hook);
        })
        .map_err(|error| error.to_string())?;
    let result = started
        .recv_timeout(Duration::from_secs(3))
        .map_err(|error| error.to_string())?;
    if result.is_err() {
        let probe = PROBE_HWND.load(Ordering::SeqCst) as HWND;
        unsafe { PostMessageW(probe, WM_CLOSE, 0, 0) };
    }
    result
}

fn message_loop() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn run_probe_thread(ready: mpsc::SyncSender<std::result::Result<(), String>>) {
    unsafe {
        if let Err(error) = OleInitialize(None) {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
        match create_probe_window() {
            Ok(hwnd) => {
                PROBE_HWND.store(hwnd as isize, Ordering::SeqCst);
                log("OLE file-format probe ready");
                if ready.send(Ok(())).is_ok() {
                    message_loop();
                }
                PROBE_HWND.store(0, Ordering::SeqCst);
                let _ = RevokeDragDrop(ComHwnd(hwnd));
                DestroyWindow(hwnd);
            }
            Err(error) => {
                let _ = ready.send(Err(error));
            }
        }
        OleUninitialize();
    }
}

fn create_probe_window() -> std::result::Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(probe_wndproc),
            hInstance: instance,
            lpszClassName: w!("ZipBox.FileDragProbe").as_ptr(),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&class) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.lpszClassName,
            w!("").as_ptr(),
            WS_POPUP,
            0,
            0,
            PROBE_SIZE,
            PROBE_SIZE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA) == 0 {
            let error = std::io::Error::last_os_error().to_string();
            DestroyWindow(hwnd);
            return Err(error);
        }
        let target: IDropTarget = FileDragProbe.into();
        if let Err(error) = RegisterDragDrop(ComHwnd(hwnd), &target) {
            DestroyWindow(hwnd);
            return Err(error.to_string());
        }
        Ok(hwnd)
    }
}

fn source_can_drag(thread: u32) -> bool {
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    let moving_or_menu = GUI_INMOVESIZE | GUI_INMENUMODE | GUI_SYSTEMMENUMODE | GUI_POPUPMENUMODE;
    (unsafe { GetGUIThreadInfo(thread, &mut info) != 0 })
        && !info.hwndCapture.is_null()
        && info.flags & moving_or_menu == 0
}

unsafe extern "system" fn probe_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PROBE => {
            let source_thread = MONITOR.get().and_then(|monitor| {
                let state = monitor.lock().ok()?;
                (state.button_down
                    && state.generation == wparam
                    && !state.detected
                    && !state.rejected
                    && state.source_thread != 0)
                    .then_some(state.source_thread)
            });
            if source_thread.is_some_and(source_can_drag) {
                let mut cursor = POINT::default();
                unsafe {
                    if GetCursorPos(&mut cursor) != 0 && !cursor_over_island(cursor) {
                        PROBE_GENERATION.store(wparam, Ordering::SeqCst);
                        // OLE resolves the drop target under the cursor during the drag loop.
                        SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            cursor.x - PROBE_SIZE / 2,
                            cursor.y - PROBE_SIZE / 2,
                            PROBE_SIZE,
                            PROBE_SIZE,
                            SWP_SHOWWINDOW | SWP_NOACTIVATE,
                        );
                        if SetTimer(hwnd, PROBE_TIMER, PROBE_TIMEOUT_MS, None) == 0 {
                            ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                }
            }
            0
        }
        WM_HIDE_PROBE => {
            if PROBE_GENERATION.load(Ordering::SeqCst) == wparam {
                unsafe {
                    KillTimer(hwnd, PROBE_TIMER);
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
            0
        }
        WM_TIMER if wparam == PROBE_TIMER => {
            unsafe {
                KillTimer(hwnd, PROBE_TIMER);
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[implement(IDropTarget)]
struct FileDragProbe;

impl IDropTarget_Impl for FileDragProbe_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        reject_drop(effect);
        let generation = PROBE_GENERATION.load(Ordering::SeqCst);
        let hwnd = PROBE_HWND.load(Ordering::SeqCst) as HWND;
        unsafe {
            KillTimer(hwnd, PROBE_TIMER);
            ShowWindow(hwnd, SW_HIDE);
        }
        let files = data.as_ref().is_some_and(offers_files);
        resolve_probe(generation, files);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        reject_drop(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        Ok(())
    }

    fn Drop(
        &self,
        _: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        reject_drop(effect);
        Ok(())
    }
}

fn reject_drop(effect: *mut DROPEFFECT) {
    if let Some(effect) = unsafe { effect.as_mut() } {
        *effect = DROPEFFECT_NONE;
    }
}

fn offers_files(data: &IDataObject) -> bool {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe { data.QueryGetData(&format).0 == 0 }
}

fn resolve_probe(generation: usize, files: bool) {
    if let Some(monitor) = MONITOR.get()
        && let Ok(mut state) = monitor.lock()
        && state.button_down
        && state.generation == generation
        && !state.detected
        && !state.rejected
    {
        state.detected = files;
        state.rejected = !files;
        if files {
            (state.callback)(IslandDragEvent::FileDragStarted);
        }
    }
    log(format!("active OLE drag offers files={files}"));
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(monitor) = MONITOR.get()
        && let Ok(mut state) = monitor.lock()
    {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        let probe = PROBE_HWND.load(Ordering::SeqCst) as HWND;
        match wparam as u32 {
            WM_LBUTTONDOWN => {
                let mut process = 0;
                let thread =
                    unsafe { GetWindowThreadProcessId(WindowFromPoint(info.pt), &mut process) };
                state.button_down = true;
                state.generation = state.generation.wrapping_add(1);
                state.source_thread = if process == std::process::id() {
                    0
                } else {
                    thread
                };
                state.detected = false;
                state.rejected = false;
                state.start = info.pt;
                state.last_probe = Instant::now() - PROBE_INTERVAL;
                state.last_move_emit = Instant::now() - MOVE_EMIT_INTERVAL;
            }
            WM_MOUSEMOVE if state.button_down => {
                let now = Instant::now();
                let dx = i64::from(info.pt.x) - i64::from(state.start.x);
                let dy = i64::from(info.pt.y) - i64::from(state.start.y);
                let over_island = cursor_over_island(info.pt);
                if !over_island
                    && !probe.is_null()
                    && state.source_thread != 0
                    && !state.detected
                    && !state.rejected
                    && dx * dx + dy * dy >= DRAG_THRESHOLD_SQUARED
                    && state.last_probe.elapsed() >= PROBE_INTERVAL
                {
                    state.last_probe = now;
                    unsafe { PostMessageW(probe, WM_PROBE, state.generation, 0) };
                }
                if state.last_move_emit.elapsed() >= MOVE_EMIT_INTERVAL {
                    state.last_move_emit = now;
                    let (eye_x, eye_y) = island_eye_vector(info.pt);
                    (state.callback)(IslandDragEvent::PointerMoved {
                        over_island,
                        eye_x,
                        eye_y,
                    });
                }
            }
            WM_LBUTTONUP => {
                state.button_down = false;
                if !probe.is_null() {
                    unsafe { PostMessageW(probe, WM_HIDE_PROBE, state.generation, 0) };
                }
                (state.callback)(IslandDragEvent::PointerUp {
                    over_island: cursor_over_island(info.pt),
                });
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn island_eye_vector(point: POINT) -> (f32, f32) {
    let hwnd = ISLAND_HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        return (0.0, 0.0);
    }
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd as HWND, &mut rect) == 0 {
            return (0.0, 0.0);
        }
        let center_x = (rect.left + rect.right) as f32 / 2.0;
        let center_y = (rect.top + rect.bottom) as f32 / 2.0;
        let half_width = ((rect.right - rect.left) as f32 / 2.0).max(1.0);
        let half_height = ((rect.bottom - rect.top) as f32 / 2.0).max(1.0);
        (
            ((point.x as f32 - center_x) / half_width).clamp(-1.0, 1.0),
            ((point.y as f32 - center_y) / half_height).clamp(-1.0, 1.0),
        )
    }
}

fn cursor_over_island(point: POINT) -> bool {
    let hwnd = ISLAND_HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        return false;
    }
    unsafe { WindowFromPoint(point) == hwnd as HWND }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::IBindCtx;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, IShellItem, SHCreateDataObject, SHCreateItemFromParsingName,
    };
    use windows::core::HSTRING;

    #[test]
    fn only_current_file_data_objects_match() {
        unsafe {
            OleInitialize(None).unwrap();
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("drag-fixture.txt");
            std::fs::write(&path, b"fixture").unwrap();
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None::<&IBindCtx>)
                    .unwrap();
            let files: IDataObject = item
                .BindToHandler(None::<&IBindCtx>, &BHID_DataObject)
                .unwrap();
            let empty: IDataObject = SHCreateDataObject(None, None, None::<&IDataObject>).unwrap();
            assert!(offers_files(&files));
            assert!(!offers_files(&empty));
            let probe = create_probe_window().unwrap();
            assert_eq!(IsWindowVisible(probe), 0);
            RevokeDragDrop(ComHwnd(probe)).unwrap();
            DestroyWindow(probe);
            drop(empty);
            drop(files);
            drop(item);
            OleUninitialize();
        }
    }
}
