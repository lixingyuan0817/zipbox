use std::ffi::{CStr, OsStr, c_char, c_int, c_short, c_uint};
use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSControlStateValueOff, NSControlStateValueOn, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSBundle, NSData, NSError, NSObject, NSSize,
    NSString,
};
use zipbox_platform::{INSTANCE_MAX_REQUEST, InstanceClaim, TrayAction};

type TrayCallback = Arc<dyn Fn(TrayAction) + Send + Sync>;

// AppKit keeps weak menu-item targets. TrayHandle owns this target for as long
// as the status item exists, and all of its methods run on the main thread.
define_class!(
    #[unsafe(super = NSObject)]
    #[name = "ZipBoxStatusItemTarget"]
    #[thread_kind = MainThreadOnly]
    #[ivars = TrayCallback]
    struct TrayTarget;

    impl TrayTarget {
        #[unsafe(method(zipBoxMenuAction:))]
        fn clicked(&self, item: &NSMenuItem) {
            let action = match item.tag() {
                1 => TrayAction::OpenStaging,
                2 => TrayAction::OpenSettings,
                3 => TrayAction::ToggleStaging,
                4 => TrayAction::Quit,
                _ => return,
            };
            // A quit callback can release TrayHandle while the action is running.
            let callback = self.ivars().clone();
            callback(action);
        }
    }
);

pub struct TrayHandle {
    status_bar: Retained<NSStatusBar>,
    item: Retained<NSStatusItem>,
    staging_item: Retained<NSMenuItem>,
    _target: Retained<TrayTarget>,
}

impl TrayHandle {
    pub fn set_staging_enabled(&self, enabled: bool) {
        self.staging_item.setState(if enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.item.setMenu(None);
        self.status_bar.removeStatusItem(&self.item);
    }
}

const TRAY_ICON_PNG: &[u8] = include_bytes!("../assets/tray-template.png");

fn tray_icon() -> Option<Retained<NSImage>> {
    let data =
        unsafe { NSData::dataWithBytes_length(TRAY_ICON_PNG.as_ptr().cast(), TRAY_ICON_PNG.len()) };
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    image.setTemplate(true);
    image.setSize(NSSize::new(18.0, 18.0));
    Some(image)
}

pub fn start_tray(
    staging_enabled: bool,
    callback: Box<dyn Fn(TrayAction) + Send + Sync>,
) -> Result<TrayHandle, String> {
    let mtm = MainThreadMarker::new().ok_or(zipbox_i18n::tr("菜单栏图标必须在主线程启动。"))?;
    let target: Retained<TrayTarget> = unsafe {
        msg_send![
            super(TrayTarget::alloc(mtm).set_ivars(Arc::from(callback))),
            init
        ]
    };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let add_item = |label: &str, tag: isize| {
        // The target implements this exact action selector with an NSMenuItem argument.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(label),
                Some(sel!(zipBoxMenuAction:)),
                &NSString::from_str(""),
            )
        };
        item.setTag(tag);
        unsafe { item.setTarget(Some(&target)) };
        menu.addItem(&item);
        item
    };
    add_item(zipbox_i18n::tr("打开暂存区"), 1);
    add_item(zipbox_i18n::tr("打开 ZipBox 设置"), 2);
    let staging_item = add_item(zipbox_i18n::tr("启用拖拽监听"), 3);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_item(zipbox_i18n::tr("完全退出 ZipBox"), 4);

    let status_bar = NSStatusBar::systemStatusBar();
    let item = status_bar.statusItemWithLength(NSVariableStatusItemLength);
    let Some(button) = item.button(mtm) else {
        status_bar.removeStatusItem(&item);
        return Err(zipbox_i18n::tr("无法创建 ZipBox 菜单栏图标。").to_string());
    };
    let title = NSString::from_str("ZipBox");
    if let Some(image) = tray_icon() {
        button.setImage(Some(&image));
    } else if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("archivebox"),
        Some(&title),
    ) {
        image.setTemplate(true);
        button.setImage(Some(&image));
    } else {
        button.setTitle(&title);
    }
    button.setToolTip(Some(&title));
    item.setMenu(Some(&menu));
    let handle = TrayHandle {
        status_bar,
        item,
        staging_item,
        _target: target,
    };
    handle.set_staging_enabled(staging_enabled);
    Ok(handle)
}

// SMAppService is only available on macOS 13 and later. Resolve its public
// Objective-C class dynamically because ZipBox also runs on macOS 12.
fn main_app_service() -> Result<Retained<AnyObject>, String> {
    let path = crate::bundle_path()
        .map_err(|_| zipbox_i18n::tr("请运行已打包的 ZipBox.app 后设置登录时启动。"))?;
    let bundle = NSBundle::mainBundle();
    if bundle.bundleIdentifier().is_none()
        || crate::canonical(PathBuf::from(bundle.bundlePath().to_string()))
            != crate::canonical(path)
    {
        return Err(zipbox_i18n::tr("请运行已打包的 ZipBox.app 后设置登录时启动。").to_string());
    }
    let class = AnyClass::get(c"SMAppService").or_else(|| {
        let framework = NSBundle::bundleWithPath(&NSString::from_str(
            "/System/Library/Frameworks/ServiceManagement.framework",
        ))?;
        framework.classNamed(&NSString::from_str("SMAppService"))
    });
    let Some(class) = class else {
        return Err(zipbox_i18n::tr("登录时启动需要 macOS 13 或更高版本。").to_string());
    };
    let service: Option<Retained<AnyObject>> = unsafe { msg_send![class, mainAppService] };
    service.ok_or_else(|| zipbox_i18n::tr("无法获取 ZipBox 登录项。").to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoginItemStatus {
    NotRegistered,
    Enabled,
    RequiresApproval,
}

fn login_item_status(service: &AnyObject) -> Result<LoginItemStatus, String> {
    // SMAppServiceStatus is an NSInteger enum declared in ServiceManagement.
    let status: isize = unsafe { msg_send![service, status] };
    match status {
        0 => Ok(LoginItemStatus::NotRegistered),
        1 => Ok(LoginItemStatus::Enabled),
        2 => Ok(LoginItemStatus::RequiresApproval),
        3 => Err(zipbox_i18n::tr("系统未找到 ZipBox 登录项。").to_string()),
        _ => Err(zipbox_i18n::tf(
            "无法读取 ZipBox 登录项状态（{}）。",
            &[&(status).to_string()[..]],
        )),
    }
}

pub fn autostart_status() -> Result<bool, String> {
    let service = main_app_service()?;
    Ok(matches!(
        login_item_status(&service)?,
        LoginItemStatus::Enabled | LoginItemStatus::RequiresApproval
    ))
}

pub fn autostart_pending_approval() -> bool {
    main_app_service()
        .and_then(|service| login_item_status(&service))
        .is_ok_and(|status| status == LoginItemStatus::RequiresApproval)
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let service = main_app_service()?;
    let approval_required =
        || zipbox_i18n::tr("请在系统设置的「登录项与扩展」中允许 ZipBox 登录时启动。").to_string();
    match (enabled, login_item_status(&service)?) {
        (true, LoginItemStatus::Enabled) | (false, LoginItemStatus::NotRegistered) => return Ok(()),
        (true, LoginItemStatus::RequiresApproval) => return Err(approval_required()),
        _ => {}
    }
    // Only an explicit call to this setter can register or unregister the item.
    let result: Result<(), Retained<NSError>> = unsafe {
        if enabled {
            msg_send![&*service, registerAndReturnError: _]
        } else {
            msg_send![&*service, unregisterAndReturnError: _]
        }
    };
    // Re-read the system's state even when the operation reports an error, since
    // registration can require the user to approve the item in System Settings.
    let status = login_item_status(&service)?;
    match (enabled, status) {
        (true, LoginItemStatus::Enabled) | (false, LoginItemStatus::NotRegistered) => Ok(()),
        (true, LoginItemStatus::RequiresApproval) => Err(approval_required()),
        _ => {
            result.map_err(|error| error.localizedDescription().to_string())?;
            Err(zipbox_i18n::tr("系统尚未完成登录项状态的更新。").to_string())
        }
    }
}

static LAUNCHED_AT_LOGIN: AtomicBool = AtomicBool::new(false);

/// Query during the AppKit did-finish-launching callback, while the initial
/// open-application Apple event is still current. Cache positive detections.
pub fn launched_at_login() -> bool {
    if LAUNCHED_AT_LOGIN.load(Ordering::Relaxed) {
        return true;
    }
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    let login = is_login_event(&event);
    if login {
        LAUNCHED_AT_LOGIN.store(true, Ordering::Relaxed);
    }
    login
}

fn is_login_event(event: &NSAppleEventDescriptor) -> bool {
    // Four-character Apple Event constants from the public CoreServices headers.
    const CORE_EVENT: u32 = u32::from_be_bytes(*b"aevt");
    const OPEN_APPLICATION: u32 = u32::from_be_bytes(*b"oapp");
    const LOGIN_ITEM: u32 = u32::from_be_bytes(*b"lgit");
    const PROP_DATA: u32 = u32::from_be_bytes(*b"prdt");
    let class: u32 = unsafe { msg_send![event, eventClass] };
    let id: u32 = unsafe { msg_send![event, eventID] };
    if class != CORE_EVENT || id != OPEN_APPLICATION {
        return false;
    }
    let parameter = |keyword: u32| -> Option<Retained<NSAppleEventDescriptor>> {
        unsafe { msg_send![event, paramDescriptorForKeyword: keyword] }
    };
    parameter(LOGIN_ITEM).is_some()
        || parameter(PROP_DATA).is_some_and(|descriptor| descriptor.enumCodeValue() == LOGIN_ITEM)
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const ACCEPTED: u8 = 1;

// Native Darwin per-user temporary directory lookup is independent of the
// caller's TMPDIR environment, so Finder and terminal launches use one endpoint.
const CS_DARWIN_USER_TEMP_DIR: c_int = 65537;
const POLLIN: c_short = 0x0001;

#[repr(C)]
struct PollFd {
    fd: RawFd,
    events: c_short,
    revents: c_short,
}

impl PollFd {
    fn read(fd: &impl AsRawFd) -> Self {
        Self {
            fd: fd.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        }
    }
}

// These declarations match Darwin's public unistd.h and sys/poll.h headers.
unsafe extern "C" {
    fn confstr(name: c_int, buffer: *mut c_char, length: usize) -> usize;
    fn geteuid() -> u32;
    fn poll(fds: *mut PollFd, count: c_uint, timeout: c_int) -> c_int;
}

fn runtime_directory() -> io::Result<PathBuf> {
    let mut buffer = [0u8; 1024];
    let length = unsafe {
        confstr(
            CS_DARWIN_USER_TEMP_DIR,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    let path = buffer
        .get(..length)
        .and_then(|bytes| CStr::from_bytes_with_nul(bytes).ok())
        .ok_or_else(|| io::Error::other(zipbox_i18n::tr("无法读取用户临时目录")))?;
    let path = Path::new(OsStr::from_bytes(path.to_bytes()));
    if !path.is_absolute() {
        return Err(io::Error::other(zipbox_i18n::tr("用户临时目录无效")));
    }
    Ok(path.join("com.zipbox.app"))
}

fn open_private_directory(path: &Path) -> io::Result<File> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = path.symlink_metadata()?;
    let uid = unsafe { geteuid() };
    if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            zipbox_i18n::tr("ZipBox 临时目录不安全"),
        ));
    }
    let directory = File::open(path)?;
    let opened = directory.metadata()?;
    if opened.dev() != metadata.dev() || opened.ino() != metadata.ino() {
        return Err(io::Error::other(zipbox_i18n::tr("ZipBox 临时目录已更改")));
    }
    Ok(directory)
}

/// Holds the exclusive directory lock until the listener is closed and its
/// socket is removed. The empty private directory is retained as a stable lock
/// inode so concurrent launches cannot acquire locks on different objects.
struct SocketLease {
    _directory: File,
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl Drop for SocketLease {
    fn drop(&mut self) {
        if self.path.symlink_metadata().is_ok_and(|metadata| {
            metadata.file_type().is_socket()
                && metadata.dev() == self.device
                && metadata.ino() == self.inode
        }) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub struct InstanceGuard {
    wake: UnixStream,
    worker: Option<JoinHandle<()>>,
    // Keep the primary lock even if the listener encounters a fatal error.
    _lease: Arc<SocketLease>,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = self.wake.shutdown(std::net::Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            // Also support shutdown initiated by the receiving callback itself.
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

pub fn claim_instance(
    request: &[u8],
    callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> Result<InstanceClaim<InstanceGuard>, String> {
    if request.len() > INSTANCE_MAX_REQUEST {
        return Err(zipbox_i18n::tr("ZipBox 启动请求过大。").to_string());
    }
    let directory = runtime_directory().map_err(|error| {
        zipbox_i18n::tf("无法准备 ZipBox 单实例：{}", &[&(error).to_string()[..]])
    })?;
    claim_at(&directory, request, callback)
        .map_err(|error| zipbox_i18n::tf("ZipBox 单实例通信失败：{}", &[&(error).to_string()[..]]))
}

fn claim_at(
    path: &Path,
    request: &[u8],
    callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> io::Result<InstanceClaim<InstanceGuard>> {
    if request.len() > INSTANCE_MAX_REQUEST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            zipbox_i18n::tr("请求过大"),
        ));
    }
    let directory = open_private_directory(path)?;
    let socket_path = path.join("instance.sock");
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        // Darwin flock supports exclusive locks on a read-only directory handle.
        // Contenders wait for the primary to bind its socket under this lock.
        match directory.try_lock() {
            Ok(()) => {
                return start_listener(directory, socket_path, callback)
                    .map(InstanceClaim::Primary);
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(error),
        }
        match UnixStream::connect(&socket_path) {
            Ok(mut stream) => {
                // Once any request bytes may have been transmitted, never retry:
                // an interrupted acknowledgement must not duplicate a shell action.
                stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
                stream.write_all(&(request.len() as u32).to_be_bytes())?;
                stream.write_all(request)?;
                stream.set_read_timeout(Some(CONNECT_TIMEOUT))?;
                let mut ack = [0];
                stream.read_exact(&mut ack)?;
                if ack[0] != ACCEPTED {
                    return Err(io::Error::other(zipbox_i18n::tr("启动请求未被接受")));
                }
                return Ok(InstanceClaim::Forwarded);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        zipbox_i18n::tr("等待 ZipBox 启动超时"),
                    ));
                }
                thread::sleep(CONNECT_RETRY_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}

fn start_listener(
    directory: File,
    socket_path: PathBuf,
    callback: Box<dyn Fn(Vec<u8>) + Send + Sync>,
) -> io::Result<InstanceGuard> {
    // The exclusive lock is held before touching a possibly stale socket.
    match socket_path.symlink_metadata() {
        Ok(metadata)
            if metadata.file_type().is_socket() && metadata.uid() == unsafe { geteuid() } =>
        {
            fs::remove_file(&socket_path)?;
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                zipbox_i18n::tr("ZipBox 通信路径已被占用"),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(&socket_path)?;
    let metadata = socket_path.symlink_metadata()?;
    let lease = Arc::new(SocketLease {
        _directory: directory,
        path: socket_path,
        device: metadata.dev(),
        inode: metadata.ino(),
    });
    listener.set_nonblocking(true)?;
    let (wake, shutdown) = UnixStream::pair()?;
    let worker_lease = lease.clone();
    let worker = thread::Builder::new()
        .name("zipbox-instance".to_string())
        .spawn(move || {
            let _lease = worker_lease;
            receive_requests(listener, shutdown, &*callback);
        })?;
    Ok(InstanceGuard {
        wake,
        worker: Some(worker),
        _lease: lease,
    })
}

fn receive_requests(listener: UnixListener, shutdown: UnixStream, callback: &dyn Fn(Vec<u8>)) {
    // The socket pair wakes the worker on Drop, so an idle resident process does
    // not need periodic polling and shutdown cannot race a newly bound socket.
    let mut fds = [PollFd::read(&listener), PollFd::read(&shutdown)];
    loop {
        let ready = unsafe { poll(fds.as_mut_ptr(), fds.len() as c_uint, -1) };
        if ready < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if fds[1].revents != 0 || fds[0].revents & POLLIN == 0 {
            return;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                if let Ok(request) = read_request(&mut stream) {
                    // Protect the listener's lifetime if a consumer panics. A
                    // successful callback signals acceptance before we send ACK.
                    let accepted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        callback(request)
                    }))
                    .is_ok();
                    if accepted && stream.set_write_timeout(Some(REQUEST_TIMEOUT)).is_ok() {
                        let _ = stream.write_all(&[ACCEPTED]);
                    }
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(_) => return,
        }
    }
}

fn read_request(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    let mut header = [0; 4];
    read_until(stream, &mut header, deadline)?;
    let length = u32::from_be_bytes(header) as usize;
    if length > INSTANCE_MAX_REQUEST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            zipbox_i18n::tr("请求过大"),
        ));
    }
    let mut request = vec![0; length];
    read_until(stream, &mut request, deadline)?;
    Ok(request)
}

fn read_until(stream: &mut UnixStream, mut buffer: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !buffer.is_empty() {
        // Limit the entire frame, even if the sender continuously trickles bytes.
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, zipbox_i18n::tr("请求读取超时"))
            })?;
        stream.set_read_timeout(Some(remaining))?;
        match stream.read(buffer) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    zipbox_i18n::tr("请求不完整"),
                ));
            }
            Ok(length) => buffer = &mut buffer[length..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::ClassType;
    use std::sync::{Barrier, mpsc};

    #[test]
    fn concurrent_claims_forward_once_and_allow_restart() {
        let temporary = tempfile::Builder::new()
            .prefix("zb")
            .tempdir_in("/tmp")
            .unwrap();
        let path = temporary.path().join("instance");
        let (sender, receiver) = mpsc::channel();
        let barrier = Arc::new(Barrier::new(5));
        let workers: Vec<_> = (0u8..5)
            .map(|id| {
                let path = path.clone();
                let sender = sender.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    barrier.wait();
                    let claim = claim_at(
                        &path,
                        &[id],
                        Box::new(move |bytes| sender.send(bytes).unwrap()),
                    )
                    .unwrap();
                    (id, claim)
                })
            })
            .collect();
        let claims: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        let primary: Vec<_> = claims
            .iter()
            .filter_map(|(id, claim)| matches!(claim, InstanceClaim::Primary(_)).then_some(*id))
            .collect();
        assert_eq!(primary.len(), 1);
        let mut deliveries: Vec<_> = receiver.try_iter().collect();
        deliveries.sort();
        assert_eq!(
            deliveries,
            (0..5)
                .filter(|id| *id != primary[0])
                .map(|id| vec![id])
                .collect::<Vec<_>>()
        );

        let socket = path.join("instance.sock");
        assert!(socket.exists());
        drop(claims);
        assert!(!socket.exists());
        let restarted = claim_at(&path, &[], Box::new(|_| {})).unwrap();
        assert!(matches!(restarted, InstanceClaim::Primary(_)));
        drop(restarted);
        assert!(!socket.exists());
    }

    #[test]
    fn stale_socket_is_replaced_but_non_socket_is_preserved() {
        let temporary = tempfile::Builder::new()
            .prefix("zb")
            .tempdir_in("/tmp")
            .unwrap();
        let path = temporary.path().join("instance");
        open_private_directory(&path).unwrap();
        let socket = path.join("instance.sock");
        drop(UnixListener::bind(&socket).unwrap());
        let claim = claim_at(&path, &[], Box::new(|_| {})).unwrap();
        assert!(matches!(claim, InstanceClaim::Primary(_)));
        drop(claim);
        assert!(!socket.exists());

        fs::write(&socket, b"existing file").unwrap();
        assert!(matches!(
            claim_at(&path, &[], Box::new(|_| {})),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists
        ));
        assert_eq!(fs::read(&socket).unwrap(), b"existing file");
    }

    #[test]
    fn recognizes_login_open_application_event() {
        let create_event = |event_id: [u8; 4]| -> Retained<NSAppleEventDescriptor> {
            unsafe {
                msg_send![
                    &*NSAppleEventDescriptor::class(),
                    appleEventWithEventClass: u32::from_be_bytes(*b"aevt"),
                    eventID: u32::from_be_bytes(event_id),
                    targetDescriptor: &*NSAppleEventDescriptor::currentProcessDescriptor(),
                    returnID: -1i16,
                    transactionID: 0i32
                ]
            }
        };
        let event = create_event(*b"oapp");
        assert!(!is_login_event(&event));
        let login = NSAppleEventDescriptor::descriptorWithEnumCode(u32::from_be_bytes(*b"lgit"));
        unsafe {
            let _: () = msg_send![&*event, setParamDescriptor: &*login, forKeyword: u32::from_be_bytes(*b"prdt")];
        }
        assert!(is_login_event(&event));
        let reopen = create_event(*b"rapp");
        unsafe {
            let _: () = msg_send![&*reopen, setParamDescriptor: &*login, forKeyword: u32::from_be_bytes(*b"prdt")];
        }
        assert!(!is_login_event(&reopen));
    }

    #[test]
    fn oversized_and_truncated_frames_are_not_delivered() {
        let temporary = tempfile::Builder::new()
            .prefix("zb")
            .tempdir_in("/tmp")
            .unwrap();
        let path = temporary.path().join("instance");
        let (sender, receiver) = mpsc::channel();
        let primary = claim_at(
            &path,
            &[],
            Box::new(move |bytes| sender.send(bytes).unwrap()),
        )
        .unwrap();
        let connect = || UnixStream::connect(path.join("instance.sock")).unwrap();
        for frame in [
            ((INSTANCE_MAX_REQUEST + 1) as u32).to_be_bytes(),
            2u32.to_be_bytes(),
        ] {
            let mut stream = connect();
            stream.write_all(&frame).unwrap();
            stream.shutdown(std::net::Shutdown::Write).unwrap();
            stream.set_read_timeout(Some(CONNECT_TIMEOUT)).unwrap();
            assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        }
        assert!(receiver.try_recv().is_err());
        let request = vec![7; INSTANCE_MAX_REQUEST];
        assert!(matches!(
            claim_at(&path, &request, Box::new(|_| {})).unwrap(),
            InstanceClaim::Forwarded
        ));
        assert_eq!(receiver.recv_timeout(CONNECT_TIMEOUT).unwrap(), request);
        assert!(receiver.try_recv().is_err());
        drop(primary);
    }
}
