use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND as ComHwnd, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize,
    OleUninitialize, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::core::{Ref, Result, implement, w};
use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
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
// Visible pill bounds inside the feed window, in logical pixels: the layout
// grows to 194x54 on hover and down to 186x48 while feeding, anchored 0..10px
// from the client top.
const PILL_HIT_WIDTH: f32 = 194.0;
const PILL_HIT_HEIGHT: f32 = 64.0;
const ISLAND_HIT_SUBCLASS_ID: usize = 0x5A42;

static ISLAND_HWND: AtomicIsize = AtomicIsize::new(0);
static PROBE_HWND: AtomicIsize = AtomicIsize::new(0);
static PROBE_GENERATION: AtomicUsize = AtomicUsize::new(0);
static MONITOR: Mutex<Option<MonitorState>> = Mutex::new(None);
static MONITOR_THREADS: Mutex<Option<MonitorThreads>> = Mutex::new(None);

struct MonitorThreads {
    probe: Option<(JoinHandle<()>, isize)>,
    hook: Option<(JoinHandle<()>, u32)>,
}

impl Drop for MonitorThreads {
    fn drop(&mut self) {
        if let Some((_, thread_id)) = &self.hook {
            unsafe { PostThreadMessageW(*thread_id, WM_QUIT, 0, 0) };
        }
        if let Some((_, hwnd)) = &self.probe {
            unsafe { PostMessageW(*hwnd as HWND, WM_CLOSE, 0, 0) };
        }
        if let Some((hook, _)) = self.hook.take() {
            let _ = hook.join();
        }
        if let Some((probe, _)) = self.probe.take() {
            let _ = probe.join();
        }
    }
}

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

pub fn attach_island(hwnd: isize, feeding: bool) {
    ISLAND_HWND.store(hwnd, Ordering::SeqCst);
    if hwnd == 0 || !feeding {
        return;
    }
    let hwnd = hwnd as HWND;
    unsafe {
        // Only the visible pill may receive mouse input; the transparent
        // padding must fall through so hover and drop state match what the
        // user sees. The subclass also makes the whole window client area.
        SetWindowSubclass(hwnd, Some(island_hit_test), ISLAND_HIT_SUBCLASS_ID, 0);
        clear_window_accent(hwnd);
    }
}

// GPUI marks transparent windows with a composition accent whose border flag
// paints a 1px light line along the top edge.
unsafe fn clear_window_accent(hwnd: HWND) {
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttributeData {
        attribute: u32,
        data: *mut core::ffi::c_void,
        size: usize,
    }
    unsafe {
        let module = GetModuleHandleW(windows_sys::w!("user32.dll"));
        if module.is_null() {
            return;
        }
        let Some(raw) = GetProcAddress(module, windows_sys::s!("SetWindowCompositionAttribute"))
        else {
            return;
        };
        let set: unsafe extern "system" fn(HWND, *mut WindowCompositionAttributeData) -> i32 =
            std::mem::transmute(raw);
        let accent = AccentPolicy {
            state: 0,
            flags: 0,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttributeData {
            attribute: 0x13,
            data: &accent as *const _ as *mut _,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        let _ = set(hwnd, &mut data);
    }
}

unsafe extern "system" fn island_hit_test(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_NCCALCSIZE && wparam != 0 {
        return 0;
    }
    if message == WM_NCHITTEST {
        let x = (lparam as i32 & 0xFFFF) as i16 as i32;
        let y = ((lparam as i32 >> 16) & 0xFFFF) as i16 as i32;
        if !unsafe { pill_contains_screen_point(hwnd, x, y) } {
            return HTTRANSPARENT as LRESULT;
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

unsafe fn pill_contains_screen_point(hwnd: HWND, x: i32, y: i32) -> bool {
    let mut client = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return true;
    }
    let mut origin = POINT::default();
    if unsafe { ClientToScreen(hwnd, &mut origin) } == 0 {
        return true;
    }
    let scale = (unsafe { GetDpiForWindow(hwnd) }.max(96)) as f32 / 96.0;
    let width = (PILL_HIT_WIDTH * scale).round() as i32;
    let height = (PILL_HIT_HEIGHT * scale).round() as i32;
    let left = origin.x + ((client.right - client.left) - width) / 2;
    let top = origin.y;
    x >= left && x < left + width && y >= top && y < top + height
}

pub fn present_island(
    hwnd: isize,
    feeding: bool,
    on_cursor_monitor: bool,
    feed_size: (f32, f32),
) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        if !feeding {
            return SetWindowPos(
                hwnd as HWND,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
            ) != 0;
        }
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
        // The GPUI window is created hidden, so its native rect is still the
        // system default until GPUI applies the requested bounds. Size it
        // explicitly from the feed layout instead of trusting GetWindowRect.
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) != 0 {
            let dpi = GetDpiForWindow(hwnd as HWND).max(96);
            dpi_x = dpi;
            dpi_y = dpi;
        }
        let scale_x = dpi_x.max(96) as f32 / 96.0;
        let scale_y = dpi_y.max(96) as f32 / 96.0;
        let client_width = (feed_size.0 * scale_x).round().max(1.0) as i32;
        let client_height = (feed_size.1 * scale_y).round().max(1.0) as i32;
        // The feed layout is measured in client pixels, so grow the window rect
        // by its own invisible frame. Measuring the current window works for
        // the DWM popup border, which `AdjustWindowRectEx` reports inaccurately.
        let (mut frame_width, mut frame_height) = (0i32, 0i32);
        let mut window_rect = RECT::default();
        let mut client_rect = RECT::default();
        if GetWindowRect(hwnd as HWND, &mut window_rect) != 0
            && GetClientRect(hwnd as HWND, &mut client_rect) != 0
        {
            let current_dpi = GetDpiForWindow(hwnd as HWND).max(96) as f32;
            frame_width = ((window_rect.right - window_rect.left)
                - (client_rect.right - client_rect.left))
                .max(0);
            frame_height = ((window_rect.bottom - window_rect.top)
                - (client_rect.bottom - client_rect.top))
                .max(0);
            let rescale = dpi_x.max(96) as f32 / current_dpi;
            if rescale != 1.0 {
                frame_width = (frame_width as f32 * rescale).round() as i32;
                frame_height = (frame_height as f32 * rescale).round() as i32;
            }
        }
        let width = client_width + frame_width;
        let height = client_height + frame_height;
        let margin = (TOP_MARGIN_LOGICAL as f32 * scale_y).round() as i32;
        let x = info.rcWork.left + (info.rcWork.right - info.rcWork.left - width) / 2;
        let y = info.rcWork.top + margin;
        SetWindowPos(
            hwnd as HWND,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) != 0
    }
}

pub fn hide_island(hwnd: isize) {
    if hwnd != 0 {
        let _ = ISLAND_HWND.compare_exchange(hwnd, 0, Ordering::SeqCst, Ordering::SeqCst);
        unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
    }
}

pub fn start_drag_monitor(
    callback: Box<dyn Fn(IslandDragEvent) + Send + Sync>,
) -> std::result::Result<(), String> {
    let mut threads = MONITOR_THREADS.lock().map_err(|error| error.to_string())?;
    if threads.is_some() {
        return Ok(());
    }
    *MONITOR.lock().map_err(|error| error.to_string())? = Some(MonitorState {
        callback,
        button_down: false,
        generation: 0,
        source_thread: 0,
        detected: false,
        rejected: false,
        start: POINT::default(),
        last_probe: Instant::now(),
        last_move_emit: Instant::now(),
    });
    match start_monitor_threads() {
        Ok(started) => {
            *threads = Some(started);
            Ok(())
        }
        Err(error) => {
            MONITOR
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            Err(error)
        }
    }
}

pub fn stop_drag_monitor() {
    let mut threads = MONITOR_THREADS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    MONITOR
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    // Join both loops before permitting another start, so queued probe messages
    // and the old hook cannot be delivered to the replacement callback.
    drop(threads.take());
    PROBE_GENERATION.store(0, Ordering::SeqCst);
}

fn start_monitor_threads() -> std::result::Result<MonitorThreads, String> {
    let (ready, started) = mpsc::sync_channel(1);
    let probe = thread::Builder::new()
        .name("zipbox-island-drop-probe".into())
        .spawn(move || run_probe_thread(ready))
        .map_err(|error| error.to_string())?;
    let probe_hwnd = match started
        .recv()
        .map_err(|error| error.to_string())
        .and_then(|result| result)
    {
        Ok(hwnd) => hwnd,
        Err(error) => {
            let _ = probe.join();
            return Err(error);
        }
    };
    let mut threads = MonitorThreads {
        probe: Some((probe, probe_hwnd)),
        hook: None,
    };

    let (ready, started) = mpsc::sync_channel(1);
    let hook_thread = thread::Builder::new()
        .name("zipbox-island-monitor".into())
        .spawn(move || unsafe {
            // Establish the queue before publishing the thread ID for shutdown.
            let mut message = MSG::default();
            PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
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
            if ready.send(Ok(GetCurrentThreadId())).is_ok() {
                message_loop();
            }
            UnhookWindowsHookEx(hook);
        })
        .map_err(|error| error.to_string())?;
    let hook_id = match started
        .recv()
        .map_err(|error| error.to_string())
        .and_then(|result| result)
    {
        Ok(id) => id,
        Err(error) => {
            let _ = hook_thread.join();
            return Err(error);
        }
    };
    threads.hook = Some((hook_thread, hook_id));
    Ok(threads)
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

fn run_probe_thread(ready: mpsc::SyncSender<std::result::Result<isize, String>>) {
    unsafe {
        if let Err(error) = OleInitialize(None) {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
        match create_probe_window() {
            Ok(hwnd) => {
                PROBE_HWND.store(hwnd as isize, Ordering::SeqCst);
                if ready.send(Ok(hwnd as isize)).is_ok() {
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
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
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
            let source_thread = (|| {
                let monitor = MONITOR.lock().ok()?;
                let state = monitor.as_ref()?;
                (state.button_down
                    && state.generation == wparam
                    && !state.detected
                    && !state.rejected
                    && state.source_thread != 0)
                    .then_some(state.source_thread)
            })();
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
    if let Ok(mut monitor) = MONITOR.lock()
        && let Some(state) = monitor.as_mut()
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
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Ok(mut monitor) = MONITOR.lock()
        && let Some(state) = monitor.as_mut()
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
    unsafe { pill_contains_screen_point(hwnd as HWND, point.x, point.y) }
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
