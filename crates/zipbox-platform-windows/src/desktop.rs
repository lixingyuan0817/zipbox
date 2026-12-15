use std::cell::Cell;
use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    SetLastError, WPARAM,
};
use windows_sys::Win32::Security::{
    GetLengthSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenSessionId, TokenUser,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};
use winreg::types::ToRegValue;
use zipbox_platform::{INSTANCE_MAX_REQUEST, InstanceClaim, TrayAction};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn win_error(operation: &str) -> String {
    format!("{operation}：{}", io::Error::last_os_error())
}

// All windows and their state belong to their own message-loop threads.
struct WindowThread {
    hwnd: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
}

impl WindowThread {
    fn start(
        name: &str,
        run: impl FnOnce(&AtomicIsize, &mpsc::SyncSender<Result<(), String>>) -> Result<(), String>
        + Send
        + 'static,
    ) -> Result<Self, String> {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let thread_hwnd = hwnd.clone();
        let (ready, started) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                if let Err(error) = run(&thread_hwnd, &ready) {
                    let _ = ready.send(Err(error));
                }
                thread_hwnd.store(0, Ordering::Release);
            })
            .map_err(|error| error.to_string())?;
        let handle = Self {
            hwnd,
            thread: Some(thread),
        };
        started.recv().map_err(|error| error.to_string())??;
        Ok(handle)
    }
}

impl Drop for WindowThread {
    fn drop(&mut self) {
        let hwnd = self.hwnd.load(Ordering::Acquire) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

struct NativeWindow {
    hwnd: HWND,
    instance: HINSTANCE,
    class: Vec<u16>,
}

impl NativeWindow {
    // The caller keeps the window state alive until after this window is destroyed.
    unsafe fn new(class: Vec<u16>, proc: WNDPROC, state: *const c_void) -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: proc,
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(win_error(zipbox_i18n::tr("注册 ZipBox 窗口失败")));
            }
            // A hidden top-level window receives both FindWindow lookups and
            // Explorer's TaskbarCreated broadcast (message-only windows do not).
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                wide("ZipBox").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                let error = win_error(zipbox_i18n::tr("创建 ZipBox 窗口失败"));
                UnregisterClassW(class.as_ptr(), instance);
                return Err(error);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            Ok(Self {
                hwnd,
                instance,
                class,
            })
        }
    }

    fn run(&self, live: &AtomicIsize, ready: &mpsc::SyncSender<Result<(), String>>) {
        live.store(self.hwnd as isize, Ordering::Release);
        if ready.send(Ok(())).is_ok() {
            unsafe {
                let mut message = MSG::default();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        live.store(0, Ordering::Release);
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), self.instance);
        }
    }
}

// Login startup is only written in response to an explicit settings action.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "ZipBox";

fn startup_command() -> io::Result<OsString> {
    let mut command = OsString::from("\"");
    command.push(std::env::current_exe()?.as_os_str());
    command.push("\" --background");
    Ok(command)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartupEntry {
    Missing,
    Owned,
    Other,
}

fn startup_entry(key: &RegKey, command: &OsString) -> io::Result<StartupEntry> {
    match key.get_raw_value(RUN_VALUE) {
        Ok(value) => {
            let expected = command.to_reg_value();
            Ok(
                if value.vtype == expected.vtype && value.bytes == expected.bytes {
                    StartupEntry::Owned
                } else {
                    StartupEntry::Other
                },
            )
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(StartupEntry::Missing),
        Err(error) => Err(error),
    }
}

pub fn autostart_status() -> Result<bool, String> {
    let result = (|| -> io::Result<bool> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let key = match user.open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        Ok(startup_entry(&key, &startup_command()?)? == StartupEntry::Owned)
    })();
    result.map_err(|error| zipbox_i18n::tf("读取登录启动设置失败：{}", &[&(error).to_string()[..]]))
}

fn update_startup_entry(key: &RegKey, command: &OsString, enabled: bool) -> io::Result<()> {
    match (enabled, startup_entry(key, command)?) {
        (true, StartupEntry::Missing) => key.set_value(RUN_VALUE, command),
        (true, StartupEntry::Other) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            zipbox_i18n::tr("ZipBox 登录启动项名称已被占用"),
        )),
        (false, StartupEntry::Owned) => match key.delete_value(RUN_VALUE) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        },
        _ => Ok(()),
    }
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let result = (|| -> io::Result<()> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let key = match user.open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE) {
            Ok(key) => key,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if !enabled {
                    return Ok(());
                }
                user.create_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)?
                    .0
            }
            Err(error) => return Err(error),
        };
        update_startup_entry(&key, &startup_command()?, enabled)
    })();
    result.map_err(|error| zipbox_i18n::tf("更新登录启动设置失败：{}", &[&(error).to_string()[..]]))
}

pub fn launched_at_login() -> bool {
    // The Run command carries --background, which the application parses.
    false
}

// Native notification-area icon.
const WM_TRAY: u32 = WM_APP + 10;
const TRAY_RETRY_TIMER: usize = 1;
const MENU_STAGING: usize = 1;
const MENU_SETTINGS: usize = 2;
const MENU_TOGGLE: usize = 3;
const MENU_QUIT: usize = 4;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

pub struct TrayHandle {
    _window: WindowThread,
    staging_enabled: Arc<AtomicBool>,
}

impl TrayHandle {
    pub fn set_staging_enabled(&self, enabled: bool) {
        self.staging_enabled.store(enabled, Ordering::Release);
    }
}

struct TrayState {
    callback: Box<dyn Fn(TrayAction) + Send + Sync>,
    staging_enabled: Arc<AtomicBool>,
    taskbar_created: u32,
    icon: HICON,
    version4: Cell<bool>,
    menu_open: Cell<bool>,
    closing: Cell<bool>,
}

impl Drop for TrayState {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.icon) };
    }
}

impl TrayState {
    fn notify_data(&self, hwnd: HWND) -> NOTIFYICONDATAW {
        let mut tip = [0; 128];
        for (slot, value) in tip.iter_mut().zip("ZipBox".encode_utf16()) {
            *slot = value;
        }
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon,
            szTip: tip,
            ..Default::default()
        }
    }

    fn add_icon(&self, hwnd: HWND) -> bool {
        let mut data = self.notify_data(hwnd);
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                return false;
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            self.version4
                .set(Shell_NotifyIconW(NIM_SETVERSION, &data) != 0);
            KillTimer(hwnd, TRAY_RETRY_TIMER);
        }
        true
    }

    fn restore_icon(&self, hwnd: HWND) -> Result<(), String> {
        if !self.add_icon(hwnd) && unsafe { SetTimer(hwnd, TRAY_RETRY_TIMER, 2000, None) } == 0 {
            return Err(win_error(zipbox_i18n::tr("创建托盘图标失败")));
        }
        Ok(())
    }

    fn dispatch(&self, action: TrayAction) {
        if !self.closing.get() {
            let _ = catch_unwind(AssertUnwindSafe(|| (self.callback)(action)));
        }
    }

    fn show_menu(&self, hwnd: HWND, position: Option<POINT>) {
        if self.closing.get() || self.menu_open.replace(true) {
            return;
        }
        unsafe {
            let menu = CreatePopupMenu();
            if !menu.is_null() {
                let check = if self.staging_enabled.load(Ordering::Acquire) {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                let items = [
                    (MENU_STAGING, MF_STRING, zipbox_i18n::tr("打开暂存区")),
                    (
                        MENU_SETTINGS,
                        MF_STRING,
                        zipbox_i18n::tr("打开 ZipBox 设置"),
                    ),
                    (
                        MENU_TOGGLE,
                        MF_STRING | check,
                        zipbox_i18n::tr("启用拖拽监听"),
                    ),
                    (MENU_QUIT, MF_STRING, zipbox_i18n::tr("完全退出 ZipBox")),
                ];
                let complete = items.into_iter().all(|(id, flags, title)| {
                    AppendMenuW(menu, flags, id, wide(title).as_ptr()) != 0
                });
                let mut point = position.unwrap_or_default();
                if complete && (position.is_some() || GetCursorPos(&mut point) != 0) {
                    SetForegroundWindow(hwnd);
                    let selected = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                        point.x,
                        point.y,
                        0,
                        hwnd,
                        null(),
                    ) as usize;
                    PostMessageW(hwnd, WM_NULL, 0, 0);
                    let action = match selected {
                        MENU_STAGING => Some(TrayAction::OpenStaging),
                        MENU_SETTINGS => Some(TrayAction::OpenSettings),
                        MENU_TOGGLE => Some(TrayAction::ToggleStaging),
                        MENU_QUIT => Some(TrayAction::Quit),
                        _ => None,
                    };
                    DestroyMenu(menu);
                    self.menu_open.set(false);
                    if let Some(action) = action {
                        self.dispatch(action);
                    }
                    return;
                }
                DestroyMenu(menu);
            }
        }
        self.menu_open.set(false);
    }
}

pub fn start_tray(
    staging_enabled: bool,
    callback: Box<dyn Fn(TrayAction) + Send + Sync>,
) -> Result<TrayHandle, String> {
    let staging_enabled = Arc::new(AtomicBool::new(staging_enabled));
    let menu_enabled = staging_enabled.clone();
    let window = WindowThread::start("zipbox-tray", move |live, ready| unsafe {
        let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        if taskbar_created == 0 {
            return Err(win_error(zipbox_i18n::tr("注册托盘恢复消息失败")));
        }
        // build.rs embeds AppIcon.ico as resource ID 1.
        let icon = LoadImageW(
            GetModuleHandleW(null()),
            std::ptr::without_provenance::<u16>(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            0,
        );
        if icon.is_null() {
            return Err(win_error(zipbox_i18n::tr("加载 ZipBox 托盘图标失败")));
        }
        let state = Box::new(TrayState {
            callback,
            staging_enabled: menu_enabled,
            taskbar_created,
            icon,
            version4: Cell::new(false),
            menu_open: Cell::new(false),
            closing: Cell::new(false),
        });
        let window = NativeWindow::new(
            wide("ZipBox.Tray"),
            Some(tray_wndproc),
            (&*state as *const TrayState).cast(),
        )?;
        state.restore_icon(window.hwnd)?;
        window.run(live, ready);
        KillTimer(window.hwnd, TRAY_RETRY_TIMER);
        Shell_NotifyIconW(NIM_DELETE, &state.notify_data(window.hwnd));
        Ok(())
    })?;
    Ok(TrayHandle {
        _window: window,
        staging_enabled,
    })
}

unsafe extern "system" fn tray_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayState).as_ref() {
            match message {
                WM_TRAY => {
                    let event = (lparam as u32) & 0xffff;
                    if state.version4.get() {
                        match event {
                            WM_CONTEXTMENU => {
                                let point = POINT {
                                    x: wparam as u16 as i16 as i32,
                                    y: (wparam >> 16) as u16 as i16 as i32,
                                };
                                state.show_menu(
                                    hwnd,
                                    (point.x != -1 || point.y != -1).then_some(point),
                                );
                            }
                            NIN_SELECT | NIN_KEYSELECT => state.dispatch(TrayAction::OpenStaging),
                            _ => {}
                        }
                    } else {
                        match event {
                            WM_RBUTTONUP => state.show_menu(hwnd, None),
                            WM_LBUTTONUP => state.dispatch(TrayAction::OpenStaging),
                            _ => {}
                        }
                    }
                    return 0;
                }
                WM_TIMER if wparam == TRAY_RETRY_TIMER => {
                    if !state.closing.get() {
                        state.add_icon(hwnd);
                    }
                    return 0;
                }
                WM_CLOSE => {
                    state.closing.set(true);
                    if state.menu_open.get() {
                        EndMenu();
                    }
                    PostQuitMessage(0);
                    return 0;
                }
                msg if msg == state.taskbar_created => {
                    if !state.closing.get() {
                        let _ = state.restore_icon(hwnd);
                    }
                    return 0;
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

// One instance per Windows user SID and login session. The Local mutex
// arbitrates startup; WM_COPYDATA is native, desktop-local, synchronous IPC.
const COPYDATA_TAG: usize = 0x5a42_0001;
const COPYDATA_ACK: usize = 0x5a42_0002;
const INSTANCE_WAIT: Duration = Duration::from_secs(5);

fn process_identity(process: HANDLE) -> Result<String, String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return Err(win_error(zipbox_i18n::tr("读取 Windows 用户身份失败")));
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut length = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut length);
        if length == 0 {
            return Err(win_error(zipbox_i18n::tr("读取 Windows 用户 SID 失败")));
        }
        // TokenUser contains a pointer and must be correctly aligned.
        let mut buffer = vec![0usize; (length as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            length,
            &mut length,
        ) == 0
        {
            return Err(win_error(zipbox_i18n::tr("读取 Windows 用户 SID 失败")));
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let sid = std::slice::from_raw_parts(
            user.User.Sid.cast::<u8>(),
            GetLengthSid(user.User.Sid) as usize,
        );
        let mut session = 0u32;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenSessionId,
            (&mut session as *mut u32).cast(),
            size_of::<u32>() as u32,
            &mut length,
        ) == 0
        {
            return Err(win_error(zipbox_i18n::tr("读取 Windows 登录会话失败")));
        }
        let sid = sid
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Ok(format!("ZipBox.Instance.v1.{session}.{sid}"))
    }
}

fn receiver_matches(hwnd: HWND, identity: &str) -> bool {
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let process = OwnedHandle::from_raw_handle(process);
        process_identity(process.as_raw_handle()).is_ok_and(|actual| actual == identity)
    }
}

pub struct InstanceGuard {
    _window: WindowThread,
}

struct InstanceState {
    callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
    closing: Cell<bool>,
}

pub fn claim_instance(
    request: &[u8],
    callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> Result<InstanceClaim<InstanceGuard>, String> {
    if request.len() > INSTANCE_MAX_REQUEST {
        return Err(zipbox_i18n::tr("ZipBox 启动请求过大").into());
    }
    let identity = process_identity(unsafe { GetCurrentProcess() })?;
    claim_named_instance(request, callback, &identity, &identity)
}

fn claim_named_instance(
    request: &[u8],
    callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
    identity: &str,
    instance_name: &str,
) -> Result<InstanceClaim<InstanceGuard>, String> {
    let class = wide(instance_name);
    let name = wide(&format!(r"Local\{instance_name}"));
    let deadline = Instant::now() + INSTANCE_WAIT;
    loop {
        let (mutex, exists) = unsafe {
            SetLastError(0);
            let mutex = CreateMutexW(null(), 0, name.as_ptr());
            let last_error = GetLastError();
            if mutex.is_null() {
                return Err(zipbox_i18n::tf(
                    "创建 ZipBox 实例锁失败：{}",
                    &[&(io::Error::from_raw_os_error(last_error as i32)).to_string()[..]],
                ));
            }
            (
                OwnedHandle::from_raw_handle(mutex),
                last_error == ERROR_ALREADY_EXISTS,
            )
        };
        if !exists {
            let window = WindowThread::start("zipbox-instance", move |live, ready| {
                // Keep the lock until the window is destroyed, including when
                // the guard is dropped during a callback on this thread.
                let _mutex = mutex;
                let state = Box::new(InstanceState {
                    callback,
                    closing: Cell::new(false),
                });
                let window = unsafe {
                    NativeWindow::new(
                        class,
                        Some(instance_wndproc),
                        (&*state as *const InstanceState).cast(),
                    )
                }?;
                window.run(live, ready);
                Ok(())
            })?;
            return Ok(InstanceClaim::Primary(InstanceGuard { _window: window }));
        }
        drop(mutex);
        let hwnd = unsafe { FindWindowW(class.as_ptr(), null()) };
        if !hwnd.is_null() && receiver_matches(hwnd, identity) {
            // Once a delivery is attempted, never resend it: a timed-out
            // receiver might already have invoked the callback.
            forward_request(hwnd, request)?;
            return Ok(InstanceClaim::Forwarded);
        }
        if Instant::now() >= deadline {
            return Err(zipbox_i18n::tr("无法连接正在运行的 ZipBox 实例").into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn forward_request(hwnd: HWND, request: &[u8]) -> Result<(), String> {
    let data = COPYDATASTRUCT {
        dwData: COPYDATA_TAG,
        cbData: request.len() as u32,
        lpData: request.as_ptr() as *mut c_void,
    };
    let mut ack = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            (&data as *const COPYDATASTRUCT) as LPARAM,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            INSTANCE_WAIT.as_millis() as u32,
            &mut ack,
        )
    };
    if sent != 0 && ack == COPYDATA_ACK {
        Ok(())
    } else {
        Err(zipbox_i18n::tr("正在运行的 ZipBox 未确认启动请求").into())
    }
}

unsafe extern "system" fn instance_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if let Some(state) =
            (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const InstanceState).as_ref()
        {
            match message {
                WM_COPYDATA => {
                    if state.closing.get() {
                        return 0;
                    }
                    let Some(data) = (lparam as *const COPYDATASTRUCT).as_ref() else {
                        return 0;
                    };
                    let len = data.cbData as usize;
                    if data.dwData != COPYDATA_TAG
                        || len > INSTANCE_MAX_REQUEST
                        || (len != 0 && data.lpData.is_null())
                    {
                        return 0;
                    }
                    // Windows owns the message buffer during WM_COPYDATA only.
                    let request = if len == 0 {
                        Vec::new()
                    } else {
                        std::slice::from_raw_parts(data.lpData.cast::<u8>(), len).to_vec()
                    };
                    if catch_unwind(AssertUnwindSafe(|| (state.callback)(request))).is_ok() {
                        return COPYDATA_ACK as LRESULT;
                    }
                    return 0;
                }
                WM_CLOSE => {
                    state.closing.set(true);
                    PostQuitMessage(0);
                    return 0;
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_entry_changes_only_its_exact_command() {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let scratch = format!("Software\\ZipBoxStartupTest-{}", std::process::id());
        let (key, _) = user.create_subkey(&scratch).unwrap();
        let command = OsString::from(r#""C:\Program Files\ZipBox\zipbox.exe" --background"#);
        let result = catch_unwind(AssertUnwindSafe(|| {
            assert!(startup_entry(&key, &command).unwrap() == StartupEntry::Missing);
            update_startup_entry(&key, &command, true).unwrap();
            assert!(startup_entry(&key, &command).unwrap() == StartupEntry::Owned);
            update_startup_entry(&key, &command, true).unwrap();
            update_startup_entry(&key, &command, false).unwrap();
            assert!(startup_entry(&key, &command).unwrap() == StartupEntry::Missing);
            key.set_value(RUN_VALUE, &"unrelated command").unwrap();
            assert!(update_startup_entry(&key, &command, true).is_err());
            update_startup_entry(&key, &command, false).unwrap();
            assert_eq!(
                key.get_value::<String, _>(RUN_VALUE).unwrap(),
                "unrelated command"
            );
        }));
        drop(key);
        user.delete_subkey_all(scratch).unwrap();
        result.unwrap();
    }

    #[test]
    fn instance_rejects_oversized_requests_before_claiming() {
        assert!(claim_instance(&vec![0; INSTANCE_MAX_REQUEST + 1], Box::new(|_| {})).is_err());
    }

    #[test]
    fn instance_forwards_once_and_can_be_reclaimed() {
        let identity = process_identity(unsafe { GetCurrentProcess() }).unwrap();
        let name = format!("{identity}.test.{}", std::process::id());
        let (send, received) = mpsc::channel();
        let primary = claim_named_instance(
            &[],
            Box::new(move |data| {
                send.send(data).unwrap();
            }),
            &identity,
            &name,
        )
        .unwrap();
        let InstanceClaim::Primary(guard) = primary else {
            panic!("expected a new isolated instance");
        };
        let request = vec![0, 42, 255];
        let second = claim_named_instance(&request, Box::new(|_| {}), &identity, &name).unwrap();
        assert!(matches!(second, InstanceClaim::Forwarded));
        assert_eq!(received.recv_timeout(INSTANCE_WAIT).unwrap(), request);
        assert!(received.try_recv().is_err());
        drop(guard);
        let restarted = claim_named_instance(&[], Box::new(|_| {}), &identity, &name).unwrap();
        assert!(matches!(restarted, InstanceClaim::Primary(_)));
    }
}
