#![cfg(target_os = "macos")]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use std::{fs, io};

use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::bundle::CFBundle;
use core_foundation::string::CFString;
use core_foundation::url::{CFURL, CFURLRef};
use futures_channel::oneshot;
use objc2::{MainThreadMarker, msg_send, rc::Retained, runtime::AnyObject, sel};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSUpdateDynamicServices, NSView, NSWindow,
    NSWindowAnimationBehavior, NSWorkspace,
};
use objc2_foundation::{NSArray, NSError, NSSet, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

use raw_window_handle::{RawWindowHandle, WindowHandle};
use zipbox_platform::{EXTENSIONS, FormatAssociation, ShellMenuAction, ShellMenuLocation};

pub const DECLARED_TYPES: &[(&str, &str)] = &[
    ("zst", "com.zipbox.archive.zstd"),
    ("001", "com.zipbox.archive.split"),
    ("tbz2", "com.zipbox.archive.tbz2"),
    ("tbz", "com.zipbox.archive.tbz"),
    ("txz", "com.zipbox.archive.txz"),
    ("tzst", "com.zipbox.archive.tzst"),
    ("cab", "com.zipbox.archive.cab"),
    ("xar", "com.zipbox.archive.xar"),
];

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSRegisterURL(url: CFURLRef, update: u8) -> i32;
}

fn bundle_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    exe.ancestors()
        .find(|path| {
            path.extension().is_some_and(|extension| extension == "app")
                && path.join("Contents/Info.plist").is_file()
        })
        .map(Path::to_path_buf)
        .ok_or_else(|| zipbox_i18n::tr("请运行已打包的 ZipBox.app 后登记文件关联。").to_string())
}

fn workflow_name(location: ShellMenuLocation, label: &str) -> String {
    let prefix = match location {
        ShellMenuLocation::QuickActions => zipbox_i18n::tr("ZipBox 快速操作"),
        ShellMenuLocation::Services => "ZipBox",
    };
    format!("{prefix} {label}")
}

fn workflow_path(services: &Path, location: ShellMenuLocation, action: ShellMenuAction) -> PathBuf {
    services.join(format!(
        "{}.workflow",
        workflow_name(location, action.label())
    ))
}

fn owned_workflow_paths(
    services: &Path,
    location: ShellMenuLocation,
    action: ShellMenuAction,
) -> impl Iterator<Item = PathBuf> + use<> {
    let current = workflow_path(services, location, action);
    // Finder identifies registered workflows by path. Keep recognizing the old
    // custom workflow so its existing Finder preference and toggle still work.
    let legacy = (action == ShellMenuAction::Compress).then(|| {
        services.join(format!(
            "{}.workflow",
            workflow_name(location, zipbox_i18n::tr("压缩为 ZIP…"))
        ))
    });
    std::iter::once(current)
        .chain(legacy)
        .filter(move |path| owns_workflow(path, location, action))
}

fn workflow_owner(location: ShellMenuLocation, action: ShellMenuAction) -> String {
    match location {
        ShellMenuLocation::QuickActions => {
            format!("com.zipbox.app:quick-action:{}", action.flag())
        }
        ShellMenuLocation::Services => format!("com.zipbox.app:{}", action.flag()),
    }
}

fn owns_workflow(path: &Path, location: ShellMenuLocation, action: ShellMenuAction) -> bool {
    path.symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
        && fs::read_to_string(path.join("Contents/ZipBoxOwner"))
            .is_ok_and(|owner| owner == workflow_owner(location, action))
}

pub fn context_menu_present(location: ShellMenuLocation, action: ShellMenuAction) -> bool {
    dirs::home_dir().is_some_and(|home| {
        owned_workflow_paths(&home.join("Library/Services"), location, action)
            .next()
            .is_some()
    })
}

fn workflow_info(location: ShellMenuLocation, action: ShellMenuAction) -> String {
    let icon = match location {
        ShellMenuLocation::QuickActions => "<key>NSIconName</key><string>NSActionTemplate</string>",
        ShellMenuLocation::Services => "",
    };
    let input_types = if action.is_compression() {
        "<string>public.item</string>"
    } else {
        r#"<string>public.zip-archive</string>
            <string>org.7-zip.7-zip-archive</string>
            <string>com.rarlab.rar-archive</string>
            <string>public.tar-archive</string>
            <string>org.gnu.gnu-zip-tar-archive</string>
            <string>org.gnu.gnu-zip-archive</string>
            <string>public.bzip2-archive</string>
            <string>org.tukaani.xz-archive</string>
            <string>com.zipbox.archive.zstd</string>
            <string>com.zipbox.archive.split</string>"#
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>NSServices</key>
    <array><dict>
        <key>NSMenuItem</key><dict><key>default</key><string>{name}</string></dict>
        {icon}
        <key>NSMessage</key><string>runWorkflowAsService</string>
        <key>NSRequiredContext</key>
        <dict><key>NSApplicationIdentifier</key><string>com.apple.finder</string></dict>
        <key>NSSendFileTypes</key><array>
            {input_types}
        </array>
    </dict></array>
</dict>
</plist>
"#,
        name = workflow_name(location, action.label()),
    )
}

fn write_workflow(
    path: &Path,
    bundle: &str,
    location: ShellMenuLocation,
    action: ShellMenuAction,
) -> io::Result<()> {
    let command = format!(
        "[ \"$#\" -gt 0 ] || exit 0\nexec /usr/bin/open -n -a '{}' --args {} \"$@\"",
        bundle.replace('\'', "'\"'\"'"),
        action.flag(),
    );
    let command = command
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let template = include_str!("QuickAction.wflow");
    let document = match location {
        ShellMenuLocation::QuickActions => template.to_owned(),
        ShellMenuLocation::Services => template.replace(
            "<key>presentationMode</key><integer>4</integer>",
            "<key>presentationMode</key><integer>9</integer>",
        ),
    }
    .replace("ZIPBOX_COMMAND", &command);
    let contents = path.join("Contents");
    fs::create_dir_all(&contents)?;
    fs::write(contents.join("Info.plist"), workflow_info(location, action))?;
    fs::write(contents.join("document.wflow"), document)?;
    fs::write(
        contents.join("ZipBoxOwner"),
        workflow_owner(location, action),
    )
}

fn update_workflow(
    services: &Path,
    location: ShellMenuLocation,
    action: ShellMenuAction,
    bundle: Option<&str>,
) -> io::Result<()> {
    let mut owned = owned_workflow_paths(services, location, action);
    let Some(bundle) = bundle else {
        for path in owned {
            fs::remove_dir_all(path)?;
        }
        return Ok(());
    };
    if owned.next().is_some() {
        return Ok(());
    }
    let path = workflow_path(services, location, action);
    match path.symlink_metadata() {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                zipbox_i18n::tf(
                    "{} 已被占用",
                    &[&(workflow_name(location, action.label())).to_string()[..]],
                ),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::create_dir_all(services)?;
    let staging = tempfile::tempdir_in(services)?;
    write_workflow(staging.path(), bundle, location, action)?;
    fs::create_dir(&path)?;
    if let Err(error) = fs::rename(staging.path().join("Contents"), path.join("Contents")) {
        let _ = fs::remove_dir(&path);
        return Err(error);
    }
    Ok(())
}

type CopyServiceActions = unsafe extern "C" fn() -> *mut NSArray<AnyObject>;
type UpdateServiceActions = unsafe extern "C" fn(&NSArray<AnyObject>);

struct FinderPresentation {
    copy: CopyServiceActions,
    save: UpdateServiceActions,
    reset: UpdateServiceActions,
}

impl FinderPresentation {
    fn load() -> Result<Self, String> {
        let unavailable =
            || zipbox_i18n::tr("此 macOS 版本无法在 ZipBox 中设置 Finder 快速操作。").to_string();
        let appkit =
            CFBundle::bundle_with_identifier(CFString::from_static_string("com.apple.AppKit"))
                .ok_or_else(unavailable)?;
        let copy =
            appkit.function_pointer_for_name(CFString::from_static_string("_NSCopyServiceActions"));
        let save =
            appkit.function_pointer_for_name(CFString::from_static_string("_NSSaveServiceActions"));
        let reset = appkit
            .function_pointer_for_name(CFString::from_static_string("_NSResetServiceActions"));
        if copy.is_null() || save.is_null() || reset.is_null() {
            return Err(unavailable());
        }
        Ok(unsafe {
            Self {
                copy: std::mem::transmute::<*const std::ffi::c_void, CopyServiceActions>(copy),
                save: std::mem::transmute::<*const std::ffi::c_void, UpdateServiceActions>(save),
                reset: std::mem::transmute::<*const std::ffi::c_void, UpdateServiceActions>(reset),
            }
        })
    }

    fn entry(&self, path: &Path) -> Option<Retained<AnyObject>> {
        let path = canonical(path.to_path_buf());
        let entries = unsafe { Retained::from_raw((self.copy)()) }?;
        entries.to_vec().into_iter().find(|entry| {
            let supported: bool =
                unsafe { msg_send![&**entry, respondsToSelector: sel!(bundlePath)] };
            if !supported {
                return false;
            }
            let registered: Option<Retained<NSString>> = unsafe { msg_send![&**entry, bundlePath] };
            registered
                .is_some_and(|registered| canonical(PathBuf::from(registered.to_string())) == path)
        })
    }

    fn enable(&self, entry: &AnyObject) -> Result<(), String> {
        let supported: bool =
            unsafe { msg_send![entry, respondsToSelector: sel!(setPresentationModes:)] };
        if !supported {
            return Err(zipbox_i18n::tr("此 macOS 版本无法设置快速操作的显示位置。").to_string());
        }
        // Automator's file metadata alone does not enable FinderPreview in the user's menu.
        let modes = NSSet::from_slice(&[&*NSString::from_str("FinderPreview")]);
        let entries = NSArray::from_slice(&[entry]);
        unsafe {
            let _: () = msg_send![entry, setPresentationModes: &*modes];
            (self.save)(&entries);
        }
        Ok(())
    }
}

pub async fn set_context_menu<F: Future<Output = ()>>(
    location: ShellMenuLocation,
    action: ShellMenuAction,
    enabled: bool,
    sleep: impl Fn(Duration) -> F,
) -> Result<(), String> {
    let home =
        dirs::home_dir().ok_or_else(|| zipbox_i18n::tr("无法读取用户主目录。").to_string())?;
    let bundle = if enabled {
        Some(bundle_path().map_err(|_| {
            zipbox_i18n::tr("请运行已打包的 ZipBox.app 后开启 Finder 菜单。").to_string()
        })?)
    } else {
        None
    };
    let bundle = bundle
        .as_deref()
        .map(|path| {
            path.to_str()
                .ok_or_else(|| zipbox_i18n::tr("应用路径无法表示为文本。").to_string())
        })
        .transpose()?;
    let services = home.join("Library/Services");
    let owned_paths: Vec<_> = owned_workflow_paths(&services, location, action).collect();
    let presentation = match location {
        ShellMenuLocation::QuickActions if enabled => Some(FinderPresentation::load()?),
        ShellMenuLocation::QuickActions if !owned_paths.is_empty() => {
            FinderPresentation::load().ok()
        }
        _ => None,
    };
    let entries_to_reset: Vec<_> = match &presentation {
        Some(presentation) if !enabled => owned_paths
            .iter()
            .filter_map(|path| presentation.entry(path))
            .collect(),
        _ => Vec::new(),
    };

    update_workflow(&services, location, action, bundle).map_err(|error| {
        zipbox_i18n::tf("更新 Finder 菜单失败：{}", &[&(error).to_string()[..]])
    })?;
    if let Some(presentation) = &presentation
        && !entries_to_reset.is_empty()
    {
        let entries = NSArray::from_retained_slice(&entries_to_reset);
        unsafe { (presentation.reset)(&entries) };
    }
    NSUpdateDynamicServices();
    if enabled && let Some(presentation) = presentation {
        let workflow = owned_paths
            .first()
            .cloned()
            .unwrap_or_else(|| workflow_path(&services, location, action));
        let deadline = Instant::now() + Duration::from_secs(3);
        let result = loop {
            if let Some(entry) = presentation.entry(&workflow) {
                break presentation.enable(&entry);
            }
            if Instant::now() >= deadline {
                break Err(zipbox_i18n::tr("Finder 尚未识别新安装的快速操作。").to_string());
            }
            sleep(Duration::from_millis(100)).await;
        };
        if let Err(error) = result {
            if owned_paths.is_empty() {
                update_workflow(&services, location, action, None).map_err(|cleanup| {
                    zipbox_i18n::tf(
                        "{} 移除快速操作失败：{}",
                        &[&(error).to_string()[..], &(cleanup).to_string()[..]],
                    )
                })?;
                NSUpdateDynamicServices();
            }
            return Err(error);
        }
    }
    Ok(())
}

#[test]
fn finder_menu_toggles_are_independent_and_preserve_existing_workflows() {
    use ShellMenuLocation::{QuickActions, Services};
    use zipbox_platform::ShellExtraction;

    let here = ShellMenuAction::Extract(ShellExtraction::Here);
    let in_folder = ShellMenuAction::Extract(ShellExtraction::InFolder);

    let temporary = tempfile::tempdir().unwrap();
    let services = temporary.path().join("Services");
    update_workflow(&services, QuickActions, here, None).unwrap();
    assert!(!services.exists());
    let unowned = workflow_path(&services, QuickActions, in_folder);
    fs::create_dir_all(&unowned).unwrap();
    fs::write(unowned.join("sentinel"), b"existing workflow").unwrap();
    let bundle = "/Applications/ZipBox's & Tests.app";
    assert_eq!(
        update_workflow(&services, QuickActions, in_folder, Some(bundle))
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    update_workflow(&services, QuickActions, in_folder, None).unwrap();
    assert_eq!(
        fs::read(unowned.join("sentinel")).unwrap(),
        b"existing workflow"
    );

    let legacy = services.join(zipbox_i18n::tr("ZipBox 解压到此处.workflow"));
    fs::create_dir_all(legacy.join("Contents")).unwrap();
    fs::write(
        legacy.join("Contents/ZipBoxOwner"),
        "com.zipbox.app:--extract-here",
    )
    .unwrap();
    let quick = workflow_path(&services, QuickActions, here);
    update_workflow(&services, QuickActions, here, Some(bundle)).unwrap();
    assert!(owns_workflow(&quick, QuickActions, here));
    assert!(owns_workflow(&legacy, Services, here));
    let info = fs::read_to_string(quick.join("Contents/Info.plist")).unwrap();
    assert!(info.contains("NSActionTemplate"));
    let document = fs::read_to_string(quick.join("Contents/document.wflow")).unwrap();
    assert!(document.contains("<key>presentationMode</key><integer>4</integer>"));
    assert!(document.contains(here.flag()));
    assert!(document.contains("'\"'\"'s &amp; Tests.app'"));
    update_workflow(&services, Services, here, None).unwrap();
    assert!(!legacy.exists());
    assert!(quick.exists());
    update_workflow(&services, Services, in_folder, Some(bundle)).unwrap();
    let folder_service = workflow_path(&services, Services, in_folder);
    let info = fs::read_to_string(folder_service.join("Contents/Info.plist")).unwrap();
    assert!(!info.contains("NSIconName"));
    update_workflow(&services, QuickActions, here, None).unwrap();
    assert!(!quick.exists());
    assert!(folder_service.exists());
    assert_eq!(
        fs::read(unowned.join("sentinel")).unwrap(),
        b"existing workflow"
    );
    use ShellMenuAction::{Compress, Compress7z, CompressZip};
    for location in [QuickActions, Services] {
        let old_label = workflow_name(location, zipbox_i18n::tr("压缩为 ZIP…"));
        let legacy_compress = services.join(format!("{old_label}.workflow"));
        write_workflow(&legacy_compress, bundle, location, Compress).unwrap();
        let custom = workflow_path(&services, location, Compress);
        assert_eq!(
            owned_workflow_paths(&services, location, Compress).next(),
            Some(legacy_compress.clone())
        );
        update_workflow(&services, location, Compress, Some(bundle)).unwrap();
        assert!(!custom.exists());
        update_workflow(&services, location, Compress, None).unwrap();
        assert!(!legacy_compress.exists());

        fs::create_dir(&legacy_compress).unwrap();
        for action in [CompressZip, Compress7z, Compress] {
            let path = workflow_path(&services, location, action);
            assert!(!path.exists());
            update_workflow(&services, location, action, Some(bundle)).unwrap();
            let info = fs::read_to_string(path.join("Contents/Info.plist")).unwrap();
            assert!(info.contains("<string>public.item</string>"));
            assert!(info.contains(action.label()));
            assert!(!info.contains("public.zip-archive"));
            let document = fs::read_to_string(path.join("Contents/document.wflow")).unwrap();
            assert!(document.contains(&format!("--args {} \"$@\"", action.flag())));
        }
        for action in [CompressZip, Compress7z, Compress] {
            assert!(
                owned_workflow_paths(&services, location, action)
                    .next()
                    .is_some()
            );
            update_workflow(&services, location, action, None).unwrap();
            assert!(
                owned_workflow_paths(&services, location, action)
                    .next()
                    .is_none()
            );
        }
        assert!(legacy_compress.exists());
        assert!(folder_service.exists());
    }
}

fn canonical(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or(path)
}

fn bundle_handles(content_type: &UTType) -> bool {
    let Ok(bundle) = bundle_path() else {
        return false;
    };
    let bundle = canonical(bundle);
    NSWorkspace::sharedWorkspace()
        .URLsForApplicationsToOpenContentType(content_type)
        .to_vec()
        .iter()
        .filter_map(|url| url.path())
        .any(|path| canonical(PathBuf::from(path.to_string())) == bundle)
}

// 系统按后缀解析出的类型未必是 ZipBox 声明的类型（可能是动态类型或其他应用的声明），
// 因此优先采用 ZipBox 已登记能打开的类型，否则回退到自身声明的标识符。
fn with_content_type<T>(extension: &str, f: impl FnOnce(&UTType) -> T) -> Option<T> {
    let resolved = UTType::typeWithFilenameExtension(&NSString::from_str(extension));
    if let Some(resolved) = resolved.as_ref()
        && bundle_handles(resolved)
    {
        return Some(f(resolved));
    }
    let declared = DECLARED_TYPES
        .iter()
        .find(|(candidate, _)| *candidate == extension)
        .and_then(|(_, identifier)| UTType::typeWithIdentifier(&NSString::from_str(identifier)));
    declared.as_deref().or(resolved.as_deref()).map(f)
}

pub fn is_registered() -> bool {
    bundle_path().is_ok()
        && EXTENSIONS
            .iter()
            .any(|extension| with_content_type(extension, bundle_handles).unwrap_or(false))
}

pub fn register() -> Result<(), String> {
    let bundle = bundle_path()?;
    let url = CFURL::from_path(bundle, true)
        .ok_or_else(|| zipbox_i18n::tr("无法读取应用程序路径").to_string())?;
    let status = unsafe { LSRegisterURL(url.as_concrete_TypeRef(), 1) };
    if status == 0 {
        Ok(())
    } else {
        Err(zipbox_i18n::tf(
            "文件关联登记失败（系统错误 {}）",
            &[&(status).to_string()[..]],
        ))
    }
}

pub fn format_status(extension: &'static str) -> FormatAssociation {
    let handler = with_content_type(extension, |content_type| {
        NSWorkspace::sharedWorkspace()
            .URLForApplicationToOpenContentType(content_type)
            .and_then(|url| url.path())
            .map(|path| PathBuf::from(path.to_string()))
    })
    .flatten();
    let is_default = handler
        .as_ref()
        .zip(bundle_path().ok().as_ref())
        .is_some_and(|(handler, bundle)| canonical(handler.clone()) == canonical(bundle.clone()));
    FormatAssociation {
        extension,
        application: handler
            .as_ref()
            .and_then(|path| path.file_stem())
            .map(|name| name.to_string_lossy().into_owned()),
        is_default,
    }
}

pub fn request_default(
    extension: &'static str,
) -> Result<impl Future<Output = Result<bool, String>>, String> {
    let bundle = bundle_path()?;
    let path = bundle
        .to_str()
        .ok_or_else(|| zipbox_i18n::tr("应用路径无法表示为文本").to_string())?;
    let application_url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
    let receiver = with_content_type(extension, |content_type| {
        let (sender, receiver) = oneshot::channel();
        let sender = Mutex::new(Some(sender));
        let completion = RcBlock::new(move |error: *mut NSError| {
            let result = match unsafe { error.as_ref() } {
                Some(error) => Err(error.localizedDescription().to_string()),
                None => Ok(()),
            };
            if let Some(sender) = sender.lock().expect("association completion").take() {
                let _ = sender.send(result);
            }
        });
        NSWorkspace::sharedWorkspace()
            .setDefaultApplicationAtURL_toOpenContentType_completionHandler(
                &application_url,
                content_type,
                Some(&completion),
            );
        receiver
    })
    .ok_or_else(|| zipbox_i18n::tf("系统无法识别 .{} 文件类型", &[&(extension).to_string()[..]]))?;
    Ok(async move {
        receiver
            .await
            .unwrap_or_else(|_| Err(zipbox_i18n::tr("系统未返回关联设置结果").to_string()))
            .map(|()| true)
    })
}

pub struct ArchiveWindow(Retained<NSWindow>);

impl ArchiveWindow {
    pub fn from_handle(handle: WindowHandle<'_>) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        let _main_thread = MainThreadMarker::new()?;
        // SAFETY: The borrowed AppKit handle refers to a live NSView on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        view.setNeedsDisplay(true);
        view.window().map(Self)
    }

    pub fn show(self, animate: bool) {
        let window = self.0;
        let animate =
            animate && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        let frame = window.frame();
        let behavior = window.animationBehavior();
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        if animate {
            let mut origin = frame.origin;
            origin.y -= 10.0;
            window.setFrameOrigin(origin);
            window.setAlphaValue(0.0);
        }
        window.makeKeyAndOrderFront(None);
        window.setAnimationBehavior(behavior);
        if animate {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.24);
            let animator = window.animator();
            animator.setFrame_display(frame, true);
            animator.setAlphaValue(1.0);
            NSAnimationContext::endGrouping();
        }
    }
}

pub fn reveal_in_file_manager(path: &Path) {
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
}

mod desktop;
mod island;

pub use desktop::{
    InstanceGuard, TrayHandle, autostart_pending_approval, autostart_status, claim_instance,
    launched_at_login, set_autostart, start_tray,
};
pub use island::{
    attach_island, hide_island, prepare_island_morph, present_island, start_drag_monitor,
    stop_drag_monitor,
};

pub fn system_language() -> zipbox_i18n::Language {
    let languages = objc2_foundation::NSLocale::preferredLanguages();
    if let Some(language) = languages.iter().next() {
        return zipbox_i18n::Language::from_locale(Some(&language.to_string()));
    }
    let locale = std::env::var("LANG").ok();
    zipbox_i18n::Language::from_locale(locale.as_deref())
}
